//! DTO dùng chung giữa `server` (NAS) và `viewer-engine` (client).
//!
//! Giữ crate này thật nhỏ (chỉ `serde`) để client WASM không kéo thêm phụ thuộc.

use serde::{Deserialize, Serialize};

/// Tiền tố của mọi API.
pub const API_PREFIX: &str = "/api";
/// `GET` → [`ServerInfo`].
pub const API_INFO: &str = "/api/info";
/// `GET` → [`FileList`]; `GET /api/files/{path}` → nội dung file;
/// `PUT /api/files/{path}` → upload (body = nội dung file thô).
pub const API_FILES: &str = "/api/files";
/// Header chứa token khi server bật xác thực (`Authorization: Bearer <token>`).
pub const AUTH_HEADER: &str = "authorization";

/// Thông tin server, client đọc khi khởi động để biết có được upload không.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    /// Server có cho phép upload không.
    pub upload_enabled: bool,
    /// Server có yêu cầu token cho `/api/*` không.
    pub auth_required: bool,
    /// Dung lượng upload tối đa (byte).
    pub max_upload_bytes: u64,
}

/// Một file `.ifc` trong thư mục dữ liệu của NAS.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileEntry {
    /// Đường dẫn tương đối, phân cách bằng `/` (ví dụ `DuAn-A/KienTruc.ifc`).
    pub path: String,
    /// Tên file.
    pub name: String,
    /// Kích thước (byte).
    pub size: u64,
    /// Thời điểm sửa đổi, giây kể từ Unix epoch.
    pub modified: Option<u64>,
}

/// Kết quả `GET /api/files`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileList {
    pub files: Vec<FileEntry>,
}

/// Kết quả `PUT /api/files/{path}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadResult {
    pub file: FileEntry,
}

/// Thân lỗi JSON của mọi API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}

/// Mã hoá một đường dẫn tương đối để đặt vào URL (`/` được giữ nguyên).
pub fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_keeps_slashes_and_escapes_unicode() {
        assert_eq!(encode_path("Dự án/a b.ifc"), "D%E1%BB%B1%20%C3%A1n/a%20b.ifc");
        assert_eq!(encode_path("x/y.ifc"), "x/y.ifc");
    }
}
