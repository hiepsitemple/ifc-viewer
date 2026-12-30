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
    /// Có licence Pro (mua riêng, hoặc công ty gán): không giới hạn dự án.
    #[serde(default)]
    pub premium: bool,
    /// Công ty của tài khoản (None: người dùng cá nhân).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company: Option<String>,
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
    /// Có giá trị khi đang xem qua link chia sẻ chỉ đọc (không có tài khoản).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share: Option<ShareScope>,
    /// Công ty của người dùng (và có là quản trị công ty không).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company: Option<CompanyRef>,
}

/// Công ty của người đang đăng nhập.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyRef {
    pub id: i64,
    pub name: String,
    /// Quản trị công ty: mời / gỡ người, gán licence, tạo nhóm.
    #[serde(default)]
    pub admin: bool,
}

/// `GET` (admin hệ thống) → [`CompanyList`], `POST` [`NewCompany`] → [`CompanyInfo`].
pub const API_ADMIN_COMPANIES: &str = "/api/admin/companies";
/// `GET {id}` → [`CompanyDetail`] (quản trị công ty hoặc admin hệ thống).
/// `POST {id}/members` [`AddCompanyMember`], `PATCH|DELETE {id}/members/{user}` [`SetCompanyMember`],
/// `POST {id}/teams` [`NewTeam`].
pub const API_COMPANIES: &str = "/api/companies";
/// `GET ?username=` → [`PersonRef`]: tìm đúng một tài khoản theo tên đăng nhập (để mời người
/// công ty khác vào dự án mà không lộ danh sách người dùng).
pub const API_PEOPLE_LOOKUP: &str = "/api/people/lookup";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyInfo {
    pub id: i64,
    pub name: String,
    /// Số licence Pro đã mua.
    pub licenses: u32,
    /// Số licence đã gán.
    pub used: u32,
    /// Số người trong công ty.
    pub members: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CompanyList {
    pub companies: Vec<CompanyInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewCompany {
    pub name: String,
    pub licenses: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateCompany {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub licenses: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyMember {
    pub user_id: i64,
    pub username: String,
    pub display_name: String,
    /// Được gán licence Pro.
    pub pro: bool,
    pub admin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompanyDetail {
    pub company: CompanyInfo,
    pub members: Vec<CompanyMember>,
    pub teams: Vec<TeamRef>,
}

/// Thêm người vào công ty: có `password` thì tạo tài khoản mới, không thì đưa một tài khoản
/// đã có (chưa thuộc công ty nào) vào công ty.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AddCompanyMember {
    pub username: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub pro: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SetCompanyMember {
    #[serde(default)]
    pub pro: Option<bool>,
    #[serde(default)]
    pub admin: Option<bool>,
}

/// Phạm vi của một link chia sẻ: một dự án, chỉ đọc, có hạn dùng.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShareScope {
    pub project: i64,
    pub project_name: String,
    /// Hết hạn (giây Unix).
    pub expires: i64,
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
    /// Gói Free: dự án ngoài 5 dự án tham gia sớm nhất, chỉ xem và tải xuống (`role` đã hạ về Xem).
    #[serde(default)]
    pub limited: bool,
    /// Được tải file IFC xuống máy.
    #[serde(default = "yes")]
    pub download: bool,
}

fn yes() -> bool {
    true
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
    /// Được tải file IFC xuống máy.
    #[serde(default = "yes")]
    pub download: bool,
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
    /// Cho tải file xuống (None: giữ như cũ; người mới: có).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download: Option<bool>,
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

// ---- Dashboard công ty: ảnh công trường, ảnh view lớn, link dashboard ----
//
// `GET|PUT /api/projects/{id}/dashboard` [`ProjectDashboard`] (đọc: thành viên; sửa: Quản lý).
// `GET /api/projects/{id}/photos` → [`PhotoList`]; `POST /api/projects/{id}/photos?name=&w=&h=`
// (thân: JPEG) → [`PhotoInfo`]; `PUT /api/projects/{id}/photos/{photo}/thumb` (JPEG nhỏ);
// `GET /api/projects/{id}/photos/{photo}[?thumb=1]`; `DELETE /api/projects/{id}/photos/{photo}`.
// `GET|PUT /api/projects/{id}/view-images/{key}`: ảnh lớn của view (JPEG, khoá = `SavedView.big`).
// `GET|POST /api/companies/{id}/dashboards` [`DashboardLinks`] / [`NewDashboardLink`],
// `DELETE /api/companies/{id}/dashboards/{token}` (quản trị công ty).
// Không cần đăng nhập, chỉ cần mã link: `GET /api/dashboard/{token}` → [`DashboardFeed`],
// `GET /api/dashboard/{token}/projects/{id}/views/{item}`, `.../photos/{photo}[?thumb=1]`.
// Trang hiển thị: `/dashboard#<token>`.

pub const API_DASHBOARD: &str = "/api/dashboard";
/// Đường dẫn trang dashboard (mã link đặt sau dấu `#`, không gửi lên server).
pub const DASHBOARD_PAGE: &str = "/dashboard";

/// Cài đặt dashboard của một dự án.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProjectDashboard {
    /// Vị trí công trường để lấy thời tiết: tên thành phố ("Reims") hoặc toạ độ "49.25, 4.03".
    #[serde(default)]
    pub location: String,
    /// Ghi chú hiện ở khung Ghi chú của dashboard.
    #[serde(default)]
    pub note: String,
    /// Hiện dự án này trên dashboard của công ty.
    #[serde(default)]
    pub show: bool,
}

/// Một ảnh công trường của dự án.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PhotoInfo {
    pub id: i64,
    pub name: String,
    /// Giờ tải lên (giây Unix).
    pub added: i64,
    /// Người tải lên (trống với admin hệ thống / người đã xoá).
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PhotoList {
    pub photos: Vec<PhotoInfo>,
}

/// Link dashboard của công ty (mở trên màn hình công ty, không cần đăng nhập).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DashboardLink {
    pub token: String,
    pub label: String,
    pub created: i64,
    #[serde(default)]
    pub by: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DashboardLinks {
    pub links: Vec<DashboardLink>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewDashboardLink {
    pub label: String,
}

/// Dữ liệu trang dashboard: các dự án công ty cho hiện, theo thứ tự tên.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DashboardFeed {
    pub company: String,
    pub projects: Vec<DashboardProject>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DashboardProject {
    pub id: i64,
    pub name: String,
    pub location: String,
    pub note: String,
    pub views: Vec<DashboardView>,
    /// Id ảnh công trường, mới nhất trước.
    pub photos: Vec<i64>,
}

/// Một view đã lưu trên dashboard. `big`: có ảnh lớn (tải ở `.../views/{id}`); không có thì
/// dùng ảnh nhỏ `thumb` (JPEG base64) lưu kèm view.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DashboardView {
    pub id: i64,
    pub name: String,
    pub big: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb: Option<String>,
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
    /// Quyền của người đang xem trên từng thư mục thấy được (`0` = thư mục gốc). Trống:
    /// dùng quyền trong dự án (server cũ).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub roles: std::collections::BTreeMap<u64, Role>,
}

// ---------------------------------------------------------------------------
// Quyền theo thư mục (Directory)
// ---------------------------------------------------------------------------

/// Thư mục gốc của dự án trong quyền theo thư mục.
pub const ROOT_FOLDER: u64 = 0;

/// Quyền đặt riêng cho một thư mục (thư mục con kế thừa nếu không đặt riêng).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FolderRole {
    /// Không thấy thư mục và file bên trong.
    None,
    Viewer,
    Editor,
}

impl FolderRole {
    pub fn as_str(self) -> &'static str {
        match self {
            FolderRole::None => "none",
            FolderRole::Viewer => "viewer",
            FolderRole::Editor => "editor",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "none" => Some(FolderRole::None),
            "viewer" => Some(FolderRole::Viewer),
            "editor" => Some(FolderRole::Editor),
            _ => None,
        }
    }
}

/// Một quyền thư mục cho một người (`user_id`) hoặc một nhóm (`team_id`).
/// Gửi `role: null` để bỏ (kế thừa lại thư mục cha).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderGrant {
    pub folder: u64,
    #[serde(default)]
    pub user_id: Option<i64>,
    #[serde(default)]
    pub team_id: Option<i64>,
    pub role: Option<FolderRole>,
}

/// `GET /api/projects/{id}/access`: mọi quyền thư mục của dự án (chỉ Quản lý dự án).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FolderGrants {
    pub grants: Vec<FolderGrant>,
}


// ---------------------------------------------------------------------------
// Trạng thái lắp dựng (công trường)
// ---------------------------------------------------------------------------

/// Giai đoạn của một cấu kiện trên công trường.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// Đã chế tạo.
    Fab,
    /// Đã giao tới công trường.
    Del,
    /// Đã lắp.
    Ere,
}

impl Stage {
    pub const ALL: [Stage; 3] = [Stage::Fab, Stage::Del, Stage::Ere];

    pub fn label(self) -> &'static str {
        match self {
            Stage::Fab => "Đã chế tạo",
            Stage::Del => "Đã giao",
            Stage::Ere => "Đã lắp",
        }
    }
}

/// Trạng thái của một cấu kiện (theo GlobalId): ngày đạt từng giai đoạn, dạng `YYYY-MM-DD`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ErectionMark {
    pub gid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fab: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub del: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ere: Option<String>,
    /// Người cập nhật gần nhất.
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub updated: i64,
}

impl ErectionMark {
    pub fn date(&self, s: Stage) -> Option<&str> {
        match s {
            Stage::Fab => self.fab.as_deref(),
            Stage::Del => self.del.as_deref(),
            Stage::Ere => self.ere.as_deref(),
        }
    }

    pub fn date_mut(&mut self, s: Stage) -> &mut Option<String> {
        match s {
            Stage::Fab => &mut self.fab,
            Stage::Del => &mut self.del,
            Stage::Ere => &mut self.ere,
        }
    }

    /// Giai đoạn cao nhất đã đạt tới ngày `on` (None: mọi ngày).
    pub fn stage_on(&self, on: Option<&str>) -> Option<Stage> {
        Stage::ALL.into_iter().rev().find(|&s| self.date(s).is_some_and(|d| on.is_none_or(|on| d <= on)))
    }
}

/// `GET /api/projects/{id}/erection`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ErectionList {
    pub items: Vec<ErectionMark>,
}

/// `POST /api/projects/{id}/erection`: đặt ngày cho một giai đoạn của nhiều cấu kiện.
/// - `stage` + `date`: đặt ngày giai đoạn đó; giai đoạn trước còn trống thì lấy cùng ngày.
/// - `stage`, không `date`: bỏ giai đoạn đó và các giai đoạn sau.
/// - không `stage`: xoá hẳn trạng thái.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetErection {
    pub gids: Vec<String>,
    #[serde(default)]
    pub stage: Option<Stage>,
    #[serde(default)]
    pub date: Option<String>,
}

/// Áp một thay đổi [`SetErection`] lên trạng thái `m` (dùng chung cho server và bản offline).
pub fn apply_erection(m: &mut ErectionMark, stage: Option<Stage>, date: Option<&str>) {
    match (stage, date) {
        (None, _) => {
            m.fab = None;
            m.del = None;
            m.ere = None;
        }
        (Some(s), Some(d)) => {
            *m.date_mut(s) = Some(d.to_owned());
            for earlier in Stage::ALL.into_iter().filter(|&e| e < s) {
                let slot = m.date_mut(earlier);
                // Giai đoạn trước không thể muộn hơn giai đoạn sau.
                if slot.as_deref().is_none_or(|x| x > d) {
                    *slot = Some(d.to_owned());
                }
            }
            for later in Stage::ALL.into_iter().filter(|&e| e > s) {
                let slot = m.date_mut(later);
                if slot.as_deref().is_some_and(|x| x < d) {
                    *slot = Some(d.to_owned());
                }
            }
        }
        (Some(s), None) => {
            for later in Stage::ALL.into_iter().filter(|&e| e >= s) {
                *m.date_mut(later) = None;
            }
        }
    }
}

/// Ngày hợp lệ dạng `YYYY-MM-DD`.
pub fn valid_date(d: &str) -> bool {
    let b = d.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |r: std::ops::Range<usize>| d[r].parse::<u32>().ok();
    matches!((num(0..4), num(5..7), num(8..10)), (Some(y), Some(m), Some(dd)) if (1900..=2200).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&dd))
}

// ---------------------------------------------------------------------------
// Link chia sẻ chỉ đọc
// ---------------------------------------------------------------------------

/// Tham số trên địa chỉ trang để mở link chia sẻ: `/?share=<token>`.
pub const SHARE_QUERY: &str = "share";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShareLink {
    pub token: String,
    pub label: String,
    pub created: i64,
    pub expires: i64,
    /// Người tạo.
    pub by: String,
}

/// `GET /api/projects/{id}/shares` (người Quản lý).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShareList {
    pub links: Vec<ShareLink>,
}

/// `POST /api/projects/{id}/shares`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewShare {
    #[serde(default)]
    pub label: String,
    /// Số ngày dùng được (1–365).
    pub days: u32,
}

// ---------------------------------------------------------------------------
// Token API cho script (chỉ đọc)
// ---------------------------------------------------------------------------

pub const API_TOKENS: &str = "/api/auth/tokens";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApiToken {
    pub id: i64,
    pub name: String,
    pub created: i64,
    #[serde(default)]
    pub last_used: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApiTokenList {
    pub tokens: Vec<ApiToken>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewApiToken {
    pub name: String,
}

/// Token chỉ hiện một lần, lúc tạo.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatedApiToken {
    pub id: i64,
    pub token: String,
}

// ---------------------------------------------------------------------------
// Bảng thuộc tính / khối lượng của file (trình duyệt tính rồi gửi lên, script đọc)
// ---------------------------------------------------------------------------

/// `PUT /api/projects/{id}/data/{path}` (nén gzip) và `GET …?format=json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DataTable {
    /// Đường dẫn file IFC trong dự án.
    pub file: String,
    /// Kích thước và thời điểm sửa của file IFC lúc tính bảng (để biết bảng còn đúng không).
    pub size: u64,
    #[serde(default)]
    pub modified: Option<u64>,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
}

/// Một bảng đã có trên server.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DataEntry {
    pub file: String,
    pub size: u64,
    #[serde(default)]
    pub modified: Option<u64>,
    pub rows: u64,
    pub uploaded: i64,
    /// File IFC đã đổi (hoặc bị xoá) sau khi tính bảng.
    pub stale: bool,
}

/// `GET /api/projects/{id}/data`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DataIndex {
    pub tables: Vec<DataEntry>,
}

#[cfg(test)]
mod erection_tests {
    use super::*;

    #[test]
    fn later_stage_fills_earlier_and_clear_removes_later() {
        let mut m = ErectionMark::default();
        apply_erection(&mut m, Some(Stage::Ere), Some("2027-01-10"));
        assert_eq!((m.fab.as_deref(), m.del.as_deref(), m.ere.as_deref()), (Some("2027-01-10"), Some("2027-01-10"), Some("2027-01-10")));
        apply_erection(&mut m, Some(Stage::Fab), Some("2027-01-02"));
        assert_eq!(m.fab.as_deref(), Some("2027-01-02"));
        assert_eq!(m.stage_on(Some("2027-01-05")), Some(Stage::Fab));
        assert_eq!(m.stage_on(Some("2027-01-01")), None);
        assert_eq!(m.stage_on(None), Some(Stage::Ere));
        apply_erection(&mut m, Some(Stage::Del), None);
        assert_eq!((m.del.as_deref(), m.ere.as_deref()), (None, None));
        assert_eq!(m.stage_on(None), Some(Stage::Fab));
        apply_erection(&mut m, None, None);
        assert_eq!(m.stage_on(None), None);
        assert!(valid_date("2027-02-28") && !valid_date("2027-2-28") && !valid_date("abcd-ef-gh"));
    }
}
