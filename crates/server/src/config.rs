//! Cấu hình server, đọc từ biến môi trường (hợp với docker-compose).

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

#[derive(Clone)]
pub struct Config {
    /// Thư mục chứa file `.ifc` (volume NAS). Env: `IFC_DATA_DIR`, mặc định `/data`.
    pub data_dir: PathBuf,
    /// Thư mục web app đã build (trunk). Env: `IFC_WEB_DIR`, mặc định `/web`.
    pub web_dir: PathBuf,
    /// Địa chỉ lắng nghe. Env: `IFC_BIND` (mặc định `0.0.0.0`) + `IFC_PORT` (mặc định `8080`).
    pub addr: SocketAddr,
    /// Token cho `/api/*`. Env: `IFC_AUTH_TOKEN`. Rỗng = không yêu cầu.
    pub auth_token: Option<String>,
    /// Cho phép upload. Env: `IFC_ENABLE_UPLOAD` (mặc định `true`).
    pub upload_enabled: bool,
    /// Giới hạn upload (MB). Env: `IFC_MAX_UPLOAD_MB` (mặc định `2048`).
    pub max_upload_bytes: u64,
    /// Số worker thread của tokio. Env: `IFC_WORKERS` (mặc định `2`, hợp NAS 2 nhân).
    pub workers: usize,
    /// Tài khoản admin tạo lúc chạy lần đầu: bật chế độ tài khoản. Env: `IFC_ADMIN_USER`,
    /// `IFC_ADMIN_PASSWORD`. Không đặt và chưa có cơ sở dữ liệu = chạy như cũ (không tài khoản).
    pub admin_user: Option<String>,
    pub admin_password: Option<String>,
    /// Ai cũng tự tạo được tài khoản miễn phí. Env: `IFC_ALLOW_SIGNUP` (mặc định `false`).
    pub signup: bool,
    /// Số dự án tối đa của tài khoản miễn phí. Env: `IFC_FREE_PROJECTS` (mặc định `5`).
    pub free_projects: u32,
    /// Stripe Payment Link để nâng cấp Premium. Env: `IFC_STRIPE_PAYMENT_LINK`.
    pub stripe_payment_link: Option<String>,
    /// Khoá ký webhook của Stripe (`whsec_…`). Env: `IFC_STRIPE_WEBHOOK_SECRET`.
    pub stripe_webhook_secret: Option<String>,
    /// Đọc IP thật của người dùng từ header do proxy gửi kèm (`CF-Connecting-IP`, rồi
    /// `X-Forwarded-For`). Env: `IFC_TRUST_PROXY` (mặc định `false`): chỉ bật khi server nằm sau
    /// proxy (Cloudflare Tunnel, reverse proxy), nếu không ai cũng giả được IP.
    pub trust_proxy: bool,
    /// Chỉ tin header IP khi kết nối đến từ các địa chỉ / dải này (vd. IP của container
    /// `cloudflared`). Env: `IFC_TRUSTED_PROXIES`, danh sách cách nhau bởi dấu phẩy, mỗi mục là
    /// IP hoặc dải CIDR (`172.16.0.0/12`). Rỗng = tin mọi kết nối (khi đã bật `IFC_TRUST_PROXY`).
    pub trusted_proxies: Vec<IpNet>,
    /// Số tài khoản một IP được tự tạo mỗi giờ. Env: `IFC_SIGNUPS_PER_HOUR` (mặc định `10`).
    pub signups_per_hour: u32,
}

/// Một IP hoặc dải CIDR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IpNet {
    pub addr: IpAddr,
    pub prefix: u8,
}

impl IpNet {
    pub fn parse(s: &str) -> anyhow::Result<Self> {
        let s = s.trim();
        let (a, p) = s.split_once('/').map_or((s, None), |(a, p)| (a, Some(p)));
        let addr: IpAddr = a.parse().map_err(|_| anyhow::anyhow!("IFC_TRUSTED_PROXIES: \"{s}\" không phải IP / CIDR"))?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = match p {
            Some(p) => p.parse::<u8>().ok().filter(|&p| p <= max).ok_or_else(|| anyhow::anyhow!("IFC_TRUSTED_PROXIES: \"{s}\" sai độ dài dải"))?,
            None => max,
        };
        Ok(Self { addr, prefix })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        // So IPv4 bọc trong IPv6 (::ffff:a.b.c.d) như IPv4.
        let ip = match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
            v4 => v4,
        };
        match (self.addr, ip) {
            (IpAddr::V4(n), IpAddr::V4(i)) => {
                let mask = if self.prefix == 0 { 0 } else { u32::MAX << (32 - self.prefix as u32) };
                u32::from(n) & mask == u32::from(i) & mask
            }
            (IpAddr::V6(n), IpAddr::V6(i)) => {
                let mask = if self.prefix == 0 { 0 } else { u128::MAX << (128 - self.prefix as u32) };
                u128::from(n) & mask == u128::from(i) & mask
            }
            _ => false,
        }
    }
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());

        let bind = get("IFC_BIND").unwrap_or_else(|| "0.0.0.0".into());
        let port: u16 = get("IFC_PORT").map(|p| p.parse()).transpose()?.unwrap_or(8080);
        let addr: SocketAddr = format!("{bind}:{port}").parse()?;

        let max_mb: u64 = get("IFC_MAX_UPLOAD_MB").map(|v| v.parse()).transpose()?.unwrap_or(2048);
        let workers: usize = get("IFC_WORKERS").map(|v| v.parse()).transpose()?.unwrap_or(2).max(1);

        Ok(Self {
            data_dir: get("IFC_DATA_DIR").unwrap_or_else(|| "/data".into()).into(),
            web_dir: get("IFC_WEB_DIR").unwrap_or_else(|| "/web".into()).into(),
            addr,
            auth_token: get("IFC_AUTH_TOKEN"),
            upload_enabled: get("IFC_ENABLE_UPLOAD").map(|v| parse_bool(&v)).unwrap_or(true),
            max_upload_bytes: max_mb.saturating_mul(1024 * 1024),
            workers,
            admin_user: get("IFC_ADMIN_USER"),
            admin_password: get("IFC_ADMIN_PASSWORD"),
            signup: get("IFC_ALLOW_SIGNUP").map(|v| parse_bool(&v)).unwrap_or(false),
            free_projects: get("IFC_FREE_PROJECTS").map(|v| v.parse()).transpose()?.unwrap_or(5),
            stripe_payment_link: get("IFC_STRIPE_PAYMENT_LINK"),
            stripe_webhook_secret: get("IFC_STRIPE_WEBHOOK_SECRET"),
            trust_proxy: get("IFC_TRUST_PROXY").map(|v| parse_bool(&v)).unwrap_or(false),
            trusted_proxies: get("IFC_TRUSTED_PROXIES")
                .map(|v| v.split(',').filter(|s| !s.trim().is_empty()).map(IpNet::parse).collect::<anyhow::Result<Vec<_>>>())
                .transpose()?
                .unwrap_or_default(),
            signups_per_hour: get("IFC_SIGNUPS_PER_HOUR").map(|v| v.parse()).transpose()?.unwrap_or(10),
        })
    }
}

impl Config {
    /// File cơ sở dữ liệu tài khoản.
    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join(".ifc-viewer").join("app.db")
    }
}

fn parse_bool(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
}
