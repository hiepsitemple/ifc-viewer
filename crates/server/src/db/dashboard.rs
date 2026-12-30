//! Dashboard công ty: cài đặt dashboard của dự án, ảnh công trường, link dashboard.

use super::*;
use api_types::{DashboardLink, PhotoInfo, ProjectDashboard};

/// Tối đa số ảnh công trường của một dự án.
pub const MAX_PHOTOS: i64 = 5000;
/// Tối đa số link dashboard của một công ty.
const MAX_LINKS: i64 = 20;

/// Một dự án trên dashboard (chưa có view và ảnh).
pub struct DashProject {
    pub id: i64,
    pub name: String,
    pub location: String,
    pub note: String,
}

impl Db {
    pub fn project_dashboard(&self, id: i64) -> DbResult<ProjectDashboard> {
        self.conn()
            .query_row("SELECT dash_location, dash_note, dash_show FROM projects WHERE id = ?1", [id], |r| {
                Ok(ProjectDashboard { location: r.get(0)?, note: r.get(1)?, show: r.get::<_, i64>(2)? != 0 })
            })
            .optional()?
            .ok_or(DbError::NotFound)
    }

    pub fn set_project_dashboard(&self, id: i64, d: &ProjectDashboard) -> DbResult<ProjectDashboard> {
        let location = d.location.trim();
        let note = d.note.trim();
        if location.chars().count() > 120 {
            return invalid("vị trí công trường tối đa 120 ký tự");
        }
        if note.chars().count() > 2000 {
            return invalid("ghi chú tối đa 2000 ký tự");
        }
        let n = self.conn().execute(
            "UPDATE projects SET dash_location = ?2, dash_note = ?3, dash_show = ?4 WHERE id = ?1",
            params![id, location, note, d.show as i64],
        )?;
        if n == 0 {
            return Err(DbError::NotFound);
        }
        self.project_dashboard(id)
    }

    // ---- Ảnh công trường ----

    pub fn add_photo(&self, project: i64, user: i64, name: &str, width: u32, height: u32) -> DbResult<PhotoInfo> {
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(120).collect();
        let name = if name.is_empty() { "ảnh".to_owned() } else { name };
        let conn = self.conn();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM project_photos WHERE project_id = ?1", [project], |r| r.get(0))?;
        if n >= MAX_PHOTOS {
            return invalid(format!("tối đa {MAX_PHOTOS} ảnh mỗi dự án"));
        }
        let added = now();
        conn.execute(
            "INSERT INTO project_photos (project_id, name, added, added_by, width, height) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![project, name, added, user, width, height],
        )?;
        let id = conn.last_insert_rowid();
        drop(conn);
        let by = self.user(user).ok().filter(|u| !u.is_admin).map(|u| u.display_name).unwrap_or_default();
        Ok(PhotoInfo { id, name, added, by, width, height })
    }

    const PHOTO_COLS: &'static str = "p.id, p.name, p.added, CASE WHEN u.is_admin = 1 THEN '' ELSE COALESCE(u.display_name, '') END, p.width, p.height";

    fn photo_row(r: &rusqlite::Row) -> rusqlite::Result<PhotoInfo> {
        Ok(PhotoInfo { id: r.get(0)?, name: r.get(1)?, added: r.get(2)?, by: r.get(3)?, width: r.get(4)?, height: r.get(5)? })
    }

    /// Ảnh của dự án, mới nhất trước.
    pub fn photos(&self, project: i64) -> DbResult<Vec<PhotoInfo>> {
        let conn = self.conn();
        let mut st = conn.prepare(&format!(
            "SELECT {} FROM project_photos p LEFT JOIN users u ON u.id = p.added_by WHERE p.project_id = ?1 ORDER BY p.added DESC, p.id DESC",
            Self::PHOTO_COLS
        ))?;
        let rows = st.query_map([project], Self::photo_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn photo(&self, project: i64, id: i64) -> DbResult<PhotoInfo> {
        self.conn()
            .query_row(
                &format!("SELECT {} FROM project_photos p LEFT JOIN users u ON u.id = p.added_by WHERE p.project_id = ?1 AND p.id = ?2", Self::PHOTO_COLS),
                params![project, id],
                Self::photo_row,
            )
            .optional()?
            .ok_or(DbError::NotFound)
    }

    pub fn delete_photo(&self, project: i64, id: i64) -> DbResult<()> {
        let n = self.conn().execute("DELETE FROM project_photos WHERE project_id = ?1 AND id = ?2", params![project, id])?;
        if n == 0 { Err(DbError::NotFound) } else { Ok(()) }
    }

    // ---- Link dashboard ----

    pub fn create_dashboard_link(&self, company: i64, user: i64, label: &str) -> DbResult<DashboardLink> {
        let label = label.trim();
        if label.chars().count() > 80 {
            return invalid("tên link tối đa 80 ký tự");
        }
        let conn = self.conn();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM dashboard_links WHERE company_id = ?1", [company], |r| r.get(0))?;
        if n >= MAX_LINKS {
            return invalid(format!("tối đa {MAX_LINKS} link dashboard"));
        }
        let token = random_token(DASHBOARD_TOKEN_LEN / 2);
        let created = now();
        conn.execute(
            "INSERT INTO dashboard_links (token, company_id, label, created, created_by) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![token, company, label, created, user],
        )?;
        drop(conn);
        let by = self.user(user).ok().filter(|u| !u.is_admin).map(|u| u.display_name).unwrap_or_default();
        Ok(DashboardLink { token, label: label.to_owned(), created, by })
    }

    pub fn dashboard_links(&self, company: i64) -> DbResult<Vec<DashboardLink>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT d.token, d.label, d.created, CASE WHEN u.is_admin = 1 THEN '' ELSE COALESCE(u.display_name, '') END
             FROM dashboard_links d LEFT JOIN users u ON u.id = d.created_by WHERE d.company_id = ?1 ORDER BY d.created DESC",
        )?;
        let rows = st.query_map([company], |r| Ok(DashboardLink { token: r.get(0)?, label: r.get(1)?, created: r.get(2)?, by: r.get(3)? }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn delete_dashboard_link(&self, company: i64, token: &str) -> DbResult<()> {
        let n = self.conn().execute("DELETE FROM dashboard_links WHERE company_id = ?1 AND token = ?2", params![company, token])?;
        if n == 0 { Err(DbError::NotFound) } else { Ok(()) }
    }

    /// Công ty (id, tên) của mã link dashboard.
    pub fn dashboard_company(&self, token: &str) -> DbResult<Option<(i64, String)>> {
        if !is_hex(token, DASHBOARD_TOKEN_LEN) {
            return Ok(None);
        }
        Ok(self
            .conn()
            .query_row(
                "SELECT c.id, c.name FROM dashboard_links d JOIN companies c ON c.id = d.company_id WHERE d.token = ?1",
                [token],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Dự án của công ty (dự án nhóm của công ty, hoặc dự án cá nhân của người trong công ty)
    /// được đặt hiện trên dashboard, theo tên.
    pub fn dashboard_projects(&self, company: i64) -> DbResult<Vec<DashProject>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT p.id, p.name, p.dash_location, p.dash_note FROM projects p
             LEFT JOIN teams t ON t.id = p.owner_team
             LEFT JOIN users o ON o.id = p.owner_user
             WHERE p.dash_show = 1 AND (t.company_id = ?1 OR o.company_id = ?1)
             ORDER BY p.name COLLATE NOCASE, p.id",
        )?;
        let rows = st.query_map([company], |r| Ok(DashProject { id: r.get(0)?, name: r.get(1)?, location: r.get(2)?, note: r.get(3)? }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Dự án `project` có thuộc công ty `company` (và đang hiện trên dashboard) không.
    pub fn on_company_dashboard(&self, company: i64, project: i64) -> DbResult<bool> {
        Ok(self.dashboard_projects(company)?.iter().any(|p| p.id == project))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashboard_settings_photos_and_links() {
        let db = Db::open_in_memory().unwrap();
        let c = db.create_company("Steeleom", 2).unwrap();
        let u = db.create_user("nv1", "Nhân viên 1", "x", false).unwrap();
        db.add_company_member(c.id, u.id, true).unwrap();
        let team = db.create_company_team(c.id, "Kết cấu").unwrap();
        let p = db.create_project("Leroy Merlin", None, Some(team.id)).unwrap();
        assert!(db.dashboard_projects(c.id).unwrap().is_empty());
        let d = db
            .set_project_dashboard(p.id, &ProjectDashboard { location: " Reims ".into(), note: "Đổ bê tông sàn tầng 2".into(), show: true })
            .unwrap();
        assert_eq!(d.location, "Reims");
        let ps = db.dashboard_projects(c.id).unwrap();
        assert_eq!(ps.len(), 1);
        assert_eq!(ps[0].note, "Đổ bê tông sàn tầng 2");
        assert!(db.set_project_dashboard(p.id, &ProjectDashboard { location: "x".repeat(121), ..d.clone() }).is_err());

        let a = db.add_photo(p.id, u.id, "IMG_0001.jpg", 4000, 3000).unwrap();
        let b = db.add_photo(p.id, u.id, "", 10, 10).unwrap();
        assert_eq!(b.name, "ảnh");
        let list = db.photos(p.id).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(db.photo(p.id, a.id).unwrap().by, "Nhân viên 1");
        db.delete_photo(p.id, a.id).unwrap();
        assert!(db.photo(p.id, a.id).is_err());

        let l = db.create_dashboard_link(c.id, u.id, "TV phòng họp").unwrap();
        assert_eq!(l.token.len(), DASHBOARD_TOKEN_LEN);
        assert_eq!(db.dashboard_company(&l.token).unwrap().map(|x| x.1), Some("Steeleom".into()));
        assert_eq!(db.dashboard_company(&"0".repeat(DASHBOARD_TOKEN_LEN)).unwrap(), None);
        assert_eq!(db.dashboard_links(c.id).unwrap().len(), 1);
        db.delete_dashboard_link(c.id, &l.token).unwrap();
        assert_eq!(db.dashboard_company(&l.token).unwrap(), None);
    }
}
