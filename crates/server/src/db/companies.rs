//! Nhóm và công ty (licence Pro).

use super::*;

impl Db {
    // ---- Nhóm ----

    pub fn create_team(&self, name: &str) -> DbResult<TeamInfo> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 60 {
            return invalid("tên nhóm 1–60 ký tự");
        }
        let conn = self.conn();
        let exists: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM teams WHERE name = ?1)", [name], |r| r.get(0))?;
        if exists {
            return invalid("tên nhóm đã có");
        }
        conn.execute("INSERT INTO teams (name, created) VALUES (?1, ?2)", params![name, now()])?;
        Ok(TeamInfo { id: conn.last_insert_rowid(), name: name.to_owned(), my_role: None, members: Vec::new() })
    }

    pub fn delete_team(&self, id: i64) -> DbResult<()> {
        let conn = self.conn();
        let projects: i64 = conn.query_row("SELECT COUNT(*) FROM projects WHERE owner_team = ?1", [id], |r| r.get(0))?;
        if projects > 0 {
            return invalid(format!("nhóm còn {projects} dự án: xoá hoặc chuyển dự án trước"));
        }
        let n = conn.execute("DELETE FROM teams WHERE id = ?1", [id])?;
        if n == 0 { Err(DbError::NotFound) } else { Ok(()) }
    }

    /// Lỗi nếu `user` là admin hệ thống (không tham gia dự án, nhóm, công ty).
    pub(super) fn not_system_admin(&self, user: i64) -> DbResult<()> {
        if self.user(user)?.is_admin {
            return invalid("admin hệ thống không tham gia dự án, nhóm hay công ty");
        }
        Ok(())
    }

    pub fn set_member(&self, team_id: i64, user_id: i64, role: Role) -> DbResult<()> {
        self.not_system_admin(user_id)?;
        let conn = self.conn();
        let team: Option<Option<i64>> =
            conn.query_row("SELECT company_id FROM teams WHERE id = ?1", [team_id], |r| r.get(0)).optional()?;
        let Some(team_company) = team else { return Err(DbError::NotFound) };
        // Nhóm của công ty: chỉ người trong công ty đó.
        if let Some(c) = team_company {
            let theirs: Option<i64> = conn.query_row("SELECT company_id FROM users WHERE id = ?1", [user_id], |r| r.get(0))?;
            if theirs != Some(c) {
                return invalid("chỉ thêm được người trong cùng công ty vào nhóm");
            }
        }
        conn.execute(
            "INSERT INTO team_members (team_id, user_id, role) VALUES (?1, ?2, ?3)
             ON CONFLICT(team_id, user_id) DO UPDATE SET role = excluded.role",
            params![team_id, user_id, role.as_str()],
        )?;
        Ok(())
    }

    pub fn remove_member(&self, team_id: i64, user_id: i64) -> DbResult<()> {
        self.conn().execute("DELETE FROM team_members WHERE team_id = ?1 AND user_id = ?2", params![team_id, user_id])?;
        Ok(())
    }

    pub(super) fn team_members(&self, team_id: i64) -> DbResult<Vec<TeamMember>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT u.id, u.username, u.display_name, m.role FROM team_members m JOIN users u ON u.id = m.user_id
             WHERE m.team_id = ?1 ORDER BY u.username COLLATE NOCASE",
        )?;
        let rows = st
            .query_map([team_id], |r| {
                Ok(TeamMember {
                    user_id: r.get(0)?,
                    username: r.get(1)?,
                    display_name: r.get(2)?,
                    role: Role::parse(&r.get::<_, String>(3)?).unwrap_or(Role::Viewer),
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Mọi nhóm (kèm thành viên). `me`: để điền quyền của người xem.
    pub fn teams(&self, me: Option<i64>) -> DbResult<Vec<TeamInfo>> {
        let list: Vec<(i64, String)> = {
            let conn = self.conn();
            let mut st = conn.prepare("SELECT id, name FROM teams ORDER BY name COLLATE NOCASE")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?
        };
        list.into_iter()
            .map(|(id, name)| {
                let members = self.team_members(id)?;
                let my_role = me.and_then(|u| members.iter().find(|m| m.user_id == u).map(|m| m.role));
                Ok(TeamInfo { id, name, my_role, members })
            })
            .collect()
    }

    /// Các nhóm mà `user_id` là thành viên.
    pub fn teams_of(&self, user_id: i64) -> DbResult<Vec<TeamInfo>> {
        Ok(self.teams(Some(user_id))?.into_iter().filter(|t| t.my_role.is_some()).collect())
    }

    pub fn team_role(&self, team_id: i64, user_id: i64) -> DbResult<Option<Role>> {
        let r: Option<String> = self
            .conn()
            .query_row("SELECT role FROM team_members WHERE team_id = ?1 AND user_id = ?2", params![team_id, user_id], |r| r.get(0))
            .optional()?;
        Ok(r.and_then(|r| Role::parse(&r)))
    }

    // ---- Công ty ----

    pub fn create_company(&self, name: &str, licenses: u32) -> DbResult<CompanyInfo> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return invalid("tên công ty 1–80 ký tự");
        }
        let conn = self.conn();
        let exists: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM companies WHERE name = ?1)", [name], |r| r.get(0))?;
        if exists {
            return invalid("tên công ty đã có");
        }
        conn.execute("INSERT INTO companies (name, licenses, created) VALUES (?1, ?2, ?3)", params![name, licenses, now()])?;
        let id = conn.last_insert_rowid();
        drop(conn);
        self.company(id)
    }

    const COMPANY_COLS: &str = "c.id, c.name, c.licenses,
        (SELECT COUNT(*) FROM users u WHERE u.company_id = c.id AND u.pro = 1),
        (SELECT COUNT(*) FROM users u WHERE u.company_id = c.id)";

    pub(super) fn company_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CompanyInfo> {
        Ok(CompanyInfo {
            id: r.get(0)?,
            name: r.get(1)?,
            licenses: r.get::<_, i64>(2)?.max(0) as u32,
            used: r.get::<_, i64>(3)? as u32,
            members: r.get::<_, i64>(4)? as u32,
        })
    }

    pub fn company(&self, id: i64) -> DbResult<CompanyInfo> {
        self.conn()
            .query_row(&format!("SELECT {} FROM companies c WHERE c.id = ?1", Self::COMPANY_COLS), [id], Self::company_row)
            .optional()?
            .ok_or(DbError::NotFound)
    }

    pub fn companies(&self) -> DbResult<Vec<CompanyInfo>> {
        let conn = self.conn();
        let mut st = conn.prepare(&format!("SELECT {} FROM companies c ORDER BY c.name COLLATE NOCASE", Self::COMPANY_COLS))?;
        let rows = st.query_map([], Self::company_row)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Đổi tên / số licence. Không giảm số licence xuống dưới số đã gán.
    pub fn update_company(&self, id: i64, name: Option<&str>, licenses: Option<u32>) -> DbResult<CompanyInfo> {
        let c = self.company(id)?;
        if let Some(n) = licenses {
            if n < c.used {
                return invalid(format!("công ty đang gán {} licence: gỡ licence của người dùng trước khi giảm xuống {n}", c.used));
            }
            self.conn().execute("UPDATE companies SET licenses = ?1 WHERE id = ?2", params![n, id])?;
        }
        if let Some(name) = name.map(str::trim) {
            if name.is_empty() || name.chars().count() > 80 {
                return invalid("tên công ty 1–80 ký tự");
            }
            let conn = self.conn();
            let taken: bool =
                conn.query_row("SELECT EXISTS(SELECT 1 FROM companies WHERE name = ?1 AND id != ?2)", params![name, id], |r| r.get(0))?;
            if taken {
                return invalid("tên công ty đã có");
            }
            conn.execute("UPDATE companies SET name = ?1 WHERE id = ?2", params![name, id])?;
        }
        self.company(id)
    }

    /// Xoá công ty đã không còn người và nhóm.
    pub fn delete_company(&self, id: i64) -> DbResult<()> {
        let c = self.company(id)?;
        let teams: i64 = self.conn().query_row("SELECT COUNT(*) FROM teams WHERE company_id = ?1", [id], |r| r.get(0))?;
        if c.members > 0 || teams > 0 {
            return invalid(format!("công ty còn {} người và {teams} nhóm: gỡ hết trước khi xoá", c.members));
        }
        self.conn().execute("DELETE FROM companies WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Công ty của một người (và có là quản trị công ty không).
    pub fn company_of(&self, user: i64) -> DbResult<Option<CompanyRef>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT c.id, c.name, u.company_admin FROM users u JOIN companies c ON c.id = u.company_id WHERE u.id = ?1",
                [user],
                |r| Ok(CompanyRef { id: r.get(0)?, name: r.get(1)?, admin: r.get::<_, i64>(2)? != 0 }),
            )
            .optional()?)
    }

    pub fn company_members(&self, id: i64) -> DbResult<Vec<CompanyMember>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT id, username, display_name, pro, company_admin FROM users WHERE company_id = ?1 ORDER BY username COLLATE NOCASE",
        )?;
        let rows = st
            .query_map([id], |r| {
                Ok(CompanyMember {
                    user_id: r.get(0)?,
                    username: r.get(1)?,
                    display_name: r.get(2)?,
                    pro: r.get::<_, i64>(3)? != 0,
                    admin: r.get::<_, i64>(4)? != 0,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn company_teams(&self, id: i64) -> DbResult<Vec<TeamRef>> {
        let conn = self.conn();
        let mut st = conn.prepare("SELECT id, name FROM teams WHERE company_id = ?1 ORDER BY name COLLATE NOCASE")?;
        let rows = st.query_map([id], |r| Ok(TeamRef { id: r.get(0)?, name: r.get(1)? }))?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Đưa một tài khoản chưa thuộc công ty nào vào công ty `id`.
    pub fn add_company_member(&self, id: i64, user: i64, pro: bool) -> DbResult<()> {
        self.company(id)?;
        self.not_system_admin(user)?;
        let current: Option<i64> = self
            .conn()
            .query_row("SELECT company_id FROM users WHERE id = ?1", [user], |r| r.get(0))
            .optional()?
            .ok_or(DbError::NotFound)?;
        if pro {
            self.check_free_licence(id)?;
        }
        match current {
            Some(c) if c == id => {}
            Some(_) => return invalid("tài khoản này đã thuộc một công ty khác"),
            None => {
                self.conn().execute("UPDATE users SET company_id = ?1, pro = 0, company_admin = 0 WHERE id = ?2", params![id, user])?;
            }
        }
        if pro {
            self.set_company_member(id, user, Some(true), None)?;
        }
        Ok(())
    }

    /// Lỗi nếu công ty `id` đã gán hết licence.
    pub fn check_free_licence(&self, id: i64) -> DbResult<()> {
        let c = self.company(id)?;
        if c.used >= c.licenses {
            return invalid(format!("hết licence: công ty đã gán {}/{} licence Pro", c.used, c.licenses));
        }
        Ok(())
    }

    /// Gán / gỡ licence Pro, quyền quản trị công ty. Gán licence thì phải còn licence trống.
    pub fn set_company_member(&self, id: i64, user: i64, pro: Option<bool>, admin: Option<bool>) -> DbResult<()> {
        let conn = self.conn();
        let row: Option<(Option<i64>, i64)> =
            conn.query_row("SELECT company_id, pro FROM users WHERE id = ?1", [user], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((company, has_pro)) = row else { return Err(DbError::NotFound) };
        if company != Some(id) {
            return Err(DbError::NotFound);
        }
        if pro == Some(true) && has_pro == 0 {
            let (licenses, used): (i64, i64) = conn.query_row(
                "SELECT licenses, (SELECT COUNT(*) FROM users WHERE company_id = ?1 AND pro = 1) FROM companies WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if used >= licenses {
                return invalid(format!("hết licence: công ty đã gán {used}/{licenses} licence Pro"));
            }
        }
        if let Some(p) = pro {
            conn.execute("UPDATE users SET pro = ?1 WHERE id = ?2", params![p as i64, user])?;
        }
        if let Some(a) = admin {
            conn.execute("UPDATE users SET company_admin = ?1 WHERE id = ?2", params![a as i64, user])?;
        }
        Ok(())
    }

    /// Đưa một người ra khỏi công ty: bỏ licence, quyền quản trị và khỏi các nhóm của công ty.
    pub fn remove_company_member(&self, id: i64, user: i64) -> DbResult<()> {
        let conn = self.conn();
        let n = conn.execute(
            "UPDATE users SET company_id = NULL, pro = 0, company_admin = 0 WHERE id = ?1 AND company_id = ?2",
            params![user, id],
        )?;
        if n == 0 {
            return Err(DbError::NotFound);
        }
        conn.execute(
            "DELETE FROM team_members WHERE user_id = ?1 AND team_id IN (SELECT id FROM teams WHERE company_id = ?2)",
            params![user, id],
        )?;
        Ok(())
    }

    /// Nhóm mới thuộc công ty `id`.
    pub fn create_company_team(&self, id: i64, name: &str) -> DbResult<TeamInfo> {
        self.company(id)?;
        let team = self.create_team(name)?;
        self.conn().execute("UPDATE teams SET company_id = ?1 WHERE id = ?2", params![id, team.id])?;
        Ok(team)
    }
}
