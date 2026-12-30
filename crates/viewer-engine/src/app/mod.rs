//! Ứng dụng viewer: vòng đời, viewport 3D và thao tác.

use crate::i18n::tr;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use eframe::egui_wgpu;
use egui::{Pos2, Rect, Sense, Vec2};
use glam::{Vec2 as GVec2, Vec3};

use crate::camera::OrbitCamera;
use crate::directory::{DirAction, Directory, Folder, ModelFile};
use crate::export::{ExportChoice, ExportDialog, Scope};
use crate::gizmo::{self, Handle};
use crate::gpu::{Globals, GpuScene};
use crate::io::{Action, Io, IoEvent, ServerSettings};
use crate::loader::{self, LoadJob};
use crate::plugin::{PluginCtx, ViewerPlugin};
use crate::scene::Scene;
use crate::section::{Axis, SectionMode, MAX_PLANES};
use crate::views::{self, SavedView, ViewAction, ViewStore};

mod commands;
mod io_events;
mod notes_bcf;
mod saved_views;
mod session;
mod viewport;

use viewport::make_globals;

const SETTINGS_KEY: &str = "ifc-viewer/server";
const VIEWS_KEY: &str = "ifc-viewer/views";
const EXPORT_KEY: &str = "ifc-viewer/export";
/// Thư mục Directory của bản cũ (trước khi có cây thư mục theo dự án).
const FOLDERS_KEY: &str = "ifc-viewer/folders";
const LAYOUTS_KEY: &str = "ifc-viewer/layouts";
/// File mở từ ổ đĩa đã chép vào kho trong máy (bản desktop): mở lại ở lần chạy sau.
const LOCAL_FILES_KEY: &str = "ifc-viewer/local-files";

/// Một file trong máy (đã chép vào kho) đang có trong tab Directory.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct LocalFileState {
    stored: String,
    name: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    folder: Option<u64>,
    #[serde(default)]
    color: Option<[u8; 3]>,
    #[serde(default)]
    transparency: Option<u8>,
    #[serde(default)]
    visible: bool,
    /// Đang nạp trong cảnh lúc đóng app (mở lại thì nạp luôn).
    #[serde(default)]
    loaded: bool,
}
const TYPE_ALPHA_KEY: &str = "ifc-viewer/type-transparency";
const TYPE_COLORS_KEY: &str = "ifc-viewer/type-colors";
const NOTES_KEY: &str = "ifc-viewer/notes";
const PREFS_KEY: &str = "ifc-viewer/prefs";
const SESSIONS_KEY: &str = "ifc-viewer/project-sessions";
const RECENT_KEY: &str = "ifc-viewer/recent-projects";

/// Phiên xem gần nhất của một dự án: file đã nạp (khoá NAS) và góc camera.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ProjectSession {
    pub files: Vec<String>,
    pub camera: Option<crate::views::CameraState>,
    /// Màu / độ trong suốt riêng của cấu kiện và khoá file (`tên#cỡ`, theo thứ tự nạp) lúc ghi:
    /// áp lại khi đủ các file đó (thứ tự nạp lại có thể khác: đổi chỉ số theo từng file).
    #[serde(default)]
    pub paint: Option<(String, crate::views::ViewPaint)>,
    /// File đã nạp nhưng đang tắt (con mắt), khoá `tên#cỡ`.
    #[serde(default)]
    pub off_files: Vec<String>,
}

/// Trạng thái font tiếng Nhật.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum JpFont {
    Missing,
    Loading,
    Ready,
}

impl ViewerApp {
    /// Nạp font tiếng Nhật nếu chưa có: desktop lấy bản đóng gói, web tải về từ server.
    pub(crate) fn ensure_japanese_font(&mut self, ctx: &egui::Context) {
        match self.jp_font {
            JpFont::Ready => {}
            JpFont::Missing => {
                if let Some(bytes) = crate::theme::JP_FONT {
                    crate::theme::add_japanese(ctx, egui::FontData::from_static(bytes));
                    self.jp_font = JpFont::Ready;
                    return;
                }
                self.jp_font = JpFont::Loading;
                let slot = self.jp_font_bytes.clone();
                let ctx = ctx.clone();
                ehttp::fetch(ehttp::Request::get(crate::theme::JP_FONT_URL), move |r| {
                    match r {
                        Ok(r) if r.ok => *slot.lock().unwrap() = Some(r.bytes),
                        Ok(r) => log::warn!("không tải được font tiếng Nhật: HTTP {}", r.status),
                        Err(e) => log::warn!("không tải được font tiếng Nhật: {e}"),
                    }
                    ctx.request_repaint();
                });
            }
            JpFont::Loading => {
                let bytes = self.jp_font_bytes.lock().unwrap().take();
                if let Some(bytes) = bytes {
                    crate::theme::add_japanese(ctx, egui::FontData::from_owned(bytes));
                    self.jp_font = JpFont::Ready;
                }
            }
        }
    }
}
const HIGHLIGHT: [f32; 4] = [1.0, 0.55, 0.1, 1.0];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LeftTab {
    Tree,
    Filters,
    Server,
    Directory,
    Views,
    Notes,
    Export,
    /// Công trường: trạng thái lắp dựng, 4D.
    Site,
    /// Ảnh công trường của dự án.
    Photos,
}

/// File chờ nạp. `add`: thêm vào cảnh đang xem (false: mở mới, thay cảnh cũ).
pub(crate) struct PendingLoad {
    pub name: String,
    /// Nội dung file IFC, hoặc hình dựng sẵn khi `cached` có giá trị.
    pub bytes: Arc<Vec<u8>>,
    pub remote: Option<String>,
    pub add: bool,
    /// Thư mục trong tab Directory để đặt file vào.
    pub folder: Option<u64>,
    /// `bytes` là hình dựng sẵn trên server của file IFC dung lượng này.
    pub cached: Option<usize>,
    /// Server chắc chắn chưa có hình dựng sẵn (vừa hỏi thì 404): khỏi hỏi lại trước khi gửi.
    pub geo_missing: bool,
}

/// Chuyển góc nhìn mượt (ViewCube).
#[derive(Clone, Copy)]
pub(crate) struct ViewAnim {
    from: (f32, f32),
    to: (f32, f32),
    start: f64,
}

/// Trạng thái kết nối NAS.
#[derive(Default)]
pub struct ServerState {
    /// Đang đổi tên dự án: (id, tên đang gõ, dự án chỉ trong máy).
    pub rename_project: Option<(i64, String, bool)>,
    pub settings: ServerSettings,
    pub info: Option<api_types::ServerInfo>,
    pub files: Vec<api_types::FileEntry>,
    pub status: String,
    pub busy: bool,
    pub upload_dir: String,
    pub overwrite: bool,
    /// Người đang đăng nhập (khi server bật tài khoản).
    pub me: Option<api_types::Me>,
    pub projects: Vec<api_types::ProjectInfo>,
    /// Ảnh đại diện dự án đã tải: id → (phiên bản, ảnh; None khi đang tải hoặc lỗi).
    pub project_images: std::collections::HashMap<i64, (i64, Option<egui::TextureHandle>)>,
    /// Ô nhập của khung đăng nhập.
    pub login_user: String,
    pub login_password: String,
    pub login_error: String,
    /// Đã đóng khung đăng nhập bằng "Để sau".
    pub login_dismissed: bool,
    /// Đã biết trạng thái đăng nhập (sau `GET /api/auth/me`).
    pub me_checked: bool,
    /// File cần mở ngay khi biết dự án (link `?file=`).
    pub pending_open: Option<String>,
    /// Link chia sẻ một view (`?view=` id trên server): mở view đó khi dự án đã tải xong.
    pub pending_share_view: Option<i64>,
    pub new_project: String,
    pub new_project_team: Option<i64>,
    pub confirm_delete: Option<ConfirmDelete>,
    pub admin: crate::admin::AdminState,
    /// Cửa sổ công ty (quản trị công ty / admin hệ thống).
    pub company: crate::company::CompanyState,
    /// Quyền trên từng thư mục của dự án đang mở (server gửi kèm cây thư mục).
    pub folder_roles: std::collections::BTreeMap<u64, api_types::Role>,
    /// Cửa sổ thành viên dự án (Quản lý dự án).
    pub members: crate::members::MembersState,
    pub teams: crate::members::TeamsState,
    /// Cửa sổ đổi mật khẩu đang mở.
    /// Đã xử lý "mở lại dự án lần trước" cho lần đăng nhập này.
    pub auto_opened: bool,
    /// Địa chỉ trang có `?project=` (bản web): đăng nhập xong mở thẳng dự án đó.
    pub url_project: bool,
    /// Đã có trả lời của `GET /api/info` (thành công hay lỗi).
    pub info_checked: bool,
    /// Đã chọn dự án và đang ở khung xem 3D (ngược lại: trang danh sách dự án).
    pub in_project: bool,
    pub project_filter: String,
    pub show_new_project: bool,
    /// Không tới được server: dùng tài khoản, danh sách dự án và file đã lưu trong máy.
    pub offline: bool,
    /// Đang ở trang tạo tài khoản (thay vì đăng nhập).
    pub signup_mode: bool,
    pub signup_name: String,
    pub signup_email: String,
    pub signup_password2: String,
    /// Dự án mới chỉ lưu trong máy (bản desktop).
    pub new_project_local: bool,
    /// Dự án trong máy đang mở (bản desktop).
    pub local_project: Option<crate::store::LocalProject>,
}

/// Thao tác xoá đang chờ xác nhận.
#[derive(Clone, PartialEq, Eq)]
pub enum ConfirmDelete {
    /// File trên NAS (đường dẫn trong dự án) và mục tương ứng trong tab Directory.
    File(String, Option<u64>),
    Project(i64, String),
}

impl ServerState {
    /// Quyền trong dự án đang chọn (None khi không bật tài khoản).
    pub fn role(&self) -> Option<api_types::Role> {
        if !self.settings.accounts {
            return None;
        }
        self.projects.iter().find(|p| p.id == self.settings.project).map(|p| p.role)
    }

    pub fn project_name(&self) -> String {
        if let Some(p) = &self.local_project {
            return p.name.clone();
        }
        self.projects.iter().find(|p| p.id == self.settings.project).map(|p| p.name.clone()).unwrap_or_default()
    }

    /// Được thêm / xoá file: không bật tài khoản, hoặc có quyền Sửa trong dự án.
    pub fn can_edit(&self) -> bool {
        !self.settings.accounts || self.role().is_some_and(|r| r >= api_types::Role::Editor)
    }

    /// Đang mở một dự án trên server (không phải dự án trong máy, không phải khách) và được
    /// tải file lên: điều kiện giống nút Import trong tab Project.
    pub fn can_upload_to_project(&self) -> bool {
        self.settings.accounts
            && self.in_project
            && self.local_project.is_none()
            && !self.is_guest()
            && (self.offline || self.info.as_ref().is_some_and(|i| i.upload_enabled))
            && (self.can_edit() || self.folder_roles.values().any(|r| *r >= api_types::Role::Editor))
    }

    pub fn is_admin(&self) -> bool {
        self.me.as_ref().is_some_and(|m| m.user.is_admin)
    }

    /// Đang xem qua link chia sẻ chỉ đọc (không có tài khoản).
    pub fn is_guest(&self) -> bool {
        self.me.as_ref().is_some_and(|m| m.share.is_some())
    }
}

pub struct ViewerApp {
    pub(crate) gpu: Option<GpuScene>,
    pub(crate) backend: String,
    pub(crate) scene: Option<Scene>,
    pub(crate) camera: OrbitCamera,
    pub(crate) section: SectionMode,
    pub(crate) loading: Option<LoadJob>,
    pub(crate) io: Io,
    io_rx: Receiver<IoEvent>,
    pub(crate) server: ServerState,
    pub(crate) plugins: Vec<Box<dyn ViewerPlugin>>,
    pub(crate) left_tab: LeftTab,
    pub(crate) show_left: bool,
    pub(crate) show_right: bool,
    pub(crate) messages: Vec<(String, bool)>,
    /// Phần tử cần mở rộng/cuộn tới trong cây (khi chọn từ viewport).
    pub(crate) reveal: Option<ifc_core::ElementIndex>,
    /// Các file đang xem cùng lúc (tab Directory).
    pub(crate) dir: Directory,
    /// File chờ nạp (nạp lần lượt từng file).
    pub(crate) load_queue: std::collections::VecDeque<PendingLoad>,
    /// File đang nạp.
    loading_meta: Option<PendingLoad>,
    /// Kho dữ liệu trong máy (bản desktop; bản web: rỗng).
    pub(crate) store: crate::store::Store,
    pub(crate) egui_ctx: egui::Context,
    /// File NAS chờ tải về kho (dự án ghim offline), tải lần lượt từng file.
    cache_queue: std::collections::VecDeque<String>,
    cache_busy: bool,
    /// Số file đang tải từ server (nhiều file tải song song, `server.busy` chỉ là một cờ).
    pub(crate) downloads: usize,
    /// Thao tác từ tab Directory, thực hiện ở đầu khung hình sau (cần GPU).
    pub(crate) dir_actions: Vec<DirAction>,
    /// Màu tuỳ chỉnh theo loại IFC (lưu lại giữa các lần mở).
    pub(crate) type_colors: std::collections::BTreeMap<String, [u8; 3]>,
    pending_fit: bool,
    /// Phiên xem đã nhớ theo dự án (khoá: máy chủ | người dùng | id dự án).
    sessions: std::collections::BTreeMap<String, ProjectSession>,
    /// Lần mở gần nhất của từng dự án (giây Unix), theo `server|người dùng|id` (dự án trong máy:
    /// id âm), để xếp dự án mở gần nhất lên đầu.
    pub(crate) recent_projects: std::collections::BTreeMap<String, i64>,
    /// Đang mở lại phiên trước: chờ danh sách file, rồi chờ nạp xong để đặt camera.
    restoring: Option<(ProjectSession, bool)>,
    pub(crate) last_viewport: Rect,
    /// Hộp thoại xuất Excel.
    pub(crate) export: ExportDialog,
    /// View đã lưu (theo file) và trạng thái dải view.
    pub(crate) views: ViewStore,
    /// Thao tác trên dải view, xử lý ở khung hình kế tiếp (trước khi vẽ).
    view_action: Option<ViewAction>,
    /// View của dự án đang chờ nạp đủ file của nó: (khoá view, uid).
    pending_view: Option<(String, u64)>,
    /// Ảnh lưu kèm view đang đọc từ GPU về (theo uid của view).
    view_captures: Vec<(u64, crate::gpu::Capture)>,
    /// Ảnh lớn của view (cho dashboard công ty) đang đọc từ GPU.
    view_big_captures: Vec<(u64, crate::gpu::Capture)>,
    /// Texture của ảnh lưu kèm view (uid → (độ dài chuỗi ảnh, texture)), cho view bộ file khác.
    view_images: std::collections::HashMap<u64, (usize, egui::TextureHandle)>,
    /// Đang đổi tên một view của bộ file khác: (uid, tên đang gõ, đã giành focus).
    view_grid: views::GridState,
    /// Ảnh dự án đang đọc từ GPU: (dự án, ảnh).
    project_capture: Option<(i64, crate::gpu::Capture)>,
    /// Tay nắm mặt cắt đang được kéo.
    gizmo_drag: Option<Handle>,
    /// Mặt cắt đang được chọn (bấm vào nét viền hoặc tay nắm): khi đó tô nền bên trong.
    section_selected: bool,
    /// Công cụ kéo ✂: bấm lên bề mặt để đặt mặt cắt.
    pub(crate) cut_tool: bool,
    /// Cao độ lưới trục đang hiện (`None`: mặc định một cao độ gần ±0.000 nhất).
    pub(crate) grid_levels: Option<std::collections::BTreeSet<i64>>,
    /// File BCF vừa chọn để nhập (hộp thoại chạy ở luồng khác / bất đồng bộ).
    pub(crate) bcf_incoming: Arc<std::sync::Mutex<Option<(String, Vec<u8>)>>>,
    /// Ảnh người dùng chọn làm ảnh dự án: (dự án, nội dung file).
    pub(crate) image_incoming: Arc<std::sync::Mutex<Option<(i64, Vec<u8>)>>>,
    /// Yêu cầu mở mục "Mặt cắt" ở bảng phải (một lần).
    pub(crate) open_section_panel: bool,
    /// Đối tượng dưới chuột khi mở menu chuột phải.
    context: Option<ContextTarget>,
    /// Bộ nhớ đệm bề mặt dưới chuột khi dùng công cụ kéo cắt: (vị trí, kết quả, ma trận camera).
    cut_hover: Option<(Pos2, Option<crate::picking::Hit>, glam::Mat4)>,
    /// Công cụ đo và các phép đo.
    pub(crate) measure: crate::measure::Measure,
    /// Ghi chú gắn vào cấu kiện, hộp thoại ghi chú, vùng nhãn ở khung hình trước, nhãn đang kéo.
    pub(crate) notes: crate::notes::NoteStore,
    pub(crate) note_editor: crate::notes::NoteEditor,
    note_hits: crate::notes::NoteHits,
    pub(crate) note_drag: Option<u64>,
    /// Ghi chú / view / cây thư mục dùng chung với dự án trên server.
    pub(crate) shared: crate::shared::SharedSync,
    /// So sánh hai phiên bản đang mở.
    pub(crate) compare: Option<crate::compare::Compare>,
    /// Cửa sổ lịch sử phiên bản đang mở.
    pub(crate) history: Option<crate::history::History>,
    /// Cửa sổ quyền truy cập thư mục (Quản lý dự án).
    pub(crate) folder_access: crate::folder_access::FolderAccessState,
    /// Đang tải bản cũ để so sánh: (tên bản cũ trong Directory, file hiện tại).
    pub(crate) pending_compare: Option<(String, u64)>,
    pub(crate) account: crate::account::AccountState,
    pub(crate) quantity: crate::quantity::QuantityState,
    pub(crate) clash: crate::clash::ClashState,
    pub(crate) prefs: crate::account::Prefs,
    /// Font tiếng Nhật: chưa có / đang tải (web) / đã nạp.
    pub(crate) jp_font: JpFont,
    pub(crate) jp_font_bytes: std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>,
    /// Ô trả lời ghi chú đang gõ: (id ghi chú, nội dung).
    pub(crate) reply_draft: (u64, String),
    /// Điểm bắt đầu quét chọn vùng (kéo chuột trái).
    box_select: Option<Pos2>,
    /// Cây thư mục Directory của từng dự án (khoá: "p<id>" hoặc "local").
    layouts: std::collections::BTreeMap<String, crate::directory::Layout>,
    /// Khoá của cây thư mục đang dùng ("" = chưa gắn với dự án nào).
    layout_key: String,
    /// Độ trong suốt theo loại IFC (nhớ giữa các lần mở).
    pub(crate) type_transparency: std::collections::BTreeMap<String, u8>,
    /// Bộ lọc theo thuộc tính.
    pub(crate) prop_filter: crate::filter::PropFilter,
    pub(crate) list_filter: crate::elemlist::ListFilter,
    pub(crate) color_by: crate::colorby::ColorBy,
    /// Công trường: trạng thái lắp dựng, 4D, bảng dữ liệu, link chia sẻ, token API.
    /// Đã thấy thao tác cảm ứng: giao diện nút to hơn.
    pub(crate) touch_ui: bool,
    touch_styled: bool,
    touch_checked: bool,
    /// Màn hình hẹp (điện thoại) lúc mở app.
    pub(crate) narrow_screen: bool,
    pub(crate) site: crate::site::SiteState,
    pub(crate) photos: crate::photos::PhotoState,
    /// X-ray: mọi phần tử trong suốt (trừ phần tử đang chọn); độ đục khi trong suốt.
    pub(crate) view_anim: Option<ViewAnim>,
}

#[derive(Clone, Copy)]
struct ContextTarget {
    element: Option<ifc_core::ElementIndex>,
    point: Vec3,
    normal: Vec3,
    /// true: bấm phải trúng bề mặt (có điểm và pháp tuyến thật để cắt).
    picked: bool,
}

/// Lệnh chọn từ menu chuột phải.
enum Cmd {
    Isolate(ifc_core::ElementIndex),
    Hide(ifc_core::ElementIndex),
    Fit(ifc_core::ElementIndex),
    BoxAround(ifc_core::ElementIndex),
    Section(SectionMode),
    ExportSelection,
    ShowAll,
    FitAll,
    SectionOff,
    SaveView,
    ColorSelection(Option<[u8; 3]>),
    AlphaSelection(Option<u8>),
    ColorElement(ifc_core::ElementIndex, Option<[u8; 3]>),
    AlphaElement(ifc_core::ElementIndex, Option<u8>),
    ClearColors,
    ClearGhost,
    /// Thao tác trên mọi phần tử đang chọn (chọn nhiều).
    IsolateSelection,
    HideSelection,
    FitSelection,
    GhostSelection,
    AddNote(ifc_core::ElementIndex, Vec3),
    /// Ghi chú cho mọi phần tử đang chọn; phần tử vừa bấm chỉ vào điểm bấm.
    AddNoteSelection(ifc_core::ElementIndex, Vec3),
    /// Trạng thái lắp dựng cho các phần tử (None: bỏ trạng thái).
    Erection(Vec<ifc_core::ElementIndex>, Option<api_types::Stage>),
}

impl ViewerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (tx, io_rx) = channel();
        let io = Io::new(tx, cc.egui_ctx.clone());
        let (gpu, backend) = match cc.wgpu_render_state.as_ref() {
            Some(rs) => (Some(GpuScene::new(rs)), format!("{:?}", rs.adapter.get_info().backend)),
            None => (None, tr("không có GPU").into()),
        };
        let settings: ServerSettings =
            cc.storage.and_then(|s| eframe::get_value(s, SETTINGS_KEY)).unwrap_or_default();
        let views: ViewStore = cc
            .storage
            .and_then(|s| eframe::get_value(s, VIEWS_KEY))
            .unwrap_or_default();
        let folders: Vec<Folder> = cc.storage.and_then(|s| eframe::get_value(s, FOLDERS_KEY)).unwrap_or_default();
        let type_colors = cc.storage.and_then(|s| eframe::get_value(s, TYPE_COLORS_KEY)).unwrap_or_default();
        let type_transparency = cc.storage.and_then(|s| eframe::get_value(s, TYPE_ALPHA_KEY)).unwrap_or_default();
        let layouts = cc.storage.and_then(|s| eframe::get_value(s, LAYOUTS_KEY)).unwrap_or_default();
        let notes: crate::notes::NoteStore = cc.storage.and_then(|s| eframe::get_value(s, NOTES_KEY)).unwrap_or_default();
        let prefs: crate::account::Prefs = cc.storage.and_then(|s| eframe::get_value(s, PREFS_KEY)).unwrap_or_default();
        crate::i18n::set_lang(prefs.lang);
        let stage_colors = prefs.stage_colors;
        #[cfg(target_arch = "wasm32")]
        web_drag::install();
        let export_choice: ExportChoice = cc.storage.and_then(|s| eframe::get_value(s, EXPORT_KEY)).unwrap_or_default();

        crate::theme::apply(&cc.egui_ctx);

        let mut app = Self {
            gpu,
            backend,
            scene: None,
            camera: OrbitCamera::default(),
            section: SectionMode::Off,
            loading: None,
            io,
            io_rx,
            server: ServerState { settings, ..Default::default() },
            plugins: Vec::new(),
            left_tab: LeftTab::Tree,
            show_left: true,
            show_right: true,
            messages: Vec::new(),
            reveal: None,
            dir: Directory::with_folders(folders),
            load_queue: Default::default(),
            loading_meta: None,
            store: crate::store::Store::open(),
            egui_ctx: cc.egui_ctx.clone(),
            cache_queue: Default::default(),
            cache_busy: false,
            downloads: 0,
            dir_actions: Vec::new(),
            type_colors,
            pending_fit: false,
            sessions: cc.storage.and_then(|s| eframe::get_value(s, SESSIONS_KEY)).unwrap_or_default(),
            recent_projects: cc.storage.and_then(|s| eframe::get_value(s, RECENT_KEY)).unwrap_or_default(),
            restoring: None,
            last_viewport: Rect::NOTHING,
            export: ExportDialog::new(export_choice),
            views,
            view_action: None,
            pending_view: None,
            view_captures: Vec::new(),
            view_big_captures: Vec::new(),
            view_images: Default::default(),
            view_grid: views::GridState::default(),
            project_capture: None,
            gizmo_drag: None,
            section_selected: false,
            cut_tool: false,
            grid_levels: None,
            bcf_incoming: Default::default(),
            image_incoming: Default::default(),
            open_section_panel: false,
            context: None,
            cut_hover: None,
            measure: Default::default(),
            notes,
            note_editor: Default::default(),
            note_hits: Default::default(),
            note_drag: None,
            shared: Default::default(),
            compare: None,
            history: None,
            folder_access: Default::default(),
            pending_compare: None,
            account: Default::default(),
            quantity: Default::default(),
            clash: Default::default(),
            prefs,
            jp_font: JpFont::Missing,
            jp_font_bytes: Default::default(),
            reply_draft: (0, String::new()),
            box_select: None,
            layouts,
            layout_key: String::new(),
            type_transparency,
            prop_filter: Default::default(),
            list_filter: Default::default(),
            color_by: Default::default(),
            site: crate::site::SiteState::with_colors(stage_colors),
            photos: Default::default(),
            touch_ui: false,
            touch_styled: false,
            touch_checked: false,
            narrow_screen: false,
            view_anim: None,
        };

        // Bản web do server NAS phục vụ: tự kết nối, và mở file trong `?file=` nếu có.
        #[cfg(target_arch = "wasm32")]
        {
            // `?token=` cho phép chia sẻ link mở thẳng file khi server bật IFC_AUTH_TOKEN.
            if let Some(token) = query_param("token") {
                app.server.settings.token = token;
            }
            // Link xem chỉ đọc `?share=`: dùng token của link thay cho đăng nhập.
            if let Some(token) = query_param(api_types::SHARE_QUERY) {
                app.server.settings.token = token;
            }
            if let Some(p) = query_param("project").and_then(|p| p.parse().ok()) {
                app.server.settings.project = p;
                // Link / F5 trong một dự án: đăng nhập xong mở lại đúng dự án đó.
                app.server.url_project = true;
            }
            // Mở file sau khi biết server có bật tài khoản không (để chọn đúng đường dẫn).
            app.server.pending_open = query_param("file");
            app.server.pending_share_view = query_param("view").and_then(|v| v.parse().ok());
            app.connect_server();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Server của nhà cung cấp dịch vụ (không cho đổi trong app).
            app.server.settings.base_url = crate::io::default_base_url();
            // Hiện trang đăng nhập (hoặc vào thẳng danh sách dự án nếu phiên còn hạn; không tới được
            // server thì vào chế độ offline nếu đã đăng nhập trước đó).
            app.connect_server();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = std::env::args().nth(1) {
            match std::fs::read(&path) {
                Ok(bytes) => {
                    let name = std::path::Path::new(&path)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or(path);
                    app.open_bytes(name, bytes, None, false, None, &cc.egui_ctx);
                }
                Err(e) => app.notify(trf!("Không đọc được {path}: {e}"; path = path, e = e), true),
            }
        }
        app
    }

    /// Đăng ký thêm plugin.
    pub fn with_plugin(mut self, plugin: Box<dyn ViewerPlugin>) -> Self {
        self.plugins.push(plugin);
        self
    }

    pub(crate) fn notify(&mut self, msg: impl Into<String>, error: bool) {
        let msg = msg.into();
        if error {
            log::warn!("{msg}");
        }
        self.messages.push((msg, error));
        if self.messages.len() > 5 {
            self.messages.remove(0);
        }
    }

    pub(crate) fn connect_server(&mut self) {
        self.server.busy = true;
        self.server.status = tr("Đang kết nối…").into();
        self.server.me_checked = false;
        self.io.fetch_info(&self.server.settings);
    }

    /// Tải lại danh sách file của dự án đang chọn.
    pub(crate) fn refresh_files(&mut self) {
        if self.server.offline {
            self.files_from_store();
            return;
        }
        self.server.busy = true;
        self.server.files.clear();
        self.io.fetch_list(&self.server.settings);
    }

    pub(crate) fn select_project(&mut self, id: i64) {
        if self.server.settings.project != id {
            self.server.settings.project = id;
            self.server.upload_dir.clear();
        }
        self.switch_layout(format!("p{id}"));
        self.refresh_files();
    }

    /// Đổi cây thư mục Directory theo dự án (lưu cây đang dùng lại).
    pub(crate) fn switch_layout(&mut self, key: String) {
        if key == self.layout_key {
            return;
        }
        if self.layout_key.is_empty() && !self.layouts.contains_key(&key) {
            // Lần đầu: dự án nhận cây thư mục đang có (thư mục của bản cũ).
            self.layout_key = key;
            return;
        }
        if !self.layout_key.is_empty() {
            let cur = self.dir.layout();
            self.layouts.insert(self.layout_key.clone(), cur);
        }
        let next = self.layouts.get(&key).cloned().unwrap_or_default();
        self.layout_key = key;
        self.apply_layout(next);
    }

    /// Dùng cây thư mục `l` cho dự án đang mở (và nhớ nó).
    pub(crate) fn apply_layout(&mut self, l: crate::directory::Layout) {
        if !self.layout_key.is_empty() {
            self.layouts.insert(self.layout_key.clone(), l.clone());
        }
        self.dir.set_layout(l);
        for id in self.dir.files.iter().map(|f| f.id).collect::<Vec<_>>() {
            self.dir.apply_meta(id);
        }
        self.dir_actions.push(DirAction::VisibilityChanged);
        self.dir_actions.push(DirAction::ColorsChanged);
    }

    fn open_pending(&mut self) {
        if let Some(file) = self.server.pending_open.take() {
            let key = crate::io::remote_key(&self.server.settings, &file);
            self.open_remote(&key, false, None);
        }
    }

    pub(crate) fn logged_out(&mut self) {
        if self.server.local_project.is_some() {
            self.save_local_project();
            self.server.local_project = None;
        }
        // Không để mô hình của người vừa đăng xuất lại cho người đăng nhập sau.
        if self.server.me.is_some() && !self.dir.files.is_empty() {
            let all = self.dir.files.iter().map(|f| f.id).collect();
            self.dir_actions.push(DirAction::Delete(all));
        }
        self.server.me = None;
        self.server.auto_opened = false;
        self.account = Default::default();
        self.server.projects.clear();
        self.server.files.clear();
        self.server.admin = Default::default();
        self.server.login_dismissed = false;
        self.server.in_project = false;
        #[cfg(not(target_arch = "wasm32"))]
        self.server.settings.token.clear();
    }

    /// Đưa file vào hàng đợi nạp. `add`: thêm vào cảnh đang xem; ngược lại mở mới.
    pub(crate) fn open_bytes(
        &mut self,
        name: String,
        bytes: Vec<u8>,
        remote: Option<String>,
        add: bool,
        folder: Option<u64>,
        ctx: &egui::Context,
    ) {
        self.enqueue(PendingLoad { name, bytes: Arc::new(bytes), remote, add, folder, cached: None, geo_missing: false }, ctx);
    }

    pub(crate) fn enqueue(&mut self, p: PendingLoad, ctx: &egui::Context) {
        if !p.add {
            self.load_queue.clear();
        }
        self.load_queue.push_back(p);
        self.pump_queue(ctx);
    }

    /// Bắt đầu nạp file kế tiếp nếu đang rảnh.
    fn pump_queue(&mut self, ctx: &egui::Context) {
        if self.loading.is_some() {
            return;
        }
        if let Some(next) = self.load_queue.pop_front() {
            self.loading = Some(match next.cached {
                Some(size) => loader::spawn_cached(next.name.clone(), next.bytes.to_vec(), size, ctx.clone()),
                None => loader::spawn(next.name.clone(), next.bytes.clone(), ctx.clone()),
            });
            self.loading_meta = Some(next);
        }
    }

    pub(crate) fn start_upload(&mut self, path: String, bytes: Vec<u8>, folder: Option<u64>) {
        self.server.busy = true;
        self.server.status = trf!("Đang tải lên {path} ({:.1} MB)…", bytes.len() as f64 / 1e6; path = path);
        self.io.upload(&self.server.settings, &path, bytes, self.server.overwrite, Some(folder));
    }

    fn handle_loading(&mut self, frame: &eframe::Frame, ctx: &egui::Context) {
        let Some(job) = &mut self.loading else { return };
        let Some(result) = job.poll() else { return };
        self.loading = None;
        let meta = self.loading_meta.take();
        match result {
            Ok(l) => {
                let tris = l.geometry.triangle_count();
                let fails = l.geometry.failures.len();
                let add = meta.as_ref().is_some_and(|m| m.add) && self.scene.is_some();
                if !add {
                    // Mở mới: bỏ cảnh; file của dự án quay về trạng thái chưa nạp.
                    self.dir.reset_for_new_scene();
                    self.scene = None;
                    self.camera = OrbitCamera::default();
                    self.section = SectionMode::Off;
                }
                let first = self.scene.is_none();
                let remote = meta.as_ref().and_then(|m| m.remote.clone());
                // File NAS vừa dựng hình (không phải nạp từ hình dựng sẵn): giữ phần thân để gửi lên.
                let geo_body = (!l.from_cache && self.may_share_geometry(remote.as_deref()))
                    .then(|| ifc_core::cache::encode_body(&l.model, &l.geometry));
                let scene = self.scene.get_or_insert_with(|| Scene::empty(String::new()));
                let part = scene.append(l.model, l.geometry);
                let wanted_folder = meta.as_ref().and_then(|m| m.folder).filter(|fo| self.dir.folders.iter().any(|x| x.id == *fo));
                if let Some(f) = self.dir.unloaded_match(remote.as_deref(), &l.name, l.size).and_then(|id| self.dir.file_mut(id)) {
                    // Nạp lại file đã unload: gắn vào mục cũ (giữ tên, thư mục, màu).
                    f.part = Some(part);
                    f.triangles = tris;
                    // Mục có thể do danh sách file của server tạo sẵn (ngoài cùng) khi file vừa
                    // tải lên còn đang chờ nạp: đặt vào thư mục người dùng đã thả / chọn.
                    if let Some(fo) = wanted_folder {
                        f.folder = Some(fo);
                    }
                } else {
                    let id = self.dir.new_id();
                    let folder = meta.as_ref().and_then(|m| m.folder).filter(|fo| self.dir.folders.iter().any(|x| x.id == *fo));
                    // File trong máy: chép vào kho (không phụ thuộc file gốc), khỏi giữ trong RAM.
                    // Chỉ lưu khi đang trong một dự án trong máy (không đăng nhập: không lưu gì).
                    let stored = if remote.is_none() && self.server.local_project.is_some() { self.store.put_local(&l.name, &l.bytes) } else { None };
                    self.dir.files.push(ModelFile {
                        id,
                        name: l.name.clone(),
                        label: None,
                        size: l.size,
                        bytes: if remote.is_none() && stored.is_none() { Some(l.bytes.clone()) } else { None },
                        stored,
                        remote: remote.clone(),
                        part: Some(part),
                        visible: true,
                        folder,
                        triangles: tris,
                        color: None,
                        transparency: None,
                    });
                    self.dir.apply_meta(id);
                }
                if let (Some(body), Some(key)) = (geo_body, remote.as_deref()) {
                    self.share_geometry(key, l.size, body, meta.as_ref().is_some_and(|m| m.geo_missing));
                }
                self.after_files_changed(frame);
                if first {
                    for p in &mut self.plugins {
                        if let Some(scene) = &self.scene {
                            p.on_model_loaded(scene);
                        }
                    }
                    self.pending_fit = true;
                }
                let verb = if add { tr("Đã thêm") } else { tr("Đã mở") };
                let mut msg = trf!("{verb} {} trong {:.1} s: {} tam giác", l.name, l.seconds, tris; verb = verb);
                if l.from_cache {
                    msg.push_str(&tr(" (hình dựng sẵn trên server)"));
                }
                if fails > 0 {
                    msg.push_str(&trf!(", {fails} phần tử không dựng được hình"; fails = fails));
                }
                self.notify(msg, false);
            }
            Err(e) => {
                let name = meta.map(|m| m.name).unwrap_or_default();
                self.notify(trf!("Không mở được {name}: {e}"; name = name, e = crate::i18n::tr_dyn(&e)), true);
            }
        }
        self.pump_queue(ctx);
    }

    /// Sau khi thêm/gỡ/bật/tắt file: cập nhật tên cảnh, phần bị ẩn, đẩy lại geometry lên GPU.
    fn after_files_changed(&mut self, frame: &eframe::Frame) {
        // Thêm / gỡ file làm đổi chỉ số phần tử: kết thúc so sánh đang mở.
        if self.compare.is_some() {
            self.stop_compare();
        }
        let Some(scene) = &mut self.scene else { return };
        scene.name = self.dir.title();
        scene.hidden_ranges = self.dir.hidden_ranges();
        scene.range_colors = self.dir.color_ranges();
        scene.range_transparency = self.dir.transparency_ranges();
        scene.type_colors = self.type_colors.clone();
        scene.type_transparency = self.type_transparency.clone();
        scene.touch();
        self.measure.reset_geometry();
        if let (Some(gpu), Some(rs)) = (&mut self.gpu, frame.wgpu_render_state()) {
            gpu.upload(rs, &scene.geometry, scene.model.elements.len());
            // Ảnh thu nhỏ cũ không còn đúng với tập file mới.
            for list in self.views.by_file.values_mut() {
                for v in list {
                    if let Some(id) = v.thumb.take() {
                        GpuScene::free_thumbnail(rs, id);
                    }
                    v.thumb_failed = false;
                }
            }
        }
    }

    /// Gỡ geometry của một file khỏi cảnh (đã bỏ khỏi `dir` trước đó).
    fn remove_geometry(&mut self, part: &ifc_core::merge::Part, frame: &eframe::Frame) {
        if self.dir.loaded().next().is_none() {
            self.scene = None;
            self.section = SectionMode::Off;
            if let (Some(gpu), Some(rs)) = (&mut self.gpu, frame.wgpu_render_state()) {
                gpu.upload(rs, &ifc_core::ModelGeometry::default(), 0);
            }
        } else if let Some(scene) = &mut self.scene {
            scene.remove_part(part);
            self.after_files_changed(frame);
        }
    }

    /// Thực hiện các thao tác từ tab Directory.
    fn handle_dir_actions(&mut self, frame: &eframe::Frame, ctx: &egui::Context) {
        for action in std::mem::take(&mut self.dir_actions) {
            match action {
                DirAction::VisibilityChanged => {
                    if let Some(scene) = &mut self.scene {
                        scene.hidden_ranges = self.dir.hidden_ranges();
                        scene.touch();
                    }
                }
                DirAction::ShowElements(ids) => {
                    if let Some(scene) = &mut self.scene {
                        for id in ids {
                            if let Some(p) = self.dir.file(id).and_then(|f| f.part.as_ref()) {
                                scene.show_range(&p.elements);
                            }
                        }
                    }
                }
                DirAction::ColorsChanged => {
                    if let Some(scene) = &mut self.scene {
                        scene.range_colors = self.dir.color_ranges();
                        scene.range_transparency = self.dir.transparency_ranges();
                        scene.touch();
                    }
                }
                // Trong dự án trên server: file thêm vào được tải lên dự án (như Import).
                DirAction::AddFiles(folder) if self.server.can_upload_to_project() => self.io.pick_ifc(crate::io::Pick::Upload(folder)),
                DirAction::AddFiles(folder) => self.io.pick_ifc(crate::io::Pick::Add(folder)),
                DirAction::Select(ids) => {
                    let ids: Vec<u64> = ids.into_iter().filter(|id| self.dir.file(*id).is_some_and(|f| f.part.is_some())).collect();
                    let ranges = ids.iter().filter_map(|id| self.dir.file(*id)?.part.as_ref().map(|p| p.elements.clone())).collect();
                    self.dir.selected_files = ids;
                    if let Some(scene) = &mut self.scene {
                        scene.select_ranges(ranges);
                    }
                }
                DirAction::Compare(old, new) => self.start_compare(old, new),
                DirAction::RenameProject(id, name, local) => self.server.rename_project = Some((id, name, local)),
                DirAction::Access(folder, name) => self.open_folder_access(folder, name),
                DirAction::NoRight => self.notify(tr("Không có quyền Sửa trong thư mục này"), true),
                DirAction::SaveAs(id) => {
                    if self.dir.no_download {
                        continue;
                    }
                    if let Some(f) = self.dir.file(id) {
                        let name = f.display().to_owned();
                        let name = if name.to_lowercase().ends_with(".ifc") { name } else { format!("{name}.ifc") };
                        if let Some(bytes) = f.bytes.clone() {
                            self.io.save_file(&name, bytes.to_vec(), "application/x-step");
                        } else if let Some(key) = f.remote.clone() {
                            let (settings, path) = self.server.settings.for_remote(&key);
                            self.io.save_remote(&settings, path, name);
                        }
                    }
                }
                DirAction::History(id) => {
                    if let Some(f) = self.dir.file(id) {
                        if let Some(key) = f.remote.clone() {
                            let (settings, path) = self.server.settings.for_remote(&key);
                            self.io.fetch_versions(&settings, path);
                            self.history = Some(crate::history::History {
                                key,
                                file_id: id,
                                name: f.display().to_owned(),
                                list: None,
                                confirm: None,
                                busy: false,
                            });
                        }
                    }
                }
                DirAction::DeleteRemote(id) => {
                    if let Some(key) = self.dir.file(id).and_then(|f| f.remote.clone()) {
                        let path = crate::io::split_remote(&key).1.to_owned();
                        self.server.confirm_delete = Some(ConfirmDelete::File(path, Some(id)));
                    }
                }
                DirAction::Fit(id) => {
                    let (Some(scene), Some(part)) = (&self.scene, self.dir.file(id).and_then(|f| f.part.as_ref())) else {
                        continue;
                    };
                    let mut b = ifc_core::Aabb::EMPTY;
                    for e in part.elements.clone() {
                        let eb = &scene.geometry.element_bounds[e as usize];
                        if eb.is_valid() {
                            b.union(eb);
                        }
                    }
                    if b.is_valid() {
                        let aspect = self.last_viewport.aspect_ratio();
                        self.camera.fit(&b, if aspect.is_finite() { aspect } else { 1.5 });
                    }
                }
                DirAction::Unload(id) => {
                    if let Some(part) = self.dir.unload(id) {
                        self.remove_geometry(&part, frame);
                    }
                }
                DirAction::Reload(id) => {
                    let Some(f) = self.dir.file(id) else { continue };
                    let (name, folder) = (f.name.clone(), f.folder);
                    if let Some(bytes) = &f.bytes {
                        let bytes = bytes.to_vec();
                        self.open_bytes(name, bytes, None, true, folder, ctx);
                    } else if let Some(id) = f.stored.clone() {
                        match self.store.read_local(&id) {
                            Some(bytes) => self.open_bytes(name, bytes, None, true, folder, ctx),
                            None => self.notify(trf!("Không còn bản trong máy của {name}"; name = name), true),
                        }
                    } else if let Some(remote) = f.remote.clone() {
                        self.open_remote(&remote, true, folder);
                    }
                }
                DirAction::Discard(ids) => {
                    // Bản trong kho được dọn khi không còn dự án trong máy nào dùng (lúc rời dự án).
                    self.dir_actions.push(DirAction::Delete(ids));
                }
                DirAction::Delete(ids) => {
                    for id in ids {
                        if let Some(part) = self.dir.take(id) {
                            self.remove_geometry(&part, frame);
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn fit_view(&mut self) {
        if let Some(scene) = &self.scene {
            let b = scene.selection_bounds().unwrap_or_else(|| scene.visible_bounds());
            let aspect = self.last_viewport.aspect_ratio();
            self.camera.scene_radius = Vec3::from(scene.geometry.bounds.size()).length() * 0.5;
            self.camera.fit(&b, if aspect.is_finite() { aspect } else { 1.5 });
        }
    }

    pub(crate) fn set_selection(&mut self, sel: Option<ifc_core::ElementIndex>) {
        self.dir.selected_files.clear();
        if let Some(scene) = &mut self.scene {
            if scene.selected != sel || scene.multi_selection() {
                scene.select(sel);
                for p in &mut self.plugins {
                    p.on_selection_changed(scene, sel);
                }
            }
        }
    }

    /// Áp lại màu theo loại IFC vào cảnh.
    pub(crate) fn apply_type_colors(&mut self) {
        if let Some(scene) = &mut self.scene {
            scene.type_colors = self.type_colors.clone();
            scene.type_transparency = self.type_transparency.clone();
            scene.touch();
        }
    }

    /// File kéo thả vào cửa sổ: thêm vào cảnh đang xem (xem nhiều file cùng lúc).
    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        // Thư mục đích: thư mục dưới con trỏ lúc thả (nếu tab Directory đang mở và biết vị trí
        // chuột), nếu không thì thư mục đang chọn.
        let dir_open = self.show_left && self.left_tab == LeftTab::Directory;
        let drop_pos = file_drag_pos(ctx);
        let target = drop_pos.filter(|_| dir_open).and_then(|p| self.dir.folder_at(p)).or(self.dir.active_folder);
        if self.scene.is_some() || !self.load_queue.is_empty() || self.loading.is_some() {
            self.left_tab = LeftTab::Directory;
            self.show_left = true;
        }
        // Đang ở dự án trên server và có quyền tải lên: file IFC kéo vào được đưa lên dự án
        // (như nút Import), để mọi thiết bị khác cùng thấy. Ngoài dự án thì chỉ mở trong máy.
        let upload = self.server.can_upload_to_project();
        for f in dropped {
            let name = f.path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "model.ifc".into());
            let to_project = upload && is_ifc_name(&name);
            let make = move |name: String, bytes: Vec<u8>| {
                if to_project {
                    IoEvent::UploadPicked { name, bytes, folder: target }
                } else {
                    IoEvent::FileOpened { name, bytes, remote: None, add: true, folder: target, geo_missing: false }
                }
            };
            #[cfg(not(target_arch = "wasm32"))]
            match f.bytes() {
                Ok(bytes) => self.io.emit(make(name, bytes)),
                Err(e) => self.notify(trf!("Không đọc được file: {e}"; e = e), true),
            }
            #[cfg(target_arch = "wasm32")]
            {
                let io = self.io.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    match f.bytes_async().await {
                        Ok(bytes) => io.emit(make(name, bytes)),
                        Err(e) => io.emit(IoEvent::Error(trf!("Không đọc được file: {e}"; e = e))),
                    }
                });
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (f, esc, h, shift, i) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::F),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::H),
                i.modifiers.shift,
                i.key_pressed(egui::Key::I),
            )
        });
        if f {
            self.fit_view();
        }
        if esc {
            if self.measure.cancel() {
            } else if self.cut_tool {
                self.cut_tool = false;
            } else if self.section_selected {
                self.section_selected = false;
            } else {
                self.set_selection(None);
            }
        }
        if let Some(scene) = &mut self.scene {
            if h && shift {
                scene.show_all();
            } else if h {
                let sel = scene.selection_elements();
                if !sel.is_empty() {
                    scene.hidden_elements.extend(sel);
                    scene.select(None);
                    scene.touch();
                }
            }
            if i {
                let sel = scene.selection_elements();
                if !sel.is_empty() {
                    scene.isolated = Some(sel.into_iter().collect());
                    scene.touch();
                }
            }
        }
    }

    /// Khoá file đang mở (để tra view đã lưu).
    pub(crate) fn file_key(&self) -> Option<String> {
        self.dir.key()
    }

}

/// Độ trong suốt khi bấm "Làm trong suốt" (%).
pub(crate) const GHOST: u8 = 75;

/// Vị trí chuột (điểm egui) khi đang kéo file từ ngoài vào cửa sổ. Lúc kéo file, hệ điều hành
/// không gửi sự kiện di chuột cho app, nên: web đọc từ sự kiện dragover của trang; desktop
/// Windows hỏi thẳng vị trí con trỏ rồi đổi sang toạ độ trong cửa sổ.
pub(crate) fn file_drag_pos(ctx: &egui::Context) -> Option<egui::Pos2> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        web_drag::last_pos()
    }
    #[cfg(all(windows, not(target_arch = "wasm32")))]
    {
        let inner = ctx.input(|i| i.viewport().inner_rect);
        match (os_cursor::position(), inner) {
            (Some((x, y)), Some(r)) => Some(egui::pos2(x as f32, y as f32) / ctx.pixels_per_point() - r.min.to_vec2()),
            _ => ctx.input(|i| i.pointer.latest_pos()),
        }
    }
    #[cfg(all(not(windows), not(target_arch = "wasm32")))]
    {
        ctx.input(|i| i.pointer.latest_pos())
    }
}

#[cfg(all(windows, not(target_arch = "wasm32")))]
mod os_cursor {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(p: *mut Point) -> i32;
    }

    /// Vị trí con trỏ trên màn hình (điểm ảnh thật).
    pub fn position() -> Option<(i32, i32)> {
        let mut p = Point { x: 0, y: 0 };
        // SAFETY: GetCursorPos chỉ ghi vào `p`, một biến hợp lệ trên stack.
        (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
    }
}

/// File có phần mở rộng `.ifc` (server chỉ nhận loại này).
pub(crate) fn is_ifc_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("ifc"))
}

pub(crate) fn join_remote(dir: &str, name: &str) -> String {
    let dir = dir.trim().trim_matches('/');
    if dir.is_empty() { name.to_owned() } else { format!("{dir}/{name}") }
}

impl ViewerApp {
    /// Máy tính bảng / điện thoại: nút và ô bấm to hơn; màn hình hẹp thì gập bảng bên.
    fn touch_tick(&mut self, ctx: &egui::Context) {
        if !self.touch_checked {
            self.touch_checked = true;
            // Trình duyệt báo có màn hình cảm ứng (egui chỉ biết sau lần chạm đầu tiên).
            #[cfg(target_arch = "wasm32")]
            if web_sys::window().is_some_and(|w| w.navigator().max_touch_points() > 0) {
                self.touch_ui = true;
            }
            // Màn hình hẹp (điện thoại): gập hai bảng bên, mở lại bằng nút trên thanh công cụ.
            self.narrow_screen = ctx.content_rect().width() < 820.0;
            if self.narrow_screen {
                self.show_left = false;
                self.show_right = false;
            }
        }
        if !self.touch_ui && ctx.input(|i| i.has_touch_screen()) {
            self.touch_ui = true;
        }
        if self.touch_ui && !self.touch_styled {
            self.touch_styled = true;
            ctx.all_styles_mut(|s| {
                let sp = &mut s.spacing;
                sp.interact_size.y = sp.interact_size.y.max(40.0);
                sp.button_padding = egui::vec2(14.0, 9.0);
                sp.item_spacing = egui::vec2(10.0, 9.0);
                sp.icon_width = 24.0;
                sp.scroll.bar_width = 14.0;
                s.interaction.resize_grab_radius_side = 12.0;
            });
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn query_param(key: &str) -> Option<String> {
    let search = web_sys::window()?.location().search().ok()?;
    let params = web_sys::UrlSearchParams::new_with_str(&search).ok()?;
    params.get(key).filter(|v| !v.is_empty())
}

impl eframe::App for ViewerApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        // Trước handle_io: biết màn hình hẹp trước khi tự mở dự án.
        self.touch_tick(ctx);
        self.handle_io(ctx);
        self.shared_tick(ctx);
        self.site_tick(ctx);
        self.apply_prefs(ctx);
        self.camera.ortho = self.prefs.ortho;
        if crate::i18n::lang() == crate::i18n::Lang::Ja || self.jp_font == JpFont::Loading {
            self.ensure_japanese_font(ctx);
        }
        self.handle_loading(frame, ctx);
        self.handle_dir_actions(frame, ctx);
        self.handle_dropped_files(ctx);
        self.handle_shortcuts(ctx);

        if crate::start::show(self, ui) {
            return;
        }
        crate::ui::top_bar(self, ui);
        crate::ui::status_bar(self, ui);
        if self.show_left {
            crate::ui::left_panel(self, ui);
        }
        if self.show_right {
            crate::ui::right_panel(self, ui);
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.viewport(ui, frame));
        crate::start::rename_project_window(self, ctx);
        crate::admin::admin_window(self, ctx);
        crate::company::company_window(self, ctx);
        crate::folder_access::folder_access_window(self, ctx);
        crate::members::members_window(self, ctx);
        crate::site::share_view_window(self, ctx);
        crate::photos::photo_windows(self, ctx);
        crate::members::teams_window(self, ctx);
        crate::compare::compare_window(self, ctx);
        crate::history::history_window(self, ctx);
        crate::quantity::quantity_window(self, ctx);
        crate::clash::clash_window(self, ctx);
        crate::account::account_window(self, ctx);
        let bcf = self.bcf_incoming.lock().ok().and_then(|mut g| g.take());
        if let Some((name, bytes)) = bcf {
            self.import_bcf(&name, &bytes);
        }
        match self.note_editor.ui(ctx, self.scene.as_ref().map(|s| &s.model)) {
            Some(crate::notes::NoteResult::Add(list)) => {
                let key = self.file_key();
                self.notes.visible = true;
                for n in list {
                    let id = self.notes.add(&key, n);
                    self.push_note(id);
                }
            }
            Some(crate::notes::NoteResult::Update(id, text)) => {
                let key = self.file_key();
                if let Some(n) = self.notes.list_mut(&key).and_then(|l| l.iter_mut().find(|n| n.id == id)) {
                    n.text = text;
                }
                self.push_note(id);
            }
            None => {}
        }

        if self.loading.is_some() || self.server.busy || !self.dir_actions.is_empty() {
            ctx.request_repaint();
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, SETTINGS_KEY, &self.server.settings);
        eframe::set_value(storage, RECENT_KEY, &self.recent_projects);
        eframe::set_value(storage, VIEWS_KEY, self.shared.local_views(&self.views));
        eframe::set_value(storage, EXPORT_KEY, &self.export.choice);
        if !self.layout_key.is_empty() {
            let l = self.dir.layout();
            self.layouts.insert(self.layout_key.clone(), l);
        }
        eframe::set_value(storage, LAYOUTS_KEY, &self.layouts);
        self.save_local_project();
        self.remember_session();
        eframe::set_value(storage, TYPE_ALPHA_KEY, &self.type_transparency);
        eframe::set_value(storage, TYPE_COLORS_KEY, &self.type_colors);
        eframe::set_value(storage, NOTES_KEY, self.shared.local_notes(&self.notes));
        eframe::set_value(storage, PREFS_KEY, &self.prefs);
        eframe::set_value(storage, SESSIONS_KEY, &self.sessions);
        // File mở ngoài dự án không được lưu (bản cũ lưu ở đây).
        eframe::set_value(storage, LOCAL_FILES_KEY, &Vec::<LocalFileState>::new());
    }
}

/// Cho plugin truy cập trong `ui.rs`.
pub(crate) fn plugin_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let io = app.io.clone();
    for p in &mut app.plugins {
        egui::CollapsingHeader::new(p.name()).default_open(true).show(ui, |ui| {
            p.ui(ui, PluginCtx { scene: app.scene.as_mut(), io: &io });
        });
    }
}

/// Menu con chọn màu (bảng chọn màu ngay trong menu). Trả về `Some(Some(màu))` khi đổi màu,
/// `Some(None)` khi bỏ màu.
/// Menu màu + thanh kéo độ trong suốt (0–100 %).
pub(crate) fn color_menu(ui: &mut egui::Ui, label: &str, current: Option<[u8; 3]>, transparency: Option<u8>) -> crate::directory::ColorEdit {
    let mut out = crate::directory::ColorEdit::default();
    ui.menu_button(crate::icons::rich(label), |ui| {
        crate::directory::color_transparency_editor(ui, current, transparency, &mut out);
        if out.close {
            ui.close();
        }
    });
    out
}

/// Theo dõi vị trí chuột khi kéo file từ máy vào trang web (egui không báo vị trí lúc này),
/// để biết file được thả vào thư mục nào trong tab Directory.
#[cfg(target_arch = "wasm32")]
mod web_drag {
    use std::cell::Cell;

    use wasm_bindgen::prelude::*;
    use wasm_bindgen::JsCast;

    thread_local! {
        static POS: Cell<Option<(f32, f32)>> = const { Cell::new(None) };
    }

    pub fn install() {
        let Some(window) = web_sys::window() else { return };
        let cb = Closure::<dyn FnMut(web_sys::DragEvent)>::new(move |e: web_sys::DragEvent| {
            let (mut x, mut y) = (e.client_x() as f32, e.client_y() as f32);
            // Đổi sang toạ độ trong canvas (điểm egui = CSS px khi không phóng to).
            if let Some(c) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("ifc_canvas")) {
                let r = c.get_bounding_client_rect();
                x -= r.left() as f32;
                y -= r.top() as f32;
            }
            POS.with(|p| p.set(Some((x, y))));
        });
        // Bắt ở pha capture: chạy trước trình xử lý của eframe (có thể chặn lan truyền).
        for ev in ["dragover", "drop"] {
            let _ = window.add_event_listener_with_callback_and_bool(ev, cb.as_ref().unchecked_ref(), true);
        }
        cb.forget();
    }

    /// Vị trí chuột lần cuối khi đang kéo file vào trang.
    pub fn last_pos() -> Option<egui::Pos2> {
        POS.with(|p| p.get()).map(|(x, y)| egui::pos2(x, y))
    }
}

/// Kích thước ảnh đại diện dự án (điểm ảnh).
const PROJECT_IMAGE: [u32; 2] = [640, 360];

/// Nén ảnh RGBA thành PNG (bỏ kênh alpha: nền đã đục).
/// Ảnh người dùng tải lên → PNG 640×360, cắt giữa cho đủ khung 16:9.
pub(crate) fn project_image_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let [w, h] = PROJECT_IMAGE;
    let rgba = img.resize_to_fill(w, h, image::imageops::FilterType::Triangle).to_rgba8();
    encode_png(rgba.as_raw(), [w, h])
}

fn encode_png(rgba: &[u8], size: [u32; 2]) -> Result<Vec<u8>, String> {
    let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, size[0], size[1]);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&rgb).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Giải nén PNG thành ảnh cho egui.
pub(crate) fn decode_png(bytes: &[u8]) -> Result<egui::ColorImage, String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; r.output_buffer_size().ok_or("ảnh quá lớn")?];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let px = &buf[..info.buffer_size()];
    let size = [info.width as usize, info.height as usize];
    Ok(match info.color_type {
        png::ColorType::Rgba => egui::ColorImage::from_rgba_unmultiplied(size, px),
        png::ColorType::Rgb => egui::ColorImage::from_rgb(size, px),
        png::ColorType::Grayscale => egui::ColorImage::from_gray(size, px),
        png::ColorType::GrayscaleAlpha => {
            let rgba: Vec<u8> = px.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect();
            egui::ColorImage::from_rgba_unmultiplied(size, &rgba)
        }
        png::ColorType::Indexed => return Err("bảng màu chưa được mở rộng".into()),
    })
}

#[cfg(test)]
mod drop_tests {
    #[test]
    fn only_ifc_files_go_to_the_project() {
        assert!(super::is_ifc_name("Lot 1.IFC"));
        assert!(super::is_ifc_name("a.b.ifc"));
        assert!(!super::is_ifc_name("notes.bcf"));
        assert!(!super::is_ifc_name("ifc"));
    }
}

