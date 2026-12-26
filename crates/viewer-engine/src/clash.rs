//! Kiểm tra va chạm giữa hai nhóm cấu kiện (ví dụ STR với MEP).
//!
//! 1. Lọc nhanh: hai hộp bao chồng nhau, phần chồng dày hơn dung sai theo cả ba trục
//!    (cấu kiện chỉ chạm mặt nhau, như dầm gối lên cột, không tính).
//! 2. Kiểm tra chính xác: có cạnh tam giác của khối này cắt qua mặt khối kia,
//!    hoặc một khối nằm trọn trong khối kia.

use crate::i18n::tr;
use std::ops::Range;

use egui::RichText;
use glam::Vec3;
use ifc_core::{Aabb, ElementIndex, ModelGeometry};
use rustc_hash::FxHashMap;

use crate::app::ViewerApp;
use crate::directory::Directory;

/// Loại bỏ qua mặc định: phụ kiện nhỏ thường cố ý xuyên vào cấu kiện khác.
const SKIP_TYPES: &[&str] = &["ifcfastener", "ifcmechanicalfastener", "ifcdiscreteaccessory", "ifcopeningelement", "ifcvirtualelement", "ifcspace", "ifcannotation", "ifcgrid"];

/// Một nhóm để so: tất cả, một thư mục (gồm thư mục con) hoặc một file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Set {
    All,
    Folder(u64),
    File(u64),
}

impl Set {
    pub fn label(self, dir: &Directory) -> String {
        match self {
            Set::All => tr("Tất cả file đang nạp").into(),
            Set::Folder(id) => format!("\u{E24A} {}", dir.folder_name(Some(id))),
            Set::File(id) => dir.file(id).map(|f| format!("\u{E23A} {}", f.display())).unwrap_or_else(|| tr("(file đã gỡ)").into()),
        }
    }

    /// Các đoạn phần tử thuộc nhóm.
    pub fn ranges(self, dir: &Directory) -> Vec<Range<u32>> {
        dir.loaded()
            .filter(|f| match self {
                Set::All => true,
                Set::File(id) => f.id == id,
                Set::Folder(id) => in_folder(dir, f.folder, id),
            })
            .filter_map(|f| f.part.as_ref().map(|p| p.elements.clone()))
            .collect()
    }
}

/// `folder` có nằm trong (hoặc là) thư mục `root` không.
fn in_folder(dir: &Directory, mut folder: Option<u64>, root: u64) -> bool {
    let mut guard = 0;
    while let Some(f) = folder {
        if f == root {
            return true;
        }
        folder = dir.folders.iter().find(|x| x.id == f).and_then(|x| x.parent);
        guard += 1;
        if guard > 64 {
            break;
        }
    }
    false
}

#[derive(Clone, Debug)]
pub struct Clash {
    pub a: ElementIndex,
    pub b: ElementIndex,
    /// Tâm phần chồng nhau (toạ độ cảnh).
    pub center: [f32; 3],
    /// Bề dày nhỏ nhất của phần hộp bao chồng nhau (m) — gợi ý độ sâu xuyên.
    pub depth: f32,
}

fn overlap(a: &Aabb, b: &Aabb) -> Option<Aabb> {
    let mut o = Aabb::EMPTY;
    for k in 0..3 {
        o.min[k] = a.min[k].max(b.min[k]);
        o.max[k] = a.max[k].min(b.max[k]);
        if o.min[k] > o.max[k] {
            return None;
        }
    }
    Some(o)
}

fn thickness(o: &Aabb) -> f32 {
    (0..3).map(|k| o.max[k] - o.min[k]).fold(f32::INFINITY, f32::min)
}

type Tri = [Vec3; 3];

fn triangles(geo: &ModelGeometry, by_el: &FxHashMap<ElementIndex, Vec<usize>>, e: ElementIndex) -> Vec<Tri> {
    let mut out = Vec::new();
    for &ri in by_el.get(&e).map(|v| v.as_slice()).unwrap_or(&[]) {
        let r = &geo.ranges[ri];
        let idx = if r.transparent { &geo.transparent_indices } else { &geo.opaque_indices };
        let end = ((r.start + r.count) as usize).min(idx.len());
        for t in idx[r.start as usize..end].chunks_exact(3) {
            let p = |i: u32| Vec3::from(geo.vertices[i as usize].position);
            out.push([p(t[0]), p(t[1]), p(t[2])]);
        }
    }
    out
}

fn tri_box(t: &Tri) -> Aabb {
    let mut b = Aabb::EMPTY;
    for p in t {
        b.extend(p.to_array());
    }
    b
}

fn boxes_touch(a: &Aabb, b: &Aabb) -> bool {
    (0..3).all(|k| a.min[k] <= b.max[k] && b.min[k] <= a.max[k])
}

/// Đoạn thẳng p→q cắt tam giác (không tính trường hợp nằm trong mặt phẳng tam giác).
fn segment_hits(p: Vec3, q: Vec3, t: &Tri) -> bool {
    let d = q - p;
    let e1 = t[1] - t[0];
    let e2 = t[2] - t[0];
    let h = d.cross(e2);
    let a = e1.dot(h);
    if a.abs() < 1e-12 {
        return false;
    }
    let f = 1.0 / a;
    let s = p - t[0];
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let qv = s.cross(e1);
    let v = f * d.dot(qv);
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    let tt = f * e2.dot(qv);
    (1e-6..=1.0 - 1e-6).contains(&tt)
}

fn tris_intersect(a: &Tri, b: &Tri) -> bool {
    (0..3).any(|i| segment_hits(a[i], a[(i + 1) % 3], b)) || (0..3).any(|i| segment_hits(b[i], b[(i + 1) % 3], a))
}

/// Điểm `p` nằm trong khối kín `tris` (đếm số lần tia +X cắt mặt).
fn inside(p: Vec3, tris: &[Tri], far: f32) -> bool {
    // Lệch nhẹ để tránh tia đi đúng qua cạnh / đỉnh.
    let q = p + Vec3::new(far, far * 1.3e-3, far * 0.7e-3);
    tris.iter().filter(|t| segment_hits(p, q, t)).count() % 2 == 1
}

/// Hai phần tử có thực sự giao nhau (mặt cắt nhau hoặc khối này nằm trong khối kia).
fn meshes_clash(ta: &[Tri], tb: &[Tri], zone: &Aabb, far: f32) -> bool {
    let near_a: Vec<(&Tri, Aabb)> = ta.iter().map(|t| (t, tri_box(t))).filter(|(_, b)| boxes_touch(b, zone)).collect();
    let near_b: Vec<(&Tri, Aabb)> = tb.iter().map(|t| (t, tri_box(t))).filter(|(_, b)| boxes_touch(b, zone)).collect();
    for (a, ba) in &near_a {
        for (b, bb) in &near_b {
            if boxes_touch(ba, bb) && tris_intersect(a, b) {
                return true;
            }
        }
    }
    if ta.is_empty() || tb.is_empty() {
        return false;
    }
    // Không mặt nào cắt nhau: khối này nằm trọn trong khối kia (một đỉnh nằm trong khối kia),
    // hoặc hai khối trùng khít (tâm vùng chồng nằm trong cả hai).
    let c = Vec3::new((zone.min[0] + zone.max[0]) / 2.0, (zone.min[1] + zone.max[1]) / 2.0, (zone.min[2] + zone.max[2]) / 2.0);
    inside(ta[0][0], tb, far) || inside(tb[0][0], ta, far) || (inside(c, ta, far) && inside(c, tb, far))
}

pub struct Options {
    /// Phần chồng nhau phải dày hơn mức này (m) mới tính.
    pub tolerance: f32,
    pub skip_accessories: bool,
}

/// Tìm va chạm giữa nhóm `a` và `b`. Hai nhóm trùng phần nhau: mỗi cặp chỉ tính một lần.
pub fn find(m: &ifc_core::IfcModel, geo: &ModelGeometry, a: &[Range<u32>], b: &[Range<u32>], opt: &Options, limit: usize) -> (Vec<Clash>, bool) {
    let usable = |e: ElementIndex| {
        let el = m.element(e);
        el.has_geometry
            && !el.is_spatial
            && geo.element_bounds[e as usize].is_valid()
            && !(opt.skip_accessories && SKIP_TYPES.contains(&el.ifc_type.to_ascii_lowercase().as_str()))
            && !SKIP_TYPES[3..].contains(&el.ifc_type.to_ascii_lowercase().as_str())
    };
    let list = |rs: &[Range<u32>]| -> Vec<ElementIndex> {
        let mut v: Vec<ElementIndex> = rs.iter().flat_map(|r| r.clone()).filter(|&e| usable(e)).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let (la, lb) = (list(a), list(b));
    let in_a: rustc_hash::FxHashSet<ElementIndex> = la.iter().copied().collect();
    let in_b: rustc_hash::FxHashSet<ElementIndex> = lb.iter().copied().collect();

    // Quét theo trục X (sweep and prune): mỗi phần tử một lần, đánh dấu thuộc A / B.
    let mut all: Vec<ElementIndex> = la.iter().chain(lb.iter()).copied().collect();
    all.sort_unstable();
    all.dedup();
    let bounds = &geo.element_bounds;
    all.sort_by(|x, y| bounds[*x as usize].min[0].total_cmp(&bounds[*y as usize].min[0]));

    let mut by_el: FxHashMap<ElementIndex, Vec<usize>> = FxHashMap::default();
    for (i, r) in geo.ranges.iter().enumerate() {
        by_el.entry(r.element).or_default().push(i);
    }
    let mut cache: FxHashMap<ElementIndex, Vec<Tri>> = FxHashMap::default();
    let far = {
        let b = geo.bounds;
        ((0..3).map(|k| b.max[k] - b.min[k]).fold(0.0f32, f32::max) * 2.0).max(1.0)
    };
    let mut out = Vec::new();
    let mut truncated = false;
    'outer: for (i, &x) in all.iter().enumerate() {
        let bx = bounds[x as usize];
        for &y in &all[i + 1..] {
            let by = bounds[y as usize];
            if by.min[0] > bx.max[0] {
                break;
            }
            // Một phần tử thuộc A, phần tử kia thuộc B.
            if !((in_a.contains(&x) && in_b.contains(&y)) || (in_b.contains(&x) && in_a.contains(&y))) {
                continue;
            }
            let Some(o) = overlap(&bx, &by) else { continue };
            let depth = thickness(&o);
            if depth <= opt.tolerance {
                continue;
            }
            let tx = cache.entry(x).or_insert_with(|| triangles(geo, &by_el, x)).clone();
            let ty = cache.entry(y).or_insert_with(|| triangles(geo, &by_el, y));
            if meshes_clash(&tx, ty, &o, far) {
                let center = [(o.min[0] + o.max[0]) / 2.0, (o.min[1] + o.max[1]) / 2.0, (o.min[2] + o.max[2]) / 2.0];
                let (a, b) = if in_a.contains(&x) && in_b.contains(&y) { (x, y) } else { (y, x) };
                out.push(Clash { a, b, center, depth });
                if out.len() >= limit {
                    truncated = true;
                    break 'outer;
                }
            }
        }
    }
    out.sort_by(|p, q| q.depth.total_cmp(&p.depth));
    (out, truncated)
}

pub struct ClashState {
    pub open: bool,
    pub a: Set,
    pub b: Set,
    pub tolerance_mm: f32,
    pub skip_accessories: bool,
    pub results: Vec<Clash>,
    pub truncated: bool,
    pub ran: bool,
    pub current: Option<usize>,
}

impl Default for ClashState {
    fn default() -> Self {
        Self { open: false, a: Set::All, b: Set::All, tolerance_mm: 10.0, skip_accessories: true, results: Vec::new(), truncated: false, ran: false, current: None }
    }
}

const LIMIT: usize = 5000;

fn set_combo(ui: &mut egui::Ui, id: &str, dir: &Directory, value: &mut Set) -> bool {
    let before = *value;
    egui::ComboBox::from_id_salt(id).width(220.0).selected_text(value.label(dir)).show_ui(ui, |ui| {
        ui.selectable_value(value, Set::All, Set::All.label(dir));
        for f in &dir.folders {
            let s = Set::Folder(f.id);
            ui.selectable_value(value, s, s.label(dir));
        }
        for f in dir.loaded() {
            let s = Set::File(f.id);
            ui.selectable_value(value, s, s.label(dir));
        }
    });
    *value != before
}

pub fn clash_window(app: &mut ViewerApp, ctx: &egui::Context) {
    if !app.clash.open {
        return;
    }
    if app.scene.is_none() {
        app.clash.open = false;
        return;
    }
    let mut open = true;
    let mut run = false;
    let mut focus: Option<usize> = None;
    let mut note: Option<usize> = None;
    {
        let c = &mut app.clash;
        let dir = &app.dir;
        let scene = app.scene.as_ref().unwrap();
        egui::Window::new(tr("💥 Kiểm tra va chạm")).open(&mut open).default_width(480.0).default_height(440.0).show(ctx, |ui| {
            egui::Grid::new("clash-opts").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label(tr("Nhóm A"));
                if set_combo(ui, "clash-a", dir, &mut c.a) {
                    c.ran = false;
                }
                ui.end_row();
                ui.label(tr("Nhóm B"));
                if set_combo(ui, "clash-b", dir, &mut c.b) {
                    c.ran = false;
                }
                ui.end_row();
                ui.label(tr("Dung sai"));
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut c.tolerance_mm).range(0.0..=500.0).speed(1.0).suffix(" mm"));
                    ui.weak(tr("chồng nhau mỏng hơn mức này thì bỏ qua"));
                });
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut c.skip_accessories, tr("Bỏ qua bu lông, phụ kiện (IfcFastener, IfcDiscreteAccessory…)"));
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if ui.button(RichText::new(tr("▶ Kiểm tra")).strong()).clicked() {
                    run = true;
                }
                if c.a == c.b {
                    ui.weak(tr("A = B: tìm va chạm giữa các cấu kiện trong cùng nhóm"));
                }
            });
            if !c.ran {
                return;
            }
            ui.separator();
            if c.results.is_empty() {
                ui.label(tr("✔ Không có va chạm."));
                return;
            }
            ui.label(trf!(
                "{} va chạm{}",
                c.results.len(),
                if c.truncated { trf!(" (dừng ở {LIMIT} — thu hẹp nhóm hoặc tăng dung sai)"; LIMIT = LIMIT) } else { String::new() }));
            let m = &scene.model;
            egui::ScrollArea::vertical().max_height((ui.available_height() - 8.0).max(120.0)).auto_shrink([false, true]).show(ui, |ui| {
                for (k, cl) in c.results.iter().enumerate().take(1000) {
                    let (ea, eb) = (m.element(cl.a), m.element(cl.b));
                    ui.horizontal(|ui| {
                        let text = format!("{}. {} ({})  ↔  {} ({})", k + 1, ea.label(), ea.ifc_type, eb.label(), eb.ifc_type);
                        if ui.selectable_label(c.current == Some(k), text).on_hover_text(trf!("Chồng nhau ~{:.0} mm", cl.depth * 1000.0)).clicked() {
                            focus = Some(k);
                        }
                        ui.weak(format!("{:.0} mm", cl.depth * 1000.0));
                        if ui.small_button("\u{E34C}").on_hover_text(tr("Tạo ghi chú tại chỗ va chạm")).clicked() {
                            note = Some(k);
                        }
                    });
                }
                if c.results.len() > 1000 {
                    ui.weak(tr("Chỉ hiện 1000 dòng đầu."));
                }
            });
        });
    }
    if !open {
        app.clash.open = false;
    }
    if run {
        let a = app.clash.a.ranges(&app.dir);
        let b = app.clash.b.ranges(&app.dir);
        let scene = app.scene.as_ref().unwrap();
        let opt = Options { tolerance: app.clash.tolerance_mm / 1000.0, skip_accessories: app.clash.skip_accessories };
        let (res, trunc) = find(&scene.model, &scene.geometry, &a, &b, &opt, LIMIT);
        let msg = if res.is_empty() { tr("Không có va chạm").to_owned() } else { trf!("Tìm thấy {} va chạm", res.len()) };
        app.clash.results = res;
        app.clash.truncated = trunc;
        app.clash.ran = true;
        app.clash.current = None;
        app.notify(msg, false);
    }
    if let Some(k) = focus {
        app.clash.current = Some(k);
        let cl = app.clash.results[k].clone();
        app.select_and_fit(vec![cl.a, cl.b]);
    }
    if let Some(k) = note {
        let cl = app.clash.results[k].clone();
        app.add_clash_note(&cl);
    }
}

impl ViewerApp {
    fn add_clash_note(&mut self, cl: &Clash) {
        let Some(scene) = &self.scene else { return };
        let m = &scene.model;
        let (ea, eb) = (m.element(cl.a), m.element(cl.b));
        let text = trf!("Va chạm: {} ↔ {} (~{:.0} mm)", ea.label(), eb.label(), cl.depth * 1000.0);
        let note = crate::notes::Note::new(cl.center, text, Some(ea.global_id.clone()), Some(ea.label()));
        let key = self.file_key();
        let id = self.notes.add(&key, note);
        self.notes.visible = true;
        self.push_note(id);
        self.notify(tr("Đã tạo ghi chú tại chỗ va chạm"), false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(c: Vec3, h: f32) -> Vec<Tri> {
        let v = |x: f32, y: f32, z: f32| c + Vec3::new(x, y, z) * h;
        let p = [v(-1., -1., -1.), v(1., -1., -1.), v(1., 1., -1.), v(-1., 1., -1.), v(-1., -1., 1.), v(1., -1., 1.), v(1., 1., 1.), v(-1., 1., 1.)];
        let f = [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [2, 3, 7], [2, 7, 6], [1, 2, 6], [1, 6, 5], [3, 0, 4], [3, 4, 7]];
        f.iter().map(|t| [p[t[0]], p[t[1]], p[t[2]]]).collect()
    }

    fn zone(a: &[Tri], b: &[Tri]) -> Option<Aabb> {
        let bb = |t: &[Tri]| {
            let mut x = Aabb::EMPTY;
            t.iter().for_each(|t| x.union(&tri_box(t)));
            x
        };
        overlap(&bb(a), &bb(b))
    }

    #[test]
    fn overlapping_cubes_clash() {
        let (a, b) = (cube(Vec3::ZERO, 1.0), cube(Vec3::new(1.5, 0.3, 0.2), 1.0));
        assert!(meshes_clash(&a, &b, &zone(&a, &b).unwrap(), 100.0));
    }

    #[test]
    fn contained_cube_clashes() {
        let (a, b) = (cube(Vec3::ZERO, 2.0), cube(Vec3::new(0.2, 0.1, 0.0), 0.5));
        assert!(meshes_clash(&a, &b, &zone(&a, &b).unwrap(), 100.0));
    }

    #[test]
    fn separate_cubes_do_not_clash() {
        // Hộp bao chạm nhau ở góc nhưng hai khối xoay lệch — ở đây đơn giản là tách rời theo Z
        let (a, b) = (cube(Vec3::ZERO, 1.0), cube(Vec3::new(0.5, 0.5, 2.5), 1.0));
        assert!(zone(&a, &b).is_none());
    }

    #[test]
    fn duplicate_model_clashes_with_itself() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
        let bytes = std::fs::read(path).unwrap();
        let a = ifc_core::load(&bytes, &|_| {}).unwrap();
        let b = ifc_core::load(&bytes, &|_| {}).unwrap();
        let mut scene = crate::scene::Scene::new("x".into(), a.model, a.geometry);
        let n = scene.model.elements.len() as u32;
        let part = scene.append(b.model, b.geometry);
        let opt = Options { tolerance: 0.01, skip_accessories: true };
        let (res, _) = find(&scene.model, &scene.geometry, &[0..n], &[part.elements.clone()], &opt, 10_000);
        // Mỗi cấu kiện có hình trùng khít bản sao của nó → ít nhất một va chạm mỗi cấu kiện
        let solid = (0..n).filter(|&e| scene.model.element(e).has_geometry && !scene.model.element(e).is_spatial).count();
        assert!(res.len() >= solid / 2, "{} va chạm / {solid} cấu kiện", res.len());
        assert!(res.iter().all(|c| c.a < n && c.b >= n), "cặp phải là A (bản 1) ↔ B (bản 2)");
        // Dung sai rất lớn: không còn va chạm nào
        let big = Options { tolerance: 100.0, skip_accessories: true };
        assert!(find(&scene.model, &scene.geometry, &[0..n], &[part.elements], &big, 10_000).0.is_empty());
    }

    #[test]
    fn folder_nesting() {
        use crate::directory::Folder;
        let mut d = Directory::default();
        d.folders = vec![
            Folder { id: 1, name: "STR".into(), visible: true, parent: None, color: None, transparency: None },
            Folder { id: 2, name: "Tracage".into(), visible: true, parent: Some(1), color: None, transparency: None },
        ];
        assert!(in_folder(&d, Some(2), 1));
        assert!(!in_folder(&d, Some(1), 2));
        assert!(!in_folder(&d, None, 1));
    }
}
