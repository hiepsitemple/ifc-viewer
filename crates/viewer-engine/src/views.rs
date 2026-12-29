//! View đã lưu: góc camera + mặt cắt + trạng thái ẩn/hiện, hiển thị thành lưới ảnh thu nhỏ
//! trong tab "View đã lưu" ở bảng trái. Lưu theo tập file đang mở (tên + kích thước),
//! giữ qua các lần mở.

use crate::i18n::tr;
use std::collections::HashMap;

use egui::{RichText, Vec2};
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::camera::OrbitCamera;
use crate::scene::Scene;
use crate::section::SectionMode;

/// Kích thước ảnh thu nhỏ (điểm, tỉ lệ 16:9).
pub const THUMB: Vec2 = Vec2::new(144.0, 81.0);

/// Kích thước ảnh lưu kèm view (điểm ảnh).
pub const IMAGE_SIZE: [u32; 2] = [256, 144];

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
    Rename(usize, String),
    /// Lấy ảnh của view làm ảnh đại diện dự án.
    ProjectImage(usize),
    /// Vẽ ảnh thu nhỏ còn thiếu của view `i`.
    Thumb(usize),
    /// Mở cửa sổ chia sẻ view `i` (link xem không cần tài khoản).
    Share(usize),
}

/// Trạng thái tạm của dải (đang đổi tên…).
#[derive(Default)]
pub struct StripState {
    pub renaming: Option<(usize, String)>,
}

/// Vẽ dải view trong vùng `rect` (đáy khung 3D). Trả về thao tác nếu có.
/// `images`: ảnh chụp lúc lưu của từng view (theo uid). Ưu tiên ảnh này: ảnh vẽ lại theo trạng
/// thái hiện tại sẽ mang màu đang bật (tô màu trạng thái của view khác…).
pub fn panel_ui(
    ui: &mut egui::Ui,
    views: &[SavedView],
    images: &std::collections::HashMap<u64, egui::TextureId>,
    state: &mut StripState,
    can_set_project_image: bool,
    can_share: bool,
) -> Option<ViewAction> {
    let mut action = None;
    if ui
        .button(crate::icons::rich(tr("📷 Lưu view hiện tại")))
        .on_hover_text(tr("Lưu góc nhìn, mặt cắt và trạng thái ẩn/hiện hiện tại"))
        .clicked()
    {
        action = Some(ViewAction::Save);
    }
    ui.separator();
    if views.is_empty() {
        return action;
    }
    // Ảnh co theo bề rộng bảng: 1 hoặc 2 cột.
    let avail = ui.available_width();
    let cols = if avail >= 2.0 * 150.0 + 8.0 { 2 } else { 1 };
    let w = ((avail - 8.0 * (cols as f32 - 1.0)) / cols as f32).clamp(110.0, 260.0);
    let size = Vec2::new(w, w * THUMB.y / THUMB.x);
    ui.scope(|ui| {
        egui::Grid::new("saved-views-grid").spacing([8.0, 8.0]).show(ui, |ui| {
            for (i, v) in views.iter().enumerate() {
                ui.vertical(|ui| {
                    ui.set_width(size.x);
                    let resp = match images.get(&v.uid).copied().or(v.thumb) {
                        Some(id) => ui.add(egui::Button::image(egui::Image::new((id, size)).corner_radius(3.0))),
                        None => ui.add(egui::Button::new(&v.name).min_size(size)),
                    };
                    let resp = resp.on_hover_text(trf!("Mở lại \"{}\"", v.name));
                    if resp.clicked() {
                        action = Some(ViewAction::Restore(i));
                    }
                    resp.context_menu(|ui| {
                        if ui.button(crate::icons::rich(tr("✏ Đổi tên"))).clicked() {
                            state.renaming = Some((i, v.name.clone()));
                            ui.close();
                        }
                        if ui.button(crate::icons::rich(tr("🔄 Cập nhật theo view hiện tại"))).clicked() {
                            action = Some(ViewAction::Update(i));
                            ui.close();
                        }
                        if can_set_project_image
                            && ui
                                .button(crate::icons::rich(tr("🖼 Dùng ảnh này làm ảnh dự án")))
                                .on_hover_text(tr("Hiện trên thẻ dự án ở trang danh sách dự án"))
                                .clicked()
                        {
                            action = Some(ViewAction::ProjectImage(i));
                            ui.close();
                        }
                        if can_share && ui.button(crate::icons::rich(tr("🔗 Chia sẻ view…"))).clicked() {
                            action = Some(ViewAction::Share(i));
                            ui.close();
                        }
                        if ui.button(crate::icons::rich(tr("🗑 Xoá"))).clicked() {
                            action = Some(ViewAction::Delete(i));
                            ui.close();
                        }
                    });
                    match &mut state.renaming {
                        Some((ri, text)) if *ri == i => {
                            let r = ui.add(egui::TextEdit::singleline(text).desired_width(size.x).hint_text(tr("Tên view")));
                            // Chỉ giành focus ở khung hình đầu: giành mỗi khung hình thì ô không bao
                            // giờ "mất focus", Enter / bấm ra ngoài không lưu được tên.
                            let started = ui.make_persistent_id(("view-rename-started", i));
                            let first = !ui.data(|m| m.get_temp::<bool>(started).unwrap_or(false));
                            if first {
                                r.request_focus();
                                ui.data_mut(|m| m.insert_temp(started, true));
                            }
                            let esc = ui.input(|k| k.key_pressed(egui::Key::Escape));
                            let enter = ui.input(|k| k.key_pressed(egui::Key::Enter));
                            // Khung hình đầu: cú bấm mục "Đổi tên" trong menu không tính là bấm ra ngoài.
                            if esc || enter || (!first && (r.lost_focus() || r.clicked_elsewhere())) {
                                let name = text.trim().to_owned();
                                if !esc && !name.is_empty() && name != v.name {
                                    action = Some(ViewAction::Rename(i, name));
                                }
                                state.renaming = None;
                                ui.data_mut(|m| m.remove::<bool>(started));
                            }
                        }
                        _ => {
                            // Bấm vào tên để đổi tên ngay (chuột phải vẫn có mục Đổi tên).
                            let r = ui
                                .add(egui::Label::new(RichText::new(&v.name)).truncate().sense(egui::Sense::click()))
                                .on_hover_cursor(egui::CursorIcon::Text)
                                .on_hover_text(tr("Bấm để đổi tên"));
                            if r.clicked() {
                                state.renaming = Some((i, v.name.clone()));
                            }
                        }
                    }
                });
                if (i + 1) % cols == 0 {
                    ui.end_row();
                }
            }
        });
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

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
            views: Vec<SavedView>,
            strip: StripState,
            got: Vec<String>,
        }

        fn name(a: &ViewAction) -> String {
            match a {
                ViewAction::Save => "save".into(),
                ViewAction::Restore(i) => format!("restore {i}"),
                ViewAction::Update(i) => format!("update {i}"),
                ViewAction::Delete(i) => format!("delete {i}"),
                ViewAction::Rename(i, n) => format!("rename {i} {n}"),
                ViewAction::ProjectImage(i) => format!("image {i}"),
                ViewAction::Thumb(i) => format!("thumb {i}"),
                ViewAction::Share(i) => format!("share {i}"),
            }
        }

        fn harness(names: &[&str]) -> Harness<'static, St> {
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
            let l = ifc_core::load(&std::fs::read(path).unwrap(), &|_| {}).unwrap();
            let scene = Scene::new("mau".into(), l.model, l.geometry);
            let cam = OrbitCamera::default();
            let views = names.iter().map(|n| SavedView::capture((*n).into(), &cam, SectionMode::Off, &scene)).collect();
            let st = St { views, strip: StripState::default(), got: Vec::new() };
            let mut fonts_done = false;
            Harness::builder().with_size(egui::vec2(420.0, 700.0)).build_ui_state(
                move |ui, st: &mut St| {
                    // Font và biểu tượng của app (khung hình đầu: chỉ nạp font, chưa vẽ).
                    if !fonts_done {
                        crate::theme::apply(ui.ctx());
                        fonts_done = true;
                        return;
                    }
                    if let Some(a) = panel_ui(ui, &st.views, &Default::default(), &mut st.strip, true, true) {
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
            assert_eq!(h.state().got, ["save", "restore 1"]);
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
            assert_eq!(h.state().got, ["share 0", "delete 1"]);
        }

        /// Bấm vào tên view để đổi tên; Enter lưu, tên trùng tên cũ thì không gửi gì.
        #[test]
        fn click_name_to_rename() {
            let mut h = harness(&["Mat tien"]);
            h.get_all_by_label("Mat tien").last().unwrap().click();
            h.run();
            assert!(h.state().strip.renaming.is_some(), "bấm tên phải mở ô đổi tên");
            h.get_by_role(egui::accesskit::Role::TextInput).type_text(" B");
            h.run();
            h.key_press(egui::Key::Enter);
            h.run();
            assert_eq!(h.state().got, ["rename 0 Mat tien B"]);
            assert!(h.state().strip.renaming.is_none());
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
