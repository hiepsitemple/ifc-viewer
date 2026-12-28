//! Dữ liệu tài khoản: SQLite một file (`<data>/.ifc-viewer/app.db`).
//!
//! Bảng: `users`, `sessions`, `teams`, `team_members`, `projects`. Mọi truy vấn đều ngắn,
//! nên dùng một kết nối duy nhất sau `Mutex` (NAS ít người dùng cùng lúc).

use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use api_types::{
    ApiToken, CompanyInfo, CompanyMember, CompanyRef, CreatedApiToken, ErectionMark, FolderGrant, FolderRole, ShareLink, ShareScope, Stage,
    People, PersonRef, ProjectInfo, ProjectKind, ProjectLayout, ProjectMember, Role, SharedItem, TeamInfo, TeamMember, TeamRef, UserInfo,
};
use argon2::password_hash::phc::PasswordHash;
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use rusqlite::{params, Connection, OptionalExtension};

/// Phiên đăng nhập có hạn 30 ngày.
pub const SESSION_SECONDS: i64 = 30 * 24 * 3600;
/// Độ dài mật khẩu tối thiểu.
pub const MIN_PASSWORD: usize = 8;

const SCHEMA: &str = r#"
PRAGMA foreign_keys = ON;
-- Công ty: mua licence Pro cho người của mình.
CREATE TABLE IF NOT EXISTS companies (
    id       INTEGER PRIMARY KEY,
    name     TEXT NOT NULL UNIQUE COLLATE NOCASE,
    licenses INTEGER NOT NULL DEFAULT 0,
    created  INTEGER NOT NULL
);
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
-- Thành viên dự án: một người (user_id) hoặc cả một nhóm (team_id).
CREATE TABLE IF NOT EXISTS project_members (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    user_id    INTEGER REFERENCES users(id) ON DELETE CASCADE,
    team_id    INTEGER REFERENCES teams(id) ON DELETE CASCADE,
    role       TEXT NOT NULL,
    CHECK ((user_id IS NULL) != (team_id IS NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS project_members_user ON project_members(project_id, user_id) WHERE user_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS project_members_team ON project_members(project_id, team_id) WHERE team_id IS NOT NULL;
-- Ghi chú và view đã lưu, dùng chung trong dự án (data: JSON do viewer định nghĩa).
CREATE TABLE IF NOT EXISTS shared_items (
    id         INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,
    scope      TEXT NOT NULL,
    data       TEXT NOT NULL,
    author_id  INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created    INTEGER NOT NULL,
    updated    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS shared_items_project ON shared_items(project_id);
-- Cây thư mục Directory dùng chung của dự án.
CREATE TABLE IF NOT EXISTS project_layouts (
    project_id INTEGER PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    data       TEXT NOT NULL,
    updated    INTEGER NOT NULL,
    updated_by INTEGER REFERENCES users(id) ON DELETE SET NULL
);
-- Quyền đặt riêng trên một thư mục của Directory (folder 0 = thư mục gốc).
CREATE TABLE IF NOT EXISTS folder_access (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    folder     INTEGER NOT NULL,
    user_id    INTEGER REFERENCES users(id) ON DELETE CASCADE,
    team_id    INTEGER REFERENCES teams(id) ON DELETE CASCADE,
    role       TEXT NOT NULL,
    CHECK ((user_id IS NULL) != (team_id IS NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS folder_access_user ON folder_access(project_id, folder, user_id) WHERE user_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS folder_access_team ON folder_access(project_id, folder, team_id) WHERE team_id IS NOT NULL;
-- Ảnh đại diện của dự án (PNG, chụp từ một view đã lưu).
CREATE TABLE IF NOT EXISTS project_images (
    project_id INTEGER PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    png        BLOB NOT NULL,
    updated    INTEGER NOT NULL
);
-- Trạng thái lắp dựng theo GlobalId: ngày đạt từng giai đoạn (YYYY-MM-DD).
CREATE TABLE IF NOT EXISTS erection (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    gid        TEXT NOT NULL,
    fab        TEXT,
    del        TEXT,
    ere        TEXT,
    updated    INTEGER NOT NULL,
    updated_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    PRIMARY KEY (project_id, gid)
);
-- Link xem chỉ đọc có hạn dùng (không cần tài khoản).
CREATE TABLE IF NOT EXISTS share_links (
    token      TEXT PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    label      TEXT NOT NULL,
    created    INTEGER NOT NULL,
    expires    INTEGER NOT NULL,
    created_by INTEGER REFERENCES users(id) ON DELETE SET NULL
);
-- Token API cho script (chỉ đọc). Chỉ lưu bản băm SHA-256.
CREATE TABLE IF NOT EXISTS api_tokens (
    id         INTEGER PRIMARY KEY,
    hash       TEXT NOT NULL UNIQUE,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    created    INTEGER NOT NULL,
    last_used  INTEGER
);
"#;

/// Độ dài (ký tự hex) của token link chia sẻ và token API; phiên đăng nhập dài 64.
pub const SHARE_TOKEN_LEN: usize = 48;
pub const API_TOKEN_LEN: usize = 56;

fn is_hex(t: &str, len: usize) -> bool {
    t.len() == len && t.bytes().all(|b| b.is_ascii_hexdigit())
}

fn sha256_hex(t: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(t.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Phiên bản dữ liệu (PRAGMA user_version).
/// 1: dự án nhóm không còn mở cho cả nhóm; chỉ thành viên dự án mới thấy.
/// 2: gói Premium, email, khách hàng Stripe; người tạo dự án (tính hạn mức gói miễn phí).
/// 3: công ty và licence Pro; mỗi nhóm cũ thành một công ty; quyền tải xuống, ngày tham gia dự án.
const DB_VERSION: i64 = 3;

/// Số dự án tham gia sớm nhất người không có licence được dùng đủ tính năng (mặc định).
pub const DEFAULT_FREE_PROJECTS: u32 = 5;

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

/// Giờ unix tính bằng mili giây (thứ tự tham gia dự án: phân biệt được hai lần trong cùng một giây).
fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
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
    pub kind: AuthKind,
}

/// Cách người gọi được xác thực.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthKind {
    /// Phiên đăng nhập bình thường.
    Session,
    /// Token API cho script: chỉ đọc, quyền như chủ token.
    Api,
    /// Link chia sẻ: chỉ đọc một dự án, không có tài khoản.
    Share(ShareScope),
}

impl CurrentUser {
    /// Người xem qua link chia sẻ (khách, không tài khoản).
    pub fn guest(scope: ShareScope, token: String) -> Self {
        let info = UserInfo {
            id: -scope.project,
            username: "share".into(),
            display_name: "Khách".into(),
            is_admin: false,
            disabled: false,
            premium: false,
            company: None,
        };
        Self { info, token, kind: AuthKind::Share(scope) }
    }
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
    /// Gói Free: số dự án tham gia sớm nhất được dùng đủ tính năng.
    free_limit: std::sync::atomic::AtomicU32,
}

fn user_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<UserInfo> {
    Ok(UserInfo {
        id: r.get(0)?,
        username: r.get(1)?,
        display_name: r.get(2)?,
        is_admin: r.get::<_, i64>(3)? != 0,
        disabled: r.get::<_, i64>(4)? != 0,
        premium: r.get::<_, i64>(5)? != 0,
        company: r.get(6)?,
    })
}

/// Cột của [`UserInfo`]: `premium` là có licence Pro (mua riêng hoặc công ty gán).
const USER_COLS: &str = "id, username, display_name, is_admin, disabled, (premium OR (pro AND company_id IS NOT NULL)),
    (SELECT name FROM companies c WHERE c.id = users.company_id)";
const USER_COLS_U: &str = "u.id, u.username, u.display_name, u.is_admin, u.disabled, (u.premium OR (u.pro AND u.company_id IS NOT NULL)),
    (SELECT name FROM companies c WHERE c.id = u.company_id)";

/// Phiên bản 3: thêm công ty và licence. Mỗi nhóm cũ thành một công ty cùng tên; thành viên
/// nhóm vào công ty đó và được gán licence Pro (số licence = số người), nên không ai mất quyền.
/// Admin trước đây là Quản lý mọi dự án nhóm: ghi thành thành viên dự án để giữ quyền đó (từ
/// nay admin hệ thống không tự thấy dự án của công ty).
fn migrate_companies(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "ALTER TABLE users ADD COLUMN company_id INTEGER REFERENCES companies(id) ON DELETE SET NULL;
         ALTER TABLE users ADD COLUMN company_admin INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE users ADD COLUMN pro INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE teams ADD COLUMN company_id INTEGER REFERENCES companies(id) ON DELETE SET NULL;
         ALTER TABLE project_members ADD COLUMN download INTEGER NOT NULL DEFAULT 1;
         ALTER TABLE project_members ADD COLUMN added INTEGER NOT NULL DEFAULT 0;
         UPDATE project_members SET added = 1000 * COALESCE((SELECT created FROM projects p WHERE p.id = project_members.project_id), 0);",
    )?;
    let teams: Vec<(i64, String, i64)> = {
        let mut st = conn.prepare("SELECT id, name, created FROM teams ORDER BY id")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?
    };
    for (team, name, created) in teams {
        conn.execute("INSERT OR IGNORE INTO companies (name, licenses, created) VALUES (?1, 0, ?2)", params![name, created])?;
        let company: i64 = conn.query_row("SELECT id FROM companies WHERE name = ?1", [&name], |r| r.get(0))?;
        conn.execute("UPDATE teams SET company_id = ?1 WHERE id = ?2", params![company, team])?;
        conn.execute(
            "UPDATE users SET company_id = ?1, pro = 1
             WHERE company_id IS NULL AND id IN (SELECT user_id FROM team_members WHERE team_id = ?2)",
            params![company, team],
        )?;
        conn.execute(
            "UPDATE users SET company_admin = 1
             WHERE company_id = ?1 AND id IN (SELECT user_id FROM team_members WHERE team_id = ?2 AND role = 'manager')",
            params![company, team],
        )?;
        conn.execute(
            "UPDATE companies SET licenses = (SELECT COUNT(*) FROM users WHERE company_id = ?1 AND pro = 1) WHERE id = ?1",
            [company],
        )?;
    }
    Ok(())
}

/// Admin hệ thống chỉ quản trị: không là thành viên dự án, nhóm hay công ty nào, và không để lại
/// tên ở cây thư mục, trạng thái lắp dựng hay link chia sẻ. Chạy mỗi lần mở dữ liệu (và khi
/// một tài khoản được đặt làm admin), nên dữ liệu cũ cũng được dọn.
fn scrub_system_admins(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "DELETE FROM project_members WHERE user_id IN (SELECT id FROM users WHERE is_admin = 1);
         DELETE FROM team_members WHERE user_id IN (SELECT id FROM users WHERE is_admin = 1);
         DELETE FROM folder_access WHERE user_id IN (SELECT id FROM users WHERE is_admin = 1);
         UPDATE users SET company_id = NULL, company_admin = 0, pro = 0 WHERE is_admin = 1 AND company_id IS NOT NULL;
         UPDATE project_layouts SET updated_by = NULL WHERE updated_by IN (SELECT id FROM users WHERE is_admin = 1);
         UPDATE erection SET updated_by = NULL WHERE updated_by IN (SELECT id FROM users WHERE is_admin = 1);
         UPDATE share_links SET created_by = NULL WHERE created_by IN (SELECT id FROM users WHERE is_admin = 1);
         -- Dự án nhóm không còn ai Quản lý (trước đây chỉ admin quản lý): giao cho quản trị
         -- công ty sở hữu nhóm.
         INSERT INTO project_members (project_id, user_id, role, added)
         SELECT p.id, u.id, 'manager', 1000 * p.created FROM projects p
           JOIN teams t ON t.id = p.owner_team
           JOIN users u ON u.company_id = t.company_id AND u.company_admin = 1 AND u.is_admin = 0 AND u.disabled = 0
         WHERE p.owner_user IS NULL AND t.company_id IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM project_members m WHERE m.project_id = p.id AND m.role = 'manager')
         ON CONFLICT (project_id, user_id) WHERE user_id IS NOT NULL DO UPDATE SET role = 'manager';",
    )
}

/// Tên người viết để hiện cho người khác: admin hệ thống không hiện tên.
const AUTHOR_NAME: &str = "CASE WHEN u.is_admin = 1 THEN '' ELSE COALESCE(u.display_name, '?') END";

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
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 1 {
            // Trước đây mọi thành viên nhóm đều vào được dự án của nhóm: giữ nguyên quyền đó
            // bằng cách ghi họ thành thành viên dự án.
            conn.execute(
                "INSERT OR IGNORE INTO project_members (project_id, user_id, role)
                 SELECT p.id, m.user_id, m.role FROM projects p JOIN team_members m ON m.team_id = p.owner_team",
                [],
            )?;
        }
        let has = |table: &str, col: &str| -> rusqlite::Result<bool> {
            conn.query_row(&format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1"), [col], |r| r.get::<_, i64>(0)).map(|n| n > 0)
        };
        if !has("users", "premium")? {
            conn.execute_batch(
                "ALTER TABLE users ADD COLUMN premium INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE users ADD COLUMN email TEXT;
                 ALTER TABLE users ADD COLUMN stripe_customer TEXT;",
            )?;
        }
        if !has("projects", "created_by")? {
            conn.execute_batch(
                "ALTER TABLE projects ADD COLUMN created_by INTEGER REFERENCES users(id) ON DELETE SET NULL;
                 UPDATE projects SET created_by = COALESCE(owner_user,
                    (SELECT MIN(user_id) FROM project_members m WHERE m.project_id = projects.id AND m.role = 'manager'));",
            )?;
        }
        if !has("users", "company_id")? {
            migrate_companies(&conn)?;
        }
        scrub_system_admins(&conn)?;
        conn.pragma_update(None, "user_version", DB_VERSION)?;
        Ok(Self { conn: Mutex::new(conn), free_limit: DEFAULT_FREE_PROJECTS.into() })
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
        Ok(UserInfo { id, username: username.to_owned(), display_name: display.to_owned(), is_admin, disabled: false, premium: false, company: None })
    }

    pub fn set_email(&self, id: i64, email: Option<&str>) -> DbResult<()> {
        self.conn().execute("UPDATE users SET email = ?1 WHERE id = ?2", params![email, id])?;
        Ok(())
    }

    pub fn email(&self, id: i64) -> DbResult<Option<String>> {
        Ok(self.conn().query_row("SELECT email FROM users WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten())
    }

    /// Bật / tắt Premium; ghi kèm mã khách hàng Stripe khi có.
    pub fn set_premium(&self, id: i64, premium: bool, stripe_customer: Option<&str>) -> DbResult<()> {
        let conn = self.conn();
        let n = conn.execute("UPDATE users SET premium = ?1 WHERE id = ?2", params![premium as i64, id])?;
        if n == 0 {
            return Err(DbError::NotFound);
        }
        if let Some(c) = stripe_customer {
            conn.execute("UPDATE users SET stripe_customer = ?1 WHERE id = ?2", params![c, id])?;
        }
        Ok(())
    }

    /// Tài khoản gắn với mã khách hàng Stripe.
    pub fn user_by_customer(&self, customer: &str) -> DbResult<Option<i64>> {
        Ok(self.conn().query_row("SELECT id FROM users WHERE stripe_customer = ?1", [customer], |r| r.get(0)).optional()?)
    }

    /// Số dự án (còn tồn tại) do người này tạo.
    pub fn projects_created_by(&self, user: i64) -> DbResult<u32> {
        Ok(self.conn().query_row("SELECT COUNT(*) FROM projects WHERE created_by = ?1", [user], |r| r.get::<_, i64>(0))? as u32)
    }

    /// (thông tin, mã băm mật khẩu) theo tên đăng nhập.
    pub fn user_for_login(&self, username: &str) -> DbResult<Option<(UserInfo, String)>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {USER_COLS}, password_hash FROM users WHERE username = ?1"), [username], |r| {
                Ok((user_from_row(r)?, r.get::<_, String>(7)?))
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
        self.update_user_full(id, display_name, is_admin, disabled, None)
    }

    pub fn update_user_full(
        &self,
        id: i64,
        display_name: Option<&str>,
        is_admin: Option<bool>,
        disabled: Option<bool>,
        premium: Option<bool>,
    ) -> DbResult<UserInfo> {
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
            if a {
                scrub_system_admins(&conn)?;
            }
        }
        if let Some(p) = premium {
            conn.execute("UPDATE users SET premium = ?1 WHERE id = ?2", params![p as i64, id])?;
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
                &format!(
                    "SELECT {USER_COLS_U} FROM sessions s
                     JOIN users u ON u.id = s.user_id WHERE s.token = ?1 AND s.expires >= ?2 AND u.disabled = 0"
                ),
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

    /// Lỗi nếu `user` là admin hệ thống (không tham gia dự án, nhóm, công ty).
    fn not_system_admin(&self, user: i64) -> DbResult<()> {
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

    fn company_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CompanyInfo> {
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
    fn unlimited(user: &UserInfo) -> bool {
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

    /// Công ty của nhóm (None: nhóm cũ không thuộc công ty nào).
    fn team_company(&self, team: Option<i64>) -> DbResult<Option<i64>> {
        let Some(t) = team else { return Ok(None) };
        Ok(self.conn().query_row("SELECT company_id FROM teams WHERE id = ?1", [t], |r| r.get(0)).optional()?.flatten())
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
}

impl Db {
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

fn item_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SharedItem> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn user(db: &Db, name: &str, admin: bool) -> UserInfo {
        // Mã băm giả: test không cần Argon2 thật (chậm).
        db.create_user(name, "", "x", admin).unwrap()
    }

    #[test]
    fn project_image_round_trip() {
        let db = Db::open_in_memory().unwrap();
        let an = user(&db, "an", false);
        let p = db.create_project("Nhà An", Some(an.id), None).unwrap();
        assert_eq!(db.projects_for(&an).unwrap()[0].image_updated, None);
        db.set_project_image(p.id, Some(b"\x89PNG\r\n\x1a\nabc")).unwrap();
        assert!(db.projects_for(&an).unwrap()[0].image_updated.is_some());
        assert_eq!(db.project_image(p.id).unwrap().unwrap().0, b"\x89PNG\r\n\x1a\nabc");
        // Ghi đè rồi xoá; xoá dự án thì ảnh đi theo.
        db.set_project_image(p.id, Some(b"\x89PNG\r\n\x1a\nxyz")).unwrap();
        db.set_project_image(p.id, None).unwrap();
        assert!(db.project_image(p.id).unwrap().is_none());
        db.set_project_image(p.id, Some(b"\x89PNG")).unwrap();
        db.delete_project(p.id).unwrap();
        assert!(db.project_image(p.id).unwrap().is_none());
    }

    #[test]
    fn company_licences_are_counted() {
        let db = Db::open_in_memory().unwrap();
        let (an, binh, chi) = (user(&db, "an", false), user(&db, "binh", false), user(&db, "chi", false));
        let c = db.create_company("Steeleom", 2).unwrap();
        for u in [&an, &binh, &chi] {
            db.add_company_member(c.id, u.id, false).unwrap();
        }
        db.set_company_member(c.id, an.id, Some(true), Some(true)).unwrap();
        db.set_company_member(c.id, binh.id, Some(true), None).unwrap();
        // Hết licence.
        assert!(db.set_company_member(c.id, chi.id, Some(true), None).is_err());
        assert_eq!(db.company(c.id).unwrap().used, 2);
        assert!(db.user(binh.id).unwrap().premium);
        assert_eq!(db.user(binh.id).unwrap().company.as_deref(), Some("Steeleom"));
        assert!(!db.user(chi.id).unwrap().premium);
        assert!(db.company_of(an.id).unwrap().unwrap().admin);
        // Không giảm dưới số đã gán; gỡ người thì trả licence.
        assert!(db.update_company(c.id, None, Some(1)).is_err());
        db.remove_company_member(c.id, binh.id).unwrap();
        assert!(!db.user(binh.id).unwrap().premium);
        db.set_company_member(c.id, chi.id, Some(true), None).unwrap();
        // Người đã thuộc công ty khác thì không đưa vào được.
        let other = db.create_company("3S", 1).unwrap();
        assert!(db.add_company_member(other.id, chi.id, false).is_err());
        assert!(db.delete_company(c.id).is_err());
        db.delete_company(other.id).unwrap();
        // Nhóm của công ty chỉ nhận người trong công ty.
        let team = db.create_company_team(c.id, "Kết cấu").unwrap();
        assert!(db.set_member(team.id, binh.id, Role::Editor).is_err());
        db.set_member(team.id, chi.id, Role::Editor).unwrap();
    }

    #[test]
    fn free_plan_keeps_full_rights_on_earliest_projects() {
        let db = Db::open_in_memory().unwrap();
        db.set_free_limit(2);
        let an = user(&db, "an", false);
        let binh = user(&db, "binh", false);
        let p1 = db.create_project("P1", Some(an.id), None).unwrap();
        let p2 = db.create_project("P2", Some(binh.id), None).unwrap();
        let p3 = db.create_project("P3", Some(binh.id), None).unwrap();
        db.set_project_member(p2.id, Some(an.id), None, Role::Editor, None).unwrap();
        db.set_project_member(p3.id, Some(an.id), None, Role::Editor, None).unwrap();
        // Hai dự án tham gia sớm nhất: đủ quyền; dự án thứ ba chỉ Xem.
        assert_eq!(db.role_in(&an, &p1).unwrap(), Some(Role::Manager));
        assert_eq!(db.role_in(&an, &p2).unwrap(), Some(Role::Editor));
        assert_eq!(db.role_in(&an, &p3).unwrap(), Some(Role::Viewer));
        let list = db.projects_for(&an).unwrap();
        assert!(list.iter().find(|p| p.id == p3.id).unwrap().limited);
        assert!(!list.iter().find(|p| p.id == p2.id).unwrap().limited);
        // Có licence Pro: hết giới hạn.
        let c = db.create_company("Cty B", 1).unwrap();
        db.add_company_member(c.id, an.id, true).unwrap();
        let an = db.user(an.id).unwrap();
        assert_eq!(db.role_in(&an, &p3).unwrap(), Some(Role::Editor));
        // Xoá dự án sớm nhất thì dự án kế tiếp được đủ quyền.
        db.remove_company_member(c.id, an.id).unwrap();
        let an = db.user(an.id).unwrap();
        db.delete_project(p1.id).unwrap();
        assert_eq!(db.role_in(&an, &p3).unwrap(), Some(Role::Editor));
    }

    #[test]
    fn join_order_within_one_second() {
        let db = Db::open_in_memory().unwrap();
        db.set_free_limit(2);
        let host = user(&db, "host", false);
        let nv = user(&db, "nv", false);
        // Dự án của người khác có trước, nhưng nv tham gia sau khi đã tạo hai dự án của mình.
        let p1 = db.create_project("P1", Some(host.id), None).unwrap();
        let a = db.create_project("A", Some(nv.id), None).unwrap();
        let b = db.create_project("B", Some(nv.id), None).unwrap();
        db.set_project_member(p1.id, Some(nv.id), None, Role::Editor, None).unwrap();
        assert_eq!(db.role_in(&nv, &a).unwrap(), Some(Role::Manager));
        assert_eq!(db.role_in(&nv, &b).unwrap(), Some(Role::Manager));
        assert_eq!(db.role_in(&nv, &p1).unwrap(), Some(Role::Viewer));
        // Hết licence: không đưa người vào công ty nửa chừng.
        let c = db.create_company("C", 0).unwrap();
        assert!(db.add_company_member(c.id, nv.id, true).is_err());
        assert!(db.company_of(nv.id).unwrap().is_none());
    }

    #[test]
    fn download_flag_and_people_scope() {
        let db = Db::open_in_memory().unwrap();
        let (an, binh, out) = (user(&db, "an", false), user(&db, "binh", false), user(&db, "ngoai", false));
        let c = db.create_company("Steeleom", 5).unwrap();
        db.add_company_member(c.id, an.id, true).unwrap();
        db.add_company_member(c.id, binh.id, true).unwrap();
        let team = db.create_company_team(c.id, "Kết cấu").unwrap();
        db.set_member(team.id, binh.id, Role::Editor).unwrap();
        let p = db.create_project("Dự án", Some(an.id), None).unwrap();
        db.set_project_member(p.id, None, Some(team.id), Role::Editor, None).unwrap();
        assert!(db.can_download(&binh, &p).unwrap());
        // Quyền riêng của người đó được ưu tiên hơn quyền của nhóm.
        db.set_project_member(p.id, Some(binh.id), None, Role::Editor, Some(false)).unwrap();
        assert!(!db.can_download(&binh, &p).unwrap());
        // Đổi quyền mà không gửi download: giữ nguyên.
        db.set_project_member(p.id, Some(binh.id), None, Role::Viewer, None).unwrap();
        assert!(!db.can_download(&binh, &p).unwrap());
        assert!(db.can_download(&an, &p).unwrap());
        // Người ngoài công ty: không có trong danh sách chọn, nhưng tìm đúng tên đăng nhập thì có.
        let people = db.people(&an).unwrap();
        assert_eq!(people.users.len(), 2);
        assert_eq!(people.teams.len(), 1);
        assert!(db.people(&out).unwrap().users.is_empty());
        assert_eq!(db.lookup_user("NGOAI").unwrap().unwrap().id, out.id);
        db.set_project_member(p.id, Some(out.id), None, Role::Editor, None).unwrap();
        assert_eq!(db.role_in(&out, &p).unwrap(), Some(Role::Editor));
    }

    #[test]
    fn old_teams_become_companies() {
        let dir = std::env::temp_dir().join(format!("ifc-db-mig-{}", random_token(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app.db");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT NOT NULL UNIQUE COLLATE NOCASE, display_name TEXT NOT NULL,
                    password_hash TEXT NOT NULL, is_admin INTEGER NOT NULL DEFAULT 0, disabled INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL,
                    premium INTEGER NOT NULL DEFAULT 0, email TEXT, stripe_customer TEXT);
                 CREATE TABLE teams (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, created INTEGER NOT NULL);
                 CREATE TABLE team_members (team_id INTEGER NOT NULL, user_id INTEGER NOT NULL, role TEXT NOT NULL, PRIMARY KEY (team_id, user_id));
                 CREATE TABLE projects (id INTEGER PRIMARY KEY, name TEXT NOT NULL, folder TEXT NOT NULL UNIQUE, owner_user INTEGER, owner_team INTEGER,
                    created INTEGER NOT NULL, created_by INTEGER);
                 CREATE TABLE project_members (project_id INTEGER NOT NULL, user_id INTEGER, team_id INTEGER, role TEXT NOT NULL,
                    CHECK ((user_id IS NULL) != (team_id IS NULL)));
                 INSERT INTO users (id, username, display_name, password_hash, is_admin, created) VALUES
                    (1, 'admin', 'Admin', 'x', 1, 1), (2, 'an', 'An', 'x', 0, 1), (3, 'binh', 'Bình', 'x', 0, 1);
                 INSERT INTO teams VALUES (1, 'Steeleom', 1), (2, '3S', 1);
                 INSERT INTO team_members VALUES (1, 2, 'manager'), (1, 3, 'editor');
                 INSERT INTO projects VALUES (1, 'Leroy Merlin', '1 - Leroy Merlin', NULL, 1, 10, 2);
                 INSERT INTO project_members VALUES (1, 3, NULL, 'editor');
                 PRAGMA user_version = 2;",
            )
            .unwrap();
        }
        let db = Db::open(&path).unwrap();
        let names: Vec<String> = db.companies().unwrap().into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["3S", "Steeleom"]);
        let an = db.user(2).unwrap();
        assert!(an.premium);
        assert!(db.company_of(2).unwrap().unwrap().admin);
        assert!(!db.company_of(3).unwrap().unwrap().admin);
        let steeleom = db.companies().unwrap().into_iter().find(|c| c.name == "Steeleom").unwrap();
        assert_eq!((steeleom.licenses, steeleom.used, steeleom.members), (2, 2, 2));
        // Admin hệ thống không là thành viên dự án nhóm cũ; Bình giữ quyền Sửa.
        let admin = db.user(1).unwrap();
        let p = db.project(1).unwrap();
        assert_eq!(db.role_in(&admin, &p).unwrap(), None);
        assert!(db.project_members(&p).unwrap().iter().all(|m| m.user_id != Some(1)));
        // Dự án nhóm không còn ai Quản lý: giao cho quản trị công ty (An).
        assert_eq!(db.role_in(&db.user(2).unwrap(), &p).unwrap(), Some(Role::Manager));
        assert_eq!(db.role_in(&db.user(3).unwrap(), &p).unwrap(), Some(Role::Editor));
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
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
        // Admin không thấy dự án cá nhân của người khác.
        assert_eq!(db.role_in(&admin, &personal).unwrap(), None);
        // Thuộc nhóm thôi thì chưa thấy dự án nhóm: phải là thành viên dự án.
        assert_eq!(db.role_in(&binh, &shared).unwrap(), None);
        db.set_project_member(shared.id, Some(binh.id), None, Role::Manager, None).unwrap();
        assert_eq!(db.role_in(&binh, &shared).unwrap(), Some(Role::Manager));
        assert_eq!(db.role_in(&chi, &shared).unwrap(), None);
        // Thêm cả nhóm: mọi thành viên nhóm có quyền đó; quyền riêng cao hơn vẫn giữ.
        db.set_project_member(shared.id, None, Some(team.id), Role::Viewer, None).unwrap();
        assert_eq!(db.role_in(&chi, &shared).unwrap(), Some(Role::Viewer));
        assert_eq!(db.role_in(&binh, &shared).unwrap(), Some(Role::Manager));
        assert_eq!(db.role_in(&an, &shared).unwrap(), None);
        assert_eq!(db.role_in_id(&an, 0).unwrap(), None);
        assert_eq!(db.project_members(&shared).unwrap().len(), 2);
        assert!(db.project_members(&personal).unwrap()[0].fixed);

        let names = |u: &UserInfo| db.projects_for(u).unwrap().into_iter().map(|p| p.name).collect::<Vec<_>>();
        assert_eq!(names(&an), ["Nhà An"]);
        assert_eq!(names(&chi), ["Cầu X"]);
        // Admin hệ thống chỉ quản trị: không thấy, không được thêm vào dự án, nhóm, công ty.
        assert!(names(&admin).is_empty());
        assert!(db.set_project_member(personal.id, Some(admin.id), None, Role::Viewer, None).is_err());
        assert!(db.set_member(team.id, admin.id, Role::Viewer).is_err());
        assert!(db.people(&admin).unwrap().users.iter().all(|u| u.id != admin.id));
        assert!(db.lookup_user(&admin.username).unwrap().is_none());

        db.remove_project_member(shared.id, None, Some(team.id)).unwrap();
        assert_eq!(db.role_in(&chi, &shared).unwrap(), None);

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
