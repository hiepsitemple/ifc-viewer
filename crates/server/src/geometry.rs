//! Hình đã dựng sẵn của file IFC trong dự án.
//!
//! Người đầu tiên (có quyền Sửa) mở một file thì trình duyệt / app dựng hình rồi gửi kết quả lên
//! (định dạng `ifc_core::cache`, đã nén). Những người mở sau tải bản này về là hiện ngay, không
//! phải tải file IFC và dựng hình lại. NAS chỉ lưu và gửi đi, không đọc IFC.
//!
//! Bản lưu gắn với dung lượng + giờ sửa của file IFC trên server và với phiên bản cách dựng hình
//! (`?v=`): file bị thay (import đè, khôi phục phiên bản, sửa qua SMB…) thì bản cũ tự hết hiệu lực.

use std::path::{Path, PathBuf};

use api_types::Role;
use axum::body::Body;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use serde::{Deserialize, Serialize};

use crate::api::{AppError, AppState};
use crate::db::CurrentUser;

/// Bản lưu tối đa 512 MiB (file IFC rất lớn vẫn chỉ vài chục MB).
const MAX_BYTES: usize = 512 * 1024 * 1024;
const MAGIC: &[u8; 4] = b"IFCG";
/// Header trả kèm: dung lượng file IFC gốc (client dùng làm khoá file).
pub const SIZE_HEADER: &str = "x-ifc-size";

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Meta {
    file: String,
    size: u64,
    modified: Option<u64>,
    version: u32,
}

#[derive(Deserialize)]
pub struct GeomQuery {
    /// Phiên bản cách dựng hình của client.
    v: u32,
    /// PUT: dung lượng file IFC mà client đã dựng hình (phải khớp file hiện tại).
    #[serde(default)]
    size: Option<u64>,
    /// GET: chỉ hỏi đã có chưa (204 / 404, không gửi dữ liệu).
    #[serde(default)]
    check: bool,
}

fn geom_dir(app: &AppState, project: i64) -> PathBuf {
    app.data_dir.join(".ifc-viewer").join("geom").join(project.to_string())
}

/// Tên file lưu: băm đường dẫn (không lộ tên, không lo ký tự lạ).
fn key(rel: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(rel.trim_start_matches('/').as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// Dung lượng + giờ sửa hiện tại của file IFC.
fn current(dir: &Path, rel: &str) -> Result<(u64, Option<u64>), AppError> {
    let p = crate::paths::resolve_existing(dir, rel)?;
    let m = std::fs::metadata(p).map_err(|_| AppError::new(StatusCode::NOT_FOUND, "không có file"))?;
    let modified = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
    Ok((m.len(), modified))
}

fn not_found() -> AppError {
    AppError::new(StatusCode::NOT_FOUND, "chưa có hình dựng sẵn cho file này")
}

/// Tải hình dựng sẵn (mọi người xem được file). 404 khi chưa có hoặc đã cũ.
pub async fn get_geometry(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, rel)): UrlPath<(i64, String)>,
    Query(q): Query<GeomQuery>,
) -> Result<Response, AppError> {
    let (dir, access) = crate::accounts::project_access(&app, &u.info, id)?;
    let rel = rel.trim_start_matches('/').to_owned();
    crate::accounts::check_file(&access, &rel, Role::Viewer)?;
    let gdir = geom_dir(&app, id);
    let k = key(&rel);
    let found = tokio::task::spawn_blocking(move || -> Result<Option<(u64, Option<Vec<u8>>)>, AppError> {
        let (size, modified) = current(&dir, &rel)?;
        let want = Meta { file: rel, size, modified, version: q.v };
        let meta: Option<Meta> = std::fs::read(gdir.join(format!("{k}.meta"))).ok().and_then(|b| serde_json::from_slice(&b).ok());
        if meta.as_ref() != Some(&want) {
            return Ok(None);
        }
        if q.check {
            return Ok(Some((size, None)));
        }
        Ok(std::fs::read(gdir.join(format!("{k}.bin"))).ok().map(|b| (size, Some(b))))
    })
    .await
    .map_err(|_| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "lỗi đọc hình dựng sẵn"))??;
    match found {
        None => Err(not_found()),
        Some((size, None)) => Ok((StatusCode::NO_CONTENT, [(SIZE_HEADER, size.to_string())]).into_response()),
        Some((size, Some(bytes))) => Ok((
            [
                (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
                (header::CACHE_CONTROL, "no-cache".to_owned()),
                (header::HeaderName::from_static(SIZE_HEADER), size.to_string()),
            ],
            bytes,
        )
            .into_response()),
    }
}

/// Gửi hình đã dựng lên (người Sửa trở lên với file này).
pub async fn put_geometry(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, rel)): UrlPath<(i64, String)>,
    Query(q): Query<GeomQuery>,
    body: Body,
) -> Result<StatusCode, AppError> {
    let (dir, access) = crate::accounts::project_access(&app, &u.info, id)?;
    let rel = rel.trim_start_matches('/').to_owned();
    crate::accounts::check_file(&access, &rel, Role::Editor)?;
    let Some(sent_size) = q.size else {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "thiếu size"));
    };
    let bytes = axum::body::to_bytes(body, MAX_BYTES)
        .await
        .map_err(|_| AppError::new(StatusCode::PAYLOAD_TOO_LARGE, "hình dựng sẵn quá lớn"))?;
    if bytes.len() < 8 || &bytes[..4] != MAGIC || u32::from_le_bytes(bytes[4..8].try_into().unwrap()) != q.v {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "dữ liệu không phải hình dựng sẵn"));
    }
    let gdir = geom_dir(&app, id);
    let k = key(&rel);
    let n = bytes.len();
    tokio::task::spawn_blocking(move || -> Result<(), AppError> {
        let (size, modified) = current(&dir, &rel)?;
        if size != sent_size {
            // Client dựng hình từ bản file cũ hơn: bỏ.
            return Err(AppError::new(StatusCode::CONFLICT, "file đã thay đổi trên server"));
        }
        let io = |e: std::io::Error| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("không ghi được hình dựng sẵn: {e}"));
        std::fs::create_dir_all(&gdir).map_err(io)?;
        // Xoá meta trước: lỗi giữa chừng thì chỉ thiếu bản lưu, không bao giờ ghép sai.
        let _ = std::fs::remove_file(gdir.join(format!("{k}.meta")));
        let tmp = gdir.join(format!("{k}.bin.tmp"));
        std::fs::write(&tmp, &bytes).map_err(io)?;
        std::fs::rename(&tmp, gdir.join(format!("{k}.bin"))).map_err(io)?;
        let meta = Meta { file: rel, size, modified, version: q.v };
        std::fs::write(gdir.join(format!("{k}.meta")), serde_json::to_vec(&meta).unwrap_or_default()).map_err(io)
    })
    .await
    .map_err(|_| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "lỗi ghi hình dựng sẵn"))??;
    tracing::info!(user = %u.info.username, project = id, bytes = n, "lưu hình dựng sẵn");
    Ok(StatusCode::NO_CONTENT)
}
