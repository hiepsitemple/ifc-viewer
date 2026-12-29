//! Người dùng và phiên đăng nhập.

use super::*;

impl Db {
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
                super::migrate::scrub_system_admins(&conn)?;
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
}
