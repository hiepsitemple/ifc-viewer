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

mod admin;
mod billing;
mod companies;
mod members;
mod projects;

pub use admin::*;
pub use billing::*;
pub use companies::*;
pub use members::*;
pub use projects::*;

// ---------------------------------------------------------------------------
// Chống dò mật khẩu
// ---------------------------------------------------------------------------

const WINDOW_SECS: i64 = 15 * 60;
/// Sai mật khẩu: theo cặp IP + tên đăng nhập (một người gõ sai chỉ khoá chính họ trên máy đó, không
/// khoá cả văn phòng dùng chung IP), theo IP (dò nhiều tài khoản từ một nơi) và theo tên đăng nhập
/// trên mọi IP (dò một tài khoản từ nhiều nơi).
const MAX_FAILS_PER_IP_USER: u32 = 5;
const MAX_FAILS_PER_IP: u32 = 100;
const MAX_FAILS_PER_USER: u32 = 50;
/// Cửa sổ đếm số tài khoản tự tạo.
pub(super) const SIGNUP_WINDOW_SECS: i64 = 3600;

/// Đếm số lần (đăng nhập sai, tự tạo tài khoản) theo khoá trong một cửa sổ thời gian.
#[derive(Default)]
pub struct Limiter {
    fails: Mutex<HashMap<String, (u32, i64)>>,
}

impl Limiter {
    /// Số giây còn phải chờ nếu `key` đang bị chặn (đã `max` lần trong cửa sổ `window` giây).
    fn blocked_for(&self, key: &str, max: u32, window: i64) -> Option<i64> {
        let map = self.fails.lock().unwrap_or_else(|e| e.into_inner());
        let (n, start) = *map.get(key)?;
        let left = start + window - db::now();
        (n >= max && left > 0).then_some(left)
    }

    fn blocked(&self, key: &str, max: u32) -> Option<i64> {
        self.blocked_for(key, max, WINDOW_SECS)
    }

    fn fail_for(&self, key: &str, window: i64) {
        let now = db::now();
        let mut map = self.fails.lock().unwrap_or_else(|e| e.into_inner());
        // Khoá cũ: mọi cửa sổ đều không quá 1 giờ.
        map.retain(|_, (_, start)| *start + SIGNUP_WINDOW_SECS.max(WINDOW_SECS) > now);
        let e = map.entry(key.to_owned()).or_insert((0, now));
        if e.1 + window <= now {
            *e = (0, now);
        }
        e.0 += 1;
    }

    fn fail(&self, key: &str) {
        self.fail_for(key, WINDOW_SECS)
    }

    fn reset(&self, key: &str) {
        self.fails.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
    }
}

// ---------------------------------------------------------------------------
// Xác thực mọi /api/*
// ---------------------------------------------------------------------------

/// IP của người dùng. Sau proxy (`IFC_TRUST_PROXY`), lấy từ `CF-Connecting-IP` rồi
/// `X-Forwarded-For` (mục đầu), nhưng chỉ khi kết nối đến từ proxy được tin (`IFC_TRUSTED_PROXIES`,
/// rỗng = mọi kết nối). Không thì dùng địa chỉ của kết nối.
pub(crate) fn client_ip(cfg: &crate::config::Config, req: &Request) -> Option<IpAddr> {
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
    if !cfg.trust_proxy {
        return peer;
    }
    let trusted = cfg.trusted_proxies.is_empty() || peer.is_some_and(|p| cfg.trusted_proxies.iter().any(|n| n.contains(p)));
    if !trusted {
        return peer;
    }
    let h = req.headers();
    let from = |name: &str| h.get(name).and_then(|v| v.to_str().ok()).and_then(|v| v.split(',').next()).and_then(|v| v.trim().parse::<IpAddr>().ok());
    from("cf-connecting-ip").or_else(|| from("x-forwarded-for")).or(peer)
}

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
    // Dashboard: tự kiểm tra mã link (không cần đăng nhập).
    let dashboard = path.strip_prefix(api_types::API_DASHBOARD).is_some_and(|r| r.starts_with('/'));
    if dashboard || path == api_types::API_INFO || path == api_types::API_LOGIN || path == api_types::API_SIGNUP || path == api_types::API_STRIPE_WEBHOOK {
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
                .is_some_and(|rest| ["files", "items", "layout", "image", "erection", "photos", "dashboard", "view-images"].iter().any(|p| rest == *p || rest.starts_with(&format!("{p}/"))));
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
// Đăng nhập
// ---------------------------------------------------------------------------

pub async fn login(State(app): State<AppState>, req: Request) -> Result<Response, AppError> {
    let db_ok = db(&app)?;
    let _ = db_ok;
    let ip = client_ip(&app.cfg, &req);
    // Địa chỉ kết nối (proxy nếu có): ghi vào log để biết IP của cloudflared khi đặt IFC_TRUSTED_PROXIES.
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
    let https = is_https(req.headers());
    let bytes = axum::body::to_bytes(req.into_body(), 16 * 1024)
        .await
        .map_err(|_| AppError::new(StatusCode::BAD_REQUEST, "yêu cầu quá lớn"))?;
    let body: LoginRequest = serde_json::from_slice(&bytes).map_err(|_| AppError::new(StatusCode::BAD_REQUEST, "dữ liệu không hợp lệ"))?;
    let username = body.username.trim().to_owned();
    let name = username.to_lowercase();
    let user_key = format!("u:{name}");
    let ip_key = ip.map(|i| format!("ip:{i}"));
    let pair_key = format!("iu:{}:{name}", ip.map(|i| i.to_string()).unwrap_or_default());

    let wait = app
        .limiter
        .blocked(&pair_key, MAX_FAILS_PER_IP_USER)
        .or_else(|| app.limiter.blocked(&user_key, MAX_FAILS_PER_USER))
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
        app.limiter.fail(&pair_key);
        app.limiter.fail(&user_key);
        if let Some(k) = &ip_key {
            app.limiter.fail(k);
        }
        tracing::warn!(user = %username, ip = ?ip, peer = ?peer, "đăng nhập sai");
        return Err(AppError::new(StatusCode::UNAUTHORIZED, "sai tên đăng nhập hoặc mật khẩu"));
    };
    if user.disabled {
        return Err(AppError::new(StatusCode::FORBIDDEN, "tài khoản đã bị khoá"));
    }
    app.limiter.reset(&pair_key);
    let db = db(&app)?;
    let token = db.create_session(user.id)?;
    tracing::info!(user = %user.username, ip = ?ip, peer = ?peer, "đăng nhập");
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
