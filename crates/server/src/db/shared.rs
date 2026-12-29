//! Ghi chú / view dùng chung, trạng thái lắp dựng, link chia sẻ, token API.

use super::*;

impl Db {
    // ---- Ghi chú / view dùng chung ----

    pub fn shared_items(&self, project: i64) -> DbResult<Vec<SharedItem>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            &format!(
                "SELECT s.id, s.kind, s.scope, s.data, s.author_id, {AUTHOR_NAME}, s.created, s.updated
                 FROM shared_items s LEFT JOIN users u ON u.id = s.author_id WHERE s.project_id = ?1 ORDER BY s.id"
            ),
        )?;
        let rows = st.query_map([project], item_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn shared_item(&self, project: i64, id: i64) -> DbResult<SharedItem> {
        self.conn()
            .query_row(
                &format!(
                    "SELECT s.id, s.kind, s.scope, s.data, s.author_id, {AUTHOR_NAME}, s.created, s.updated
                     FROM shared_items s LEFT JOIN users u ON u.id = s.author_id WHERE s.project_id = ?1 AND s.id = ?2"
                ),
                params![project, id],
                item_row,
            )
            .optional()?
            .ok_or(DbError::NotFound)
    }

    pub fn create_shared_item(&self, project: i64, author: i64, kind: &str, scope: &str, data: &serde_json::Value) -> DbResult<SharedItem> {
        if kind != api_types::ITEM_NOTE && kind != api_types::ITEM_VIEW {
            return invalid("loại mục không hợp lệ");
        }
        let id = {
            let conn = self.conn();
            let t = now();
            conn.execute(
                "INSERT INTO shared_items (project_id, kind, scope, data, author_id, created, updated) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                params![project, kind, scope, data.to_string(), author, t],
            )?;
            conn.last_insert_rowid()
        };
        self.shared_item(project, id)
    }

    pub fn update_shared_item(&self, project: i64, id: i64, data: &serde_json::Value) -> DbResult<SharedItem> {
        let n = self.conn().execute(
            "UPDATE shared_items SET data = ?1, updated = ?2 WHERE project_id = ?3 AND id = ?4",
            params![data.to_string(), now(), project, id],
        )?;
        if n == 0 {
            return Err(DbError::NotFound);
        }
        self.shared_item(project, id)
    }

    pub fn delete_shared_item(&self, project: i64, id: i64) -> DbResult<()> {
        let n = self.conn().execute("DELETE FROM shared_items WHERE project_id = ?1 AND id = ?2", params![project, id])?;
        if n == 0 { Err(DbError::NotFound) } else { Ok(()) }
    }

    pub fn project_layout(&self, project: i64) -> DbResult<ProjectLayout> {
        let row: Option<(String, i64, Option<String>)> = self
            .conn()
            .query_row(
                "SELECT l.data, l.updated, CASE WHEN u.is_admin = 1 THEN NULL ELSE u.display_name END FROM project_layouts l LEFT JOIN users u ON u.id = l.updated_by WHERE l.project_id = ?1",
                [project],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(match row {
            Some((data, updated, updated_by)) => ProjectLayout { data: serde_json::from_str(&data).ok(), updated, updated_by, roles: Default::default() },
            None => ProjectLayout::default(),
        })
    }

    pub fn set_project_layout(&self, project: i64, user: i64, data: &serde_json::Value) -> DbResult<ProjectLayout> {
        self.conn().execute(
            "INSERT INTO project_layouts (project_id, data, updated, updated_by) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(project_id) DO UPDATE SET data = excluded.data, updated = excluded.updated, updated_by = excluded.updated_by",
            params![project, data.to_string(), now(), user],
        )?;
        self.project_layout(project)
    }

    /// Ảnh đại diện của dự án (PNG).
    pub fn project_image(&self, project: i64) -> DbResult<Option<(Vec<u8>, i64)>> {
        Ok(self
            .conn()
            .query_row("SELECT png, updated FROM project_images WHERE project_id = ?1", [project], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    /// Đặt (`Some`) hoặc bỏ (`None`) ảnh đại diện của dự án.
    pub fn set_project_image(&self, project: i64, png: Option<&[u8]>) -> DbResult<()> {
        match png {
            Some(b) => self.conn().execute(
                "INSERT INTO project_images (project_id, png, updated) VALUES (?1, ?2, ?3)
                 ON CONFLICT(project_id) DO UPDATE SET png = excluded.png, updated = excluded.updated",
                params![project, b, now()],
            )?,
            None => self.conn().execute("DELETE FROM project_images WHERE project_id = ?1", [project])?,
        };
        Ok(())
    }

    /// Mọi tài khoản đang hoạt động và mọi nhóm (chỉ tên), để chọn thành viên dự án.
    /// Người và nhóm `me` được chọn khi thêm thành viên dự án: người và nhóm cùng công ty
    /// (admin hệ thống: tất cả). Người ngoài công ty thì mời theo tên đăng nhập ([`Self::lookup_user`]).
    pub fn people(&self, me: &UserInfo) -> DbResult<People> {
        let conn = self.conn();
        let company: Option<i64> =
            conn.query_row("SELECT company_id FROM users WHERE id = ?1", [me.id], |r| r.get(0)).optional()?.flatten();
        let person = |r: &rusqlite::Row<'_>| Ok(PersonRef { id: r.get(0)?, username: r.get(1)?, display_name: r.get(2)? });
        let team = |r: &rusqlite::Row<'_>| Ok(TeamRef { id: r.get(0)?, name: r.get(1)? });
        let (users, teams) = if me.is_admin {
            let mut st = conn.prepare("SELECT id, username, display_name FROM users WHERE disabled = 0 AND is_admin = 0 ORDER BY username COLLATE NOCASE")?;
            let users = st.query_map([], person)?.collect::<Result<_, _>>()?;
            let mut st = conn.prepare("SELECT id, name FROM teams ORDER BY name COLLATE NOCASE")?;
            (users, st.query_map([], team)?.collect::<Result<_, _>>()?)
        } else if let Some(c) = company {
            let mut st = conn.prepare(
                "SELECT id, username, display_name FROM users WHERE disabled = 0 AND company_id = ?1 ORDER BY username COLLATE NOCASE",
            )?;
            let users = st.query_map([c], person)?.collect::<Result<_, _>>()?;
            let mut st = conn.prepare("SELECT id, name FROM teams WHERE company_id = ?1 ORDER BY name COLLATE NOCASE")?;
            (users, st.query_map([c], team)?.collect::<Result<_, _>>()?)
        } else {
            (Vec::new(), Vec::new())
        };
        Ok(People { users, teams })
    }

    /// Một tài khoản đang hoạt động, đúng tên đăng nhập (không phân biệt hoa thường).
    pub fn lookup_user(&self, username: &str) -> DbResult<Option<PersonRef>> {
        Ok(self
            .conn()
            .query_row("SELECT id, username, display_name FROM users WHERE username = ?1 AND disabled = 0 AND is_admin = 0", [username.trim()], |r| {
                Ok(PersonRef { id: r.get(0)?, username: r.get(1)?, display_name: r.get(2)? })
            })
            .optional()?)
    }

    /// Các dự án `user` xem được.
    pub fn projects_for(&self, user: &UserInfo) -> DbResult<Vec<ProjectInfo>> {
        let rows: Vec<(ProjectRow, Option<String>, Option<String>, Option<i64>)> = {
            let conn = self.conn();
            let mut st = conn.prepare(
                "SELECT p.id, p.name, p.folder, p.owner_user, p.owner_team, u.display_name, t.name, i.updated FROM projects p
                 LEFT JOIN users u ON u.id = p.owner_user LEFT JOIN teams t ON t.id = p.owner_team
                 LEFT JOIN project_images i ON i.project_id = p.id
                 ORDER BY p.name COLLATE NOCASE",
            )?;
            st.query_map([], |r| {
                Ok((
                    ProjectRow { id: r.get(0)?, name: r.get(1)?, folder: r.get(2)?, owner_user: r.get(3)?, owner_team: r.get(4)? },
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            })?
            .collect::<Result<_, _>>()?
        };
        let full = if Self::unlimited(user) { None } else { Some(self.full_projects(user.id)?) };
        let mut out = Vec::new();
        for (p, user_name, team_name, image_updated) in rows {
            let Some(granted) = self.granted_role(user, &p)? else { continue };
            let limited = full.as_ref().is_some_and(|f| !f.contains(&p.id));
            let role = if limited { Role::Viewer } else { granted };
            let download = self.can_download(user, &p)?;
            let (kind, owner) = match (p.owner_team, team_name) {
                (Some(_), Some(t)) => (ProjectKind::Team, t),
                _ => (ProjectKind::Personal, user_name.unwrap_or_else(|| "?".into())),
            };
            out.push(ProjectInfo { id: p.id, name: p.name, kind, owner, team_id: p.owner_team, role, image_updated, limited, download });
        }
        Ok(out)
    }

    // ---- Trạng thái lắp dựng ----

    pub fn erection(&self, project: i64) -> DbResult<Vec<ErectionMark>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT e.gid, e.fab, e.del, e.ere, CASE WHEN u.is_admin = 1 THEN '' ELSE COALESCE(u.display_name, '') END, e.updated FROM erection e
             LEFT JOIN users u ON u.id = e.updated_by WHERE e.project_id = ?1 ORDER BY e.gid",
        )?;
        let rows = st.query_map([project], |r| {
            Ok(ErectionMark { gid: r.get(0)?, fab: r.get(1)?, del: r.get(2)?, ere: r.get(3)?, by: r.get(4)?, updated: r.get(5)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Áp một thay đổi cho nhiều cấu kiện; trả về số cấu kiện đã đổi.
    pub fn set_erection(&self, project: i64, user: i64, gids: &[String], stage: Option<Stage>, date: Option<&str>) -> DbResult<usize> {
        if let Some(d) = date {
            if !api_types::valid_date(d) {
                return invalid("ngày không hợp lệ (YYYY-MM-DD)");
            }
        }
        if gids.len() > 200_000 || gids.iter().any(|g| g.is_empty() || g.len() > 64) {
            return invalid("danh sách cấu kiện không hợp lệ");
        }
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let t = now();
        for gid in gids {
            let mut m: ErectionMark = tx
                .query_row("SELECT fab, del, ere FROM erection WHERE project_id = ?1 AND gid = ?2", params![project, gid], |r| {
                    Ok(ErectionMark { gid: gid.clone(), fab: r.get(0)?, del: r.get(1)?, ere: r.get(2)?, ..Default::default() })
                })
                .optional()?
                .unwrap_or_else(|| ErectionMark { gid: gid.clone(), ..Default::default() });
            api_types::apply_erection(&mut m, stage, date);
            if m.fab.is_none() && m.del.is_none() && m.ere.is_none() {
                tx.execute("DELETE FROM erection WHERE project_id = ?1 AND gid = ?2", params![project, gid])?;
            } else {
                tx.execute(
                    "INSERT INTO erection (project_id, gid, fab, del, ere, updated, updated_by) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT (project_id, gid) DO UPDATE SET fab = ?3, del = ?4, ere = ?5, updated = ?6, updated_by = ?7",
                    params![project, gid, m.fab, m.del, m.ere, t, user],
                )?;
            }
        }
        tx.commit()?;
        Ok(gids.len())
    }

    // ---- Link chia sẻ ----

    pub fn create_share(&self, project: i64, user: i64, label: &str, days: u32) -> DbResult<ShareLink> {
        if !(1..=365).contains(&days) {
            return invalid("thời hạn 1–365 ngày");
        }
        let label = label.trim();
        if label.chars().count() > 80 {
            return invalid("tên link tối đa 80 ký tự");
        }
        let token = random_token(SHARE_TOKEN_LEN / 2);
        let (created, expires) = (now(), now() + i64::from(days) * 86_400);
        self.conn().execute(
            "INSERT INTO share_links (token, project_id, label, created, expires, created_by) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![token, project, label, created, expires, user],
        )?;
        let by = self.user(user).map(|u| u.display_name).unwrap_or_default();
        Ok(ShareLink { token, label: label.to_owned(), created, expires, by })
    }

    pub fn shares(&self, project: i64) -> DbResult<Vec<ShareLink>> {
        let conn = self.conn();
        conn.execute("DELETE FROM share_links WHERE expires < ?1", [now()])?;
        let mut st = conn.prepare(
            "SELECT s.token, s.label, s.created, s.expires, CASE WHEN u.is_admin = 1 THEN '' ELSE COALESCE(u.display_name, '') END FROM share_links s
             LEFT JOIN users u ON u.id = s.created_by WHERE s.project_id = ?1 ORDER BY s.created DESC",
        )?;
        let rows = st.query_map([project], |r| {
            Ok(ShareLink { token: r.get(0)?, label: r.get(1)?, created: r.get(2)?, expires: r.get(3)?, by: r.get(4)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn delete_share(&self, project: i64, token: &str) -> DbResult<()> {
        let n = self.conn().execute("DELETE FROM share_links WHERE project_id = ?1 AND token = ?2", params![project, token])?;
        if n == 0 { Err(DbError::NotFound) } else { Ok(()) }
    }

    /// Phạm vi của link `token` (còn hạn).
    pub fn share_scope(&self, token: &str) -> DbResult<Option<ShareScope>> {
        if !is_hex(token, SHARE_TOKEN_LEN) {
            return Ok(None);
        }
        Ok(self
            .conn()
            .query_row(
                "SELECT s.project_id, p.name, s.expires FROM share_links s JOIN projects p ON p.id = s.project_id
                 WHERE s.token = ?1 AND s.expires >= ?2",
                params![token, now()],
                |r| Ok(ShareScope { project: r.get(0)?, project_name: r.get(1)?, expires: r.get(2)? }),
            )
            .optional()?)
    }

    // ---- Token API ----

    pub fn create_api_token(&self, user: i64, name: &str) -> DbResult<CreatedApiToken> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 60 {
            return invalid("tên token 1–60 ký tự");
        }
        let conn = self.conn();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM api_tokens WHERE user_id = ?1", [user], |r| r.get(0))?;
        if n >= 20 {
            return invalid("tối đa 20 token cho mỗi tài khoản");
        }
        let token = random_token(API_TOKEN_LEN / 2);
        conn.execute(
            "INSERT INTO api_tokens (hash, user_id, name, created) VALUES (?1, ?2, ?3, ?4)",
            params![sha256_hex(&token), user, name, now()],
        )?;
        Ok(CreatedApiToken { id: conn.last_insert_rowid(), token })
    }

    pub fn api_tokens(&self, user: i64) -> DbResult<Vec<ApiToken>> {
        let conn = self.conn();
        let mut st = conn.prepare("SELECT id, name, created, last_used FROM api_tokens WHERE user_id = ?1 ORDER BY created DESC")?;
        let rows = st.query_map([user], |r| Ok(ApiToken { id: r.get(0)?, name: r.get(1)?, created: r.get(2)?, last_used: r.get(3)? }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn delete_api_token(&self, user: i64, id: i64) -> DbResult<()> {
        let n = self.conn().execute("DELETE FROM api_tokens WHERE user_id = ?1 AND id = ?2", params![user, id])?;
        if n == 0 { Err(DbError::NotFound) } else { Ok(()) }
    }

    /// Người dùng của token API `token` (tài khoản chưa bị khoá); ghi lại lần dùng.
    pub fn api_token_user(&self, token: &str) -> DbResult<Option<UserInfo>> {
        if !is_hex(token, API_TOKEN_LEN) {
            return Ok(None);
        }
        let hash = sha256_hex(token);
        let conn = self.conn();
        let u = conn
            .query_row(
                &format!("SELECT {} FROM api_tokens t JOIN users u ON u.id = t.user_id WHERE t.hash = ?1 AND u.disabled = 0", USER_COLS_U),
                [&hash],
                user_from_row,
            )
            .optional()?;
        if u.is_some() {
            conn.execute("UPDATE api_tokens SET last_used = ?1 WHERE hash = ?2", params![now(), hash])?;
        }
        Ok(u)
    }
}

pub(super) fn item_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SharedItem> {
    let data: String = r.get(3)?;
    Ok(SharedItem {
        id: r.get(0)?,
        kind: r.get(1)?,
        scope: r.get(2)?,
        data: serde_json::from_str(&data).unwrap_or(serde_json::Value::Null),
        author_id: r.get(4)?,
        author: r.get(5)?,
        created: r.get(6)?,
        updated: r.get(7)?,
    })
}
