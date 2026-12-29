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
use crate::views::{self, SavedView, StripState, ViewAction, ViewStore};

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
}

/// File chờ nạp. `add`: thêm vào cảnh đang xem (false: mở mới, thay cảnh cũ).
pub(crate) struct PendingLoad {
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
    pub remote: Option<String>,
    pub add: bool,
    /// Thư mục trong tab Directory để đặt file vào.
    pub folder: Option<u64>,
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
    egui_ctx: egui::Context,
    /// File NAS chờ tải về kho (dự án ghim offline), tải lần lượt từng file.
    cache_queue: std::collections::VecDeque<String>,
    cache_busy: bool,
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
    strip: StripState,
    /// Thao tác trên dải view, xử lý ở khung hình kế tiếp (trước khi vẽ).
    view_action: Option<ViewAction>,
    /// View của dự án đang chờ nạp đủ file của nó: (khoá view, uid).
    pending_view: Option<(String, u64)>,
    /// Ảnh lưu kèm view đang đọc từ GPU về (theo uid của view).
    view_captures: Vec<(u64, crate::gpu::Capture)>,
    /// Texture của ảnh lưu kèm view (uid → (độ dài chuỗi ảnh, texture)), cho view bộ file khác.
    view_images: std::collections::HashMap<u64, (usize, egui::TextureHandle)>,
    /// Đang đổi tên một view của bộ file khác: (uid, tên đang gõ, đã giành focus).
    other_view_rename: Option<(u64, String, bool)>,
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
            dir_actions: Vec::new(),
            type_colors,
            pending_fit: false,
            sessions: cc.storage.and_then(|s| eframe::get_value(s, SESSIONS_KEY)).unwrap_or_default(),
            recent_projects: cc.storage.and_then(|s| eframe::get_value(s, RECENT_KEY)).unwrap_or_default(),
            restoring: None,
            last_viewport: Rect::NOTHING,
            export: ExportDialog::new(export_choice),
            views,
            strip: StripState::default(),
            view_action: None,
            pending_view: None,
            view_captures: Vec::new(),
            view_images: Default::default(),
            other_view_rename: None,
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
        if !add {
            self.load_queue.clear();
        }
        self.load_queue.push_back(PendingLoad { name, bytes: Arc::new(bytes), remote, add, folder });
        self.pump_queue(ctx);
    }

    /// Bắt đầu nạp file kế tiếp nếu đang rảnh.
    fn pump_queue(&mut self, ctx: &egui::Context) {
        if self.loading.is_some() {
            return;
        }
        if let Some(next) = self.load_queue.pop_front() {
            self.loading = Some(loader::spawn(next.name.clone(), next.bytes.clone(), ctx.clone()));
            self.loading_meta = Some(next);
        }
    }

    fn handle_io(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.io_rx.try_recv() {
            match ev {
                IoEvent::FileOpened { name, bytes, remote, add, folder } => {
                    self.server.busy = false;
                    if let Some(key) = &remote {
                        self.server.status.clear();
                        self.keep_remote_copy(key, &bytes);
                    }
                    self.open_bytes(name, bytes, remote, add, folder, ctx);
                }
                IoEvent::UploadPicked { name, bytes, folder } => {
                    let folder = folder.or(self.dir.active_folder);
                    if !self.dir.can_edit_in(folder) {
                        self.notify(trf!("Không có quyền Sửa trong thư mục \"{}\": chưa thêm {name}", self.dir.folder_name(folder); name = name), true);
                        continue;
                    }
                    let path = join_remote(&self.server.upload_dir, &name);
                    if self.server.offline {
                        // Không có mạng: giữ trong kho, tải lên NAS khi kết nối lại.
                        let s = &self.server.settings;
                        let project = s.accounts.then_some(s.project);
                        if self.store.put_remote(&s.base_url, project, &path, &bytes, None, true) {
                            let remote = crate::io::remote_key(s, &path);
                            self.notify(trf!("Không có mạng: {path} được giữ trong máy và sẽ tải lên server khi kết nối lại"; path = path), false);
                            self.open_bytes(name, bytes, Some(remote), true, folder, ctx);
                            self.files_from_store();
                        } else {
                            self.notify(tr("Không lưu được file vào thư mục dữ liệu trong máy"), true);
                        }
                        continue;
                    }
                    // Import: vừa tải lên NAS vừa mở luôn trong khung xem.
                    let remote = crate::io::remote_key(&self.server.settings, &path);
                    self.open_bytes(name, bytes.clone(), Some(remote), true, folder, ctx);
                    self.start_upload(path, bytes, folder);
                }
                IoEvent::ServerInfo(r) => match r {
                    Ok(info) => {
                        self.server.info_checked = true;
                        self.server.offline = false;
                        self.server.status = trf!("Đã kết nối {} v{}", info.name, info.version);
                        self.server.settings.accounts = info.accounts;
                        let accounts = info.accounts;
                        self.server.info = Some(info);
                        if accounts {
                            self.io.fetch_me(&self.server.settings);
                        } else {
                            self.server.me = None;
                            self.switch_layout("local".into());
                            self.refresh_files();
                            self.open_pending();
                        }
                    }
                    Err(e) => {
                        self.server.info_checked = true;
                        self.server.busy = false;
                        self.server.info = None;
                        self.server.status = trf!("Không kết nối được: {e}"; e = e);
                        self.go_offline();
                    }
                },
                IoEvent::Upgrade(r) => match r {
                    Ok(link) => {
                        self.egui_ctx.open_url(egui::OpenUrl::new_tab(link.url));
                        self.notify(tr("Đã mở trang thanh toán trong trình duyệt. Thanh toán xong, bấm Làm mới."), false);
                    }
                    Err(e) => self.notify(trf!("Nâng cấp Pro: {e}"; e = e), true),
                },
                IoEvent::LoggedIn(r) => {
                    self.server.busy = false;
                    match r {
                        Ok(login) => {
                            // Bản web dùng cookie HttpOnly; bản desktop giữ mã phiên để gửi kèm.
                            #[cfg(not(target_arch = "wasm32"))]
                            {
                                self.server.settings.token = login.token.clone();
                            }
                            self.server.login_password.clear();
                            self.server.login_error.clear();
                            self.notify(trf!("Xin chào {}", login.me.user.display_name), false);
                            if login.me.user.is_admin {
                                self.io.admin_teams(&self.server.settings);
                            }
                            self.server.me = Some(login.me);
                            self.server.me_checked = true;
                            // Có link mở thẳng file thì vào viewer ngay, không qua danh sách dự án.
                            self.server.in_project = self.server.pending_open.is_some();
                            self.io.fetch_projects(&self.server.settings);
                            self.refresh_files();
                            self.open_pending();
                        }
                        Err(e) => {
                            self.server.login_error =
                                e.split_once(": ").map(|(_, m)| m.to_owned()).unwrap_or(e);
                        }
                    }
                }
                IoEvent::Me(r) => {
                    self.server.busy = false;
                    self.server.me_checked = true;
                    match r {
                        Ok(me) => {
                            let first = self.server.me.is_none();
                            if me.user.is_admin && first {
                                self.io.admin_teams(&self.server.settings);
                            }
                            if self.server.pending_open.is_some() {
                                self.server.in_project = true;
                            }
                            if let Some(sc) = &me.share {
                                // Link chia sẻ: chỉ có một dự án, mở luôn.
                                self.server.settings.project = sc.project;
                            }
                            self.server.me = Some(me);
                            self.io.fetch_projects(&self.server.settings);
                            self.refresh_files();
                            self.open_pending();
                        }
                        Err(_) => self.logged_out(),
                    }
                }
                IoEvent::MeUpdated(r) => match r {
                    Ok(me) => {
                        self.account.name = me.user.display_name.clone();
                        self.notify(trf!("Đã đổi tên hiển thị thành {}", me.user.display_name), false);
                        self.server.me = Some(me);
                    }
                    Err(e) => self.notify(trf!("Không đổi được tên: {e}"; e = e), true),
                },
                IoEvent::Projects(r) => match r {
                    Ok(list) => {
                        self.server.projects = list.projects;
                        if let Some(me) = &self.server.me {
                            // Nhớ để mở được khi offline; dự án đã mất quyền thì xoá bản trong máy.
                            self.store.save_account(&self.server.settings.base_url, me, &self.server.projects);
                        }
                        // Tải lại thành viên dự án (người đăng nhập hoặc quyền có thể đã đổi).
                        self.server.members.loaded_for = 0;
                        // Dự án đã chọn không còn (bị xoá / mất quyền): về "Chung".
                        if !self.server.projects.iter().any(|p| p.id == self.server.settings.project) {
                            self.select_project(api_types::COMMON_PROJECT);
                        }
                        // Tuỳ chỉnh: đăng nhập xong mở lại dự án lần trước.
                        if !self.server.auto_opened && self.server.me.is_some() {
                            self.server.auto_opened = true;
                            let id = self.server.settings.project;
                            if self.server.is_guest() && !self.server.in_project {
                                self.open_project(id);
                            } else if (self.server.url_project || self.prefs.reopen_last_project)
                                && !self.server.in_project
                                && id != api_types::COMMON_PROJECT
                            {
                                self.open_project(id);
                            }
                        }
                    }
                    Err(e) => self.notify(trf!("Lỗi tải danh sách dự án: {e}"; e = e), true),
                },
                IoEvent::ProjectCreated(r) => match r {
                    Ok(p) => {
                        self.notify(trf!("Đã tạo dự án {}", p.name), false);
                        self.server.new_project.clear();
                        if let Some(me) = &mut self.server.me {
                            me.plan.used_projects += 1;
                        }
                        let id = p.id;
                        self.server.projects.push(p);
                        self.open_project(id);
                        self.io.fetch_projects(&self.server.settings);
                    }
                    Err(e) => self.notify(trf!("Không tạo được dự án: {e}"; e = e), true),
                },
                IoEvent::Done { what, result } => {
                    self.server.busy = false;
                    match (what, result) {
                        (Action::Logout, _) => {
                            self.store.forget_account(&self.server.settings.base_url);
                            self.logged_out();
                            self.notify(tr("Đã đăng xuất"), false);
                        }
                        (Action::DeleteFile(p), Ok(())) => {
                            self.notify(trf!("Đã xoá {p} trên server"; p = p), false);
                            self.refresh_files();
                        }
                        (Action::DeleteProject(_), Ok(())) => {
                            self.notify(tr("Đã xoá dự án"), false);
                            if !self.dir.files.is_empty() {
                                let all = self.dir.files.iter().map(|f| f.id).collect();
                                self.dir_actions.push(DirAction::Delete(all));
                            }
                            self.server.settings.project = api_types::COMMON_PROJECT;
                            self.server.files.clear();
                            self.back_to_projects();
                        }
                        (Action::ChangePassword, Ok(())) => {
                            self.account.clear_passwords();
                            self.notify(tr("Đã đổi mật khẩu"), false);
                        }
                        (Action::LogoutOthers, Ok(())) => self.notify(tr("Đã đăng xuất các thiết bị khác"), false),
                        (Action::ProjectImage, Ok(())) => {
                            self.notify(tr("Đã đặt ảnh dự án"), false);
                            self.io.fetch_projects(&self.server.settings);
                        }
                        (Action::ProjectImageRemoved, Ok(())) => {
                            self.notify(tr("Đã bỏ ảnh dự án"), false);
                            self.io.fetch_projects(&self.server.settings);
                        }
                        (Action::RenameProject(id, name), Ok(())) => {
                            if let Some(p) = self.server.projects.iter_mut().find(|p| p.id == id) {
                                p.name = name.clone();
                            }
                            self.notify(trf!("Đã đổi tên dự án thành {}", name), false);
                            self.io.fetch_projects(&self.server.settings);
                        }
                        (Action::Team(msg), Ok(())) => {
                            self.notify(msg, false);
                            self.io.fetch_me(&self.server.settings);
                            self.io.people(&self.server.settings);
                        }
                        (Action::Admin(msg), Ok(())) => {
                            self.notify(msg, false);
                            self.io.admin_teams(&self.server.settings);
                            self.io.admin_companies(&self.server.settings);
                            self.io.fetch_me(&self.server.settings);
                        }
                        (_, Err(e)) => self.notify(e, true),
                    }
                }
                IoEvent::AdminUsers(r) => match r {
                    Ok(l) => self.server.admin.users = l.users,
                    Err(e) => self.notify(e, true),
                },
                IoEvent::AdminTeams(r) => match r {
                    Ok(l) => self.server.admin.teams = l.teams,
                    Err(e) => self.notify(e, true),
                },
                IoEvent::Members(project, r) => match r {
                    Ok(l) if project == self.server.members.project => self.server.members.members = l.members,
                    Ok(_) => {}
                    Err(e) => self.notify(e, true),
                },
                IoEvent::FolderGrants(project, r) => match r {
                    Ok(g) if project == self.folder_access.project => {
                        self.folder_access.grants = g.grants;
                        self.folder_access.loaded = true;
                    }
                    Ok(_) => {}
                    Err(e) => self.notify(trf!("Quyền thư mục: {e}"; e = e), true),
                },
                IoEvent::People(r) => match r {
                    Ok(p) => self.server.members.people = p,
                    Err(e) => self.notify(e, true),
                },
                IoEvent::Lookup(project, r) => match r {
                    Ok(p) if project == self.server.members.project => {
                        let st = &mut self.server.members;
                        if !st.people.users.iter().any(|u| u.id == p.id) {
                            st.people.users.push(p.clone());
                        }
                        st.pick = Some(crate::members::Pick::User(p.id));
                        st.invite.clear();
                    }
                    Ok(_) => {}
                    Err(e) => self.notify(e, true),
                },
                IoEvent::Companies(r) => match r {
                    Ok(l) => self.server.admin.companies = l.companies,
                    Err(e) => self.notify(e, true),
                },
                IoEvent::Company(r) => match r {
                    Ok(d) => {
                        if self.server.company.open == Some(d.company.id) {
                            self.server.company.detail = Some(d);
                        }
                        // Licence / quyền quản trị của chính mình có thể vừa đổi.
                        self.io.fetch_me(&self.server.settings);
                        if self.server.admin.open {
                            self.io.admin_companies(&self.server.settings);
                            self.io.admin_users(&self.server.settings);
                        }
                    }
                    Err(e) => self.notify(e, true),
                },
                IoEvent::AdminUser(r) => match r {
                    Ok(u) => {
                        self.notify(trf!("Đã lưu tài khoản {}", u.username), false);
                        self.server.admin.new_user = Default::default();
                        self.io.admin_users(&self.server.settings);
                    }
                    Err(e) => self.notify(e, true),
                },
                IoEvent::FileList(r) => {
                    self.server.busy = false;
                    match r {
                        Ok(list) => {
                            // File của dự án hiện thẳng trong tab Directory (chưa nạp).
                            let s = &self.server.settings;
                            let listed: Vec<(String, String, usize)> =
                                list.files.iter().map(|f| (crate::io::remote_key(s, &f.path), f.name.clone(), f.size as usize)).collect();
                            let (accounts, project) = (s.accounts, s.project);
                            self.dir.sync_remote(&listed, |k| {
                                let p = crate::io::split_remote(k).0;
                                if accounts { p == Some(project) } else { p.is_none() }
                            });
                            self.server.files = list.files;
                            self.sync_store();
                            self.start_restore();
                            if self.server.status.starts_with(tr("Lỗi liệt kê file: {e}").split('{').next().unwrap_or("-")) {
                                self.server.status.clear();
                            }
                        }
                        Err(e) => {
                            if crate::store::is_network_error(&e) && self.go_offline() {
                                continue;
                            }
                            if e.starts_with("HTTP 401") && self.server.settings.accounts {
                                self.logged_out();
                            }
                            if e.starts_with("HTTP 404") && self.server.settings.accounts {
                                // Dự án nhớ từ lần trước đã bị xoá hoặc không còn quyền vào: bỏ qua.
                                self.server.settings.project = 0;
                                self.server.files.clear();
                                continue;
                            }
                            self.server.status = trf!("Lỗi liệt kê file: {e}"; e = e);
                        }
                    }
                }
                IoEvent::Uploaded(r) => {
                    self.server.busy = false;
                    match r {
                        Ok(u) => {
                            self.notify(trf!("Đã tải lên server: {}", u.file.path), false);
                            {
                                let s = &self.server.settings;
                                self.store.mark_uploaded(&s.base_url, s.accounts.then_some(s.project), &u.file);
                            }
                            if let Some(f) = self.dir.files.iter_mut().find(|f| f.name == u.file.name && f.remote.is_none()) {
                                f.remote = Some(crate::io::remote_key(&self.server.settings, &u.file.path));
                                f.bytes = None;
                            }
                            self.io.fetch_list(&self.server.settings);
                        }
                        Err(e) => self.notify(trf!("Upload lỗi: {e}"; e = e), true),
                    }
                }
                IoEvent::Cached { key, result } => {
                    self.cache_busy = false;
                    match result {
                        Ok(bytes) => self.keep_remote_copy(&key, &bytes),
                        Err(e) => {
                            if crate::store::is_network_error(&e) {
                                self.cache_queue.clear();
                            }
                            log::warn!("không tải được {key} về máy: {e}");
                        }
                    }
                    self.pump_cache();
                }
                IoEvent::Versions { key, result } => {
                    if let Some(h) = self.history.as_mut().filter(|h| h.key == key) {
                        h.list = Some(result.map(|l| l.versions));
                    }
                }
                IoEvent::VersionRestored { key, result } => match result {
                    Ok(u) => {
                        self.notify(trf!("Đã khôi phục bản cũ: {}", u.file.name), false);
                        // Nạp lại file (nếu đang nạp) để thấy bản vừa khôi phục; tải lại lịch sử.
                        if let Some(f) = self.dir.files.iter().find(|f| f.remote.as_deref() == Some(key.as_str())) {
                            if f.part.is_some() {
                                self.dir_actions.push(crate::directory::DirAction::Unload(f.id));
                                self.dir_actions.push(crate::directory::DirAction::Reload(f.id));
                            }
                        }
                        let (settings, path) = self.server.settings.for_remote(&key);
                        self.io.fetch_versions(&settings, path);
                        self.io.fetch_list(&self.server.settings);
                        if let Some(h) = self.history.as_mut().filter(|h| h.key == key) {
                            h.busy = false;
                            h.list = None;
                        }
                    }
                    Err(e) => {
                        if let Some(h) = self.history.as_mut() {
                            h.busy = false;
                        }
                        self.notify(trf!("Khôi phục lỗi: {e}"; e = e), true);
                    }
                },
                IoEvent::SharedItems(p, r) => self.on_shared_items(p, r),
                IoEvent::SharedCreated { project, local, result } => self.on_shared_created(project, local, result),
                IoEvent::SharedUpdated(p, r) => self.on_shared_updated(p, r),
                IoEvent::SharedLayout(p, r) => self.on_shared_layout(p, r),
                IoEvent::ProjectImage { id, updated, result } => {
                    let tex = result.ok().and_then(|b| decode_png(&b).ok()).map(|img| {
                        ctx.load_texture(format!("project-image-{id}-{updated}"), img, egui::TextureOptions::LINEAR)
                    });
                    self.server.project_images.insert(id, (updated, tex));
                }
                IoEvent::Erection(p, r) => self.on_erection(p, r),
                IoEvent::Shares(p, r) => match r {
                    Ok(l) => self.site.shares = Some((p, l.links)),
                    Err(e) => self.notify(trf!("Lỗi tải link chia sẻ: {e}"; e = e), true),
                },
                IoEvent::Tokens(r, created) => match r {
                    Ok(l) => {
                        self.site.tokens = Some(l.tokens);
                        if created.is_some() {
                            self.site.created_token = created;
                        }
                    }
                    Err(e) => self.notify(trf!("Lỗi tải token API: {e}"; e = e), true),
                },
                IoEvent::DataIndex(p, r) => match r {
                    Ok(ix) => self.site.data_index = Some((p, ix.tables)),
                    Err(e) => log::warn!("không tải được danh sách bảng dữ liệu: {e}"),
                },
                IoEvent::DataUploaded { key, result } => self.on_data_uploaded(key, result),
                IoEvent::Error(e) => {
                    self.server.busy = false;
                    self.pending_compare = None;
                    self.notify(e, true);
                }
            }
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
                let scene = self.scene.get_or_insert_with(|| Scene::empty(String::new()));
                let part = scene.append(l.model, l.geometry);
                let remote = meta.as_ref().and_then(|m| m.remote.clone());
                let wanted_folder = meta.as_ref().and_then(|m| m.folder).filter(|fo| self.dir.folders.iter().any(|x| x.id == *fo));
                if let Some(f) = self.dir.unloaded_match(remote.as_deref(), &l.name, l.bytes.len()).and_then(|id| self.dir.file_mut(id)) {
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
                        size: l.bytes.len(),
                        bytes: if remote.is_none() && stored.is_none() { Some(l.bytes.clone()) } else { None },
                        stored,
                        remote,
                        part: Some(part),
                        visible: true,
                        folder,
                        triangles: tris,
                        color: None,
                        transparency: None,
                    });
                    self.dir.apply_meta(id);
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
                    IoEvent::FileOpened { name, bytes, remote: None, add: true, folder: target }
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

    /// Xoá ghi chú `id` (cả trên server nếu đang ở dự án). Người Xem chỉ xoá được ghi chú của mình.
    pub(crate) fn delete_note(&mut self, id: u64) {
        let author = self.notes.by_file.values().flatten().find(|n| n.id == id).map(|n| n.author_id);
        if author.is_some_and(|a| !self.can_edit_shared(a)) {
            return self.notify(tr("Chỉ người tạo ghi chú hoặc người Sửa mới xoá được"), true);
        }
        if let Some(n) = self.notes.take(id) {
            self.push_delete(n.server_id);
        }
    }

    /// Xuất ghi chú của tập file đang mở ra file BCF.
    pub(crate) fn export_bcf(&mut self) {
        let Some(scene) = &self.scene else { return };
        let key = self.file_key();
        let list = self.notes.list(&key).to_vec();
        if list.is_empty() {
            return;
        }
        let ifc = self.dir.files.first().map(|f| f.name.clone()).unwrap_or_else(|| "model.ifc".into());
        let dir = self.camera.target - self.camera.eye();
        match crate::bcf::export(&list, &ifc, scene.geometry.origin, dir, self.camera.fov_y.to_degrees(), crate::bcf::now()) {
            Ok(bytes) => {
                let stem = ifc.rsplit_once('.').map_or(ifc.as_str(), |(a, _)| a).to_owned();
                self.io.save_file(&format!("{stem}-notes.bcf"), bytes, "application/octet-stream");
                self.notify(trf!("Đã xuất {n} ghi chú ra BCF"; n = list.len()), false);
            }
            Err(e) => self.notify(trf!("Không xuất được BCF: {e}"; e = e), true),
        }
    }

    /// Chọn ảnh (PNG / JPEG) trên máy làm ảnh đại diện của dự án `project`.
    pub(crate) fn pick_project_image(&self, project: i64) {
        let slot = self.image_incoming.clone();
        self.io.pick_file(tr("Ảnh"), &["png", "jpg", "jpeg"], move |_, bytes| {
            if let Ok(mut g) = slot.lock() {
                *g = Some((project, bytes));
            }
        });
    }

    /// Chọn file BCF để nhập thành ghi chú.
    pub(crate) fn pick_bcf(&self) {
        let slot = self.bcf_incoming.clone();
        self.io.pick_file("BCF", &["bcf", "bcfzip"], move |name, bytes| {
            if let Ok(mut g) = slot.lock() {
                *g = Some((name, bytes));
            }
        });
    }

    /// Nhập các topic của file BCF thành ghi chú (chỉ vào cấu kiện theo GlobalId; không có
    /// cấu kiện thì đặt ở điểm camera của topic nhìn tới).
    fn import_bcf(&mut self, name: &str, bytes: &[u8]) {
        let Some(scene) = &self.scene else { return };
        let topics = match crate::bcf::import(bytes) {
            Ok(t) => t,
            Err(e) => return self.notify(trf!("Không đọc được {name}: {e}"; name = name, e = crate::i18n::tr_dyn(&e)), true),
        };
        let by_guid: rustc_hash::FxHashMap<&str, ifc_core::ElementIndex> =
            scene.model.elements.iter().enumerate().map(|(i, e)| (e.global_id.as_str(), i as ifc_core::ElementIndex)).collect();
        let o = scene.geometry.origin;
        let o = Vec3::new(o[0] as f32, o[1] as f32, o[2] as f32);
        let mut notes = Vec::new();
        let mut matched = 0;
        for t in &topics {
            let hit = t.guids.iter().find_map(|g| by_guid.get(g.as_str()).copied()).filter(|&e| scene.bounds_of(e).is_valid());
            let (anchor, gid, label) = match hit {
                Some(e) => {
                    matched += 1;
                    let b = scene.bounds_of(e);
                    let c = b.center();
                    let el = scene.model.element(e);
                    (Vec3::new(c[0], c[1], b.max[2]), Some(el.global_id.clone()), Some(el.label()))
                }
                None => match &t.camera {
                    Some(c) => (c.eye - o + c.dir.normalize_or_zero() * 10.0, None, None),
                    None => (self.camera.target, None, None),
                },
            };
            notes.push(crate::bcf::to_note(t, anchor, gid, label));
        }
        let key = self.file_key();
        self.notes.visible = true;
        for n in notes {
            let id = self.notes.add(&key, n);
            self.push_note(id);
        }
        self.notify(trf!("Đã nhập {n} ghi chú từ BCF ({m} chỉ được vào cấu kiện)"; n = topics.len(), m = matched), false);
    }

    /// Khoá file đang mở (để tra view đã lưu).
    pub(crate) fn file_key(&self) -> Option<String> {
        self.dir.key()
    }

    /// Viewport 3D: vẽ mô hình và xử lý chuột/cảm ứng.
    fn viewport(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        let rect = ui.available_rect_before_wrap();
        self.last_viewport = rect;
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let aspect = rect.aspect_ratio().max(0.01);
        // ViewCube đăng ký sau khung nhìn nên nằm trên, nhận chuột trước.
        let cube_rect = crate::viewcube::rect(rect);
        let cube = ui.interact(cube_rect, ui.make_persistent_id("viewcube"), Sense::click_and_drag());
        let home_rect = crate::viewcube::home_rect(rect);
        let cube_hover = cube.hover_pos().or(cube.interact_pointer_pos());
        let home_hot = cube_hover.is_some_and(|p| home_rect.contains(p));
        let cube_dir = cube_hover.filter(|_| !home_hot && !cube.dragged()).and_then(|p| crate::viewcube::pick(&self.camera.view(), cube_rect, p));
        if cube.dragged() {
            let d = cube.drag_delta();
            self.view_anim = None;
            self.camera.orbit(GVec2::new(d.x, d.y));
        } else if cube.clicked() {
            if home_hot {
                // Căn khung theo góc nhìn mặc định rồi xoay mượt tới đó.
                let def = OrbitCamera::default();
                let (yaw, pitch) = (self.camera.yaw, self.camera.pitch);
                self.camera.yaw = def.yaw;
                self.camera.pitch = def.pitch;
                self.fit_view();
                self.camera.yaw = yaw;
                self.camera.pitch = pitch;
                self.animate_to(def.yaw, def.pitch, ui.ctx());
            } else if let Some(d) = cube_dir {
                let (yaw, pitch) = crate::viewcube::angles(d, self.camera.yaw);
                self.animate_to(yaw, pitch, ui.ctx());
            }
        }
        if cube.hovered() {
            ui.ctx().set_cursor_icon(if cube_dir.is_some() || home_hot { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Grab });
        }
        self.step_view_anim(ui.ctx());

        if self.pending_fit && rect.width() > 10.0 {
            self.pending_fit = false;
            self.fit_view();
        }
        self.finish_restore();
        self.finish_version_compare();
        self.share_view_tick();
        self.finish_pending_view();

        // Thao tác trên dải view từ khung hình trước (cần GPU để vẽ ảnh thu nhỏ).
        if let Some(action) = self.view_action.take() {
            self.apply_view_action(action, frame, ui.ctx().pixels_per_point());
        }
        let picked = self.image_incoming.lock().ok().and_then(|mut g| g.take());
        if let Some((project, bytes)) = picked {
            match project_image_png(&bytes) {
                Ok(png) => {
                    self.notify(tr("Đang lưu ảnh dự án…"), false);
                    self.io.put_project_image(&self.server.settings, project, png);
                }
                Err(e) => self.notify(trf!("Không đọc được ảnh: {e}"; e = e), true),
            }
        }
        if self.project_capture.is_some() {
            self.poll_project_capture(frame);
            ui.ctx().request_repaint();
        }
        if !self.view_captures.is_empty() {
            self.poll_view_captures(frame);
            ui.ctx().request_repaint();
        }

        // ---- Thao tác ----
        let vp = self.camera.view_proj(aspect);
        let bounds = self.scene.as_ref().map(|s| s.geometry.bounds);
        let ndc_of = |p: Pos2| GVec2::new((p.x - rect.left()) / rect.width() * 2.0 - 1.0, 1.0 - (p.y - rect.top()) / rect.height() * 2.0);
        // Cảm ứng: một ngón kéo = xoay, hai ngón = chụm zoom / kéo dời (xem bên dưới).
        let (touching, two_fingers) = ui.input(|i| (i.any_touches(), i.multi_touch().is_some()));
        if touching {
            self.touch_ui = true;
        }
        let (primary, secondary, middle, shift, hover, press_origin) = ui.input(|i| {
            (
                i.pointer.button_down(egui::PointerButton::Primary),
                i.pointer.button_down(egui::PointerButton::Secondary),
                i.pointer.button_down(egui::PointerButton::Middle),
                i.modifiers.shift,
                i.pointer.hover_pos(),
                i.pointer.press_origin(),
            )
        });

        // Tay nắm mặt cắt: bắt đầu kéo nếu nhấn trúng tay nắm.
        if response.drag_started_by(egui::PointerButton::Primary) && !shift && self.notes.visible {
            self.note_drag = press_origin.and_then(|o| self.note_hits.label_at(o));
        }
        if response.drag_started_by(egui::PointerButton::Primary) && !shift && self.note_drag.is_none() {
            if let (Some(b), Some(o)) = (bounds, press_origin) {
                self.gizmo_drag = gizmo::hit(&self.section, &b, &vp, rect, o);
                if self.gizmo_drag.is_some() {
                    self.section_selected = true;
                }
            }
            // Không trúng tay nắm / ghi chú: kéo chuột trái = quét chọn vùng.
            if self.gizmo_drag.is_none() && !self.cut_tool && self.measure.tool.is_none() && self.scene.is_some() && !touching {
                self.box_select = press_origin;
            }
        }
        let hot = match (self.gizmo_drag, bounds, hover) {
            (Some(h), ..) => Some(h),
            (None, Some(b), Some(p)) if response.hovered() => gizmo::hit(&self.section, &b, &vp, rect, p),
            _ => None,
        };

        if let (true, Some(id)) = (response.dragged(), self.note_drag) {
            let d = response.drag_delta();
            let key = self.file_key();
            if let Some(n) = self.notes.list_mut(&key).and_then(|l| l.iter_mut().find(|n| n.id == id)) {
                n.offset[0] += d.x;
                n.offset[1] += d.y;
            }
        } else if response.dragged() && self.box_select.is_none() {
            let d = response.drag_delta();
            match (self.gizmo_drag, bounds) {
                (Some(h), Some(b)) => gizmo::drag(&mut self.section, h, &b, &vp, rect, d),
                _ => {
                    // Chuột phải: xoay · chuột giữa hoặc Shift + kéo: dời.
                    let d = GVec2::new(d.x, d.y);
                    if touching {
                        if !two_fingers {
                            self.view_anim = None;
                            self.camera.orbit(d * self.prefs.orbit_speed);
                        }
                    } else if middle || (shift && (primary || secondary)) {
                        self.camera.pan(d, rect.height());
                    } else if secondary {
                        self.view_anim = None;
                        self.camera.orbit(d * self.prefs.orbit_speed);
                    }
                }
            }
        }
        // Khung quét chọn đang kéo (trái → phải: chọn phần tử nằm trọn trong khung;
        // phải → trái: chọn cả phần tử chạm khung).
        let box_rect = match (self.box_select, response.interact_pointer_pos().or(hover)) {
            (Some(a), Some(b)) => Some((Rect::from_two_pos(a, b), b.x < a.x)),
            _ => None,
        };
        if response.drag_stopped() {
            if let (Some((r, crossing)), Some(scene)) = (box_rect.filter(|_| self.box_select.is_some()), &mut self.scene) {
                if r.width() > 3.0 || r.height() > 3.0 {
                    let mut list = box_pick(scene, &vp, rect, r, crossing, &self.section.planes());
                    if self.prefs.select_assemblies {
                        list = list.into_iter().map(|e| scene.assembly_of(e)).collect();
                        list.sort_unstable();
                        list.dedup();
                    }
                    let add = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
                    scene.select_many(list, add);
                    self.dir.selected_files.clear();
                }
            }
            self.box_select = None;
            self.gizmo_drag = None;
            if let Some(id) = self.note_drag.take() {
                self.push_note(id);
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) && !response.drag_stopped() {
            self.box_select = None;
        }
        if self.gizmo_drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if hot.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        } else if self.note_drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
        } else if (self.cut_tool || self.measure.tool.is_some()) && response.hovered() {
            // Con trỏ (cái kéo / dấu thập) được vẽ riêng (xem phần vẽ bên dưới).
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        }
        // Công cụ đo: bắt điểm dưới chuột (chỉ tính lại khi chuột hoặc camera đổi).
        let measure_snap = match (self.measure.tool.is_some() && hot.is_none() && self.gizmo_drag.is_none(), hover, &self.scene) {
            (true, Some(p), Some(scene)) if response.hovered() => {
                let ndc = ndc_of(p);
                let ray = self.camera.ray(ndc, aspect);
                let (camera, section) = (&self.camera, &self.section);
                self.measure.update_hover(p, vp, rect, ray, || pick_scene(scene, camera, section, ndc, aspect), &scene.geometry, &scene.pick)
            }
            _ => {
                self.measure.clear_hover();
                None
            }
        };
        // Công cụ kéo cắt: tìm bề mặt dưới chuột để xem trước (chỉ tính lại khi chuột di chuyển).
        let cut_preview = match (self.cut_tool && hot.is_none() && self.gizmo_drag.is_none(), hover) {
            (true, Some(p)) if response.hovered() => {
                let stale = self.cut_hover.is_none_or(|(q, _, vp0)| q != p || vp0 != vp);
                if stale {
                    let hit = self.pick_at(ndc_of(p), aspect);
                    self.cut_hover = Some((p, hit, vp));
                }
                self.cut_hover.map(|(p, hit, _)| (p, hit))
            }
            _ => None,
        };

        // Cảm ứng: chụm hai ngón để zoom, kéo hai ngón để pan.
        if let Some(touch) = ui.input(|i| i.multi_touch()) {
            if response.contains_pointer() {
                self.camera.zoom(1.0 / touch.zoom_delta.max(0.01), None);
                let t = touch.translation_delta;
                self.camera.pan(GVec2::new(t.x, t.y), rect.height());
            }
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                let toward = hover.and_then(|p| self.pick_at(ndc_of(p), aspect).map(|h| h.point));
                let dir = if self.prefs.invert_zoom { 1.0 } else { -1.0 };
                self.camera.zoom((dir * scroll * 0.0015 * self.prefs.zoom_speed).exp(), toward);
            }
        }
        // Rê chuột lên nét viền mặt cắt: báo có thể bấm chọn.
        let on_outline = !self.cut_tool
            && hot.is_none()
            && response.hovered()
            && matches!((bounds, hover), (Some(b), Some(p)) if gizmo::hit_outline(&self.section, &b, &vp, rect, p));
        if on_outline && self.gizmo_drag.is_none() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        // Bấm nút ✖ của phép đo / ghi chú, hoặc bấm khi đang đo.
        let mut consumed = false;
        if let (true, Some(p)) = (response.clicked(), response.interact_pointer_pos()) {
            if let Some(i) = self.measure.delete_at(p) {
                self.measure.items.remove(i);
                consumed = true;
            } else if let Some(id) = self.notes.visible.then(|| self.note_hits.delete_at(p)).flatten() {
                self.delete_note(id);
                consumed = true;
            } else if self.measure.tool.is_some() && hot.is_none() {
                if let Some(msg) = self.measure.click(measure_snap) {
                    self.notify(msg, false);
                }
                consumed = true;
            }
        }
        if consumed {
        } else if response.clicked() && (hot.is_some() || on_outline) {
            self.section_selected = true;
        } else if response.clicked() {
            self.section_selected = false;
            if let Some(pos) = response.interact_pointer_pos() {
                let hit = self.pick_at(ndc_of(pos), aspect);
                if self.cut_tool {
                    match hit {
                        Some(h) => {
                            self.section = SectionMode::from_pick(h.point, h.normal);
                            self.cut_tool = false;
                            self.open_section_panel = true;
                            self.notify(tr("Đã đặt mặt cắt. Kéo tay nắm tròn để dịch mặt cắt."), false);
                        }
                        None => self.notify(tr("Bấm trúng bề mặt mô hình để đặt mặt cắt (Esc để huỷ)."), false),
                    }
                } else {
                    let hit = hit.map(|h| h.element);
                    let hit = match (&self.scene, self.prefs.select_assemblies) {
                        (Some(scene), true) => hit.map(|e| scene.assembly_of(e)),
                        _ => hit,
                    };
                    let ctrl = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
                    match (ctrl, hit, &mut self.scene) {
                        // Giữ Ctrl + bấm: thêm / bỏ phần tử khỏi lựa chọn.
                        (true, Some(e), Some(scene)) => {
                            scene.toggle_select(e);
                            self.dir.selected_files.clear();
                        }
                        (true, None, _) => {}
                        _ => self.set_selection(hit),
                    }
                    if hit.is_some() {
                        self.reveal = hit;
                    }
                }
            }
        }
        let note_under = hover.filter(|_| self.notes.visible).and_then(|p| self.note_hits.label_at(p));
        if response.double_clicked() && note_under.is_some() {
            let key = self.file_key();
            if let Some(n) = self.notes.list(&key).iter().find(|n| Some(n.id) == note_under).cloned() {
                self.note_editor.edit(&n);
            }
        } else if response.double_clicked() && !self.cut_tool && self.measure.tool.is_none() {
            self.fit_view();
        }

        // ---- Menu chuột phải (màn hình cảm ứng: chạm giữ) ----
        if response.secondary_clicked() || response.long_touched() {
            let pos = response.interact_pointer_pos().or(hover);
            let hit = pos.and_then(|p| self.pick_at(ndc_of(p), aspect));
            // Phần tử đang chọn (lựa chọn nhiều: phần tử chính, hoặc phần tử đầu tiên).
            let current = self.scene.as_ref().and_then(|s| {
                s.selected.filter(|&e| s.is_selected(e)).or_else(|| s.selection_elements().first().copied())
            });
            match hit {
                Some(h) => {
                    // Bấm phải vào phần đang chọn (kể cả cấu kiện con của một cụm đang chọn):
                    // giữ nguyên lựa chọn, menu dành cho phần tử đang chọn chứa nó.
                    let owner = self.scene.as_ref().and_then(|s| s.selected_owner(h.element));
                    let element = match owner {
                        Some(o) => o,
                        None => {
                            let e = match (&self.scene, self.prefs.select_assemblies) {
                                (Some(s), true) => s.assembly_of(h.element),
                                _ => h.element,
                            };
                            self.set_selection(Some(e));
                            e
                        }
                    };
                    self.context = Some(ContextTarget { element: Some(element), point: h.point, normal: h.normal, picked: true });
                    self.reveal = Some(element);
                }
                // Bấm phải ra chỗ trống nhưng đang có lựa chọn: menu dành cho lựa chọn đó.
                None => {
                    let point = current
                        .and_then(|e| self.scene.as_ref().map(|s| s.bounds_of(e)))
                        .filter(|b| b.is_valid())
                        .map(|b| Vec3::from(b.center()))
                        .unwrap_or(Vec3::ZERO);
                    self.context = Some(ContextTarget { element: current, point, normal: Vec3::Z, picked: false });
                }
            }
        }
        let mut cmd = None;
        response.context_menu(|ui| cmd = self.context_menu(ui));
        if let Some(cmd) = cmd {
            self.run_cmd(cmd);
        }

        // ---- Vẽ ----
        let globals = self.globals(aspect);
        let painter = ui.painter_at(rect);
        let ghosting = self.scene.as_ref().is_some_and(|s| s.any_ghost());
        let (Some(gpu), Some(rs)) = (&mut self.gpu, frame.wgpu_render_state()) else {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, tr("Không khởi tạo được GPU"), egui::FontId::proportional(16.0), egui::Color32::RED);
            return;
        };
        if let Some(scene) = &mut self.scene {
            if let Some(state) = scene.take_state_update() {
                gpu.write_state(&rs.queue, &state);
            }
        }
        let ppp = ui.ctx().pixels_per_point();
        let size = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];
        gpu.ghosting = ghosting;
        let tex = gpu.render(rs, size, &globals, self.prefs.background.rgba());
        painter.image(tex, rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), egui::Color32::WHITE);

        if self.scene.is_none() && self.loading.is_none() {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tr("Kéo thả file .ifc vào đây\nhoặc bấm 👁 cạnh file trong tab 📁 Directory"),
                egui::FontId::proportional(16.0),
                if self.prefs.background.is_dark() { egui::Color32::from_gray(190) } else { egui::Color32::from_gray(110) },
            );
        }
        if let Some(b) = bounds {
            let selected = self.section_selected || hot.is_some() || on_outline;
            gizmo::draw(&painter, &self.section, &b, &vp, rect, hot, selected);
        }
        if let Some((pointer, hit)) = cut_preview {
            gizmo::draw_cut_preview(&painter, &vp, rect, pointer, hit.map(|h| (h.point, h.normal)));
        }
        if self.prefs.show_grid {
            if let Some(scene) = &self.scene {
                let levels = crate::grid::shown_levels(scene, &self.grid_levels);
                crate::grid::draw(&painter, scene, &vp, rect, self.prefs.background.is_dark(), &levels);
            }
        }
        if self.notes.visible {
            let key = self.file_key();
            let list = self.notes.list(&key).to_vec();
            crate::notes::draw(&painter, &list, &vp, rect, hover.filter(|_| response.hovered()), &mut self.note_hits);
        } else {
            self.note_hits = Default::default();
        }
        let z0 = self.z0();
        self.measure.draw(&painter, &vp, rect, hover.filter(|_| response.hovered()), z0);
        let banner = match self.measure.hint() {
            Some(h) => Some(trf!("{h} · Esc để thoát"; h = h)),
            None => self.cut_tool.then(|| tr("✂ Bấm lên một bề mặt để đặt mặt cắt tại đó · Esc để huỷ").to_owned()),
        };
        if let Some(text) = banner {
            let galley = painter.layout_no_wrap(text, egui::FontId::proportional(15.0), egui::Color32::WHITE);
            let r = Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + 22.0), galley.size() + Vec2::new(20.0, 10.0));
            painter.rect_filled(r, 6.0, egui::Color32::from_rgba_unmultiplied(30, 40, 60, 210));
            painter.galley(r.min + Vec2::new(10.0, 5.0), galley, egui::Color32::WHITE);
        }

        // View lưu từ lần trước chưa có ảnh thu nhỏ: vẽ dần khi tab "View đã lưu" đang mở,
        // mỗi khung hình một ảnh.
        if self.show_left && self.left_tab == LeftTab::Views && self.view_action.is_none() {
            if let Some(key) = self.file_key() {
                if let Some(i) = self.views.by_file.get(&key).and_then(|l| l.iter().position(|v| v.thumb.is_none() && !v.thumb_failed)) {
                    self.view_action = Some(ViewAction::Thumb(i));
                    ui.ctx().request_repaint();
                }
            }
        }
        draw_axes(&painter, rect, &self.camera, aspect);
        let dark = ui.visuals().dark_mode;
        if let Some((r, crossing)) = box_rect.filter(|_| self.box_select.is_some()) {
            // Giống AutoCAD: khung xanh lam (nằm trọn) / xanh lá nét đứt (chạm khung).
            let (fill, line) = if crossing {
                (egui::Color32::from_rgba_unmultiplied(60, 180, 80, 40), egui::Color32::from_rgb(40, 150, 60))
            } else {
                (egui::Color32::from_rgba_unmultiplied(60, 120, 230, 40), egui::Color32::from_rgb(40, 100, 220))
            };
            painter.rect_filled(r, 0.0, fill);
            if crossing {
                let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                for w in pts.windows(2) {
                    painter.extend(egui::Shape::dashed_line(&[w[0], w[1]], egui::Stroke::new(1.5, line), 6.0, 4.0));
                }
            } else {
                painter.rect_stroke(r, 0.0, egui::Stroke::new(1.5, line), egui::StrokeKind::Inside);
            }
        }
        if let Some(scene) = &self.scene {
            self.color_by.sync(&scene.model, !scene.element_colors.is_empty());
        }
        if let Some(legend) = &self.site.legend {
            if crate::colorby::draw_legend(ui, rect, legend) {
                self.site.show_status = false;
                self.site.sim = false;
            }
        } else if let Some(legend) = &self.color_by.legend {
            if crate::colorby::draw_legend(ui, rect, legend) {
                self.color_by.legend = None;
            }
        }
        crate::viewcube::draw(&painter, &self.camera.view(), cube_rect, cube_dir, dark);
        crate::viewcube::draw_home(&painter, home_rect, home_hot, dark);
        if home_hot {
            cube.on_hover_text(tr("Về góc nhìn mặc định"));
        }
    }

    /// Xoay camera mượt tới (yaw, pitch) trong khoảng 0,35 s.
    pub(crate) fn animate_to(&mut self, yaw: f32, pitch: f32, ctx: &egui::Context) {
        use std::f32::consts::TAU;
        // Đi đường ngắn nhất quanh trục Z.
        let mut from = self.camera.yaw % TAU;
        let mut to = yaw % TAU;
        if to - from > TAU / 2.0 {
            to -= TAU;
        } else if from - to > TAU / 2.0 {
            from -= TAU;
        }
        let now = ctx.input(|i| i.time);
        self.view_anim = Some(ViewAnim { from: (from, self.camera.pitch), to: (to, pitch), start: now });
        ctx.request_repaint();
    }

    fn step_view_anim(&mut self, ctx: &egui::Context) {
        let Some(a) = self.view_anim else { return };
        let t = ((ctx.input(|i| i.time) - a.start) / 0.35).clamp(0.0, 1.0) as f32;
        let k = t * t * (3.0 - 2.0 * t);
        self.camera.yaw = a.from.0 + (a.to.0 - a.from.0) * k;
        self.camera.pitch = a.from.1 + (a.to.1 - a.from.1) * k;
        if t >= 1.0 {
            self.view_anim = None;
        } else {
            ctx.request_repaint();
        }
    }

    /// Nội dung tab "View đã lưu" ở bảng trái: một vùng cuộn chung cho view của bộ file đang
    /// mở và view của bộ file khác (trước đây danh sách đầu chiếm hết chiều cao, che mất phần sau).
    pub(crate) fn views_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false; 2]).id_salt("saved-views").show(ui, |ui| self.views_tab_body(ui));
    }

    fn views_tab_body(&mut self, ui: &mut egui::Ui) {
        let key = self.file_key().filter(|_| self.scene.is_some());
        match &key {
            Some(key) => {
                let can_image = self.server.settings.accounts && self.server.settings.project > 0 && self.server.can_edit();
                let can_share = self.can_share_views();
                let uids: Vec<u64> = self.views.by_file.get(key).map(|l| l.iter().map(|v| v.uid).collect()).unwrap_or_default();
                let ctx = ui.ctx().clone();
                let images: std::collections::HashMap<u64, egui::TextureId> =
                    uids.into_iter().filter_map(|u| self.view_image_texture(&ctx, u).map(|t| (u, t.id()))).collect();
                let list = self.views.by_file.entry(key.clone()).or_default();
                if let Some(a) = views::panel_ui(ui, list, &images, &mut self.strip, can_image, can_share) {
                    self.view_action = Some(a);
                    ui.ctx().request_repaint();
                }
            }
            None => {
                ui.weak(tr("Mở mô hình để lưu view."));
            }
        }
        // View lưu với bộ file khác (trong dự án: mọi view của dự án). Bấm để mở đúng các file
        // của view rồi khôi phục.
        let mut others: Vec<(String, u64, String)> = self
            .views
            .by_file
            .iter()
            .filter(|(k, _)| Some(*k) != key.as_ref())
            .flat_map(|(k, l)| l.iter().map(move |v| (k.clone(), v.uid, v.name.clone())))
            .collect();
        if others.is_empty() {
            if key.as_ref().is_some_and(|k| self.views.by_file.get(k).is_none_or(|l| l.is_empty())) {
                ui.weak(tr("Chưa có view nào."));
            }
            return;
        }
        others.sort_by(|a, b| a.2.to_lowercase().cmp(&b.2.to_lowercase()));
        ui.add_space(8.0);
        let busy = self.pending_view.clone();
        // Cùng lưới ảnh như view thường: ảnh lưu kèm view (chụp khi lưu); view cũ chưa có ảnh thì
        // hiện tên, ảnh có sau khi mở view đó một lần.
        let avail = ui.available_width();
        let cols = if avail >= 2.0 * 150.0 + 8.0 { 2 } else { 1 };
        let w = ((avail - 8.0 * (cols as f32 - 1.0)) / cols as f32).clamp(110.0, 260.0);
        let size = egui::vec2(w, w * views::THUMB.y / views::THUMB.x);
        let mut open = None;
        let mut delete = None;
        let mut rename = None;
        let mut share = None;
        let can_share = self.can_share_views();
        egui::Grid::new("other-views-grid").spacing([8.0, 8.0]).show(ui, |ui| {
            for (i, (k, uid, name)) in others.iter().enumerate() {
                let tex = self.view_image_texture(ui.ctx(), *uid);
                ui.vertical(|ui| {
                    ui.set_width(size.x);
                    let waiting = busy.as_ref().is_some_and(|(_, u)| u == uid);
                    let files: Vec<&str> = views::key_files(k).into_iter().map(views::key_file_name).collect();
                    let resp = match &tex {
                        Some(t) => ui.add(egui::Button::image(egui::Image::new((t.id(), size)).corner_radius(3.0))),
                        None => ui.add(egui::Button::new(format!("{} {name}", egui_phosphor::fill::CAMERA)).min_size(size)),
                    };
                    let resp = resp.on_hover_text(format!("{}\n\n{}", tr("Bấm để mở đúng các file của view rồi khôi phục góc nhìn."), files.join("\n")));
                    if waiting {
                        ui.put(egui::Rect::from_center_size(resp.rect.center(), egui::vec2(24.0, 24.0)), egui::Spinner::new());
                    }
                    if resp.clicked() && !waiting {
                        open = Some((k.clone(), *uid));
                    }
                    resp.context_menu(|ui| {
                        if ui.button(crate::icons::rich(tr("✏ Đổi tên"))).clicked() {
                            self.other_view_rename = Some((*uid, name.clone(), false));
                            ui.close();
                        }
                        if can_share && ui.button(crate::icons::rich(tr("🔗 Chia sẻ view…"))).clicked() {
                            share = Some(*uid);
                            ui.close();
                        }
                        if ui.button(crate::icons::rich(tr("🗑 Xoá"))).clicked() {
                            delete = Some(*uid);
                            ui.close();
                        }
                    });
                    match &mut self.other_view_rename {
                        Some((ru, text, focused)) if ru == uid => {
                            let r = ui.add(egui::TextEdit::singleline(text).desired_width(size.x));
                            let first = !*focused;
                            if first {
                                r.request_focus();
                                *focused = true;
                            }
                            let esc = ui.input(|k| k.key_pressed(egui::Key::Escape));
                            let enter = ui.input(|k| k.key_pressed(egui::Key::Enter));
                            if esc || enter || (!first && (r.lost_focus() || r.clicked_elsewhere())) {
                                let t = text.trim().to_owned();
                                if !esc && !t.is_empty() && &t != name {
                                    rename = Some((*uid, t));
                                }
                                self.other_view_rename = None;
                            }
                        }
                        _ => {
                            ui.horizontal(|ui| {
                                let r = ui
                                    .add(egui::Label::new(egui::RichText::new(name)).truncate().sense(egui::Sense::click()))
                                    .on_hover_cursor(egui::CursorIcon::Text)
                                    .on_hover_text(tr("Bấm để đổi tên"));
                                if r.clicked() {
                                    self.other_view_rename = Some((*uid, name.clone(), false));
                                }
                            });
                        }
                    }
                });
                if (i + 1) % cols == 0 {
                    ui.end_row();
                }
            }
        });
        if let Some((k, uid)) = open {
            self.open_view_files(k, uid);
        }
        if let Some(uid) = delete {
            self.delete_view_uid(uid);
        }
        if let Some(uid) = share {
            if let Some(v) = self.views.by_file.values().flatten().find(|v| v.uid == uid) {
                let (sid, name) = (v.server_id, v.name.clone());
                self.share_view(sid, name);
            }
        }
        if let Some((uid, name)) = rename {
            self.rename_view_uid(uid, name);
        }
    }

    /// Được tạo link chia sẻ view: Quản lý dự án trên server, có mạng.
    pub(crate) fn can_share_views(&self) -> bool {
        self.server.settings.accounts
            && self.server.settings.project > 0
            && !self.server.offline
            && !self.server.is_guest()
            && self.server.role() == Some(api_types::Role::Manager)
    }

    /// Ghi thêm vào view: ghi chú có hiện không, tô màu theo trạng thái lắp dựng.
    fn capture_view_extras(&self, v: &mut SavedView) {
        v.notes = Some(self.notes.visible);
        v.site = Some(views::ViewSite { status: self.site.show_status, colors: self.site.colors });
    }

    /// Áp phần ghi thêm của view. View cũ không ghi ghi chú: giữ nguyên; không ghi tô màu trạng
    /// thái: lúc lưu chưa có tô màu này, nên mở view thì tắt (màu gốc của mô hình).
    fn restore_view_extras(&mut self, v: &SavedView) {
        if let Some(on) = v.notes {
            self.notes.visible = on;
        }
        match v.site {
            Some(s) => {
                self.site.show_status = s.status;
                if s.status {
                    self.site.colors = s.colors;
                    self.site.sim = false;
                }
            }
            None => self.site.show_status = false,
        }
    }

    /// Mở cửa sổ chia sẻ view (cần view đã lên server và quyền Quản lý dự án).
    fn share_view(&mut self, server_id: Option<i64>, name: String) {
        match server_id {
            Some(id) => self.site.share_view = Some((id, name)),
            None => self.notify(tr("View chưa lên server: chờ một chút rồi thử lại"), true),
        }
    }

    /// Link `?share=…&view=…`: khi danh sách file và view của dự án đã có, mở đúng view đó.
    fn share_view_tick(&mut self) {
        let Some(sid) = self.server.pending_share_view else { return };
        if !self.server.in_project || self.dir.files.is_empty() || self.pending_view.is_some() {
            return;
        }
        let found = self.views.by_file.iter().find_map(|(k, l)| l.iter().find(|v| v.server_id == Some(sid)).map(|v| (k.clone(), v.uid)));
        if let Some((k, uid)) = found {
            self.server.pending_share_view = None;
            self.open_view_files(k, uid);
        }
    }

    /// Xoá view `uid` (ở bất kỳ bộ file nào).
    fn delete_view_uid(&mut self, uid: u64) {
        let Some(v) = self.views.by_file.values().flatten().find(|v| v.uid == uid) else { return };
        if !self.can_edit_shared(v.author_id) {
            return self.notify(tr("Chỉ người tạo view hoặc người Sửa mới xoá được"), true);
        }
        let mut removed = None;
        for list in self.views.by_file.values_mut() {
            if let Some(i) = list.iter().position(|v| v.uid == uid) {
                removed = Some(list.remove(i));
                break;
            }
        }
        self.views.by_file.retain(|_, l| !l.is_empty());
        self.view_images.remove(&uid);
        if let Some(v) = removed {
            self.push_delete(v.server_id);
        }
    }

    /// Đổi tên view `uid` (ở bất kỳ bộ file nào).
    fn rename_view_uid(&mut self, uid: u64, name: String) {
        let Some(v) = self.views.by_file.values().flatten().find(|v| v.uid == uid) else { return };
        if !self.can_edit_shared(v.author_id) {
            return self.notify(tr("Chỉ người tạo view hoặc người Sửa mới đổi tên được"), true);
        }
        if let Some(v) = self.views.by_file.values_mut().flatten().find(|v| v.uid == uid) {
            v.name = name;
        }
        self.push_view(uid);
    }

    /// Texture của ảnh lưu kèm view `uid` (tạo lại khi ảnh đổi).
    fn view_image_texture(&mut self, ctx: &egui::Context, uid: u64) -> Option<egui::TextureHandle> {
        let image = self.views.by_file.values().flatten().find(|v| v.uid == uid)?.image.as_ref()?;
        if let Some((len, t)) = self.view_images.get(&uid) {
            if *len == image.len() {
                return Some(t.clone());
            }
        }
        let img = views::decode_image(image)?;
        let t = ctx.load_texture(format!("view-image-{uid}"), img, egui::TextureOptions::LINEAR);
        self.view_images.insert(uid, (image.len(), t.clone()));
        Some(t)
    }

    /// Mở view `uid` (lưu với bộ file `key`): nạp đúng các file đó (bỏ các file khác khỏi cảnh)
    /// rồi khôi phục khi đã nạp xong.
    fn open_view_files(&mut self, key: String, uid: u64) {
        let want = views::key_files(&key);
        let mut ids = Vec::new();
        for entry in &want {
            match self.dir.files.iter().find(|f| views::file_key(&f.name, f.size) == *entry) {
                Some(f) => ids.push(f.id),
                None => {
                    return self.notify(trf!("Không có file {} trong danh sách: không mở được view này", views::key_file_name(entry)), true);
                }
            }
        }
        for f in &self.dir.files {
            if f.part.is_some() && !ids.contains(&f.id) {
                self.dir_actions.push(DirAction::Unload(f.id));
            }
        }
        for id in &ids {
            if let Some(f) = self.dir.file_mut(*id) {
                f.visible = true;
                if f.part.is_none() {
                    self.dir_actions.push(DirAction::Reload(*id));
                }
            }
        }
        self.dir_actions.push(DirAction::VisibilityChanged);
        self.pending_view = Some((key, uid));
    }

    /// Đã nạp đủ file của view đang chờ: khôi phục view (đổi chỉ số nếu thứ tự nạp khác).
    fn finish_pending_view(&mut self) {
        let Some((key, uid)) = self.pending_view.clone() else { return };
        let want = views::key_files(&key);
        let mut now = Vec::new();
        for entry in &want {
            match self.dir.files.iter().find(|f| views::file_key(&f.name, f.size) == *entry) {
                Some(f) => match &f.part {
                    Some(p) => now.push(p.elements.clone()),
                    None => return,
                },
                None => {
                    self.pending_view = None;
                    return;
                }
            }
        }
        if self.dir.loaded().count() != want.len() {
            return;
        }
        self.pending_view = None;
        let Some(v) = self.views.by_file.get(&key).and_then(|l| l.iter().find(|v| v.uid == uid)).cloned() else { return };
        let Some(scene) = &mut self.scene else { return };
        let same_order = self.dir.key().as_deref() == Some(key.as_str());
        v.restore_mapped(&mut self.camera, &mut self.section, scene, &|i| views::remap_index(i, &now), same_order);
        self.restore_view_extras(&v);
        self.notify(trf!("Đã mở view \"{}\"", v.name), false);
    }

    /// Thực hiện thao tác trên dải view.
    fn apply_view_action(&mut self, action: ViewAction, frame: &eframe::Frame, ppp: f32) {
        let Some(key) = self.file_key() else { return };
        let rs = frame.wgpu_render_state();
        match action {
            ViewAction::Save => {
                let Some(scene) = &self.scene else { return };
                let list = self.views.by_file.entry(key.clone()).or_default();
                let n = list.len() + 1;
                let name = (n..).map(|k| format!("View {k}")).find(|nm| !list.iter().any(|v| &v.name == nm)).unwrap_or_default();
                let mut v = SavedView::capture(name.clone(), &self.camera, self.section, scene);
                self.capture_view_extras(&mut v);
                v.thumb = self.render_thumb(&v, rs, ppp);
                let uid = v.uid;
                self.queue_view_image(&v, rs);
                self.views.by_file.entry(key).or_default().push(v);
                self.push_view(uid);
                self.notify(trf!("Đã lưu \"{name}\""; name = name), false);
            }
            ViewAction::Restore(i) => {
                let Some(scene) = &mut self.scene else { return };
                if let Some(v) = self.views.by_file.get(&key).and_then(|l| l.get(i)).cloned() {
                    v.restore(&mut self.camera, &mut self.section, scene);
                    self.restore_view_extras(&v);
                }
            }
            ViewAction::Share(i) => {
                if let Some(v) = self.views.by_file.get(&key).and_then(|l| l.get(i)) {
                    self.share_view(v.server_id, v.name.clone());
                }
            }
            ViewAction::Thumb(i) => {
                // Vẽ ảnh thu nhỏ còn thiếu (view lưu từ lần mở trước).
                let Some(v) = self.views.by_file.get(&key).and_then(|l| l.get(i)).cloned() else { return };
                let thumb = self.render_thumb(&v, rs, ppp);
                if thumb.is_some() && v.image.is_none() {
                    // View cũ chưa có ảnh lưu kèm: chụp luôn để máy khác cũng thấy ảnh.
                    self.queue_view_image(&v, rs);
                }
                if let Some(slot) = self.views.by_file.get_mut(&key).and_then(|l| l.get_mut(i)) {
                    slot.thumb_failed = thumb.is_none();
                    slot.thumb = thumb;
                }
            }
            ViewAction::Update(i) => {
                let Some(scene) = &self.scene else { return };
                let Some(old) = self.views.by_file.get(&key).and_then(|l| l.get(i)).cloned() else { return };
                if !self.can_edit_shared(old.author_id) {
                    return self.notify(tr("Chỉ người tạo view hoặc người Sửa mới cập nhật được"), true);
                }
                let mut v = SavedView::capture(old.name.clone(), &self.camera, self.section, scene);
                self.capture_view_extras(&mut v);
                v.thumb = self.render_thumb(&v, rs, ppp);
                (v.uid, v.server_id, v.author, v.author_id) = (old.uid, old.server_id, old.author.clone(), old.author_id);
                self.queue_view_image(&v, rs);
                if let (Some(id), Some(rs)) = (old.thumb, rs) {
                    GpuScene::free_thumbnail(rs, id);
                }
                if let Some(slot) = self.views.by_file.get_mut(&key).and_then(|l| l.get_mut(i)) {
                    *slot = v;
                }
                self.push_view(old.uid);
                self.notify(trf!("Đã cập nhật \"{}\"", old.name), false);
            }
            ViewAction::Delete(i) => {
                let author = self.views.by_file.get(&key).and_then(|l| l.get(i)).map(|v| v.author_id);
                if author.is_some_and(|a| !self.can_edit_shared(a)) {
                    return self.notify(tr("Chỉ người tạo view hoặc người Sửa mới xoá được"), true);
                }
                if let Some(list) = self.views.by_file.get_mut(&key) {
                    if i < list.len() {
                        let v = list.remove(i);
                        if let (Some(id), Some(rs)) = (v.thumb, rs) {
                            GpuScene::free_thumbnail(rs, id);
                        }
                        self.push_delete(v.server_id);
                    }
                }
            }
            ViewAction::ProjectImage(i) => {
                let Some(v) = self.views.by_file.get(&key).and_then(|l| l.get(i)).cloned() else { return };
                let project = self.server.settings.project;
                if let Some(c) = self.capture_view(&v, rs, PROJECT_IMAGE) {
                    self.project_capture = Some((project, c));
                    self.notify(tr("Đang lưu ảnh dự án…"), false);
                }
            }
            ViewAction::Rename(i, name) => {
                let author = self.views.by_file.get(&key).and_then(|l| l.get(i)).map(|v| v.author_id);
                if author.is_some_and(|a| !self.can_edit_shared(a)) {
                    return self.notify(tr("Chỉ người tạo view hoặc người Sửa mới đổi tên được"), true);
                }
                if let Some(v) = self.views.by_file.get_mut(&key).and_then(|l| l.get_mut(i)) {
                    v.name = name;
                    let uid = v.uid;
                    self.push_view(uid);
                }
            }
        }
    }

    /// Chụp view `v` thành ảnh (đọc từ GPU về), cho ảnh đại diện dự án.
    fn capture_view(&mut self, v: &SavedView, rs: Option<&egui_wgpu::RenderState>, size: [u32; 2]) -> Option<crate::gpu::Capture> {
        let (Some(gpu), Some(rs), Some(scene)) = (&mut self.gpu, rs, &mut self.scene) else { return None };
        let current = SavedView::capture(String::new(), &self.camera, self.section, scene);
        let mut cam = self.camera.clone();
        let mut section = self.section;
        v.restore(&mut cam, &mut section, scene);
        if let Some(state) = scene.take_state_update() {
            gpu.write_state(&rs.queue, &state);
        }
        let g = make_globals(&cam, &section, size[0] as f32 / size[1] as f32);
        let c = gpu.capture(rs, size, &g, self.prefs.background.rgba());
        let (mut c2, mut s2) = (self.camera.clone(), self.section);
        current.restore(&mut c2, &mut s2, scene);
        Some(c)
    }

    /// Chụp ảnh nhỏ lưu kèm view `v` (đọc từ GPU về ở các khung hình sau).
    fn queue_view_image(&mut self, v: &SavedView, rs: Option<&egui_wgpu::RenderState>) {
        if self.view_captures.iter().any(|(u, _)| *u == v.uid) {
            return;
        }
        if let Some(c) = self.capture_view(v, rs, views::IMAGE_SIZE) {
            self.view_captures.push((v.uid, c));
        }
    }

    /// Ảnh lưu kèm view đọc xong: nén JPEG, gắn vào view và gửi lên server (nếu được sửa view).
    fn poll_view_captures(&mut self, frame: &eframe::Frame) {
        let Some(rs) = frame.wgpu_render_state() else { return };
        let mut done = Vec::new();
        self.view_captures.retain(|(uid, c)| match c.try_take(&rs.device) {
            Some(rgba) => {
                done.push((*uid, views::encode_image(&rgba, c.size())));
                false
            }
            None => true,
        });
        for (uid, image) in done {
            let Some(image) = image else { continue };
            let Some(v) = self.views.by_file.values_mut().flatten().find(|v| v.uid == uid) else { continue };
            v.image = Some(image);
            let author = v.author_id;
            if self.can_edit_shared(author) {
                self.push_view(uid);
            }
        }
    }

    /// Ảnh đang đọc từ GPU xong thì nén PNG và gửi lên server.
    fn poll_project_capture(&mut self, frame: &eframe::Frame) {
        let Some((project, c)) = &self.project_capture else { return };
        let Some(rs) = frame.wgpu_render_state() else { return };
        let Some(rgba) = c.try_take(&rs.device) else {
            return;
        };
        let (project, size) = (*project, c.size());
        self.project_capture = None;
        match encode_png(&rgba, size) {
            Ok(png) => self.io.put_project_image(&self.server.settings, project, png),
            Err(e) => self.notify(trf!("Không tạo được ảnh: {e}"; e = e), true),
        }
    }

    /// Vẽ ảnh thu nhỏ cho view `v`: tạm áp trạng thái ẩn/hiện của view, vẽ, rồi trả lại như cũ.
    fn render_thumb(&mut self, v: &SavedView, rs: Option<&egui_wgpu::RenderState>, ppp: f32) -> Option<egui::TextureId> {
        let (Some(gpu), Some(rs), Some(scene)) = (&mut self.gpu, rs, &mut self.scene) else { return None };
        let current = SavedView::capture(String::new(), &self.camera, self.section, scene);
        let mut cam = self.camera.clone();
        let mut section = self.section;
        v.restore(&mut cam, &mut section, scene);
        // View không tô màu theo trạng thái: vẽ ảnh với màu gốc (bỏ tạm lớp tô màu đang bật).
        let view_status = v.site.is_some_and(|s| s.status);
        let saved_overlay = if view_status { None } else { scene.overlay.take() };
        if saved_overlay.is_some() {
            scene.touch();
        }
        if let Some(state) = scene.take_state_update() {
            gpu.write_state(&rs.queue, &state);
        }
        let aspect = views::THUMB.x / views::THUMB.y;
        let g = make_globals(&cam, &section, aspect);
        let size = [(views::THUMB.x * ppp * 1.5) as u32, (views::THUMB.y * ppp * 1.5) as u32];
        let id = gpu.render_thumbnail(rs, size, &g, self.prefs.background.rgba());
        // Trả lại trạng thái hiện tại (khung hình chính sẽ ghi lại texture trạng thái).
        let (mut c2, mut s2) = (self.camera.clone(), self.section);
        if saved_overlay.is_some() {
            scene.overlay = saved_overlay;
            scene.touch();
        }
        current.restore(&mut c2, &mut s2, scene);
        Some(id)
    }

    /// Nội dung menu chuột phải. Trả về lệnh được chọn.
    fn context_menu(&mut self, ui: &mut egui::Ui) -> Option<Cmd> {
        let mut cmd = None;
        let Some(scene) = &self.scene else {
            ui.weak(tr("Chưa mở mô hình."));
            return None;
        };
        let target = self.context.unwrap_or(ContextTarget { element: None, point: Vec3::ZERO, normal: Vec3::Z, picked: false });
        let mut color_cmd = None;
        let has_colors = !scene.element_colors.is_empty() || !self.type_colors.is_empty();
        let can_mark = self.can_mark_site();
        let mut site_cmd = None;
        ui.set_min_width(270.0);
        let mut item = |ui: &mut egui::Ui, text: &str, c: Cmd| {
            if ui.button(crate::icons::rich(text)).clicked() {
                cmd = Some(c);
                ui.close();
            }
        };
        // Chọn nhiều: chỉ có lệnh cho cả lựa chọn (không có lệnh cho riêng một phần tử).
        let multi = target.element.filter(|e| scene.multi_selection() && scene.is_selected(*e));
        if let Some(e) = multi {
            let sel = scene.selection_elements();
            // Đếm như bảng thuộc tính: chỉ cấu kiện có hình (không tính cụm / tầng).
            let n = sel.iter().filter(|&&e| scene.model.element(e).has_geometry).count();
            ui.label(egui::RichText::new(trf!("{n} cấu kiện đang chọn"; n = n)).strong());
            item(ui, tr("🎯 Chỉ hiện các phần tử đang chọn"), Cmd::IsolateSelection);
            item(ui, tr("🙈 Ẩn các phần tử đang chọn"), Cmd::HideSelection);
            item(ui, tr("🔍 Phóng tới lựa chọn"), Cmd::FitSelection);
            item(ui, tr("👻 Làm trong suốt các phần tử đang chọn"), Cmd::GhostSelection);
            item(ui, tr("📊 Xuất Excel các phần tử đang chọn…"), Cmd::ExportSelection);
            item(ui, tr("📝 Thêm ghi chú cho các phần tử đang chọn…"), Cmd::AddNoteSelection(e, target.point));
            if can_mark {
                let roots = self.selection_roots();
                ui.menu_button(crate::icons::rich(tr("🏗 Trạng thái lắp dựng")), |ui| {
                    erection_menu(ui, &self.site.date, self.site.colors, roots, &mut site_cmd);
                });
            }
            ui.separator();
            let first = sel.first().copied().unwrap_or(e);
            let edit = color_menu(ui, tr("🎨 Màu và trong suốt"), scene.custom_color(first), scene.element_transparency.get(&first).copied());
            if let Some(c) = edit.color {
                color_cmd = Some(Cmd::ColorSelection(c));
            }
            if let Some(t) = edit.transparency {
                color_cmd = Some(Cmd::AlphaSelection(t));
            }
            ui.separator();
        }
        if let Some(e) = target.element.filter(|_| multi.is_none()) {
            let el = scene.model.element(e);
            ui.label(egui::RichText::new(el.label()).strong());
            ui.weak(&el.ifc_type);
            ui.separator();
            item(ui, tr("🎯 Chỉ hiện phần tử này"), Cmd::Isolate(e));
            item(ui, tr("🙈 Ẩn phần tử này"), Cmd::Hide(e));
            item(ui, tr("🔍 Phóng tới phần tử này"), Cmd::Fit(e));
            ui.separator();
            if target.picked {
                item(ui, tr("✂ Cắt tại mặt vừa bấm"), Cmd::Section(SectionMode::from_pick(target.point, target.normal)));
                item(
                    ui,
                    tr("✂ Cắt ngang tại cao độ này"),
                    Cmd::Section(SectionMode::Plane { axis: Axis::Z, offset: target.point.z, flip: false }),
                );
            }
            item(ui, tr("✂ Hộp cắt quanh phần tử"), Cmd::BoxAround(e));
            ui.separator();
            if ui.button(crate::icons::rich(tr("📋 Sao chép GlobalId"))).clicked() {
                ui.ctx().copy_text(el.global_id.clone());
                ui.close();
            }
            item(ui, tr("📊 Xuất Excel phần tử này…"), Cmd::ExportSelection);
            ui.separator();
            item(ui, tr("📝 Thêm ghi chú…"), Cmd::AddNote(e, target.point));
            if can_mark {
                ui.menu_button(crate::icons::rich(tr("🏗 Trạng thái lắp dựng")), |ui| {
                    erection_menu(ui, &self.site.date, self.site.colors, vec![e], &mut site_cmd);
                });
            }
            ui.separator();
            let own = scene.element_colors.get(&e).copied();
            let own_t = scene.element_transparency.get(&e).copied();
            let edit = color_menu(ui, tr("🎨 Màu và trong suốt"), own, own_t);
            if let Some(c) = edit.color {
                color_cmd = Some(Cmd::ColorElement(e, c));
            }
            if let Some(t) = edit.transparency {
                color_cmd = Some(Cmd::AlphaElement(e, t));
            }
            ui.separator();
        }
        if has_colors {
            item(ui, tr("🎨 Bỏ màu tuỳ chỉnh (phần tử, loại)"), Cmd::ClearColors);
        }
        if scene.any_ghost() {
            item(ui, tr("👻 Bỏ trong suốt tất cả"), Cmd::ClearGhost);
        }
        item(ui, tr("👁 Hiện tất cả"), Cmd::ShowAll);
        item(ui, tr("🔍 Xem toàn bộ mô hình"), Cmd::FitAll);
        if self.section != SectionMode::Off {
            item(ui, tr("✂ Tắt mặt cắt"), Cmd::SectionOff);
        }
        item(ui, tr("📷 Lưu view này"), Cmd::SaveView);
        if !scene.geometry.grid_lines.is_empty() {
            ui.separator();
            ui.menu_button(crate::icons::rich(tr("▦ Cao độ lưới trục")), |ui| {
                crate::grid::level_menu(ui, scene, &mut self.grid_levels, &mut self.prefs.show_grid);
            });
        }
        color_cmd.or(site_cmd).or(cmd)
    }

    fn run_cmd(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Erection(list, stage) => {
                self.mark_site(&list, stage);
                return;
            }
            Cmd::FitSelection => {
                self.fit_view();
                return;
            }
            Cmd::ClearColors => {
                self.type_colors.clear();
                if let Some(scene) = &mut self.scene {
                    scene.element_colors.clear();
                }
                self.apply_type_colors();
                return;
            }
            Cmd::Fit(e) => {
                self.set_selection(Some(e));
                self.fit_view();
                return;
            }
            Cmd::FitAll => {
                self.set_selection(None);
                self.fit_view();
                return;
            }
            Cmd::ExportSelection => {
                self.export.choice.scope = Scope::Selection;
                self.show_left = true;
                self.left_tab = LeftTab::Export;
                return;
            }
            Cmd::SaveView => {
                self.left_tab = LeftTab::Views;
                self.show_left = true;
                self.view_action = Some(ViewAction::Save);
                return;
            }
            Cmd::SectionOff => {
                self.section = SectionMode::Off;
                return;
            }
            Cmd::AddNote(e, p) => {
                self.note_editor.new_for(vec![(e, p)]);
                return;
            }
            Cmd::AddNoteSelection(e, p) => {
                let Some(scene) = &self.scene else { return };
                // Một ghi chú cho mỗi mục được chọn (cấu kiện hoặc cả assembly), không phải
                // cho từng phần tử con của assembly.
                let mut targets = vec![(e, p)];
                for x in scene.selection_roots() {
                    let b = scene.bounds_of(x);
                    if x != e && b.is_valid() {
                        // Chỉ vào giữa mặt trên của hộp bao (dầm, cột: dễ thấy mũi tên).
                        let c = b.center();
                        targets.push((x, Vec3::new(c[0], c[1], b.max[2])));
                    }
                }
                self.note_editor.new_for(targets);
                return;
            }
            Cmd::ClearGhost => {
                self.type_transparency.clear();
                if let Some(scene) = &mut self.scene {
                    scene.clear_transparency();
                }
                for f in &mut self.dir.files {
                    f.transparency = None;
                }
                for f in &mut self.dir.folders {
                    f.transparency = None;
                }
                self.dir_actions.push(DirAction::ColorsChanged);
                return;
            }
            Cmd::Section(s) => {
                self.section = s;
                self.open_section_panel = true;
                return;
            }
            _ => {}
        }
        let Some(scene) = &mut self.scene else { return };
        match cmd {
            Cmd::Isolate(e) => scene.isolate(e),
            Cmd::Hide(e) => {
                scene.hidden_elements.insert(e);
                scene.select(None);
                scene.touch();
            }
            Cmd::BoxAround(e) => {
                let b = scene.bounds_of(e);
                if b.is_valid() {
                    let pad = (Vec3::from(b.size()).length() * 0.05).max(0.05);
                    self.section = SectionMode::Box {
                        min: (Vec3::from(b.min) - Vec3::splat(pad)).to_array(),
                        max: (Vec3::from(b.max) + Vec3::splat(pad)).to_array(),
                    };
                    self.open_section_panel = true;
                }
            }
            Cmd::ShowAll => scene.show_all(),
            Cmd::AlphaElement(e, a) => {
                for t in scene.model.descendants(e) {
                    match a {
                        Some(a) => scene.element_transparency.insert(t, a),
                        None => scene.element_transparency.remove(&t),
                    };
                }
                scene.touch();
            }
            Cmd::IsolateSelection => {
                scene.isolated = Some(scene.selection_elements().into_iter().collect());
                scene.touch();
            }
            Cmd::HideSelection => {
                scene.hidden_elements.extend(scene.selection_elements());
                scene.select(None);
                scene.touch();
            }
            Cmd::GhostSelection => {
                for e in scene.selection_elements() {
                    scene.element_transparency.insert(e, GHOST);
                }
                scene.select(None);
                scene.touch();
            }
            // Màu áp cho cả phần tử con (cụm lắp ghép Tekla: dầm + bản mã + bu lông).
            Cmd::ColorElement(e, c) => {
                for t in scene.model.descendants(e) {
                    match c {
                        Some(c) => scene.element_colors.insert(t, c),
                        None => scene.element_colors.remove(&t),
                    };
                }
                scene.touch();
            }
            Cmd::ColorSelection(c) => {
                for s in scene.selection_elements() {
                    for t in scene.model.descendants(s) {
                        match c {
                            Some(c) => scene.element_colors.insert(t, c),
                            None => scene.element_colors.remove(&t),
                        };
                    }
                }
                scene.touch();
            }
            Cmd::AlphaSelection(a) => {
                for s in scene.selection_elements() {
                    for t in scene.model.descendants(s) {
                        match a {
                            Some(a) => scene.element_transparency.insert(t, a),
                            None => scene.element_transparency.remove(&t),
                        };
                    }
                }
                scene.touch();
            }
            _ => {}
        }
    }

    fn pick_at(&self, ndc: GVec2, aspect: f32) -> Option<crate::picking::Hit> {
        pick_scene(self.scene.as_ref()?, &self.camera, &self.section, ndc, aspect)
    }

    fn globals(&self, aspect: f32) -> Globals {
        let g = make_globals(&self.camera, &self.section, aspect);
        g
    }

    /// Cao độ gốc toạ độ của cảnh (m), để đổi z cảnh sang cao độ thật.
    fn z0(&self) -> f64 {
        self.scene.as_ref().map_or(0.0, |s| s.geometry.origin[2])
    }
}

/// Chọn đối tượng dưới điểm `ndc`. Phần tử trong suốt cho bấm xuyên qua; chỉ trúng chúng khi
/// phía sau không còn gì.
/// Độ trong suốt khi bấm "Làm trong suốt" (%).
pub(crate) const GHOST: u8 = 75;

/// Chọn phần tử bằng khung: `crossing` = chạm khung là chọn, ngược lại phải nằm trọn trong
/// khung. Hộp bao chỉ dùng để loại nhanh; quyết định cuối cùng theo đúng các tam giác của
/// phần tử (hộp bao của dầm xiên, giằng chéo lớn hơn nhiều so với hình thật). Phần bị mặt
/// cắt bỏ đi không tính.
fn box_pick(scene: &Scene, vp: &glam::Mat4, viewport: Rect, sel: Rect, crossing: bool, clip: &crate::section::ClipPlanes) -> Vec<ifc_core::ElementIndex> {
    let to_screen = |p: Vec3| -> Option<Pos2> {
        let c = *vp * p.extend(1.0);
        if c.w <= 1e-6 {
            return None;
        }
        let n = c.truncate() / c.w;
        Some(Pos2::new(
            viewport.left() + (n.x + 1.0) * 0.5 * viewport.width(),
            viewport.top() + (1.0 - n.y) * 0.5 * viewport.height(),
        ))
    };
    let no_clip = clip.planes.is_empty();
    let mut out = Vec::new();
    for (i, b) in scene.geometry.element_bounds.iter().enumerate() {
        let e = i as ifc_core::ElementIndex;
        if !b.is_valid() || !scene.is_visible(e) || scene.transparency_of(e) >= 50 {
            continue;
        }
        let (lo, hi) = (Vec3::from(b.min), Vec3::from(b.max));
        let mut r = Rect::NOTHING;
        let mut behind = false;
        for k in 0..8 {
            let p = Vec3::new(
                if k & 1 == 0 { lo.x } else { hi.x },
                if k & 2 == 0 { lo.y } else { hi.y },
                if k & 4 == 0 { lo.z } else { hi.z },
            );
            match to_screen(p) {
                Some(s) => r.extend_with(s),
                None => behind = true,
            }
        }
        // Loại nhanh / nhận nhanh theo hộp bao.
        if !behind && !r.intersects(sel) {
            continue;
        }
        if !behind && no_clip && sel.contains_rect(r) {
            out.push(e);
            continue;
        }
        let hit = if crossing {
            scene.pick.any_triangle(&scene.geometry, e, |t| {
                if !no_clip && !t.iter().any(|&p| clip.keeps(p)) {
                    return false;
                }
                match (to_screen(t[0]), to_screen(t[1]), to_screen(t[2])) {
                    (Some(a), Some(b), Some(c)) => triangle_hits_rect([a, b, c], sel),
                    _ => false,
                }
            })
        } else {
            // Nằm trọn: mọi đỉnh còn lại (không bị cắt) đều ở trước camera và trong khung.
            let mut any = false;
            let outside = scene.pick.any_triangle(&scene.geometry, e, |t| {
                t.iter().any(|&p| {
                    if !no_clip && !clip.keeps(p) {
                        return false;
                    }
                    any = true;
                    !to_screen(p).is_some_and(|s| sel.contains(s))
                })
            });
            any && !outside
        };
        if hit {
            out.push(e);
        }
    }
    out
}

/// Tam giác (toạ độ màn hình) có chạm hình chữ nhật không.
fn triangle_hits_rect(t: [Pos2; 3], r: Rect) -> bool {
    if t.iter().any(|&p| r.contains(p)) {
        return true;
    }
    let tb = Rect::from_points(&t);
    if !tb.intersects(r) {
        return false;
    }
    let cross = |o: Pos2, a: Pos2, b: Pos2| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    // Một góc khung nằm trong tam giác.
    let inside = |p: Pos2| {
        let (d1, d2, d3) = (cross(t[0], t[1], p), cross(t[1], t[2], p), cross(t[2], t[0], p));
        let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
        let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
        !(neg && pos)
    };
    if corners.iter().any(|&c| inside(c)) {
        return true;
    }
    // Cạnh tam giác cắt cạnh khung.
    let seg = |p1: Pos2, p2: Pos2, q1: Pos2, q2: Pos2| {
        let d1 = cross(q1, q2, p1);
        let d2 = cross(q1, q2, p2);
        let d3 = cross(p1, p2, q1);
        let d4 = cross(p1, p2, q2);
        (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0)
    };
    (0..3).any(|i| (0..4).any(|j| seg(t[i], t[(i + 1) % 3], corners[j], corners[(j + 1) % 4])))
}

fn pick_scene(scene: &Scene, camera: &OrbitCamera, section: &SectionMode, ndc: GVec2, aspect: f32) -> Option<crate::picking::Hit> {
    let ray = camera.ray(ndc, aspect);
    let planes = section.planes();
    let solid = |e| scene.is_visible(e) && (scene.selected_owner(e).is_some() || scene.transparency_of(e) < 50);
    scene
        .pick
        .pick(&scene.geometry, ray, solid, &planes)
        .or_else(|| scene.pick.pick(&scene.geometry, ray, |e| scene.is_visible(e), &planes))
}

fn make_globals(camera: &OrbitCamera, section: &SectionMode, aspect: f32) -> Globals {
    let clip = section.planes();
    let mut planes = [[0.0f32; 4]; MAX_PLANES];
    for (i, p) in clip.planes.iter().take(MAX_PLANES).enumerate() {
        planes[i] = p.to_array();
    }
    Globals {
        view_proj: camera.view_proj(aspect).to_cols_array_2d(),
        eye: camera.light_eye().extend(1.0).to_array(),
        planes,
        params: [clip.planes.len().min(MAX_PLANES) as u32, 0, 0, 0],
        highlight: HIGHLIGHT,
    }
}


/// Trục toạ độ nhỏ ở góc dưới trái.
fn draw_axes(painter: &egui::Painter, rect: Rect, cam: &OrbitCamera, _aspect: f32) {
    let view = cam.view();
    let origin = Pos2::new(rect.left() + 40.0, rect.bottom() - 40.0);
    for (axis, color, label) in [
        (Vec3::X, egui::Color32::from_rgb(220, 60, 60), "X"),
        (Vec3::Y, egui::Color32::from_rgb(60, 170, 60), "Y"),
        (Vec3::Z, egui::Color32::from_rgb(60, 90, 220), "Z"),
    ] {
        let d = view.transform_vector3(axis);
        let end = origin + Vec2::new(d.x, -d.y) * 28.0;
        painter.line_segment([origin, end], egui::Stroke::new(2.0, color));
        painter.text(end, egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(13.0), color);
    }
}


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

/// Các mục của menu "Trạng thái lắp dựng" (ngày: ngày đang chọn trong tab Công trường).
fn erection_menu(ui: &mut egui::Ui, date: &str, colors: [[u8; 3]; 3], list: Vec<ifc_core::ElementIndex>, cmd: &mut Option<Cmd>) {
    ui.weak(trf!("Ngày {}", crate::site::show_date(date)));
    for s in api_types::Stage::ALL {
        let c = colors[s as usize];
        if ui.button(egui::RichText::new(format!("● {}", tr(s.label()))).color(egui::Color32::from_rgb(c[0], c[1], c[2]))).clicked() {
            *cmd = Some(Cmd::Erection(list.clone(), Some(s)));
            ui.close();
        }
    }
    if ui.button(tr("Bỏ trạng thái")).clicked() {
        *cmd = Some(Cmd::Erection(list, None));
        ui.close();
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


impl ViewerApp {
    /// Khoá "lần mở gần nhất" của dự án `id` (âm: dự án chỉ trong máy).
    pub(crate) fn recent_key(&self, id: i64) -> String {
        let user = self.server.me.as_ref().map(|m| m.user.username.as_str()).unwrap_or("");
        format!("{}|{}|{}", self.server.settings.base_url, user, id)
    }

    /// Ghi lại lúc mở dự án `id`.
    pub(crate) fn touch_recent(&mut self, id: i64) {
        let k = self.recent_key(id);
        self.recent_projects.insert(k, crate::bcf::now());
    }

    /// Lần mở gần nhất của dự án `id` (0: chưa mở trên máy / trình duyệt này).
    pub(crate) fn last_opened(&self, id: i64) -> i64 {
        self.recent_projects.get(&self.recent_key(id)).copied().unwrap_or(0)
    }

    fn session_key(&self) -> Option<String> {
        let s = &self.server.settings;
        if !s.accounts || s.project == 0 {
            return None;
        }
        let user = self.server.me.as_ref().map(|m| m.user.username.as_str()).unwrap_or("");
        Some(format!("{}|{}|{}", s.base_url, user, s.project))
    }

    /// Ghi nhớ file đang nạp và góc camera của dự án đang xem (chỉ khi đang trong dự án).
    pub(crate) fn remember_session(&mut self) {
        if !self.server.in_project || self.restoring.is_some() {
            return;
        }
        let Some(key) = self.session_key() else { return };
        let files: Vec<String> = self.dir.loaded().filter_map(|f| f.remote.clone()).collect();
        if files.is_empty() {
            self.sessions.remove(&key);
            return;
        }
        let camera = self.scene.as_ref().map(|_| crate::views::CameraState::of(&self.camera));
        self.sessions.insert(key, ProjectSession { files, camera });
    }

    /// Mở dự án: chuẩn bị nạp lại phiên trước (chờ danh sách file của dự án).
    pub(crate) fn prepare_restore(&mut self, switching: bool) {
        self.restoring = None;
        if !switching && self.dir.loaded().next().is_some() {
            // Quay lại đúng dự án đang có mô hình: giữ nguyên.
            return;
        }
        if let Some(s) = self.session_key().and_then(|k| self.sessions.get(&k).cloned()) {
            self.restoring = Some((s, false));
        }
    }

    /// Danh sách file đã về: nạp các file của phiên trước còn trên NAS.
    fn start_restore(&mut self) {
        let Some((session, started)) = &mut self.restoring else { return };
        if *started {
            return;
        }
        *started = true;
        let ids: Vec<u64> = session
            .files
            .iter()
            .filter_map(|k| self.dir.files.iter().find(|f| f.remote.as_deref() == Some(k.as_str()) && f.part.is_none()).map(|f| f.id))
            .collect();
        if ids.is_empty() {
            self.restoring = None;
            return;
        }
        session.files.retain(|k| self.dir.files.iter().any(|f| f.remote.as_deref() == Some(k.as_str())));
        for id in ids {
            self.dir_actions.push(crate::directory::DirAction::Reload(id));
        }
    }

    // -------------------------------------------------------------------
    // Kho dữ liệu trong máy và chế độ offline (bản desktop)
    // -------------------------------------------------------------------

    /// Trạng thái các file trong kho của cảnh đang xem.
    fn local_files_state(&self) -> Vec<LocalFileState> {
        self.dir
            .files
            .iter()
            .filter_map(|f| {
                Some(LocalFileState {
                    stored: f.stored.clone()?,
                    name: f.name.clone(),
                    label: f.label.clone(),
                    folder: f.folder,
                    color: f.color,
                    transparency: f.transparency,
                    visible: f.visible,
                    loaded: f.part.is_some(),
                })
            })
            .collect()
    }

    /// Ghi danh sách file của dự án trong máy đang mở vào kho.
    pub(crate) fn save_local_project(&mut self) {
        let (Some(p), Some(uid)) = (self.server.local_project.clone(), self.server.me.as_ref().map(|m| m.user.id)) else { return };
        let files = self.local_files_state();
        self.store.save_local_project_files(&self.server.settings.base_url, uid, p.id, &files);
        if !self.layout_key.is_empty() {
            self.layouts.insert(self.layout_key.clone(), self.dir.layout());
        }
    }

    /// Mở một dự án trong máy: cảnh chỉ gồm các file của nó.
    pub(crate) fn open_local_project(&mut self, p: crate::store::LocalProject) {
        let Some(uid) = self.server.me.as_ref().map(|m| m.user.id) else { return };
        self.touch_recent(-p.id);
        self.leave_scene();
        self.server.in_project = false;
        self.server.local_project = Some(p.clone());
        self.switch_layout(format!("u{uid}-lp{}", p.id));
        let files: Vec<LocalFileState> = self.store.local_project_files(&self.server.settings.base_url, uid, p.id);
        self.restore_local_files(files);
        self.show_left = true;
        self.left_tab = LeftTab::Directory;
    }

    /// Bỏ mọi mô hình đang xem (trước khi mở dự án khác / về danh sách).
    pub(crate) fn leave_scene(&mut self) {
        if self.server.local_project.is_some() {
            self.save_local_project();
            self.store.gc_local();
        }
        self.server.local_project = None;
        let all: Vec<u64> = self.dir.files.iter().map(|f| f.id).collect();
        if !all.is_empty() {
            self.dir_actions.push(DirAction::Delete(all));
        }
    }

    /// Đưa các file trong máy (đã chép vào kho) của lần chạy trước vào tab Directory.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    fn restore_local_files(&mut self, list: Vec<LocalFileState>) {
        for s in list {
            let Some(entry) = self.store.local_entry(&s.stored) else { continue };
            let id = self.dir.new_id();
            let mut f = ModelFile::remote_unloaded(id, String::new(), s.name, entry.size as usize);
            f.remote = None;
            f.stored = Some(s.stored);
            f.label = s.label;
            f.folder = s.folder.filter(|fo| self.dir.folders.iter().any(|x| x.id == *fo));
            f.color = s.color;
            f.transparency = s.transparency;
            f.visible = s.visible;
            self.dir.files.push(f);
            if s.loaded {
                self.dir_actions.push(DirAction::Reload(id));
            }
        }
    }

    /// Mở file NAS `key`: dùng bản trong máy nếu còn mới (hoặc khi offline), ngược lại tải về.
    pub(crate) fn open_remote(&mut self, key: &str, add: bool, folder: Option<u64>) {
        let (settings, path) = self.server.settings.for_remote(key);
        let project = settings.accounts.then_some(settings.project);
        if let Some(entry) = self.store.remote_entry(&settings.base_url, project, path) {
            let same_project = !settings.accounts || settings.project == self.server.settings.project;
            let listed = self.server.files.iter().find(|f| f.path == path).filter(|_| same_project);
            let fresh = self.server.offline || entry.pending_upload || listed.is_some_and(|f| entry.matches(f));
            if fresh {
                if let Some(bytes) = self.store.read_remote(&settings.base_url, project, path) {
                    let name = path.rsplit('/').next().unwrap_or(path).to_owned();
                    let ctx = self.egui_ctx.clone();
                    self.open_bytes(name, bytes, Some(key.to_owned()), add, folder, &ctx);
                    return;
                }
            }
        }
        if self.server.offline {
            self.notify(trf!("Chưa có bản trong máy của {path}: cần kết nối server để tải về"; path = path), true);
            return;
        }
        self.server.busy = true;
        self.io.download(&settings, path, add, folder);
    }

    /// Vừa tải file NAS `key` về: giữ một bản trong kho (kèm kích thước / ngày sửa trên NAS).
    fn keep_remote_copy(&mut self, key: &str, bytes: &[u8]) {
        if !self.store.enabled() || self.server.offline {
            return;
        }
        let (settings, path) = self.server.settings.for_remote(key);
        let project = settings.accounts.then_some(settings.project);
        let same_project = !settings.accounts || settings.project == self.server.settings.project;
        let server = self.server.files.iter().find(|f| f.path == path).filter(|_| same_project).map(|f| (f.size, f.modified));
        if let Some(e) = self.store.remote_entry(&settings.base_url, project, path) {
            if e.pending_upload {
                return;
            }
        }
        self.store.put_remote(&settings.base_url, project, path, bytes, server, false);
    }

    /// Không tới được server: dùng tài khoản và file đã lưu trong máy (nếu có). Trả về true khi
    /// đã vào chế độ offline.
    pub(crate) fn go_offline(&mut self) -> bool {
        let base = self.server.settings.base_url.clone();
        let Some(acc) = self.store.account(&base) else { return false };
        let first = !self.server.offline;
        self.server.offline = true;
        self.server.busy = false;
        self.server.info_checked = true;
        self.server.me_checked = true;
        self.server.settings.accounts = true;
        self.server.me = Some(acc.me);
        self.server.projects = acc.projects;
        self.cache_queue.clear();
        self.cache_busy = false;
        if first {
            self.notify(tr("Không kết nối được server: đang dùng bản trong máy (offline)"), true);
        }
        if self.server.in_project {
            self.files_from_store();
        }
        true
    }

    /// Danh sách file của dự án lấy từ kho (khi offline).
    fn files_from_store(&mut self) {
        let s = &self.server.settings;
        let project = s.accounts.then_some(s.project);
        let entries = self.store.remote_entries(&s.base_url, project);
        self.server.files = entries
            .iter()
            .map(|e| api_types::FileEntry {
                path: e.path.clone(),
                name: e.name.clone(),
                size: e.server_size.unwrap_or(e.size),
                modified: e.server_modified,
            })
            .collect();
        let listed: Vec<(String, String, usize)> =
            self.server.files.iter().map(|f| (crate::io::remote_key(s, &f.path), f.name.clone(), f.size as usize)).collect();
        let (accounts, project) = (s.accounts, s.project);
        self.dir.sync_remote(&listed, |k| {
            let p = crate::io::split_remote(k).0;
            if accounts { p == Some(project) } else { p.is_none() }
        });
        self.server.busy = false;
        self.start_restore();
    }

    /// Có danh sách file mới từ NAS: dọn bản trong máy của file đã bị xoá, gửi file import lúc
    /// offline, và tải về các file đã đổi nếu dự án được ghim offline.
    fn sync_store(&mut self) {
        if !self.store.enabled() {
            return;
        }
        let s = self.server.settings.clone();
        let project = s.accounts.then_some(s.project);
        // File chờ tải lên trùng tên với file đã có trên NAS (người khác vừa thêm): giữ bản trong
        // máy, báo người dùng thay vì ghi đè.
        for e in self.store.remote_entries(&s.base_url, project).into_iter().filter(|e| e.pending_upload) {
            if self.server.files.iter().any(|f| f.path == e.path) {
                self.notify(trf!("{path} đã có trên server: bản import lúc offline chưa được tải lên (vẫn giữ trong máy)"; path = e.path), true);
                continue;
            }
            if !self.can_write_remote() {
                continue;
            }
            if let Some(bytes) = self.store.read_remote(&s.base_url, project, &e.path) {
                self.notify(trf!("Đang tải lên server file import lúc offline: {path}"; path = e.path), false);
                self.server.busy = true;
                self.io.upload(&s, &e.path, bytes, false, None);
            }
        }
        let listed = self.server.files.clone();
        self.store.prune_remote(&s.base_url, project, &listed);
        if s.accounts && self.store.pinned(&s.base_url, s.project) {
            for f in &listed {
                let fresh = self.store.remote_entry(&s.base_url, project, &f.path).is_some_and(|e| e.matches(f));
                let key = crate::io::remote_key(&s, &f.path);
                if !fresh && !self.cache_queue.contains(&key) {
                    self.cache_queue.push_back(key);
                }
            }
            self.pump_cache();
        }
    }

    /// Tải file kế tiếp của dự án ghim về kho.
    fn pump_cache(&mut self) {
        if self.cache_busy || self.server.offline {
            return;
        }
        if let Some(key) = self.cache_queue.pop_front() {
            self.cache_busy = true;
            let (settings, path) = self.server.settings.for_remote(&key);
            self.io.fetch_to_store(&settings, path);
        }
    }

    /// Ghim / bỏ ghim dự án đang mở: giữ bản mới nhất của mọi file trong máy.
    pub(crate) fn set_pinned(&mut self, on: bool) {
        let s = self.server.settings.clone();
        self.store.set_pinned(&s.base_url, s.project, on);
        if on {
            self.sync_store();
        } else {
            self.cache_queue.clear();
        }
    }

    /// Xoá bản trong máy của dự án đang mở.
    pub(crate) fn clear_project_store(&mut self) {
        let s = self.server.settings.clone();
        let pending = self.store.remote_entries(&s.base_url, Some(s.project)).iter().filter(|e| e.pending_upload).count();
        if pending > 0 {
            self.notify(trf!("Còn {n} file import lúc offline chưa tải lên server: chưa xoá"; n = pending), true);
            return;
        }
        let queued = self.outbox_len();
        if queued > 0 {
            self.notify(trf!("Còn {n} thay đổi lúc offline chưa gửi lên server: chưa xoá"; n = queued), true);
            return;
        }
        self.store.set_pinned(&s.base_url, s.project, false);
        self.store.remove_project(&s.base_url, Some(s.project));
        self.cache_queue.clear();
        self.notify(tr("Đã xoá bản trong máy của dự án"), false);
    }

    /// Được ghi file trên NAS (import, xoá, khôi phục bản cũ).
    pub(crate) fn can_write_remote(&self) -> bool {
        let upload = self.server.info.as_ref().is_none_or(|i| i.upload_enabled);
        upload && self.server.can_edit()
    }

    /// So sánh bản cũ `v` của file đang mở lịch sử với bản hiện tại: tải bản cũ vào cảnh
    /// (như một file trong máy), nạp bản hiện tại nếu chưa nạp, rồi mở So sánh khi cả hai sẵn sàng.
    pub(crate) fn compare_version(&mut self, v: api_types::FileVersion) {
        let Some(h) = &self.history else { return };
        let Some(f) = self.dir.file(h.file_id) else { return };
        let name = crate::history::version_name(&f.name, &v);
        let (cur, folder, loaded) = (f.id, f.folder, f.part.is_some());
        if !loaded {
            self.dir_actions.push(crate::directory::DirAction::Reload(cur));
        }
        if let Some(old) = self.dir.files.iter().find(|o| o.name == name && o.remote.is_none()) {
            // Bản cũ đã có trong danh sách: chỉ cần nạp lại nếu đã unload.
            if old.part.is_none() {
                self.dir_actions.push(crate::directory::DirAction::Reload(old.id));
            }
        } else {
            let (settings, path) = self.server.settings.for_remote(&h.key);
            self.io.download_version(&settings, path, &v.id, name.clone(), folder);
        }
        self.notify(tr("Đang tải bản cũ để so sánh…"), false);
        self.pending_compare = Some((name, cur));
    }

    fn finish_version_compare(&mut self) {
        let Some((name, cur)) = &self.pending_compare else { return };
        if self.loading.is_some() || !self.load_queue.is_empty() || !self.dir_actions.is_empty() {
            return;
        }
        let old = self.dir.files.iter().find(|f| &f.name == name && f.remote.is_none() && f.part.is_some()).map(|f| f.id);
        let cur_ready = self.dir.file(*cur).is_some_and(|f| f.part.is_some());
        if let (Some(old), true) = (old, cur_ready) {
            let cur = *cur;
            self.pending_compare = None;
            self.start_compare(old, cur);
        }
    }

    /// Các file của phiên trước đã nạp xong: đặt lại góc camera đã nhớ.
    fn finish_restore(&mut self) {
        let Some((session, true)) = &self.restoring else { return };
        if self.loading.is_some() || !self.load_queue.is_empty() || self.pending_fit || self.server.busy || !self.dir_actions.is_empty() {
            return;
        }
        // Mọi file đã nạp xong (file nào lỗi thì bỏ qua): đặt camera nếu đã có mô hình.
        if let (Some(c), true) = (&session.camera, self.scene.is_some()) {
            c.apply(&mut self.camera);
        }
        self.restoring = None;
    }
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

#[cfg(test)]
mod box_tests {
    use super::triangle_hits_rect;
    use egui::{Pos2, Rect};

    #[test]
    fn a_long_diagonal_only_hits_boxes_it_actually_crosses() {
        // Thanh xiên mảnh từ (0,0) tới (100,100): hộp bao phủ cả khung (60..80, 10..30)
        // nhưng hình thật không đi qua đó.
        let t = [Pos2::new(0.0, 0.0), Pos2::new(100.0, 100.0), Pos2::new(101.0, 100.0)];
        assert!(!triangle_hits_rect(t, Rect::from_min_max(Pos2::new(60.0, 10.0), Pos2::new(80.0, 30.0))));
        // Khung cắt ngang qua thân thanh (không chứa đỉnh nào).
        assert!(triangle_hits_rect(t, Rect::from_min_max(Pos2::new(40.0, 45.0), Pos2::new(60.0, 55.0))));
        // Khung nằm hẳn bên trong một tam giác lớn.
        let big = [Pos2::new(0.0, 0.0), Pos2::new(200.0, 0.0), Pos2::new(0.0, 200.0)];
        assert!(triangle_hits_rect(big, Rect::from_min_max(Pos2::new(10.0, 10.0), Pos2::new(20.0, 20.0))));
    }
}
