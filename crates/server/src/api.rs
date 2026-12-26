//! Các handler của `/api/*`.

use std::path::Path;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use api_types::{ApiError, FileEntry, FileList, ServerInfo, UploadResult};
use axum::body::Body;
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::StreamExt;
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::db::DbError;
use crate::paths::{self, PathError};
use crate::App;

/// Độ sâu tối đa khi quét thư mục dữ liệu.
const MAX_SCAN_DEPTH: usize = 8;
/// Số file tối đa trả về một lần (tránh treo NAS nếu mount nhầm cả ổ).
const MAX_FILES: usize = 10_000;

pub type AppState = Arc<App>;

/// Thư mục chứa các dự án (trong thư mục dữ liệu). Dự án "Chung" không thấy và không chạm được vào nó.
pub const PROJECTS_DIR: &str = "_projects";

// ---------------------------------------------------------------------------
// Lỗi
// ---------------------------------------------------------------------------

pub struct AppError(StatusCode, String);

impl AppError {
    pub fn new(code: StatusCode, msg: impl Into<String>) -> Self {
        Self(code, msg.into())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        (self.0, Json(ApiError { error: self.1 })).into_response()
    }
}

impl From<PathError> for AppError {
    fn from(e: PathError) -> Self {
        let code = match e {
            PathError::NotFound => StatusCode::NOT_FOUND,
            PathError::Extension => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            PathError::Invalid => StatusCode::BAD_REQUEST,
        };
        Self(code, e.to_string())
    }
}

impl From<DbError> for AppError {
    fn from(e: DbError) -> Self {
        match e {
            DbError::Invalid(m) => Self(StatusCode::BAD_REQUEST, m),
            DbError::NotFound => Self(StatusCode::NOT_FOUND, "không tìm thấy".into()),
            DbError::Sql(e) => {
                tracing::error!("sqlite: {e}");
                Self(StatusCode::INTERNAL_SERVER_ERROR, "lỗi cơ sở dữ liệu".into())
            }
        }
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        tracing::warn!("io error: {e}");
        Self(StatusCode::INTERNAL_SERVER_ERROR, "lỗi đọc/ghi file".into())
    }
}

// ---------------------------------------------------------------------------
// Xác thực
// ---------------------------------------------------------------------------

pub fn bearer(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(api_types::AUTH_HEADER)?.to_str().ok()?;
    v.strip_prefix("Bearer ").map(|s| s.trim().to_owned())
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

pub async fn info(State(cfg): State<AppState>) -> Json<ServerInfo> {
    Json(ServerInfo {
        name: "ifc-server".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        upload_enabled: cfg.upload_enabled,
        auth_required: cfg.auth_token.is_some() || cfg.db.is_some(),
        max_upload_bytes: cfg.max_upload_bytes,
        accounts: cfg.db.is_some(),
    })
}

/// Khi bật tài khoản, file chỉ truy cập qua dự án (`/api/projects/{id}/files`).
fn no_accounts(cfg: &AppState) -> Result<(), AppError> {
    if cfg.db.is_some() {
        return Err(AppError::new(StatusCode::NOT_FOUND, "server đã bật tài khoản: mở file trong một dự án"));
    }
    Ok(())
}

pub async fn list_files(State(cfg): State<AppState>) -> Result<Json<FileList>, AppError> {
    no_accounts(&cfg)?;
    list_in(cfg.data_dir.clone()).await
}

/// Liệt kê file `.ifc` trong `root` (bỏ thư mục dự án ở cấp đầu).
pub async fn list_in(root: std::path::PathBuf) -> Result<Json<FileList>, AppError> {
    if !root.is_dir() {
        return Ok(Json(FileList::default()));
    }
    // Quét thư mục là việc chặn (blocking) → chạy ở blocking pool.
    let files = tokio::task::spawn_blocking(move || scan_dir(&root))
        .await
        .map_err(|_| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "lỗi quét thư mục"))??;
    Ok(Json(FileList { files }))
}

/// Đường dẫn trong dự án "Chung" không được trỏ vào thư mục các dự án khác.
pub fn check_common_path(rel: &str) -> Result<(), AppError> {
    let first = rel.trim_start_matches('/').split('/').next().unwrap_or("");
    if first.eq_ignore_ascii_case(PROJECTS_DIR) {
        return Err(PathError::NotFound.into());
    }
    Ok(())
}

fn scan_dir(root: &Path) -> std::io::Result<Vec<FileEntry>> {
    let root = root.canonicalize()?;
    let mut out = Vec::new();
    let mut stack = vec![(root.clone(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with('.') || name.starts_with('@') || name == "#recycle" || (depth == 0 && name.eq_ignore_ascii_case(PROJECTS_DIR)) {
                continue; // bỏ file ẩn và thư mục hệ thống của Synology (@eaDir, #recycle)
            }
            let Ok(ft) = entry.file_type() else { continue };
            let path = entry.path();
            if ft.is_dir() && depth < MAX_SCAN_DEPTH {
                stack.push((path, depth + 1));
            } else if ft.is_file() && paths::has_allowed_extension(&path) {
                let Ok(meta) = entry.metadata() else { continue };
                if let Some(rel) = paths::to_relative(&root, &path) {
                    out.push(file_entry(rel, &meta));
                }
                if out.len() >= MAX_FILES {
                    break;
                }
            }
        }
    }
    out.sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));
    Ok(out)
}

fn file_entry(rel: String, meta: &std::fs::Metadata) -> FileEntry {
    let name = rel.rsplit('/').next().unwrap_or(&rel).to_owned();
    FileEntry {
        name,
        size: meta.len(),
        modified: meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs()),
        path: rel,
    }
}

/// Stream file, hỗ trợ `Range`, `ETag`/`Last-Modified`, `If-None-Match`
/// (do `tower_http::ServeFile` lo).
pub async fn get_file(
    State(cfg): State<AppState>,
    UrlPath(rel): UrlPath<String>,
    req: Request,
) -> Result<Response, AppError> {
    no_accounts(&cfg)?;
    check_common_path(&rel)?;
    serve_in(&cfg, &cfg.data_dir, &rel, req).await
}

pub async fn serve_in(app: &App, root: &Path, rel: &str, req: Request) -> Result<Response, AppError> {
    let path = paths::resolve_existing(root, rel)?;
    let mime: axum::http::HeaderValue = "application/x-step".parse().unwrap();
    // Trình duyệt nhận gzip và tải cả file (không xin một đoạn): gửi bản nén làm sẵn.
    let gzip_ok = req.headers().get(axum::http::header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("gzip"))
        && !req.headers().contains_key(axum::http::header::RANGE);
    let (fresh, wants) = {
        let (gz, p) = (app.gz.clone(), path.clone());
        tokio::task::spawn_blocking(move || (gz.fresh(&p), gz.wants(&p))).await.unwrap_or((None, false))
    };
    if let (true, Some(gz_path)) = (gzip_ok, fresh) {
        let mut res = ServeFile::new_with_mime(gz_path, &"application/x-step".parse().unwrap())
            .oneshot(req)
            .await
            .map_err(|_| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "lỗi đọc file"))?;
        if res.status().is_success() || res.status() == StatusCode::NOT_MODIFIED {
            let h = res.headers_mut();
            h.insert(axum::http::header::CONTENT_ENCODING, "gzip".parse().unwrap());
            h.insert(axum::http::header::VARY, "Accept-Encoding".parse().unwrap());
            h.insert(axum::http::header::CONTENT_TYPE, mime);
            h.remove(axum::http::header::ACCEPT_RANGES);
        }
        return Ok(res.map(Body::new));
    }
    if wants {
        app.gz.schedule(path.clone());
    }
    let mut res = ServeFile::new_with_mime(path, &"application/x-step".parse().unwrap())
        .oneshot(req)
        .await
        .map_err(|_| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "lỗi đọc file"))?;
    res.headers_mut().insert(axum::http::header::VARY, "Accept-Encoding".parse().unwrap());
    Ok(res.map(Body::new))
}

#[derive(Deserialize)]
pub struct UploadQuery {
    #[serde(default)]
    overwrite: bool,
}

impl UploadQuery {
    pub fn overwrite(&self) -> bool {
        self.overwrite
    }
}

/// `PUT /api/files/{path}`: body là nội dung file thô (stream, không đệm cả file vào RAM).
/// Ghi vào file tạm cùng thư mục rồi `rename` để không bao giờ để lại file dở dang.
pub async fn put_file(
    State(cfg): State<AppState>,
    UrlPath(rel): UrlPath<String>,
    Query(q): Query<UploadQuery>,
    body: Body,
) -> Result<(StatusCode, Json<UploadResult>), AppError> {
    no_accounts(&cfg)?;
    check_common_path(&rel)?;
    put_in(&cfg, &cfg.data_dir, rel, q.overwrite, body).await
}

/// Ghi file `rel` vào `root`.
pub async fn put_in(cfg: &App, root: &Path, rel: String, overwrite: bool, body: Body) -> Result<(StatusCode, Json<UploadResult>), AppError> {
    if !cfg.upload_enabled {
        return Err(AppError::new(StatusCode::FORBIDDEN, "server không bật upload"));
    }
    tokio::fs::create_dir_all(root).await?;
    let target = paths::resolve_for_write(root, &rel).await?;
    let existed = tokio::fs::try_exists(&target).await.unwrap_or(false);
    if existed && !overwrite {
        return Err(AppError::new(StatusCode::CONFLICT, "file đã tồn tại (thêm ?overwrite=true để ghi đè)"));
    }

    let tmp = target.with_file_name(format!(
        ".upload-{}-{}.part",
        std::process::id(),
        std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
    ));

    let result = write_stream(&tmp, body, cfg.max_upload_bytes).await;
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    tokio::fs::rename(&tmp, &target).await.inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;

    let meta = tokio::fs::metadata(&target).await?;
    // Nén sẵn ngay sau khi import (chạy nền), để lần mở đầu tiên đã gửi được bản nén.
    if let Ok(canon) = tokio::fs::canonicalize(&target).await {
        cfg.gz.schedule(canon);
    }
    let root = tokio::fs::canonicalize(root).await?;
    let rel = paths::to_relative(&root, &target).unwrap_or(rel);
    tracing::info!(path = %rel, size = meta.len(), "upload xong");
    let code = if existed { StatusCode::OK } else { StatusCode::CREATED };
    Ok((code, Json(UploadResult { file: file_entry(rel, &meta) })))
}

async fn write_stream(tmp: &Path, body: Body, limit: u64) -> Result<(), AppError> {
    let file = tokio::fs::File::create(tmp).await?;
    let mut writer = tokio::io::BufWriter::with_capacity(256 * 1024, file);
    let mut stream = body.into_data_stream();
    let mut written: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| AppError::new(StatusCode::BAD_REQUEST, "kết nối upload bị ngắt"))?;
        written += chunk.len() as u64;
        if written > limit {
            return Err(AppError::new(StatusCode::PAYLOAD_TOO_LARGE, "file vượt quá giới hạn upload"));
        }
        writer.write_all(&chunk).await?;
    }
    if written == 0 {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "file rỗng"));
    }
    writer.flush().await?;
    writer.into_inner().sync_all().await?;
    Ok(())
}

/// Xoá file `rel` trong `root`.
pub async fn delete_in(app: &App, root: &Path, rel: &str) -> Result<StatusCode, AppError> {
    let path = paths::resolve_existing(root, rel)?;
    tokio::fs::remove_file(&path).await?;
    let gz = app.gz.clone();
    let p = path.clone();
    let _ = tokio::task::spawn_blocking(move || gz.remove(&p)).await;
    tracing::info!(path = %path.display(), "đã xoá file");
    Ok(StatusCode::NO_CONTENT)
}
