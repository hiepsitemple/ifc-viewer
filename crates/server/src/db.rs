//! Dữ liệu tài khoản: SQLite một file (`<data>/.ifc-viewer/app.db`).
//!
//! Bảng: `users`, `sessions`, `teams`, `team_members`, `projects`. Mọi truy vấn đều ngắn,
//! nên dùng một kết nối duy nhất sau `Mutex` (NAS ít người dùng cùng lúc).

use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use api_types::{ProjectInfo, ProjectKind, Role, TeamInfo, TeamMember, UserInfo, COMMON_PROJECT};
use argon2::password_hash::phc::PasswordHash;
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use rusqlite::{params, Connection, OptionalExtension};

/// Phiên đăng nhập có hạn 30 ngày.
pub const SESSION_SECONDS: i64 = 30 * 24 * 3600;
/// Độ dài mật khẩu tối thiểu.
pub const MIN_PASSWORD: usize = 8;

const SCHEMA: &str = r#"
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS users (
    id            INTEGER PRIMARY KEY,
    username      TEXT NOT NULL UNIQUE COLLATE NOCASE,
    display_name  TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    is_admin      INTEGER NOT NULL DEFAULT 0,
    disabled      INTEGER NOT NULL DEFAULT 0,
    created       INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions (
    token   TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS teams (
    id      INTEGER PRIMARY KEY,
    name    TEXT NOT NULL UNIQUE COLLATE NOCASE,
    created INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS team_members (
    team_id INTEGER NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role    TEXT NOT NULL,
    PRIMARY KEY (team_id, user_id)
);
CREATE TABLE IF NOT EXISTS projects (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL,
    folder     TEXT NOT NULL UNIQUE,
    owner_user INTEGER REFERENCES users(id),
    owner_team INTEGER REFERENCES teams(id),
    created    INTEGER NOT NULL
);
"#;

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("{0}")]
    Invalid(String),
    #[error("không tìm thấy")]
    NotFound,
    #[error("lỗi cơ sở dữ liệu")]
    Sql(#[from] rusqlite::Error),
}

pub type DbResult<T> = Result<T, DbError>;

fn invalid<T>(msg: impl Into<String>) -> DbResult<T> {
    Err(DbError::Invalid(msg.into()))
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Băm mật khẩu bằng Argon2id (muối ngẫu nhiên). Chậm cố ý (~0,1 s): gọi trong `spawn_blocking`.
pub fn hash_password(password: &str) -> DbResult<String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|_| DbError::Invalid("không băm được mật khẩu".into()))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

/// Chuỗi hex ngẫu nhiên an toàn mật mã (`bytes` byte).
pub fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("thiếu nguồn ngẫu nhiên của hệ điều hành");
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn check_username(u: &str) -> DbResult<()> {
    let ok = (2..=40).contains(&u.chars().count()) && u.chars().all(|c| c.is_alphanumeric() || "._-@".contains(c));
    if ok { Ok(()) } else { invalid("tên đăng nhập 2–40 ký tự, chỉ gồm chữ, số và . _ - @") }
}

pub fn check_password(p: &str) -> DbResult<()> {
    if p.chars().count() >= MIN_PASSWORD { Ok(()) } else { invalid(format!("mật khẩu tối thiểu {MIN_PASSWORD} ký tự")) }
}

/// Tên thư mục an toàn từ tên dự án.
fn folder_name(id: i64, name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect::<String>()
        .trim()
        .trim_start_matches('.')
        .chars()
        .take(60)
        .collect();
    if clean.is_empty() { format!("{id}") } else { format!("{id} - {}", clean.trim()) }
}

/// Người đang đăng nhập (gắn vào request sau khi kiểm tra phiên).
#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub info: UserInfo,
    pub token: String,
}

/// Thông tin dự án lưu trong DB.
#[derive(Debug, Clone)]
pub struct ProjectRow {
    pub id: i64,
    pub name: String,
    pub folder: String,
    pub owner_user: Option<i64>,
    pub owner_team: Option<i64>,
}

pub struct Db {
    conn: Mutex<Connection>,
}

fn user_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<UserInfo> {
    Ok(UserInfo {
        id: r.get(0)?,
        username: r.get(1)?,
        display_name: r.get(2)?,
        is_admin: r.get::<_, i64>(3)? != 0,
        disabled: r.get::<_, i64>(4)? != 0,
    })
}

const USER_COLS: &str = "id, username, display_name, is_admin, disabled";

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> anyhow::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> anyhow::Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // WAL: đọc không chặn ghi; an toàn khi mất điện giữa chừng.
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---- Người dùng ----

    pub fn user_count(&self) -> DbResult<i64> {
        Ok(self.conn().query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?)
    }

    /// Tạo tài khoản (mật khẩu đã băm).
    pub fn create_user(&self, username: &str, display_name: &str, password_hash: &str, is_admin: bool) -> DbResult<UserInfo> {
        check_username(username)?;
        let display = if display_name.trim().is_empty() { username } else { display_name.trim() };
        let conn = self.conn();
        let exists: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM users WHERE username = ?1)", [username], |r| r.get(0))?;
        if exists {
            return invalid("tên đăng nhập đã có");
        }
        conn.execute(
            "INSERT INTO users (username, display_name, password_hash, is_admin, created) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![username, display, password_hash, is_admin as i64, now()],
        )?;
        let id = conn.last_insert_rowid();
        Ok(UserInfo { id, username: username.to_owned(), display_name: display.to_owned(), is_admin, disabled: false })
    }

    /// (thông tin, mã băm mật khẩu) theo tên đăng nhập.
    pub fn user_for_login(&self, username: &str) -> DbResult<Option<(UserInfo, String)>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {USER_COLS}, password_hash FROM users WHERE username = ?1"), [username], |r| {
                Ok((user_from_row(r)?, r.get::<_, String>(5)?))
            })
            .optional()?)
    }

    pub fn password_hash(&self, user_id: i64) -> DbResult<String> {
        self.conn()
            .query_row("SELECT password_hash FROM users WHERE id = ?1", [user_id], |r| r.get(0))
            .optional()?
            .ok_or(DbError::NotFound)
    }

    pub fn user(&self, id: i64) -> DbResult<UserInfo> {
        self.conn()
            .query_row(&format!("SELECT {USER_COLS} FROM users WHERE id = ?1"), [id], user_from_row)
            .optional()?
            .ok_or(DbError::NotFound)
    }

    pub fn users(&self) -> DbResult<Vec<UserInfo>> {
        let conn = self.conn();
        let mut st = conn.prepare(&format!("SELECT {USER_COLS} FROM users ORDER BY username COLLATE NOCASE"))?;
        let rows = st.query_map([], user_from_row)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn set_password(&self, id: i64, hash: &str) -> DbResult<()> {
        let n = self.conn().execute("UPDATE users SET password_hash = ?1 WHERE id = ?2", params![hash, id])?;
        if n == 0 { Err(DbError::NotFound) } else { Ok(()) }
    }

    /// Sửa tài khoản. Không cho bỏ quyền / khoá admin cuối cùng còn hoạt động.
    pub fn update_user(&self, id: i64, display_name: Option<&str>, is_admin: Option<bool>, disabled: Option<bool>) -> DbResult<UserInfo> {
        let before = self.user(id)?;
        let losing_admin = before.is_admin && !before.disabled && (is_admin == Some(false) || disabled == Some(true));
        if losing_admin {
            let active_admins: i64 =
                self.conn().query_row("SELECT COUNT(*) FROM users WHERE is_admin = 1 AND disabled = 0", [], |r| r.get(0))?;
            if active_admins <= 1 {
                return invalid("không thể bỏ quyền hoặc khoá admin cuối cùng");
            }
        }
        let conn = self.conn();
        if let Some(d) = display_name.map(str::trim).filter(|d| !d.is_empty()) {
            conn.execute("UPDATE users SET display_name = ?1 WHERE id = ?2", params![d, id])?;
        }
        if let Some(a) = is_admin {
            conn.execute("UPDATE users SET is_admin = ?1 WHERE id = ?2", params![a as i64, id])?;
        }
        if let Some(d) = disabled {
            conn.execute("UPDATE users SET disabled = ?1 WHERE id = ?2", params![d as i64, id])?;
            if d {
                conn.execute("DELETE FROM sessions WHERE user_id = ?1", [id])?;
            }
        }
        drop(conn);
        self.user(id)
    }

    // ---- Phiên ----

    pub fn create_session(&self, user_id: i64) -> DbResult<String> {
        let token = random_token(32);
        let conn = self.conn();
        conn.execute("DELETE FROM sessions WHERE expires < ?1", [now()])?;
        conn.execute(
            "INSERT INTO sessions (token, user_id, expires) VALUES (?1, ?2, ?3)",
            params![token, user_id, now() + SESSION_SECONDS],
        )?;
        Ok(token)
    }

    /// Người dùng của phiên `token` (còn hạn, tài khoản chưa bị khoá).
    pub fn session_user(&self, token: &str) -> DbResult<Option<UserInfo>> {
        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        Ok(self
            .conn()
            .query_row(
                "SELECT u.id, u.username, u.display_name, u.is_admin, u.disabled FROM sessions s
                 JOIN users u ON u.id = s.user_id WHERE s.token = ?1 AND s.expires >= ?2 AND u.disabled = 0",
                params![token, now()],
                user_from_row,
            )
            .optional()?)
    }

    pub fn delete_session(&self, token: &str) -> DbResult<()> {
        self.conn().execute("DELETE FROM sessions WHERE token = ?1", [token])?;
        Ok(())
    }

    /// Huỷ mọi phiên của người dùng, trừ `keep` (đổi mật khẩu).
    pub fn delete_other_sessions(&self, user_id: i64, keep: Option<&str>) -> DbResult<()> {
        self.conn().execute("DELETE FROM sessions WHERE user_id = ?1 AND token != ?2", params![user_id, keep.unwrap_or("")])?;
        Ok(())
    }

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

    pub fn set_member(&self, team_id: i64, user_id: i64, role: Role) -> DbResult<()> {
        self.user(user_id)?;
        let conn = self.conn();
        let team: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM teams WHERE id = ?1)", [team_id], |r| r.get(0))?;
        if !team {
            return Err(DbError::NotFound);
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

    fn team_members(&self, team_id: i64) -> DbResult<Vec<TeamMember>> {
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

    // ---- Dự án ----

    pub fn create_project(&self, name: &str, owner_user: Option<i64>, owner_team: Option<i64>) -> DbResult<ProjectRow> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return invalid("tên dự án 1–80 ký tự");
        }
        let conn = self.conn();
        // Thư mục tạm duy nhất, đổi sang "<id> - <tên>" khi đã có id.
        let tmp = format!(".new-{}", random_token(8));
        conn.execute(
            "INSERT INTO projects (name, folder, owner_user, owner_team, created) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![name, tmp, owner_user, owner_team, now()],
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

    pub fn delete_project(&self, id: i64) -> DbResult<()> {
        let n = self.conn().execute("DELETE FROM projects WHERE id = ?1", [id])?;
        if n == 0 { Err(DbError::NotFound) } else { Ok(()) }
    }

    /// Quyền của `user` trong dự án `p`, hoặc None nếu không được xem.
    pub fn role_in(&self, user: &UserInfo, p: &ProjectRow) -> DbResult<Option<Role>> {
        if user.is_admin {
            return Ok(Some(Role::Manager));
        }
        if p.owner_user == Some(user.id) {
            return Ok(Some(Role::Manager));
        }
        match p.owner_team {
            Some(t) => self.team_role(t, user.id),
            None => Ok(None),
        }
    }

    /// Quyền trong dự án `id` (kể cả dự án "Chung": mọi người Sửa, admin Quản lý).
    pub fn role_in_id(&self, user: &UserInfo, id: i64) -> DbResult<Option<Role>> {
        if id == COMMON_PROJECT {
            return Ok(Some(if user.is_admin { Role::Manager } else { Role::Editor }));
        }
        let p = self.project(id)?;
        self.role_in(user, &p)
    }

    /// Các dự án `user` xem được, "Chung" đứng đầu.
    pub fn projects_for(&self, user: &UserInfo) -> DbResult<Vec<ProjectInfo>> {
        let rows: Vec<(ProjectRow, Option<String>, Option<String>)> = {
            let conn = self.conn();
            let mut st = conn.prepare(
                "SELECT p.id, p.name, p.folder, p.owner_user, p.owner_team, u.display_name, t.name FROM projects p
                 LEFT JOIN users u ON u.id = p.owner_user LEFT JOIN teams t ON t.id = p.owner_team
                 ORDER BY p.name COLLATE NOCASE",
            )?;
            st.query_map([], |r| {
                Ok((
                    ProjectRow { id: r.get(0)?, name: r.get(1)?, folder: r.get(2)?, owner_user: r.get(3)?, owner_team: r.get(4)? },
                    r.get(5)?,
                    r.get(6)?,
                ))
            })?
            .collect::<Result<_, _>>()?
        };
        let mut out = vec![ProjectInfo {
            id: COMMON_PROJECT,
            name: "Chung".into(),
            kind: ProjectKind::Common,
            owner: "Mọi người".into(),
            team_id: None,
            role: if user.is_admin { Role::Manager } else { Role::Editor },
        }];
        for (p, user_name, team_name) in rows {
            let Some(role) = self.role_in(user, &p)? else { continue };
            let (kind, owner) = match (p.owner_team, team_name) {
                (Some(_), Some(t)) => (ProjectKind::Team, t),
                _ => (ProjectKind::Personal, user_name.unwrap_or_else(|| "?".into())),
            };
            out.push(ProjectInfo { id: p.id, name: p.name, kind, owner, team_id: p.owner_team, role });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(db: &Db, name: &str, admin: bool) -> UserInfo {
        // Mã băm giả: test không cần Argon2 thật (chậm).
        db.create_user(name, "", "x", admin).unwrap()
    }

    #[test]
    fn roles_follow_owner_team_and_admin() {
        let db = Db::open_in_memory().unwrap();
        let admin = user(&db, "admin", true);
        let an = user(&db, "an", false);
        let binh = user(&db, "binh", false);
        let chi = user(&db, "chi", false);

        let team = db.create_team("Kết cấu").unwrap();
        db.set_member(team.id, binh.id, Role::Manager).unwrap();
        db.set_member(team.id, chi.id, Role::Viewer).unwrap();

        let personal = db.create_project("Nhà An", Some(an.id), None).unwrap();
        let shared = db.create_project("Cầu X", None, Some(team.id)).unwrap();
        assert!(shared.folder.starts_with(&format!("{} - ", shared.id)));

        assert_eq!(db.role_in(&an, &personal).unwrap(), Some(Role::Manager));
        assert_eq!(db.role_in(&binh, &personal).unwrap(), None);
        assert_eq!(db.role_in(&admin, &personal).unwrap(), Some(Role::Manager));
        assert_eq!(db.role_in(&binh, &shared).unwrap(), Some(Role::Manager));
        assert_eq!(db.role_in(&chi, &shared).unwrap(), Some(Role::Viewer));
        assert_eq!(db.role_in(&an, &shared).unwrap(), None);
        assert_eq!(db.role_in_id(&an, COMMON_PROJECT).unwrap(), Some(Role::Editor));

        let names = |u: &UserInfo| db.projects_for(u).unwrap().into_iter().map(|p| p.name).collect::<Vec<_>>();
        assert_eq!(names(&an), ["Chung", "Nhà An"]);
        assert_eq!(names(&chi), ["Chung", "Cầu X"]);
        assert_eq!(names(&admin), ["Chung", "Cầu X", "Nhà An"]);

        // Nhóm còn dự án thì không xoá được.
        assert!(db.delete_team(team.id).is_err());
    }

    #[test]
    fn sessions_and_last_admin_guard() {
        let db = Db::open_in_memory().unwrap();
        let admin = user(&db, "admin", true);
        let t = db.create_session(admin.id).unwrap();
        assert_eq!(db.session_user(&t).unwrap().map(|u| u.id), Some(admin.id));
        assert!(db.session_user("abc").unwrap().is_none());
        assert!(db.update_user(admin.id, None, Some(false), None).is_err(), "admin cuối cùng");
        let other = user(&db, "khoa", false);
        let t2 = db.create_session(other.id).unwrap();
        db.update_user(other.id, None, None, Some(true)).unwrap();
        assert!(db.session_user(&t2).unwrap().is_none(), "khoá tài khoản thì huỷ phiên");
        assert!(db.create_user("ADMIN", "", "x", false).is_err(), "tên trùng không phân biệt hoa thường");
        assert!(check_username("a b").is_err());
    }

    #[test]
    fn password_hash_roundtrip() {
        let h = hash_password("mat-khau-dai").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password("mat-khau-dai", &h));
        assert!(!verify_password("sai", &h));
    }
}
