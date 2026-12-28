//! Tài khoản: đăng nhập / đăng xuất, phiên, dự án và phân quyền file, quản trị (admin).
//!
//! Chỉ hoạt động khi server có cơ sở dữ liệu (`App::db`), tức là đã đặt `IFC_ADMIN_USER`
//! hoặc đã có file `app.db` từ trước.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Mutex;

use api_types::{
    ChangePassword, LoginRequest, LoginResponse, Me, NewProject, PlanInfo, RenameProject, SignupRequest, UpgradeLink, NewTeam, NewUser, People, ProjectInfo, ProjectKind, ProjectList,
    ProjectMembers, Role, SetMember, SetProjectMember, TeamList, UpdateMe, UpdateUser, UserInfo, UserList, SESSION_COOKIE,
};
use api_types::{AddCompanyMember, CompanyDetail, CompanyInfo, CompanyList, NewCompany, PersonRef, SetCompanyMember, UpdateCompany};
use api_types::{FolderGrant, FolderGrants, NewSharedItem, NoteReply, NoteReplyRequest, ProjectLayout, SharedItem, SharedItems, UpdateSharedItem, ROOT_FOLDER};
use crate::access::{Access, Tree};
use axum::body::Body;
use axum::extract::{ConnectInfo, Path as UrlPath, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};

use crate::api::{self, AppError, AppState, PROJECTS_DIR};
use crate::db::{self, AuthKind, CurrentUser, Db};

// ---------------------------------------------------------------------------
// Chống dò mật khẩu
// ---------------------------------------------------------------------------

const WINDOW_SECS: i64 = 15 * 60;
const MAX_FAILS_PER_USER: u32 = 5;
const MAX_FAILS_PER_IP: u32 = 20;

/// Đếm số lần đăng nhập sai theo tên đăng nhập và theo IP trong cửa sổ 15 phút.
#[derive(Default)]
pub struct Limiter {
    fails: Mutex<HashMap<String, (u32, i64)>>,
}

impl Limiter {
    /// Số giây còn phải chờ nếu `key` đang bị chặn.
    fn blocked(&self, key: &str, max: u32) -> Option<i64> {
        let map = self.fails.lock().unwrap_or_else(|e| e.into_inner());
        let (n, start) = *map.get(key)?;
        let left = start + WINDOW_SECS - db::now();
        (n >= max && left > 0).then_some(left)
    }

    fn fail(&self, key: &str) {
        let now = db::now();
        let mut map = self.fails.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, (_, start)| *start + WINDOW_SECS > now);
        let e = map.entry(key.to_owned()).or_insert((0, now));
        e.0 += 1;
    }

    fn reset(&self, key: &str) {
        self.fails.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
    }
}

// ---------------------------------------------------------------------------
// Xác thực mọi /api/*
// ---------------------------------------------------------------------------

pub(crate) fn db(app: &AppState) -> Result<&Db, AppError> {
    app.db.as_ref().ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "server chưa bật tài khoản"))
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == SESSION_COOKIE)
        .map(|(_, v)| v.to_owned())
}

fn query_token(req: &Request) -> Option<String> {
    req.uri().query()?.split('&').filter_map(|kv| kv.split_once('=')).find(|(k, _)| *k == "token").map(|(_, v)| v.to_owned())
}

/// Middleware cho `/api/*`.
/// - Không có cơ sở dữ liệu: như cũ (token chung `IFC_AUTH_TOKEN` nếu có).
/// - Có: phải có phiên hợp lệ (header Bearer, cookie hoặc `?token=`), trừ `/api/info` và đăng nhập.
pub async fn require_auth(State(app): State<AppState>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path();
    if path == api_types::API_INFO || path == api_types::API_LOGIN || path == api_types::API_SIGNUP || path == api_types::API_STRIPE_WEBHOOK {
        return next.run(req).await;
    }
    let Some(db) = app.db.as_ref() else {
        return legacy_token(&app, req, next).await;
    };
    // Thử lần lượt header, cookie, `?token=`: một token cũ còn sót trong header không che mất cookie hợp lệ.
    let candidates = [api::bearer(req.headers()), cookie_token(req.headers()), query_token(&req)];
    let mut found = None;
    for t in candidates.into_iter().flatten() {
        let r = match t.len() {
            db::SHARE_TOKEN_LEN => db.share_scope(&t).map(|s| s.map(|s| CurrentUser::guest(s, t.clone()))),
            db::API_TOKEN_LEN => db.api_token_user(&t).map(|u| u.map(|u| CurrentUser { info: u, token: t.clone(), kind: AuthKind::Api })),
            _ => db.session_user(&t).map(|u| u.map(|u| CurrentUser { info: u, token: t.clone(), kind: AuthKind::Session })),
        };
        match r {
            Ok(Some(u)) => {
                found = Some(u);
                break;
            }
            Ok(None) => {}
            Err(e) => return AppError::from(e).into_response(),
        }
    }
    let Some(user) = found else {
        return AppError::new(StatusCode::UNAUTHORIZED, "chưa đăng nhập hoặc phiên đã hết hạn").into_response();
    };
    if let Err(e) = read_only_guard(&user.kind, req.method(), req.uri().path()) {
        return e.into_response();
    }
    req.extensions_mut().insert(user);
    next.run(req).await
}

/// Token API và link chia sẻ chỉ được đọc. Link chia sẻ chỉ đọc được những gì cần để xem
/// dự án (file, view, ghi chú, cây thư mục, ảnh, trạng thái lắp dựng).
fn read_only_guard(kind: &AuthKind, method: &axum::http::Method, path: &str) -> Result<(), AppError> {
    if *kind == AuthKind::Session {
        return Ok(());
    }
    let read = *method == axum::http::Method::GET || *method == axum::http::Method::HEAD;
    if !read {
        return Err(AppError::new(StatusCode::FORBIDDEN, "chỉ được xem (link chia sẻ / token API)"));
    }
    if let AuthKind::Share(scope) = kind {
        let allowed = path == api_types::API_ME
            || path == api_types::API_PROJECTS
            || path
                .strip_prefix(&format!("{}/{}/", api_types::API_PROJECTS, scope.project))
                .is_some_and(|rest| ["files", "items", "layout", "image", "erection"].iter().any(|p| rest == *p || rest.starts_with(&format!("{p}/"))));
        if !allowed {
            return Err(AppError::new(StatusCode::FORBIDDEN, "link chia sẻ không xem được mục này"));
        }
    }
    Ok(())
}

async fn legacy_token(app: &AppState, req: Request, next: Next) -> Response {
    let Some(expected) = app.auth_token.as_deref() else {
        return next.run(req).await;
    };
    let provided = api::bearer(req.headers()).or_else(|| query_token(&req));
    match provided {
        Some(t) if api::constant_time_eq(t.as_bytes(), expected.as_bytes()) => next.run(req).await,
        _ => AppError::new(StatusCode::UNAUTHORIZED, "thiếu hoặc sai token").into_response(),
    }
}

/// Chạy việc nặng (Argon2) ngoài luồng async.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, AppError> {
    tokio::task::spawn_blocking(f).await.map_err(|_| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "lỗi xử lý"))
}

fn session_cookie(value: &str, max_age: i64, secure: bool) -> HeaderValue {
    let s = format!(
        "{SESSION_COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{}",
        if secure { "; Secure" } else { "" }
    );
    HeaderValue::from_str(&s).unwrap_or_else(|_| HeaderValue::from_static(""))
}

/// Đi qua HTTPS (Reverse Proxy của DSM đặt `X-Forwarded-Proto: https`).
fn is_https(headers: &HeaderMap) -> bool {
    headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("https"))
}

fn me(app: &AppState, db: &Db, user: UserInfo) -> Result<Me, AppError> {
    let teams = db.teams_of(user.id)?;
    let plan = plan(app, db, &user)?;
    let company = db.company_of(user.id)?;
    Ok(Me { user, teams, plan, share: None, company })
}

/// Gói và hạn mức dự án của một tài khoản. Admin và Pro không giới hạn.
fn plan(app: &AppState, db: &Db, user: &UserInfo) -> Result<PlanInfo, AppError> {
    let unlimited = user.premium || user.is_admin;
    Ok(PlanInfo {
        premium: user.premium,
        max_projects: (!unlimited).then_some(app.cfg.free_projects),
        used_projects: db.projects_created_by(user.id)?,
        upgrade_available: app.cfg.stripe_payment_link.is_some(),
    })
}

// ---------------------------------------------------------------------------
// Tự tạo tài khoản, nâng cấp Pro
// ---------------------------------------------------------------------------

/// Số tài khoản tối đa một IP tự tạo trong cửa sổ 15 phút (chống spam).
const MAX_SIGNUPS_PER_IP: u32 = 3;

pub async fn signup(State(app): State<AppState>, req: Request) -> Result<Response, AppError> {
    let db = db(&app)?;
    if !app.cfg.signup {
        return Err(AppError::new(StatusCode::FORBIDDEN, "server không cho tự tạo tài khoản: liên hệ quản trị viên"));
    }
    let ip: Option<IpAddr> = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
    let https = is_https(req.headers());
    let bytes = axum::body::to_bytes(req.into_body(), 16 * 1024)
        .await
        .map_err(|_| AppError::new(StatusCode::BAD_REQUEST, "yêu cầu quá lớn"))?;
    let body: SignupRequest = serde_json::from_slice(&bytes).map_err(|_| AppError::new(StatusCode::BAD_REQUEST, "dữ liệu không hợp lệ"))?;
    let ip_key = ip.map(|i| format!("signup:{i}"));
    if let Some(secs) = ip_key.as_deref().and_then(|k| app.limiter.blocked(k, MAX_SIGNUPS_PER_IP)) {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            format!("tạo quá nhiều tài khoản, thử lại sau {} phút", (secs + 59) / 60),
        ));
    }
    let username = body.username.trim().to_owned();
    db::check_username(&username)?;
    db::check_password(&body.password)?;
    let email = body.email.trim().to_owned();
    if !email.is_empty() && (!email.contains('@') || email.len() > 120 || email.contains(char::is_whitespace)) {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "email không hợp lệ"));
    }
    let password = body.password;
    let hash = blocking(move || db::hash_password(&password)).await??;
    let user = db.create_user(&username, &body.display_name, &hash, false)?;
    if !email.is_empty() {
        db.set_email(user.id, Some(&email))?;
    }
    if let Some(k) = &ip_key {
        app.limiter.fail(k);
    }
    let token = db.create_session(user.id)?;
    tracing::info!(user = %user.username, ip = ?ip, "tự tạo tài khoản");
    let body = LoginResponse { token: token.clone(), me: me(&app, db, user)? };
    let mut res = (StatusCode::CREATED, Json(body)).into_response();
    res.headers_mut().insert(header::SET_COOKIE, session_cookie(&token, db::SESSION_SECONDS, https));
    Ok(res)
}

/// Link thanh toán (Stripe Payment Link) gắn với tài khoản đang đăng nhập.
pub async fn upgrade(State(app): State<AppState>, Extension(u): Extension<CurrentUser>) -> Result<Json<UpgradeLink>, AppError> {
    let db = db(&app)?;
    let Some(link) = app.cfg.stripe_payment_link.as_deref() else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "server chưa cấu hình thanh toán"));
    };
    let mut url = format!("{link}{}client_reference_id={}", if link.contains('?') { '&' } else { '?' }, u.info.id);
    if let Some(email) = db.email(u.info.id)? {
        url.push_str("&prefilled_email=");
        url.push_str(&url_encode(&email));
    }
    Ok(Json(UpgradeLink { url }))
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Kiểm tra header `Stripe-Signature` (`t=…,v1=…`): HMAC-SHA256 của `"{t}.{body}"`, lệch giờ tối đa 5 phút.
pub fn stripe_signature_ok(secret: &str, header: &str, body: &[u8], now: i64) -> bool {
    use hmac::{Hmac, KeyInit, Mac};
    let mut t = None;
    let mut sigs = Vec::new();
    for part in header.split(',') {
        match part.trim().split_once('=') {
            Some(("t", v)) => t = v.parse::<i64>().ok(),
            Some(("v1", v)) => sigs.push(v.to_owned()),
            _ => {}
        }
    }
    let Some(t) = t else { return false };
    if (now - t).abs() > 300 {
        return false;
    }
    sigs.iter().any(|sig| {
        let Some(expected) = hex_decode(sig) else { return false };
        let Ok(mut mac) = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()) else { return false };
        mac.update(t.to_string().as_bytes());
        mac.update(b".");
        mac.update(body);
        mac.verify_slice(&expected).is_ok()
    })
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// Webhook Stripe: thanh toán xong → bật Pro; gói bị huỷ / hết hạn → tắt.
pub async fn stripe_webhook(State(app): State<AppState>, headers: HeaderMap, body: axum::body::Bytes) -> Result<StatusCode, AppError> {
    let db = db(&app)?;
    let Some(secret) = app.cfg.stripe_webhook_secret.as_deref() else {
        return Err(AppError::new(StatusCode::NOT_FOUND, "server chưa cấu hình thanh toán"));
    };
    let sig = headers.get("stripe-signature").and_then(|v| v.to_str().ok()).unwrap_or("");
    if !stripe_signature_ok(secret, sig, &body, db::now()) {
        tracing::warn!("webhook Stripe: sai chữ ký");
        return Err(AppError::new(StatusCode::BAD_REQUEST, "sai chữ ký"));
    }
    let ev: serde_json::Value = serde_json::from_slice(&body).map_err(|_| AppError::new(StatusCode::BAD_REQUEST, "dữ liệu không hợp lệ"))?;
    let obj = &ev["data"]["object"];
    let customer = obj["customer"].as_str();
    match ev["type"].as_str().unwrap_or("") {
        "checkout.session.completed" => {
            let paid = obj["payment_status"].as_str().is_none_or(|s| s == "paid" || s == "no_payment_required");
            let user = obj["client_reference_id"].as_str().and_then(|s| s.parse::<i64>().ok());
            if let (true, Some(id)) = (paid, user) {
                db.set_premium(id, true, customer)?;
                tracing::info!(user = id, "Pro: đã thanh toán");
            }
        }
        "customer.subscription.deleted" => {
            if let Some(id) = customer.map(|c| db.user_by_customer(c)).transpose()?.flatten() {
                db.set_premium(id, false, None)?;
                tracing::info!(user = id, "Pro: gói đã huỷ");
            }
        }
        _ => {}
    }
    Ok(StatusCode::OK)
}

// ---------------------------------------------------------------------------
// Đăng nhập
// ---------------------------------------------------------------------------

pub async fn login(State(app): State<AppState>, req: Request) -> Result<Response, AppError> {
    let db_ok = db(&app)?;
    let _ = db_ok;
    let ip: Option<IpAddr> = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
    let https = is_https(req.headers());
    let bytes = axum::body::to_bytes(req.into_body(), 16 * 1024)
        .await
        .map_err(|_| AppError::new(StatusCode::BAD_REQUEST, "yêu cầu quá lớn"))?;
    let body: LoginRequest = serde_json::from_slice(&bytes).map_err(|_| AppError::new(StatusCode::BAD_REQUEST, "dữ liệu không hợp lệ"))?;
    let username = body.username.trim().to_owned();
    let user_key = format!("u:{}", username.to_lowercase());
    let ip_key = ip.map(|i| format!("ip:{i}"));

    let wait = app
        .limiter
        .blocked(&user_key, MAX_FAILS_PER_USER)
        .or_else(|| ip_key.as_deref().and_then(|k| app.limiter.blocked(k, MAX_FAILS_PER_IP)));
    if let Some(secs) = wait {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            format!("đăng nhập sai quá nhiều lần, thử lại sau {} phút", (secs + 59) / 60),
        ));
    }

    let found = db(&app)?.user_for_login(&username)?;
    let password = body.password;
    let ok = blocking(move || match &found {
        Some((user, hash)) => db::verify_password(&password, hash).then(|| user.clone()),
        None => {
            // Vẫn tốn thời gian như khi có tài khoản, để không lộ tên đăng nhập nào tồn tại.
            let _ = db::verify_password(&password, DUMMY_HASH);
            None
        }
    })
    .await?;

    let Some(user) = ok else {
        app.limiter.fail(&user_key);
        if let Some(k) = &ip_key {
            app.limiter.fail(k);
        }
        tracing::warn!(user = %username, ip = ?ip, "đăng nhập sai");
        return Err(AppError::new(StatusCode::UNAUTHORIZED, "sai tên đăng nhập hoặc mật khẩu"));
    };
    if user.disabled {
        return Err(AppError::new(StatusCode::FORBIDDEN, "tài khoản đã bị khoá"));
    }
    app.limiter.reset(&user_key);
    let db = db(&app)?;
    let token = db.create_session(user.id)?;
    tracing::info!(user = %user.username, "đăng nhập");
    let body = LoginResponse { token: token.clone(), me: me(&app, db, user)? };
    let mut res = Json(body).into_response();
    res.headers_mut().insert(header::SET_COOKIE, session_cookie(&token, db::SESSION_SECONDS, https));
    Ok(res)
}

/// Mã băm Argon2id của một mật khẩu ngẫu nhiên, dùng để làm chậm như nhau khi sai tên.
pub const DUMMY_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHRzb21lc2FsdA$4n7FM7cS9n4H9Qe5i2b0aTq3lJ8m1T9iKQ0p3l7kz2A";

pub async fn logout(State(app): State<AppState>, Extension(u): Extension<CurrentUser>, headers: HeaderMap) -> Result<Response, AppError> {
    db(&app)?.delete_session(&u.token)?;
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut().insert(header::SET_COOKIE, session_cookie("", 0, is_https(&headers)));
    Ok(res)
}

pub async fn get_me(State(app): State<AppState>, Extension(u): Extension<CurrentUser>) -> Result<Json<Me>, AppError> {
    if let AuthKind::Share(scope) = u.kind {
        return Ok(Json(Me { user: u.info, teams: Vec::new(), plan: PlanInfo::default(), share: Some(scope), company: None }));
    }
    Ok(Json(me(&app, db(&app)?, u.info)?))
}

/// Người dùng tự đổi tên hiển thị.
pub async fn update_me(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    Json(body): Json<UpdateMe>,
) -> Result<Json<Me>, AppError> {
    let name = body.display_name.trim();
    let n = name.chars().count();
    if n == 0 || n > 64 {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "tên hiển thị phải từ 1 đến 64 ký tự"));
    }
    let db = db(&app)?;
    let user = db.update_user(u.info.id, Some(name), None, None)?;
    Ok(Json(me(&app, db, user)?))
}

/// Đăng xuất mọi phiên khác (máy khác, trình duyệt khác) của tài khoản.
pub async fn logout_others(State(app): State<AppState>, Extension(u): Extension<CurrentUser>) -> Result<StatusCode, AppError> {
    db(&app)?.delete_other_sessions(u.info.id, Some(&u.token))?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn change_password(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    Json(body): Json<ChangePassword>,
) -> Result<StatusCode, AppError> {
    let db = db(&app)?;
    db::check_password(&body.new_password)?;
    let hash = db.password_hash(u.info.id)?;
    let (old, new) = (body.old_password, body.new_password);
    let new_hash = blocking(move || db::verify_password(&old, &hash).then(|| db::hash_password(&new))).await?;
    let Some(new_hash) = new_hash else {
        return Err(AppError::new(StatusCode::FORBIDDEN, "mật khẩu cũ không đúng"));
    };
    db.set_password(u.info.id, &new_hash?)?;
    db.delete_other_sessions(u.info.id, Some(&u.token))?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Dự án
// ---------------------------------------------------------------------------

fn projects_root(app: &AppState) -> PathBuf {
    app.data_dir.join(PROJECTS_DIR)
}

/// Thư mục file của dự án `id` và quyền của người dùng; lỗi nếu không đủ quyền `need`.
pub(crate) fn project_dir(app: &AppState, user: &UserInfo, id: i64, need: Role) -> Result<PathBuf, AppError> {
    let db = db(app)?;
    let role = db.role_in_id(user, id)?.ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "không tìm thấy dự án"))?;
    if role < need {
        return Err(AppError::new(StatusCode::FORBIDDEN, format!("cần quyền \"{}\" trong dự án", need.label())));
    }
    Ok(projects_root(app).join(db.project(id)?.folder))
}

/// Thư mục file của dự án và quyền theo thư mục của người dùng (404 nếu không thuộc dự án).
pub(crate) fn project_access(app: &AppState, user: &UserInfo, id: i64) -> Result<(PathBuf, Access), AppError> {
    let db = db(app)?;
    let p = db.project(id)?;
    let base = db.role_in(user, &p)?.ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "không tìm thấy dự án"))?;
    let layout = db.project_layout(id)?.data;
    let access = Access::new(base, Tree::parse(id, layout.as_ref()), db.grants_for(user, id)?, db.limited(user, id)?);
    Ok((projects_root(app).join(p.folder), access))
}

fn not_found_file() -> AppError {
    AppError::new(StatusCode::NOT_FOUND, "không tìm thấy file")
}

/// Lỗi nếu không thấy file `rel` (`need` = Viewer) hoặc không được sửa nó (`need` = Editor).
pub(crate) fn check_file(access: &Access, rel: &str, need: Role) -> Result<(), AppError> {
    match access.file_role(rel) {
        None => Err(not_found_file()),
        Some(r) if r < need => Err(AppError::new(StatusCode::FORBIDDEN, format!("cần quyền \"{}\" trong thư mục chứa file", need.label()))),
        Some(_) => Ok(()),
    }
}

pub async fn list_projects(State(app): State<AppState>, Extension(u): Extension<CurrentUser>) -> Result<Json<ProjectList>, AppError> {
    Ok(Json(ProjectList { projects: db(&app)?.projects_for(&u.info)? }))
}

pub async fn create_project(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    Json(body): Json<NewProject>,
) -> Result<(StatusCode, Json<ProjectInfo>), AppError> {
    let db = db(&app)?;
    let (owner_user, owner_team, kind, owner) = match body.team_id {
        Some(t) => {
            let team = db.teams(None)?.into_iter().find(|x| x.id == t).ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "không có nhóm này"))?;
            let allowed = u.info.is_admin || db.team_role(t, u.info.id)?.is_some_and(|r| r >= Role::Editor);
            if !allowed {
                return Err(AppError::new(StatusCode::FORBIDDEN, "người Xem của nhóm không tạo được dự án nhóm"));
            }
            (None, Some(t), ProjectKind::Team, team.name)
        }
        None => (Some(u.info.id), None, ProjectKind::Personal, u.info.display_name.clone()),
    };
    // Gói miễn phí: tối đa N dự án (trên server + trong máy người dùng).
    let limits = plan(&app, db, &u.info)?;
    if let Some(max) = limits.max_projects {
        if limits.used_projects + body.local_projects >= max {
            return Err(AppError::new(
                StatusCode::PAYMENT_REQUIRED,
                format!("gói miễn phí chỉ tạo được tối đa {max} dự án: nâng cấp Pro để tạo thêm"),
            ));
        }
    }
    let p = db.create_project_by(&body.name, owner_user, owner_team, Some(u.info.id))?;
    // Dự án nhóm: người tạo là Quản lý; các thành viên khác do Quản lý dự án thêm vào.
    if owner_team.is_some() {
        db.set_project_member(p.id, Some(u.info.id), None, Role::Manager, None)?;
    }
    let dir = projects_root(&app).join(&p.folder);
    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        let _ = db.delete_project(p.id);
        return Err(e.into());
    }
    tracing::info!(user = %u.info.username, project = %p.name, "tạo dự án");
    Ok((StatusCode::CREATED, Json(ProjectInfo { id: p.id, name: p.name, kind, owner, team_id: owner_team, role: Role::Manager, image_updated: None, limited: false, download: true })))
}

/// Đổi tên dự án: người Quản lý dự án.
pub async fn rename_project(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<RenameProject>,
) -> Result<StatusCode, AppError> {
    if project_role(&app, &u, id)? < Role::Manager {
        return Err(AppError::new(StatusCode::FORBIDDEN, "chỉ người Quản lý dự án mới đổi được tên"));
    }
    db(&app)?.rename_project(id, &body.name)?;
    tracing::info!(user = %u.info.username, project = id, name = %body.name.trim(), "đổi tên dự án");
    Ok(StatusCode::NO_CONTENT)
}

/// Xoá dự án: bỏ khỏi danh sách và chuyển thư mục vào `_projects/_deleted/` (admin lấy lại được qua File Station).
pub async fn delete_project(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<StatusCode, AppError> {
    let db = db(&app)?;
    // Chủ dự án luôn xoá được dự án của mình (kể cả khi gói Free đang hạn chế dự án này).
    let dir = match db.project(id) {
        Ok(p) if p.owner_user == Some(u.info.id) => projects_root(&app).join(&p.folder),
        _ => project_dir(&app, &u.info, id, Role::Manager)?,
    };
    let p = db.project(id)?;
    if tokio::fs::try_exists(&dir).await.unwrap_or(false) {
        let trash = projects_root(&app).join("_deleted");
        tokio::fs::create_dir_all(&trash).await?;
        tokio::fs::rename(&dir, trash.join(format!("{} ({})", p.folder, db::now()))).await?;
    }
    db.delete_project(id)?;
    tracing::info!(user = %u.info.username, project = %p.name, "xoá dự án");
    Ok(StatusCode::NO_CONTENT)
}

pub async fn project_files(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Json<api_types::FileList>, AppError> {
    let (dir, access) = project_access(&app, &u.info, id)?;
    let Json(mut list) = api::list_in(dir).await?;
    list.files.retain(|f| access.file_role(&f.path).is_some());
    Ok(Json(list))
}

pub async fn get_project_file(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, rel)): UrlPath<(i64, String)>,
    req: Request,
) -> Result<Response, AppError> {
    let (dir, access) = project_access(&app, &u.info, id)?;
    check_file(&access, &rel, Role::Viewer)?;
    // Script (token API): chỉ khi được tải xuống. Viewer thì vẫn phải nhận file để hiển thị.
    if u.kind == AuthKind::Api {
        let db = db(&app)?;
        if !db.can_download(&u.info, &db.project(id)?)? {
            return Err(AppError::new(StatusCode::FORBIDDEN, "dự án không cho tải file xuống"));
        }
    }
    api::serve_in(&app, &dir, &rel, req).await
}

pub async fn put_project_file(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, rel)): UrlPath<(i64, String)>,
    Query(q): Query<ProjectUploadQuery>,
    body: Body,
) -> Result<Response, AppError> {
    let (dir, access) = project_access(&app, &u.info, id)?;
    let existing = crate::paths::resolve_existing(&dir, &rel).is_ok();
    // File đã có: theo thư mục đang chứa nó. File mới: thư mục được chọn khi tải lên.
    let target = match q.folder {
        Some(f) if !existing && (f == ROOT_FOLDER || access.tree.folders().any(|x| x == f)) => f,
        _ => access.tree.folder_of(&rel),
    };
    if existing {
        check_file(&access, &rel, Role::Editor)?;
    } else if !access.can_edit_folder(target) {
        return Err(AppError::new(StatusCode::FORBIDDEN, "cần quyền \"Sửa\" trong thư mục này để thêm file"));
    }
    let r = api::put_in(&app, &dir, rel.clone(), q.overwrite, body).await?;
    if !existing && q.folder.is_some() {
        // Ghi luôn file vào thư mục đã chọn: người chỉ được sửa một thư mục vẫn thấy file mình vừa thêm.
        let app2 = app.clone();
        let user = u.info.id;
        blocking(move || -> Result<(), AppError> {
            let db = db(&app2)?;
            let layout = crate::access::place_file(id, db.project_layout(id)?.data, &rel, target);
            db.set_project_layout(id, user, &layout)?;
            Ok(())
        })
        .await??;
    }
    tracing::info!(user = %u.info.username, project = id, "upload");
    Ok(r.into_response())
}

#[derive(serde::Deserialize)]
pub struct ProjectUploadQuery {
    #[serde(default)]
    overwrite: bool,
    /// Thư mục Directory nhận file mới (`0` = gốc).
    #[serde(default)]
    folder: Option<u64>,
}

pub async fn delete_project_file(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, rel)): UrlPath<(i64, String)>,
) -> Result<StatusCode, AppError> {
    let (dir, access) = project_access(&app, &u.info, id)?;
    check_file(&access, &rel, Role::Editor)?;
    tracing::info!(user = %u.info.username, project = id, file = %rel, "xoá file");
    api::delete_in(&app, &dir, &rel).await
}

pub async fn project_versions(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Query(q): Query<api::PathQuery>,
) -> Result<Json<api_types::VersionList>, AppError> {
    let (dir, access) = project_access(&app, &u.info, id)?;
    check_file(&access, &q.path, Role::Viewer)?;
    api::versions_in(dir, q.path).await
}

pub async fn get_project_version(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, ver)): UrlPath<(i64, String)>,
    Query(q): Query<api::PathQuery>,
    req: Request,
) -> Result<Response, AppError> {
    let (dir, access) = project_access(&app, &u.info, id)?;
    check_file(&access, &q.path, Role::Viewer)?;
    api::serve_version_in(&dir, &q.path, &ver, req).await
}

pub async fn restore_project_version(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, ver)): UrlPath<(i64, String)>,
    Query(q): Query<api::PathQuery>,
) -> Result<Json<api_types::UploadResult>, AppError> {
    let (dir, access) = project_access(&app, &u.info, id)?;
    check_file(&access, &q.path, Role::Editor)?;
    tracing::info!(user = %u.info.username, project = id, file = %q.path, version = %ver, "khôi phục bản cũ");
    api::restore_version_in(&app, &dir, q.path, ver).await
}

// ---------------------------------------------------------------------------
// Thành viên dự án (Quản lý dự án)
// ---------------------------------------------------------------------------

/// Quyền của người đang đăng nhập trong dự án `id` (404 nếu không được xem).
fn project_role(app: &AppState, u: &CurrentUser, id: i64) -> Result<Role, AppError> {
    db(app)?.role_in_id(&u.info, id)?.ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "không tìm thấy dự án"))
}

/// Giới hạn kích thước một mục dùng chung (ghi chú / view / cây thư mục).
const MAX_ITEM_BYTES: usize = 512 * 1024;

fn check_size(v: &serde_json::Value) -> Result<(), AppError> {
    if v.to_string().len() > MAX_ITEM_BYTES {
        return Err(AppError::new(StatusCode::PAYLOAD_TOO_LARGE, "dữ liệu quá lớn"));
    }
    Ok(())
}

/// Ghi chú và view đã lưu của dự án (mọi thành viên).
pub async fn shared_items(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Json<SharedItems>, AppError> {
    let (dir, access) = project_access(&app, &u.info, id)?;
    let mut items = db(&app)?.shared_items(id)?;
    if access.restricted() {
        // Ẩn ghi chú / view của tập file có file người này không được thấy.
        let Json(list) = api::list_in(dir).await?;
        let mut visible = std::collections::HashSet::new();
        let mut hidden = std::collections::HashSet::new();
        for f in &list.files {
            if access.file_role(&f.path).is_some() { visible.insert(f.name.clone()) } else { hidden.insert(f.name.clone()) };
        }
        items.retain(|it| !crate::access::scope_names(&it.scope).any(|n| hidden.contains(n) && !visible.contains(n)));
    }
    Ok(Json(SharedItems { items }))
}

/// Thêm ghi chú / view (mọi thành viên, kể cả người Xem).
pub async fn create_shared_item(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<NewSharedItem>,
) -> Result<(StatusCode, Json<SharedItem>), AppError> {
    project_role(&app, &u, id)?;
    check_size(&body.data)?;
    let item = db(&app)?.create_shared_item(id, u.info.id, &body.kind, &body.scope, &body.data)?;
    Ok((StatusCode::CREATED, Json(item)))
}

/// Sửa ghi chú / view. Người tạo và người Sửa trở lên: thay toàn bộ. Người khác: chỉ đổi
/// trạng thái (`status`) của ghi chú.
pub async fn update_shared_item(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, item)): UrlPath<(i64, i64)>,
    Json(body): Json<UpdateSharedItem>,
) -> Result<Json<SharedItem>, AppError> {
    let role = project_role(&app, &u, id)?;
    check_size(&body.data)?;
    let db = db(&app)?;
    let old = db.shared_item(id, item)?;
    let data = if old.author_id == u.info.id || role >= Role::Editor {
        // Giữ câu trả lời trên server: chúng chỉ thêm qua /reply.
        let mut d = body.data;
        if let (Some(obj), Some(r)) = (d.as_object_mut(), old.data.get("replies")) {
            obj.insert("replies".into(), r.clone());
        }
        d
    } else if old.kind == api_types::ITEM_NOTE {
        let mut d = old.data.clone();
        match (d.as_object_mut(), body.data.get("status")) {
            (Some(obj), Some(s)) => {
                obj.insert("status".into(), s.clone());
            }
            _ => return Err(AppError::new(StatusCode::FORBIDDEN, "chỉ người tạo hoặc người Sửa mới sửa được")),
        }
        d
    } else {
        return Err(AppError::new(StatusCode::FORBIDDEN, "chỉ người tạo hoặc người Sửa mới sửa được view này"));
    };
    Ok(Json(db.update_shared_item(id, item, &data)?))
}

/// Xoá ghi chú / view: người tạo hoặc người Sửa trở lên.
pub async fn delete_shared_item(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, item)): UrlPath<(i64, i64)>,
) -> Result<StatusCode, AppError> {
    let role = project_role(&app, &u, id)?;
    let db = db(&app)?;
    let old = db.shared_item(id, item)?;
    if old.author_id != u.info.id && role < Role::Editor {
        return Err(AppError::new(StatusCode::FORBIDDEN, "chỉ người tạo hoặc người Sửa mới xoá được"));
    }
    db.delete_shared_item(id, item)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Trả lời ghi chú (mọi thành viên).
pub async fn reply_shared_item(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, item)): UrlPath<(i64, i64)>,
    Json(body): Json<NoteReplyRequest>,
) -> Result<Json<SharedItem>, AppError> {
    project_role(&app, &u, id)?;
    let text = body.text.trim();
    if text.is_empty() || text.chars().count() > 4000 {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "câu trả lời 1–4000 ký tự"));
    }
    let db = db(&app)?;
    let old = db.shared_item(id, item)?;
    if old.kind != api_types::ITEM_NOTE {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "chỉ trả lời được ghi chú"));
    }
    let mut data = old.data;
    let Some(obj) = data.as_object_mut() else { return Err(AppError::new(StatusCode::BAD_REQUEST, "ghi chú hỏng")) };
    let reply = serde_json::to_value(NoteReply { author: u.info.display_name.clone(), time: db::now(), text: text.to_owned() })
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    match obj.entry("replies").or_insert_with(|| serde_json::Value::Array(Vec::new())) {
        serde_json::Value::Array(a) => a.push(reply),
        other => *other = serde_json::Value::Array(vec![reply]),
    }
    Ok(Json(db.update_shared_item(id, item, &data)?))
}

/// Cây thư mục Directory dùng chung (mọi thành viên đọc được).
pub async fn get_layout(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Json<ProjectLayout>, AppError> {
    let (_, access) = project_access(&app, &u.info, id)?;
    Ok(Json(layout_for(&access, id, db(&app)?.project_layout(id)?)))
}

/// Layout gửi cho một người: chỉ phần thấy được, kèm quyền trên từng thư mục.
fn layout_for(access: &Access, id: i64, mut l: ProjectLayout) -> ProjectLayout {
    l.data = l.data.map(|d| access.filter_layout(id, &d));
    l.roles = access.roles();
    l
}

/// Lưu cây thư mục dùng chung: người Sửa trở lên.
pub async fn put_layout(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<ProjectLayout>, AppError> {
    let (_, access) = project_access(&app, &u.info, id)?;
    if !access.edits_somewhere() {
        return Err(AppError::new(StatusCode::FORBIDDEN, "chỉ người Sửa trở lên mới lưu được cách xếp thư mục"));
    }
    check_size(&body)?;
    let db = db(&app)?;
    let stored = db.project_layout(id)?.data.unwrap_or_else(|| serde_json::json!({}));
    let merged = access.merge_layout(id, &stored, &body);
    let saved = db.set_project_layout(id, u.info.id, &merged)?;
    // Tính lại quyền theo cây mới (thư mục mới thêm).
    let (_, access) = project_access(&app, &u.info, id)?;
    Ok(Json(layout_for(&access, id, saved)))
}

/// Quyền theo thư mục của dự án: chỉ Quản lý dự án.
pub async fn folder_access(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Json<FolderGrants>, AppError> {
    require_project_manager(&app, &u, id)?;
    Ok(Json(FolderGrants { grants: db(&app)?.folder_grants(id)? }))
}

/// Đặt / bỏ quyền của một thành viên (người hoặc nhóm) trên một thư mục.
pub async fn set_folder_access(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<FolderGrant>,
) -> Result<Json<FolderGrants>, AppError> {
    require_project_manager(&app, &u, id)?;
    let db = db(&app)?;
    let member = db.project_members(&db.project(id)?)?.into_iter().any(|m| match (body.user_id, body.team_id) {
        (Some(u), None) => m.user_id == Some(u),
        (None, Some(t)) => m.team_id == Some(t),
        _ => false,
    });
    if !member {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "chỉ đặt quyền thư mục cho thành viên của dự án"));
    }
    db.set_folder_grant(id, &body)?;
    Ok(Json(FolderGrants { grants: db.folder_grants(id)? }))
}

/// Ảnh đại diện của dự án (mọi thành viên xem được).
pub async fn get_project_image(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Response, AppError> {
    project_role(&app, &u, id)?;
    match db(&app)?.project_image(id)? {
        Some((png, _)) => Ok(([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "private, max-age=60")], png).into_response()),
        None => Err(AppError::new(StatusCode::NOT_FOUND, "dự án chưa có ảnh")),
    }
}

/// Kích thước tối đa của ảnh đại diện.
const MAX_PROJECT_IMAGE: usize = 2 * 1024 * 1024;

/// Đặt ảnh đại diện (thân là file PNG): người Sửa trở lên.
pub async fn put_project_image(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    req: Request,
) -> Result<StatusCode, AppError> {
    if project_role(&app, &u, id)? < Role::Editor {
        return Err(AppError::new(StatusCode::FORBIDDEN, "chỉ người Sửa trở lên mới đổi được ảnh dự án"));
    }
    let bytes = axum::body::to_bytes(req.into_body(), MAX_PROJECT_IMAGE)
        .await
        .map_err(|_| AppError::new(StatusCode::PAYLOAD_TOO_LARGE, "ảnh quá lớn (tối đa 2 MB)"))?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "ảnh phải là file PNG"));
    }
    db(&app)?.set_project_image(id, Some(&bytes))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Bỏ ảnh đại diện: người Sửa trở lên.
pub async fn delete_project_image(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<StatusCode, AppError> {
    if project_role(&app, &u, id)? < Role::Editor {
        return Err(AppError::new(StatusCode::FORBIDDEN, "chỉ người Sửa trở lên mới đổi được ảnh dự án"));
    }
    db(&app)?.set_project_image(id, None)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Quyền của người dùng trong dự án `id` (lỗi 404 khi không phải thành viên).
pub(crate) fn project_with_role(app: &AppState, u: &CurrentUser, id: i64) -> Result<(db::ProjectRow, Role), AppError> {
    let db = db(app)?;
    match db.role_in_id(&u.info, id)? {
        None => Err(AppError::new(StatusCode::NOT_FOUND, "không tìm thấy dự án")),
        Some(r) => Ok((db.project(id)?, r)),
    }
}

/// Kiểm tra quyền Quản lý trong dự án `id`.
fn require_project_manager(app: &AppState, u: &CurrentUser, id: i64) -> Result<db::ProjectRow, AppError> {
    let db = db(app)?;
    match db.role_in_id(&u.info, id)? {
        None => Err(AppError::new(StatusCode::NOT_FOUND, "không tìm thấy dự án")),
        Some(r) if r < Role::Manager => Err(AppError::new(StatusCode::FORBIDDEN, "chỉ Quản lý của dự án mới sửa được thành viên")),
        Some(_) => Ok(db.project(id)?),
    }
}

pub async fn project_members(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Json<ProjectMembers>, AppError> {
    // Mọi thành viên dự án xem được danh sách thành viên.
    let (p, _) = project_with_role(&app, &u, id)?;
    Ok(Json(ProjectMembers { members: db(&app)?.project_members(&p)? }))
}

pub async fn set_project_member(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<SetProjectMember>,
) -> Result<Json<ProjectMembers>, AppError> {
    let (p, my) = project_with_role(&app, &u, id)?;
    match my {
        Role::Viewer => return Err(AppError::new(StatusCode::FORBIDDEN, "quyền Xem không thêm được thành viên")),
        // Sửa: chỉ thêm người / nhóm mới, với quyền Xem hoặc Sửa.
        Role::Editor => {
            let exists = db(&app)?.project_members(&p)?.iter().any(|m| {
                (body.user_id.is_some() && m.user_id == body.user_id) || (body.team_id.is_some() && m.team_id == body.team_id)
            });
            if exists {
                return Err(AppError::new(StatusCode::FORBIDDEN, "chỉ Quản lý dự án mới đổi quyền thành viên"));
            }
            if body.role > Role::Editor {
                return Err(AppError::new(StatusCode::FORBIDDEN, "quyền Sửa chỉ thêm được người với quyền Xem hoặc Sửa"));
            }
        }
        Role::Manager => {}
    }
    if p.owner_user.is_some() && p.owner_user == body.user_id {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "chủ dự án luôn là Quản lý"));
    }
    if !u.info.is_admin && body.user_id == Some(u.info.id) && body.role < Role::Manager {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "không tự hạ quyền Quản lý của mình được"));
    }
    let db = db(&app)?;
    // Chỉ Quản lý đổi được quyền tải xuống (người Sửa thêm người mới: mặc định được tải).
    let download = if my == Role::Manager { body.download } else { None };
    db.set_project_member(id, body.user_id, body.team_id, body.role, download)?;
    tracing::info!(by = %u.info.username, project = id, "đổi thành viên dự án");
    Ok(Json(ProjectMembers { members: db.project_members(&p)? }))
}

#[derive(serde::Deserialize)]
pub struct MemberQuery {
    #[serde(default)]
    user: Option<i64>,
    #[serde(default)]
    team: Option<i64>,
}

pub async fn remove_project_member(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Query(q): Query<MemberQuery>,
) -> Result<Json<ProjectMembers>, AppError> {
    let p = require_project_manager(&app, &u, id)?;
    if !u.info.is_admin && q.user == Some(u.info.id) {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "không tự bỏ mình khỏi dự án được"));
    }
    let db = db(&app)?;
    db.remove_project_member(id, q.user, q.team)?;
    tracing::info!(by = %u.info.username, project = id, "bỏ thành viên dự án");
    Ok(Json(ProjectMembers { members: db.project_members(&p)? }))
}

/// Người và nhóm cùng công ty (để chọn khi thêm thành viên dự án).
pub async fn people(State(app): State<AppState>, Extension(u): Extension<CurrentUser>) -> Result<Json<People>, AppError> {
    Ok(Json(db(&app)?.people(&u.info)?))
}

#[derive(serde::Deserialize)]
pub struct LookupQuery {
    username: String,
}

/// Tìm đúng một tài khoản theo tên đăng nhập (mời người công ty khác vào dự án).
pub async fn lookup_person(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    Query(q): Query<LookupQuery>,
) -> Result<Json<PersonRef>, AppError> {
    if u.info.id < 0 || u.kind != AuthKind::Session {
        return Err(AppError::new(StatusCode::FORBIDDEN, "cần đăng nhập"));
    }
    db(&app)?.lookup_user(&q.username)?.map(Json).ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "không có tài khoản với tên đăng nhập này"))
}

// ---------------------------------------------------------------------------
// Công ty: admin hệ thống tạo công ty, đặt số licence; quản trị công ty quản lý người
// ---------------------------------------------------------------------------

pub async fn admin_companies(State(app): State<AppState>, Extension(u): Extension<CurrentUser>) -> Result<Json<CompanyList>, AppError> {
    require_admin(&u)?;
    Ok(Json(CompanyList { companies: db(&app)?.companies()? }))
}

pub async fn admin_create_company(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    Json(body): Json<NewCompany>,
) -> Result<(StatusCode, Json<CompanyInfo>), AppError> {
    require_admin(&u)?;
    let c = db(&app)?.create_company(&body.name, body.licenses)?;
    tracing::info!(by = %u.info.username, company = %c.name, licenses = c.licenses, "tạo công ty");
    Ok((StatusCode::CREATED, Json(c)))
}

pub async fn admin_update_company(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<UpdateCompany>,
) -> Result<Json<CompanyInfo>, AppError> {
    require_admin(&u)?;
    let c = db(&app)?.update_company(id, body.name.as_deref(), body.licenses)?;
    tracing::info!(by = %u.info.username, company = %c.name, licenses = c.licenses, "sửa công ty");
    Ok(Json(c))
}

pub async fn admin_delete_company(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<StatusCode, AppError> {
    require_admin(&u)?;
    db(&app)?.delete_company(id)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Quản trị công ty `id` (hoặc admin hệ thống).
fn require_company_admin(app: &AppState, u: &CurrentUser, id: i64) -> Result<(), AppError> {
    if u.kind != AuthKind::Session {
        return Err(AppError::new(StatusCode::FORBIDDEN, "cần đăng nhập"));
    }
    if u.info.is_admin {
        return Ok(());
    }
    match db(app)?.company_of(u.info.id)? {
        Some(c) if c.id == id && c.admin => Ok(()),
        _ => Err(AppError::new(StatusCode::FORBIDDEN, "chỉ quản trị của công ty mới làm được")),
    }
}

fn company_detail(db: &Db, id: i64) -> Result<CompanyDetail, AppError> {
    Ok(CompanyDetail { company: db.company(id)?, members: db.company_members(id)?, teams: db.company_teams(id)? })
}

pub async fn get_company(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<Json<CompanyDetail>, AppError> {
    require_company_admin(&app, &u, id)?;
    Ok(Json(company_detail(db(&app)?, id)?))
}

/// Thêm người vào công ty: tạo tài khoản mới (có mật khẩu) hoặc đưa tài khoản đã có, chưa
/// thuộc công ty nào, vào công ty.
pub async fn add_company_member(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<AddCompanyMember>,
) -> Result<Json<CompanyDetail>, AppError> {
    require_company_admin(&app, &u, id)?;
    let db = db(&app)?;
    // Kiểm tra trước để không tạo tài khoản dở dang khi đã hết licence.
    if body.pro {
        db.check_free_licence(id)?;
    }
    let username = body.username.trim().to_owned();
    let user = match body.password {
        Some(password) => {
            db::check_username(&username)?;
            db::check_password(&password)?;
            let hash = blocking(move || db::hash_password(&password)).await??;
            db.create_user(&username, &body.display_name, &hash, false)?.id
        }
        None => db.lookup_user(&username)?.ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "không có tài khoản với tên đăng nhập này"))?.id,
    };
    db.add_company_member(id, user, body.pro)?;
    tracing::info!(by = %u.info.username, company = id, user = %username, "thêm người vào công ty");
    Ok(Json(company_detail(db, id)?))
}

pub async fn set_company_member(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, user)): UrlPath<(i64, i64)>,
    Json(body): Json<SetCompanyMember>,
) -> Result<Json<CompanyDetail>, AppError> {
    require_company_admin(&app, &u, id)?;
    if user == u.info.id && body.admin == Some(false) && !u.info.is_admin {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "không tự bỏ quyền quản trị công ty của mình được"));
    }
    let db = db(&app)?;
    db.set_company_member(id, user, body.pro, body.admin)?;
    tracing::info!(by = %u.info.username, company = id, user, pro = ?body.pro, admin = ?body.admin, "licence / quản trị công ty");
    Ok(Json(company_detail(db, id)?))
}

pub async fn remove_company_member(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((id, user)): UrlPath<(i64, i64)>,
) -> Result<Json<CompanyDetail>, AppError> {
    require_company_admin(&app, &u, id)?;
    if user == u.info.id && !u.info.is_admin {
        return Err(AppError::new(StatusCode::BAD_REQUEST, "không tự bỏ mình khỏi công ty được"));
    }
    let db = db(&app)?;
    db.remove_company_member(id, user)?;
    tracing::info!(by = %u.info.username, company = id, user, "bỏ người khỏi công ty");
    Ok(Json(company_detail(db, id)?))
}

pub async fn create_company_team(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<NewTeam>,
) -> Result<Json<CompanyDetail>, AppError> {
    require_company_admin(&app, &u, id)?;
    let db = db(&app)?;
    db.create_company_team(id, &body.name)?;
    Ok(Json(company_detail(db, id)?))
}

// ---------------------------------------------------------------------------
// Quản trị (admin)
// ---------------------------------------------------------------------------

fn require_admin(u: &CurrentUser) -> Result<(), AppError> {
    if u.info.is_admin { Ok(()) } else { Err(AppError::new(StatusCode::FORBIDDEN, "chỉ dành cho admin")) }
}

pub async fn admin_users(State(app): State<AppState>, Extension(u): Extension<CurrentUser>) -> Result<Json<UserList>, AppError> {
    require_admin(&u)?;
    Ok(Json(UserList { users: db(&app)?.users()? }))
}

pub async fn admin_create_user(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    Json(body): Json<NewUser>,
) -> Result<(StatusCode, Json<UserInfo>), AppError> {
    require_admin(&u)?;
    let db = db(&app)?;
    db::check_username(body.username.trim())?;
    db::check_password(&body.password)?;
    let password = body.password;
    let hash = blocking(move || db::hash_password(&password)).await??;
    let user = db.create_user(body.username.trim(), &body.display_name, &hash, body.is_admin)?;
    tracing::info!(by = %u.info.username, user = %user.username, "tạo tài khoản");
    Ok((StatusCode::CREATED, Json(user)))
}

pub async fn admin_update_user(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
    Json(body): Json<UpdateUser>,
) -> Result<Json<UserInfo>, AppError> {
    require_admin(&u)?;
    let db = db(&app)?;
    if let Some(p) = body.password {
        db::check_password(&p)?;
        let hash = blocking(move || db::hash_password(&p)).await??;
        db.set_password(id, &hash)?;
        db.delete_other_sessions(id, None)?;
    }
    let user = db.update_user_full(id, body.display_name.as_deref(), body.is_admin, body.disabled, body.premium)?;
    Ok(Json(user))
}

pub async fn admin_teams(State(app): State<AppState>, Extension(u): Extension<CurrentUser>) -> Result<Json<TeamList>, AppError> {
    require_admin(&u)?;
    Ok(Json(TeamList { teams: db(&app)?.teams(Some(u.info.id))? }))
}

pub async fn admin_create_team(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    Json(body): Json<NewTeam>,
) -> Result<(StatusCode, Json<api_types::TeamInfo>), AppError> {
    require_admin(&u)?;
    Ok((StatusCode::CREATED, Json(db(&app)?.create_team(&body.name)?)))
}

pub async fn admin_delete_team(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath(id): UrlPath<i64>,
) -> Result<StatusCode, AppError> {
    require_admin(&u)?;
    db(&app)?.delete_team(id)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn admin_set_member(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((team, user)): UrlPath<(i64, i64)>,
    Json(body): Json<SetMember>,
) -> Result<StatusCode, AppError> {
    require_admin(&u)?;
    db(&app)?.set_member(team, user, body.role)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn admin_remove_member(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((team, user)): UrlPath<(i64, i64)>,
) -> Result<StatusCode, AppError> {
    require_admin(&u)?;
    db(&app)?.remove_member(team, user)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Thành viên nhóm tự thêm người vào nhóm. Quản lý nhóm (và admin): mọi thay đổi.
/// Sửa: chỉ thêm người chưa có trong nhóm, với quyền Xem hoặc Sửa. Xem: không gì cả.
pub async fn team_set_member(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((team, user)): UrlPath<(i64, i64)>,
    Json(body): Json<SetMember>,
) -> Result<StatusCode, AppError> {
    let db = db(&app)?;
    if !u.info.is_admin {
        match db.team_role(team, u.info.id)? {
            Some(Role::Manager) => {
                if user == u.info.id && body.role < Role::Manager {
                    return Err(AppError::new(StatusCode::BAD_REQUEST, "không tự hạ quyền của mình được"));
                }
            }
            Some(Role::Editor) => {
                if body.role > Role::Editor {
                    return Err(AppError::new(StatusCode::FORBIDDEN, "người Sửa chỉ thêm được người với quyền Xem hoặc Sửa"));
                }
                if db.team_role(team, user)?.is_some() {
                    return Err(AppError::new(StatusCode::FORBIDDEN, "chỉ Quản lý của nhóm mới đổi quyền thành viên đã có"));
                }
            }
            Some(Role::Viewer) => return Err(AppError::new(StatusCode::FORBIDDEN, "người Xem không thêm được thành viên nhóm")),
            None => return Err(AppError::new(StatusCode::NOT_FOUND, "không có nhóm này")),
        }
    }
    db.set_member(team, user, body.role)?;
    tracing::info!(by = %u.info.username, team, user, role = body.role.as_str(), "thành viên nhóm");
    Ok(StatusCode::NO_CONTENT)
}

/// Bỏ người khỏi nhóm: Quản lý nhóm (không tự bỏ mình) hoặc admin.
pub async fn team_remove_member(
    State(app): State<AppState>,
    Extension(u): Extension<CurrentUser>,
    UrlPath((team, user)): UrlPath<(i64, i64)>,
) -> Result<StatusCode, AppError> {
    let db = db(&app)?;
    if !u.info.is_admin {
        match db.team_role(team, u.info.id)? {
            Some(Role::Manager) if user != u.info.id => {}
            Some(Role::Manager) => return Err(AppError::new(StatusCode::BAD_REQUEST, "không tự bỏ mình khỏi nhóm được")),
            Some(_) => return Err(AppError::new(StatusCode::FORBIDDEN, "chỉ Quản lý của nhóm mới bỏ được thành viên")),
            None => return Err(AppError::new(StatusCode::NOT_FOUND, "không có nhóm này")),
        }
    }
    db.remove_member(team, user)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Mở cơ sở dữ liệu và tạo admin đầu tiên nếu cần. Trả về None khi không bật tài khoản.
pub fn open_accounts(cfg: &crate::config::Config) -> anyhow::Result<Option<Db>> {
    let path = cfg.db_path();
    if cfg.admin_user.is_none() && !path.exists() {
        return Ok(None);
    }
    let db = Db::open(&path).map_err(|e| {
        anyhow::anyhow!("không mở được {}: {e} (thư mục dữ liệu phải ghi được, không mount :ro)", path.display())
    })?;
    if let Some(name) = cfg.admin_user.as_deref() {
        if db.user_for_login(name)?.is_none() {
            let Some(pw) = cfg.admin_password.as_deref() else {
                anyhow::bail!("đặt IFC_ADMIN_PASSWORD để tạo tài khoản admin \"{name}\" lần đầu");
            };
            db::check_password(pw)?;
            db.create_user(name, "Admin", &db::hash_password(pw)?, true)?;
            tracing::info!(user = name, "đã tạo tài khoản admin đầu tiên");
        }
    }
    if db.user_count()? == 0 {
        anyhow::bail!("chưa có tài khoản nào: đặt IFC_ADMIN_USER và IFC_ADMIN_PASSWORD");
    }
    db.set_free_limit(cfg.free_projects);
    Ok(Some(db))
}
