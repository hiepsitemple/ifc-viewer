//! Vào/ra không đồng bộ: hộp thoại mở file, gọi API server trên NAS, lưu file.
//! Mọi kết quả quay về giao diện qua một kênh [`IoEvent`].

use crate::i18n::tr;
use std::sync::mpsc::Sender;

use api_types::{FileList, LoginResponse, Me, ProjectInfo, ProjectList, ServerInfo, TeamList, UploadResult, UserInfo, UserList};

/// Mục đích chọn file trên máy.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// Mở mới (thay cảnh đang xem).
    Open,
    /// Thêm vào cảnh đang xem, vào thư mục đã cho trong tab Directory (chọn được nhiều file).
    Add(Option<u64>),
    /// Tải lên NAS, đặt vào thư mục đã cho trong tab Directory (`None`: thư mục đang chọn).
    Upload(Option<u64>),
}

pub enum IoEvent {
    /// Đã đọc xong một file (từ máy hoặc từ server). `remote`: đường dẫn trên NAS nếu có.
    /// `add`: thêm vào cảnh đang xem thay vì mở mới.
    /// `folder`: thư mục trong tab Directory để đặt file vào.
    FileOpened { name: String, bytes: Vec<u8>, remote: Option<String>, add: bool, folder: Option<u64>, geo_missing: bool },
    /// Hình dựng sẵn của file NAS `remote` (dung lượng file IFC gốc `size`).
    GeometryOpened { name: String, bytes: Vec<u8>, size: usize, remote: String, add: bool, folder: Option<u64> },
    /// File chọn (hoặc kéo thả trong dự án) để upload. `folder`: thư mục Directory để đặt file
    /// vào; `None` là thư mục đang chọn.
    UploadPicked { name: String, bytes: Vec<u8>, folder: Option<u64> },
    /// Đã tải file NAS `key` về để giữ trong máy (dự án ghim offline), không mở.
    Cached { key: String, result: Result<Vec<u8>, String> },
    ServerInfo(Result<ServerInfo, String>),
    FileList(Result<FileList, String>),
    Uploaded(Result<UploadResult, String>),
    /// Đăng nhập xong (hoặc lỗi).
    LoggedIn(Result<LoginResponse, String>),
    Upgrade(Result<api_types::UpgradeLink, String>),
    /// Kết quả `GET /api/auth/me`: Err(401) = chưa đăng nhập.
    Me(Result<Me, String>),
    /// Kết quả tự đổi tên hiển thị.
    MeUpdated(Result<Me, String>),
    Projects(Result<ProjectList, String>),
    ProjectCreated(Result<ProjectInfo, String>),
    /// Kết quả một thao tác không trả dữ liệu (đăng xuất, xoá file, đổi mật khẩu…): (mô tả, lỗi).
    Done { what: Action, result: Result<(), String> },
    AdminUsers(Result<UserList, String>),
    AdminTeams(Result<TeamList, String>),
    AdminUser(Result<UserInfo, String>),
    /// Thành viên dự án `0` (sau khi tải hoặc sửa).
    Members(i64, Result<api_types::ProjectMembers, String>),
    /// Quyền theo thư mục của dự án.
    FolderGrants(i64, Result<api_types::FolderGrants, String>),
    People(Result<api_types::People, String>),
    /// Tìm tài khoản theo tên đăng nhập để mời vào dự án `0`.
    Lookup(i64, Result<api_types::PersonRef, String>),
    /// Danh sách công ty (admin hệ thống).
    Companies(Result<api_types::CompanyList, String>),
    /// Một công ty và người của nó (sau khi tải hoặc sửa).
    Company(Result<api_types::CompanyDetail, String>),
    /// Ghi chú / view dùng chung của dự án.
    SharedItems(i64, Result<api_types::SharedItems, String>),
    /// Đã tạo mục (id trong máy `local`).
    SharedCreated { project: i64, local: u64, result: Result<api_types::SharedItem, String> },
    SharedUpdated(i64, Result<api_types::SharedItem, String>),
    SharedLayout(i64, Result<api_types::ProjectLayout, String>),
    /// Bản cũ của file NAS `key`.
    Versions { key: String, result: Result<api_types::VersionList, String> },
    /// Đã khôi phục bản cũ của file NAS `key`.
    VersionRestored { key: String, result: Result<UploadResult, String> },
    /// Ảnh đại diện của dự án `id` (PNG), phiên bản `updated`.
    ProjectImage { id: i64, updated: i64, result: Result<Vec<u8>, String> },
    /// Trạng thái lắp dựng của dự án.
    Erection(i64, Result<api_types::ErectionList, String>),
    /// Link chia sẻ của dự án (Quản lý).
    Shares(i64, Result<api_types::ShareList, String>),
    /// Token API của người đang đăng nhập; `Some` kèm token vừa tạo (chỉ hiện một lần).
    Tokens(Result<api_types::ApiTokenList, String>, Option<api_types::CreatedApiToken>),
    /// Bảng thuộc tính đã có trên server.
    DataIndex(i64, Result<api_types::DataIndex, String>),
    /// Đã gửi bảng thuộc tính của file `key` (hoặc lỗi).
    DataUploaded { key: String, result: Result<(), String> },
    /// Ảnh công trường của dự án.
    Photos(i64, Result<api_types::PhotoList, String>),
    /// Nội dung một ảnh công trường (`thumb`: ảnh nhỏ).
    Photo { project: i64, id: i64, thumb: bool, result: Result<Vec<u8>, String> },
    /// Đã gửi xong (hoặc lỗi) một ảnh công trường.
    PhotoUploaded(i64, Result<(), String>),
    /// Cài đặt dashboard của dự án.
    ProjectDash(i64, Result<api_types::ProjectDashboard, String>),
    /// Link dashboard của công ty.
    DashLinks(i64, Result<api_types::DashboardLinks, String>),
    Error(String),
    /// Tải file mô hình từ server lỗi (để đếm số file còn đang tải).
    DownloadFailed(String),
}

/// Thao tác không trả dữ liệu, để biết làm gì tiếp khi xong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Logout,
    DeleteFile(String),
    DeleteProject(i64),
    ChangePassword,
    LogoutOthers,
    /// Thao tác quản trị: tải lại danh sách người dùng / nhóm.
    Admin(String),
    /// Thành viên nhóm tự sửa nhóm: tải lại thông tin người đang đăng nhập.
    Team(String),
    /// Đã đặt ảnh đại diện cho dự án.
    ProjectImage,
    /// Đã bỏ ảnh đại diện của dự án.
    ProjectImageRemoved,
    /// Đã đổi tên dự án.
    RenameProject(i64, String),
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
            Pick::Upload(folder) => IoEvent::UploadPicked { name, bytes, folder },
            Pick::Open => IoEvent::FileOpened { name, bytes, remote: None, add: false, folder: None, geo_missing: false },
            Pick::Add(folder) => IoEvent::FileOpened { name, bytes, remote: None, add: true, folder, geo_missing: false },
        };
        let many = matches!(mode, Pick::Add(_) | Pick::Upload(_));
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
                    Err(e) => io.send(IoEvent::Error(trf!("Không đọc được {}: {e}", path.display(); e = e))),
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

    /// Mở hộp thoại chọn một file bất kỳ (lọc theo đuôi); `done` nhận (tên, nội dung).
    pub fn pick_file(&self, label: &str, exts: &[&str], done: impl FnOnce(String, Vec<u8>) + Send + 'static) {
        let ctx = self.ctx.clone();
        let label = label.to_owned();
        let exts: Vec<String> = exts.iter().map(|e| e.to_string()).collect();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new().add_filter(&label, &exts).pick_file() {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                match std::fs::read(&path) {
                    Ok(bytes) => done(name, bytes),
                    Err(e) => log::error!("không đọc được {}: {e}", path.display()),
                }
                ctx.request_repaint();
            }
        });
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            if let Some(file) = rfd::AsyncFileDialog::new().add_filter(&label, &exts).pick_file().await {
                let bytes = file.read().await;
                done(file.file_name(), bytes);
                ctx.request_repaint();
            }
        });
    }

    /// Chọn nhiều file (ảnh…); `done` được gọi cho từng file.
    pub fn pick_files(&self, label: &str, exts: &[&str], done: impl Fn(String, Vec<u8>) + Send + 'static) {
        let ctx = self.ctx.clone();
        let label = label.to_owned();
        let exts: Vec<String> = exts.iter().map(|e| e.to_string()).collect();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            for path in rfd::FileDialog::new().add_filter(&label, &exts).pick_files().unwrap_or_default() {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                match std::fs::read(&path) {
                    Ok(bytes) => done(name, bytes),
                    Err(e) => log::error!("không đọc được {}: {e}", path.display()),
                }
                ctx.request_repaint();
            }
        });
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            for file in rfd::AsyncFileDialog::new().add_filter(&label, &exts).pick_files().await.unwrap_or_default() {
                let bytes = file.read().await;
                done(file.file_name(), bytes);
                ctx.request_repaint();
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
                        io.send(IoEvent::Error(trf!("Không ghi được {}: {e}", path.display(); e = e)));
                    }
                }
            });
        }
        #[cfg(target_arch = "wasm32")]
        if let Err(e) = web_download(suggested_name, &bytes, mime) {
            self.send(IoEvent::Error(trf!("Không tải xuống được: {e}"; e = format!("{:?}", e))));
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
    /// Token chung (`IFC_AUTH_TOKEN`) hoặc mã phiên đăng nhập (bản desktop; bản web dùng cookie).
    pub token: String,
    /// Dự án đang chọn (khi server bật tài khoản).
    #[serde(default)]
    pub project: i64,
    /// Server bật tài khoản (biết sau `GET /api/info`).
    #[serde(skip)]
    pub accounts: bool,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self { base_url: default_base_url(), token: String::new(), project: 0, accounts: false }
    }
}

/// Web: cùng origin với trang (app được server phục vụ). Bản desktop: server của nhà cung cấp dịch
/// vụ, đặt lúc build (`IFC_VIEWER_SERVER=https://… cargo build`); biến môi trường cùng tên lúc chạy
/// ghi đè (để thử nghiệm).
pub fn default_base_url() -> String {
    #[cfg(target_arch = "wasm32")]
    if let Some(origin) = web_sys::window().and_then(|w| w.location().origin().ok()) {
        return origin;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(v) = std::env::var("IFC_VIEWER_SERVER").ok().filter(|v| !v.trim().is_empty()) {
        return v.trim().to_owned();
    }
    option_env!("IFC_VIEWER_SERVER").map(str::trim).filter(|v| !v.is_empty()).unwrap_or("http://localhost:8080").into()
}

/// Khoá ghi nhớ file trên server: `"<dự án>:<đường dẫn>"` khi bật tài khoản (đường dẫn file không
/// bao giờ chứa `:`), ngược lại chỉ đường dẫn.
pub fn remote_key(s: &ServerSettings, path: &str) -> String {
    if s.accounts { format!("{}:{path}", s.project) } else { path.to_owned() }
}

/// Tách khoá ghi nhớ thành (dự án, đường dẫn).
pub fn split_remote(key: &str) -> (Option<i64>, &str) {
    match key.split_once(':') {
        Some((p, path)) => match p.parse() {
            Ok(id) => (Some(id), path),
            Err(_) => (None, key),
        },
        None => (None, key),
    }
}

impl ServerSettings {
    /// Bản sao trỏ tới dự án của khoá `key` (để nạp lại file của dự án khác dự án đang chọn).
    pub fn for_remote<'a>(&self, key: &'a str) -> (ServerSettings, &'a str) {
        let (project, path) = split_remote(key);
        let mut s = self.clone();
        if let Some(p) = project {
            s.project = p;
        }
        (s, path)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url.trim_end_matches('/'), path)
    }

    /// Đường dẫn API của file: theo dự án khi bật tài khoản, ngược lại `/api/files`.
    pub fn files_path(&self) -> String {
        if self.accounts { format!("{}/{}/files", api_types::API_PROJECTS, self.project) } else { api_types::API_FILES.to_owned() }
    }

    /// Đường dẫn API lịch sử phiên bản: theo dự án khi bật tài khoản.
    pub fn versions_path(&self) -> String {
        if self.accounts { format!("{}/{}/versions", api_types::API_PROJECTS, self.project) } else { api_types::API_VERSIONS.to_owned() }
    }

    pub fn file_path(&self, rel: &str) -> String {
        format!("{}/{}", self.files_path(), api_types::encode_path(rel))
    }

    fn json<T: serde::Serialize>(&self, method: ehttp::Method, path: &str, body: &T) -> ehttp::Request {
        let mut req = self.request(match method {
            ehttp::Method::PUT => "PUT",
            ehttp::Method::PATCH => "PATCH",
            _ => "POST",
        }, path, serde_json::to_vec(body).unwrap_or_default());
        req.headers.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
        req.headers.insert("Content-Type", "application/json");
        req
    }

    fn request(&self, method: &str, path: &str, body: Vec<u8>) -> ehttp::Request {
        let mut req = match method {
            "PUT" => ehttp::Request::put(self.url(path), body),
            "POST" => ehttp::Request::post(self.url(path), body),
            "PATCH" => ehttp::Request::new(ehttp::Method::PATCH, self.url(path), &[("Accept", "*/*")]).with_body(body),
            "DELETE" => ehttp::Request::delete(&self.url(path)),
            _ => ehttp::Request::get(self.url(path)),
        };
        // Gửi kèm cookie phiên đăng nhập (mặc định của ehttp là không gửi).
        #[cfg(target_arch = "wasm32")]
        {
            req.credentials = ehttp::Credentials::SameOrigin;
        }
        if !self.token.trim().is_empty() {
            req.headers.insert(api_types::AUTH_HEADER, format!("Bearer {}", self.token.trim()));
        }
        req
    }
}

fn parse_json<T: serde::de::DeserializeOwned>(r: Result<ehttp::Response, String>) -> Result<T, String> {
    let r = r?;
    if !r.ok {
        let msg = serde_json::from_slice::<api_types::ApiError>(&r.bytes).map(|e| crate::i18n::tr_dyn(&e.error)).unwrap_or(r.status_text);
        return Err(format!("HTTP {}: {msg}", r.status));
    }
    serde_json::from_slice(&r.bytes).map_err(|e| trf!("Phản hồi không hợp lệ: {e}"; e = e))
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
        ehttp::fetch(s.request("GET", &s.files_path(), Vec::new()), move |r| {
            io.send(IoEvent::FileList(parse_json(r)));
        });
    }

    /// Tải file từ NAS. `add`: thêm vào cảnh đang xem thay vì mở mới.
    pub fn download(&self, s: &ServerSettings, path: &str, add: bool, folder: Option<u64>) {
        self.download_ifc(s, path, add, folder, false);
    }

    /// Mở file NAS trong dự án: thử hình dựng sẵn trên server trước (nhỏ hơn file IFC và không phải
    /// dựng hình), chưa có thì tải file IFC.
    pub fn download_geometry(&self, s: &ServerSettings, path: &str, add: bool, folder: Option<u64>) {
        if !s.accounts {
            return self.download(s, path, add, folder);
        }
        let url = format!("{}?v={}", geometry_path(s, path), ifc_core::cache::VERSION);
        let (io, s2, path) = (self.clone(), s.clone(), path.to_owned());
        ehttp::fetch(s.request("GET", &url, Vec::new()), move |r| {
            let size = r.as_ref().ok().filter(|r| r.status == 200).and_then(|r| r.headers.get(GEOMETRY_SIZE_HEADER)?.parse::<usize>().ok());
            match (r, size) {
                (Ok(r), Some(size)) => {
                    let remote = remote_key(&s2, &path);
                    io.send(IoEvent::GeometryOpened { name: path_name(&remote), bytes: r.bytes, size, remote, add, folder });
                }
                // Chưa có (404): tải IFC, dựng hình xong thì gửi hình lên.
                (Ok(r), None) => io.download_ifc(&s2, &path, add, folder, r.status == 404),
                (Err(_), _) => io.download_ifc(&s2, &path, add, folder, false),
            }
        });
    }

    fn download_ifc(&self, s: &ServerSettings, path: &str, add: bool, folder: Option<u64>, geo_missing: bool) {
        let io = self.clone();
        let remote = remote_key(s, path);
        let url_path = s.file_path(path);
        ehttp::fetch(s.request("GET", &url_path, Vec::new()), move |r| match r {
            Ok(r) if r.ok => {
                let name = path_name(&remote);
                io.send(IoEvent::FileOpened { name, bytes: r.bytes, remote: Some(remote), add, folder, geo_missing });
            }
            Ok(r) => io.send(IoEvent::DownloadFailed(trf!("Tải file lỗi: HTTP {} {}", r.status, r.status_text))),
            Err(e) => io.send(IoEvent::DownloadFailed(trf!("Tải file lỗi: {e}"; e = e))),
        });
    }

    /// Tải file `path` từ NAS rồi lưu ra máy (hộp thoại lưu / tải xuống của trình duyệt).
    pub fn save_remote(&self, s: &ServerSettings, path: &str, name: String) {
        let io = self.clone();
        ehttp::fetch(s.request("GET", &s.file_path(path), Vec::new()), move |r| match r {
            Ok(r) if r.ok => io.save_file(&name, r.bytes, "application/x-step"),
            Ok(r) => io.send(IoEvent::Error(trf!("Tải file lỗi: HTTP {} {}", r.status, r.status_text))),
            Err(e) => io.send(IoEvent::Error(trf!("Tải file lỗi: {e}"; e = e))),
        });
    }

    /// Tải file `path` về chỉ để giữ trong máy (không mở).
    pub fn fetch_to_store(&self, s: &ServerSettings, path: &str) {
        let io = self.clone();
        let key = remote_key(s, path);
        ehttp::fetch(s.request("GET", &s.file_path(path), Vec::new()), move |r| {
            let result = match r {
                Ok(r) if r.ok => Ok(r.bytes),
                Ok(r) => Err(format!("HTTP {} {}", r.status, r.status_text)),
                Err(e) => Err(e),
            };
            io.send(IoEvent::Cached { key, result });
        });
    }

    /// Danh sách bản cũ của file `path`.
    pub fn fetch_versions(&self, s: &ServerSettings, path: &str) {
        let io = self.clone();
        let key = remote_key(s, path);
        let url = format!("{}?path={}", s.versions_path(), api_types::encode_path(path));
        ehttp::fetch(s.request("GET", &url, Vec::new()), move |r| {
            io.send(IoEvent::Versions { key, result: parse_json(r) });
        });
    }

    /// Tải bản cũ `id` của file `path` và thêm vào cảnh dưới tên `name` (file trong máy).
    pub fn download_version(&self, s: &ServerSettings, path: &str, id: &str, name: String, folder: Option<u64>) {
        let io = self.clone();
        let url = format!("{}/{}?path={}", s.versions_path(), api_types::encode_path(id), api_types::encode_path(path));
        ehttp::fetch(s.request("GET", &url, Vec::new()), move |r| match r {
            Ok(r) if r.ok => io.send(IoEvent::FileOpened { name, bytes: r.bytes, remote: None, add: true, folder, geo_missing: false }),
            Ok(r) => io.send(IoEvent::Error(trf!("Tải file lỗi: HTTP {} {}", r.status, r.status_text))),
            Err(e) => io.send(IoEvent::Error(trf!("Tải file lỗi: {e}"; e = e))),
        });
    }

    /// Khôi phục bản cũ `id` thành file hiện tại.
    pub fn restore_version(&self, s: &ServerSettings, path: &str, id: &str) {
        let io = self.clone();
        let key = remote_key(s, path);
        let url = format!("{}/{}/restore?path={}", s.versions_path(), api_types::encode_path(id), api_types::encode_path(path));
        ehttp::fetch(s.request("POST", &url, Vec::new()), move |r| {
            io.send(IoEvent::VersionRestored { key, result: parse_json(r) });
        });
    }

    /// Tải file lên. `folder`: thư mục Directory nhận file mới (dự án trên server; `None` = gốc).
    pub fn upload(&self, s: &ServerSettings, path: &str, bytes: Vec<u8>, overwrite: bool, folder: Option<Option<u64>>) {
        let io = self.clone();
        let mut url_path = s.file_path(path);
        let mut q = Vec::new();
        if overwrite {
            q.push("overwrite=true".to_owned());
        }
        if let (true, Some(f)) = (s.accounts, folder) {
            q.push(format!("folder={}", f.unwrap_or(api_types::ROOT_FOLDER)));
        }
        if !q.is_empty() {
            url_path.push('?');
            url_path.push_str(&q.join("&"));
        }
        ehttp::fetch(s.request("PUT", &url_path, bytes), move |r| {
            io.send(IoEvent::Uploaded(parse_json(r)));
        });
    }
}

fn parse_empty(r: Result<ehttp::Response, String>) -> Result<(), String> {
    let r = r?;
    if r.ok {
        return Ok(());
    }
    let msg = serde_json::from_slice::<api_types::ApiError>(&r.bytes).map(|e| crate::i18n::tr_dyn(&e.error)).unwrap_or(r.status_text);
    Err(format!("HTTP {}: {msg}", r.status))
}

/// Tài khoản và dự án.
impl Io {
    pub fn login(&self, s: &ServerSettings, username: &str, password: &str) {
        let io = self.clone();
        let body = api_types::LoginRequest { username: username.trim().to_owned(), password: password.to_owned() };
        ehttp::fetch(s.json(ehttp::Method::POST, api_types::API_LOGIN, &body), move |r| io.send(IoEvent::LoggedIn(parse_json(r))));
    }

    pub fn logout(&self, s: &ServerSettings) {
        let io = self.clone();
        ehttp::fetch(s.request("POST", api_types::API_LOGOUT, Vec::new()), move |r| {
            io.send(IoEvent::Done { what: Action::Logout, result: parse_empty(r) })
        });
    }

    pub fn fetch_me(&self, s: &ServerSettings) {
        let io = self.clone();
        ehttp::fetch(s.request("GET", api_types::API_ME, Vec::new()), move |r| io.send(IoEvent::Me(parse_json(r))));
    }

    pub fn change_password(&self, s: &ServerSettings, old: &str, new: &str) {
        let io = self.clone();
        let body = api_types::ChangePassword { old_password: old.to_owned(), new_password: new.to_owned() };
        ehttp::fetch(s.json(ehttp::Method::POST, api_types::API_PASSWORD, &body), move |r| {
            io.send(IoEvent::Done { what: Action::ChangePassword, result: parse_empty(r) })
        });
    }

    pub fn update_me(&self, s: &ServerSettings, display_name: &str) {
        let io = self.clone();
        let body = api_types::UpdateMe { display_name: display_name.to_owned() };
        ehttp::fetch(s.json(ehttp::Method::PATCH, api_types::API_ME, &body), move |r| io.send(IoEvent::MeUpdated(parse_json(r))));
    }

    pub fn logout_others(&self, s: &ServerSettings) {
        let io = self.clone();
        ehttp::fetch(s.request("POST", api_types::API_LOGOUT_OTHERS, Vec::new()), move |r| {
            io.send(IoEvent::Done { what: Action::LogoutOthers, result: parse_empty(r) })
        });
    }

    pub fn fetch_projects(&self, s: &ServerSettings) {
        let io = self.clone();
        ehttp::fetch(s.request("GET", api_types::API_PROJECTS, Vec::new()), move |r| io.send(IoEvent::Projects(parse_json(r))));
    }

    pub fn signup(&self, s: &ServerSettings, body: &api_types::SignupRequest) {
        let io = self.clone();
        ehttp::fetch(s.json(ehttp::Method::POST, api_types::API_SIGNUP, body), move |r| io.send(IoEvent::LoggedIn(parse_json(r))));
    }

    /// Link thanh toán để nâng cấp Pro.
    pub fn upgrade(&self, s: &ServerSettings) {
        let io = self.clone();
        ehttp::fetch(s.request("POST", api_types::API_UPGRADE, Vec::new()), move |r| io.send(IoEvent::Upgrade(parse_json(r))));
    }

    pub fn create_project(&self, s: &ServerSettings, name: &str, team_id: Option<i64>, local_projects: u32) {
        let io = self.clone();
        let body = api_types::NewProject { name: name.trim().to_owned(), team_id, local_projects };
        ehttp::fetch(s.json(ehttp::Method::POST, api_types::API_PROJECTS, &body), move |r| {
            io.send(IoEvent::ProjectCreated(parse_json(r)))
        });
    }

    pub fn get_project_image(&self, s: &ServerSettings, id: i64, updated: i64) {
        let io = self.clone();
        let path = format!("{}/{id}/image", api_types::API_PROJECTS);
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| {
            let result = r.and_then(|r| if r.ok { Ok(r.bytes) } else { Err(format!("HTTP {}", r.status)) });
            io.send(IoEvent::ProjectImage { id, updated, result })
        });
    }

    pub fn put_project_image(&self, s: &ServerSettings, id: i64, png: Vec<u8>) {
        let io = self.clone();
        let path = format!("{}/{id}/image", api_types::API_PROJECTS);
        let mut req = s.request("PUT", &path, png);
        req.headers.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
        req.headers.insert("Content-Type", "image/png");
        ehttp::fetch(req, move |r| io.send(IoEvent::Done { what: Action::ProjectImage, result: parse_empty(r) }));
    }

    pub fn delete_project_image(&self, s: &ServerSettings, id: i64) {
        let io = self.clone();
        let path = format!("{}/{id}/image", api_types::API_PROJECTS);
        ehttp::fetch(s.request("DELETE", &path, Vec::new()), move |r| io.send(IoEvent::Done { what: Action::ProjectImageRemoved, result: parse_empty(r) }));
    }

    pub fn rename_project(&self, s: &ServerSettings, id: i64, name: &str) {
        let io = self.clone();
        let name = name.trim().to_owned();
        let req = s.json(ehttp::Method::PATCH, &format!("{}/{id}", api_types::API_PROJECTS), &api_types::RenameProject { name: name.clone() });
        ehttp::fetch(req, move |r| io.send(IoEvent::Done { what: Action::RenameProject(id, name), result: parse_empty(r) }));
    }

    pub fn delete_project(&self, s: &ServerSettings, id: i64) {
        let io = self.clone();
        ehttp::fetch(s.request("DELETE", &format!("{}/{id}", api_types::API_PROJECTS), Vec::new()), move |r| {
            io.send(IoEvent::Done { what: Action::DeleteProject(id), result: parse_empty(r) })
        });
    }

    pub fn delete_file(&self, s: &ServerSettings, path: &str) {
        let io = self.clone();
        let p = path.to_owned();
        ehttp::fetch(s.request("DELETE", &s.file_path(path), Vec::new()), move |r| {
            io.send(IoEvent::Done { what: Action::DeleteFile(p), result: parse_empty(r) })
        });
    }

    // ---- Quản trị ----

    pub fn admin_users(&self, s: &ServerSettings) {
        let io = self.clone();
        ehttp::fetch(s.request("GET", api_types::API_ADMIN_USERS, Vec::new()), move |r| io.send(IoEvent::AdminUsers(parse_json(r))));
    }

    pub fn admin_teams(&self, s: &ServerSettings) {
        let io = self.clone();
        ehttp::fetch(s.request("GET", api_types::API_ADMIN_TEAMS, Vec::new()), move |r| io.send(IoEvent::AdminTeams(parse_json(r))));
    }

    pub fn admin_create_user(&self, s: &ServerSettings, u: &api_types::NewUser) {
        let io = self.clone();
        ehttp::fetch(s.json(ehttp::Method::POST, api_types::API_ADMIN_USERS, u), move |r| io.send(IoEvent::AdminUser(parse_json(r))));
    }

    pub fn admin_update_user(&self, s: &ServerSettings, id: i64, u: &api_types::UpdateUser) {
        let io = self.clone();
        let path = format!("{}/{id}", api_types::API_ADMIN_USERS);
        ehttp::fetch(s.json(ehttp::Method::PATCH, &path, u), move |r| io.send(IoEvent::AdminUser(parse_json(r))));
    }

    fn admin_done(&self, req: ehttp::Request, what: &str) {
        let io = self.clone();
        let what = what.to_owned();
        ehttp::fetch(req, move |r| io.send(IoEvent::Done { what: Action::Admin(what), result: parse_empty(r) }));
    }

    pub fn admin_create_team(&self, s: &ServerSettings, name: &str) {
        let body = api_types::NewTeam { name: name.trim().to_owned() };
        self.admin_done(s.json(ehttp::Method::POST, api_types::API_ADMIN_TEAMS, &body), tr("Đã tạo nhóm"));
    }

    pub fn admin_delete_team(&self, s: &ServerSettings, id: i64) {
        self.admin_done(s.request("DELETE", &format!("{}/{id}", api_types::API_ADMIN_TEAMS), Vec::new()), tr("Đã xoá nhóm"));
    }

    pub fn admin_set_member(&self, s: &ServerSettings, team: i64, user: i64, role: api_types::Role) {
        let path = format!("{}/{team}/members/{user}", api_types::API_ADMIN_TEAMS);
        self.admin_done(s.json(ehttp::Method::PUT, &path, &api_types::SetMember { role }), tr("Đã cập nhật thành viên"));
    }

    pub fn team_set_member(&self, s: &ServerSettings, team: i64, user: i64, role: api_types::Role) {
        let path = format!("{}/{team}/members/{user}", api_types::API_TEAMS);
        self.team_done(s.json(ehttp::Method::PUT, &path, &api_types::SetMember { role }), tr("Đã cập nhật nhóm"));
    }

    pub fn team_remove_member(&self, s: &ServerSettings, team: i64, user: i64) {
        let path = format!("{}/{team}/members/{user}", api_types::API_TEAMS);
        self.team_done(s.request("DELETE", &path, Vec::new()), tr("Đã bỏ khỏi nhóm"));
    }

    fn team_done(&self, req: ehttp::Request, what: &str) {
        let io = self.clone();
        let what = what.to_owned();
        ehttp::fetch(req, move |r| io.send(IoEvent::Done { what: Action::Team(what), result: parse_empty(r) }));
    }

    pub fn shared_items(&self, s: &ServerSettings, project: i64) {
        let io = self.clone();
        let path = format!("{}/{project}/items", api_types::API_PROJECTS);
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| io.send(IoEvent::SharedItems(project, parse_json(r))));
    }

    pub fn create_item(&self, s: &ServerSettings, project: i64, kind: &str, scope: &str, data: serde_json::Value, local: u64) {
        let io = self.clone();
        let path = format!("{}/{project}/items", api_types::API_PROJECTS);
        let body = api_types::NewSharedItem { kind: kind.to_owned(), scope: scope.to_owned(), data };
        ehttp::fetch(s.json(ehttp::Method::POST, &path, &body), move |r| {
            io.send(IoEvent::SharedCreated { project, local, result: parse_json(r) })
        });
    }

    pub fn update_item(&self, s: &ServerSettings, project: i64, id: i64, data: &serde_json::Value) {
        let io = self.clone();
        let path = format!("{}/{project}/items/{id}", api_types::API_PROJECTS);
        let body = api_types::UpdateSharedItem { data: data.clone() };
        ehttp::fetch(s.json(ehttp::Method::PUT, &path, &body), move |r| io.send(IoEvent::SharedUpdated(project, parse_json(r))));
    }

    pub fn reply_item(&self, s: &ServerSettings, project: i64, id: i64, text: &str) {
        let io = self.clone();
        let path = format!("{}/{project}/items/{id}/reply", api_types::API_PROJECTS);
        let body = api_types::NoteReplyRequest { text: text.to_owned() };
        ehttp::fetch(s.json(ehttp::Method::POST, &path, &body), move |r| io.send(IoEvent::SharedUpdated(project, parse_json(r))));
    }

    pub fn delete_item(&self, s: &ServerSettings, project: i64, id: i64) {
        let io = self.clone();
        let path = format!("{}/{project}/items/{id}", api_types::API_PROJECTS);
        ehttp::fetch(s.request("DELETE", &path, Vec::new()), move |r| {
            if let Err(e) = parse_empty(r) {
                io.send(IoEvent::Error(trf!("Không xoá được trên server: {e}"; e = e)));
            }
        });
    }

    pub fn get_layout(&self, s: &ServerSettings, project: i64) {
        let io = self.clone();
        let path = format!("{}/{project}/layout", api_types::API_PROJECTS);
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| io.send(IoEvent::SharedLayout(project, parse_json(r))));
    }

    pub fn put_layout(&self, s: &ServerSettings, project: i64, data: &serde_json::Value) {
        let io = self.clone();
        let path = format!("{}/{project}/layout", api_types::API_PROJECTS);
        ehttp::fetch(s.json(ehttp::Method::PUT, &path, data), move |r| io.send(IoEvent::SharedLayout(project, parse_json(r))));
    }

    pub fn admin_remove_member(&self, s: &ServerSettings, team: i64, user: i64) {
        let path = format!("{}/{team}/members/{user}", api_types::API_ADMIN_TEAMS);
        self.admin_done(s.request("DELETE", &path, Vec::new()), tr("Đã bỏ thành viên"));
    }

    // ---- Thành viên dự án (Quản lý dự án) ----

    pub fn project_members(&self, s: &ServerSettings, project: i64) {
        let io = self.clone();
        let path = format!("{}/{project}/members", api_types::API_PROJECTS);
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| io.send(IoEvent::Members(project, parse_json(r))));
    }

    pub fn set_project_member(&self, s: &ServerSettings, project: i64, m: &api_types::SetProjectMember) {
        let io = self.clone();
        let path = format!("{}/{project}/members", api_types::API_PROJECTS);
        ehttp::fetch(s.json(ehttp::Method::PUT, &path, m), move |r| io.send(IoEvent::Members(project, parse_json(r))));
    }

    pub fn remove_project_member(&self, s: &ServerSettings, project: i64, user: Option<i64>, team: Option<i64>) {
        let io = self.clone();
        let q = match (user, team) {
            (Some(u), _) => format!("user={u}"),
            (_, Some(t)) => format!("team={t}"),
            _ => return,
        };
        let path = format!("{}/{project}/members?{q}", api_types::API_PROJECTS);
        ehttp::fetch(s.request("DELETE", &path, Vec::new()), move |r| io.send(IoEvent::Members(project, parse_json(r))));
    }

    /// Quyền theo thư mục (Quản lý dự án).
    pub fn folder_grants(&self, s: &ServerSettings, project: i64) {
        let io = self.clone();
        let path = format!("{}/{project}/access", api_types::API_PROJECTS);
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| io.send(IoEvent::FolderGrants(project, parse_json(r))));
    }

    pub fn set_folder_grant(&self, s: &ServerSettings, project: i64, g: &api_types::FolderGrant) {
        let io = self.clone();
        let path = format!("{}/{project}/access", api_types::API_PROJECTS);
        ehttp::fetch(s.json(ehttp::Method::PUT, &path, g), move |r| io.send(IoEvent::FolderGrants(project, parse_json(r))));
    }

    pub fn people(&self, s: &ServerSettings) {
        let io = self.clone();
        ehttp::fetch(s.request("GET", api_types::API_PEOPLE, Vec::new()), move |r| io.send(IoEvent::People(parse_json(r))));
    }

    pub fn lookup_person(&self, s: &ServerSettings, project: i64, username: &str) {
        let io = self.clone();
        let path = format!("{}?username={}", api_types::API_PEOPLE_LOOKUP, api_types::encode_path(username.trim()));
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| io.send(IoEvent::Lookup(project, parse_json(r))));
    }

    // ---- Công ty ----

    pub fn admin_companies(&self, s: &ServerSettings) {
        let io = self.clone();
        ehttp::fetch(s.request("GET", api_types::API_ADMIN_COMPANIES, Vec::new()), move |r| io.send(IoEvent::Companies(parse_json(r))));
    }

    pub fn admin_create_company(&self, s: &ServerSettings, c: &api_types::NewCompany) {
        self.admin_done(s.json(ehttp::Method::POST, api_types::API_ADMIN_COMPANIES, c), tr("Đã tạo công ty"));
    }

    pub fn admin_update_company(&self, s: &ServerSettings, id: i64, c: &api_types::UpdateCompany) {
        let path = format!("{}/{id}", api_types::API_ADMIN_COMPANIES);
        self.admin_done(s.json(ehttp::Method::PATCH, &path, c), tr("Đã lưu công ty"));
    }

    pub fn admin_delete_company(&self, s: &ServerSettings, id: i64) {
        self.admin_done(s.request("DELETE", &format!("{}/{id}", api_types::API_ADMIN_COMPANIES), Vec::new()), tr("Đã xoá công ty"));
    }

    fn company_req(&self, req: ehttp::Request) {
        let io = self.clone();
        ehttp::fetch(req, move |r| io.send(IoEvent::Company(parse_json(r))));
    }

    pub fn company(&self, s: &ServerSettings, id: i64) {
        self.company_req(s.request("GET", &format!("{}/{id}", api_types::API_COMPANIES), Vec::new()));
    }

    pub fn company_add(&self, s: &ServerSettings, id: i64, m: &api_types::AddCompanyMember) {
        self.company_req(s.json(ehttp::Method::POST, &format!("{}/{id}/members", api_types::API_COMPANIES), m));
    }

    pub fn company_set(&self, s: &ServerSettings, id: i64, user: i64, m: &api_types::SetCompanyMember) {
        self.company_req(s.json(ehttp::Method::PATCH, &format!("{}/{id}/members/{user}", api_types::API_COMPANIES), m));
    }

    pub fn company_remove(&self, s: &ServerSettings, id: i64, user: i64) {
        self.company_req(s.request("DELETE", &format!("{}/{id}/members/{user}", api_types::API_COMPANIES), Vec::new()));
    }

    pub fn company_team(&self, s: &ServerSettings, id: i64, name: &str) {
        let body = api_types::NewTeam { name: name.trim().to_owned() };
        self.company_req(s.json(ehttp::Method::POST, &format!("{}/{id}/teams", api_types::API_COMPANIES), &body));
    }
}

fn path_name(key: &str) -> String {
    let (_, path) = split_remote(key);
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_keys_roundtrip() {
        let mut s = ServerSettings { base_url: String::new(), token: String::new(), project: 7, accounts: true };
        assert_eq!(remote_key(&s, "a/b.ifc"), "7:a/b.ifc");
        assert_eq!(split_remote("7:a/b.ifc"), (Some(7), "a/b.ifc"));
        assert_eq!(path_name("7:a/b.ifc"), "b.ifc");
        s.accounts = false;
        assert_eq!(remote_key(&s, "a/b.ifc"), "a/b.ifc");
        assert_eq!(split_remote("a/b.ifc"), (None, "a/b.ifc"));
    }
}


impl Io {
    pub fn get_erection(&self, s: &ServerSettings, project: i64) {
        let io = self.clone();
        let path = format!("{}/{project}/erection", api_types::API_PROJECTS);
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| io.send(IoEvent::Erection(project, parse_json(r))));
    }

    pub fn set_erection(&self, s: &ServerSettings, project: i64, body: &api_types::SetErection) {
        let io = self.clone();
        let path = format!("{}/{project}/erection", api_types::API_PROJECTS);
        ehttp::fetch(s.json(ehttp::Method::POST, &path, body), move |r| io.send(IoEvent::Erection(project, parse_json(r))));
    }

    pub fn list_shares(&self, s: &ServerSettings, project: i64) {
        let io = self.clone();
        let path = format!("{}/{project}/shares", api_types::API_PROJECTS);
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| io.send(IoEvent::Shares(project, parse_json(r))));
    }

    pub fn create_share(&self, s: &ServerSettings, project: i64, label: &str, days: u32) {
        let (io, s2) = (self.clone(), s.clone());
        let path = format!("{}/{project}/shares", api_types::API_PROJECTS);
        let body = api_types::NewShare { label: label.to_owned(), days };
        ehttp::fetch(s.json(ehttp::Method::POST, &path, &body), move |r| match parse_json::<api_types::ShareLink>(r) {
            Ok(_) => io.list_shares(&s2, project),
            Err(e) => io.send(IoEvent::Error(e)),
        });
    }

    pub fn delete_share(&self, s: &ServerSettings, project: i64, token: &str) {
        let (io, s2) = (self.clone(), s.clone());
        let path = format!("{}/{project}/shares/{token}", api_types::API_PROJECTS);
        ehttp::fetch(s.request("DELETE", &path, Vec::new()), move |r| match check(r) {
            Ok(()) => io.list_shares(&s2, project),
            Err(e) => io.send(IoEvent::Error(e)),
        });
    }

    pub fn list_tokens(&self, s: &ServerSettings) {
        let io = self.clone();
        ehttp::fetch(s.request("GET", api_types::API_TOKENS, Vec::new()), move |r| io.send(IoEvent::Tokens(parse_json(r), None)));
    }

    pub fn create_token(&self, s: &ServerSettings, name: &str) {
        let (io, s2) = (self.clone(), s.clone());
        let body = api_types::NewApiToken { name: name.to_owned() };
        ehttp::fetch(s.json(ehttp::Method::POST, api_types::API_TOKENS, &body), move |r| match parse_json::<api_types::CreatedApiToken>(r) {
            Ok(t) => {
                let io2 = io.clone();
                ehttp::fetch(s2.request("GET", api_types::API_TOKENS, Vec::new()), move |r| io2.send(IoEvent::Tokens(parse_json(r), Some(t))));
            }
            Err(e) => io.send(IoEvent::Error(e)),
        });
    }

    pub fn delete_token(&self, s: &ServerSettings, id: i64) {
        let (io, s2) = (self.clone(), s.clone());
        let path = format!("{}/{id}", api_types::API_TOKENS);
        ehttp::fetch(s.request("DELETE", &path, Vec::new()), move |r| match check(r) {
            Ok(()) => io.list_tokens(&s2),
            Err(e) => io.send(IoEvent::Error(e)),
        });
    }

    pub fn data_index(&self, s: &ServerSettings, project: i64) {
        let io = self.clone();
        let path = format!("{}/{project}/data", api_types::API_PROJECTS);
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| io.send(IoEvent::DataIndex(project, parse_json(r))));
    }

    /// Gửi bảng thuộc tính (đã nén gzip) của file `path`: bản JSON rồi bản CSV.
    #[allow(clippy::too_many_arguments)]
    pub fn put_data(&self, s: &ServerSettings, key: String, path: &str, size: u64, modified: Option<u64>, rows: u64, json_gz: Vec<u8>, csv_gz: Vec<u8>) {
        let base = format!("{}/{}/data/{}", api_types::API_PROJECTS, s.project, api_types::encode_path(path));
        let q = |fmt: &str| {
            let m = modified.map(|m| format!("&modified={m}")).unwrap_or_default();
            format!("{base}?format={fmt}&size={size}&rows={rows}{m}")
        };
        let (io, s2, csv_url) = (self.clone(), s.clone(), q("csv"));
        ehttp::fetch(s.request("PUT", &q("json"), json_gz), move |r| match check(r) {
            Ok(()) => {
                let io2 = io.clone();
                ehttp::fetch(s2.request("PUT", &csv_url, csv_gz), move |r| io2.send(IoEvent::DataUploaded { key, result: check(r) }));
            }
            Err(e) => io.send(IoEvent::DataUploaded { key, result: Err(e) }),
        });
    }
}

/// Header server trả kèm hình dựng sẵn: dung lượng file IFC gốc.
const GEOMETRY_SIZE_HEADER: &str = "x-ifc-size";

fn geometry_path(s: &ServerSettings, path: &str) -> String {
    format!("{}/{}/geometry/{}", api_types::API_PROJECTS, s.project, api_types::encode_path(path))
}

impl Io {
    /// Gửi hình đã dựng của file NAS `path` (dung lượng IFC `size`) lên server, để người sau mở
    /// ngay. `body`: [`ifc_core::cache::encode_body`]. `check_first`: hỏi server trước, đã có thì
    /// thôi. Chạy nền, lỗi chỉ ghi log (không ảnh hưởng việc xem).
    pub fn put_geometry(&self, s: &ServerSettings, path: &str, size: usize, body: Vec<u8>, check_first: bool) {
        if !s.accounts {
            return;
        }
        let base = geometry_path(s, path);
        let v = ifc_core::cache::VERSION;
        let put_url = format!("{base}?v={v}&size={size}");
        let s2 = s.clone();
        let upload = move |body: Vec<u8>| {
            compress_geometry(body, move |data: Vec<u8>| {
                let n = data.len();
                ehttp::fetch(s2.request("PUT", &put_url, data), move |r| match check(r) {
                    Ok(()) => log::info!("đã gửi hình dựng sẵn ({:.1} MB)", n as f64 / 1e6),
                    Err(e) => log::warn!("không gửi được hình dựng sẵn: {e}"),
                });
            });
        };
        if !check_first {
            return upload(body);
        }
        ehttp::fetch(s.request("GET", &format!("{base}?v={v}&check=true"), Vec::new()), move |r| {
            if matches!(&r, Ok(r) if r.status == 404) {
                upload(body);
            }
        });
    }
}

/// Nén hình đã dựng rồi gọi `done`. Native: ngay trên luồng gọi (luồng nền của ehttp / app).
#[cfg(not(target_arch = "wasm32"))]
fn compress_geometry(body: Vec<u8>, done: impl FnOnce(Vec<u8>) + Send + 'static) {
    std::thread::spawn(move || {
        use std::io::Write;
        let mut z = ifc_core::cache::compressor();
        if z.write_all(&body).is_ok() {
            if let Ok(data) = z.finish() {
                done(data);
            }
        }
    });
}

/// Web: nén từng đoạn 1 MB, nhường trình duyệt giữa các đoạn để giao diện không bị đứng.
#[cfg(target_arch = "wasm32")]
fn compress_geometry(body: Vec<u8>, done: impl FnOnce(Vec<u8>) + 'static) {
    wasm_bindgen_futures::spawn_local(async move {
        use std::io::Write;
        let mut z = ifc_core::cache::compressor();
        for chunk in body.chunks(1 << 20) {
            if z.write_all(chunk).is_err() {
                return;
            }
            crate::loader::yield_now().await;
        }
        if let Ok(data) = z.finish() {
            done(data);
        }
    });
}

/// Lỗi HTTP của một thao tác không trả dữ liệu.
fn check(r: Result<ehttp::Response, String>) -> Result<(), String> {
    let r = r?;
    if r.ok {
        return Ok(());
    }
    let msg = serde_json::from_slice::<api_types::ApiError>(&r.bytes).map(|e| crate::i18n::tr_dyn(&e.error)).unwrap_or(r.status_text);
    Err(format!("HTTP {}: {msg}", r.status))
}

fn jpeg_request(s: &ServerSettings, method: &str, path: &str, jpeg: Vec<u8>) -> ehttp::Request {
    let mut req = s.request(method, path, jpeg);
    req.headers.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
    req.headers.insert("Content-Type", "image/jpeg");
    req
}

/// Dashboard công ty: ảnh công trường, ảnh view lớn, cài đặt dashboard, link dashboard.
impl Io {
    pub fn list_photos(&self, s: &ServerSettings, project: i64) {
        let io = self.clone();
        let path = format!("{}/{project}/photos", api_types::API_PROJECTS);
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| io.send(IoEvent::Photos(project, parse_json(r))));
    }

    pub fn photo(&self, s: &ServerSettings, project: i64, id: i64, thumb: bool) {
        let io = self.clone();
        let path = format!("{}/{project}/photos/{id}{}", api_types::API_PROJECTS, if thumb { "?thumb=1" } else { "" });
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| {
            let result = r.and_then(|r| if r.ok { Ok(r.bytes) } else { Err(format!("HTTP {}", r.status)) });
            io.send(IoEvent::Photo { project, id, thumb, result })
        });
    }

    /// Gửi ảnh lớn rồi ảnh nhỏ của một ảnh công trường.
    pub fn upload_photo(&self, s: &ServerSettings, project: i64, name: &str, size: [u32; 2], full: Vec<u8>, thumb: Vec<u8>) {
        let (io, s2) = (self.clone(), s.clone());
        let enc: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        let path = format!("{}/{project}/photos?name={enc}&w={}&h={}", api_types::API_PROJECTS, size[0], size[1]);
        ehttp::fetch(jpeg_request(s, "POST", &path, full), move |r| match parse_json::<api_types::PhotoInfo>(r) {
            Ok(p) => {
                let path = format!("{}/{project}/photos/{}/thumb", api_types::API_PROJECTS, p.id);
                let io2 = io.clone();
                ehttp::fetch(jpeg_request(&s2, "PUT", &path, thumb), move |r| io2.send(IoEvent::PhotoUploaded(project, parse_empty(r))));
            }
            Err(e) => io.send(IoEvent::PhotoUploaded(project, Err(e))),
        });
    }

    pub fn delete_photo(&self, s: &ServerSettings, project: i64, id: i64) {
        let (io, s2) = (self.clone(), s.clone());
        let path = format!("{}/{project}/photos/{id}", api_types::API_PROJECTS);
        ehttp::fetch(s.request("DELETE", &path, Vec::new()), move |r| match parse_empty(r) {
            Ok(()) => io.list_photos(&s2, project),
            Err(e) => io.send(IoEvent::Error(e)),
        });
    }

    /// Ảnh lớn của view (cho dashboard); lỗi chỉ ghi log (view vẫn lưu bình thường).
    pub fn put_view_image(&self, s: &ServerSettings, project: i64, key: &str, jpeg: Vec<u8>) {
        let path = format!("{}/{project}/view-images/{key}", api_types::API_PROJECTS);
        ehttp::fetch(jpeg_request(s, "PUT", &path, jpeg), move |r| {
            if let Err(e) = parse_empty(r) {
                log::warn!("không gửi được ảnh lớn của view: {e}");
            }
        });
    }

    pub fn project_dash(&self, s: &ServerSettings, project: i64) {
        let io = self.clone();
        let path = format!("{}/{project}/dashboard", api_types::API_PROJECTS);
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| io.send(IoEvent::ProjectDash(project, parse_json(r))));
    }

    pub fn set_project_dash(&self, s: &ServerSettings, project: i64, d: &api_types::ProjectDashboard) {
        let io = self.clone();
        let path = format!("{}/{project}/dashboard", api_types::API_PROJECTS);
        ehttp::fetch(s.json(ehttp::Method::PUT, &path, d), move |r| io.send(IoEvent::ProjectDash(project, parse_json(r))));
    }

    pub fn dash_links(&self, s: &ServerSettings, company: i64) {
        let io = self.clone();
        let path = format!("{}/{company}/dashboards", api_types::API_COMPANIES);
        ehttp::fetch(s.request("GET", &path, Vec::new()), move |r| io.send(IoEvent::DashLinks(company, parse_json(r))));
    }

    pub fn create_dash_link(&self, s: &ServerSettings, company: i64, label: &str) {
        let (io, s2) = (self.clone(), s.clone());
        let path = format!("{}/{company}/dashboards", api_types::API_COMPANIES);
        let body = api_types::NewDashboardLink { label: label.to_owned() };
        ehttp::fetch(s.json(ehttp::Method::POST, &path, &body), move |r| match parse_json::<api_types::DashboardLink>(r) {
            Ok(_) => io.dash_links(&s2, company),
            Err(e) => io.send(IoEvent::Error(e)),
        });
    }

    pub fn delete_dash_link(&self, s: &ServerSettings, company: i64, token: &str) {
        let (io, s2) = (self.clone(), s.clone());
        let path = format!("{}/{company}/dashboards/{token}", api_types::API_COMPANIES);
        ehttp::fetch(s.request("DELETE", &path, Vec::new()), move |r| match parse_empty(r) {
            Ok(()) => io.dash_links(&s2, company),
            Err(e) => io.send(IoEvent::Error(e)),
        });
    }
}
