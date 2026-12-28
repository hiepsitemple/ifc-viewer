//! Công trường và chia sẻ: trạng thái lắp dựng, link xem chỉ đọc, token API cho script và bảng
//! thuộc tính / khối lượng do trình duyệt tính sẵn rồi gửi lên (NAS không phải đọc IFC).

use std::io::Read;
use std::path::{Path, PathBuf};

use api_types::{
    ApiTokenList, CreatedApiToken, DataEntry, DataIndex, ErectionList, NewApiToken, NewShare, Role, SetErection, ShareLink, ShareList,
};
use axum::body::Body;
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};

use crate::accounts::{db, project_with_role};
use crate::api::{AppError, AppState};
use crate::db::{AuthKind, CurrentUser};

/// Bảng dữ liệu nén tối đa 64 MiB.
const MAX_TABLE_BYTES: usize = 64 * 1024 * 1024;

fn role(app: &AppState, u: &CurrentUser, id: i64) -> Result<Role, AppError> {
    Ok(project_with_role(app, u, id)?.1)
}

fn need(app: &AppState, u: &CurrentUser, id: i64, min: Role, msg: &str) -> Result<(), AppError> {
    if role(app, u, id)? < min {
        return Err(AppError::new(StatusCode::FORBIDDEN, msg));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Trạng thái lắp dựng
// ---------------------------------------------------------------------------

pub async fn get_erection(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Json<ErectionList>, AppError> {
    role(&app, &u, id)?;
    Ok(Json(ErectionList { items: db(&app)?.erection(id)? }))
}

/// Đánh dấu chế tạo / giao / lắp: người Sửa trở lên.
pub async fn set_erection(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<SetErection>,
) -> Result<Json<ErectionList>, AppError> {
    need(&app, &u, id, Role::Editor, "chỉ người Sửa trở lên mới cập nhật được trạng thái lắp dựng")?;
    let db = db(&app)?;
    db.set_erection(id, u.info.id, &body.gids, body.stage, body.date.as_deref())?;
    Ok(Json(ErectionList { items: db.erection(id)? }))
}

// ---------------------------------------------------------------------------
// Link chia sẻ
// ---------------------------------------------------------------------------

const MANAGER_ONLY: &str = "chỉ Quản lý của dự án mới tạo và thu hồi được link chia sẻ";

pub async fn list_shares(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Json<ShareList>, AppError> {
    need(&app, &u, id, Role::Manager, MANAGER_ONLY)?;
    Ok(Json(ShareList { links: db(&app)?.shares(id)? }))
}

pub async fn create_share(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<NewShare>,
) -> Result<(StatusCode, Json<ShareLink>), AppError> {
    need(&app, &u, id, Role::Manager, MANAGER_ONLY)?;
    Ok((StatusCode::CREATED, Json(db(&app)?.create_share(id, u.info.id, &body.label, body.days)?)))
}

pub async fn delete_share(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, token)): UrlPath<(i64, String)>,
) -> Result<StatusCode, AppError> {
    need(&app, &u, id, Role::Manager, MANAGER_ONLY)?;
    db(&app)?.delete_share(id, &token)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Token API
// ---------------------------------------------------------------------------

/// Chỉ quản lý token bằng phiên đăng nhập (không dùng token để tạo token).
fn session_only(u: &CurrentUser) -> Result<(), AppError> {
    if u.kind != AuthKind::Session {
        return Err(AppError::new(StatusCode::FORBIDDEN, "cần đăng nhập để quản lý token API"));
    }
    Ok(())
}

pub async fn list_tokens(State(app): State<AppState>, Extension(u): Extension<CurrentUser>) -> Result<Json<ApiTokenList>, AppError> {
    session_only(&u)?;
    Ok(Json(ApiTokenList { tokens: db(&app)?.api_tokens(u.info.id)? }))
}

pub async fn create_token(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    Json(body): Json<NewApiToken>,
) -> Result<(StatusCode, Json<CreatedApiToken>), AppError> {
    session_only(&u)?;
    Ok((StatusCode::CREATED, Json(db(&app)?.create_api_token(u.info.id, &body.name)?)))
}

pub async fn delete_token(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<StatusCode, AppError> {
    session_only(&u)?;
    db(&app)?.delete_api_token(u.info.id, id)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Bảng thuộc tính / khối lượng
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct TableMeta {
    file: String,
    size: u64,
    modified: Option<u64>,
    rows: u64,
    uploaded: i64,
}

#[derive(Deserialize)]
pub struct TableQuery {
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    modified: Option<u64>,
    #[serde(default)]
    rows: Option<u64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Json,
    Csv,
}

impl Format {
    fn parse(s: Option<&str>) -> Result<Self, AppError> {
        match s.unwrap_or("json") {
            "json" => Ok(Format::Json),
            "csv" => Ok(Format::Csv),
            _ => Err(AppError::new(StatusCode::BAD_REQUEST, "format phải là json hoặc csv")),
        }
    }
    fn ext(self) -> &'static str {
        match self {
            Format::Json => "json",
            Format::Csv => "csv",
        }
    }
    fn mime(self) -> &'static str {
        match self {
            Format::Json => "application/json",
            Format::Csv => "text/csv; charset=utf-8",
        }
    }
}

fn tables_dir(app: &AppState, project: i64) -> PathBuf {
    app.data_dir.join(".ifc-viewer").join("tables").join(project.to_string())
}

/// Tên file lưu bảng: băm đường dẫn (không lộ tên, không lo ký tự lạ).
fn table_key(rel: &str) -> String {
    use sha2::Digest;
    let rel = rel.trim_start_matches('/');
    sha2::Sha256::digest(rel.as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn read_meta(p: &Path) -> Option<TableMeta> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// Bảng còn đúng với file IFC hiện tại?
fn stale(dir: &Path, meta: &TableMeta) -> bool {
    match crate::paths::resolve_existing(dir, &meta.file).ok().and_then(|p| std::fs::metadata(p).ok()) {
        None => true,
        Some(m) => {
            let modified = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
            m.len() != meta.size || (meta.modified.is_some() && modified != meta.modified)
        }
    }
}

/// Danh sách bảng đã có (mọi thành viên, token API).
pub async fn data_index(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Json<DataIndex>, AppError> {
    let (dir, access) = crate::accounts::project_access(&app, &u.info, id)?;
    let tdir = tables_dir(&app, id);
    let tables = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        for e in std::fs::read_dir(&tdir).into_iter().flatten().flatten() {
            let p = e.path();
            if !p.to_string_lossy().ends_with(".meta") {
                continue;
            }
            if let Some(m) = read_meta(&p).filter(|m| access.file_role(&m.file).is_some()) {
                let st = stale(&dir, &m);
                out.push(DataEntry { file: m.file, size: m.size, modified: m.modified, rows: m.rows, uploaded: m.uploaded, stale: st });
            }
        }
        out.sort_by(|a, b| a.file.to_lowercase().cmp(&b.file.to_lowercase()));
        out
    })
    .await
    .map_err(|_| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "lỗi đọc bảng"))?;
    Ok(Json(DataIndex { tables }))
}

/// Tải bảng của một file: `?format=json` (mặc định) hoặc `csv`. Gửi bản nén sẵn khi người gọi nhận gzip.
pub async fn get_data(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, rel)): UrlPath<(i64, String)>,
    Query(q): Query<TableQuery>,
    req: Request,
) -> Result<Response, AppError> {
    let (_, access) = crate::accounts::project_access(&app, &u.info, id)?;
    crate::accounts::check_file(&access, &rel, Role::Viewer)?;
    let fmt = Format::parse(q.format.as_deref())?;
    let path = tables_dir(&app, id).join(format!("{}.{}.gz", table_key(&rel), fmt.ext()));
    let gzip_ok = req.headers().get(header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("gzip"));
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| AppError::new(StatusCode::NOT_FOUND, "chưa có bảng dữ liệu cho file này: hãy mở file một lần trong viewer"))?;
    if gzip_ok {
        return Ok(([(header::CONTENT_TYPE, fmt.mime()), (header::CONTENT_ENCODING, "gzip"), (header::VARY, "Accept-Encoding")], bytes).into_response());
    }
    let plain = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(&bytes[..]).read_to_end(&mut out).map(|_| out)
    })
    .await
    .map_err(|_| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "lỗi giải nén"))?
    .map_err(|_| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "bảng dữ liệu bị hỏng"))?;
    Ok(([(header::CONTENT_TYPE, fmt.mime())], plain).into_response())
}

/// Viewer gửi bảng đã tính (nén gzip) sau khi mở file: người Sửa trở lên.
pub async fn put_data(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, rel)): UrlPath<(i64, String)>,
    Query(q): Query<TableQuery>,
    body: Body,
) -> Result<StatusCode, AppError> {
    let (dir, access) = crate::accounts::project_access(&app, &u.info, id)?;
    let fmt = Format::parse(q.format.as_deref())?;
    let rel = rel.trim_start_matches('/').to_owned();
    crate::accounts::check_file(&access, &rel, Role::Editor)?;
    // File IFC phải có trong dự án.
    crate::paths::resolve_existing(&dir, &rel)?;
    let (Some(size), Some(rows)) = (q.size, q.rows) else {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "thiếu size / rows"));
    };
    let bytes = axum::body::to_bytes(body, MAX_TABLE_BYTES)
        .await
        .map_err(|_| AppError::new(StatusCode::PAYLOAD_TOO_LARGE, "bảng dữ liệu quá lớn"))?;
    if bytes.len() < 2 || bytes[0] != 0x1f || bytes[1] != 0x8b {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "bảng phải được nén gzip"));
    }
    let tdir = tables_dir(&app, id);
    let key = table_key(&rel);
    let meta = TableMeta { file: rel, size, modified: q.modified, rows, uploaded: crate::db::now() };
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        std::fs::create_dir_all(&tdir)?;
        let tmp = tdir.join(format!("{key}.{}.gz.tmp", fmt.ext()));
        std::fs::write(&tmp, &bytes)?;
        std::fs::rename(&tmp, tdir.join(format!("{key}.{}.gz", fmt.ext())))?;
        std::fs::write(tdir.join(format!("{key}.meta")), serde_json::to_vec(&meta).unwrap_or_default())
    })
    .await
    .map_err(|_| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "lỗi ghi bảng"))?
    .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("không ghi được bảng: {e}")))?;
    Ok(StatusCode::NO_CONTENT)
}
