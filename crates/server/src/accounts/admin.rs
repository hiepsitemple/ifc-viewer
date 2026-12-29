//! Quản trị hệ thống: người dùng, nhóm.

use super::*;

pub(super) fn require_admin(u: &CurrentUser) -> Result<(), AppError> {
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
