//! Ứng dụng viewer: vòng đời, viewport 3D và thao tác.

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use eframe::egui_wgpu;
use egui::{Pos2, Rect, Sense, Vec2};
use glam::{Vec2 as GVec2, Vec3};

use crate::camera::OrbitCamera;
use crate::gpu::{Globals, GpuScene};
use crate::io::{Io, IoEvent, ServerSettings};
use crate::loader::{self, LoadJob};
use crate::plugin::{JsonExportPlugin, PluginCtx, ViewerPlugin};
use crate::scene::Scene;
use crate::section::{SectionMode, MAX_PLANES};

const SETTINGS_KEY: &str = "ifc-viewer/server";
const HIGHLIGHT: [f32; 4] = [1.0, 0.55, 0.1, 1.0];
const BACKGROUND: [f64; 4] = [0.93, 0.94, 0.96, 1.0];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LeftTab {
    Tree,
    Filters,
    Server,
}

/// Trạng thái kết nối NAS.
#[derive(Default)]
pub struct ServerState {
    pub settings: ServerSettings,
    pub info: Option<api_types::ServerInfo>,
    pub files: Vec<api_types::FileEntry>,
    pub filter: String,
    pub status: String,
    pub busy: bool,
    pub upload_dir: String,
    pub overwrite: bool,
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
    /// File đang mở: (tên, nội dung, đường dẫn trên NAS nếu có) – để upload lên NAS.
    pub(crate) current_file: Option<(String, Arc<Vec<u8>>, Option<String>)>,
    pending_fit: bool,
    last_viewport: Rect,
}

impl ViewerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (tx, io_rx) = channel();
        let io = Io::new(tx, cc.egui_ctx.clone());
        let (gpu, backend) = match cc.wgpu_render_state.as_ref() {
            Some(rs) => (Some(GpuScene::new(rs)), format!("{:?}", rs.adapter.get_info().backend)),
            None => (None, "không có GPU".into()),
        };
        let settings: ServerSettings =
            cc.storage.and_then(|s| eframe::get_value(s, SETTINGS_KEY)).unwrap_or_default();

        egui_extras_style(&cc.egui_ctx);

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
            plugins: vec![Box::new(JsonExportPlugin)],
            left_tab: LeftTab::Tree,
            show_left: true,
            show_right: true,
            messages: Vec::new(),
            reveal: None,
            current_file: None,
            pending_fit: false,
            last_viewport: Rect::NOTHING,
        };

        // Bản web do server NAS phục vụ: tự kết nối, và mở file trong `?file=` nếu có.
        #[cfg(target_arch = "wasm32")]
        {
            // `?token=` cho phép chia sẻ link mở thẳng file khi server bật IFC_AUTH_TOKEN.
            if let Some(token) = query_param("token") {
                app.server.settings.token = token;
            }
            app.connect_server();
            if let Some(file) = query_param("file") {
                app.server.busy = true;
                app.io.download(&app.server.settings, &file);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = std::env::args().nth(1) {
            match std::fs::read(&path) {
                Ok(bytes) => {
                    let name = std::path::Path::new(&path)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or(path);
                    app.open_bytes(name, bytes, None, &cc.egui_ctx);
                }
                Err(e) => app.notify(format!("Không đọc được {path}: {e}"), true),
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
        self.server.status = "Đang kết nối…".into();
        self.io.fetch_info(&self.server.settings);
        self.io.fetch_list(&self.server.settings);
    }

    pub(crate) fn open_bytes(&mut self, name: String, bytes: Vec<u8>, remote: Option<String>, ctx: &egui::Context) {
        let bytes = Arc::new(bytes);
        self.current_file = Some((name.clone(), bytes.clone(), remote));
        self.loading = Some(loader::spawn(name, bytes, ctx.clone()));
    }

    fn handle_io(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.io_rx.try_recv() {
            match ev {
                IoEvent::FileOpened { name, bytes, remote } => {
                    self.server.busy = false;
                    self.open_bytes(name, bytes, remote, ctx);
                }
                IoEvent::UploadPicked { name, bytes } => {
                    let path = join_remote(&self.server.upload_dir, &name);
                    self.start_upload(path, bytes);
                }
                IoEvent::ServerInfo(r) => match r {
                    Ok(info) => {
                        self.server.status = format!("Đã kết nối {} v{}", info.name, info.version);
                        self.server.info = Some(info);
                    }
                    Err(e) => {
                        self.server.info = None;
                        self.server.status = format!("Không kết nối được: {e}");
                    }
                },
                IoEvent::FileList(r) => {
                    self.server.busy = false;
                    match r {
                        Ok(list) => self.server.files = list.files,
                        Err(e) => self.server.status = format!("Lỗi liệt kê file: {e}"),
                    }
                }
                IoEvent::Uploaded(r) => {
                    self.server.busy = false;
                    match r {
                        Ok(u) => {
                            self.notify(format!("Đã tải lên NAS: {}", u.file.path), false);
                            if let Some(cur) = &mut self.current_file {
                                if cur.0 == u.file.name && cur.2.is_none() {
                                    cur.2 = Some(u.file.path.clone());
                                }
                            }
                            self.io.fetch_list(&self.server.settings);
                        }
                        Err(e) => self.notify(format!("Upload lỗi: {e}"), true),
                    }
                }
                IoEvent::Error(e) => {
                    self.server.busy = false;
                    self.notify(e, true);
                }
            }
        }
    }

    pub(crate) fn start_upload(&mut self, path: String, bytes: Vec<u8>) {
        self.server.busy = true;
        self.server.status = format!("Đang tải lên {path} ({:.1} MB)…", bytes.len() as f64 / 1e6);
        self.io.upload(&self.server.settings, &path, bytes, self.server.overwrite);
    }

    fn handle_loading(&mut self, frame: &eframe::Frame) {
        let Some(job) = &mut self.loading else { return };
        let Some(result) = job.poll() else { return };
        self.loading = None;
        match result {
            Ok(l) => {
                let tris = l.geometry.triangle_count();
                let fails = l.geometry.failures.len();
                if let (Some(gpu), Some(rs)) = (&mut self.gpu, frame.wgpu_render_state()) {
                    gpu.upload(rs, &l.geometry, l.model.elements.len());
                }
                let scene = Scene::new(l.name.clone(), l.model, l.geometry);
                for p in &mut self.plugins {
                    p.on_model_loaded(&scene);
                }
                self.camera = OrbitCamera::default();
                self.section = SectionMode::Off;
                self.scene = Some(scene);
                self.pending_fit = true;
                let mut msg = format!("Đã mở {} trong {:.1} s: {} tam giác", l.name, l.seconds, tris);
                if fails > 0 {
                    msg.push_str(&format!(", {fails} phần tử không dựng được hình"));
                }
                self.notify(msg, false);
            }
            Err(e) => self.notify(format!("Không mở được file: {e}"), true),
        }
    }

    pub(crate) fn fit_view(&mut self) {
        if let Some(scene) = &self.scene {
            let b = match scene.selected {
                Some(s) => scene.bounds_of(s),
                None => scene.visible_bounds(),
            };
            let aspect = self.last_viewport.aspect_ratio();
            self.camera.scene_radius = Vec3::from(scene.geometry.bounds.size()).length() * 0.5;
            self.camera.fit(&b, if aspect.is_finite() { aspect } else { 1.5 });
        }
    }

    pub(crate) fn set_selection(&mut self, sel: Option<ifc_core::ElementIndex>) {
        if let Some(scene) = &mut self.scene {
            if scene.selected != sel {
                scene.select(sel);
                for p in &mut self.plugins {
                    p.on_selection_changed(scene, sel);
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        let Some(f) = dropped.into_iter().next() else { return };
        let name = f.path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "model.ifc".into());
        #[cfg(not(target_arch = "wasm32"))]
        match f.bytes() {
            Ok(bytes) => self.open_bytes(name, bytes, None, ctx),
            Err(e) => self.notify(format!("Không đọc được file: {e}"), true),
        }
        #[cfg(target_arch = "wasm32")]
        {
            let io = self.io.clone();
            wasm_bindgen_futures::spawn_local(async move {
                match f.bytes_async().await {
                    Ok(bytes) => io.emit(IoEvent::FileOpened { name, bytes, remote: None }),
                    Err(e) => io.emit(IoEvent::Error(format!("Không đọc được file: {e}"))),
                }
            });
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
            self.set_selection(None);
        }
        if let Some(scene) = &mut self.scene {
            if h && shift {
                scene.show_all();
            } else if h {
                if let Some(s) = scene.selected {
                    scene.hidden_elements.insert(s);
                    scene.touch();
                }
            }
            if i {
                if let Some(s) = scene.selected {
                    scene.isolate(s);
                }
            }
        }
    }

    /// Viewport 3D: vẽ mô hình và xử lý chuột/cảm ứng.
    fn viewport(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        let rect = ui.available_rect_before_wrap();
        self.last_viewport = rect;
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let aspect = rect.aspect_ratio().max(0.01);

        if self.pending_fit && rect.width() > 10.0 {
            self.pending_fit = false;
            self.fit_view();
        }

        // ---- Thao tác ----
        let ndc_of = |p: Pos2| GVec2::new((p.x - rect.left()) / rect.width() * 2.0 - 1.0, 1.0 - (p.y - rect.top()) / rect.height() * 2.0);
        let (primary, secondary, middle, shift) = ui.input(|i| {
            (
                i.pointer.button_down(egui::PointerButton::Primary),
                i.pointer.button_down(egui::PointerButton::Secondary),
                i.pointer.button_down(egui::PointerButton::Middle),
                i.modifiers.shift,
            )
        });
        if response.dragged() {
            let d = response.drag_delta();
            let d = GVec2::new(d.x, d.y);
            if secondary || middle || (primary && shift) {
                self.camera.pan(d, rect.height());
            } else if primary {
                self.camera.orbit(d);
            }
        }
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
                let toward = ui
                    .input(|i| i.pointer.hover_pos())
                    .and_then(|p| self.pick_at(ndc_of(p), aspect).map(|h| h.point));
                self.camera.zoom((-scroll * 0.0015).exp(), toward);
            }
        }
        if response.clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                let hit = self.pick_at(ndc_of(pos), aspect).map(|h| h.element);
                self.set_selection(hit);
                if hit.is_some() {
                    self.reveal = hit;
                }
            }
        }
        if response.double_clicked() {
            self.fit_view();
        }

        // ---- Vẽ ----
        let globals = self.globals(aspect);
        let painter = ui.painter_at(rect);
        let (Some(gpu), Some(rs)) = (&mut self.gpu, frame.wgpu_render_state()) else {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Không khởi tạo được GPU", egui::FontId::proportional(16.0), egui::Color32::RED);
            return;
        };
        if let Some(scene) = &mut self.scene {
            if let Some(state) = scene.take_state_update() {
                gpu.write_state(&rs.queue, &state);
            }
        }
        let ppp = ui.ctx().pixels_per_point();
        let size = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];
        let tex = render(gpu, rs, size, &globals);
        painter.image(tex, rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), egui::Color32::WHITE);

        if self.scene.is_none() && self.loading.is_none() {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Kéo thả file .ifc vào đây\nhoặc bấm 📂 Mở file / chọn file trên NAS",
                egui::FontId::proportional(16.0),
                egui::Color32::from_gray(110),
            );
        }
        draw_axes(&painter, rect, &self.camera, aspect);
    }

    fn pick_at(&self, ndc: GVec2, aspect: f32) -> Option<crate::picking::Hit> {
        let scene = self.scene.as_ref()?;
        let ray = self.camera.ray(ndc, aspect);
        scene.pick.pick(&scene.geometry, ray, |e| scene.is_visible(e), &self.section.planes())
    }

    fn globals(&self, aspect: f32) -> Globals {
        let clip = self.section.planes();
        let mut planes = [[0.0f32; 4]; MAX_PLANES];
        for (i, p) in clip.planes.iter().take(MAX_PLANES).enumerate() {
            planes[i] = p.to_array();
        }
        Globals {
            view_proj: self.camera.view_proj(aspect).to_cols_array_2d(),
            eye: self.camera.eye().extend(1.0).to_array(),
            planes,
            params: [clip.planes.len().min(MAX_PLANES) as u32, 0, 0, 0],
            highlight: HIGHLIGHT,
        }
    }
}

fn render(gpu: &mut GpuScene, rs: &egui_wgpu::RenderState, size: [u32; 2], g: &Globals) -> egui::TextureId {
    gpu.render(rs, size, g, BACKGROUND)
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
        painter.text(end, egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(12.0), color);
    }
}

fn egui_extras_style(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::light());
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = Vec2::new(6.0, 4.0);
    });
}

pub(crate) fn join_remote(dir: &str, name: &str) -> String {
    let dir = dir.trim().trim_matches('/');
    if dir.is_empty() { name.to_owned() } else { format!("{dir}/{name}") }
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
        self.handle_io(ctx);
        self.handle_loading(frame);
        self.handle_dropped_files(ctx);
        self.handle_shortcuts(ctx);

        crate::ui::top_bar(self, ui);
        crate::ui::status_bar(self, ui);
        if self.show_left {
            crate::ui::left_panel(self, ui);
        }
        if self.show_right {
            crate::ui::right_panel(self, ui);
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.viewport(ui, frame));

        if self.loading.is_some() || self.server.busy {
            ctx.request_repaint();
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, SETTINGS_KEY, &self.server.settings);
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
