//! Lịch sử phiên bản: khi một file bị import đè (hoặc khôi phục bản cũ), bản đang có được dời vào
//! thư mục ẩn `.versions/<đường dẫn file>/` của cùng thư mục gốc (dự án), không bị xoá. Mỗi file giữ
//! tối đa [`KEEP`] bản; bản cũ nhất bị xoá khi vượt quá.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use api_types::FileVersion;

use crate::paths::{self, PathError};

/// Tên thư mục ẩn chứa các bản cũ (bỏ qua khi liệt kê file vì bắt đầu bằng dấu chấm).
pub const VERSIONS_DIR: &str = ".versions";
/// Số bản cũ giữ lại cho mỗi file.
pub const KEEP: usize = 10;

/// Thư mục chứa các bản cũ của file `rel` (đã chuẩn hoá, tương đối so với `root`).
fn dir_for(root: &Path, rel: &str) -> PathBuf {
    let mut d = root.join(VERSIONS_DIR);
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        d.push(part);
    }
    d
}

/// Mã bản hợp lệ: chỉ chữ số và `-` (không thể thoát ra ngoài thư mục).
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_digit() || c == '-')
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Đường dẫn tương đối chuẩn của file `rel` trong `root` (kiểm tra cú pháp, không cần file tồn tại).
pub fn normalize(root: &Path, rel: &str) -> Result<String, PathError> {
    let full = paths::join_relative(root, rel)?;
    paths::to_relative(root, &full).ok_or(PathError::Invalid)
}

/// Dời file `target` (đang có, nằm trong `root`) vào kho bản cũ. Trả về mã bản.
pub fn archive(root: &Path, target: &Path) -> std::io::Result<String> {
    let root = root.canonicalize()?;
    let rel = paths::to_relative(&root, target).ok_or_else(|| std::io::Error::other("file ngoài thư mục gốc"))?;
    let dir = dir_for(&root, &rel);
    std::fs::create_dir_all(&dir)?;
    // Mã mới luôn sau mọi bản đang có (kể cả khi bản cũ nhất cùng giây đã bị xoá).
    let secs = now_secs();
    let last = scan(&dir).iter().map(order).max();
    let id = match last {
        Some((s, n)) if s >= secs => format!("{s}-{}", n + 1),
        _ => secs.to_string(),
    };
    let dest = dir.join(format!("{id}.ifc"));
    if std::fs::rename(target, &dest).is_err() {
        // Khác ổ đĩa (hiếm): chép rồi xoá.
        std::fs::copy(target, &dest)?;
        std::fs::remove_file(target)?;
    }
    prune(&dir);
    Ok(id)
}

/// Xoá các bản cũ nhất khi vượt quá [`KEEP`].
fn prune(dir: &Path) {
    let mut list = scan(dir);
    if list.len() <= KEEP {
        return;
    }
    list.sort_by(|a, b| order(b).cmp(&order(a)));
    for v in &list[KEEP..] {
        let _ = std::fs::remove_file(dir.join(format!("{}.ifc", v.id)));
    }
}

/// Thứ tự thời gian: (giây, số thứ tự trong cùng giây).
fn order(v: &FileVersion) -> (u64, u32) {
    let mut it = v.id.split('-');
    let secs = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let n = it.next().and_then(|s| s.parse().ok()).unwrap_or(1);
    (secs, n)
}

fn scan(dir: &Path) -> Vec<FileVersion> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_owned();
            let id = name.strip_suffix(".ifc")?.to_owned();
            if !valid_id(&id) {
                return None;
            }
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            let mut v = FileVersion { id, size: meta.len(), saved: 0 };
            v.saved = order(&v).0;
            Some(v)
        })
        .collect()
}

/// Các bản cũ của file `rel`, mới nhất trước.
pub fn list(root: &Path, rel: &str) -> Result<Vec<FileVersion>, PathError> {
    let rel = normalize(root, rel)?;
    let root = root.canonicalize().map_err(|_| PathError::NotFound)?;
    let mut v = scan(&dir_for(&root, &rel));
    v.sort_by(|a, b| order(b).cmp(&order(a)));
    Ok(v)
}

/// Đường dẫn của bản `id` của file `rel` (phải tồn tại).
pub fn path_of(root: &Path, rel: &str, id: &str) -> Result<PathBuf, PathError> {
    if !valid_id(id) {
        return Err(PathError::NotFound);
    }
    let rel = normalize(root, rel)?;
    let root = root.canonicalize().map_err(|_| PathError::NotFound)?;
    let p = dir_for(&root, &rel).join(format!("{id}.ifc"));
    let real = p.canonicalize().map_err(|_| PathError::NotFound)?;
    if !real.starts_with(&root) || !real.is_file() {
        return Err(PathError::NotFound);
    }
    Ok(real)
}

/// Khôi phục bản `id`: bản đang dùng (nếu có) được lưu thành một bản cũ, rồi bản `id` được chép
/// thành file hiện tại. Bản `id` vẫn được giữ trong lịch sử. Trả về đường dẫn file hiện tại.
pub fn restore(root: &Path, rel: &str, id: &str) -> Result<PathBuf, std::io::Error> {
    let src = path_of(root, rel, id).map_err(|_| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    let target = paths::join_relative(root, rel).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let real_root = root.canonicalize()?;
    let real_parent = target.parent().map(Path::canonicalize).transpose()?.unwrap_or_else(|| real_root.clone());
    if !real_parent.starts_with(&real_root) {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    let target = real_parent.join(target.file_name().unwrap_or_default());
    if std::fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_symlink() || m.is_dir()) {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    // Chép ra file tạm trước, để bản `id` không bị xoá khi lưu bản hiện tại làm bản cũ.
    let tmp = target.with_file_name(format!(".restore-{}-{}.part", std::process::id(), now_secs()));
    std::fs::copy(&src, &tmp)?;
    if target.exists() {
        if let Err(e) = archive(&real_root, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    }
    std::fs::rename(&tmp, &target).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ifc-versions-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn archive_list_restore() {
        let root = tmpdir("basic");
        std::fs::create_dir_all(root.join("STR")).unwrap();
        let f = root.join("STR").join("a.ifc");
        std::fs::write(&f, b"v1").unwrap();
        let id1 = archive(&root, &f.canonicalize().unwrap()).unwrap();
        assert!(!f.exists());
        std::fs::write(&f, b"v2").unwrap();

        let l = list(&root, "STR/a.ifc").unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].id, id1);
        assert_eq!(l[0].size, 2);
        assert_eq!(std::fs::read(path_of(&root, "STR/a.ifc", &id1).unwrap()).unwrap(), b"v1");

        // Khôi phục v1: v2 thành bản cũ, v1 vẫn còn trong lịch sử.
        restore(&root, "STR/a.ifc", &id1).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"v1");
        let l = list(&root, "STR/a.ifc").unwrap();
        assert_eq!(l.len(), 2);
        let contents: Vec<Vec<u8>> = l.iter().map(|v| std::fs::read(path_of(&root, "STR/a.ifc", &v.id).unwrap()).unwrap()).collect();
        assert!(contents.contains(&b"v1".to_vec()) && contents.contains(&b"v2".to_vec()));
        // Bản mới nhất (v2, vừa bị thay) lên đầu.
        assert_eq!(contents[0], b"v2");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn keeps_at_most_keep_versions() {
        let root = tmpdir("prune");
        let f = root.join("m.ifc");
        for i in 0..(KEEP + 3) {
            std::fs::write(&f, format!("v{i}")).unwrap();
            archive(&root, &f.canonicalize().unwrap()).unwrap();
        }
        let l = list(&root, "m.ifc").unwrap();
        assert_eq!(l.len(), KEEP);
        // Bản cũ nhất (v0, v1, v2) đã bị xoá; bản mới nhất là v{KEEP+2}.
        assert_eq!(std::fs::read(path_of(&root, "m.ifc", &l[0].id).unwrap()).unwrap(), format!("v{}", KEEP + 2).as_bytes());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_bad_ids_and_paths() {
        let root = tmpdir("bad");
        std::fs::write(root.join("m.ifc"), b"x").unwrap();
        assert!(path_of(&root, "m.ifc", "../m").is_err());
        assert!(path_of(&root, "m.ifc", "").is_err());
        assert!(list(&root, "../m.ifc").is_err());
        assert!(list(&root, ".versions/m.ifc").is_err());
        assert!(list(&root, "m.txt").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
