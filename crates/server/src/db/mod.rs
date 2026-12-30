//! Dữ liệu tài khoản: SQLite một file (`<data>/.ifc-viewer/app.db`).
//!
//! Theo nhóm: `users` (người dùng, phiên), `companies` (nhóm, công ty), `projects` (dự án,
//! quyền), `shared` (ghi chú / view, lắp dựng, link chia sẻ, token API), `migrate` (nâng cấp
//! dữ liệu theo số phiên bản). Mọi truy vấn đều ngắn,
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

mod companies;
mod dashboard;
mod migrate;
mod projects;
mod shared;
mod users;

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
-- Ảnh công trường của dự án (file JPEG trong .ifc-viewer/photos/<dự án>/).
CREATE TABLE IF NOT EXISTS project_photos (
    id         INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    added      INTEGER NOT NULL,
    added_by   INTEGER REFERENCES users(id) ON DELETE SET NULL,
    width      INTEGER NOT NULL DEFAULT 0,
    height     INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS project_photos_project ON project_photos(project_id);
-- Link dashboard của công ty (mở trên màn hình, không cần đăng nhập, thu hồi được).
CREATE TABLE IF NOT EXISTS dashboard_links (
    token      TEXT PRIMARY KEY,
    company_id INTEGER NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    label      TEXT NOT NULL,
    created    INTEGER NOT NULL,
    created_by INTEGER REFERENCES users(id) ON DELETE SET NULL
);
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
/// Độ dài (ký tự hex) của mã link dashboard.
pub const DASHBOARD_TOKEN_LEN: usize = 40;

fn is_hex(t: &str, len: usize) -> bool {
    t.len() == len && t.bytes().all(|b| b.is_ascii_hexdigit())
}

fn sha256_hex(t: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(t.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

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

/// Tên người viết để hiện cho người khác: admin hệ thống không hiện tên.
const AUTHOR_NAME: &str = "CASE WHEN u.is_admin = 1 THEN '' ELSE COALESCE(u.display_name, '?') END";

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn, Some(path))
    }

    pub fn open_in_memory() -> anyhow::Result<Self> {
        Self::init(Connection::open_in_memory()?, None)
    }

    /// `backup`: file dữ liệu (sao lưu trước khi nâng cấp); `None` cho cơ sở dữ liệu trong RAM.
    fn init(conn: Connection, backup: Option<&Path>) -> anyhow::Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // WAL: đọc không chặn ghi; an toàn khi mất điện giữa chừng.
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        conn.execute_batch(SCHEMA)?;
        migrate::run(&conn, backup)?;
        Ok(Self { conn: Mutex::new(conn), free_limit: DEFAULT_FREE_PROJECTS.into() })
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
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
        // Bản sao lưu trước khi nâng cấp: đúng dữ liệu cũ, phiên bản 2.
        let backups: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("app.db.bak-v2-")).collect();
        assert_eq!(backups.len(), 1, "phải có đúng một bản sao lưu");
        let b = Connection::open(backups[0].path()).unwrap();
        assert_eq!(b.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
        assert_eq!(b.query_row("SELECT COUNT(*) FROM users", [], |r| r.get::<_, i64>(0)).unwrap(), 3);
        drop(b);
        // Mở lại: đã ở phiên bản mới nhất, không sao lưu thêm.
        let db = Db::open(&path).unwrap();
        drop(db);
        let n = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".bak-")).count();
        assert_eq!(n, 1);
        // Dữ liệu của bản server mới hơn: không mở (tránh ghi hỏng).
        Connection::open(&path).unwrap().pragma_update(None, "user_version", 99).unwrap();
        assert!(Db::open(&path).is_err());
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
