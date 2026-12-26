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
            uid: next_uid(),
            server_id: None,
            author: None,
            author_id: None,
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
    /// Vẽ ảnh thu nhỏ còn thiếu của view `i`.
    Thumb(usize),
}

/// Trạng thái tạm của dải (đang đổi tên…).
#[derive(Default)]
pub struct StripState {
    pub renaming: Option<(usize, String)>,
}

/// Vẽ dải view trong vùng `rect` (đáy khung 3D). Trả về thao tác nếu có.
pub fn panel_ui(ui: &mut egui::Ui, views: &[SavedView], state: &mut StripState) -> Option<ViewAction> {
    let mut action = None;
    if ui
        .button(crate::icons::rich(tr("📷 Lưu view hiện tại")))
        .on_hover_text(tr("Lưu góc nhìn, mặt cắt và trạng thái ẩn/hiện hiện tại"))
        .clicked()
    {
        action = Some(ViewAction::Save);
    }
    ui.weak(tr("Bấm ảnh để mở lại · chuột phải để đổi tên / cập nhật / xoá"));
    ui.separator();
    if views.is_empty() {
        ui.weak(tr("Chưa có view nào."));
        return action;
    }
    // Ảnh co theo bề rộng bảng: 1 hoặc 2 cột.
    let avail = ui.available_width();
    let cols = if avail >= 2.0 * 150.0 + 8.0 { 2 } else { 1 };
    let w = ((avail - 8.0 * (cols as f32 - 1.0)) / cols as f32).clamp(110.0, 260.0);
    let size = Vec2::new(w, w * THUMB.y / THUMB.x);
    egui::ScrollArea::vertical().auto_shrink([false; 2]).id_salt("saved-views").show(ui, |ui| {
        egui::Grid::new("saved-views-grid").spacing([8.0, 8.0]).show(ui, |ui| {
            for (i, v) in views.iter().enumerate() {
                ui.vertical(|ui| {
                    ui.set_width(size.x);
                    let resp = match v.thumb {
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
                        if ui.button(crate::icons::rich(tr("🗑 Xoá"))).clicked() {
                            action = Some(ViewAction::Delete(i));
                            ui.close();
                        }
                    });
                    match &mut state.renaming {
                        Some((ri, text)) if *ri == i => {
                            let r = ui.add(egui::TextEdit::singleline(text).desired_width(size.x));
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
                            ui.add(egui::Label::new(RichText::new(&v.name)).truncate());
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
