//! Bản nén gzip làm sẵn của file IFC (file IFC là chữ, nén còn khoảng 1/5 – 1/8).
//!
//! Mỗi file chỉ nén **một lần** (sau khi import, hoặc lần đầu có người mở) ở luồng nền, mỗi
//! lúc một file, để CPU 2 nhân của NAS không bị chiếm khi đang gửi file. Khi trình duyệt chấp
//! nhận gzip, server gửi bản nén kèm `Content-Encoding: gzip`; trình duyệt tự giải nén.
//!
//! Bản nén nằm trong `.ifc-viewer/gz/` (không làm rối thư mục người dùng thấy trong File
//! Station). Tên bản nén gồm đường dẫn (băm), dung lượng và giờ sửa của file gốc, nên file
//! gốc bị thay (qua SMB, File Station…) thì bản nén cũ tự hết hiệu lực và được làm lại.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

/// File nhỏ hơn thì gửi thẳng (nén không đáng).
const MIN_SIZE: u64 = 512 * 1024;

pub struct GzCache {
    dir: PathBuf,
    /// File đang chờ / đang nén (tránh nén trùng).
    queued: Mutex<HashSet<PathBuf>>,
    /// Chỉ nén một file mỗi lúc.
    worker: Mutex<()>,
}

impl GzCache {
    pub fn new(data_dir: &Path) -> Arc<Self> {
        Arc::new(Self { dir: data_dir.join(".ifc-viewer").join("gz"), queued: Default::default(), worker: Mutex::new(()) })
    }

    fn prefix(src: &Path) -> String {
        let mut h = rustc_hash::FxHasher::default();
        src.to_string_lossy().hash(&mut h);
        format!("{:016x}-", h.finish())
    }

    fn name(src: &Path) -> Option<String> {
        let meta = std::fs::metadata(src).ok()?;
        let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
        Some(format!("{}{}-{mtime}.gz", Self::prefix(src), meta.len()))
    }

    /// Bản nén còn đúng với file gốc (`src` là đường dẫn đã chuẩn hoá).
    pub fn fresh(&self, src: &Path) -> Option<PathBuf> {
        let p = self.dir.join(Self::name(src)?);
        p.is_file().then_some(p)
    }

    /// Có nên nén file này không (đủ lớn, chưa có bản nén đúng).
    pub fn wants(&self, src: &Path) -> bool {
        std::fs::metadata(src).is_ok_and(|m| m.len() >= MIN_SIZE) && self.fresh(src).is_none()
    }

    /// Xếp `src` vào hàng chờ nén (chạy nền, không chặn).
    pub fn schedule(self: &Arc<Self>, src: PathBuf) {
        if !self.wants(&src) || !self.queued.lock().unwrap_or_else(|e| e.into_inner()).insert(src.clone()) {
            return;
        }
        let me = self.clone();
        tokio::task::spawn_blocking(move || {
            let _one = me.worker.lock().unwrap_or_else(|e| e.into_inner());
            if me.wants(&src) {
                match me.compress(&src) {
                    Ok(n) => tracing::info!(file = %src.display(), gz = n, "đã nén sẵn"),
                    Err(e) => tracing::warn!(file = %src.display(), "không nén được: {e}"),
                }
            }
            me.queued.lock().unwrap_or_else(|e| e.into_inner()).remove(&src);
        });
    }

    fn compress(&self, src: &Path) -> std::io::Result<u64> {
        let name = Self::name(src).ok_or_else(|| std::io::Error::other("không đọc được thông tin file"))?;
        std::fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join(format!(".{name}.part"));
        let result = (|| {
            let mut input = std::io::BufReader::with_capacity(256 * 1024, std::fs::File::open(src)?);
            let out = std::io::BufWriter::with_capacity(256 * 1024, std::fs::File::create(&tmp)?);
            let mut enc = flate2::write::GzEncoder::new(out, flate2::Compression::new(6));
            std::io::copy(&mut input, &mut enc)?;
            let mut out = enc.finish()?;
            out.flush()?;
            out.into_inner().map_err(|e| e.into_error())?.sync_all()
        })();
        if let Err(e) = result {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        // File gốc bị đổi trong lúc nén: bỏ, lần sau làm lại.
        if Self::name(src).as_deref() != Some(name.as_str()) {
            let _ = std::fs::remove_file(&tmp);
            return Err(std::io::Error::other("file gốc vừa thay đổi"));
        }
        self.remove(src);
        let target = self.dir.join(&name);
        std::fs::rename(&tmp, &target)?;
        Ok(std::fs::metadata(&target)?.len())
    }

    /// Xoá mọi bản nén của `src` (khi xoá file hoặc trước khi ghi bản mới).
    pub fn remove(&self, src: &Path) {
        let prefix = Self::prefix(src);
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        for e in rd.flatten() {
            if e.file_name().to_str().is_some_and(|n| n.starts_with(&prefix)) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    /// Lúc khởi động: nén dần các file IFC đã có (bỏ qua file đã có bản nén đúng).
    pub fn warm(self: &Arc<Self>, data_dir: PathBuf) {
        let me = self.clone();
        tokio::spawn(async move {
            let dir = me.dir.clone();
            let Ok(found) = tokio::task::spawn_blocking(move || {
                let found = find_ifc(data_dir);
                // Dọn bản nén mồ côi (file gốc đã xoá, dự án đã xoá) hoặc đã cũ.
                let keep: HashSet<String> = found.iter().filter_map(|p| GzCache::name(p)).collect();
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for e in rd.flatten() {
                        if e.file_name().to_str().is_some_and(|n| !keep.contains(n)) {
                            let _ = std::fs::remove_file(e.path());
                        }
                    }
                }
                found
            })
            .await
            else {
                return;
            };
            for p in found {
                me.schedule(p);
            }
        });
    }
}

/// Mọi file IFC trong `root` (bỏ file ẩn, thư mục hệ thống của Synology).
fn find_ifc(root: PathBuf) -> Vec<PathBuf> {
    let mut stack = vec![(root, 0usize)];
    let mut found = Vec::new();
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with('.') || name.starts_with('@') || name == "#recycle" {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() && depth < 8 {
                stack.push((e.path(), depth + 1));
            } else if ft.is_file() && crate::paths::has_allowed_extension(&e.path()) {
                if let Ok(p) = e.path().canonicalize() {
                    found.push(p);
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn compresses_once_and_goes_stale_when_the_file_changes() {
        let d = std::env::temp_dir().join(format!("ifc-gz-test-{}", crate::db::random_token(6)));
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("a.ifc");
        let line = "#1=IFCWALL('2O2Fr$t4X7Zf8NOew3FLOH',$,'Tuong',$,$,$,$,$);\n";
        std::fs::write(&src, line.repeat(20_000)).unwrap();
        let src = src.canonicalize().unwrap();
        let gz = GzCache::new(&d);
        assert!(gz.wants(&src));
        gz.compress(&src).unwrap();
        let p = gz.fresh(&src).expect("có bản nén");
        let raw = std::fs::metadata(&src).unwrap().len();
        assert!(std::fs::metadata(&p).unwrap().len() * 5 < raw);
        // Giải nén ra đúng nội dung gốc.
        let mut back = String::new();
        std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(std::fs::File::open(&p).unwrap()), &mut back).unwrap();
        assert_eq!(back.len() as u64, raw);
        // Đổi file gốc (dung lượng khác) → bản cũ hết hiệu lực.
        std::fs::write(&src, line.repeat(20_001)).unwrap();
        assert!(gz.fresh(&src).is_none());
        gz.remove(&src);
        assert_eq!(std::fs::read_dir(d.join(".ifc-viewer/gz")).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }
}
