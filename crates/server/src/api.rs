//! Các handler của `/api/*`.

use std::path::Path;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use api_types::{ApiError, FileEntry, FileList, ServerInfo, UploadResult};
use axum::body::Body;
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::StreamExt;
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::config::Config;
use crate::paths::{self, PathError};

/// Độ sâu tối đa khi quét thư mục dữ liệu.
const MAX_SCAN_DEPTH: usize = 8;
/// Số file tối đa trả về một lần (tránh treo NAS nếu mount nhầm cả ổ).
const MAX_FILES: usize = 10_000;

pub type AppState = Arc<Config>;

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

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        tracing::warn!("io error: {e}");
        Self(StatusCode::INTERNAL_SERVER_ERROR, "lỗi đọc/ghi file".into())
    }
}

// ---------------------------------------------------------------------------
// Xác thực
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct TokenQuery {
    token: Option<String>,
}

/// Middleware: nếu cấu hình có `IFC_AUTH_TOKEN` thì mọi `/api/*` (trừ `/api/info`)
/// phải gửi `Authorization: Bearer <token>` hoặc `?token=<token>`.
pub async fn require_token(
    State(cfg): State<AppState>,
    Query(q): Query<TokenQuery>,
    req: Request,
    next: Next,
) -> Response {
    let Some(expected) = cfg.auth_token.as_deref() else {
        return next.run(req).await;
    };
    if req.uri().path() == api_types::API_INFO {
        return next.run(req).await;
    }
    let provided = bearer(req.headers()).or(q.token.as_deref().map(str::to_owned));
    match provided {
        Some(t) if constant_time_eq(t.as_bytes(), expected.as_bytes()) => next.run(req).await,
        _ => AppError::new(StatusCode::UNAUTHORIZED, "thiếu hoặc sai token").into_response(),
    }
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(api_types::AUTH_HEADER)?.to_str().ok()?;
    v.strip_prefix("Bearer ").map(|s| s.trim().to_owned())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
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
        auth_required: cfg.auth_token.is_some(),
        max_upload_bytes: cfg.max_upload_bytes,
    })
}

pub async fn list_files(State(cfg): State<AppState>) -> Result<Json<FileList>, AppError> {
    let root = cfg.data_dir.clone();
    // Quét thư mục là việc chặn (blocking) → chạy ở blocking pool.
    let files = tokio::task::spawn_blocking(move || scan_dir(&root))
        .await
        .map_err(|_| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "lỗi quét thư mục"))??;
    Ok(Json(FileList { files }))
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
            if name.starts_with('.') || name.starts_with('@') || name == "#recycle" {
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
    let path = paths::resolve_existing(&cfg.data_dir, &rel)?;
    let res = ServeFile::new_with_mime(path, &"application/x-step".parse().unwrap())
        .oneshot(req)
        .await
        .map_err(|_| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "lỗi đọc file"))?;
    Ok(res.map(Body::new))
}

#[derive(Deserialize)]
pub struct UploadQuery {
    #[serde(default)]
    overwrite: bool,
}

/// `PUT /api/files/{path}`: body là nội dung file thô (stream, không đệm cả file vào RAM).
/// Ghi vào file tạm cùng thư mục rồi `rename` để không bao giờ để lại file dở dang.
pub async fn put_file(
    State(cfg): State<AppState>,
    UrlPath(rel): UrlPath<String>,
    Query(q): Query<UploadQuery>,
    body: Body,
) -> Result<(StatusCode, Json<UploadResult>), AppError> {
    if !cfg.upload_enabled {
        return Err(AppError::new(StatusCode::FORBIDDEN, "server không bật upload"));
    }
    let target = paths::resolve_for_write(&cfg.data_dir, &rel).await?;
    let existed = tokio::fs::try_exists(&target).await.unwrap_or(false);
    if existed && !q.overwrite {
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
    let root = tokio::fs::canonicalize(&cfg.data_dir).await?;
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
