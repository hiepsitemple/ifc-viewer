//! Vào/ra không đồng bộ: hộp thoại mở file, gọi API server trên NAS, lưu file.
//! Mọi kết quả quay về giao diện qua một kênh [`IoEvent`].

use std::sync::mpsc::Sender;

use api_types::{FileList, ServerInfo, UploadResult};

/// Mục đích chọn file trên máy.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// Mở mới (thay cảnh đang xem).
    Open,
    /// Thêm vào cảnh đang xem, vào thư mục đã cho trong tab Directory (chọn được nhiều file).
    Add(Option<u64>),
    /// Tải lên NAS.
    Upload,
}

pub enum IoEvent {
    /// Đã đọc xong một file (từ máy hoặc từ server). `remote`: đường dẫn trên NAS nếu có.
    /// `add`: thêm vào cảnh đang xem thay vì mở mới.
    /// `folder`: thư mục trong tab Directory để đặt file vào.
    FileOpened { name: String, bytes: Vec<u8>, remote: Option<String>, add: bool, folder: Option<u64> },
    /// File chọn để upload.
    UploadPicked { name: String, bytes: Vec<u8> },
    ServerInfo(Result<ServerInfo, String>),
    FileList(Result<FileList, String>),
    Uploaded(Result<UploadResult, String>),
    Error(String),
}

#[derive(Clone)]
pub struct Io {
    tx: Sender<IoEvent>,
    ctx: egui::Context,
}

impl Io {
    pub fn new(tx: Sender<IoEvent>, ctx: egui::Context) -> Self {
        Self { tx, ctx }
    }

    /// Gửi một sự kiện về giao diện.
    pub fn emit(&self, e: IoEvent) {
        self.send(e);
    }

    fn send(&self, e: IoEvent) {
        let _ = self.tx.send(e);
        self.ctx.request_repaint();
    }

    /// Mở hộp thoại chọn file IFC trên máy.
    pub fn pick_ifc(&self, mode: Pick) {
        let io = self.clone();
        let make = move |name: String, bytes: Vec<u8>| match mode {
            Pick::Upload => IoEvent::UploadPicked { name, bytes },
            Pick::Open => IoEvent::FileOpened { name, bytes, remote: None, add: false, folder: None },
            Pick::Add(folder) => IoEvent::FileOpened { name, bytes, remote: None, add: true, folder },
        };
        let many = matches!(mode, Pick::Add(_));
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            let dialog = rfd::FileDialog::new().add_filter("IFC", &["ifc", "IFC"]);
            let paths = if many { dialog.pick_files().unwrap_or_default() } else { dialog.pick_file().into_iter().collect() };
            for path in paths {
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        io.send(make(name, bytes));
                    }
                    Err(e) => io.send(IoEvent::Error(format!("Không đọc được {}: {e}", path.display()))),
                }
            }
        });
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let dialog = rfd::AsyncFileDialog::new().add_filter("IFC", &["ifc", "IFC"]);
            let files = if many { dialog.pick_files().await.unwrap_or_default() } else { dialog.pick_file().await.into_iter().collect() };
            for file in files {
                let bytes = file.read().await;
                io.send(make(file.file_name(), bytes));
            }
        });
    }

    /// Lưu dữ liệu ra file (native: hộp thoại lưu; web: tải xuống qua trình duyệt).
    pub fn save_file(&self, suggested_name: &str, bytes: Vec<u8>, mime: &str) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = mime;
            let io = self.clone();
            let name = suggested_name.to_owned();
            std::thread::spawn(move || {
                if let Some(path) = rfd::FileDialog::new().set_file_name(&name).save_file() {
                    if let Err(e) = std::fs::write(&path, bytes) {
                        io.send(IoEvent::Error(format!("Không ghi được {}: {e}", path.display())));
                    }
                }
            });
        }
        #[cfg(target_arch = "wasm32")]
        if let Err(e) = web_download(suggested_name, &bytes, mime) {
            self.send(IoEvent::Error(format!("Không tải xuống được: {e:?}")));
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn web_download(name: &str, bytes: &[u8], mime: &str) -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::JsCast;
    let array = js_sys::Uint8Array::from(bytes);
    let parts = js_sys::Array::of1(&array);
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &opts)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let doc = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
    let a: web_sys::HtmlAnchorElement = doc.create_element("a")?.dyn_into()?;
    a.set_href(&url);
    a.set_download(name);
    a.click();
    web_sys::Url::revoke_object_url(&url)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Server trên NAS
// ---------------------------------------------------------------------------

/// Thông tin kết nối (được lưu lại giữa các lần mở app).
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct ServerSettings {
    pub base_url: String,
    pub token: String,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self { base_url: default_base_url(), token: String::new() }
    }
}

/// Web: cùng origin với trang (app được server phục vụ). Native: localhost.
pub fn default_base_url() -> String {
    #[cfg(target_arch = "wasm32")]
    if let Some(origin) = web_sys::window().and_then(|w| w.location().origin().ok()) {
        return origin;
    }
    "http://localhost:8080".into()
}

impl ServerSettings {
    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url.trim_end_matches('/'), path)
    }

    fn request(&self, method: &str, path: &str, body: Vec<u8>) -> ehttp::Request {
        let mut req = match method {
            "PUT" => ehttp::Request::put(self.url(path), body),
            _ => ehttp::Request::get(self.url(path)),
        };
        if !self.token.trim().is_empty() {
            req.headers.insert(api_types::AUTH_HEADER, format!("Bearer {}", self.token.trim()));
        }
        req
    }
}

fn parse_json<T: serde::de::DeserializeOwned>(r: Result<ehttp::Response, String>) -> Result<T, String> {
    let r = r?;
    if !r.ok {
        let msg = serde_json::from_slice::<api_types::ApiError>(&r.bytes).map(|e| e.error).unwrap_or(r.status_text);
        return Err(format!("HTTP {}: {msg}", r.status));
    }
    serde_json::from_slice(&r.bytes).map_err(|e| format!("Phản hồi không hợp lệ: {e}"))
}

impl Io {
    pub fn fetch_info(&self, s: &ServerSettings) {
        let io = self.clone();
        ehttp::fetch(s.request("GET", api_types::API_INFO, Vec::new()), move |r| {
            io.send(IoEvent::ServerInfo(parse_json(r)));
        });
    }

    pub fn fetch_list(&self, s: &ServerSettings) {
        let io = self.clone();
        ehttp::fetch(s.request("GET", api_types::API_FILES, Vec::new()), move |r| {
            io.send(IoEvent::FileList(parse_json(r)));
        });
    }

    /// Tải file từ NAS. `add`: thêm vào cảnh đang xem thay vì mở mới.
    pub fn download(&self, s: &ServerSettings, path: &str, add: bool, folder: Option<u64>) {
        let io = self.clone();
        let remote = path.to_owned();
        let url_path = format!("{}/{}", api_types::API_FILES, api_types::encode_path(path));
        ehttp::fetch(s.request("GET", &url_path, Vec::new()), move |r| match r {
            Ok(r) if r.ok => {
                let name = remote.rsplit('/').next().unwrap_or(&remote).to_owned();
                io.send(IoEvent::FileOpened { name, bytes: r.bytes, remote: Some(remote), add, folder });
            }
            Ok(r) => io.send(IoEvent::Error(format!("Tải file lỗi: HTTP {} {}", r.status, r.status_text))),
            Err(e) => io.send(IoEvent::Error(format!("Tải file lỗi: {e}"))),
        });
    }

    pub fn upload(&self, s: &ServerSettings, path: &str, bytes: Vec<u8>, overwrite: bool) {
        let io = self.clone();
        let mut url_path = format!("{}/{}", api_types::API_FILES, api_types::encode_path(path));
        if overwrite {
            url_path.push_str("?overwrite=true");
        }
        ehttp::fetch(s.request("PUT", &url_path, bytes), move |r| {
            io.send(IoEvent::Uploaded(parse_json(r)));
        });
    }
}
