//! Dashboard công ty.
//!
//! - Cài đặt dashboard của dự án (vị trí công trường, ghi chú, có hiện trên dashboard không).
//! - Thư viện ảnh công trường của dự án: app thu nhỏ ảnh trước khi gửi (ảnh lớn ≤ 2560 px và ảnh
//!   nhỏ), nên NAS chỉ lưu file, không xử lý ảnh.
//! - Ảnh lớn của view đã lưu (cho màn hình to), khoá là chuỗi ngẫu nhiên `big` trong dữ liệu view.
//! - Link dashboard của công ty và trang `/dashboard`: mở trên màn hình (Raspberry Pi), không cần
//!   đăng nhập, chỉ đọc.

use std::path::PathBuf;

use api_types::{
    DashboardFeed, DashboardLinks, DashboardProject, DashboardView, NewDashboardLink, PhotoInfo, PhotoList, ProjectDashboard, Role, ITEM_VIEW,
};
use axum::body::Body;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;

use crate::accounts::{db, project_role, require_company_admin};
use crate::api::{AppError, AppState};
use crate::db::CurrentUser;

/// Ảnh công trường tối đa (app đã thu nhỏ trước khi gửi).
const MAX_PHOTO: usize = 20 * 1024 * 1024;
const MAX_THUMB: usize = 1024 * 1024;
const MAX_VIEW_IMAGE: usize = 6 * 1024 * 1024;

/// Trang dashboard (HTML + JS + CSS trong một file, nhúng vào server).
const PAGE: &str = include_str!("../dashboard/index.html");

fn store(app: &AppState, kind: &str, project: i64) -> PathBuf {
    app.data_dir.join(".ifc-viewer").join(kind).join(project.to_string())
}

fn photo_path(app: &AppState, project: i64, photo: i64, thumb: bool) -> PathBuf {
    store(app, "photos", project).join(if thumb { format!("{photo}.t.jpg") } else { format!("{photo}.jpg") })
}

/// Khoá ảnh lớn của view: 32 ký tự hex (do app tạo ngẫu nhiên).
pub fn valid_view_key(k: &str) -> bool {
    k.len() == 32 && k.bytes().all(|b| b.is_ascii_hexdigit())
}

fn view_image_path(app: &AppState, project: i64, key: &str) -> PathBuf {
    store(app, "viewimg", project).join(format!("{}.jpg", key.to_ascii_lowercase()))
}

fn is_jpeg(b: &[u8]) -> bool {
    b.starts_with(&[0xFF, 0xD8, 0xFF])
}

fn need(role: Role, want: Role, msg: &str) -> Result<(), AppError> {
    if role < want { Err(AppError::new(StatusCode::FORBIDDEN, msg)) } else { Ok(()) }
}

async fn read_body(body: Body, max: usize) -> Result<axum::body::Bytes, AppError> {
    let b = axum::body::to_bytes(body, max)
        .await
        .map_err(|_| AppError::new(StatusCode::PAYLOAD_TOO_LARGE, format!("ảnh quá lớn (tối đa {} MB)", max / (1024 * 1024))))?;
    if !is_jpeg(&b) {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "ảnh phải là JPEG"));
    }
    Ok(b)
}

async fn write_atomic(path: PathBuf, bytes: axum::body::Bytes) -> Result<(), AppError> {
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let tmp = path.with_extension("tmp");
    tokio::fs::write(&tmp, &bytes).await?;
    tokio::fs::rename(&tmp, &path).await?;
    Ok(())
}

async fn send_jpeg(path: PathBuf, cache: &'static str) -> Result<Response, AppError> {
    match tokio::fs::read(&path).await {
        Ok(b) => Ok(([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, cache)], b).into_response()),
        Err(_) => Err(AppError::new(StatusCode::NOT_FOUND, "không có ảnh")),
    }
}

// ---- Cài đặt dashboard của dự án ----

pub async fn get_project_dashboard(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Json<ProjectDashboard>, AppError> {
    project_role(&app, &u, id)?;
    Ok(Json(db(&app)?.project_dashboard(id)?))
}

pub async fn put_project_dashboard(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<ProjectDashboard>,
) -> Result<Json<ProjectDashboard>, AppError> {
    need(project_role(&app, &u, id)?, Role::Manager, "chỉ Quản lý dự án mới sửa được cài đặt dashboard")?;
    let d = db(&app)?.set_project_dashboard(id, &body)?;
    tracing::info!(user = %u.info.username, project = id, show = d.show, "sửa cài đặt dashboard");
    Ok(Json(d))
}

// ---- Ảnh công trường ----

pub async fn list_photos(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Json<PhotoList>, AppError> {
    project_role(&app, &u, id)?;
    Ok(Json(PhotoList { photos: db(&app)?.photos(id)? }))
}

#[derive(Deserialize)]
pub struct PhotoQuery {
    #[serde(default)]
    name: String,
    #[serde(default)]
    w: u32,
    #[serde(default)]
    h: u32,
}

/// Tải ảnh lên (thân: JPEG): người Sửa trở lên.
pub async fn upload_photo(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Query(q): Query<PhotoQuery>,
    body: Body,
) -> Result<(StatusCode, Json<PhotoInfo>), AppError> {
    need(project_role(&app, &u, id)?, Role::Editor, "cần quyền Sửa trong dự án để tải ảnh lên")?;
    let bytes = read_body(body, MAX_PHOTO).await?;
    let db = db(&app)?;
    let p = db.add_photo(id, u.info.id, &q.name, q.w, q.h)?;
    if let Err(e) = write_atomic(photo_path(&app, id, p.id, false), bytes).await {
        let _ = db.delete_photo(id, p.id);
        return Err(e);
    }
    tracing::info!(user = %u.info.username, project = id, photo = p.id, "tải ảnh công trường lên");
    Ok((StatusCode::CREATED, Json(p)))
}

pub async fn put_photo_thumb(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, photo)): UrlPath<(i64, i64)>,
    body: Body,
) -> Result<StatusCode, AppError> {
    need(project_role(&app, &u, id)?, Role::Editor, "cần quyền Sửa trong dự án")?;
    db(&app)?.photo(id, photo)?;
    let bytes = read_body(body, MAX_THUMB).await?;
    write_atomic(photo_path(&app, id, photo, true), bytes).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `?thumb=1` (hoặc `true`): ảnh nhỏ.
#[derive(Deserialize)]
pub struct ThumbQuery {
    #[serde(default)]
    thumb: Option<String>,
}

impl ThumbQuery {
    fn small(&self) -> bool {
        matches!(self.thumb.as_deref(), Some("1" | "true"))
    }
}

pub async fn get_photo(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, photo)): UrlPath<(i64, i64)>,
    Query(q): Query<ThumbQuery>,
) -> Result<Response, AppError> {
    project_role(&app, &u, id)?;
    db(&app)?.photo(id, photo)?;
    photo_file(&app, id, photo, q.small()).await
}

/// Ảnh nhỏ chưa có (đang gửi lên): trả ảnh lớn.
async fn photo_file(app: &AppState, id: i64, photo: i64, thumb: bool) -> Result<Response, AppError> {
    if thumb {
        if let Ok(r) = send_jpeg(photo_path(app, id, photo, true), "private, max-age=86400").await {
            return Ok(r);
        }
    }
    send_jpeg(photo_path(app, id, photo, false), "private, max-age=86400").await
}

pub async fn delete_photo(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, photo)): UrlPath<(i64, i64)>,
) -> Result<StatusCode, AppError> {
    need(project_role(&app, &u, id)?, Role::Editor, "cần quyền Sửa trong dự án để xoá ảnh")?;
    db(&app)?.delete_photo(id, photo)?;
    let _ = tokio::fs::remove_file(photo_path(&app, id, photo, false)).await;
    let _ = tokio::fs::remove_file(photo_path(&app, id, photo, true)).await;
    tracing::info!(user = %u.info.username, project = id, photo, "xoá ảnh công trường");
    Ok(StatusCode::NO_CONTENT)
}

// ---- Ảnh lớn của view ----

pub async fn get_view_image(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, key)): UrlPath<(i64, String)>,
) -> Result<Response, AppError> {
    project_role(&app, &u, id)?;
    if !valid_view_key(&key) {
        return Err(AppError::new(StatusCode::NOT_FOUND, "không có ảnh"));
    }
    send_jpeg(view_image_path(&app, id, &key), "no-cache").await
}

pub async fn put_view_image(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, key)): UrlPath<(i64, String)>,
    body: Body,
) -> Result<StatusCode, AppError> {
    need(project_role(&app, &u, id)?, Role::Editor, "cần quyền Sửa trong dự án")?;
    if !valid_view_key(&key) {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "khoá ảnh không hợp lệ"));
    }
    let bytes = read_body(body, MAX_VIEW_IMAGE).await?;
    write_atomic(view_image_path(&app, id, &key), bytes).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Xoá ảnh lớn khi view bị xoá.
pub fn remove_view_image(app: &AppState, project: i64, data: &serde_json::Value) {
    if let Some(k) = data.get("big").and_then(|v| v.as_str()).filter(|k| valid_view_key(k)) {
        let _ = std::fs::remove_file(view_image_path(app, project, k));
    }
}

/// Xoá ảnh công trường và ảnh view khi dự án bị xoá.
pub fn remove_project_media(app: &AppState, project: i64) {
    for kind in ["photos", "viewimg"] {
        let _ = std::fs::remove_dir_all(store(app, kind, project));
    }
}

// ---- Link dashboard (quản trị công ty) ----

pub async fn list_links(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Json<DashboardLinks>, AppError> {
    require_company_admin(&app, &u, id)?;
    Ok(Json(DashboardLinks { links: db(&app)?.dashboard_links(id)? }))
}

pub async fn create_link(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<NewDashboardLink>,
) -> Result<(StatusCode, Json<api_types::DashboardLink>), AppError> {
    require_company_admin(&app, &u, id)?;
    let l = db(&app)?.create_dashboard_link(id, u.info.id, &body.label)?;
    tracing::info!(user = %u.info.username, company = id, "tạo link dashboard");
    Ok((StatusCode::CREATED, Json(l)))
}

pub async fn delete_link(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, token)): UrlPath<(i64, String)>,
) -> Result<StatusCode, AppError> {
    require_company_admin(&app, &u, id)?;
    db(&app)?.delete_dashboard_link(id, &token)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Trang dashboard (không cần đăng nhập) ----

pub async fn page() -> Response {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-cache"), (header::REFERRER_POLICY, "no-referrer")],
        PAGE,
    )
        .into_response()
}

fn bad_link() -> AppError {
    AppError::new(StatusCode::NOT_FOUND, "link dashboard không đúng hoặc đã bị thu hồi")
}

/// Công ty của link, và dự án `project` (nếu có) phải nằm trên dashboard của công ty đó.
fn link_company(app: &AppState, token: &str, project: Option<i64>) -> Result<(i64, String), AppError> {
    let db = db(app)?;
    let c = db.dashboard_company(token)?.ok_or_else(bad_link)?;
    if let Some(p) = project {
        if !db.on_company_dashboard(c.0, p)? {
            return Err(AppError::new(StatusCode::NOT_FOUND, "dự án không có trên dashboard"));
        }
    }
    Ok(c)
}

/// View đã lưu của dự án, theo thứ tự trong tab View đã lưu.
fn feed_views(app: &AppState, project: i64) -> Result<Vec<DashboardView>, AppError> {
    let mut views: Vec<(f64, i64, DashboardView)> = db(app)?
        .shared_items(project)?
        .into_iter()
        .filter(|i| i.kind == ITEM_VIEW)
        .map(|i| {
            let d = &i.data;
            let big = d.get("big").and_then(|v| v.as_str()).filter(|k| valid_view_key(k)).is_some_and(|k| view_image_path(app, project, k).is_file());
            let thumb = if big { None } else { d.get("image").and_then(|v| v.as_str()).map(str::to_owned) };
            let order = d.get("order").and_then(|v| v.as_f64()).unwrap_or(f64::INFINITY);
            let name = d.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_owned();
            (order, i.id, DashboardView { id: i.id, name, big, thumb })
        })
        .filter(|(_, _, v)| v.big || v.thumb.is_some())
        .collect();
    views.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    Ok(views.into_iter().map(|(_, _, v)| v).collect())
}

pub async fn feed(State(app): State<AppState>, UrlPath(token): UrlPath<String>) -> Result<Json<DashboardFeed>, AppError> {
    let (company_id, company) = link_company(&app, &token, None)?;
    let db = db(&app)?;
    let mut projects = Vec::new();
    for p in db.dashboard_projects(company_id)? {
        let views = feed_views(&app, p.id)?;
        let photos = db.photos(p.id)?.into_iter().map(|x| x.id).collect();
        projects.push(DashboardProject { id: p.id, name: p.name, location: p.location, note: p.note, views, photos });
    }
    Ok(Json(DashboardFeed { company, projects }))
}

pub async fn feed_view_image(
    State(app): State<AppState>,
    UrlPath((token, project, item)): UrlPath<(String, i64, i64)>,
) -> Result<Response, AppError> {
    link_company(&app, &token, Some(project))?;
    let it = db(&app)?.shared_item(project, item)?;
    let key = it.data.get("big").and_then(|v| v.as_str()).filter(|k| it.kind == ITEM_VIEW && valid_view_key(k)).ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "không có ảnh"))?;
    send_jpeg(view_image_path(&app, project, key), "no-cache").await
}

pub async fn feed_photo(
    State(app): State<AppState>,
    UrlPath((token, project, photo)): UrlPath<(String, i64, i64)>,
    Query(q): Query<ThumbQuery>,
) -> Result<Response, AppError> {
    link_company(&app, &token, Some(project))?;
    db(&app)?.photo(project, photo)?;
    photo_file(&app, project, photo, q.small()).await
}
