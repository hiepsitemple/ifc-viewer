//! Ghi chú (mark) gắn vào cấu kiện: một nhãn chữ có mũi tên chỉ vào điểm trên cấu kiện,
//! nội dung lấy từ thuộc tính được chọn hoặc tự gõ. Lưu theo tập file đang mở.

use std::collections::{BTreeMap, BTreeSet};

use egui::{Color32, Pos2, Rect, RichText, Stroke};
use glam::{Mat4, Vec3};
use ifc_core::{ElementIndex, IfcModel};
use serde::{Deserialize, Serialize};

use crate::gizmo::project;

#[derive(Clone, Serialize, Deserialize)]
pub struct Note {
    /// Id trong máy (không gửi lên server).
    #[serde(default)]
    pub id: u64,
    /// Điểm mũi tên chỉ vào (toạ độ cảnh).
    pub anchor: [f32; 3],
    /// Vị trí nhãn so với điểm chỉ (px màn hình).
    pub offset: [f32; 2],
    pub text: String,
    /// GlobalId của cấu kiện (để biết ghi chú của cấu kiện nào).
    #[serde(default)]
    pub global_id: Option<String>,
    #[serde(default)]
    pub element_label: Option<String>,
    /// Trạng thái: "open" (mở) hoặc "done" (đã xử lý).
    #[serde(default = "open_status")]
    pub status: String,
    // Các trường dưới do server quản (ghi chú dùng chung trong dự án).
    #[serde(default)]
    pub server_id: Option<i64>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub author_id: Option<i64>,
    #[serde(default)]
    pub created: i64,
    #[serde(default)]
    pub replies: Vec<api_types::NoteReply>,
}

pub const STATUS_OPEN: &str = "open";
pub const STATUS_DONE: &str = "done";

fn open_status() -> String {
    STATUS_OPEN.to_owned()
}

impl Note {
    /// Ghi chú mới tại `anchor` (toạ độ cảnh), gắn với cấu kiện có GlobalId / nhãn cho trước.
    pub fn new(anchor: [f32; 3], text: String, global_id: Option<String>, element_label: Option<String>) -> Self {
        Note {
            id: 0,
            anchor,
            offset: [70.0, -60.0],
            text,
            global_id,
            element_label,
            status: open_status(),
            server_id: None,
            author: None,
            author_id: None,
            created: 0,
            replies: Vec::new(),
        }
    }

    pub fn is_done(&self) -> bool {
        self.status == STATUS_DONE
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct NoteStore {
    pub by_file: BTreeMap<String, Vec<Note>>,
    #[serde(default = "yes")]
    pub visible: bool,
    #[serde(default)]
    next_id: u64,
}

fn yes() -> bool {
    true
}

impl NoteStore {
    pub fn list(&self, key: &Option<String>) -> &[Note] {
        key.as_ref().and_then(|k| self.by_file.get(k)).map(|v| v.as_slice()).unwrap_or(&[])
    }

    pub fn list_mut(&mut self, key: &Option<String>) -> Option<&mut Vec<Note>> {
        Some(self.by_file.entry(key.clone()?).or_default())
    }

    /// Id mới cho một ghi chú trong máy.
    pub fn alloc_id(&mut self) -> u64 {
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Thêm ghi chú; trả về id của nó.
    pub fn add(&mut self, key: &Option<String>, mut note: Note) -> u64 {
        note.id = self.alloc_id();
        let id = note.id;
        if let Some(l) = self.list_mut(key) {
            l.push(note);
        }
        id
    }

    /// Xoá ghi chú `id`; trả về nó nếu có.
    pub fn take(&mut self, id: u64) -> Option<Note> {
        for l in self.by_file.values_mut() {
            if let Some(i) = l.iter().position(|n| n.id == id) {
                return Some(l.remove(i));
            }
        }
        None
    }

    pub fn remove(&mut self, key: &Option<String>, id: u64) {
        if let Some(l) = self.list_mut(key) {
            l.retain(|n| n.id != id);
        }
    }
}

/// Vùng nhãn và nút ✖ của từng ghi chú ở khung hình trước (để kéo / xoá / sửa).
#[derive(Default)]
pub struct NoteHits {
    pub labels: Vec<(u64, Rect)>,
    pub deletes: Vec<(u64, Rect)>,
}

impl NoteHits {
    pub fn label_at(&self, p: Pos2) -> Option<u64> {
        self.labels.iter().rev().find(|(_, r)| r.contains(p)).map(|(id, _)| *id)
    }

    pub fn delete_at(&self, p: Pos2) -> Option<u64> {
        self.deletes.iter().find(|(_, r)| r.contains(p)).map(|(id, _)| *id)
    }
}

const NOTE_COLOR: Color32 = Color32::from_rgb(200, 60, 40);

/// Vẽ các ghi chú. `hot`: ghi chú đang rê chuột / kéo.
pub fn draw(painter: &egui::Painter, notes: &[Note], vp: &Mat4, rect: Rect, pointer: Option<Pos2>, hits: &mut NoteHits) {
    hits.labels.clear();
    hits.deletes.clear();
    for n in notes {
        let Some(anchor) = project(vp, rect, Vec3::from(n.anchor)) else { continue };
        let text = if n.is_done() { format!("✔ {}", n.text) } else { n.text.clone() };
        let galley = painter.layout(text, egui::FontId::proportional(15.0), Color32::from_gray(20), 260.0);
        let box_size = galley.size() + egui::vec2(12.0, 8.0);
        let center = anchor + egui::vec2(n.offset[0], n.offset[1]);
        let r = Rect::from_center_size(center, box_size);
        // Mũi tên: từ điểm gần nhất trên viền nhãn tới điểm chỉ.
        let from = Pos2::new(anchor.x.clamp(r.left(), r.right()), anchor.y.clamp(r.top(), r.bottom()));
        // Viền trắng dưới mũi tên để nổi trên mọi màu nền.
        painter.line_segment([from, anchor], Stroke::new(4.0, Color32::from_rgba_unmultiplied(255, 255, 255, 200)));
        painter.line_segment([from, anchor], Stroke::new(1.8, NOTE_COLOR));
        let dir = (anchor - from).normalized();
        if dir.length() > 0.5 {
            let side = egui::vec2(-dir.y, dir.x);
            let tip = vec![anchor, anchor - dir * 11.0 + side * 4.5, anchor - dir * 11.0 - side * 4.5];
            painter.add(egui::Shape::convex_polygon(tip, NOTE_COLOR, Stroke::new(1.0, Color32::WHITE)));
        }
        painter.circle_filled(anchor, 2.5, NOTE_COLOR);
        let hot = pointer.is_some_and(|p| r.expand(12.0).contains(p));
        painter.rect(
            r,
            5.0,
            if n.is_done() { Color32::from_rgba_unmultiplied(226, 245, 226, 235) } else { Color32::from_rgba_unmultiplied(255, 252, 235, 240) },
            Stroke::new(if hot { 2.0 } else { 1.2 }, NOTE_COLOR),
            egui::StrokeKind::Inside,
        );
        painter.galley(r.min + egui::vec2(6.0, 4.0), galley, Color32::from_gray(20));
        hits.labels.push((n.id, r));
        if hot {
            let x = Rect::from_center_size(r.right_top() + egui::vec2(2.0, -2.0), egui::vec2(16.0, 16.0));
            painter.circle_filled(x.center(), 8.0, Color32::from_rgb(200, 50, 50));
            painter.text(x.center(), egui::Align2::CENTER_CENTER, "✖", egui::FontId::proportional(12.0), Color32::WHITE);
            hits.deletes.push((n.id, x));
        }
    }
}

/// Một dòng thuộc tính có thể đưa vào ghi chú: (nhóm, tên, giá trị).
type Field = (String, String, String);

/// Các thuộc tính của phần tử, theo nhóm.
fn fields(m: &IfcModel, e: ElementIndex) -> Vec<Field> {
    let el = m.element(e);
    let base = "Thuộc tính cơ bản".to_owned();
    let mut out = Vec::new();
    let mut push = |g: &str, k: &str, v: Option<String>| {
        if let Some(v) = v.filter(|v| !v.trim().is_empty() && v != "—") {
            out.push((g.to_owned(), k.to_owned(), v));
        }
    };
    push(&base, "Tên", el.name.clone());
    push(&base, "Loại IFC", Some(el.ifc_type.clone()));
    push(&base, "Tag", el.tag.clone());
    push(&base, "ObjectType", el.object_type.clone());
    push(&base, "Type", el.type_object.as_ref().and_then(|t| t.name.clone()));
    push(&base, "Tầng", el.storey.map(|s| m.element(s).label()));
    push(&base, "GlobalId", Some(el.global_id.clone()));
    for &p in &el.property_sets {
        let ps = &m.property_sets[p as usize];
        for prop in &ps.properties {
            let v = prop.value.to_string();
            let v = match &prop.unit {
                Some(u) if v != "—" => format!("{v} {u}"),
                _ => v,
            };
            push(&ps.name, &prop.name, Some(v));
        }
    }
    out
}

#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Props,
    Manual,
}

/// Hộp thoại tạo / sửa ghi chú.
pub struct NoteEditor {
    pub open: bool,
    /// Ghi chú mới cho phần tử `element` tại điểm `anchor`.
    target: Option<(ElementIndex, Vec3)>,
    /// Đang sửa ghi chú có id này.
    editing: Option<u64>,
    mode: Mode,
    text: String,
    chosen: BTreeSet<(String, String)>,
    show_names: bool,
    search: String,
}

impl Default for NoteEditor {
    fn default() -> Self {
        Self {
            open: false,
            target: None,
            editing: None,
            mode: Mode::Props,
            text: String::new(),
            chosen: [("Thuộc tính cơ bản".to_owned(), "Tên".to_owned())].into_iter().collect(),
            show_names: true,
            search: String::new(),
        }
    }
}

/// Kết quả của hộp thoại.
pub enum NoteResult {
    Add(Note),
    Update(u64, String),
}

impl NoteEditor {
    pub fn new_for(&mut self, element: ElementIndex, anchor: Vec3) {
        self.open = true;
        self.target = Some((element, anchor));
        self.editing = None;
        self.text.clear();
        self.search.clear();
    }

    pub fn edit(&mut self, note: &Note) {
        self.open = true;
        self.target = None;
        self.editing = Some(note.id);
        self.mode = Mode::Manual;
        self.text = note.text.clone();
    }

    pub fn ui(&mut self, ctx: &egui::Context, model: Option<&IfcModel>) -> Option<NoteResult> {
        if !self.open {
            return None;
        }
        let mut result = None;
        let mut open = true;
        let mut close = false;
        let title = if self.editing.is_some() { "📝 Sửa ghi chú" } else { "📝 Thêm ghi chú" };
        egui::Window::new(title).open(&mut open).collapsible(false).resizable(true).default_width(380.0).show(ctx, |ui| {
            let element = self.target.map(|(e, _)| e);
            if let (Some(m), Some(e)) = (model, element) {
                ui.label(RichText::new(m.element(e).label()).strong());
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.mode, Mode::Props, "Theo thuộc tính");
                    ui.selectable_value(&mut self.mode, Mode::Manual, "Tự nhập");
                });
                ui.separator();
            }
            let props_text = match (model, element) {
                (Some(m), Some(e)) if self.mode == Mode::Props => {
                    let fields = fields(m, e);
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("🔎 tìm thuộc tính").desired_width(180.0));
                        ui.checkbox(&mut self.show_names, "Hiện tên thuộc tính");
                    });
                    let search = self.search.trim().to_lowercase();
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        let mut last = String::new();
                        for (g, k, v) in &fields {
                            if !search.is_empty() && !k.to_lowercase().contains(&search) && !g.to_lowercase().contains(&search) {
                                continue;
                            }
                            if *g != last {
                                ui.label(RichText::new(g).small().weak());
                                last = g.clone();
                            }
                            let key = (g.clone(), k.clone());
                            let mut on = self.chosen.contains(&key);
                            if ui.checkbox(&mut on, format!("{k}: {v}")).changed() {
                                if on {
                                    self.chosen.insert(key);
                                } else {
                                    self.chosen.remove(&key);
                                }
                            }
                        }
                    });
                    // Giữ thứ tự hiện trong danh sách.
                    let lines: Vec<String> = fields
                        .iter()
                        .filter(|(g, k, _)| self.chosen.contains(&(g.clone(), k.clone())))
                        .map(|(_, k, v)| if self.show_names { format!("{k}: {v}") } else { v.clone() })
                        .collect();
                    Some(lines.join("\n"))
                }
                _ => None,
            };
            if self.mode == Mode::Manual || element.is_none() {
                ui.add(egui::TextEdit::multiline(&mut self.text).desired_rows(4).desired_width(f32::INFINITY).hint_text("Nội dung ghi chú…"));
            }
            let text = props_text.unwrap_or_else(|| self.text.clone());
            if !text.trim().is_empty() {
                ui.separator();
                ui.weak("Xem trước:");
                egui::Frame::group(ui.style()).fill(Color32::from_rgb(255, 252, 235)).show(ui, |ui| {
                    ui.label(&text);
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                let ok = if self.editing.is_some() { "Lưu" } else { "Thêm ghi chú" };
                if ui.add_enabled(!text.trim().is_empty(), egui::Button::new(ok)).clicked() {
                    result = Some(match (self.editing, self.target) {
                        (Some(id), _) => NoteResult::Update(id, text.clone()),
                        (None, Some((e, anchor))) => NoteResult::Add(Note {
                            id: 0,
                            anchor: anchor.to_array(),
                            offset: [70.0, -60.0],
                            text: text.clone(),
                            global_id: model.map(|m| m.element(e).global_id.clone()),
                            element_label: model.map(|m| m.element(e).label()),
                            status: open_status(),
                            server_id: None,
                            author: None,
                            author_id: None,
                            created: 0,
                            replies: Vec::new(),
                        }),
                        (None, None) => return,
                    });
                    close = true;
                }
                if ui.button("Huỷ").clicked() {
                    close = true;
                }
            });
        });
        if !open || close {
            self.open = false;
        }
        result
    }
}
