//! `ifc-server`: server siêu nhẹ cho NAS.
//!
//! - Phục vụ web app (WASM) đã nén sẵn (`.br`/`.gz`) từ `IFC_WEB_DIR`.
//! - `/api/files`: liệt kê, stream (Range/ETag) và upload file `.ifc` trong `IFC_DATA_DIR`.
//! - KHÔNG parse IFC: mọi việc nặng chạy ở client.

mod access;
mod accounts;
mod api;
mod config;
mod dashboard;
mod db;
mod geometry;
mod gz;
mod paths;
mod site;
mod versions;

use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::http::{header, HeaderValue};
use axum::routing::{get, patch, post, put};
use axum::{middleware, Router};
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

use crate::config::Config;

/// Trạng thái dùng chung của server.
pub struct App {
    pub cfg: Config,
    /// Cơ sở dữ liệu tài khoản; None = chạy không tài khoản (như các bản trước).
    pub db: Option<db::Db>,
    pub limiter: accounts::Limiter,
    /// Bản nén gzip làm sẵn của file IFC.
    pub gz: Arc<gz::GzCache>,
}

impl std::ops::Deref for App {
    type Target = Config;
    fn deref(&self) -> &Config {
        &self.cfg
    }
}

fn main() -> anyhow::Result<()> {
    // `ifc-server healthcheck`: dùng cho HEALTHCHECK của Docker (image scratch không có curl).
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        return healthcheck();
    }

    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,tower_http=warn".into()))
        .init();

    let cfg = Config::from_env()?;
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(cfg.workers)
        .max_blocking_threads(4)
        .enable_all()
        .build()?
        .block_on(run(cfg))
}

/// Gọi `GET /healthz` qua TCP thuần, thoát mã 0 nếu server trả 200.
fn healthcheck() -> anyhow::Result<()> {
    use std::io::{Read, Write};
    use std::time::Duration;

    let port = std::env::var("IFC_PORT").ok().and_then(|p| p.parse::<u16>().ok()).unwrap_or(8080);
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut buf = [0u8; 64];
    let n = stream.read(&mut buf)?;
    let head = String::from_utf8_lossy(&buf[..n]);
    if head.starts_with("HTTP/1.1 200") {
        Ok(())
    } else {
        anyhow::bail!("healthcheck thất bại: {}", head.lines().next().unwrap_or(""))
    }
}

async fn run(cfg: Config) -> anyhow::Result<()> {
    if !cfg.data_dir.is_dir() {
        anyhow::bail!("IFC_DATA_DIR không tồn tại: {}", cfg.data_dir.display());
    }
    if cfg.upload_enabled && cfg.auth_token.is_none() && cfg.admin_user.is_none() && !cfg.db_path().exists() {
        tracing::warn!("Upload đang BẬT mà KHÔNG có IFC_AUTH_TOKEN: ai truy cập được server cũng upload được.");
    }
    tracing::info!(
        data = %cfg.data_dir.display(),
        web = %cfg.web_dir.display(),
        upload = cfg.upload_enabled,
        auth = cfg.auth_token.is_some(),
        "ifc-server {} lắng nghe tại http://{}",
        env!("CARGO_PKG_VERSION"),
        cfg.addr
    );

    let db = accounts::open_accounts(&cfg)?;
    if db.is_some() {
        tracing::info!("chế độ tài khoản: BẬT (đăng nhập bắt buộc, file theo dự án)");
    }
    let addr = cfg.addr;
    let gz = gz::GzCache::new(&cfg.data_dir);
    gz.warm(cfg.data_dir.clone());
    let app = build_router(Arc::new(App { cfg, db, limiter: Default::default(), gz }));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>())
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    tracing::info!("đã dừng");
    Ok(())
}

pub fn build_router(cfg: Arc<App>) -> Router {
    use api_types::*;
    let project_file = format!("{API_PROJECTS}/{{id}}/files/{{*path}}");
    let api = Router::new()
        .route(API_INFO, get(api::info))
        .route(API_FILES, get(api::list_files))
        .route(api_types::API_VERSIONS, get(api::list_versions))
        .route(&format!("{}/{{id}}", api_types::API_VERSIONS), get(api::get_version))
        .route(&format!("{}/{{id}}/restore", api_types::API_VERSIONS), post(api::restore_version))
        .route(
            &format!("{API_FILES}/{{*path}}"),
            get(api::get_file)
                // Upload tự giới hạn dung lượng khi stream, nên tắt giới hạn mặc định 2 MB của axum.
                .put(api::put_file)
                .layer(DefaultBodyLimit::disable()),
        )
        // Tài khoản (trả 404 khi server không bật tài khoản)
        .route(API_LOGIN, post(accounts::login))
        .route(API_SIGNUP, post(accounts::signup))
        .route(API_UPGRADE, post(accounts::upgrade))
        .route(API_STRIPE_WEBHOOK, post(accounts::stripe_webhook))
        .route(API_LOGOUT, post(accounts::logout))
        .route(API_ME, get(accounts::get_me).patch(accounts::update_me))
        .route(API_LOGOUT_OTHERS, post(accounts::logout_others))
        .route(API_PASSWORD, post(accounts::change_password))
        .route(API_PROJECTS, get(accounts::list_projects).post(accounts::create_project))
        .route(&format!("{API_PROJECTS}/{{id}}"), axum::routing::delete(accounts::delete_project).patch(accounts::rename_project))
        .route(&format!("{API_PROJECTS}/{{id}}/files"), get(accounts::project_files))
        .route(
            &format!("{API_PROJECTS}/{{id}}/members"),
            get(accounts::project_members).put(accounts::set_project_member).delete(accounts::remove_project_member),
        )
        .route(API_PEOPLE, get(accounts::people))
        .route(api_types::API_PEOPLE_LOOKUP, get(accounts::lookup_person))
        .route(api_types::API_ADMIN_COMPANIES, get(accounts::admin_companies).post(accounts::admin_create_company))
        .route(
            &format!("{}/{{id}}", api_types::API_ADMIN_COMPANIES),
            patch(accounts::admin_update_company).delete(accounts::admin_delete_company),
        )
        .route(&format!("{}/{{id}}", api_types::API_COMPANIES), get(accounts::get_company))
        .route(&format!("{}/{{id}}/members", api_types::API_COMPANIES), post(accounts::add_company_member))
        .route(
            &format!("{}/{{id}}/members/{{user}}", api_types::API_COMPANIES),
            patch(accounts::set_company_member).delete(accounts::remove_company_member),
        )
        .route(&format!("{}/{{id}}/teams", api_types::API_COMPANIES), post(accounts::create_company_team))
        .route(&format!("{API_PROJECTS}/{{id}}/items"), get(accounts::shared_items).post(accounts::create_shared_item))
        .route(
            &format!("{API_PROJECTS}/{{id}}/items/{{item}}"),
            put(accounts::update_shared_item).delete(accounts::delete_shared_item),
        )
        .route(&format!("{API_PROJECTS}/{{id}}/items/{{item}}/reply"), post(accounts::reply_shared_item))
        .route(&format!("{API_PROJECTS}/{{id}}/layout"), get(accounts::get_layout).put(accounts::put_layout))
        .route(&format!("{API_PROJECTS}/{{id}}/access"), get(accounts::folder_access).put(accounts::set_folder_access))
        .route(&format!("{API_PROJECTS}/{{id}}/versions"), get(accounts::project_versions))
        .route(&format!("{API_PROJECTS}/{{id}}/versions/{{ver}}"), get(accounts::get_project_version))
        .route(&format!("{API_PROJECTS}/{{id}}/versions/{{ver}}/restore"), post(accounts::restore_project_version))
        .route(
            &format!("{API_PROJECTS}/{{id}}/image"),
            get(accounts::get_project_image).put(accounts::put_project_image).delete(accounts::delete_project_image),
        )
        .route(
            &project_file,
            get(accounts::get_project_file)
                .put(accounts::put_project_file)
                .delete(accounts::delete_project_file)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(&format!("{API_PROJECTS}/{{id}}/erection"), get(site::get_erection).post(site::set_erection))
        .route(&format!("{API_PROJECTS}/{{id}}/shares"), get(site::list_shares).post(site::create_share))
        .route(&format!("{API_PROJECTS}/{{id}}/shares/{{token}}"), axum::routing::delete(site::delete_share))
        .route(&format!("{API_PROJECTS}/{{id}}/data"), get(site::data_index))
        .route(
            &format!("{API_PROJECTS}/{{id}}/data/{{*path}}"),
            get(site::get_data).put(site::put_data).layer(DefaultBodyLimit::disable()),
        )
        .route(
            &format!("{API_PROJECTS}/{{id}}/geometry/{{*path}}"),
            get(geometry::get_geometry).put(geometry::put_geometry).layer(DefaultBodyLimit::disable()),
        )
        .route(&format!("{API_PROJECTS}/{{id}}/dashboard"), get(dashboard::get_project_dashboard).put(dashboard::put_project_dashboard))
        .route(
            &format!("{API_PROJECTS}/{{id}}/photos"),
            get(dashboard::list_photos).post(dashboard::upload_photo).layer(DefaultBodyLimit::disable()),
        )
        .route(&format!("{API_PROJECTS}/{{id}}/photos/{{photo}}"), get(dashboard::get_photo).delete(dashboard::delete_photo))
        .route(
            &format!("{API_PROJECTS}/{{id}}/photos/{{photo}}/thumb"),
            put(dashboard::put_photo_thumb).layer(DefaultBodyLimit::disable()),
        )
        .route(
            &format!("{API_PROJECTS}/{{id}}/view-images/{{key}}"),
            get(dashboard::get_view_image).put(dashboard::put_view_image).layer(DefaultBodyLimit::disable()),
        )
        .route(&format!("{API_COMPANIES}/{{id}}/dashboards"), get(dashboard::list_links).post(dashboard::create_link))
        .route(&format!("{API_COMPANIES}/{{id}}/dashboards/{{token}}"), axum::routing::delete(dashboard::delete_link))
        .route(&format!("{API_DASHBOARD}/{{token}}"), get(dashboard::feed))
        .route(&format!("{API_DASHBOARD}/{{token}}/projects/{{project}}/views/{{item}}"), get(dashboard::feed_view_image))
        .route(&format!("{API_DASHBOARD}/{{token}}/projects/{{project}}/photos/{{photo}}"), get(dashboard::feed_photo))
        .route(API_TOKENS, get(site::list_tokens).post(site::create_token))
        .route(&format!("{API_TOKENS}/{{id}}"), axum::routing::delete(site::delete_token))
        .route(API_ADMIN_USERS, get(accounts::admin_users).post(accounts::admin_create_user))
        .route(&format!("{API_ADMIN_USERS}/{{id}}"), patch(accounts::admin_update_user))
        .route(API_ADMIN_TEAMS, get(accounts::admin_teams).post(accounts::admin_create_team))
        .route(&format!("{API_ADMIN_TEAMS}/{{id}}"), axum::routing::delete(accounts::admin_delete_team))
        .route(
            &format!("{API_ADMIN_TEAMS}/{{id}}/members/{{user}}"),
            put(accounts::admin_set_member).delete(accounts::admin_remove_member),
        )
        .route(
            &format!("{API_TEAMS}/{{id}}/members/{{user}}"),
            put(accounts::team_set_member).delete(accounts::team_remove_member),
        )
        .route_layer(middleware::from_fn_with_state(cfg.clone(), accounts::require_auth))
        .layer(SetResponseHeaderLayer::overriding(header::CACHE_CONTROL, HeaderValue::from_static("no-cache")));

    // Web app: file băm tên (trunk) cache lâu dài; index.html luôn được kiểm tra lại.
    let index = cfg.web_dir.join("index.html");
    let web = ServeDir::new(&cfg.web_dir)
        .precompressed_br()
        .precompressed_gzip()
        .fallback(ServeFile::new(index));

    Router::new()
        .merge(api)
        .route("/healthz", get(|| async { "ok" }))
        .route(api_types::DASHBOARD_PAGE, get(dashboard::page))
        .fallback_service(web)
        .with_state(cfg)
        // Cho phép WASM đa luồng (SharedArrayBuffer) về sau.
        .layer(SetResponseHeaderLayer::if_not_present(
            header::HeaderName::from_static("cross-origin-opener-policy"),
            HeaderValue::from_static("same-origin"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::HeaderName::from_static("cross-origin-embedder-policy"),
            HeaderValue::from_static("require-corp"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        // Cho phép bản desktop / dev server khác origin gọi API.
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode};
    use tower::ServiceExt;

    fn temp_dir() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ifc-server-test-{}", db::random_token(6)));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("chung.ifc"), b"ISO-10303-21;").unwrap();
        d
    }

    fn app(dir: &std::path::Path) -> Router {
        app_with(dir, |_| {})
    }

    fn app_with(dir: &std::path::Path, f: impl FnOnce(&mut Config)) -> Router {
        let mut cfg = Config {
            data_dir: dir.to_path_buf(),
            web_dir: dir.join("web"),
            addr: "127.0.0.1:0".parse().unwrap(),
            auth_token: None,
            upload_enabled: true,
            max_upload_bytes: 1 << 20,
            workers: 1,
            admin_user: Some("admin".into()),
            admin_password: Some("mat-khau-admin".into()),
            signup: false,
            free_projects: 5,
            stripe_payment_link: None,
            stripe_webhook_secret: None,
            trust_proxy: false,
            trusted_proxies: Vec::new(),
            signups_per_hour: 10,
        };
        f(&mut cfg);
        let db = accounts::open_accounts(&cfg).unwrap();
        let gz = gz::GzCache::new(&cfg.data_dir);
        build_router(Arc::new(App { cfg, db, limiter: Default::default(), gz }))
    }

    async fn call(app: &Router, method: Method, uri: &str, token: Option<&str>, body: Option<serde_json::Value>) -> (StatusCode, serde_json::Value) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            b = b.header("authorization", format!("Bearer {t}"));
        }
        let req = match body {
            Some(v) => b.header("content-type", "application/json").body(Body::from(v.to_string())).unwrap(),
            None => b.body(Body::empty()).unwrap(),
        };
        let res = app.clone().oneshot(req).await.unwrap();
        let code = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (code, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
    }

    async fn login(app: &Router, user: &str, pw: &str) -> String {
        let (code, v) = call(app, Method::POST, "/api/auth/login", None, Some(serde_json::json!({"username": user, "password": pw}))).await;
        assert_eq!(code, StatusCode::OK, "{v}");
        v["token"].as_str().unwrap().to_owned()
    }

    async fn raw(app: &Router, method: Method, uri: &str, token: Option<&str>, body: Vec<u8>, gzip: bool) -> (StatusCode, Vec<u8>, Option<String>) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            b = b.header("authorization", format!("Bearer {t}"));
        }
        if gzip {
            b = b.header("accept-encoding", "gzip");
        }
        let res = app.clone().oneshot(b.body(Body::from(body)).unwrap()).await.unwrap();
        let code = res.status();
        let enc = res.headers().get("content-encoding").and_then(|v| v.to_str().ok()).map(str::to_owned);
        (code, axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap().to_vec(), enc)
    }

    #[tokio::test]
    async fn erection_share_links_api_tokens_and_tables() {
        use serde_json::json;
        use std::io::Write;
        let dir = temp_dir();
        let app = app(&dir);
        let admin = login(&app, "admin", "mat-khau-admin").await;
        let (_, p) = call(&app, Method::POST, "/api/projects", Some(&admin), Some(json!({"name":"Cầu"}))).await;
        let pid = p["id"].as_i64().unwrap();
        let (_, p2) = call(&app, Method::POST, "/api/projects", Some(&admin), Some(json!({"name":"Khác"}))).await;
        let pid2 = p2["id"].as_i64().unwrap();
        let up = format!("/api/projects/{pid}/files/a.ifc");
        assert_eq!(raw(&app, Method::PUT, &up, Some(&admin), b"ISO-10303-21; mau".to_vec(), false).await.0, StatusCode::CREATED);
        // Một người chỉ có quyền Xem.
        let (_, xem) = call(&app, Method::POST, "/api/admin/users", Some(&admin), Some(json!({"username":"xem","display_name":"Xem","password":"mat-khau-xem"}))).await;
        let xem_id = xem["id"].as_i64().unwrap();
        call(&app, Method::PUT, &format!("/api/projects/{pid}/members"), Some(&admin), Some(json!({"user_id": xem_id, "role":"viewer"}))).await;
        let xem_t = login(&app, "xem", "mat-khau-xem").await;

        // Trạng thái lắp dựng: người Xem không sửa được; lắp thì tự điền chế tạo, giao.
        let er = format!("/api/projects/{pid}/erection");
        let mark = json!({"gids":["G1","G2"],"stage":"ere","date":"2027-03-05"});
        assert_eq!(call(&app, Method::POST, &er, Some(&xem_t), Some(mark.clone())).await.0, StatusCode::FORBIDDEN);
        let (code, list) = call(&app, Method::POST, &er, Some(&admin), Some(mark)).await;
        assert_eq!(code, StatusCode::OK, "{list}");
        assert_eq!(list["items"][0]["fab"], "2027-03-05");
        assert_eq!(list["items"][1]["ere"], "2027-03-05");
        let bad = json!({"gids":["G1"],"stage":"fab","date":"05/03/2027"});
        assert_eq!(call(&app, Method::POST, &er, Some(&admin), Some(bad)).await.0, StatusCode::BAD_REQUEST);
        call(&app, Method::POST, &er, Some(&admin), Some(json!({"gids":["G2"]}))).await;
        let (_, list) = call(&app, Method::GET, &er, Some(&xem_t), None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 1);

        // Link chia sẻ: chỉ Quản lý tạo; khách chỉ đọc được đúng dự án đó.
        let sh = format!("/api/projects/{pid}/shares");
        assert_eq!(call(&app, Method::POST, &sh, Some(&xem_t), Some(json!({"label":"CĐT","days":7}))).await.0, StatusCode::FORBIDDEN);
        let (code, link) = call(&app, Method::POST, &sh, Some(&admin), Some(json!({"label":"CĐT","days":7}))).await;
        assert_eq!(code, StatusCode::CREATED, "{link}");
        let guest = link["token"].as_str().unwrap().to_owned();
        let (_, me) = call(&app, Method::GET, "/api/auth/me", Some(&guest), None).await;
        assert_eq!(me["share"]["project"], pid);
        let (_, projects) = call(&app, Method::GET, "/api/projects", Some(&guest), None).await;
        assert_eq!(projects["projects"].as_array().unwrap().len(), 1);
        assert_eq!(projects["projects"][0]["role"], "viewer");
        assert_eq!(raw(&app, Method::GET, &up, Some(&guest), Vec::new(), false).await.0, StatusCode::OK);
        assert_eq!(call(&app, Method::GET, &er, Some(&guest), None).await.0, StatusCode::OK);
        assert_eq!(raw(&app, Method::PUT, &up, Some(&guest), b"x".to_vec(), false).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::POST, &format!("/api/projects/{pid}/items"), Some(&guest), Some(json!({"kind":"note","scope":"","data":{}}))).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::GET, "/api/people", Some(&guest), None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::GET, &format!("/api/projects/{pid}/members"), Some(&guest), None).await.0, StatusCode::FORBIDDEN);
        assert_ne!(call(&app, Method::GET, &format!("/api/projects/{pid2}/files"), Some(&guest), None).await.0, StatusCode::OK);
        // Thu hồi: link hết dùng được.
        assert_eq!(call(&app, Method::DELETE, &format!("{sh}/{guest}"), Some(&admin), None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, Method::GET, "/api/auth/me", Some(&guest), None).await.0, StatusCode::UNAUTHORIZED);

        // Bảng dữ liệu: người Sửa gửi lên (gzip), token API đọc được (json/csv), file đổi thì báo cũ.
        let table = json!({"file":"a.ifc","size":17,"columns":["GlobalId","Name"],"rows":[["G1","Cột C1"]]}).to_string();
        let gz = |s: &str| {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            e.write_all(s.as_bytes()).unwrap();
            e.finish().unwrap()
        };
        let data = format!("/api/projects/{pid}/data/a.ifc");
        assert_eq!(raw(&app, Method::PUT, &format!("{data}?size=17&rows=1"), Some(&xem_t), gz(&table), false).await.0, StatusCode::FORBIDDEN);
        assert_eq!(raw(&app, Method::PUT, &format!("{data}?size=17&rows=1"), Some(&admin), table.clone().into_bytes(), false).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(raw(&app, Method::PUT, &format!("{data}?size=17&rows=1"), Some(&admin), gz(&table), false).await.0, StatusCode::NO_CONTENT);
        assert_eq!(raw(&app, Method::PUT, &format!("{data}?format=csv&size=17&rows=1"), Some(&admin), gz("GlobalId,Name\nG1,Cột C1\n"), false).await.0, StatusCode::NO_CONTENT);

        let (code, tok) = call(&app, Method::POST, "/api/auth/tokens", Some(&xem_t), Some(json!({"name":"Excel"}))).await;
        assert_eq!(code, StatusCode::CREATED, "{tok}");
        let api = tok["token"].as_str().unwrap().to_owned();
        let (_, idx) = call(&app, Method::GET, &format!("/api/projects/{pid}/data"), Some(&api), None).await;
        assert_eq!(idx["tables"][0]["file"], "a.ifc");
        assert_eq!(idx["tables"][0]["stale"], false);
        let (code, body, enc) = raw(&app, Method::GET, &data, Some(&api), Vec::new(), false).await;
        assert_eq!((code, enc), (StatusCode::OK, None));
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["rows"][0][1], "Cột C1");
        let (_, _, enc) = raw(&app, Method::GET, &format!("{data}?format=csv"), Some(&api), Vec::new(), true).await;
        assert_eq!(enc.as_deref(), Some("gzip"));
        // Token API chỉ đọc, không tạo được token khác.
        assert_eq!(raw(&app, Method::PUT, &up, Some(&api), b"x".to_vec(), false).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::GET, "/api/auth/tokens", Some(&api), None).await.0, StatusCode::FORBIDDEN);
        let (_, toks) = call(&app, Method::GET, "/api/auth/tokens", Some(&xem_t), None).await;
        assert!(toks["tokens"][0]["last_used"].is_i64());
        // Hình dựng sẵn: người Xem không gửi được, người Sửa gửi được; ai xem file cũng tải được.
        let geo = format!("/api/projects/{pid}/geometry/a.ifc");
        let mut blob = b"IFCG".to_vec();
        blob.extend_from_slice(&1u32.to_le_bytes());
        blob.extend_from_slice(b"du lieu");
        assert_eq!(raw(&app, Method::GET, &format!("{geo}?v=1"), Some(&xem_t), Vec::new(), false).await.0, StatusCode::NOT_FOUND);
        assert_eq!(raw(&app, Method::PUT, &format!("{geo}?v=1&size=17"), Some(&xem_t), blob.clone(), false).await.0, StatusCode::FORBIDDEN);
        assert_eq!(raw(&app, Method::PUT, &format!("{geo}?v=1&size=17"), Some(&admin), b"rac".to_vec(), false).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(raw(&app, Method::PUT, &format!("{geo}?v=2&size=17"), Some(&admin), blob.clone(), false).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(raw(&app, Method::PUT, &format!("{geo}?v=1&size=99"), Some(&admin), blob.clone(), false).await.0, StatusCode::CONFLICT);
        assert_eq!(raw(&app, Method::PUT, &format!("{geo}?v=1&size=17"), Some(&admin), blob.clone(), false).await.0, StatusCode::NO_CONTENT);
        let (code, body, _) = raw(&app, Method::GET, &format!("{geo}?v=1"), Some(&xem_t), Vec::new(), false).await;
        assert_eq!((code, body), (StatusCode::OK, blob.clone()));
        assert_eq!(raw(&app, Method::GET, &format!("{geo}?v=1&check=true"), Some(&xem_t), Vec::new(), false).await.0, StatusCode::NO_CONTENT);
        // Client dựng hình kiểu khác (phiên bản khác): coi như chưa có.
        assert_eq!(raw(&app, Method::GET, &format!("{geo}?v=2"), Some(&xem_t), Vec::new(), false).await.0, StatusCode::NOT_FOUND);
        // Dự án khác không đọc được.
        assert_ne!(raw(&app, Method::GET, &format!("/api/projects/{pid2}/geometry/a.ifc?v=1"), Some(&xem_t), Vec::new(), false).await.0, StatusCode::OK);
        // File IFC đổi: bảng báo cũ.
        raw(&app, Method::PUT, &format!("{up}?overwrite=true"), Some(&admin), b"ISO-10303-21; ban moi dai hon".to_vec(), false).await;
        // ... và hình dựng sẵn của bản cũ hết hiệu lực.
        assert_eq!(raw(&app, Method::GET, &format!("{geo}?v=1"), Some(&xem_t), Vec::new(), false).await.0, StatusCode::NOT_FOUND);
        let (_, idx) = call(&app, Method::GET, &format!("/api/projects/{pid}/data"), Some(&api), None).await;
        assert_eq!(idx["tables"][0]["stale"], true);
        // Xoá token: hết dùng được.
        let tid = tok["id"].as_i64().unwrap();
        assert_eq!(call(&app, Method::DELETE, &format!("/api/auth/tokens/{tid}"), Some(&xem_t), None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, Method::GET, &format!("/api/projects/{pid}/data"), Some(&api), None).await.0, StatusCode::UNAUTHORIZED);
    }

    /// Đăng nhập từ một IP cụ thể (giả kết nối đến từ `peer`, kèm header `CF-Connecting-IP` nếu có).
    /// Dashboard công ty: cài đặt dự án, ảnh công trường, ảnh view lớn, link không cần đăng nhập.
    #[tokio::test]
    async fn company_dashboard_photos_and_links() {
        use serde_json::json;
        let dir = temp_dir();
        let app = app(&dir);
        let admin = login(&app, "admin", "mat-khau-admin").await;
        let (_, c) = call(&app, Method::POST, "/api/admin/companies", Some(&admin), Some(json!({"name":"Steeleom","licenses":2}))).await;
        let cid = c["id"].as_i64().unwrap();
        let (code, v) = call(&app, Method::POST, &format!("/api/companies/{cid}/members"), Some(&admin),
            Some(json!({"username":"ql","display_name":"Quản lý","password":"mat-khau-ql","pro":true}))).await;
        assert!(code.is_success(), "{v}");
        let (_, d) = call(&app, Method::GET, &format!("/api/companies/{cid}"), Some(&admin), None).await;
        let ql_id = d["members"][0]["user_id"].as_i64().unwrap();
        call(&app, Method::PATCH, &format!("/api/companies/{cid}/members/{ql_id}"), Some(&admin), Some(json!({"admin":true}))).await;
        let ql = login(&app, "ql", "mat-khau-ql").await;
        let (_, team) = call(&app, Method::POST, &format!("/api/companies/{cid}/teams"), Some(&ql), Some(json!({"name":"Kết cấu"}))).await;
        let (code, p) = call(&app, Method::POST, "/api/projects", Some(&ql), Some(json!({"name":"Leroy Merlin","team_id":team["id"]}))).await;
        assert!(code.is_success(), "{p}");
        let pid = p["id"].as_i64().unwrap();

        // Link dashboard: chỉ quản trị công ty tạo; trang và dữ liệu mở được không cần đăng nhập.
        let (code, link) = call(&app, Method::POST, &format!("/api/companies/{cid}/dashboards"), Some(&ql), Some(json!({"label":"TV"}))).await;
        assert_eq!(code, StatusCode::CREATED, "{link}");
        let tok = link["token"].as_str().unwrap().to_owned();
        let (code, feed) = call(&app, Method::GET, &format!("/api/dashboard/{tok}"), None, None).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(feed["company"], "Steeleom");
        assert_eq!(feed["projects"].as_array().unwrap().len(), 0, "dự án chưa bật hiện trên dashboard");
        assert_eq!(call(&app, Method::GET, &format!("/api/dashboard/{}", "0".repeat(40)), None, None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(raw(&app, Method::GET, "/dashboard", None, Vec::new(), false).await.0, StatusCode::OK);

        let dash = format!("/api/projects/{pid}/dashboard");
        let (code, v) = call(&app, Method::PUT, &dash, Some(&ql), Some(json!({"location":"Reims","note":"Lắp dầm tầng 2","show":true}))).await;
        assert_eq!(code, StatusCode::OK, "{v}");

        // Ảnh công trường: chỉ JPEG; ảnh nhỏ; khách dashboard xem được.
        let jpeg = b"\xFF\xD8\xFF\xE0 anh".to_vec();
        let photos = format!("/api/projects/{pid}/photos?name=IMG_1.jpg&w=2560&h=1920");
        assert_eq!(raw(&app, Method::POST, &photos, Some(&ql), b"not jpeg".to_vec(), false).await.0, StatusCode::BAD_REQUEST);
        let (code, body, _) = raw(&app, Method::POST, &photos, Some(&ql), jpeg.clone(), false).await;
        assert_eq!(code, StatusCode::CREATED);
        let photo: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let ph = photo["id"].as_i64().unwrap();
        assert_eq!(photo["by"], "Quản lý");
        assert_eq!(raw(&app, Method::PUT, &format!("/api/projects/{pid}/photos/{ph}/thumb"), Some(&ql), b"\xFF\xD8\xFF nho".to_vec(), false).await.0, StatusCode::NO_CONTENT);
        let (_, t, _) = raw(&app, Method::GET, &format!("/api/projects/{pid}/photos/{ph}?thumb=1"), Some(&ql), Vec::new(), false).await;
        assert!(t.ends_with(b"nho"));

        // View có ảnh lớn.
        let key = "0123456789abcdef0123456789abcdef";
        let (_, item) = call(&app, Method::POST, &format!("/api/projects/{pid}/items"), Some(&ql),
            Some(json!({"kind":"view","scope":"a","data":{"name":"Mặt tiền","big":key,"order":2.0}}))).await;
        call(&app, Method::POST, &format!("/api/projects/{pid}/items"), Some(&ql),
            Some(json!({"kind":"view","scope":"a","data":{"name":"Nhỏ","image":"AAAA","order":1.0}}))).await;
        call(&app, Method::POST, &format!("/api/projects/{pid}/items"), Some(&ql),
            Some(json!({"kind":"view","scope":"a","data":{"name":"Không ảnh"}}))).await;
        assert_eq!(raw(&app, Method::PUT, &format!("/api/projects/{pid}/view-images/{key}"), Some(&ql), jpeg.clone(), false).await.0, StatusCode::NO_CONTENT);
        assert_eq!(raw(&app, Method::PUT, &format!("/api/projects/{pid}/view-images/xyz"), Some(&ql), jpeg.clone(), false).await.0, StatusCode::BAD_REQUEST);

        let (_, feed) = call(&app, Method::GET, &format!("/api/dashboard/{tok}"), None, None).await;
        let fp = &feed["projects"][0];
        assert_eq!(fp["name"], "Leroy Merlin");
        assert_eq!(fp["location"], "Reims");
        assert_eq!(fp["photos"], json!([ph]));
        let views = fp["views"].as_array().unwrap();
        assert_eq!(views.iter().map(|v| v["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Nhỏ", "Mặt tiền"]);
        assert_eq!(views[0]["thumb"], "AAAA");
        assert_eq!(views[1]["big"], true);
        let vid = item["id"].as_i64().unwrap();
        let (code, b, _) = raw(&app, Method::GET, &format!("/api/dashboard/{tok}/projects/{pid}/views/{vid}"), None, Vec::new(), false).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(b, jpeg);
        assert_eq!(raw(&app, Method::GET, &format!("/api/dashboard/{tok}/projects/{pid}/photos/{ph}"), None, Vec::new(), false).await.0, StatusCode::OK);

        // Xoá view thì xoá ảnh lớn; tắt hiện trên dashboard thì khách không xem được dự án.
        call(&app, Method::DELETE, &format!("/api/projects/{pid}/items/{vid}"), Some(&ql), None).await;
        assert!(!dir.join(".ifc-viewer/viewimg").join(pid.to_string()).join(format!("{key}.jpg")).exists());
        call(&app, Method::PUT, &dash, Some(&ql), Some(json!({"location":"Reims","note":"","show":false}))).await;
        assert_eq!(raw(&app, Method::GET, &format!("/api/dashboard/{tok}/projects/{pid}/photos/{ph}"), None, Vec::new(), false).await.0, StatusCode::NOT_FOUND);

        // Thu hồi link.
        assert_eq!(call(&app, Method::DELETE, &format!("/api/companies/{cid}/dashboards/{tok}"), Some(&ql), None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, Method::GET, &format!("/api/dashboard/{tok}"), None, None).await.0, StatusCode::NOT_FOUND);
        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn login_from(app: &Router, peer: &str, cf: Option<&str>, user: &str, pw: &str) -> StatusCode {
        let mut b = Request::builder().method(Method::POST).uri("/api/auth/login").header("content-type", "application/json");
        if let Some(ip) = cf {
            b = b.header("cf-connecting-ip", ip);
        }
        let mut req = b.body(Body::from(serde_json::json!({"username": user, "password": pw}).to_string())).unwrap();
        let addr: std::net::SocketAddr = format!("{peer}:5000").parse().unwrap();
        req.extensions_mut().insert(axum::extract::ConnectInfo(addr));
        app.clone().oneshot(req).await.unwrap().status()
    }

    /// Sai mật khẩu khoá theo cặp IP + tên: người khác cùng IP và cùng người ở máy khác vẫn vào được.
    /// Sau Cloudflare: IP lấy từ `CF-Connecting-IP`, chỉ khi kết nối đến từ proxy được tin.
    #[tokio::test]
    async fn wrong_password_locks_only_that_ip_and_user() {
        use serde_json::json;
        let dir = temp_dir();
        let app = app_with(&dir, |c| {
            c.trust_proxy = true;
            c.trusted_proxies = vec![config::IpNet::parse("172.16.0.0/12").unwrap()];
        });
        let admin = login(&app, "admin", "mat-khau-admin").await;
        for u in ["an", "binh"] {
            let body = json!({"username": u, "display_name": u, "password": format!("mat-khau-{u}"), "is_admin": false});
            assert_eq!(call(&app, Method::POST, "/api/admin/users", Some(&admin), Some(body)).await.0, StatusCode::CREATED);
        }
        // Qua cloudflared (172.18.0.5): An ở văn phòng (IP 1.1.1.1) gõ sai 5 lần.
        for _ in 0..5 {
            assert_eq!(login_from(&app, "172.18.0.5", Some("1.1.1.1"), "an", "sai-sai-sai").await, StatusCode::UNAUTHORIZED);
        }
        assert_eq!(login_from(&app, "172.18.0.5", Some("1.1.1.1"), "an", "mat-khau-an").await, StatusCode::TOO_MANY_REQUESTS);
        // Bình cùng văn phòng vẫn vào được; An ở nhà (IP khác) cũng vậy.
        assert_eq!(login_from(&app, "172.18.0.5", Some("1.1.1.1"), "binh", "mat-khau-binh").await, StatusCode::OK);
        assert_eq!(login_from(&app, "172.18.0.5", Some("2.2.2.2"), "an", "mat-khau-an").await, StatusCode::OK);
        // Kết nối không đến từ proxy được tin: header bị bỏ qua, dùng IP kết nối (8.8.8.8).
        for _ in 0..5 {
            login_from(&app, "8.8.8.8", Some("3.3.3.3"), "binh", "sai-sai-sai").await;
        }
        assert_eq!(login_from(&app, "8.8.8.8", Some("4.4.4.4"), "binh", "mat-khau-binh").await, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(login_from(&app, "172.18.0.5", Some("3.3.3.3"), "binh", "mat-khau-binh").await, StatusCode::OK);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Số tài khoản tự tạo mỗi giờ theo IP chỉnh được (`IFC_SIGNUPS_PER_HOUR`).
    #[tokio::test]
    async fn signups_per_hour_is_configurable() {
        let dir = temp_dir();
        let app = app_with(&dir, |c| {
            c.signup = true;
            c.signups_per_hour = 2;
        });
        let signup = |name: &str, peer: &str| {
            let mut req = Request::builder()
                .method(Method::POST)
                .uri("/api/auth/signup")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::json!({"username": name, "display_name": name, "password": "mat-khau-dai", "email": ""}).to_string()))
                .unwrap();
            req.extensions_mut().insert(axum::extract::ConnectInfo::<std::net::SocketAddr>(format!("{peer}:1").parse().unwrap()));
            let app = app.clone();
            async move { app.oneshot(req).await.unwrap().status() }
        };
        assert_eq!(signup("k1", "5.5.5.5").await, StatusCode::CREATED);
        assert_eq!(signup("k2", "5.5.5.5").await, StatusCode::CREATED);
        assert_eq!(signup("k3", "5.5.5.5").await, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(signup("k3", "6.6.6.6").await, StatusCode::CREATED);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ip_ranges() {
        let n = config::IpNet::parse("172.16.0.0/12").unwrap();
        assert!(n.contains("172.18.0.5".parse().unwrap()));
        assert!(n.contains("::ffff:172.20.1.1".parse().unwrap()));
        assert!(!n.contains("172.32.0.1".parse().unwrap()));
        assert!(config::IpNet::parse("10.0.0.7").unwrap().contains("10.0.0.7".parse().unwrap()));
        assert!(!config::IpNet::parse("10.0.0.7").unwrap().contains("10.0.0.8".parse().unwrap()));
        assert!(config::IpNet::parse("fd00::/8").unwrap().contains("fd12::1".parse().unwrap()));
        assert!(config::IpNet::parse("1.2.3.4/40").is_err());
        assert!(config::IpNet::parse("cloudflared").is_err());
    }

    #[tokio::test]
    async fn signup_free_limit_and_stripe_premium() {
        use serde_json::json;
        let dir = temp_dir();
        // Mặc định không cho tự đăng ký.
        let closed = app(&dir.join("a"));
        let body = json!({"username":"khach","password":"mat-khau-1","email":"khach@example.com"});
        assert_eq!(call(&closed, Method::POST, "/api/auth/signup", None, Some(body.clone())).await.0, StatusCode::FORBIDDEN);

        let app = app_with(&dir.join("b"), |c| {
            c.signup = true;
            c.free_projects = 2;
            c.stripe_payment_link = Some("https://buy.stripe.com/test_abc".into());
            c.stripe_webhook_secret = Some("whsec_test".into());
        });
        let (_, info) = call(&app, Method::GET, "/api/info", None, None).await;
        assert_eq!(info["signup"], true);
        let (code, v) = call(&app, Method::POST, "/api/auth/signup", None, Some(body.clone())).await;
        assert_eq!(code, StatusCode::CREATED, "{v}");
        let token = v["token"].as_str().unwrap().to_owned();
        let id = v["me"]["user"]["id"].as_i64().unwrap();
        assert_eq!(v["me"]["plan"]["max_projects"], 2);
        // Trùng tên: lỗi.
        assert_eq!(call(&app, Method::POST, "/api/auth/signup", None, Some(body)).await.0, StatusCode::BAD_REQUEST);

        // Gói miễn phí: dự án trong máy tính chung vào hạn mức.
        let (code, pa) = call(&app, Method::POST, "/api/projects", Some(&token), Some(json!({"name":"A","local_projects":1}))).await;
        assert_eq!(code, StatusCode::CREATED);
        // Đổi tên dự án của mình; tên rỗng bị từ chối.
        let pid = pa["id"].as_i64().unwrap();
        let uri = format!("/api/projects/{pid}");
        assert_eq!(call(&app, Method::PATCH, &uri, Some(&token), Some(json!({"name":"Nhà A2"}))).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, Method::PATCH, &uri, Some(&token), Some(json!({"name":"  "}))).await.0, StatusCode::BAD_REQUEST);
        let (_, list) = call(&app, Method::GET, "/api/projects", Some(&token), None).await;
        assert_eq!(list["projects"][0]["name"], "Nhà A2");
        let (code, _) = call(&app, Method::POST, "/api/projects", Some(&token), Some(json!({"name":"B","local_projects":1}))).await;
        assert_eq!(code, StatusCode::PAYMENT_REQUIRED);
        let (_, me) = call(&app, Method::GET, "/api/auth/me", Some(&token), None).await;
        assert_eq!(me["plan"]["used_projects"], 1);

        // Link thanh toán gắn id và email.
        let (_, up) = call(&app, Method::POST, "/api/billing/upgrade", Some(&token), None).await;
        assert_eq!(up["url"], format!("https://buy.stripe.com/test_abc?client_reference_id={id}&prefilled_email=khach%40example.com"));

        // Webhook: sai chữ ký bị từ chối, đúng chữ ký thì bật Premium.
        let ev = json!({"type":"checkout.session.completed","data":{"object":{"client_reference_id": id.to_string(),"customer":"cus_1","payment_status":"paid"}}}).to_string();
        let t = db::now();
        let sign = |secret: &str| {
            use hmac::{Hmac, KeyInit, Mac};
            let mut m = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
            m.update(format!("{t}.{ev}").as_bytes());
            m.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let hook = |sig: String| {
            Request::builder()
                .method(Method::POST)
                .uri("/api/billing/stripe-webhook")
                .header("stripe-signature", format!("t={t},v1={sig}"))
                .body(Body::from(ev.clone()))
                .unwrap()
        };
        assert_eq!(app.clone().oneshot(hook(sign("whsec_khac"))).await.unwrap().status(), StatusCode::BAD_REQUEST);
        assert_eq!(app.clone().oneshot(hook(sign("whsec_test"))).await.unwrap().status(), StatusCode::OK);
        let (_, me) = call(&app, Method::GET, "/api/auth/me", Some(&token), None).await;
        assert_eq!(me["plan"]["premium"], true);
        assert!(me["plan"]["max_projects"].is_null());
        let (code, _) = call(&app, Method::POST, "/api/projects", Some(&token), Some(json!({"name":"B","local_projects":4}))).await;
        assert_eq!(code, StatusCode::CREATED);

        // Huỷ gói: về miễn phí.
        let ev2 = json!({"type":"customer.subscription.deleted","data":{"object":{"customer":"cus_1"}}}).to_string();
        let mut m = <hmac::Hmac<sha2::Sha256> as hmac::KeyInit>::new_from_slice(b"whsec_test").unwrap();
        hmac::Mac::update(&mut m, format!("{t}.{ev2}").as_bytes());
        let sig: String = hmac::Mac::finalize(m).into_bytes().iter().map(|b| format!("{b:02x}")).collect();
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/billing/stripe-webhook")
            .header("stripe-signature", format!("t={t},v1={sig}"))
            .body(Body::from(ev2))
            .unwrap();
        assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::OK);
        let (_, me) = call(&app, Method::GET, "/api/auth/me", Some(&token), None).await;
        assert_eq!(me["plan"]["premium"], false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn accounts_projects_and_permissions() {
        let dir = temp_dir();
        let app = app(&dir);
        use serde_json::json;

        // Chưa đăng nhập: /api/info mở, còn lại 401.
        let (code, info) = call(&app, Method::GET, "/api/info", None, None).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(info["accounts"], true);
        assert_eq!(call(&app, Method::GET, "/api/files", None, None).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(call(&app, Method::GET, "/api/projects", None, None).await.0, StatusCode::UNAUTHORIZED);

        // Sai mật khẩu
        let (code, _) = call(&app, Method::POST, "/api/auth/login", None, Some(json!({"username":"admin","password":"sai-mat-khau"}))).await;
        assert_eq!(code, StatusCode::UNAUTHORIZED);

        let admin = login(&app, "admin", "mat-khau-admin").await;
        // Admin tạo 2 người, 1 nhóm
        let (code, an) = call(&app, Method::POST, "/api/admin/users", Some(&admin), Some(json!({"username":"an","display_name":"An","password":"mat-khau-an"}))).await;
        assert_eq!(code, StatusCode::CREATED, "{an}");
        let (_, binh) = call(&app, Method::POST, "/api/admin/users", Some(&admin), Some(json!({"username":"binh","display_name":"Bình","password":"mat-khau-binh"}))).await;
        let (_, team) = call(&app, Method::POST, "/api/admin/teams", Some(&admin), Some(json!({"name":"Kết cấu"}))).await;
        let (tid, an_id, binh_id) = (team["id"].as_i64().unwrap(), an["id"].as_i64().unwrap(), binh["id"].as_i64().unwrap());
        assert_eq!(call(&app, Method::PUT, &format!("/api/admin/teams/{tid}/members/{an_id}"), Some(&admin), Some(json!({"role":"manager"}))).await.0, StatusCode::NO_CONTENT);
        call(&app, Method::PUT, &format!("/api/admin/teams/{tid}/members/{binh_id}"), Some(&admin), Some(json!({"role":"viewer"}))).await;

        let an_t = login(&app, "an", "mat-khau-an").await;
        let binh_t = login(&app, "binh", "mat-khau-binh").await;
        // Người thường không vào được trang quản trị
        assert_eq!(call(&app, Method::GET, "/api/admin/users", Some(&an_t), None).await.0, StatusCode::FORBIDDEN);

        // An (Quản lý nhóm) tạo dự án nhóm và dự án cá nhân; Bình (Xem) không tạo được dự án nhóm.
        let (code, p_team) = call(&app, Method::POST, "/api/projects", Some(&an_t), Some(json!({"name":"Cầu X","team_id":tid}))).await;
        assert_eq!(code, StatusCode::CREATED, "{p_team}");
        let (_, p_own) = call(&app, Method::POST, "/api/projects", Some(&an_t), Some(json!({"name":"Nhà riêng"}))).await;
        assert_eq!(call(&app, Method::POST, "/api/projects", Some(&binh_t), Some(json!({"name":"X","team_id":tid}))).await.0, StatusCode::FORBIDDEN);
        let (pt, po) = (p_team["id"].as_i64().unwrap(), p_own["id"].as_i64().unwrap());

        // Upload vào dự án nhóm (An: Quản lý)
        let put = |tok: &str, uri: String| {
            Request::builder().method(Method::PUT).uri(uri).header("authorization", format!("Bearer {tok}")).body(Body::from("ISO-10303-21;")).unwrap()
        };
        let res = app.clone().oneshot(put(&an_t, format!("/api/projects/{pt}/files/KC/dam.ifc"))).await.unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        // Bình thuộc nhóm nhưng chưa là thành viên dự án: không thấy dự án
        assert_eq!(call(&app, Method::GET, &format!("/api/projects/{pt}/files"), Some(&binh_t), None).await.0, StatusCode::NOT_FOUND);
        // Bình không phải Quản lý dự án: không sửa thành viên được
        let add_binh = json!({"user_id": binh_id, "role": "viewer"});
        assert_eq!(call(&app, Method::PUT, &format!("/api/projects/{pt}/members"), Some(&binh_t), Some(add_binh.clone())).await.0, StatusCode::NOT_FOUND);
        // An (Quản lý dự án, người tạo) thêm Bình với quyền Xem
        let (code, members) = call(&app, Method::PUT, &format!("/api/projects/{pt}/members"), Some(&an_t), Some(add_binh)).await;
        assert_eq!(code, StatusCode::OK, "{members}");
        assert_eq!(members["members"].as_array().unwrap().len(), 2);
        // An không tự hạ quyền của mình được
        let demote = json!({"user_id": an_id, "role": "viewer"});
        assert_eq!(call(&app, Method::PUT, &format!("/api/projects/{pt}/members"), Some(&an_t), Some(demote)).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(call(&app, Method::GET, "/api/people", Some(&binh_t), None).await.0, StatusCode::OK);
        // Bình chỉ Xem: không upload được, nhưng liệt kê và tải được
        let res = app.clone().oneshot(put(&binh_t, format!("/api/projects/{pt}/files/b.ifc"))).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        // Bình (Xem) xem được danh sách thành viên nhưng không thêm người được
        let (code, mem) = call(&app, Method::GET, &format!("/api/projects/{pt}/members"), Some(&binh_t), None).await;
        assert_eq!((code, mem["members"].as_array().unwrap().len()), (StatusCode::OK, 2));
        let add_team = json!({"team_id": tid, "role": "viewer"});
        assert_eq!(call(&app, Method::PUT, &format!("/api/projects/{pt}/members"), Some(&binh_t), Some(add_team.clone())).await.0, StatusCode::FORBIDDEN);
        // Lên Sửa: thêm được nhóm mới (Xem), nhưng không đổi quyền người có sẵn, không cấp Quản lý
        call(&app, Method::PUT, &format!("/api/projects/{pt}/members"), Some(&an_t), Some(json!({"user_id": binh_id, "role": "editor"}))).await;
        let as_mgr = json!({"team_id": tid, "role": "manager"});
        assert_eq!(call(&app, Method::PUT, &format!("/api/projects/{pt}/members"), Some(&binh_t), Some(as_mgr)).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::PUT, &format!("/api/projects/{pt}/members"), Some(&binh_t), Some(add_team.clone())).await.0, StatusCode::OK);
        assert_eq!(call(&app, Method::PUT, &format!("/api/projects/{pt}/members"), Some(&binh_t), Some(json!({"team_id": tid, "role": "editor"}))).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::DELETE, &format!("/api/projects/{pt}/members?team={tid}"), Some(&binh_t), None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::DELETE, &format!("/api/projects/{pt}/members?team={tid}"), Some(&an_t), None).await.0, StatusCode::OK);
        call(&app, Method::PUT, &format!("/api/projects/{pt}/members"), Some(&an_t), Some(json!({"user_id": binh_id, "role": "viewer"}))).await;
        let (code, list) = call(&app, Method::GET, &format!("/api/projects/{pt}/files"), Some(&binh_t), None).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(list["files"][0]["path"], "KC/dam.ifc");
        assert_eq!(call(&app, Method::GET, &format!("/api/projects/{pt}/files/KC/dam.ifc"), Some(&binh_t), None).await.0, StatusCode::OK);
        // Dự án cá nhân của An: Bình không thấy
        assert_eq!(call(&app, Method::GET, &format!("/api/projects/{po}/files"), Some(&binh_t), None).await.0, StatusCode::NOT_FOUND);
        let (_, projects) = call(&app, Method::GET, "/api/projects", Some(&binh_t), None).await;
        let names: Vec<_> = projects["projects"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_owned()).collect();
        assert_eq!(names, ["Cầu X"]);

        // Ghi chú dùng chung: Bình (Xem) thêm ghi chú, An trả lời; Bình không sửa được ghi chú
        // của An nhưng đổi được trạng thái; Bình không lưu được cây thư mục.
        let items = format!("/api/projects/{pt}/items");
        let (code, note) = call(&app, Method::POST, &items, Some(&binh_t), Some(json!({"kind":"note","scope":"a#1","data":{"text":"Thiếu bu lông","status":"open"}}))).await;
        assert_eq!(code, StatusCode::CREATED, "{note}");
        assert_eq!(note["author"], "Bình");
        let nid = note["id"].as_i64().unwrap();
        let (code, replied) = call(&app, Method::POST, &format!("{items}/{nid}/reply"), Some(&an_t), Some(json!({"text":"Đã bổ sung"}))).await;
        assert_eq!(code, StatusCode::OK, "{replied}");
        assert_eq!(replied["data"]["replies"][0]["author"], "An");
        let (_, an_note) = call(&app, Method::POST, &items, Some(&an_t), Some(json!({"kind":"note","scope":"a#1","data":{"text":"Của An","status":"open"}}))).await;
        let aid = an_note["id"].as_i64().unwrap();
        let (code, changed) = call(&app, Method::PUT, &format!("{items}/{aid}"), Some(&binh_t), Some(json!({"data":{"text":"Sửa bậy","status":"done"}}))).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(changed["data"]["text"], "Của An", "người Xem chỉ đổi trạng thái");
        assert_eq!(changed["data"]["status"], "done");
        assert_eq!(call(&app, Method::DELETE, &format!("{items}/{aid}"), Some(&binh_t), None).await.0, StatusCode::FORBIDDEN);
        // Người tạo sửa: câu trả lời trên server được giữ nguyên
        let (_, own) = call(&app, Method::PUT, &format!("{items}/{nid}"), Some(&binh_t), Some(json!({"data":{"text":"Thiếu 2 bu lông","status":"open"}}))).await;
        assert_eq!(own["data"]["replies"].as_array().map(|a| a.len()), Some(1));
        let (_, list) = call(&app, Method::GET, &items, Some(&binh_t), None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 2);
        assert_eq!(call(&app, Method::GET, &format!("/api/projects/{po}/items"), Some(&binh_t), None).await.0, StatusCode::NOT_FOUND);
        let layout = format!("/api/projects/{pt}/layout");
        assert_eq!(call(&app, Method::PUT, &layout, Some(&binh_t), Some(json!({"folders":[]}))).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::PUT, &layout, Some(&an_t), Some(json!({"folders":[]}))).await.0, StatusCode::OK);
        let (_, l) = call(&app, Method::GET, &layout, Some(&binh_t), None).await;
        assert_eq!(l["updated_by"], "An");

        // Admin không thấy dự án cá nhân của An
        assert_eq!(call(&app, Method::GET, &format!("/api/projects/{po}/files"), Some(&admin), None).await.0, StatusCode::NOT_FOUND);
        let (_, projects) = call(&app, Method::GET, "/api/projects", Some(&admin), None).await;
        assert!(projects["projects"].as_array().unwrap().is_empty(), "{projects}");

        // Nhóm tự quản lý: Bình (Xem) không thêm được ai; An (Quản lý) nâng Bình lên Sửa;
        // Bình (Sửa) thêm Chi với quyền Xem, tạo được dự án nhóm, nhưng không cấp Quản lý,
        // không đổi quyền người đã có và không bỏ được ai.
        let (_, chi) = call(&app, Method::POST, "/api/admin/users", Some(&admin), Some(json!({"username":"chi","display_name":"Chi","password":"mat-khau-chi"}))).await;
        let chi_id = chi["id"].as_i64().unwrap();
        let tm = |user: i64| format!("/api/teams/{tid}/members/{user}");
        assert_eq!(call(&app, Method::PUT, &tm(chi_id), Some(&binh_t), Some(json!({"role":"viewer"}))).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::PUT, &tm(binh_id), Some(&an_t), Some(json!({"role":"editor"}))).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, Method::PUT, &tm(chi_id), Some(&binh_t), Some(json!({"role":"manager"}))).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::PUT, &tm(chi_id), Some(&binh_t), Some(json!({"role":"viewer"}))).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, Method::PUT, &tm(chi_id), Some(&binh_t), Some(json!({"role":"editor"}))).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::DELETE, &tm(chi_id), Some(&binh_t), None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::POST, "/api/projects", Some(&binh_t), Some(json!({"name":"Nhà xưởng","team_id":tid}))).await.0, StatusCode::CREATED);
        assert_eq!(call(&app, Method::DELETE, &tm(an_id), Some(&an_t), None).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(call(&app, Method::DELETE, &tm(chi_id), Some(&an_t), None).await.0, StatusCode::NO_CONTENT);

        // Đã bật tài khoản: thư mục gốc (trước đây là dự án "Chung") không truy cập được nữa
        assert_eq!(call(&app, Method::GET, "/api/projects/0/files", Some(&binh_t), None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(call(&app, Method::GET, "/api/files", Some(&admin), None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(call(&app, Method::GET, "/api/files/chung.ifc", Some(&admin), None).await.0, StatusCode::NOT_FOUND);
        let folder = std::fs::read_dir(dir.join("_projects")).unwrap().flatten().next().unwrap().file_name();
        let sneaky = format!("/api/files/_projects/{}/KC/dam.ifc", api_types::encode_path(folder.to_str().unwrap()));
        assert_eq!(call(&app, Method::GET, &sneaky, Some(&an_t), None).await.0, StatusCode::NOT_FOUND);

        // Xoá file (An), xoá dự án (Bình không được)
        assert_eq!(call(&app, Method::DELETE, &format!("/api/projects/{pt}/files/KC/dam.ifc"), Some(&an_t), None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, Method::DELETE, &format!("/api/projects/{pt}"), Some(&binh_t), None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, Method::DELETE, &format!("/api/projects/{pt}"), Some(&an_t), None).await.0, StatusCode::NO_CONTENT);

        // Tự đổi tên hiển thị
        let (code, me) = call(&app, Method::PATCH, "/api/auth/me", Some(&an_t), Some(json!({"display_name":"  An Nguyễn  "}))).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(me["user"]["display_name"], "An Nguyễn");
        assert_eq!(call(&app, Method::PATCH, "/api/auth/me", Some(&an_t), Some(json!({"display_name":"   "}))).await.0, StatusCode::BAD_REQUEST);

        // Đăng xuất các thiết bị khác: phiên thứ hai của An mất, phiên đang dùng vẫn còn
        let (_, l2) = call(&app, Method::POST, "/api/auth/login", None, Some(json!({"username":"an","password":"mat-khau-an"}))).await;
        let an2 = l2["token"].as_str().unwrap().to_owned();
        assert_eq!(call(&app, Method::POST, "/api/auth/logout-others", Some(&an_t), None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, Method::GET, "/api/auth/me", Some(&an2), None).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(call(&app, Method::GET, "/api/auth/me", Some(&an_t), None).await.0, StatusCode::OK);

        // Đăng xuất huỷ phiên ngay
        assert_eq!(call(&app, Method::POST, "/api/auth/logout", Some(&binh_t), None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, Method::GET, "/api/auth/me", Some(&binh_t), None).await.0, StatusCode::UNAUTHORIZED);

        // Sai 5 lần thì bị chặn
        for _ in 0..5 {
            call(&app, Method::POST, "/api/auth/login", None, Some(json!({"username":"an","password":"sai-sai-sai"}))).await;
        }
        let (code, _) = call(&app, Method::POST, "/api/auth/login", None, Some(json!({"username":"an","password":"mat-khau-an"}))).await;
        assert_eq!(code, StatusCode::TOO_MANY_REQUESTS);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn folder_permissions_are_enforced() {
        use serde_json::json;
        let dir = temp_dir();
        let app = app(&dir);
        let admin = login(&app, "admin", "mat-khau-admin").await;
        let mk = |name: &'static str| json!({"username": name, "display_name": name, "password": "mat-khau-123"});
        let (_, an) = call(&app, Method::POST, "/api/admin/users", Some(&admin), Some(mk("an"))).await;
        let (_, tp) = call(&app, Method::POST, "/api/admin/users", Some(&admin), Some(mk("thau"))).await;
        let tp_id = tp["id"].as_i64().unwrap();
        let _ = an;
        let an_t = login(&app, "an", "mat-khau-123").await;
        let tp_t = login(&app, "thau", "mat-khau-123").await;
        let (_, p) = call(&app, Method::POST, "/api/projects", Some(&an_t), Some(json!({"name": "Kho"}))).await;
        let pid = p["id"].as_i64().unwrap();
        let up = |tok: &str, path: &str, q: &str| {
            let uri = format!("/api/projects/{pid}/files/{path}{q}");
            let req = Request::builder().method(Method::PUT).uri(uri).header("authorization", format!("Bearer {tok}")).body(Body::from("ISO-10303-21;")).unwrap();
            let app = app.clone();
            async move { app.oneshot(req).await.unwrap().status() }
        };
        for f in ["arc.ifc", "str.ifc", "goc.ifc"] {
            assert_eq!(up(&an_t, f, "").await, StatusCode::CREATED);
        }
        let layout = json!({
            "folders": [{"id": 1, "name": "ARC", "parent": null}, {"id": 2, "name": "STR", "parent": null}],
            "files": {format!("{pid}:arc.ifc"): {"folder": 1}, format!("{pid}:str.ifc"): {"folder": 2}}
        });
        assert_eq!(call(&app, Method::PUT, &format!("/api/projects/{pid}/layout"), Some(&an_t), Some(layout)).await.0, StatusCode::OK);
        // Thầu phụ: Xem trong dự án; gốc: không thấy; STR: được sửa.
        call(&app, Method::PUT, &format!("/api/projects/{pid}/members"), Some(&an_t), Some(json!({"user_id": tp_id, "role": "viewer"}))).await;
        let grant = |folder: u64, role: serde_json::Value| json!({"folder": folder, "user_id": tp_id, "role": role});
        assert_eq!(call(&app, Method::PUT, &format!("/api/projects/{pid}/access"), Some(&tp_t), Some(grant(0, json!("none")))).await.0, StatusCode::FORBIDDEN);
        call(&app, Method::PUT, &format!("/api/projects/{pid}/access"), Some(&an_t), Some(grant(0, json!("none")))).await;
        let (code, g) = call(&app, Method::PUT, &format!("/api/projects/{pid}/access"), Some(&an_t), Some(grant(2, json!("editor")))).await;
        assert_eq!(code, StatusCode::OK, "{g}");
        assert_eq!(g["grants"].as_array().unwrap().len(), 2);

        let (_, files) = call(&app, Method::GET, &format!("/api/projects/{pid}/files"), Some(&tp_t), None).await;
        let names: Vec<&str> = files["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["str.ifc"]);
        assert_eq!(call(&app, Method::GET, &format!("/api/projects/{pid}/files/arc.ifc"), Some(&tp_t), None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(raw(&app, Method::GET, &format!("/api/projects/{pid}/files/str.ifc"), Some(&tp_t), vec![], false).await.0, StatusCode::OK);
        let (_, l) = call(&app, Method::GET, &format!("/api/projects/{pid}/layout"), Some(&tp_t), None).await;
        assert_eq!(l["data"]["folders"].as_array().unwrap().len(), 1);
        assert_eq!(l["roles"]["2"], "editor");
        assert!(l["roles"].get("0").is_none());
        // Ghi đè str.ifc được; thêm file vào STR được (và tự xếp vào STR); thêm ở gốc / ghi đè arc thì không.
        assert_eq!(up(&tp_t, "str.ifc", "?overwrite=true").await, StatusCode::OK);
        assert_eq!(up(&tp_t, "moi.ifc", "?folder=2").await, StatusCode::CREATED);
        assert_eq!(up(&tp_t, "moi2.ifc", "").await, StatusCode::FORBIDDEN);
        assert_eq!(up(&tp_t, "arc.ifc", "?overwrite=true").await, StatusCode::NOT_FOUND);
        let (_, files) = call(&app, Method::GET, &format!("/api/projects/{pid}/files"), Some(&tp_t), None).await;
        assert_eq!(files["files"].as_array().unwrap().len(), 2);
        // Xoá file ARC: không thấy → 404.
        assert_eq!(call(&app, Method::DELETE, &format!("/api/projects/{pid}/files/arc.ifc"), Some(&tp_t), None).await.0, StatusCode::NOT_FOUND);
        // Thầu phụ gửi layout (chỉ có STR): ARC và các file khác vẫn còn.
        let (code, _) = call(&app, Method::PUT, &format!("/api/projects/{pid}/layout"), Some(&tp_t), Some(l["data"].clone())).await;
        assert_eq!(code, StatusCode::OK);
        let (_, full) = call(&app, Method::GET, &format!("/api/projects/{pid}/layout"), Some(&an_t), None).await;
        assert_eq!(full["data"]["folders"].as_array().unwrap().len(), 2);
        assert_eq!(full["data"]["files"][format!("{pid}:arc.ifc")]["folder"], 1);
        assert_eq!(full["data"]["files"][format!("{pid}:moi.ifc")]["folder"], 2);
        // Ghi chú của tập file có arc.ifc: thầu phụ không thấy.
        call(&app, Method::POST, &format!("/api/projects/{pid}/items"), Some(&an_t), Some(json!({"kind":"note","scope":"arc.ifc#13","data":{"text":"a"}}))).await;
        call(&app, Method::POST, &format!("/api/projects/{pid}/items"), Some(&an_t), Some(json!({"kind":"note","scope":"str.ifc#13","data":{"text":"b"}}))).await;
        let (_, items) = call(&app, Method::GET, &format!("/api/projects/{pid}/items"), Some(&tp_t), None).await;
        assert_eq!(items["items"].as_array().unwrap().len(), 1);
        let (_, items) = call(&app, Method::GET, &format!("/api/projects/{pid}/items"), Some(&an_t), None).await;
        assert_eq!(items["items"].as_array().unwrap().len(), 2);
        // Bỏ quyền ở gốc: thầu phụ lại thấy hết (chỉ xem).
        call(&app, Method::PUT, &format!("/api/projects/{pid}/access"), Some(&an_t), Some(grant(0, serde_json::Value::Null))).await;
        let (_, files) = call(&app, Method::GET, &format!("/api/projects/{pid}/files"), Some(&tp_t), None).await;
        assert_eq!(files["files"].as_array().unwrap().len(), 4);
        // Gỡ khỏi dự án thì quyền thư mục cũng mất.
        call(&app, Method::DELETE, &format!("/api/projects/{pid}/members?user={tp_id}"), Some(&an_t), None).await;
        let (_, g) = call(&app, Method::GET, &format!("/api/projects/{pid}/access"), Some(&an_t), None).await;
        assert!(g["grants"].as_array().unwrap().is_empty(), "{g}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn dummy_hash_is_valid() {
        assert!(argon2::password_hash::phc::PasswordHash::new(accounts::DUMMY_HASH).is_ok());
    }
}
