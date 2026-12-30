//! Công ty: admin hệ thống tạo công ty, đặt số licence; quản trị công ty quản lý người.

use super::*;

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
pub(crate) fn require_company_admin(app: &AppState, u: &CurrentUser, id: i64) -> Result<(), AppError> {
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

pub(super) fn company_detail(db: &Db, id: i64) -> Result<CompanyDetail, AppError> {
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
