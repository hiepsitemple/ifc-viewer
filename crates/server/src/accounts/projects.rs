//! Dự án: danh sách, tạo / đổi tên / xoá, file IFC, phiên bản.

use super::*;

pub(super) fn projects_root(app: &AppState) -> PathBuf {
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

pub(super) fn not_found_file() -> AppError {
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
            let allowed = db.team_role(t, u.info.id)?.is_some_and(|r| r >= Role::Editor);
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
    crate::dashboard::remove_project_media(&app, id);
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
