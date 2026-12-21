//! `ifc-server`: server siêu nhẹ cho NAS.
//!
//! - Phục vụ web app (WASM) đã nén sẵn (`.br`/`.gz`) từ `IFC_WEB_DIR`.
//! - `/api/files`: liệt kê, stream (Range/ETag) và upload file `.ifc` trong `IFC_DATA_DIR`.
//! - KHÔNG parse IFC: mọi việc nặng chạy ở client.

mod api;
mod config;
mod paths;

use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::http::{header, HeaderValue};
use axum::routing::get;
use axum::{middleware, Router};
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

use crate::config::Config;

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
    if cfg.upload_enabled && cfg.auth_token.is_none() {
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

    let addr = cfg.addr;
    let app = build_router(Arc::new(cfg));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).with_graceful_shutdown(shutdown_signal()).await?;
    tracing::info!("đã dừng");
    Ok(())
}

pub fn build_router(cfg: Arc<Config>) -> Router {
    let api = Router::new()
        .route(api_types::API_INFO, get(api::info))
        .route(api_types::API_FILES, get(api::list_files))
        .route(
            &format!("{}/{{*path}}", api_types::API_FILES),
            get(api::get_file)
                // Upload tự giới hạn dung lượng khi stream, nên tắt giới hạn mặc định 2 MB của axum.
                .put(api::put_file)
                .layer(DefaultBodyLimit::disable()),
        )
        .route_layer(middleware::from_fn_with_state(cfg.clone(), api::require_token))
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
