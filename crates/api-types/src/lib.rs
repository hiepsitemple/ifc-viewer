//! DTO dùng chung giữa `server` (NAS) và `viewer-engine` (client).
//!
//! Giữ crate này thật nhỏ (chỉ `serde`) để client WASM không kéo thêm phụ thuộc.

use serde::{Deserialize, Serialize};

/// Tiền tố của mọi API.
pub const API_PREFIX: &str = "/api";
/// `GET` → [`ServerInfo`].
pub const API_INFO: &str = "/api/info";
/// `GET` → [`FileList`]; `GET /api/files/{path}` → nội dung file;
/// `PUT /api/files/{path}` → upload (body = nội dung file thô).
pub const API_FILES: &str = "/api/files";
/// Header chứa token khi server bật xác thực (`Authorization: Bearer <token>`).
pub const AUTH_HEADER: &str = "authorization";

/// Thông tin server, client đọc khi khởi động để biết có được upload không.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    /// Server có cho phép upload không.
    pub upload_enabled: bool,
    /// Server có yêu cầu token cho `/api/*` không.
    pub auth_required: bool,
    /// Dung lượng upload tối đa (byte).
    pub max_upload_bytes: u64,
    /// Server bật tài khoản: phải đăng nhập, file được quản lý theo dự án.
    #[serde(default)]
    pub accounts: bool,
    /// Ai cũng tự tạo được tài khoản miễn phí ([`API_SIGNUP`]).
    #[serde(default)]
    pub signup: bool,
}

/// Một file `.ifc` trong thư mục dữ liệu của NAS.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileEntry {
    /// Đường dẫn tương đối, phân cách bằng `/` (ví dụ `DuAn-A/KienTruc.ifc`).
    pub path: String,
    /// Tên file.
    pub name: String,
    /// Kích thước (byte).
    pub size: u64,
    /// Thời điểm sửa đổi, giây kể từ Unix epoch.
    pub modified: Option<u64>,
}

/// Kết quả `GET /api/files`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileList {
    pub files: Vec<FileEntry>,
}

/// Một bản cũ của file, giữ lại khi file bị import đè hoặc khôi phục.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileVersion {
    /// Mã bản (chỉ gồm chữ số và `-`).
    pub id: String,
    /// Kích thước (byte).
    pub size: u64,
    /// Lúc bản này bị thay, giây kể từ Unix epoch.
    pub saved: u64,
}

/// Kết quả `GET …/versions?path=…` (mới nhất trước).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VersionList {
    pub versions: Vec<FileVersion>,
}

/// Bản cũ của file: `GET /api/versions?path=a/b.ifc` → [`VersionList`];
/// `GET /api/versions/{id}?path=…` → nội dung; `POST /api/versions/{id}/restore?path=…`.
/// Khi bật tài khoản: `/api/projects/{id}/versions…` (cùng dạng).
pub const API_VERSIONS: &str = "/api/versions";

/// Kết quả `PUT /api/files/{path}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadResult {
    pub file: FileEntry,
}

/// Thân lỗi JSON của mọi API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}

// ---------------------------------------------------------------------------
// Tài khoản, dự án, nhóm (khi server bật tài khoản)
// ---------------------------------------------------------------------------

/// `POST` [`LoginRequest`] → [`LoginResponse`].
pub const API_LOGIN: &str = "/api/auth/login";
/// `POST` → huỷ phiên hiện tại.
pub const API_LOGOUT: &str = "/api/auth/logout";
/// `GET` → [`Me`].
pub const API_ME: &str = "/api/auth/me";
/// `POST` [`ChangePassword`].
pub const API_PASSWORD: &str = "/api/auth/password";
/// POST: đăng xuất mọi phiên khác của tài khoản (giữ phiên đang dùng).
pub const API_LOGOUT_OTHERS: &str = "/api/auth/logout-others";
/// `GET` → [`ProjectList`]; `POST` [`NewProject`] → [`ProjectInfo`];
/// `DELETE /api/projects/{id}`; `GET /api/projects/{id}/files` → [`FileList`];
/// `GET|PUT|DELETE /api/projects/{id}/files/{path}`;
/// thành viên: `GET|PUT /api/projects/{id}/members` ([`ProjectMembers`] / [`SetProjectMember`]),
/// `DELETE /api/projects/{id}/members?user=..|team=..` (cần quyền Quản lý dự án).
pub const API_PROJECTS: &str = "/api/projects";
/// Quản trị (chỉ admin): `GET|POST /api/admin/users`, `PATCH /api/admin/users/{id}`,
/// `GET|POST /api/admin/teams`, `DELETE /api/admin/teams/{id}`,
/// `PUT|DELETE /api/admin/teams/{id}/members/{user_id}`.
pub const API_ADMIN_USERS: &str = "/api/admin/users";
pub const API_ADMIN_TEAMS: &str = "/api/admin/teams";
/// `PUT|DELETE /api/teams/{id}/members/{user}`: thành viên nhóm tự quản lý nhóm
/// (Sửa: thêm người mới với quyền Xem / Sửa; Quản lý: mọi thay đổi).
pub const API_TEAMS: &str = "/api/teams";
/// Danh sách người / nhóm (tên) để thêm vào dự án.
pub const API_PEOPLE: &str = "/api/people";
/// Tên cookie phiên đăng nhập.
pub const SESSION_COOKIE: &str = "ifc_session";
/// Id dùng cho thư mục dữ liệu gốc khi server không bật tài khoản.
pub const COMMON_PROJECT: i64 = 0;

/// Quyền trong một dự án hoặc nhóm (tăng dần).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Xem, tải file.
    Viewer,
    /// Thêm / xoá file.
    Editor,
    /// Quản lý thành viên, xoá dự án.
    Manager,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Viewer, Role::Editor, Role::Manager];

    pub fn label(self) -> &'static str {
        match self {
            Role::Viewer => "Xem",
            Role::Editor => "Sửa",
            Role::Manager => "Quản lý",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Editor => "editor",
            Role::Manager => "manager",
        }
    }

    pub fn parse(s: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|r| r.as_str() == s)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserInfo {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub is_admin: bool,
    #[serde(default)]
    pub disabled: bool,
    /// Gói Premium: không giới hạn số dự án.
    #[serde(default)]
    pub premium: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TeamMember {
    pub user_id: i64,
    pub username: String,
    pub display_name: String,
    pub role: Role,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TeamInfo {
    pub id: i64,
    pub name: String,
    /// Quyền của người đang đăng nhập trong nhóm (None nếu không là thành viên, ví dụ admin xem).
    #[serde(default)]
    pub my_role: Option<Role>,
    #[serde(default)]
    pub members: Vec<TeamMember>,
}

/// Người đang đăng nhập và các nhóm của họ.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Me {
    pub user: UserInfo,
    pub teams: Vec<TeamInfo>,
    /// Gói đang dùng và hạn mức dự án.
    #[serde(default)]
    pub plan: PlanInfo,
}

/// Gói của tài khoản.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanInfo {
    pub premium: bool,
    /// Số dự án tối đa người này được tạo (server + trong máy). None = không giới hạn.
    pub max_projects: Option<u32>,
    /// Số dự án người này đã tạo trên server.
    pub used_projects: u32,
    /// Server đã cấu hình thanh toán online để nâng cấp Premium.
    pub upgrade_available: bool,
}

/// `POST` [`SignupRequest`] → [`LoginResponse`] (tự tạo tài khoản miễn phí).
pub const API_SIGNUP: &str = "/api/auth/signup";
/// `POST` → [`UpgradeLink`]: trang thanh toán để nâng cấp Premium.
pub const API_UPGRADE: &str = "/api/billing/upgrade";
/// `POST`: Stripe gọi khi thanh toán xong / huỷ gói (không cần đăng nhập, kiểm tra chữ ký).
pub const API_STRIPE_WEBHOOK: &str = "/api/billing/stripe-webhook";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignupRequest {
    pub username: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub email: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpgradeLink {
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginResponse {
    /// Mã phiên: gửi lại bằng `Authorization: Bearer <token>` (server cũng đặt cookie).
    pub token: String,
    pub me: Me,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateMe {
    /// Tên hiển thị mới (1–64 ký tự).
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangePassword {
    pub old_password: String,
    pub new_password: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectKind {
    /// Thư mục dữ liệu có sẵn, mọi tài khoản dùng chung.
    Common,
    Personal,
    Team,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectInfo {
    pub id: i64,
    pub name: String,
    pub kind: ProjectKind,
    /// Tên chủ sở hữu (người hoặc nhóm).
    pub owner: String,
    #[serde(default)]
    pub team_id: Option<i64>,
    /// Quyền của người đang đăng nhập.
    pub role: Role,
    /// Thời điểm cập nhật ảnh đại diện (lấy từ một view), None khi chưa có ảnh.
    #[serde(default)]
    pub image_updated: Option<i64>,
}

/// Thành viên của một dự án: một người hoặc cả một nhóm (đúng một trong hai id).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectMember {
    #[serde(default)]
    pub user_id: Option<i64>,
    #[serde(default)]
    pub team_id: Option<i64>,
    /// Tên hiển thị (người) hoặc tên nhóm.
    pub name: String,
    pub role: Role,
    /// Chủ dự án cá nhân: luôn là Quản lý, không bỏ được.
    #[serde(default)]
    pub fixed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectMembers {
    pub members: Vec<ProjectMember>,
}

/// Thêm / đổi quyền thành viên dự án (đúng một trong `user_id`, `team_id`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetProjectMember {
    #[serde(default)]
    pub user_id: Option<i64>,
    #[serde(default)]
    pub team_id: Option<i64>,
    pub role: Role,
}

/// Người / nhóm để chọn khi thêm thành viên dự án.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersonRef {
    pub id: i64,
    pub username: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TeamRef {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct People {
    pub users: Vec<PersonRef>,
    pub teams: Vec<TeamRef>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectList {
    pub projects: Vec<ProjectInfo>,
}

/// Đổi tên dự án (`PATCH /api/projects/{id}`): người Quản lý dự án.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenameProject {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewProject {
    pub name: String,
    /// Dự án của nhóm (người tạo phải là Quản lý của nhóm); None = dự án cá nhân.
    #[serde(default)]
    pub team_id: Option<i64>,
    /// Số dự án người tạo đang có trong máy (bản desktop): tính chung vào hạn mức gói miễn phí.
    #[serde(default)]
    pub local_projects: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewUser {
    pub username: String,
    pub display_name: String,
    pub password: String,
    #[serde(default)]
    pub is_admin: bool,
}

/// Sửa tài khoản (admin). Trường None = giữ nguyên.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateUser {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub is_admin: Option<bool>,
    #[serde(default)]
    pub disabled: Option<bool>,
    #[serde(default)]
    pub premium: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserList {
    pub users: Vec<UserInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewTeam {
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TeamList {
    pub teams: Vec<TeamInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetMember {
    pub role: Role,
}

/// Mã hoá một đường dẫn tương đối để đặt vào URL (`/` được giữ nguyên).
pub fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_keeps_slashes_and_escapes_unicode() {
        assert_eq!(encode_path("Dự án/a b.ifc"), "D%E1%BB%B1%20%C3%A1n/a%20b.ifc");
        assert_eq!(encode_path("x/y.ifc"), "x/y.ifc");
    }
}

// ---- Dữ liệu dùng chung trong dự án: ghi chú, view đã lưu, cây thư mục Directory ----
//
// `GET|POST /api/projects/{id}/items`, `PUT|DELETE /api/projects/{id}/items/{item}`,
// `POST /api/projects/{id}/items/{item}/reply`, `GET|PUT /api/projects/{id}/layout`.

/// Loại mục dùng chung.
pub const ITEM_NOTE: &str = "note";
pub const ITEM_VIEW: &str = "view";

/// Một ghi chú hoặc một view đã lưu của dự án. `scope` là khoá tập file đang mở khi tạo
/// (ghi chú / view chỉ hiện khi mở đúng tập file đó). `data` do viewer định nghĩa.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SharedItem {
    pub id: i64,
    pub kind: String,
    pub scope: String,
    pub data: serde_json::Value,
    pub author_id: i64,
    /// Tên hiển thị của người tạo.
    pub author: String,
    pub created: i64,
    pub updated: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SharedItems {
    pub items: Vec<SharedItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewSharedItem {
    pub kind: String,
    pub scope: String,
    pub data: serde_json::Value,
}

/// Sửa mục. Người tạo và người Sửa trở lên: thay cả `data`. Người khác (ghi chú): chỉ
/// đổi được trường `status`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateSharedItem {
    pub data: serde_json::Value,
}

/// Trả lời một ghi chú (mọi thành viên dự án).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteReplyRequest {
    pub text: String,
}

/// Một câu trả lời, nằm trong `data.replies` của ghi chú.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NoteReply {
    pub author: String,
    pub time: i64,
    pub text: String,
}

/// Cây thư mục Directory dùng chung của dự án (None khi chưa ai lưu).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectLayout {
    pub data: Option<serde_json::Value>,
    pub updated: i64,
    #[serde(default)]
    pub updated_by: Option<String>,
}
