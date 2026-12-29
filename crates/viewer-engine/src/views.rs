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
    /// Ảnh thu nhỏ trên GPU (không lưu; vẽ lại khi cần).
    #[serde(skip)]
    pub thumb: Option<egui::TextureId>,
    #[serde(skip)]
    pub thumb_failed: bool,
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

    /// Khôi phục view; bỏ qua chỉ số phần tử không còn hợp lệ.
    pub fn restore(&self, camera: &mut OrbitCamera, section: &mut SectionMode, scene: &mut Scene) {
        let n = scene.model.elements.len() as u32;
        self.restore_mapped(camera, section, scene, &|i| (i < n).then_some(i), true);
    }

    /// Khôi phục view khi các file được nạp theo thứ tự khác lúc lưu: `map` đổi chỉ số phần tử
    /// lúc lưu sang chỉ số hiện tại. `storeys`: giữ tầng bị ẩn (chỉ đúng khi cùng thứ tự file).
    pub fn restore_mapped(
        &self,
        camera: &mut OrbitCamera,
        section: &mut SectionMode,
        scene: &mut Scene,
        map: &dyn Fn(u32) -> Option<u32>,
        storeys: bool,
    ) {
        self.camera.apply(camera);
        *section = self.section;
        let n = scene.model.elements.len() as u32;
        scene.hidden_types = self.hidden_types.iter().cloned().collect();
        scene.hidden_storeys = if storeys { self.hidden_storeys.iter().copied().filter(|&i| i < n).collect() } else { Default::default() };
        scene.hidden_elements = self.hidden_elements.iter().filter_map(|&i| map(i)).collect();
        scene.isolated = self.isolated.as_ref().map(|v| v.iter().filter_map(|&i| map(i)).collect());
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
                            let r = ui.add(egui::TextEdit::singleline(text).desired_width(size.x));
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
