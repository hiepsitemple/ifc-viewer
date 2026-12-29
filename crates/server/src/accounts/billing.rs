//! Tự tạo tài khoản và nâng cấp Pro (Stripe).

use super::*;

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

pub(super) fn url_encode(s: &str) -> String {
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

pub(super) fn hex_decode(s: &str) -> Option<Vec<u8>> {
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
