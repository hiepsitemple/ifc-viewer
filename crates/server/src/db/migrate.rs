//! Nâng cấp dữ liệu theo số phiên bản (`PRAGMA user_version`).
//!
//! Mỗi bước nâng từ phiên bản `n - 1` lên `n` và chạy trong một transaction: lỗi giữa chừng thì
//! dữ liệu giữ nguyên ở phiên bản cũ. Trước khi nâng cấp một file đã có dữ liệu, server chép một
//! bản sao lưu cạnh nó (`app.db.bak-v<cũ>-<giờ>`). Thêm thay đổi mới: viết hàm `vN`, thêm vào
//! `STEPS`, tăng `DB_VERSION`. Không sửa bước đã phát hành.

use super::*;

/// Phiên bản dữ liệu (PRAGMA user_version).
/// 1: dự án nhóm không còn mở cho cả nhóm; chỉ thành viên dự án mới thấy.
/// 2: gói Premium, email, khách hàng Stripe; người tạo dự án (tính hạn mức gói miễn phí).
/// 3: công ty và licence Pro; mỗi nhóm cũ thành một công ty; quyền tải xuống, ngày tham gia dự án.
/// 4: cài đặt dashboard của dự án (vị trí công trường, ghi chú, hiện trên dashboard).
pub const DB_VERSION: i64 = 4;


/// Các bước nâng cấp, theo thứ tự: (phiên bản sau bước, hàm).
const STEPS: &[(i64, fn(&Connection) -> rusqlite::Result<()>)] = &[(1, v1), (2, v2), (3, v3), (4, v4)];

/// Nâng dữ liệu lên `DB_VERSION`; luôn dọn dấu vết admin hệ thống.
pub(super) fn run(conn: &Connection, backup: Option<&Path>) -> anyhow::Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > DB_VERSION {
        anyhow::bail!("dữ liệu ở phiên bản {version}, mới hơn bản server này ({DB_VERSION}): hãy cài bản server mới hơn");
    }
    if version < DB_VERSION {
        if let Some(path) = backup.filter(|_| has_data(conn)) {
            let dest = backup_path(path, version);
            conn.execute("VACUUM INTO ?1", [dest.to_string_lossy()])?;
            tracing::info!("đã sao lưu dữ liệu trước khi nâng cấp: {}", dest.display());
        }
    }
    for &(to, step) in STEPS.iter().filter(|(to, _)| *to > version) {
        let tx = conn.unchecked_transaction()?;
        step(&tx)?;
        tx.pragma_update(None, "user_version", to)?;
        tx.commit()?;
        if version > 0 || has_data(conn) {
            tracing::info!("dữ liệu đã nâng lên phiên bản {to}");
        }
    }
    scrub_system_admins(conn)?;
    Ok(())
}

fn has_data(conn: &Connection) -> bool {
    conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get::<_, i64>(0)).map_or(false, |n| n > 0)
}

fn backup_path(path: &Path, version: i64) -> std::path::PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "app.db".into());
    path.with_file_name(format!("{name}.bak-v{version}-{}", now()))
}

fn has_column(conn: &Connection, table: &str, col: &str) -> rusqlite::Result<bool> {
    conn.query_row(&format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1"), [col], |r| r.get::<_, i64>(0)).map(|n| n > 0)
}

/// 1: trước đây mọi thành viên nhóm đều vào được dự án của nhóm: giữ nguyên quyền đó bằng cách
/// ghi họ thành thành viên dự án.
fn v1(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO project_members (project_id, user_id, role)
         SELECT p.id, m.user_id, m.role FROM projects p JOIN team_members m ON m.team_id = p.owner_team",
        [],
    )?;
    Ok(())
}

/// 2: gói Premium, email, khách hàng Stripe; người tạo dự án (tính hạn mức gói miễn phí).
/// Kiểm tra cột trước khi thêm: dữ liệu cũ có thể đã có cột mà chưa ghi số phiên bản.
fn v2(conn: &Connection) -> rusqlite::Result<()> {
    if !has_column(conn, "users", "premium")? {
        conn.execute_batch(
            "ALTER TABLE users ADD COLUMN premium INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE users ADD COLUMN email TEXT;
             ALTER TABLE users ADD COLUMN stripe_customer TEXT;",
        )?;
    }
    if !has_column(conn, "projects", "created_by")? {
        conn.execute_batch(
            "ALTER TABLE projects ADD COLUMN created_by INTEGER REFERENCES users(id) ON DELETE SET NULL;
             UPDATE projects SET created_by = COALESCE(owner_user,
                (SELECT MIN(user_id) FROM project_members m WHERE m.project_id = projects.id AND m.role = 'manager'));",
        )?;
    }
    Ok(())
}

/// 3: công ty và licence Pro.
fn v3(conn: &Connection) -> rusqlite::Result<()> {
    if has_column(conn, "users", "company_id")? {
        return Ok(());
    }
    migrate_companies(conn)
}

/// 4: cài đặt dashboard của dự án.
fn v4(conn: &Connection) -> rusqlite::Result<()> {
    if !has_column(conn, "projects", "dash_location")? {
        conn.execute_batch(
            "ALTER TABLE projects ADD COLUMN dash_location TEXT NOT NULL DEFAULT '';
             ALTER TABLE projects ADD COLUMN dash_note TEXT NOT NULL DEFAULT '';
             ALTER TABLE projects ADD COLUMN dash_show INTEGER NOT NULL DEFAULT 0;",
        )?;
    }
    Ok(())
}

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
pub(super) fn scrub_system_admins(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "DELETE FROM project_members WHERE user_id IN (SELECT id FROM users WHERE is_admin = 1);
         DELETE FROM team_members WHERE user_id IN (SELECT id FROM users WHERE is_admin = 1);
         DELETE FROM folder_access WHERE user_id IN (SELECT id FROM users WHERE is_admin = 1);
         UPDATE users SET company_id = NULL, company_admin = 0, pro = 0 WHERE is_admin = 1 AND company_id IS NOT NULL;
         UPDATE project_layouts SET updated_by = NULL WHERE updated_by IN (SELECT id FROM users WHERE is_admin = 1);
         UPDATE erection SET updated_by = NULL WHERE updated_by IN (SELECT id FROM users WHERE is_admin = 1);
         UPDATE share_links SET created_by = NULL WHERE created_by IN (SELECT id FROM users WHERE is_admin = 1);
         UPDATE project_photos SET added_by = NULL WHERE added_by IN (SELECT id FROM users WHERE is_admin = 1);
         UPDATE dashboard_links SET created_by = NULL WHERE created_by IN (SELECT id FROM users WHERE is_admin = 1);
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
