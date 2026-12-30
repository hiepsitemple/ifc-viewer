//! View đã lưu: góc camera + mặt cắt + trạng thái ẩn/hiện, hiển thị thành lưới ảnh thu nhỏ
//! trong tab "View đã lưu" ở bảng trái. Lưu theo tập file đang mở (tên + kích thước),
//! giữ qua các lần mở.

use std::collections::HashMap;

use egui::Vec2;
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::camera::OrbitCamera;
use crate::scene::Scene;
use crate::section::SectionMode;

/// Kích thước ảnh thu nhỏ (điểm, tỉ lệ 16:9).
pub const THUMB: Vec2 = Vec2::new(144.0, 81.0);

/// Kích thước ảnh lưu kèm view (điểm ảnh).
pub const IMAGE_SIZE: [u32; 2] = [256, 144];
/// Ảnh lớn của view cho dashboard công ty (gửi riêng lên server, không lưu trong view).
pub const BIG_SIZE: [u32; 2] = [1600, 900];

/// Khoá mới cho ảnh lớn của view.
pub fn new_big_key() -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    crate::bcf::guid(crate::bcf::now(), n ^ 0xda5b).replace('-', "")
}

/// Ảnh RGBA → JPEG (bytes), chất lượng `quality`.
pub fn encode_jpeg(rgba: &[u8], size: [u32; 2], quality: u8) -> Option<Vec<u8>> {
    let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode(&rgb, size[0], size[1], image::ExtendedColorType::Rgb8).ok()?;
    Some(out)
}

/// Nén ảnh RGBA thành JPEG base64 (lưu kèm view).
pub fn encode_image(rgba: &[u8], size: [u32; 2]) -> Option<String> {
    use base64::Engine;
    let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 72)
        .encode(&rgb, size[0], size[1], image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(out))
}

/// Giải ảnh lưu kèm view thành ảnh egui.
pub fn decode_image(b64: &str) -> Option<egui::ColorImage> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).ok()?.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraState {
    pub target: [f32; 3],
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
}

impl CameraState {
    pub fn of(c: &OrbitCamera) -> Self {
        Self { target: c.target.to_array(), distance: c.distance, yaw: c.yaw, pitch: c.pitch }
    }

    pub fn apply(&self, c: &mut OrbitCamera) {
        c.target = Vec3::from(self.target);
        c.distance = self.distance;
        c.yaw = self.yaw;
        c.pitch = self.pitch;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedView {
    pub name: String,
    pub camera: CameraState,
    pub section: SectionMode,
    pub hidden_types: Vec<String>,
    pub hidden_storeys: Vec<u32>,
    pub hidden_elements: Vec<u32>,
    pub isolated: Option<Vec<u32>>,
    /// Id trong máy (để ghép kết quả server trả về).
    #[serde(default)]
    pub uid: u64,
    #[serde(default)]
    pub server_id: Option<i64>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub author_id: Option<i64>,
    /// Ảnh nhỏ của view (JPEG, base64), lưu kèm view và gửi lên server: hiện được ở máy chưa mở
    /// các file của view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Ghi chú có đang hiện lúc lưu view không (view cũ: không có, giữ nguyên khi mở).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<bool>,
    /// Tô màu theo trạng thái lắp dựng lúc lưu view (view cũ: không có, giữ nguyên khi mở).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<ViewSite>,
    /// Màu và độ trong suốt đặt riêng cho từng cấu kiện lúc lưu ("Màu và trong suốt", tô màu theo
    /// thuộc tính). View cũ không có: mở ra thì về màu gốc.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paint: Option<ViewPaint>,
    /// Vị trí trong danh sách view (người dùng kéo thả để sắp xếp). View chưa có: xếp sau các view
    /// đã có vị trí, theo thứ tự tạo trên server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<f64>,
    /// Khoá ảnh lớn của view trên server (32 ký tự hex ngẫu nhiên): dashboard công ty tải ảnh này.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub big: Option<String>,
    /// File đang tắt (con mắt trong tab Directory) lúc lưu, theo khoá `tên#cỡ`. View cũ không
    /// có: mở ra thì bật mọi file của view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off_files: Option<Vec<String>>,
    /// Ảnh thu nhỏ trên GPU (không lưu; vẽ lại khi cần).
    #[serde(skip)]
    pub thumb: Option<egui::TextureId>,
    #[serde(skip)]
    pub thumb_failed: bool,
}

/// Màu riêng của cấu kiện lưu kèm view, gom theo màu (gọn hơn khi tô cả mô hình). Chỉ số cấu kiện
/// cùng quy ước với `hidden_elements`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewPaint {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<([u8; 3], Vec<u32>)>,
    /// Độ trong suốt (1–100 %) → cấu kiện.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alpha: Vec<(u8, Vec<u32>)>,
}

impl ViewPaint {
    pub fn capture(scene: &Scene) -> Self {
        fn group<V: Copy + Ord>(m: impl Iterator<Item = (u32, V)>) -> Vec<(V, Vec<u32>)> {
            let mut g: std::collections::BTreeMap<V, Vec<u32>> = Default::default();
            for (e, v) in m {
                g.entry(v).or_default().push(e);
            }
            g.into_iter()
                .map(|(v, mut l)| {
                    l.sort_unstable();
                    (v, l)
                })
                .collect()
        }
        Self {
            colors: group(scene.element_colors.iter().map(|(&e, &c)| (e, c))),
            alpha: group(scene.element_transparency.iter().filter(|(_, t)| **t > 0).map(|(&e, &t)| (e, t))),
        }
    }

    /// Đổi chỉ số cấu kiện (bỏ cấu kiện không đổi được).
    pub fn map_indices(&mut self, f: &dyn Fn(u32) -> Option<u32>) {
        for (_, l) in self.colors.iter_mut() {
            *l = l.iter().filter_map(|&e| f(e)).collect();
            l.sort_unstable();
        }
        for (_, l) in self.alpha.iter_mut() {
            *l = l.iter().filter_map(|&e| f(e)).collect();
            l.sort_unstable();
        }
        self.colors.retain(|(_, l)| !l.is_empty());
        self.alpha.retain(|(_, l)| !l.is_empty());
    }

    /// Đặt màu / độ trong suốt riêng của cảnh theo view (thay hẳn cái đang có).
    pub fn apply(&self, scene: &mut Scene, map: &dyn Fn(u32) -> Option<u32>) {
        scene.element_colors = self.colors.iter().flat_map(|(c, l)| l.iter().filter_map(|&e| map(e)).map(move |e| (e, *c))).collect();
        scene.element_transparency = self.alpha.iter().flat_map(|(t, l)| l.iter().filter_map(|&e| map(e)).map(move |e| (e, *t))).collect();
        scene.touch();
    }
}

/// Trạng thái tab Công trường lưu kèm view.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewSite {
    /// Đang tô màu theo trạng thái.
    pub status: bool,
    /// Màu đã chế tạo / đã giao / đã lắp lúc lưu.
    pub colors: [[u8; 3]; 3],
}

impl SavedView {
    pub fn capture(name: String, camera: &OrbitCamera, section: SectionMode, scene: &Scene) -> Self {
        let mut v = Self {
            name,
            camera: CameraState::of(camera),
            section,
            hidden_types: scene.hidden_types.iter().cloned().collect(),
            hidden_storeys: scene.hidden_storeys.iter().copied().collect(),
            hidden_elements: scene.hidden_elements.iter().copied().collect(),
            isolated: scene.isolated.as_ref().map(|s| s.iter().copied().collect()),
            uid: next_uid(),
            server_id: None,
            author: None,
            author_id: None,
            image: None,
            notes: None,
            site: None,
            paint: Some(ViewPaint::capture(scene)),
            order: None,
            big: None,
            off_files: None,
            thumb: None,
            thumb_failed: false,
        };
        v.hidden_types.sort();
        v.hidden_storeys.sort_unstable();
        v.hidden_elements.sort_unstable();
        if let Some(i) = &mut v.isolated {
            i.sort_unstable();
        }
        v
    }

    /// Đổi mọi chỉ số cấu kiện của view (bỏ cấu kiện không đổi được). Dùng để ghi view theo thứ
    /// tự file của khoá thay vì thứ tự nạp vào cảnh (xem [`to_key_index`]).
    pub fn map_indices(&mut self, f: &dyn Fn(u32) -> Option<u32>) {
        fn map(l: &mut Vec<u32>, f: &dyn Fn(u32) -> Option<u32>) {
            *l = l.iter().filter_map(|&e| f(e)).collect();
            l.sort_unstable();
        }
        map(&mut self.hidden_storeys, f);
        map(&mut self.hidden_elements, f);
        if let Some(i) = &mut self.isolated {
            map(i, f);
        }
        if let Some(p) = &mut self.paint {
            p.map_indices(f);
        }
    }

    /// Khôi phục view với chỉ số đúng như lúc chụp (cùng cảnh); bỏ chỉ số không còn hợp lệ.
    pub fn restore(&self, camera: &mut OrbitCamera, section: &mut SectionMode, scene: &mut Scene) {
        let n = scene.model.elements.len() as u32;
        self.restore_mapped(camera, section, scene, &|i| (i < n).then_some(i));
    }

    /// Khôi phục view: `map` đổi chỉ số phần tử đã lưu sang chỉ số trong cảnh hiện tại.
    pub fn restore_mapped(&self, camera: &mut OrbitCamera, section: &mut SectionMode, scene: &mut Scene, map: &dyn Fn(u32) -> Option<u32>) {
        self.camera.apply(camera);
        *section = self.section;
        scene.hidden_types = self.hidden_types.iter().cloned().collect();
        scene.hidden_storeys = self.hidden_storeys.iter().filter_map(|&i| map(i)).collect();
        scene.hidden_elements = self.hidden_elements.iter().filter_map(|&i| map(i)).collect();
        scene.isolated = self.isolated.as_ref().map(|v| v.iter().filter_map(|&i| map(i)).collect());
        // View cũ (chưa lưu màu): về màu gốc, không giữ màu của view mở trước.
        self.paint.clone().unwrap_or_default().apply(scene, map);
        scene.touch();
    }
}

/// Các file (`tên#cỡ`) của khoá view, theo thứ tự nạp lúc lưu.
pub fn key_files(key: &str) -> Vec<&str> {
    key.split('|').filter(|s| !s.is_empty()).collect()
}

/// Tên file trong một mục `tên#cỡ`.
pub fn key_file_name(entry: &str) -> &str {
    entry.rsplit_once('#').map(|(n, _)| n).unwrap_or(entry)
}

/// Khoá sắp xếp view: theo `order` (kéo thả); view chưa có thì xếp sau, theo thứ tự tạo trên
/// server (`server_id` tăng dần), view chưa lên server ở cuối.
pub fn view_sort_key(v: &SavedView) -> (f64, i64, u64) {
    (v.order.unwrap_or(f64::INFINITY), v.server_id.unwrap_or(i64::MAX), v.uid)
}

/// Kéo view `moved` tới chỗ của view `target` (`after`: chèn sau nó, ngược lại chèn trước).
/// `views`: (uid, order) theo thứ tự đang hiện. Trả về các view cần đổi `order`: nếu mọi view đã
/// có vị trí thì chỉ đổi view được kéo (lấy điểm giữa hai view kề), không thì đánh số lại cả
/// danh sách 1, 2, 3…
pub fn reorder_views(views: &[(u64, Option<f64>)], moved: u64, target: u64, after: bool) -> Vec<(u64, f64)> {
    if moved == target {
        return Vec::new();
    }
    let mut list: Vec<(u64, Option<f64>)> = views.to_vec();
    let Some(from) = list.iter().position(|(u, _)| *u == moved) else { return Vec::new() };
    let item = list.remove(from);
    let Some(t) = list.iter().position(|(u, _)| *u == target) else { return Vec::new() };
    let at = if after { t + 1 } else { t };
    list.insert(at, item);
    if list.iter().all(|(_, o)| o.is_some()) {
        let prev = at.checked_sub(1).and_then(|i| list[i].1);
        let next = list.get(at + 1).and_then(|e| e.1);
        let o = match (prev, next) {
            (Some(a), Some(b)) => (a + b) / 2.0,
            (Some(a), None) => a + 1.0,
            (None, Some(b)) => b - 1.0,
            (None, None) => 1.0,
        };
        // Hai số kề quá sát nhau (kéo qua lại rất nhiều lần): đánh số lại cho gọn.
        if prev.is_none_or(|a| o - a > 1e-6) && next.is_none_or(|b| b - o > 1e-6) {
            return vec![(moved, o)];
        }
    }
    list.iter()
        .enumerate()
        .filter(|(i, (_, o))| *o != Some(*i as f64 + 1.0))
        .map(|(i, (u, _))| (*u, i as f64 + 1.0))
        .collect()
}

/// Tên mặc định "View N" cho view mới: N lớn hơn số lớn nhất đang có, để không trùng tên với
/// bất kỳ view nào (kể cả view của bộ file khác) và không lấp lại số của view đã xoá.
pub fn next_view_name<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let max = names
        .into_iter()
        .filter_map(|n| n.trim().strip_prefix("View ").and_then(|k| k.trim().parse::<u32>().ok()))
        .max()
        .unwrap_or(0);
    format!("View {}", max + 1)
}

/// Ngược với [`remap_index`]: chỉ số `i` trong cảnh → chỉ số khi ghép các file theo thứ tự
/// `ranges` (đoạn phần tử của từng file, theo thứ tự trong khoá).
pub fn to_key_index(i: u32, ranges: &[std::ops::Range<u32>]) -> Option<u32> {
    let mut start = 0u32;
    for r in ranges {
        if r.contains(&i) {
            return Some(start + (i - r.start));
        }
        start += r.end - r.start;
    }
    None
}

/// Đổi chỉ số phần tử lúc lưu (file nạp theo thứ tự `saved`, mỗi file `len` phần tử) sang chỉ số
/// hiện tại (`now[k]` = đoạn phần tử hiện tại của file thứ k trong `saved`).
pub fn remap_index(i: u32, now: &[std::ops::Range<u32>]) -> Option<u32> {
    let mut start = 0u32;
    for r in now {
        let len = r.end - r.start;
        if i < start + len {
            return Some(r.start + (i - start));
        }
        start += len;
    }
    None
}

/// Id mới (trong phiên chạy) cho một view.
pub fn next_uid() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Tất cả view đã lưu, theo khoá file.
#[derive(Default, Serialize, Deserialize)]
pub struct ViewStore {
    pub by_file: HashMap<String, Vec<SavedView>>,
}

/// Khoá nhận diện file: tên + kích thước (đủ phân biệt các phiên bản khác nhau của một file).
pub fn file_key(name: &str, len: usize) -> String {
    format!("{name}#{len}")
}

/// Thao tác người dùng chọn trên dải view.
pub enum ViewAction {
    Save,
    Restore(usize),
    Update(usize),
    Delete(usize),
    /// Lấy ảnh của view làm ảnh đại diện dự án.
    ProjectImage(usize),
    /// Vẽ ảnh thu nhỏ còn thiếu của view `i`.
    Thumb(usize),
    /// Mở cửa sổ chia sẻ view `i` (link xem không cần tài khoản).
    Share(usize),
}

/// Một ô trong lưới "View đã lưu".
#[derive(Clone, Debug)]
pub struct GridEntry {
    pub uid: u64,
    pub name: String,
    /// View của bộ file đang mở (có thêm "Cập nhật", "Ảnh dự án").
    pub current: bool,
    pub image: Option<egui::TextureId>,
    /// Đang nạp file để mở view này.
    pub waiting: bool,
    /// Các file của view (view của bộ file khác), hiện khi rê chuột.
    pub files: Vec<String>,
}

/// Thao tác trên lưới view (theo uid của view).
#[derive(Clone, Debug, PartialEq)]
pub enum GridAction {
    Save,
    Open(u64),
    Update(u64),
    ProjectImage(u64),
    Share(u64),
    Delete(u64),
    Rename(u64, String),
    /// Kéo view `moved` thả vào trước / sau (`after`) view `target`.
    Move { moved: u64, target: u64, after: bool },
}

/// Trạng thái tạm của lưới: view đang đổi tên (uid, chữ đang gõ, đã giành focus chưa).
#[derive(Default)]
pub struct GridState {
    pub renaming: Option<(u64, String, bool)>,
}

/// Vẽ tab "View đã lưu": nút lưu và một lưới ảnh chung cho mọi view (đã sắp theo thứ tự). Bấm
/// ảnh để mở, bấm tên để đổi tên, chuột phải để thêm thao tác, kéo thả ảnh để sắp xếp.
pub fn grid_ui(
    ui: &mut egui::Ui,
    entries: &[GridEntry],
    st: &mut GridState,
    can_save: bool,
    can_set_project_image: bool,
    can_share: bool,
) -> Option<GridAction> {
    use crate::i18n::tr;
    let mut action = None;
    if can_save {
        if ui
            .button(crate::icons::rich(tr("📷 Lưu view hiện tại")))
            .on_hover_text(tr("Lưu góc nhìn, mặt cắt và trạng thái ẩn/hiện hiện tại"))
            .clicked()
        {
            action = Some(GridAction::Save);
        }
    } else {
        ui.weak(tr("Mở mô hình để lưu view."));
    }
    ui.separator();
    if entries.is_empty() {
        ui.weak(tr("Chưa có view nào."));
        return action;
    }
    // Ảnh co theo bề rộng bảng: 1 hoặc 2 cột.
    let avail = ui.available_width();
    let cols = if avail >= 2.0 * 150.0 + 8.0 { 2 } else { 1 };
    let w = ((avail - 8.0 * (cols as f32 - 1.0)) / cols as f32).clamp(110.0, 260.0);
    let size = Vec2::new(w, w * THUMB.y / THUMB.x);
    let dragging = egui::DragAndDrop::has_payload_of_type::<u64>(ui.ctx());
    egui::Grid::new("saved-views-grid").spacing([8.0, 8.0]).show(ui, |ui| {
        for (n, e) in entries.iter().enumerate() {
            ui.vertical(|ui| {
                ui.set_width(size.x);
                let sense = egui::Sense::click_and_drag();
                let resp = match e.image {
                    Some(id) => ui.add(egui::Image::new((id, size)).corner_radius(3.0).sense(sense)),
                    None => ui.add(egui::Button::new(&e.name).min_size(size).sense(sense)),
                };
                if e.image.is_some() && resp.hovered() && !dragging {
                    ui.painter().rect_stroke(resp.rect, 3.0, ui.visuals().widgets.hovered.bg_stroke, egui::StrokeKind::Inside);
                }
                let hint = if e.current {
                    trf!("Mở lại \"{}\" · kéo để sắp xếp", e.name)
                } else {
                    format!("{}\n\n{}", tr("Bấm để mở đúng các file của view rồi khôi phục góc nhìn · kéo để sắp xếp"), e.files.join("\n"))
                };
                let resp = resp.on_hover_text(hint);
                if e.waiting {
                    ui.put(egui::Rect::from_center_size(resp.rect.center(), egui::vec2(24.0, 24.0)), egui::Spinner::new());
                }
                // Kéo thả để sắp xếp: vạch dọc chỉ chỗ sẽ thả (trước / sau ô đang rê qua).
                resp.dnd_set_drag_payload(e.uid);
                if resp.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                let after_of = |pos: Option<egui::Pos2>| pos.is_some_and(|q| q.x > resp.rect.center().x);
                if let Some(p) = resp.dnd_hover_payload::<u64>() {
                    if *p != e.uid {
                        let x = if after_of(ui.ctx().pointer_hover_pos()) { resp.rect.right() + 4.0 } else { resp.rect.left() - 4.0 };
                        let stroke = egui::Stroke::new(3.0, ui.visuals().selection.bg_fill);
                        ui.painter().line_segment([egui::pos2(x, resp.rect.top()), egui::pos2(x, resp.rect.bottom())], stroke);
                    }
                }
                if let Some(p) = resp.dnd_release_payload::<u64>() {
                    if *p != e.uid {
                        action = Some(GridAction::Move { moved: *p, target: e.uid, after: after_of(ui.ctx().pointer_interact_pos()) });
                    }
                }
                if resp.clicked() && !e.waiting {
                    action = Some(GridAction::Open(e.uid));
                }
                resp.context_menu(|ui| {
                    if ui.button(crate::icons::rich(tr("✏ Đổi tên"))).clicked() {
                        st.renaming = Some((e.uid, e.name.clone(), false));
                        ui.close();
                    }
                    if e.current && ui.button(crate::icons::rich(tr("🔄 Cập nhật theo view hiện tại"))).clicked() {
                        action = Some(GridAction::Update(e.uid));
                        ui.close();
                    }
                    if e.current
                        && can_set_project_image
                        && ui
                            .button(crate::icons::rich(tr("🖼 Dùng ảnh này làm ảnh dự án")))
                            .on_hover_text(tr("Hiện trên thẻ dự án ở trang danh sách dự án"))
                            .clicked()
                    {
                        action = Some(GridAction::ProjectImage(e.uid));
                        ui.close();
                    }
                    if can_share && ui.button(crate::icons::rich(tr("🔗 Chia sẻ view…"))).clicked() {
                        action = Some(GridAction::Share(e.uid));
                        ui.close();
                    }
                    if ui.button(crate::icons::rich(tr("🗑 Xoá"))).clicked() {
                        action = Some(GridAction::Delete(e.uid));
                        ui.close();
                    }
                });
                match &mut st.renaming {
                    Some((ru, text, focused)) if *ru == e.uid => {
                        let r = ui.add(egui::TextEdit::singleline(text).desired_width(size.x).hint_text(tr("Tên view")));
                        // Chỉ giành focus ở khung hình đầu: giành mỗi khung hình thì ô không bao giờ
                        // "mất focus", Enter / bấm ra ngoài không lưu được tên.
                        let first = !*focused;
                        if first {
                            r.request_focus();
                            *focused = true;
                        }
                        let esc = ui.input(|k| k.key_pressed(egui::Key::Escape));
                        let enter = ui.input(|k| k.key_pressed(egui::Key::Enter));
                        // Khung hình đầu: cú bấm mục "Đổi tên" trong menu không tính là bấm ra ngoài.
                        if esc || enter || (!first && (r.lost_focus() || r.clicked_elsewhere())) {
                            let t = text.trim().to_owned();
                            if !esc && !t.is_empty() && t != e.name {
                                action = Some(GridAction::Rename(e.uid, t));
                            }
                            st.renaming = None;
                        }
                    }
                    _ => {
                        // Bấm vào tên để đổi tên ngay (chuột phải vẫn có mục Đổi tên).
                        let r = ui
                            .add(egui::Label::new(egui::RichText::new(&e.name)).truncate().sense(egui::Sense::click()))
                            .on_hover_cursor(egui::CursorIcon::Text)
                            .on_hover_text(tr("Bấm để đổi tên"));
                        if r.clicked() {
                            st.renaming = Some((e.uid, e.name.clone(), false));
                        }
                    }
                }
            });
            if (n + 1) % cols == 0 {
                ui.end_row();
            }
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reorder_renumbers_then_moves_one() {
        // Chưa có vị trí: đánh số lại cả danh sách theo thứ tự mới.
        let v = [(1, None), (2, None), (3, None)];
        let mut got = reorder_views(&v, 3, 1, false);
        got.sort_by_key(|e| e.0);
        assert_eq!(got, vec![(1, 2.0), (2, 3.0), (3, 1.0)]);
        // Đã có vị trí: chỉ đổi view được kéo, nằm giữa hai view kề.
        let v = [(3, Some(1.0)), (1, Some(2.0)), (2, Some(3.0))];
        assert_eq!(reorder_views(&v, 2, 3, true), vec![(2, 1.5)]);
        assert_eq!(reorder_views(&v, 3, 2, true), vec![(3, 4.0)]);
        assert_eq!(reorder_views(&v, 2, 3, false), vec![(2, 0.0)]);
        assert!(reorder_views(&v, 2, 2, true).is_empty());
    }

    #[test]
    fn sort_key_puts_ordered_first_then_creation() {
        let mk = |uid, sid: Option<i64>, order: Option<f64>| (order.unwrap_or(f64::INFINITY), sid.unwrap_or(i64::MAX), uid);
        let mut keys = vec![mk(5, None, None), mk(1, Some(9), None), mk(2, Some(4), None), mk(3, Some(20), Some(1.0))];
        keys.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(keys.iter().map(|k| k.2).collect::<Vec<_>>(), vec![3, 2, 1, 5]);
    }

    #[test]
    fn next_view_name_skips_all_existing() {
        assert_eq!(next_view_name([]), "View 1");
        assert_eq!(next_view_name(["View 1", "View 2", "View 3", "View 4"]), "View 5");
        assert_eq!(next_view_name(["View 1", "Mat tien", "View 3"]), "View 4");
        assert_eq!(next_view_name(["Mat tien"]), "View 1");
    }

    #[test]
    fn key_index_is_inverse_of_remap() {
        // Khoá: A (3 phần tử) rồi B (2), nhưng trong cảnh B được nạp trước (B 0..2, A 2..5).
        let scene_ranges = [2..5u32, 0..2];
        for i in 0..5 {
            let k = to_key_index(i, &scene_ranges).unwrap();
            assert_eq!(remap_index(k, &scene_ranges), Some(i));
        }
        assert_eq!(to_key_index(2, &scene_ranges), Some(0)); // phần tử đầu của A
        assert_eq!(to_key_index(0, &scene_ranges), Some(3)); // phần tử đầu của B
        assert_eq!(to_key_index(9, &scene_ranges), None);
        // Màu lưu khi B nạp trước, mở lại khi A nạp trước (A 0..3, B 3..5): vẫn đúng cấu kiện.
        let mut p = ViewPaint { colors: vec![([1, 2, 3], vec![0, 4])], alpha: vec![] };
        p.map_indices(&|i| to_key_index(i, &scene_ranges));
        let later = [0..3u32, 3..5];
        let got: Vec<u32> = p.colors[0].1.iter().filter_map(|&k| remap_index(k, &later)).collect();
        // Trước: phần tử 0 của B và phần tử 2 của A → sau: B0 = 3, A2 = 2.
        assert_eq!(got, vec![2, 3]);
    }

    #[test]
    fn remap_follows_file_order() {
        // Lúc lưu: A (3 phần tử) rồi B (2). Bây giờ: B ở 0..2, A ở 2..5.
        let now = [2..5, 0..2];
        assert_eq!(remap_index(0, &now), Some(2));
        assert_eq!(remap_index(2, &now), Some(4));
        assert_eq!(remap_index(3, &now), Some(0));
        assert_eq!(remap_index(4, &now), Some(1));
        assert_eq!(remap_index(5, &now), None);
        assert_eq!(key_files("a.ifc#3|b.ifc#2"), ["a.ifc#3", "b.ifc#2"]);
        assert_eq!(key_file_name("x#y.ifc#12"), "x#y.ifc");
    }

    /// View nhớ màu riêng của cấu kiện: mở view khác (không màu) thì về màu gốc, mở lại view
    /// này thì đúng màu đã lưu. View cũ (không có màu) cũng về màu gốc.
    #[test]
    fn view_keeps_its_own_element_colors() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
        let l = ifc_core::load(&std::fs::read(path).unwrap(), &|_| {}).unwrap();
        let mut scene = Scene::new("mau".into(), l.model, l.geometry);
        let (mut cam, mut sec) = (OrbitCamera::default(), SectionMode::Off);
        let plain = SavedView::capture("V1".into(), &cam, sec, &scene);
        scene.element_colors.insert(3, [200, 0, 200]);
        scene.element_colors.insert(4, [200, 0, 200]);
        scene.element_transparency.insert(5, 40);
        let painted = SavedView::capture("V3".into(), &cam, sec, &scene);
        assert_eq!(painted.paint.as_ref().unwrap().colors, vec![([200, 0, 200], vec![3, 4])]);
        // Đi qua JSON như khi lên server.
        let painted: SavedView = serde_json::from_str(&serde_json::to_string(&painted).unwrap()).unwrap();
        plain.restore(&mut cam, &mut sec, &mut scene);
        assert!(scene.element_colors.is_empty() && scene.element_transparency.is_empty());
        painted.restore(&mut cam, &mut sec, &mut scene);
        assert_eq!(scene.custom_color(4), Some([200, 0, 200]));
        assert_eq!(scene.transparency_of(5), 40);
        let mut old = plain.clone();
        old.paint = None;
        old.restore(&mut cam, &mut sec, &mut scene);
        assert!(scene.element_colors.is_empty());
    }

/// Test giao diện tab "View đã lưu" (không cần cửa sổ): bấm như người dùng, kiểm tra thao tác
    /// trả về. Chữ trên giao diện ở tiếng Việt (ngôn ngữ mặc định khi chạy test).
    mod ui {
        use super::super::*;
        use egui_kittest::kittest::Queryable;
        use egui_kittest::Harness;

        struct St {
            views: Vec<GridEntry>,
            grid: GridState,
            got: Vec<String>,
        }

        fn name(a: &GridAction) -> String {
            match a {
                GridAction::Save => "save".into(),
                GridAction::Open(u) => format!("open {u}"),
                GridAction::Update(u) => format!("update {u}"),
                GridAction::Delete(u) => format!("delete {u}"),
                GridAction::Rename(u, n) => format!("rename {u} {n}"),
                GridAction::ProjectImage(u) => format!("image {u}"),
                GridAction::Share(u) => format!("share {u}"),
                GridAction::Move { moved, target, after } => format!("move {moved} {target} {after}"),
            }
        }

        /// Ô đầu là view của bộ file đang mở, các ô sau thuộc bộ file khác; uid = 1, 2, 3…
        fn harness(names: &[&str]) -> Harness<'static, St> {
            let views = names
                .iter()
                .enumerate()
                .map(|(i, n)| GridEntry {
                    uid: i as u64 + 1,
                    name: (*n).into(),
                    current: i == 0,
                    image: None,
                    waiting: false,
                    files: vec!["a.ifc".into()],
                })
                .collect();
            let st = St { views, grid: GridState::default(), got: Vec::new() };
            let mut fonts_done = false;
            Harness::builder().with_size(egui::vec2(420.0, 700.0)).build_ui_state(
                move |ui, st: &mut St| {
                    // Font và biểu tượng của app (khung hình đầu: chỉ nạp font, chưa vẽ).
                    if !fonts_done {
                        crate::theme::apply(ui.ctx());
                        fonts_done = true;
                        return;
                    }
                    if let Some(a) = grid_ui(ui, &st.views, &mut st.grid, true, true, true) {
                        st.got.push(name(&a));
                    }
                },
                st,
            )
        }

        #[test]
        fn save_and_open_views() {
            let mut h = harness(&["Mat tien", "View 2"]);
            h.get_by_label_contains("Lưu view hiện tại").click();
            h.run();
            // Ảnh chưa có: ô ảnh là nút mang tên view (nút đầu), tên view bên dưới (nhãn sau).
            h.get_all_by_label("View 2").next().unwrap().click();
            h.run();
            assert_eq!(h.state().got, ["save", "open 2"]);
        }

        #[test]
        fn right_click_menu_deletes_and_shares() {
            let mut h = harness(&["Mat tien", "View 2"]);
            h.get_all_by_label("Mat tien").next().unwrap().click_secondary();
            h.run();
            h.get_by_label_contains("Chia sẻ view").click();
            h.run();
            h.get_all_by_label("View 2").next().unwrap().click_secondary();
            h.run();
            h.get_by_label_contains("Xoá").click();
            h.run();
            assert_eq!(h.state().got, ["share 1", "delete 2"]);
        }

        /// Kéo ảnh view 3 thả vào nửa trái ảnh view 1: chuyển view 3 lên trước view 1.
        #[test]
        fn drag_view_to_reorder() {
            let mut h = harness(&["View 1", "View 2", "View 3"]);
            let r1 = h.get_all_by_label("View 1").next().unwrap().rect();
            let r3 = h.get_all_by_label("View 3").next().unwrap().rect();
            h.drag_at(r3.center());
            h.run();
            for k in 1..=4 {
                h.hover_at(r3.center().lerp(egui::pos2(r1.left() + 10.0, r1.center().y), k as f32 / 4.0));
                h.run();
            }
            h.drop_at(egui::pos2(r1.left() + 10.0, r1.center().y));
            h.run();
            assert_eq!(h.state().got, ["move 3 1 false"]);
        }

        /// View của bộ file khác: menu không có "Cập nhật" / "Ảnh dự án" (chỉ áp được cho cảnh đang mở).
        #[test]
        fn other_file_set_menu_has_no_update() {
            let mut h = harness(&["View 1", "View 2"]);
            h.get_all_by_label("View 2").next().unwrap().click_secondary();
            h.run();
            assert!(h.query_by_label_contains("Cập nhật theo view").is_none());
            assert!(h.query_by_label_contains("Xoá").is_some());
        }

        /// Bấm vào tên view để đổi tên; Enter lưu, tên trùng tên cũ thì không gửi gì.
        #[test]
        fn click_name_to_rename() {
            let mut h = harness(&["Mat tien"]);
            h.get_all_by_label("Mat tien").last().unwrap().click();
            h.run();
            assert!(h.state().grid.renaming.is_some(), "bấm tên phải mở ô đổi tên");
            h.get_by_role(egui::accesskit::Role::TextInput).type_text(" B");
            h.run();
            h.key_press(egui::Key::Enter);
            h.run();
            assert_eq!(h.state().got, ["rename 1 Mat tien B"]);
            assert!(h.state().grid.renaming.is_none());
        }
    }

    #[test]
    fn view_image_round_trips() {
        let size = IMAGE_SIZE;
        let rgba: Vec<u8> = (0..size[0] * size[1]).flat_map(|i| [(i % 256) as u8, 120, 200, 255]).collect();
        let b64 = encode_image(&rgba, size).expect("encode");
        assert!(b64.len() < 40_000, "ảnh lưu kèm view phải nhỏ: {}", b64.len());
        let img = decode_image(&b64).expect("decode");
        assert_eq!(img.size(), [size[0] as usize, size[1] as usize]);
        assert!(decode_image("không phải ảnh").is_none());
    }
}
