//! So sánh hai phiên bản của một mô hình: ghép cấu kiện theo GlobalId rồi tô màu.
//!
//! - Xanh lá: chỉ có trong bản mới (thêm).
//! - Đỏ: chỉ có trong bản cũ (bị xoá) — hiện hình của bản cũ.
//! - Vàng cam: có trong cả hai nhưng khác thuộc tính, loại, tên, tầng hoặc vị trí / kích thước.
//! - Xám mờ: không đổi.
//!
//! Phần còn lại của bản cũ bị ẩn để không chồng lên bản mới.

use crate::i18n::tr;
use std::collections::BTreeMap;
use std::ops::Range;

use egui::{Color32, RichText};
use ifc_core::{Aabb, ElementIndex, IfcModel};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::app::ViewerApp;
use crate::scene::{Overlay, Scene};

pub const ADDED: [u8; 3] = [40, 170, 70];
pub const REMOVED: [u8; 3] = [215, 50, 45];
pub const CHANGED: [u8; 3] = [240, 160, 20];
const SAME: [u8; 3] = [170, 170, 170];
/// Độ trong suốt của phần không đổi (%).
const SAME_ALPHA: u8 = 80;
/// Lệch hộp bao dưới mức này (mét) coi như không đổi.
const TOLERANCE: f32 = 0.002;

pub struct Change {
    pub new: ElementIndex,
    pub reasons: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Added,
    Removed,
    Changed,
}

pub struct Compare {
    pub old_name: String,
    pub new_name: String,
    pub old: Range<u32>,
    pub added: Vec<ElementIndex>,
    pub removed: Vec<ElementIndex>,
    pub changed: Vec<Change>,
    pub same: Vec<ElementIndex>,
    /// Hiện nhóm: thêm, xoá, sửa, không đổi.
    pub show: [bool; 4],
    pub tab: Tab,
    pub filter: String,
    pub open: bool,
}

/// Cấu kiện được so sánh (bỏ phần tử không gian: dự án, công trình, tầng…).
fn comparable(m: &IfcModel, i: ElementIndex) -> bool {
    let e = m.element(i);
    !e.is_spatial && !e.global_id.is_empty()
}

fn props(m: &IfcModel, i: ElementIndex) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    for &p in &m.element(i).property_sets {
        let ps = &m.property_sets[p as usize];
        for prop in &ps.properties {
            let v = prop.value.to_string();
            let v = match &prop.unit {
                Some(u) => format!("{v} {u}"),
                None => v,
            };
            out.insert((ps.name.clone(), prop.name.clone()), v);
        }
    }
    out
}

fn opt(s: &Option<String>) -> &str {
    s.as_deref().unwrap_or("—")
}

/// Khác nhau giữa phần tử `a` (bản cũ) và `b` (bản mới); rỗng nếu như nhau.
fn diff(m: &IfcModel, bounds: &[Aabb], a: ElementIndex, b: ElementIndex) -> Vec<String> {
    let (ea, eb) = (m.element(a), m.element(b));
    let mut out = Vec::new();
    let mut field = |label: &str, x: &str, y: &str| {
        if x != y {
            out.push(format!("{label}: {x} → {y}"));
        }
    };
    field(tr("Loại"), &ea.ifc_type, &eb.ifc_type);
    field(tr("Tên"), opt(&ea.name), opt(&eb.name));
    field("Tag", opt(&ea.tag), opt(&eb.tag));
    field("ObjectType", opt(&ea.object_type), opt(&eb.object_type));
    let ty = |e: &ifc_core::Element| e.type_object.as_ref().and_then(|t| t.name.clone());
    field("Type", opt(&ty(ea)), opt(&ty(eb)));
    let storey = |e: &ifc_core::Element| e.storey.map(|s| m.element(s).label());
    field(tr("Tầng"), opt(&storey(ea)), opt(&storey(eb)));
    let (pa, pb) = (props(m, a), props(m, b));
    for (k, va) in &pa {
        match pb.get(k) {
            Some(vb) if vb != va => out.push(format!("{}.{}: {va} → {vb}", k.0, k.1)),
            None => out.push(trf!("{}.{}: {va} → (bỏ)", k.0, k.1; va = va)),
            _ => {}
        }
    }
    for (k, vb) in &pb {
        if !pa.contains_key(k) {
            out.push(trf!("{}.{}: (mới) {vb}", k.0, k.1; vb = vb));
        }
    }
    let (ba, bb) = (bounds[a as usize], bounds[b as usize]);
    if ba.is_valid() != bb.is_valid() {
        out.push(tr("Hình học: có ↔ không có").into());
    } else if ba.is_valid() {
        let d = (0..3).map(|k| (ba.min[k] - bb.min[k]).abs().max((ba.max[k] - bb.max[k]).abs())).fold(0.0f32, f32::max);
        if d > TOLERANCE {
            out.push(trf!("Vị trí / kích thước: lệch tới {:.0} mm", d * 1000.0));
        }
    }
    out
}

/// So sánh bản cũ (đoạn `old`) với bản mới (đoạn `new`) trong cùng một cảnh.
pub fn compute(m: &IfcModel, bounds: &[Aabb], old: Range<u32>, new: Range<u32>) -> (Vec<ElementIndex>, Vec<ElementIndex>, Vec<Change>, Vec<ElementIndex>) {
    let index = |r: &Range<u32>| -> FxHashMap<&str, ElementIndex> {
        r.clone().filter(|&i| comparable(m, i)).map(|i| (m.element(i).global_id.as_str(), i)).collect()
    };
    let (io, inew) = (index(&old), index(&new));
    let mut added = Vec::new();
    let mut changed = Vec::new();
    let mut same = Vec::new();
    for i in new.clone().filter(|&i| comparable(m, i)) {
        match io.get(m.element(i).global_id.as_str()) {
            None => added.push(i),
            Some(&o) => {
                let reasons = diff(m, bounds, o, i);
                if reasons.is_empty() {
                    same.push(i);
                } else {
                    changed.push(Change { new: i, reasons });
                }
            }
        }
    }
    let removed = old.filter(|&i| comparable(m, i) && !inew.contains_key(m.element(i).global_id.as_str())).collect();
    (added, removed, changed, same)
}

impl Compare {
    pub fn new(scene: &Scene, old_name: String, old: Range<u32>, new_name: String, new: Range<u32>) -> Self {
        let (added, removed, changed, same) = compute(&scene.model, &scene.geometry.element_bounds, old.clone(), new);
        let tab = if !changed.is_empty() {
            Tab::Changed
        } else if !added.is_empty() {
            Tab::Added
        } else {
            Tab::Removed
        };
        Self {
            old_name,
            new_name,
            old,
            added,
            removed,
            changed,
            same,
            show: [true; 4],
            tab,
            filter: String::new(),
            open: true,
        }
    }

    /// Lớp tô màu / ẩn / làm mờ cho cảnh theo các nhóm đang bật.
    pub fn overlay(&self) -> Overlay {
        let mut o = Overlay::default();
        // Bản cũ: chỉ hiện phần bị xoá.
        let removed: FxHashSet<ElementIndex> = self.removed.iter().copied().collect();
        for i in self.old.clone() {
            if !removed.contains(&i) || !self.show[1] {
                o.hidden.insert(i);
            }
        }
        for &i in &self.removed {
            o.colors.insert(i, REMOVED);
        }
        let mut paint = |list: &mut dyn Iterator<Item = ElementIndex>, show: bool, color: [u8; 3], alpha: u8| {
            for i in list {
                if show {
                    o.colors.insert(i, color);
                    if alpha > 0 {
                        o.ghost.insert(i, alpha);
                    }
                } else {
                    o.hidden.insert(i);
                }
            }
        };
        paint(&mut self.added.iter().copied(), self.show[0], ADDED, 0);
        paint(&mut self.changed.iter().map(|c| c.new), self.show[2], CHANGED, 0);
        paint(&mut self.same.iter().copied(), self.show[3], SAME, SAME_ALPHA);
        o
    }
}

/// Cửa sổ kết quả so sánh.
pub fn compare_window(app: &mut ViewerApp, ctx: &egui::Context) {
    let Some(c) = &mut app.compare else { return };
    let mut open = c.open;
    let mut refresh = false;
    let mut focus: Option<ElementIndex> = None;
    let mut stop = false;
    let Some(scene) = &app.scene else { return };
    // Góc dưới bên trái khung 3D, để không che mô hình.
    let pos = egui::pos2(app.last_viewport.left() + 10.0, (app.last_viewport.bottom() - 430.0).max(app.last_viewport.top() + 10.0));
    egui::Window::new(tr("⚖ So sánh phiên bản")).open(&mut open).default_width(400.0).default_pos(pos).show(ctx, |ui| {
        ui.label(trf!("Bản cũ: {}", c.old_name));
        ui.label(trf!("Bản mới: {}", c.new_name));
        ui.separator();
        let swatch = |ui: &mut egui::Ui, c: [u8; 3]| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 2.0, Color32::from_rgb(c[0], c[1], c[2]));
        };
        let rows = [
            (tr("Thêm mới"), c.added.len(), ADDED),
            (tr("Bị xoá"), c.removed.len(), REMOVED),
            (tr("Đã sửa"), c.changed.len(), CHANGED),
            (tr("Không đổi"), c.same.len(), SAME),
        ];
        egui::Grid::new("compare-legend").num_columns(3).show(ui, |ui| {
            for (k, (label, n, color)) in rows.iter().enumerate() {
                swatch(ui, *color);
                if ui.checkbox(&mut c.show[k], *label).changed() {
                    refresh = true;
                }
                ui.label(n.to_string());
                ui.end_row();
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.selectable_value(&mut c.tab, Tab::Changed, trf!("Đã sửa ({})", c.changed.len()));
            ui.selectable_value(&mut c.tab, Tab::Added, trf!("Thêm ({})", c.added.len()));
            ui.selectable_value(&mut c.tab, Tab::Removed, trf!("Xoá ({})", c.removed.len()));
        });
        ui.add(egui::TextEdit::singleline(&mut c.filter).hint_text(tr("🔎 lọc theo tên, loại, thay đổi")).desired_width(f32::INFINITY));
        let f = c.filter.trim().to_lowercase();
        let m = &scene.model;
        let matches = |i: ElementIndex, extra: &[String]| {
            f.is_empty()
                || m.element(i).label().to_lowercase().contains(&f)
                || m.element(i).ifc_type.to_lowercase().contains(&f)
                || extra.iter().any(|r| r.to_lowercase().contains(&f))
        };
        egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
            const LIMIT: usize = 500;
            let mut shown = 0;
            match c.tab {
                Tab::Changed => {
                    for ch in c.changed.iter().filter(|ch| matches(ch.new, &ch.reasons)) {
                        shown += 1;
                        if shown > LIMIT {
                            break;
                        }
                        let e = m.element(ch.new);
                        let r = ui.selectable_label(scene.selected == Some(ch.new), format!("{} · {}", e.label(), e.ifc_type));
                        if r.clicked() {
                            focus = Some(ch.new);
                        }
                        ui.indent(("ch", ch.new), |ui| {
                            for (k, reason) in ch.reasons.iter().enumerate() {
                                if k == 4 {
                                    ui.weak(trf!("… và {} thay đổi khác", ch.reasons.len() - 4)).on_hover_text(ch.reasons[4..].join("\n"));
                                    break;
                                }
                                ui.label(RichText::new(reason).small());
                            }
                        });
                    }
                }
                Tab::Added | Tab::Removed => {
                    let list = if c.tab == Tab::Added { &c.added } else { &c.removed };
                    for &i in list.iter().filter(|&&i| matches(i, &[])) {
                        shown += 1;
                        if shown > LIMIT {
                            break;
                        }
                        let e = m.element(i);
                        if ui.selectable_label(scene.selected == Some(i), format!("{} · {}", e.label(), e.ifc_type)).clicked() {
                            focus = Some(i);
                        }
                    }
                }
            }
            if shown > LIMIT {
                ui.weak(trf!("Chỉ hiện {LIMIT} dòng đầu; gõ vào ô lọc để thu hẹp."; LIMIT = LIMIT));
            }
            if shown == 0 {
                ui.weak(tr("Không có."));
            }
        });
        ui.separator();
        if ui.button(crate::icons::rich(tr("✖ Kết thúc so sánh"))).clicked() {
            stop = true;
        }
    });
    c.open = open;
    if !open {
        stop = true;
    }
    if refresh {
        let o = c.overlay();
        if let Some(s) = &mut app.scene {
            s.overlay = Some(o);
            s.touch();
        }
    }
    if let Some(i) = focus {
        if let Some(s) = &mut app.scene {
            s.select(Some(i));
            let b = s.bounds_of(i);
            if b.is_valid() {
                let aspect = app.last_viewport.aspect_ratio();
                app.camera.fit(&b, if aspect.is_finite() { aspect } else { 1.5 });
            }
        }
    }
    if stop {
        app.stop_compare();
    }
}

impl ViewerApp {
    /// Bắt đầu so sánh file `old` (bản cũ) với file `new` (bản mới).
    pub(crate) fn start_compare(&mut self, old: u64, new: u64) {
        let (Some(fo), Some(fn_)) = (self.dir.file(old), self.dir.file(new)) else { return };
        let (Some(po), Some(pn)) = (fo.part.as_ref(), fn_.part.as_ref()) else {
            return self.notify(tr("Hai file phải đang nạp trong mô hình"), true);
        };
        let Some(scene) = &mut self.scene else { return };
        let c = Compare::new(scene, fo.display().to_owned(), po.elements.clone(), fn_.display().to_owned(), pn.elements.clone());
        scene.overlay = Some(c.overlay());
        scene.touch();
        let msg = trf!("So sánh: {} thêm, {} xoá, {} sửa, {} không đổi", c.added.len(), c.removed.len(), c.changed.len(), c.same.len());
        self.compare = Some(c);
        self.notify(msg, false);
    }

    pub(crate) fn stop_compare(&mut self) {
        self.compare = None;
        if let Some(s) = &mut self.scene {
            s.overlay = None;
            s.touch();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(bytes: &[u8]) -> ifc_core::LoadedModel {
        ifc_core::load(bytes, &|_| {}).unwrap()
    }

    #[test]
    fn detects_added_removed_and_changed() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
        let old = std::fs::read(path).unwrap();
        // Bản mới: đổi tên tường B, đổi GlobalId tường A (= xoá A, thêm một tường mới).
        let text = String::from_utf8_lossy(&old)
            .replace("IFCWALL('XMX4DtietEnOW5t0Pkt8ge',$,'T", "IFCWALL('XMX4DtietEnOW5t0Pkt8ge',$,'Moi T")
            .replace("6BsZ50gGXKus1E9J4lItG5", "0000000000000000000NEW");
        let a = load(&old);
        let b = load(text.as_bytes());
        let mut scene = Scene::new("so-sanh".into(), a.model, a.geometry);
        let n_old = scene.model.elements.len() as u32;
        let part = scene.append(b.model, b.geometry);
        let (added, removed, changed, same) = compute(&scene.model, &scene.geometry.element_bounds, 0..n_old, part.elements.clone());
        let gid = |i: &ElementIndex| scene.model.element(*i).global_id.clone();
        assert_eq!(added.iter().map(gid).collect::<Vec<_>>(), ["0000000000000000000NEW"]);
        assert_eq!(removed.iter().map(gid).collect::<Vec<_>>(), ["6BsZ50gGXKus1E9J4lItG5"]);
        assert_eq!(changed.len(), 1, "{:?}", changed.iter().map(|c| &c.reasons).collect::<Vec<_>>());
        assert!(changed[0].reasons[0].starts_with("Tên:"), "{:?}", changed[0].reasons);
        assert!(!same.is_empty());
        // Một file với chính nó: không có khác biệt.
        let (a2, r2, c2, _) = compute(&scene.model, &scene.geometry.element_bounds, 0..n_old, 0..n_old);
        assert!(a2.is_empty() && r2.is_empty() && c2.is_empty());
    }
}
