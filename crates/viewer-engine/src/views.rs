//! View đã lưu: góc camera + mặt cắt + trạng thái ẩn/hiện, hiển thị thành dải ảnh thu nhỏ
//! ở đáy khung 3D. Lưu theo từng file (tên + kích thước), giữ qua các lần mở.

use std::collections::HashMap;

use egui::{Color32, Rect, RichText, Vec2};
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::camera::OrbitCamera;
use crate::scene::Scene;
use crate::section::SectionMode;

/// Kích thước ảnh thu nhỏ (điểm, tỉ lệ 16:9).
pub const THUMB: Vec2 = Vec2::new(144.0, 81.0);
/// Chiều cao dải view khi mở.
pub const STRIP_HEIGHT: f32 = THUMB.y + 58.0;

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
    /// Ảnh thu nhỏ trên GPU (không lưu; vẽ lại khi cần).
    #[serde(skip)]
    pub thumb: Option<egui::TextureId>,
    #[serde(skip)]
    pub thumb_failed: bool,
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
        self.camera.apply(camera);
        *section = self.section;
        let n = scene.model.elements.len() as u32;
        scene.hidden_types = self.hidden_types.iter().cloned().collect();
        scene.hidden_storeys = self.hidden_storeys.iter().copied().filter(|&i| i < n).collect();
        scene.hidden_elements = self.hidden_elements.iter().copied().filter(|&i| i < n).collect();
        scene.isolated = self.isolated.as_ref().map(|v| v.iter().copied().filter(|&i| i < n).collect());
        scene.touch();
    }
}

/// Tất cả view đã lưu, theo khoá file.
#[derive(Default, Serialize, Deserialize)]
pub struct ViewStore {
    pub by_file: HashMap<String, Vec<SavedView>>,
    pub strip_open: bool,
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
    Toggle,
    /// Vẽ ảnh thu nhỏ còn thiếu của view `i`.
    Thumb(usize),
}

/// Trạng thái tạm của dải (đang đổi tên…).
#[derive(Default)]
pub struct StripState {
    pub renaming: Option<(usize, String)>,
}

/// Vẽ dải view trong vùng `rect` (đáy khung 3D). Trả về thao tác nếu có.
pub fn strip_ui(
    ui: &mut egui::Ui,
    viewport: Rect,
    open: bool,
    views: &[SavedView],
    state: &mut StripState,
) -> Option<ViewAction> {
    let mut action = None;
    if !open {
        // Nút nhỏ ở góc phải dưới để mở lại dải.
        let r = Rect::from_min_size(viewport.right_bottom() - Vec2::new(178.0, 34.0), Vec2::new(170.0, 26.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::right_to_left(egui::Align::Center)));
        let label = format!("📷 View đã lưu ({}) ⏶", views.len());
        if child.button(label).on_hover_text("Mở dải view đã lưu").clicked() {
            action = Some(ViewAction::Toggle);
        }
        return action;
    }

    let r = Rect::from_min_max(egui::pos2(viewport.left(), viewport.bottom() - STRIP_HEIGHT), viewport.right_bottom());
    // Nền dải nhận chuột, để bấm/kéo trên dải không xoay mô hình phía sau.
    let bg = ui.make_persistent_id("saved-views-bg");
    ui.interact(r, bg, egui::Sense::click_and_drag());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(250, 251, 253, 235))
        .stroke(egui::Stroke::new(1.0, Color32::from_gray(205)))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(&mut child, |ui| {
            ui.set_min_size(r.size() - Vec2::new(16.0, 8.0));
            ui.horizontal(|ui| {
                ui.label(RichText::new("📷 View đã lưu").strong());
                ui.weak("Bấm để mở lại · chuột phải để đổi tên / cập nhật / xoá");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("⏷ Thu gọn").clicked() {
                        action = Some(ViewAction::Toggle);
                    }
                });
            });
            egui::ScrollArea::horizontal().id_salt("saved-views").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        let b = egui::Button::new(RichText::new("➕\nLưu view\nhiện tại").size(13.0)).min_size(THUMB);
                        if ui.add(b).on_hover_text("Lưu góc nhìn, mặt cắt và trạng thái ẩn/hiện hiện tại").clicked() {
                            action = Some(ViewAction::Save);
                        }
                    });
                    for (i, v) in views.iter().enumerate() {
                        ui.vertical(|ui| {
                            ui.set_width(THUMB.x);
                            let resp = match v.thumb {
                                Some(id) => ui.add(egui::Button::image(egui::Image::new((id, THUMB)).corner_radius(3.0))),
                                None => ui.add(egui::Button::new(&v.name).min_size(THUMB)),
                            };
                            let resp = resp.on_hover_text(format!("Mở lại \"{}\"", v.name));
                            if resp.clicked() {
                                action = Some(ViewAction::Restore(i));
                            }
                            resp.context_menu(|ui| {
                                if ui.button("✏ Đổi tên").clicked() {
                                    state.renaming = Some((i, v.name.clone()));
                                    ui.close();
                                }
                                if ui.button("🔄 Cập nhật theo view hiện tại").clicked() {
                                    action = Some(ViewAction::Update(i));
                                    ui.close();
                                }
                                if ui.button("🗑 Xoá").clicked() {
                                    action = Some(ViewAction::Delete(i));
                                    ui.close();
                                }
                            });
                            match &mut state.renaming {
                                Some((ri, text)) if *ri == i => {
                                    let r = ui.add(egui::TextEdit::singleline(text).desired_width(THUMB.x));
                                    r.request_focus();
                                    if r.lost_focus() {
                                        let name = text.trim().to_owned();
                                        if !name.is_empty() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                            action = Some(ViewAction::Rename(i, name));
                                        }
                                        state.renaming = None;
                                    }
                                }
                                _ => {
                                    ui.add(egui::Label::new(RichText::new(&v.name).small()).truncate());
                                }
                            }
                        });
                    }
                });
            });
        });
    action
}
