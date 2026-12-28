//! Kho dữ liệu trong máy của bản desktop (dùng offline).
//!
//! - File IFC mở từ ổ đĩa được **chép** vào kho (`local/`), không dựa vào đường dẫn gốc: người dùng
//!   có xoá hay dời file gốc thì mô hình vẫn còn.
//! - File của dự án trên NAS được giữ một bản trong kho (`servers/<server>/<dự án>/files/…`) mỗi khi
//!   tải về, kèm kích thước và ngày sửa trên NAS để biết bản trong máy còn mới không. Không có mạng
//!   thì mở bản trong kho.
//! - File import lúc không có mạng nằm trong kho với dấu "chờ tải lên"; có mạng lại thì gửi lên NAS.
//! - Tài khoản và danh sách dự án lần đăng nhập gần nhất được nhớ để mở dự án khi offline.
//!
//! Thư mục kho: Windows `%LOCALAPPDATA%\IFC Viewer\data`, macOS `~/Library/Application Support/IFC
//! Viewer/data`, Linux `$XDG_DATA_HOME/ifc-viewer/data`; biến môi trường `IFC_VIEWER_DATA` thay được.
//! Bản web không có kho (mọi hàm trả về rỗng).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Một file NAS có bản trong máy.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteEntry {
    /// Đường dẫn trong dự án (`a/b.ifc`).
    pub path: String,
    pub name: String,
    /// Kích thước bản trong máy.
    pub size: u64,
    /// Kích thước và ngày sửa của bản trên NAS lúc tải về (để biết còn mới không).
    #[serde(default)]
    pub server_size: Option<u64>,
    #[serde(default)]
    pub server_modified: Option<u64>,
    /// Import lúc không có mạng: chưa có trên NAS, cần tải lên.
    #[serde(default)]
    pub pending_upload: bool,
}

impl RemoteEntry {
    /// Bản trong máy trùng với bản đang có trên NAS (theo kích thước + ngày sửa).
    pub fn matches(&self, f: &api_types::FileEntry) -> bool {
        !self.pending_upload && self.server_size == Some(f.size) && self.server_modified == f.modified
    }
}

/// Một file mở từ ổ đĩa, đã chép vào kho.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalEntry {
    pub id: String,
    pub name: String,
    pub size: u64,
}

/// Lần đăng nhập gần nhất trên một server (để mở dự án khi offline).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Account {
    pub me: api_types::Me,
    pub projects: Vec<api_types::ProjectInfo>,
    /// Dự án luôn giữ bản mới nhất của mọi file trong máy.
    #[serde(default)]
    pub pinned: BTreeSet<i64>,
}

/// Ghi chú, view và cây thư mục dùng chung của dự án, bản server gần nhất (để xem khi offline).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SharedCache {
    #[serde(default)]
    pub items: Vec<api_types::SharedItem>,
    #[serde(default)]
    pub layout: Option<api_types::ProjectLayout>,
}

/// Một thay đổi làm lúc offline, chờ gửi lên server.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum OutOp {
    /// Mục mới. `fake`: id tạm (âm) dùng trong máy tới khi server cấp id thật.
    Create { fake: i64, kind: String, scope: String, data: serde_json::Value },
    Update { id: i64, data: serde_json::Value },
    Delete { id: i64 },
    Reply { id: i64, text: String },
}

/// Hàng chờ thay đổi lúc offline của một dự án.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Outbox {
    #[serde(default)]
    pub ops: Vec<OutOp>,
    /// Cây thư mục Directory sửa lúc offline.
    #[serde(default)]
    pub layout: Option<serde_json::Value>,
    #[serde(default)]
    next_fake: i64,
}

impl Outbox {
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty() && self.layout.is_none()
    }

    /// Thêm mục mới; trả về id tạm (âm).
    pub fn create(&mut self, kind: &str, scope: &str, data: serde_json::Value) -> i64 {
        self.next_fake = self.next_fake.min(0) - 1;
        let fake = self.next_fake;
        self.ops.push(OutOp::Create { fake, kind: kind.to_owned(), scope: scope.to_owned(), data });
        fake
    }

    /// Sửa mục `id` (mục mới tạo lúc offline: sửa thẳng nội dung sẽ tạo).
    pub fn update(&mut self, id: i64, new: serde_json::Value) {
        for op in &mut self.ops {
            if let OutOp::Create { fake, data, .. } = op {
                if *fake == id {
                    *data = new;
                    return;
                }
            }
        }
        self.ops.retain(|op| !matches!(op, OutOp::Update { id: i, .. } if *i == id));
        self.ops.push(OutOp::Update { id, data: new });
    }

    pub fn delete(&mut self, id: i64) {
        let created_here = self.ops.iter().any(|op| matches!(op, OutOp::Create { fake, .. } if *fake == id));
        self.ops.retain(|op| match op {
            OutOp::Create { fake, .. } => *fake != id,
            OutOp::Update { id: i, .. } | OutOp::Reply { id: i, .. } => *i != id,
            OutOp::Delete { .. } => true,
        });
        if !created_here {
            self.ops.push(OutOp::Delete { id });
        }
    }

    /// Trả lời ghi chú đã có trên server. Ghi chú mới tạo lúc offline chưa trả lời được (false).
    pub fn reply(&mut self, id: i64, text: &str) -> bool {
        if id < 0 {
            return false;
        }
        self.ops.push(OutOp::Reply { id, text: text.to_owned() });
        true
    }

    /// Áp hàng chờ lên danh sách của server (để hiện đúng khi offline).
    /// `me`: (id, tên hiển thị) của người đang đăng nhập; `now`: giờ unix.
    pub fn apply(&self, items: &mut Vec<api_types::SharedItem>, me: (i64, &str), now: i64) {
        for op in &self.ops {
            match op {
                OutOp::Create { fake, kind, scope, data } => items.push(api_types::SharedItem {
                    id: *fake,
                    kind: kind.clone(),
                    scope: scope.clone(),
                    data: data.clone(),
                    author_id: me.0,
                    author: me.1.to_owned(),
                    created: now,
                    updated: now,
                }),
                OutOp::Update { id, data } => {
                    if let Some(it) = items.iter_mut().find(|it| it.id == *id) {
                        // Câu trả lời do server giữ: không mất khi sửa nội dung.
                        let replies = it.data.get("replies").cloned();
                        it.data = data.clone();
                        if let (Some(r), Some(o)) = (replies, it.data.as_object_mut()) {
                            o.insert("replies".into(), r);
                        }
                        it.updated = now;
                    }
                }
                OutOp::Delete { id } => items.retain(|it| it.id != *id),
                OutOp::Reply { id, text } => {
                    if let Some(o) = items.iter_mut().find(|it| it.id == *id).and_then(|it| it.data.as_object_mut()) {
                        let list = o.entry("replies").or_insert_with(|| serde_json::Value::Array(Vec::new()));
                        if let Some(a) = list.as_array_mut() {
                            a.push(serde_json::json!({"author": me.1, "time": now, "text": text}));
                        }
                    }
                }
            }
        }
    }
}

/// Dự án chỉ có trong máy (bản desktop), thuộc về một tài khoản.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalProject {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub created: i64,
}

#[derive(Clone, Default)]
pub struct Store {
    root: Option<PathBuf>,
}

/// Thư mục dữ liệu mặc định của hệ điều hành.
#[cfg(not(target_arch = "wasm32"))]
fn default_root() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("IFC_VIEWER_DATA").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("IFC Viewer"))
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/IFC Viewer"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .map(|p| p.join("ifc-viewer"))
    };
    base.map(|b| b.join("data"))
}

/// Tên thư mục an toàn cho địa chỉ server (`http://nas:8080` → `http_nas_8080`).
pub fn slug(s: &str) -> String {
    let mut out: String = s
        .trim()
        .trim_end_matches('/')
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' })
        .collect();
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    let out = out.trim_matches(|c| c == '_' || c == '.').chars().take(80).collect::<String>();
    if out.is_empty() { "server".into() } else { out }
}

/// Đường dẫn tương đối hợp lệ để ghi vào kho (không thoát ra ngoài, không file ẩn).
fn safe_rel(rel: &str) -> Option<PathBuf> {
    let mut p = PathBuf::new();
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.starts_with('.') || part.contains(['\\', ':', '\0']) {
            return None;
        }
        p.push(part);
    }
    (!p.as_os_str().is_empty()).then_some(p)
}

/// Mã của file trong kho, theo nội dung (cùng file mở hai lần chỉ chép một lần).
pub fn content_id(bytes: &[u8]) -> String {
    use std::hash::Hasher;
    let mut h = rustc_hash::FxHasher::default();
    h.write(bytes);
    format!("{:016x}{:08x}", h.finish(), bytes.len() as u32)
}

/// Ghi file "nguyên khối": ghi ra file tạm rồi đổi tên.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("part{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn read_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_json<T: Serialize>(path: &Path, v: &T) {
    if let Ok(b) = serde_json::to_vec_pretty(v) {
        if let Err(e) = write_atomic(path, &b) {
            log::warn!("không ghi được {}: {e}", path.display());
        }
    }
}

impl Store {
    /// Kho mặc định (bản desktop). Bản web: kho rỗng.
    pub fn open() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let root = default_root();
            if let Some(r) = &root {
                if let Err(e) = std::fs::create_dir_all(r) {
                    log::warn!("không tạo được thư mục dữ liệu {}: {e}", r.display());
                    return Self { root: None };
                }
            }
            Self { root }
        }
        #[cfg(target_arch = "wasm32")]
        Self { root: None }
    }

    /// Kho ở thư mục `root` (dùng cho test).
    pub fn at(root: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&root);
        Self { root: Some(root) }
    }

    pub fn enabled(&self) -> bool {
        self.root.is_some()
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    // -----------------------------------------------------------------------
    // File mở từ ổ đĩa
    // -----------------------------------------------------------------------

    fn local_dir(&self) -> Option<PathBuf> {
        Some(self.root.as_ref()?.join("local"))
    }

    fn local_index(&self) -> BTreeMap<String, LocalEntry> {
        self.local_dir().map(|d| read_json(&d.join("index.json"))).unwrap_or_default()
    }

    /// Chép file vào kho. Trả về mã file trong kho.
    pub fn put_local(&self, name: &str, bytes: &[u8]) -> Option<String> {
        let dir = self.local_dir()?;
        let id = content_id(bytes);
        let path = dir.join(format!("{id}.ifc"));
        if !path.is_file() || std::fs::metadata(&path).map(|m| m.len()).ok() != Some(bytes.len() as u64) {
            if let Err(e) = write_atomic(&path, bytes) {
                log::warn!("không chép được {name} vào kho: {e}");
                return None;
            }
        }
        let mut idx = self.local_index();
        idx.insert(id.clone(), LocalEntry { id: id.clone(), name: name.to_owned(), size: bytes.len() as u64 });
        write_json(&dir.join("index.json"), &idx);
        Some(id)
    }

    pub fn read_local(&self, id: &str) -> Option<Vec<u8>> {
        if !id.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        std::fs::read(self.local_dir()?.join(format!("{id}.ifc"))).ok()
    }

    pub fn local_entry(&self, id: &str) -> Option<LocalEntry> {
        self.local_index().get(id).cloned()
    }

    /// Xoá file khỏi kho.
    pub fn remove_local(&self, id: &str) {
        let Some(dir) = self.local_dir() else { return };
        if !id.chars().all(|c| c.is_ascii_hexdigit()) {
            return;
        }
        let _ = std::fs::remove_file(dir.join(format!("{id}.ifc")));
        let mut idx = self.local_index();
        if idx.remove(id).is_some() {
            write_json(&dir.join("index.json"), &idx);
        }
    }

    // -----------------------------------------------------------------------
    // Dự án trong máy (của một tài khoản; không lên server)
    // -----------------------------------------------------------------------

    fn user_dir(&self, base_url: &str, user: i64) -> Option<PathBuf> {
        Some(self.server_dir(base_url)?.join(format!("u{user}")))
    }

    pub fn local_projects(&self, base_url: &str, user: i64) -> Vec<LocalProject> {
        self.user_dir(base_url, user).map(|d| read_json(&d.join("local-projects.json"))).unwrap_or_default()
    }

    pub fn create_local_project(&self, base_url: &str, user: i64, name: &str, now: i64) -> Option<LocalProject> {
        let d = self.user_dir(base_url, user)?;
        let mut list = self.local_projects(base_url, user);
        let id = list.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        let p = LocalProject { id, name: name.trim().to_owned(), created: now };
        list.push(p.clone());
        write_json(&d.join("local-projects.json"), &list);
        Some(p)
    }

    pub fn rename_local_project(&self, base_url: &str, user: i64, id: i64, name: &str) {
        let Some(d) = self.user_dir(base_url, user) else { return };
        let mut list = self.local_projects(base_url, user);
        if let Some(p) = list.iter_mut().find(|p| p.id == id) {
            p.name = name.trim().to_owned();
            write_json(&d.join("local-projects.json"), &list);
        }
    }

    /// Xoá dự án trong máy cùng các file chỉ nó dùng.
    pub fn delete_local_project(&self, base_url: &str, user: i64, id: i64) {
        let Some(d) = self.user_dir(base_url, user) else { return };
        let mut list = self.local_projects(base_url, user);
        list.retain(|p| p.id != id);
        write_json(&d.join("local-projects.json"), &list);
        let _ = std::fs::remove_file(d.join(format!("lp{id}.json")));
        self.gc_local();
    }

    /// Trạng thái file của dự án trong máy (do viewer định nghĩa).
    pub fn local_project_files<T: serde::de::DeserializeOwned + Default>(&self, base_url: &str, user: i64, id: i64) -> T {
        self.user_dir(base_url, user).map(|d| read_json(&d.join(format!("lp{id}.json")))).unwrap_or_default()
    }

    pub fn save_local_project_files<T: Serialize>(&self, base_url: &str, user: i64, id: i64, files: &T) {
        if let Some(d) = self.user_dir(base_url, user) {
            write_json(&d.join(format!("lp{id}.json")), files);
        }
    }

    /// Bỏ khỏi kho các file không còn dự án trong máy nào dùng.
    pub fn gc_local(&self) {
        let Some(root) = self.root.as_ref() else { return };
        let mut used = std::collections::HashSet::new();
        let servers = std::fs::read_dir(root.join("servers")).into_iter().flatten().flatten();
        for s in servers {
            for u in std::fs::read_dir(s.path()).into_iter().flatten().flatten() {
                if !u.file_name().to_str().is_some_and(|n| n.starts_with('u')) {
                    continue;
                }
                for f in std::fs::read_dir(u.path()).into_iter().flatten().flatten() {
                    if !f.file_name().to_str().is_some_and(|n| n.starts_with("lp") && n.ends_with(".json")) {
                        continue;
                    }
                    let v: serde_json::Value = read_json(&f.path());
                    for e in v.as_array().into_iter().flatten() {
                        if let Some(id) = e["stored"].as_str() {
                            used.insert(id.to_owned());
                        }
                    }
                }
            }
        }
        for id in self.local_index().into_keys().filter(|id| !used.contains(id)).collect::<Vec<_>>() {
            self.remove_local(&id);
        }
    }

    // -----------------------------------------------------------------------
    // File của dự án trên NAS
    // -----------------------------------------------------------------------

    fn server_dir(&self, base_url: &str) -> Option<PathBuf> {
        Some(self.root.as_ref()?.join("servers").join(slug(base_url)))
    }

    /// Thư mục của dự án (`None` = chế độ không tài khoản).
    fn project_dir(&self, base_url: &str, project: Option<i64>) -> Option<PathBuf> {
        let d = self.server_dir(base_url)?;
        Some(match project {
            Some(p) => d.join(format!("p{p}")),
            None => d.join("common"),
        })
    }

    fn remote_index(&self, base_url: &str, project: Option<i64>) -> BTreeMap<String, RemoteEntry> {
        self.project_dir(base_url, project).map(|d| read_json(&d.join("index.json"))).unwrap_or_default()
    }

    fn save_remote_index(&self, base_url: &str, project: Option<i64>, idx: &BTreeMap<String, RemoteEntry>) {
        if let Some(d) = self.project_dir(base_url, project) {
            write_json(&d.join("index.json"), idx);
        }
    }

    /// Giữ một bản của file NAS trong máy. `server`: (kích thước, ngày sửa) trên NAS nếu biết;
    /// `pending`: import lúc offline, chưa có trên NAS.
    pub fn put_remote(&self, base_url: &str, project: Option<i64>, path: &str, bytes: &[u8], server: Option<(u64, Option<u64>)>, pending: bool) -> bool {
        let (Some(dir), Some(rel)) = (self.project_dir(base_url, project), safe_rel(path)) else { return false };
        if let Err(e) = write_atomic(&dir.join("files").join(rel), bytes) {
            log::warn!("không lưu được {path} vào kho: {e}");
            return false;
        }
        let mut idx = self.remote_index(base_url, project);
        let name = path.rsplit('/').next().unwrap_or(path).to_owned();
        idx.insert(
            path.to_owned(),
            RemoteEntry {
                path: path.to_owned(),
                name,
                size: bytes.len() as u64,
                server_size: server.map(|s| s.0),
                server_modified: server.and_then(|s| s.1),
                pending_upload: pending,
            },
        );
        self.save_remote_index(base_url, project, &idx);
        true
    }

    /// Đã tải lên NAS xong: bỏ dấu chờ, ghi kích thước / ngày sửa trên NAS.
    pub fn mark_uploaded(&self, base_url: &str, project: Option<i64>, f: &api_types::FileEntry) {
        let mut idx = self.remote_index(base_url, project);
        if let Some(e) = idx.get_mut(&f.path) {
            e.pending_upload = false;
            e.server_size = Some(f.size);
            e.server_modified = f.modified;
            self.save_remote_index(base_url, project, &idx);
        }
    }

    pub fn remote_entry(&self, base_url: &str, project: Option<i64>, path: &str) -> Option<RemoteEntry> {
        self.remote_index(base_url, project).get(path).cloned()
    }

    pub fn read_remote(&self, base_url: &str, project: Option<i64>, path: &str) -> Option<Vec<u8>> {
        let (dir, rel) = (self.project_dir(base_url, project)?, safe_rel(path)?);
        self.remote_index(base_url, project).get(path)?;
        std::fs::read(dir.join("files").join(rel)).ok()
    }

    /// Mọi file của dự án có bản trong máy.
    pub fn remote_entries(&self, base_url: &str, project: Option<i64>) -> Vec<RemoteEntry> {
        let dir = self.project_dir(base_url, project);
        self.remote_index(base_url, project)
            .into_values()
            .filter(|e| {
                // Bỏ mục mà file đã mất (bị xoá tay trong thư mục kho).
                dir.as_ref().zip(safe_rel(&e.path)).is_some_and(|(d, r)| d.join("files").join(r).is_file())
            })
            .collect()
    }

    /// Bỏ bản trong máy của các file không còn trên NAS (không đụng file chờ tải lên).
    pub fn prune_remote(&self, base_url: &str, project: Option<i64>, listed: &[api_types::FileEntry]) {
        let Some(dir) = self.project_dir(base_url, project) else { return };
        let mut idx = self.remote_index(base_url, project);
        let before = idx.len();
        idx.retain(|path, e| {
            let keep = e.pending_upload || listed.iter().any(|f| &f.path == path);
            if !keep {
                if let Some(r) = safe_rel(path) {
                    let _ = std::fs::remove_file(dir.join("files").join(r));
                }
            }
            keep
        });
        if idx.len() != before {
            self.save_remote_index(base_url, project, &idx);
        }
    }

    // -----------------------------------------------------------------------
    // Ghi chú / view / cây thư mục dùng chung
    // -----------------------------------------------------------------------

    pub fn shared_cache(&self, base_url: &str, project: i64) -> SharedCache {
        self.project_dir(base_url, Some(project)).map(|d| read_json(&d.join("shared.json"))).unwrap_or_default()
    }

    pub fn save_shared_cache(&self, base_url: &str, project: i64, c: &SharedCache) {
        if let Some(d) = self.project_dir(base_url, Some(project)) {
            write_json(&d.join("shared.json"), c);
        }
    }

    /// Trạng thái lắp dựng của dự án, bản server gần nhất (để xem khi offline).
    pub fn erection_cache(&self, base_url: &str, project: i64) -> Vec<api_types::ErectionMark> {
        self.project_dir(base_url, Some(project)).map(|d| read_json(&d.join("erection.json"))).unwrap_or_default()
    }

    pub fn save_erection_cache(&self, base_url: &str, project: i64, marks: &[api_types::ErectionMark]) {
        if let Some(d) = self.project_dir(base_url, Some(project)) {
            write_json(&d.join("erection.json"), &marks);
        }
    }

    /// Đánh dấu lắp dựng làm lúc offline, theo thứ tự, chờ gửi lên server.
    pub fn erection_outbox(&self, base_url: &str, project: i64) -> Vec<api_types::SetErection> {
        self.project_dir(base_url, Some(project)).map(|d| read_json(&d.join("erection-outbox.json"))).unwrap_or_default()
    }

    pub fn save_erection_outbox(&self, base_url: &str, project: i64, ops: &[api_types::SetErection]) {
        let Some(d) = self.project_dir(base_url, Some(project)) else { return };
        let p = d.join("erection-outbox.json");
        if ops.is_empty() {
            let _ = std::fs::remove_file(p);
        } else {
            write_json(&p, &ops);
        }
    }

    pub fn outbox(&self, base_url: &str, project: i64) -> Outbox {
        self.project_dir(base_url, Some(project)).map(|d| read_json(&d.join("outbox.json"))).unwrap_or_default()
    }

    pub fn save_outbox(&self, base_url: &str, project: i64, o: &Outbox) {
        let Some(d) = self.project_dir(base_url, Some(project)) else { return };
        let p = d.join("outbox.json");
        if o.is_empty() {
            let _ = std::fs::remove_file(p);
        } else {
            write_json(&p, o);
        }
    }

    /// Xoá toàn bộ bản trong máy của một dự án.
    pub fn remove_project(&self, base_url: &str, project: Option<i64>) {
        if let Some(d) = self.project_dir(base_url, project) {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// Dung lượng bản trong máy của một dự án: (số file, byte).
    pub fn project_usage(&self, base_url: &str, project: Option<i64>) -> (usize, u64) {
        let list = self.remote_entries(base_url, project);
        (list.len(), list.iter().map(|e| e.size).sum())
    }

    /// Các dự án (của server) đang có bản trong máy.
    pub fn stored_projects(&self, base_url: &str) -> Vec<i64> {
        let Some(d) = self.server_dir(base_url) else { return Vec::new() };
        let Ok(rd) = std::fs::read_dir(d) else { return Vec::new() };
        rd.flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_prefix('p')?.parse().ok())
            .filter(|&p| !self.remote_entries(base_url, Some(p)).is_empty())
            .collect()
    }

    /// File chờ tải lên của mọi dự án trên server: (dự án, mục).
    pub fn pending_uploads(&self, base_url: &str) -> Vec<(Option<i64>, RemoteEntry)> {
        let mut out: Vec<(Option<i64>, RemoteEntry)> =
            self.remote_entries(base_url, None).into_iter().filter(|e| e.pending_upload).map(|e| (None, e)).collect();
        for p in self.stored_projects(base_url) {
            out.extend(self.remote_entries(base_url, Some(p)).into_iter().filter(|e| e.pending_upload).map(|e| (Some(p), e)));
        }
        out
    }

    // -----------------------------------------------------------------------
    // Tài khoản (để dùng offline)
    // -----------------------------------------------------------------------

    pub fn account(&self, base_url: &str) -> Option<Account> {
        let p = self.server_dir(base_url)?.join("account.json");
        serde_json::from_slice(&std::fs::read(p).ok()?).ok()
    }

    /// Nhớ người đăng nhập và danh sách dự án (giữ danh sách dự án ghim). Dự án không còn trong
    /// danh sách (bị xoá hoặc mất quyền) thì xoá luôn bản trong máy.
    pub fn save_account(&self, base_url: &str, me: &api_types::Me, projects: &[api_types::ProjectInfo]) {
        let Some(d) = self.server_dir(base_url) else { return };
        let old = self.account(base_url);
        // Người khác đăng nhập trên cùng máy: không dùng chung bản offline của người trước.
        let same_user = old.as_ref().is_some_and(|a| a.me.user.id == me.user.id);
        if !same_user {
            for p in self.stored_projects(base_url) {
                self.remove_project(base_url, Some(p));
            }
        } else {
            for p in self.stored_projects(base_url) {
                if !projects.iter().any(|x| x.id == p) {
                    self.remove_project(base_url, Some(p));
                }
            }
        }
        let pinned = old.filter(|_| same_user).map(|a| a.pinned).unwrap_or_default().into_iter().filter(|p| projects.iter().any(|x| x.id == *p)).collect();
        write_json(&d.join("account.json"), &Account { me: me.clone(), projects: projects.to_vec(), pinned });
    }

    /// Đăng xuất: quên tài khoản (bản trong máy không mở được khi offline nữa).
    pub fn forget_account(&self, base_url: &str) {
        if let Some(d) = self.server_dir(base_url) {
            let _ = std::fs::remove_file(d.join("account.json"));
        }
    }

    pub fn pinned(&self, base_url: &str, project: i64) -> bool {
        self.account(base_url).is_some_and(|a| a.pinned.contains(&project))
    }

    pub fn set_pinned(&self, base_url: &str, project: i64, on: bool) {
        let (Some(d), Some(mut a)) = (self.server_dir(base_url), self.account(base_url)) else { return };
        if on {
            a.pinned.insert(project);
        } else {
            a.pinned.remove(&project);
        }
        write_json(&d.join("account.json"), &a);
    }
}

/// Lỗi mạng (không tới được server), khác với lỗi server trả về ("HTTP 401…").
pub fn is_network_error(e: &str) -> bool {
    !e.starts_with("HTTP ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> Store {
        let d = std::env::temp_dir().join(format!("ifc-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Store::at(d)
    }

    fn me(id: i64) -> api_types::Me {
        serde_json::from_value(serde_json::json!({
            "user": {"id": id, "username": "an", "display_name": "An", "is_admin": false},
            "teams": []
        }))
        .unwrap_or_else(|e| panic!("Me không đọc được từ JSON mẫu: {e}"))
    }

    fn project(id: i64) -> api_types::ProjectInfo {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": format!("P{id}"), "kind": "personal", "owner": "An", "role": "manager"
        }))
        .unwrap_or_else(|e| panic!("ProjectInfo không đọc được từ JSON mẫu: {e}"))
    }

    #[test]
    fn local_projects_and_gc() {
        let s = tmp("lp");
        let base = "http://nas:8080";
        let a = s.create_local_project(base, 1, "Nhà A", 10).unwrap();
        let b = s.create_local_project(base, 1, "Nhà B", 11).unwrap();
        assert_eq!((a.id, b.id), (1, 2));
        assert!(s.local_projects(base, 2).is_empty());
        let f1 = s.put_local("a.ifc", b"ISO-10303-21;1").unwrap();
        let f2 = s.put_local("b.ifc", b"ISO-10303-21;2").unwrap();
        s.save_local_project_files(base, 1, a.id, &serde_json::json!([{"stored": f1}]));
        s.save_local_project_files(base, 1, b.id, &serde_json::json!([{"stored": f1}, {"stored": f2}]));
        s.delete_local_project(base, 1, b.id);
        assert_eq!(s.local_projects(base, 1), vec![a.clone()]);
        assert!(s.read_local(&f1).is_some(), "vẫn được dự án A dùng");
        assert!(s.read_local(&f2).is_none(), "không còn dự án nào dùng");
        s.rename_local_project(base, 1, a.id, "Nhà A2");
        assert_eq!(s.local_projects(base, 1)[0].name, "Nhà A2");
        let _ = std::fs::remove_dir_all(s.root().unwrap());
    }

    #[test]
    fn local_copy_survives_and_dedupes() {
        let s = tmp("local");
        let id = s.put_local("a.ifc", b"ISO-10303-21;abc").unwrap();
        let id2 = s.put_local("a (copy).ifc", b"ISO-10303-21;abc").unwrap();
        assert_eq!(id, id2, "cùng nội dung → cùng mã");
        assert_eq!(s.read_local(&id).unwrap(), b"ISO-10303-21;abc");
        assert_eq!(s.local_entry(&id).unwrap().size, 16);
        s.remove_local(&id);
        assert!(s.read_local(&id).is_none());
        assert!(s.read_local("../x").is_none());
    }

    #[test]
    fn remote_cache_match_and_prune() {
        let s = tmp("remote");
        let base = "http://nas:8080";
        let f = api_types::FileEntry { path: "STR/lot1.ifc".into(), name: "lot1.ifc".into(), size: 3, modified: Some(100) };
        assert!(s.put_remote(base, Some(3), &f.path, b"abc", Some((3, Some(100))), false));
        assert!(!s.put_remote(base, Some(3), "../evil.ifc", b"x", None, false));
        let e = s.remote_entry(base, Some(3), &f.path).unwrap();
        assert!(e.matches(&f));
        let newer = api_types::FileEntry { modified: Some(200), ..f.clone() };
        assert!(!e.matches(&newer));
        assert_eq!(s.read_remote(base, Some(3), &f.path).unwrap(), b"abc");
        assert_eq!(s.stored_projects(base), vec![3]);

        // File import lúc offline: giữ lại khi dọn, có trong danh sách chờ tải lên.
        s.put_remote(base, Some(3), "new.ifc", b"zz", None, true);
        s.prune_remote(base, Some(3), &[]);
        assert!(s.read_remote(base, Some(3), &f.path).is_none());
        let pending = s.pending_uploads(base);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].1.path, "new.ifc");
        s.mark_uploaded(base, Some(3), &api_types::FileEntry { path: "new.ifc".into(), name: "new.ifc".into(), size: 2, modified: Some(5) });
        assert!(s.pending_uploads(base).is_empty());
    }

    #[test]
    fn account_switch_and_removed_projects_clear_offline_copies() {
        let s = tmp("account");
        let base = "http://nas:8080";
        s.save_account(base, &me(1), &[project(3), project(4)]);
        s.put_remote(base, Some(3), "a.ifc", b"a", None, false);
        s.put_remote(base, Some(4), "b.ifc", b"b", None, false);
        s.set_pinned(base, 4, true);
        assert!(s.pinned(base, 4));
        // Mất quyền vào dự án 3: bản trong máy của dự án 3 bị xoá.
        s.save_account(base, &me(1), &[project(4)]);
        assert_eq!(s.stored_projects(base), vec![4]);
        assert!(s.pinned(base, 4));
        // Người khác đăng nhập: xoá hết bản offline của người trước.
        s.save_account(base, &me(2), &[project(4)]);
        assert!(s.stored_projects(base).is_empty());
        assert!(!s.pinned(base, 4));
        s.forget_account(base);
        assert!(s.account(base).is_none());
    }

    fn item(id: i64, text: &str) -> api_types::SharedItem {
        api_types::SharedItem {
            id,
            kind: "note".into(),
            scope: "a.ifc".into(),
            data: serde_json::json!({"text": text, "replies": [{"author": "B", "time": 1, "text": "ok"}]}),
            author_id: 9,
            author: "B".into(),
            created: 1,
            updated: 1,
        }
    }

    #[test]
    fn outbox_coalesces_and_applies() {
        let mut o = Outbox::default();
        let f = o.create("note", "a.ifc", serde_json::json!({"text": "mới"}));
        assert_eq!(f, -1);
        o.update(f, serde_json::json!({"text": "mới 2"}));
        o.update(5, serde_json::json!({"text": "sửa 1"}));
        o.update(5, serde_json::json!({"text": "sửa 2"}));
        assert!(o.reply(5, "đồng ý"));
        assert!(!o.reply(f, "x"));
        o.delete(6);
        assert_eq!(o.ops.len(), 4, "{:?}", o.ops);

        let mut items = vec![item(5, "cũ"), item(6, "bị xoá")];
        o.apply(&mut items, (1, "An"), 100);
        assert_eq!(items.len(), 2);
        let five = items.iter().find(|i| i.id == 5).unwrap();
        assert_eq!(five.data["text"], "sửa 2");
        assert_eq!(five.data["replies"].as_array().unwrap().len(), 2, "giữ câu trả lời cũ + thêm câu mới");
        let new = items.iter().find(|i| i.id == f).unwrap();
        assert_eq!((new.data["text"].as_str(), new.author.as_str()), (Some("mới 2"), "An"));

        // Xoá mục tạo lúc offline: bỏ hẳn, không gửi lệnh xoá.
        o.delete(f);
        o.delete(5);
        assert_eq!(o.ops, vec![OutOp::Delete { id: 6 }, OutOp::Delete { id: 5 }]);
        assert_eq!(o.create("view", "a.ifc", serde_json::json!({})), -2, "id tạm không dùng lại");
    }

    #[test]
    fn outbox_and_cache_persist() {
        let s = tmp("outbox");
        let base = "http://nas:8080";
        let mut o = Outbox::default();
        o.create("note", "a.ifc", serde_json::json!({"text": "x"}));
        s.save_outbox(base, 3, &o);
        assert_eq!(s.outbox(base, 3), o);
        s.save_outbox(base, 3, &Outbox::default());
        assert!(s.outbox(base, 3).is_empty());
        s.save_shared_cache(base, 3, &SharedCache { items: vec![item(5, "a")], layout: None });
        assert_eq!(s.shared_cache(base, 3).items.len(), 1);
    }

    #[test]
    fn erection_offline_queue_persists_in_order() {
        let s = tmp("erection");
        let base = "http://nas:8080";
        let mark = api_types::ErectionMark { gid: "g1".into(), ere: Some("2026-12-20".into()), ..Default::default() };
        s.save_erection_cache(base, 4, std::slice::from_ref(&mark));
        assert_eq!(s.erection_cache(base, 4), vec![mark]);
        let a = api_types::SetErection { gids: vec!["g1".into()], stage: Some(api_types::Stage::Fab), date: Some("2026-12-21".into()) };
        let b = api_types::SetErection { gids: vec!["g2".into()], stage: None, date: None };
        s.save_erection_outbox(base, 4, &[a, b]);
        let back = s.erection_outbox(base, 4);
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].gids, vec!["g1".to_owned()]);
        s.save_erection_outbox(base, 4, &[]);
        assert!(s.erection_outbox(base, 4).is_empty());
    }

    #[test]
    fn slugs_are_safe() {
        assert_eq!(slug("http://NAS:8080/"), "http_nas_8080");
        assert_eq!(slug("https://ifc.example.com"), "https_ifc.example.com");
        assert_eq!(slug(""), "server");
        assert!(is_network_error("error sending request"));
        assert!(!is_network_error("HTTP 401: chưa đăng nhập"));
    }
}
