//! Công cụ đo: khoảng cách 2 điểm, điểm – mặt phẳng, điểm – đường thẳng, cao độ một điểm.
//!
//! Bắt điểm (snap) theo thứ tự ưu tiên: đỉnh → trung điểm cạnh → cạnh → mặt. "Cạnh" là cạnh gãy
//! thật của hình (hai mặt kề nhau lệch góc), không tính đường chéo do chia tam giác.

use crate::i18n::tr;
use egui::{Color32, Pos2, Rect, Stroke};
use glam::{Mat4, Vec3};
use ifc_core::{ElementIndex, ModelGeometry};
use rustc_hash::FxHashMap;

use crate::camera::Ray;
use crate::gizmo::project;
use crate::picking::{Hit, PickIndex};

/// Bán kính bắt điểm (px).
const SNAP_VERTEX_PX: f32 = 10.0;
const SNAP_EDGE_PX: f32 = 7.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Distance,
    PointPlane,
    PointLine,
    Elevation,
}

impl Tool {
    pub const ALL: [Tool; 4] = [Tool::Distance, Tool::PointPlane, Tool::PointLine, Tool::Elevation];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Distance => tr("📏 Khoảng cách 2 điểm"),
            Tool::PointPlane => tr("📐 Điểm → mặt phẳng"),
            Tool::PointLine => tr("📐 Điểm → đường thẳng (cạnh)"),
            Tool::Elevation => tr("▽ Cao độ điểm"),
        }
    }

    /// Hướng dẫn theo số điểm đã bấm.
    fn hint(self, step: usize) -> &'static str {
        match (self, step) {
            (Tool::Distance, 0) => tr("📏 Bấm điểm thứ nhất"),
            (Tool::Distance, _) => tr("📏 Bấm điểm thứ hai"),
            (Tool::PointPlane, 0) => tr("📐 Bấm điểm cần đo"),
            (Tool::PointPlane, _) => tr("📐 Bấm lên mặt phẳng tham chiếu"),
            (Tool::PointLine, 0) => tr("📐 Bấm điểm cần đo"),
            (Tool::PointLine, _) => tr("📐 Bấm gần một cạnh để làm đường thẳng tham chiếu"),
            (Tool::Elevation, _) => tr("▽ Bấm điểm cần biết cao độ"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SnapKind {
    Vertex,
    Midpoint,
    Edge,
    Face,
}

#[derive(Clone, Copy, Debug)]
pub struct Snap {
    pub point: Vec3,
    pub kind: SnapKind,
    /// Pháp tuyến mặt bị trúng.
    pub normal: Vec3,
    /// Cạnh gần nhất (nếu bắt vào cạnh / đỉnh / trung điểm).
    pub edge: Option<(Vec3, Vec3)>,
}

/// Một phép đo đã xong.
#[derive(Clone, Copy, Debug)]
pub enum Item {
    Distance { a: Vec3, b: Vec3 },
    /// Điểm `p` tới mặt phẳng qua `q`, pháp tuyến `n`.
    PointPlane { p: Vec3, q: Vec3, n: Vec3 },
    /// Điểm `p` tới đường thẳng qua `a`, `b`.
    PointLine { p: Vec3, a: Vec3, b: Vec3 },
    Elevation { p: Vec3 },
}

impl Item {
    /// Chân đường vuông góc (với phép đo tới mặt / đường).
    fn foot(&self) -> Option<Vec3> {
        match *self {
            Item::PointPlane { p, q, n } => Some(p - n * (p - q).dot(n)),
            Item::PointLine { p, a, b } => {
                let d = (b - a).normalize_or_zero();
                Some(a + d * (p - a).dot(d))
            }
            _ => None,
        }
    }

    /// Giá trị chính (m).
    pub fn value(&self) -> f32 {
        match *self {
            Item::Distance { a, b } => a.distance(b),
            Item::PointPlane { p, .. } | Item::PointLine { p, .. } => self.foot().map_or(0.0, |f| p.distance(f)),
            Item::Elevation { p } => p.z,
        }
    }

    /// Mô tả một dòng (danh sách phép đo). `z0`: cao độ gốc toạ độ của cảnh.
    pub fn describe(&self, z0: f64) -> String {
        match *self {
            Item::Distance { a, b } => {
                let d = b - a;
                format!(
                    "\u{E6B8} {} (ΔX {} · ΔY {} · ΔZ {})",
                    mm(self.value()),
                    mm(d.x.abs()),
                    mm(d.y.abs()),
                    mm(d.z.abs())
                )
            }
            Item::PointPlane { .. } => trf!("📐 Điểm → mặt: {}", mm(self.value())),
            Item::PointLine { .. } => trf!("📐 Điểm → cạnh: {}", mm(self.value())),
            Item::Elevation { p } => trf!("▽ Cao độ {}", elevation(p.z, z0)),
        }
    }
}

/// Định dạng mm, nhóm nghìn bằng dấu cách: 12 345 mm.
pub fn mm(v_m: f32) -> String {
    let v = (v_m * 1000.0).round() as i64;
    let s = v.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    format!("{}{out} mm", if v < 0 { "-" } else { "" })
}

/// Cao độ tuyệt đối (m, 3 chữ số): +3.250 m.
pub fn elevation(z_local: f32, z0: f64) -> String {
    let z = z_local as f64 + z0;
    let z = if z.abs() < 0.0005 { 0.0 } else { z };
    format!("{}{z:.3} m", if z >= 0.0 { "+" } else { "" })
}

#[derive(Default)]
pub struct Measure {
    pub tool: Option<Tool>,
    pending: Vec<Snap>,
    pub items: Vec<Item>,
    /// Bề mặt dưới chuột: (vị trí chuột, ma trận camera, kết quả bắt điểm).
    hover: Option<(Pos2, Mat4, Option<Snap>)>,
    /// Cạnh gãy theo phần tử (tính một lần).
    creases: FxHashMap<ElementIndex, Vec<(Vec3, Vec3)>>,
    /// Vùng nút ✖ xoá của từng nhãn (khung hình trước).
    delete_rects: Vec<(usize, Rect)>,
}

impl Measure {
    pub fn start(&mut self, tool: Tool) {
        self.tool = Some(tool);
        self.pending.clear();
    }

    /// Esc: bỏ điểm đang bấm dở, hoặc thoát công cụ. Trả về `true` nếu đã xử lý.
    pub fn cancel(&mut self) -> bool {
        if !self.pending.is_empty() {
            self.pending.clear();
            true
        } else if self.tool.is_some() {
            self.tool = None;
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.pending.clear();
    }

    /// Mô hình đổi (thêm / gỡ file): bỏ bộ nhớ đệm và phép đo cũ (toạ độ không còn đúng).
    pub fn reset_geometry(&mut self) {
        self.creases.clear();
        self.hover = None;
        self.pending.clear();
        self.items.clear();
    }

    pub fn hint(&self) -> Option<&'static str> {
        self.tool.map(|t| t.hint(self.pending.len()))
    }

    /// Nút ✖ của nhãn dưới điểm `p` (nếu có).
    pub fn delete_at(&self, p: Pos2) -> Option<usize> {
        self.delete_rects.iter().find(|(_, r)| r.contains(p)).map(|(i, _)| *i)
    }

    /// Cập nhật điểm bắt dưới chuột (chỉ tính lại khi chuột hoặc camera đổi).
    pub fn update_hover(
        &mut self,
        pointer: Pos2,
        vp: Mat4,
        rect: Rect,
        ray: Ray,
        hit: impl FnOnce() -> Option<Hit>,
        geom: &ModelGeometry,
        index: &PickIndex,
    ) -> Option<Snap> {
        if let Some((p, m, s)) = self.hover {
            if p == pointer && m == vp {
                return s;
            }
        }
        let snap = hit().map(|h| {
            let edges = self.creases.entry(h.element).or_insert_with(|| crease_edges(&index.triangles(geom, h.element)));
            snap_point(&h, edges, pointer, &vp, rect, ray)
        });
        self.hover = Some((pointer, vp, snap));
        snap
    }

    pub fn clear_hover(&mut self) {
        self.hover = None;
    }

    /// Bấm chuột khi đang dùng công cụ. Trả về thông báo cho người dùng (nếu có).
    pub fn click(&mut self, snap: Option<Snap>) -> Option<&'static str> {
        let tool = self.tool?;
        let Some(s) = snap else {
            return Some(tr("Bấm trúng bề mặt mô hình (Esc để thoát công cụ đo)."));
        };
        match (tool, self.pending.first().copied()) {
            (Tool::Elevation, _) => self.items.push(Item::Elevation { p: s.point }),
            (_, None) => self.pending.push(s),
            (Tool::Distance, Some(a)) => {
                self.items.push(Item::Distance { a: a.point, b: s.point });
                self.pending.clear();
            }
            (Tool::PointPlane, Some(a)) => {
                self.items.push(Item::PointPlane { p: a.point, q: s.point, n: s.normal });
                self.pending.clear();
            }
            (Tool::PointLine, Some(a)) => match s.edge {
                Some((e0, e1)) => {
                    self.items.push(Item::PointLine { p: a.point, a: e0, b: e1 });
                    self.pending.clear();
                }
                None => return Some(tr("Bấm gần một cạnh của cấu kiện (cạnh sẽ được tô sáng).")),
            },
        }
        None
    }

    /// Vẽ các phép đo, đường đang đo dở và điểm bắt dưới chuột. `z0`: cao độ gốc cảnh.
    pub fn draw(&mut self, painter: &egui::Painter, vp: &Mat4, rect: Rect, pointer: Option<Pos2>, z0: f64) {
        self.delete_rects.clear();
        for (i, item) in self.items.clone().iter().enumerate() {
            if let Some(label_rect) = draw_item(painter, vp, rect, item, z0) {
                // Nút ✖ hiện khi rê chuột lên nhãn.
                if pointer.is_some_and(|p| label_rect.expand(14.0).contains(p)) {
                    let x = Rect::from_center_size(label_rect.right_top() + egui::vec2(8.0, 0.0), egui::vec2(16.0, 16.0));
                    painter.circle_filled(x.center(), 8.0, Color32::from_rgb(200, 50, 50));
                    painter.text(x.center(), egui::Align2::CENTER_CENTER, "\u{E4F8}", egui::FontId::proportional(12.0), Color32::WHITE);
                    self.delete_rects.push((i, x));
                }
            }
        }

        let hover = self.tool.and_then(|_| self.hover.and_then(|(_, _, s)| s));
        // Đang đo dở: đường cao su từ điểm đầu tới chuột.
        if let (Some(tool), Some(first)) = (self.tool, self.pending.first()) {
            dot(painter, vp, rect, first.point, ACCENT);
            if let Some(h) = hover {
                let preview = match tool {
                    Tool::Distance => Some(Item::Distance { a: first.point, b: h.point }),
                    Tool::PointPlane => Some(Item::PointPlane { p: first.point, q: h.point, n: h.normal }),
                    Tool::PointLine => h.edge.map(|(a, b)| Item::PointLine { p: first.point, a, b }),
                    Tool::Elevation => None,
                };
                if let Some(it) = preview {
                    draw_item(painter, vp, rect, &it, z0);
                }
            }
        }
        if let Some(h) = hover {
            draw_snap(painter, vp, rect, &h);
            if self.tool == Some(Tool::Elevation) {
                draw_item(painter, vp, rect, &Item::Elevation { p: h.point }, z0);
            }
        }
        // Dấu thập con trỏ.
        if let (Some(_), Some(p)) = (self.tool, pointer) {
            if rect.contains(p) {
                let s = Stroke::new(1.0, Color32::from_gray(30));
                painter.line_segment([p - egui::vec2(9.0, 0.0), p + egui::vec2(9.0, 0.0)], s);
                painter.line_segment([p - egui::vec2(0.0, 9.0), p + egui::vec2(0.0, 9.0)], s);
            }
        }
    }
}

const ACCENT: Color32 = Color32::from_rgb(230, 110, 20);
const PLANE_COLOR: Color32 = Color32::from_rgb(130, 60, 200);
const LINE_COLOR: Color32 = Color32::from_rgb(20, 140, 150);
const LEVEL_COLOR: Color32 = Color32::from_rgb(30, 90, 200);

fn dot(painter: &egui::Painter, vp: &Mat4, rect: Rect, p: Vec3, c: Color32) {
    if let Some(s) = project(vp, rect, p) {
        painter.circle(s, 3.5, c, Stroke::new(1.0, Color32::WHITE));
    }
}

fn dashed(painter: &egui::Painter, a: Pos2, b: Pos2, c: Color32) {
    painter.add(egui::Shape::dashed_line(&[a, b], Stroke::new(1.2, c), 6.0, 4.0));
}

/// Nhãn chữ có nền, tâm tại `at`. Trả về vùng nhãn.
fn label(painter: &egui::Painter, at: Pos2, text: &str, c: Color32) -> Rect {
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(15.0), Color32::from_gray(20));
    let r = Rect::from_center_size(at, galley.size() + egui::vec2(10.0, 4.0));
    painter.rect(r, 4.0, Color32::from_rgba_unmultiplied(255, 255, 255, 235), Stroke::new(1.2, c), egui::StrokeKind::Inside);
    painter.galley(r.min + egui::vec2(5.0, 2.0), galley, Color32::from_gray(20));
    r
}

fn draw_item(painter: &egui::Painter, vp: &Mat4, rect: Rect, item: &Item, z0: f64) -> Option<Rect> {
    let pr = |p: Vec3| project(vp, rect, p);
    match *item {
        Item::Distance { a, b } => {
            let (sa, sb) = (pr(a)?, pr(b)?);
            painter.line_segment([sa, sb], Stroke::new(2.0, ACCENT));
            dot(painter, vp, rect, a, ACCENT);
            dot(painter, vp, rect, b, ACCENT);
            Some(label(painter, sa.lerp(sb, 0.5) - egui::vec2(0.0, 12.0), &mm(item.value()), ACCENT))
        }
        Item::PointPlane { p, q, n } => {
            let foot = item.foot()?;
            let (sp, sf) = (pr(p)?, pr(foot)?);
            // Dấu mặt phẳng: hình vuông nhỏ quanh chân đường vuông góc, nằm trên mặt.
            let u = n.any_orthonormal_vector() * 0.15;
            let v = n.cross(u);
            let quad: Option<Vec<Pos2>> = [u + v, u - v, -u - v, -u + v].iter().map(|d| pr(foot + *d)).collect();
            if let Some(quad) = quad {
                painter.add(egui::Shape::closed_line(quad, Stroke::new(1.2, PLANE_COLOR)));
            }
            let _ = q;
            painter.line_segment([sp, sf], Stroke::new(2.0, PLANE_COLOR));
            dot(painter, vp, rect, p, PLANE_COLOR);
            dot(painter, vp, rect, foot, PLANE_COLOR);
            Some(label(painter, sp.lerp(sf, 0.5) - egui::vec2(0.0, 12.0), &mm(item.value()), PLANE_COLOR))
        }
        Item::PointLine { p, a, b } => {
            let foot = item.foot()?;
            let (sp, sf, sa, sb) = (pr(p)?, pr(foot)?, pr(a)?, pr(b)?);
            painter.line_segment([sa, sb], Stroke::new(2.5, LINE_COLOR));
            // Kéo dài đường thẳng tới chân vuông góc nếu chân nằm ngoài cạnh.
            let near = if sf.distance(sa) < sf.distance(sb) { sa } else { sb };
            dashed(painter, near, sf, LINE_COLOR);
            painter.line_segment([sp, sf], Stroke::new(2.0, LINE_COLOR));
            dot(painter, vp, rect, p, LINE_COLOR);
            dot(painter, vp, rect, foot, LINE_COLOR);
            Some(label(painter, sp.lerp(sf, 0.5) - egui::vec2(0.0, 12.0), &mm(item.value()), LINE_COLOR))
        }
        Item::Elevation { p } => {
            let s = pr(p)?;
            // Ký hiệu cao độ: tam giác ngược đặt đỉnh vào điểm, gạch ngang và chữ.
            let tri = vec![s, s + egui::vec2(-7.0, -11.0), s + egui::vec2(7.0, -11.0)];
            painter.add(egui::Shape::convex_polygon(tri, LEVEL_COLOR, Stroke::new(1.0, Color32::WHITE)));
            painter.line_segment([s + egui::vec2(-12.0, -11.0), s + egui::vec2(70.0, -11.0)], Stroke::new(1.2, LEVEL_COLOR));
            let text = elevation(p.z, z0);
            let galley = painter.layout_no_wrap(text, egui::FontId::proportional(15.0), Color32::from_gray(15));
            let pos = s + egui::vec2(10.0, -13.0 - galley.size().y);
            let r = Rect::from_min_size(pos, galley.size()).expand(2.0);
            painter.rect_filled(r, 2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 220));
            painter.galley(pos, galley, Color32::from_gray(15));
            Some(r)
        }
    }
}

fn draw_snap(painter: &egui::Painter, vp: &Mat4, rect: Rect, s: &Snap) {
    let Some(p) = project(vp, rect, s.point) else { return };
    let c = Color32::from_rgb(0, 150, 60);
    let stroke = Stroke::new(2.0, c);
    if let Some((a, b)) = s.edge {
        if let (Some(sa), Some(sb)) = (project(vp, rect, a), project(vp, rect, b)) {
            painter.line_segment([sa, sb], Stroke::new(3.0, Color32::from_rgba_unmultiplied(0, 150, 60, 140)));
        }
    }
    match s.kind {
        SnapKind::Vertex => {
            painter.rect_stroke(Rect::from_center_size(p, egui::vec2(11.0, 11.0)), 0.0, stroke, egui::StrokeKind::Middle);
        }
        SnapKind::Midpoint => {
            let tri = vec![p + egui::vec2(0.0, -7.0), p + egui::vec2(6.5, 5.0), p + egui::vec2(-6.5, 5.0)];
            painter.add(egui::Shape::closed_line(tri, stroke));
        }
        SnapKind::Edge => {
            painter.line_segment([p + egui::vec2(-5.0, -5.0), p + egui::vec2(5.0, 5.0)], stroke);
            painter.line_segment([p + egui::vec2(-5.0, 5.0), p + egui::vec2(5.0, -5.0)], stroke);
        }
        SnapKind::Face => {
            painter.circle_stroke(p, 4.0, Stroke::new(1.5, c));
        }
    }
}

/// Cạnh gãy của một nhóm tam giác: cạnh biên, hoặc cạnh giữa hai mặt lệch nhau hơn ~20°.
pub fn crease_edges(tris: &[[Vec3; 3]]) -> Vec<(Vec3, Vec3)> {
    let key = |p: Vec3| ((p.x * 2000.0).round() as i64, (p.y * 2000.0).round() as i64, (p.z * 2000.0).round() as i64);
    let mut map: FxHashMap<((i64, i64, i64), (i64, i64, i64)), (Vec3, Vec3, Vec<Vec3>)> = FxHashMap::default();
    for t in tris {
        let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
        if n == Vec3::ZERO {
            continue;
        }
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let (ka, kb) = (key(a), key(b));
            let id = if ka <= kb { (ka, kb) } else { (kb, ka) };
            map.entry(id).or_insert_with(|| (a, b, Vec::new())).2.push(n);
        }
    }
    let cos = 20f32.to_radians().cos();
    map.into_values()
        .filter(|(_, _, ns)| ns.len() == 1 || ns.iter().any(|n| ns.iter().any(|m| n.dot(*m).abs() < cos)))
        .map(|(a, b, _)| (a, b))
        .collect()
}

/// Bắt điểm gần con trỏ: đỉnh / trung điểm / cạnh của phần tử bị trúng, nếu không thì điểm trên mặt.
fn snap_point(h: &Hit, edges: &[(Vec3, Vec3)], pointer: Pos2, vp: &Mat4, rect: Rect, ray: Ray) -> Snap {
    let face = Snap { point: h.point, kind: SnapKind::Face, normal: h.normal, edge: None };
    // Chỉ xét cạnh gần điểm trúng (theo không gian 3D) để nhanh và tránh cạnh bị che.
    let reach = (h.distance * 0.08).max(0.05);
    let mut best: Option<(f32, Snap)> = None;
    let mut consider = |d: f32, s: Snap, limit: f32| {
        if d <= limit && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, s));
        }
    };
    for &(a, b) in edges {
        if seg_distance(h.point, a, b) > reach {
            continue;
        }
        for (p, kind) in [(a, SnapKind::Vertex), (b, SnapKind::Vertex), ((a + b) * 0.5, SnapKind::Midpoint)] {
            if let Some(sp) = project(vp, rect, p) {
                // Đỉnh / trung điểm được ưu tiên hơn cạnh: trừ bớt khoảng cách.
                consider(sp.distance(pointer) - 4.0, Snap { point: p, kind, normal: h.normal, edge: Some((a, b)) }, SNAP_VERTEX_PX - 4.0);
            }
        }
        let p = closest_on_segment_to_ray(a, b, ray);
        if let Some(sp) = project(vp, rect, p) {
            consider(sp.distance(pointer), Snap { point: p, kind: SnapKind::Edge, normal: h.normal, edge: Some((a, b)) }, SNAP_EDGE_PX);
        }
    }
    best.map(|(_, s)| s).unwrap_or(face)
}

fn seg_distance(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// Điểm trên đoạn `ab` gần tia nhất.
fn closest_on_segment_to_ray(a: Vec3, b: Vec3, ray: Ray) -> Vec3 {
    let u = b - a;
    let v = ray.dir;
    let w = a - ray.origin;
    let (uu, uv, vv, uw, vw) = (u.dot(u), u.dot(v), v.dot(v), u.dot(w), v.dot(w));
    let den = uu * vv - uv * uv;
    let t = if den.abs() < 1e-12 { 0.0 } else { ((uv * vw - vv * uw) / den).clamp(0.0, 1.0) };
    a + u * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quad_diagonal_is_not_a_crease() {
        // Một hình vuông chia 2 tam giác: 4 cạnh biên là cạnh gãy, đường chéo thì không.
        let (a, b, c, d) = (Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y);
        let edges = crease_edges(&[[a, b, c], [a, c, d]]);
        assert_eq!(edges.len(), 4);
        assert!(!edges.iter().any(|&(p, q)| (p == a && q == c) || (p == c && q == a)));
    }

    #[test]
    fn perpendicular_distances() {
        let pl = Item::PointPlane { p: Vec3::new(1.0, 2.0, 5.0), q: Vec3::ZERO, n: Vec3::Z };
        assert!((pl.value() - 5.0).abs() < 1e-5);
        let ln = Item::PointLine { p: Vec3::new(0.0, 3.0, 4.0), a: Vec3::ZERO, b: Vec3::X };
        assert!((ln.value() - 5.0).abs() < 1e-5);
        assert_eq!(mm(12.3456), "12 346 mm");
        assert_eq!(elevation(3.25, 0.0), "+3.250 m");
        assert_eq!(elevation(-0.0001, 0.0), "+0.000 m");
    }
}
