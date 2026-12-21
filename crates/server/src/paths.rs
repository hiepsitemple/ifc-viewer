//! Chuyển đường dẫn tương đối do client gửi thành đường dẫn thật trong
//! thư mục dữ liệu, chống path traversal (`..`, đường dẫn tuyệt đối, symlink ra ngoài).

use std::path::{Component, Path, PathBuf};

/// Phần mở rộng được phép đọc/ghi.
pub const ALLOWED_EXTENSIONS: &[&str] = &["ifc"];

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PathError {
    #[error("đường dẫn không hợp lệ")]
    Invalid,
    #[error("chỉ chấp nhận file .ifc")]
    Extension,
    #[error("không tìm thấy file")]
    NotFound,
}

/// Kiểm tra cú pháp đường dẫn tương đối và trả về `data_dir/<path>`
/// (chưa chạm vào filesystem).
pub fn join_relative(data_dir: &Path, rel: &str) -> Result<PathBuf, PathError> {
    let rel = rel.trim_start_matches('/');
    if rel.is_empty() || rel.len() > 1024 || rel.contains('\\') || rel.contains('\0') {
        return Err(PathError::Invalid);
    }
    let mut out = data_dir.to_path_buf();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_str().ok_or(PathError::Invalid)?;
                // Không cho file/thư mục ẩn và ký tự ổ đĩa kiểu Windows.
                if s.starts_with('.') || s.contains(':') {
                    return Err(PathError::Invalid);
                }
                out.push(part);
            }
            _ => return Err(PathError::Invalid),
        }
    }
    if !has_allowed_extension(&out) {
        return Err(PathError::Extension);
    }
    Ok(out)
}

/// Đường dẫn để ĐỌC: file phải tồn tại và (sau khi giải symlink) nằm trong `data_dir`.
pub fn resolve_existing(data_dir: &Path, rel: &str) -> Result<PathBuf, PathError> {
    let candidate = join_relative(data_dir, rel)?;
    let real = candidate.canonicalize().map_err(|_| PathError::NotFound)?;
    let root = data_dir.canonicalize().map_err(|_| PathError::NotFound)?;
    if !real.starts_with(&root) || !real.is_file() {
        return Err(PathError::NotFound);
    }
    Ok(real)
}

/// Đường dẫn để GHI: thư mục cha (sau khi tạo) phải nằm trong `data_dir`.
pub async fn resolve_for_write(data_dir: &Path, rel: &str) -> Result<PathBuf, PathError> {
    let candidate = join_relative(data_dir, rel)?;
    let parent = candidate.parent().ok_or(PathError::Invalid)?;
    tokio::fs::create_dir_all(parent).await.map_err(|_| PathError::Invalid)?;
    let real_parent = tokio::fs::canonicalize(parent).await.map_err(|_| PathError::Invalid)?;
    let root = tokio::fs::canonicalize(data_dir).await.map_err(|_| PathError::Invalid)?;
    if !real_parent.starts_with(&root) {
        return Err(PathError::Invalid);
    }
    // Không ghi đè qua symlink.
    if let Ok(meta) = tokio::fs::symlink_metadata(&candidate).await {
        if meta.file_type().is_symlink() || meta.is_dir() {
            return Err(PathError::Invalid);
        }
    }
    Ok(real_parent.join(candidate.file_name().ok_or(PathError::Invalid)?))
}

pub fn has_allowed_extension(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ALLOWED_EXTENSIONS.iter().any(|a| e.eq_ignore_ascii_case(a)))
}

/// Đường dẫn tương đối dạng `a/b/c.ifc` (luôn dùng `/`) của `full` so với `root`.
pub fn to_relative(root: &Path, full: &Path) -> Option<String> {
    let rel = full.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_and_bad_names() {
        let root = Path::new("/data");
        assert_eq!(join_relative(root, "../etc/passwd.ifc"), Err(PathError::Invalid));
        assert_eq!(join_relative(root, "a/../../x.ifc"), Err(PathError::Invalid));
        assert_eq!(join_relative(root, "a\\..\\x.ifc"), Err(PathError::Invalid));
        assert_eq!(join_relative(root, ".hidden/x.ifc"), Err(PathError::Invalid));
        assert_eq!(join_relative(root, "C:x.ifc"), Err(PathError::Invalid));
        assert_eq!(join_relative(root, ""), Err(PathError::Invalid));
        assert_eq!(join_relative(root, "a/b.txt"), Err(PathError::Extension));
    }

    #[test]
    fn accepts_normal_paths() {
        let root = Path::new("/data");
        let p = join_relative(root, "/Dự án/Kiến trúc.IFC").unwrap();
        assert!(p.ends_with("Dự án/Kiến trúc.IFC"));
    }
}
