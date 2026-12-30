//! Thành viên dự án, ghi chú / view dùng chung, cây thư mục, quyền thư mục, ảnh dự án.

use super::*;

/// Quyền của người đang đăng nhập trong dự án `id` (404 nếu không được xem).
pub(crate) fn project_role(app: &AppState, u: &CurrentUser, id: i64) -> Result<Role, AppError> {
    db(app)?.role_in_id(&u.info, id)?.ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "không tìm thấy dự án"))
}

/// Giới hạn kích thước một mục dùng chung (ghi chú / view / cây thư mục).
const MAX_ITEM_BYTES: usize = 512 * 1024;

pub(super) fn check_size(v: &serde_json::Value) -> Result<(), AppError> {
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
    let saved = db.update_shared_item(id, item, &data)?;
    if old.kind == api_types::ITEM_VIEW && old.data.get("big") != saved.data.get("big") {
        crate::dashboard::remove_view_image(&app, id, &old.data);
    }
    Ok(Json(saved))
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
    if old.kind == api_types::ITEM_VIEW {
        crate::dashboard::remove_view_image(&app, id, &old.data);
    }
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
pub(super) fn layout_for(access: &Access, id: i64, mut l: ProjectLayout) -> ProjectLayout {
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
pub(super) fn require_project_manager(app: &AppState, u: &CurrentUser, id: i64) -> Result<db::ProjectRow, AppError> {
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
