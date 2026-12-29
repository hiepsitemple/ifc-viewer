//! Dự án, thành viên, quyền theo thư mục, cây thư mục và ảnh dự án.

use super::*;

impl Db {
    // ---- Dự án ----

    pub fn create_project(&self, name: &str, owner_user: Option<i64>, owner_team: Option<i64>) -> DbResult<ProjectRow> {
        self.create_project_by(name, owner_user, owner_team, owner_user)
    }

    pub fn create_project_by(&self, name: &str, owner_user: Option<i64>, owner_team: Option<i64>, created_by: Option<i64>) -> DbResult<ProjectRow> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return invalid("tên dự án 1–80 ký tự");
        }
        let conn = self.conn();
        // Thư mục tạm duy nhất, đổi sang "<id> - <tên>" khi đã có id.
        let tmp = format!(".new-{}", random_token(8));
        conn.execute(
            "INSERT INTO projects (name, folder, owner_user, owner_team, created, created_by) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![name, tmp, owner_user, owner_team, now(), created_by],
        )?;
        let id = conn.last_insert_rowid();
        let folder = folder_name(id, name);
        conn.execute("UPDATE projects SET folder = ?1 WHERE id = ?2", params![folder, id])?;
        Ok(ProjectRow { id, name: name.to_owned(), folder, owner_user, owner_team })
    }

    pub fn project(&self, id: i64) -> DbResult<ProjectRow> {
        self.conn()
            .query_row("SELECT id, name, folder, owner_user, owner_team FROM projects WHERE id = ?1", [id], |r| {
                Ok(ProjectRow { id: r.get(0)?, name: r.get(1)?, folder: r.get(2)?, owner_user: r.get(3)?, owner_team: r.get(4)? })
            })
            .optional()?
            .ok_or(DbError::NotFound)
    }

    /// Đổi tên hiển thị của dự án (thư mục trên NAS giữ nguyên).
    pub fn rename_project(&self, id: i64, name: &str) -> DbResult<()> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return invalid("tên dự án 1–80 ký tự");
        }
        let n = self.conn().execute("UPDATE projects SET name = ?1 WHERE id = ?2", params![name, id])?;
        if n == 0 { Err(DbError::NotFound) } else { Ok(()) }
    }

    pub fn delete_project(&self, id: i64) -> DbResult<()> {
        let n = self.conn().execute("DELETE FROM projects WHERE id = ?1", [id])?;
        if n == 0 { Err(DbError::NotFound) } else { Ok(()) }
    }

    /// Quyền của `user` trong dự án `p`, hoặc None nếu không được xem.
    ///
    /// Chủ dự án cá nhân: Quản lý. Admin: Quản lý mọi dự án nhóm, nhưng không thấy dự án
    /// cá nhân của người khác (trừ khi được thêm vào). Còn lại theo bảng thành viên dự án: quyền ghi
    /// cho chính người đó hoặc cho một nhóm người đó thuộc về (lấy quyền cao nhất). Thuộc
    /// nhóm chủ dự án thôi thì chưa đủ để thấy dự án.
    pub fn role_in(&self, user: &UserInfo, p: &ProjectRow) -> DbResult<Option<Role>> {
        let Some(role) = self.granted_role(user, p)? else { return Ok(None) };
        Ok(Some(if self.limited(user, p.id)? { Role::Viewer } else { role }))
    }

    /// Đặt số dự án gói Free được dùng đủ tính năng.
    pub fn set_free_limit(&self, n: u32) {
        self.free_limit.store(n, std::sync::atomic::Ordering::Relaxed);
    }

    /// Người có licence Pro (hoặc admin hệ thống): không bị giới hạn số dự án.
    pub(super) fn unlimited(user: &UserInfo) -> bool {
        user.id < 0 || user.premium || user.is_admin
    }

    /// Gói Free: các dự án (tối đa N) tham gia sớm nhất, được dùng đủ tính năng.
    pub fn full_projects(&self, user: i64) -> DbResult<Vec<i64>> {
        let n = self.free_limit.load(std::sync::atomic::Ordering::Relaxed);
        let conn = self.conn();
        let mut st = conn.prepare_cached(
            "SELECT pid FROM (
                SELECT id AS pid, 1000 * created AS t FROM projects WHERE owner_user = ?1
                UNION ALL
                SELECT project_id, added FROM project_members
                WHERE user_id = ?1 OR team_id IN (SELECT team_id FROM team_members WHERE user_id = ?1)
             ) GROUP BY pid ORDER BY MIN(t), pid LIMIT ?2",
        )?;
        let ids = st.query_map(params![user, n], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// Dự án này bị hạ về Xem vì người dùng không có licence và đã tham gia quá N dự án.
    pub fn limited(&self, user: &UserInfo, project: i64) -> DbResult<bool> {
        if Self::unlimited(user) {
            return Ok(false);
        }
        Ok(!self.full_projects(user.id)?.contains(&project))
    }

    /// Được tải file IFC của dự án xuống máy. Quyền ghi riêng cho người đó được ưu tiên hơn
    /// quyền ghi cho nhóm của họ.
    pub fn can_download(&self, user: &UserInfo, p: &ProjectRow) -> DbResult<bool> {
        if user.id < 0 || p.owner_user == Some(user.id) {
            return Ok(true);
        }
        let conn = self.conn();
        let own: Option<i64> = conn
            .query_row(
                "SELECT download FROM project_members WHERE project_id = ?1 AND user_id = ?2",
                params![p.id, user.id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(d) = own {
            return Ok(d != 0);
        }
        let team: Option<i64> = conn.query_row(
            "SELECT MAX(download) FROM project_members WHERE project_id = ?1
             AND team_id IN (SELECT team_id FROM team_members WHERE user_id = ?2)",
            params![p.id, user.id],
            |r| r.get(0),
        )?;
        Ok(team.is_none_or(|d| d != 0))
    }

    /// Quyền được cấp trong dự án (chưa xét giới hạn gói Free).
    pub fn granted_role(&self, user: &UserInfo, p: &ProjectRow) -> DbResult<Option<Role>> {
        // Khách xem qua link chia sẻ: id âm = -(dự án được chia sẻ), chỉ được Xem.
        if user.id < 0 {
            return Ok((p.id == -user.id).then_some(Role::Viewer));
        }
        if p.owner_user == Some(user.id) {
            return Ok(Some(Role::Manager));
        }
        let conn = self.conn();
        let mut st = conn.prepare_cached(
            "SELECT role FROM project_members WHERE project_id = ?1
             AND (user_id = ?2 OR team_id IN (SELECT team_id FROM team_members WHERE user_id = ?2))",
        )?;
        let roles = st.query_map(params![p.id, user.id], |r| r.get::<_, String>(0))?;
        let mut best = None;
        for r in roles {
            best = best.max(Role::parse(&r?));
        }
        Ok(best)
    }

    pub fn role_in_id(&self, user: &UserInfo, id: i64) -> DbResult<Option<Role>> {
        match self.project(id) {
            Ok(p) => self.role_in(user, &p),
            Err(DbError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Thành viên dự án (chủ dự án cá nhân đứng đầu, rồi người, rồi nhóm).
    pub fn project_members(&self, p: &ProjectRow) -> DbResult<Vec<ProjectMember>> {
        let mut out = Vec::new();
        if let Some(owner) = p.owner_user {
            let u = self.user(owner)?;
            out.push(ProjectMember { user_id: Some(u.id), team_id: None, name: u.display_name, role: Role::Manager, fixed: true, download: true });
        }
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT m.user_id, m.team_id, COALESCE(u.display_name || ' (' || u.username || ')', t.name), m.role, m.download
             FROM project_members m LEFT JOIN users u ON u.id = m.user_id LEFT JOIN teams t ON t.id = m.team_id
             WHERE m.project_id = ?1 ORDER BY m.team_id IS NOT NULL, 3 COLLATE NOCASE",
        )?;
        let rows = st.query_map([p.id], |r| {
            Ok(ProjectMember {
                user_id: r.get(0)?,
                team_id: r.get(1)?,
                name: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                role: Role::parse(&r.get::<_, String>(3)?).unwrap_or(Role::Viewer),
                fixed: false,
                download: r.get::<_, i64>(4)? != 0,
            })
        })?;
        for m in rows {
            let m = m?;
            if out.first().is_some_and(|o| o.fixed && o.user_id == m.user_id) {
                continue;
            }
            out.push(m);
        }
        Ok(out)
    }

    /// Thêm hoặc đổi quyền một người / một nhóm trong dự án.
    /// `download`: None giữ như cũ (người / nhóm mới: được tải xuống).
    pub fn set_project_member(&self, project: i64, user: Option<i64>, team: Option<i64>, role: Role, download: Option<bool>) -> DbResult<()> {
        let download = download.map(i64::from);
        match (user, team) {
            (Some(u), None) => {
                self.not_system_admin(u)?;
                self.conn().execute(
                    "INSERT INTO project_members (project_id, user_id, role, download, added) VALUES (?1, ?2, ?3, COALESCE(?4, 1), ?5)
                     ON CONFLICT(project_id, user_id) WHERE user_id IS NOT NULL
                     DO UPDATE SET role = excluded.role, download = COALESCE(?4, download)",
                    params![project, u, role.as_str(), download, now_ms()],
                )?;
            }
            (None, Some(t)) => {
                let conn = self.conn();
                let ok: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM teams WHERE id = ?1)", [t], |r| r.get(0))?;
                if !ok {
                    return Err(DbError::NotFound);
                }
                conn.execute(
                    "INSERT INTO project_members (project_id, team_id, role, download, added) VALUES (?1, ?2, ?3, COALESCE(?4, 1), ?5)
                     ON CONFLICT(project_id, team_id) WHERE team_id IS NOT NULL
                     DO UPDATE SET role = excluded.role, download = COALESCE(?4, download)",
                    params![project, t, role.as_str(), download, now_ms()],
                )?;
            }
            _ => return invalid("chọn đúng một người hoặc một nhóm"),
        }
        Ok(())
    }

    pub fn remove_project_member(&self, project: i64, user: Option<i64>, team: Option<i64>) -> DbResult<()> {
        let conn = self.conn();
        match (user, team) {
            (Some(u), None) => {
                conn.execute("DELETE FROM project_members WHERE project_id = ?1 AND user_id = ?2", params![project, u])?;
                conn.execute("DELETE FROM folder_access WHERE project_id = ?1 AND user_id = ?2", params![project, u])?
            }
            (None, Some(t)) => {
                conn.execute("DELETE FROM project_members WHERE project_id = ?1 AND team_id = ?2", params![project, t])?;
                conn.execute("DELETE FROM folder_access WHERE project_id = ?1 AND team_id = ?2", params![project, t])?
            }
            _ => return invalid("chọn đúng một người hoặc một nhóm"),
        };
        Ok(())
    }

    // ---- Quyền theo thư mục ----

    /// Mọi quyền thư mục của dự án.
    pub fn folder_grants(&self, project: i64) -> DbResult<Vec<FolderGrant>> {
        let conn = self.conn();
        let mut st = conn.prepare_cached("SELECT folder, user_id, team_id, role FROM folder_access WHERE project_id = ?1 ORDER BY folder, user_id, team_id")?;
        let rows = st.query_map([project], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, String>(3)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (folder, user_id, team_id, role) = row?;
            if let Some(role) = FolderRole::parse(&role) {
                out.push(FolderGrant { folder: folder as u64, user_id, team_id, role: Some(role) });
            }
        }
        Ok(out)
    }

    /// Quyền thư mục áp cho `user`: quyền đặt cho chính người đó thắng quyền của nhóm;
    /// nhiều nhóm thì lấy quyền cao nhất.
    pub fn grants_for(&self, user: &UserInfo, project: i64) -> DbResult<std::collections::HashMap<u64, FolderRole>> {
        use std::collections::HashMap;
        let mut own: HashMap<u64, FolderRole> = HashMap::new();
        let mut team: HashMap<u64, FolderRole> = HashMap::new();
        if user.id < 0 {
            return Ok(own);
        }
        let conn = self.conn();
        let mut st = conn.prepare_cached(
            "SELECT folder, user_id IS NOT NULL, role FROM folder_access WHERE project_id = ?1
             AND (user_id = ?2 OR team_id IN (SELECT team_id FROM team_members WHERE user_id = ?2))",
        )?;
        let rows = st.query_map(params![project, user.id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?, r.get::<_, String>(2)?)))?;
        for row in rows {
            let (folder, mine, role) = row?;
            let Some(role) = FolderRole::parse(&role) else { continue };
            let slot = if mine { own.entry(folder as u64) } else { team.entry(folder as u64) };
            slot.and_modify(|r| *r = (*r).max(role)).or_insert(role);
        }
        for (f, r) in team {
            own.entry(f).or_insert(r);
        }
        Ok(own)
    }

    /// Đặt (`role: Some`) hoặc bỏ (`None`) quyền của một người / nhóm trên một thư mục.
    pub fn set_folder_grant(&self, project: i64, g: &FolderGrant) -> DbResult<()> {
        let conn = self.conn();
        let folder = g.folder as i64;
        let (col, who) = match (g.user_id, g.team_id) {
            (Some(u), None) => ("user_id", u),
            (None, Some(t)) => ("team_id", t),
            _ => return invalid("chọn đúng một người hoặc một nhóm"),
        };
        conn.execute(&format!("DELETE FROM folder_access WHERE project_id = ?1 AND folder = ?2 AND {col} = ?3"), params![project, folder, who])?;
        if let Some(role) = g.role {
            conn.execute(
                &format!("INSERT INTO folder_access (project_id, folder, {col}, role) VALUES (?1, ?2, ?3, ?4)"),
                params![project, folder, who, role.as_str()],
            )?;
        }
        Ok(())
    }
}
