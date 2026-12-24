//! Tay nắm (gizmo) trong khung 3D để kéo mặt cắt / các mặt của hộp cắt.

use egui::{Color32, Pos2, Rect, Shape, Stroke, Vec2};
use glam::{Mat4, Vec3};
use ifc_core::Aabb;

use crate::section::{Axis, SectionMode};

/// Bán kính chạm của tay nắm (điểm ảnh).
const GRAB_RADIUS: f32 = 13.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    /// Mặt cắt (theo trục hoặc tự do): kéo dọc pháp tuyến.
    Plane,
    /// Mặt `min` (false) hoặc `max` (true) của hộp cắt theo trục `i`.
    BoxFace(usize, bool),
}

/// Chiếu điểm thế giới ra toạ độ màn hình; `None` nếu nằm sau camera.
pub fn project(vp: &Mat4, rect: Rect, p: Vec3) -> Option<Pos2> {
    let c = *vp * p.extend(1.0);
    if c.w <= 1e-6 {
        return None;
    }
    let n = c.truncate() / c.w;
    Some(Pos2::new(rect.left() + (n.x + 1.0) * 0.5 * rect.width(), rect.top() + (1.0 - n.y) * 0.5 * rect.height()))
}

fn axis_color(i: usize) -> Color32 {
    [Color32::from_rgb(220, 60, 60), Color32::from_rgb(50, 160, 60), Color32::from_rgb(50, 90, 220)][i.min(2)]
}

/// Màu viền mặt cắt mặc định (mặt cắt không vuông góc với trục nào).
const FREE_COLOR: Color32 = Color32::from_rgb(20, 20, 20);

/// Màu viền theo pháp tuyến mặt cắt: đỏ/xanh lá/lam nếu vuông góc với trục X/Y/Z
/// (lệch dưới ~5°, cùng ngưỡng với [`SectionMode::from_pick`]), ngược lại màu đen.
pub fn plane_color(normal: Vec3) -> Color32 {
    let a = normal.normalize_or_zero().abs();
    (0..3).find(|&i| a[i] > 0.996).map(axis_color).unwrap_or(FREE_COLOR)
}

/// Các tay nắm hiện có: (loại, vị trí thế giới, hướng kéo đơn vị, màu).
fn handles(section: &SectionMode, b: &Aabb) -> Vec<(Handle, Vec3, Vec3, Color32)> {
    let c = Vec3::from(b.center());
    match *section {
        SectionMode::Off => vec![],
        SectionMode::Plane { axis, offset, .. } => {
            let i = axis.index();
            let mut p = c;
            p[i] = offset;
            let mut d = Vec3::ZERO;
            d[i] = 1.0;
            vec![(Handle::Plane, p, d, axis_color(i))]
        }
        SectionMode::Free { point, normal } => {
            let n = Vec3::from(normal).normalize_or_zero();
            vec![(Handle::Plane, Vec3::from(point), n, plane_color(n))]
        }
        SectionMode::Box { min, max } => {
            let center = (Vec3::from(min) + Vec3::from(max)) * 0.5;
            let mut out = Vec::with_capacity(6);
            for i in 0..3 {
                for is_max in [false, true] {
                    let mut p = center;
                    p[i] = if is_max { max[i] } else { min[i] };
                    let mut d = Vec3::ZERO;
                    d[i] = 1.0;
                    out.push((Handle::BoxFace(i, is_max), p, d, axis_color(i)));
                }
            }
            out
        }
    }
}

/// Tay nắm dưới con trỏ (nếu có).
pub fn hit(section: &SectionMode, b: &Aabb, vp: &Mat4, rect: Rect, pointer: Pos2) -> Option<Handle> {
    handles(section, b)
        .into_iter()
        .filter_map(|(h, p, _, _)| project(vp, rect, p).map(|s| (h, s.distance(pointer))))
        .filter(|(_, d)| *d <= GRAB_RADIUS)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(h, _)| h)
}

/// Kéo tay nắm `handle` một đoạn `delta` (điểm ảnh).
pub fn drag(section: &mut SectionMode, handle: Handle, b: &Aabb, vp: &Mat4, rect: Rect, delta: Vec2) {
    let Some((_, p, dir, _)) = handles(section, b).into_iter().find(|(h, ..)| *h == handle) else { return };
    // Quy đổi pixel → mét theo hướng của trục kéo trên màn hình.
    let len = (Vec3::from(b.size()).length() * 0.05).max(1e-3);
    let (Some(s0), Some(s1)) = (project(vp, rect, p), project(vp, rect, p + dir * len)) else { return };
    let screen = s1 - s0;
    let px_per_m = screen.length() / len;
    if px_per_m < 1e-3 {
        return; // trục kéo đang chĩa thẳng vào camera
    }
    let dm = delta.dot(screen / screen.length()) / px_per_m;
    let pad = len * 0.2;
    match section {
        SectionMode::Off => {}
        SectionMode::Plane { axis, offset, .. } => {
            let i = axis.index();
            *offset = (*offset + dm).clamp(b.min[i] - pad, b.max[i] + pad);
        }
        SectionMode::Free { point, normal } => {
            let n = Vec3::from(*normal).normalize_or_zero();
            let mut q = Vec3::from(*point) + n * dm;
            // Giữ điểm trong hộp bao (nới rộng) để không kéo mất mặt cắt.
            for i in 0..3 {
                q[i] = q[i].clamp(b.min[i] - pad, b.max[i] + pad);
            }
            *point = q.to_array();
        }
        SectionMode::Box { min, max } => {
            let Handle::BoxFace(i, is_max) = handle else { return };
            let gap = len * 0.02;
            if is_max {
                max[i] = (max[i] + dm).clamp(min[i] + gap, b.max[i] + pad);
            } else {
                min[i] = (min[i] + dm).clamp(b.min[i] - pad, max[i] - gap);
            }
        }
    }
}

/// Vẽ khung mặt cắt và các tay nắm.
pub fn draw(painter: &egui::Painter, section: &SectionMode, b: &Aabb, vp: &Mat4, rect: Rect, hot: Option<Handle>) {
    let proj = |p: Vec3| project(vp, rect, p);
    match *section {
        SectionMode::Off => return,
        SectionMode::Plane { axis, offset, .. } => {
            let i = axis.index();
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            let corners = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(u, v)| {
                let mut p = Vec3::ZERO;
                p[i] = offset;
                p[j] = if u == 0 { b.min[j] } else { b.max[j] };
                p[k] = if v == 0 { b.min[k] } else { b.max[k] };
                p
            });
            outline(painter, &corners.map(proj), axis_color(i));
        }
        SectionMode::Free { point, normal } => {
            // Hình vuông trên mặt phẳng, cỡ bằng hộp bao mô hình.
            let n = Vec3::from(normal).normalize_or_zero();
            let u = n.any_orthonormal_vector();
            let v = n.cross(u);
            let r = Vec3::from(b.size()).length() * 0.5;
            let c = Vec3::from(point);
            let corners = [c + (u + v) * r, c + (u - v) * r, c - (u + v) * r, c + (v - u) * r];
            outline(painter, &corners.map(proj), plane_color(n));
        }
        SectionMode::Box { min, max } => {
            let corner = |m: usize| {
                Vec3::new(
                    if m & 1 == 0 { min[0] } else { max[0] },
                    if m & 2 == 0 { min[1] } else { max[1] },
                    if m & 4 == 0 { min[2] } else { max[2] },
                )
            };
            let stroke = Stroke::new(1.5, FREE_COLOR);
            for a in 0..8usize {
                for bit in [1usize, 2, 4] {
                    if a & bit == 0 {
                        if let (Some(p), Some(q)) = (proj(corner(a)), proj(corner(a | bit))) {
                            painter.line_segment([p, q], stroke);
                        }
                    }
                }
            }
        }
    }
    for (h, p, dir, color) in handles(section, b) {
        let Some(s) = proj(p) else { continue };
        let len = (Vec3::from(b.size()).length() * 0.05).max(1e-3);
        let hot = hot == Some(h);
        // Mũi tên hai chiều chỉ hướng kéo.
        if let (Some(a), Some(z)) = (proj(p + dir * len), proj(p - dir * len)) {
            let to_dir = |t: Pos2| {
                let d = t - s;
                if d.length() < 1.0 { Vec2::ZERO } else { d / d.length() * 34.0 }
            };
            for end in [s + to_dir(a), s + to_dir(z)] {
                painter.arrow(s, end - s, Stroke::new(if hot { 3.0 } else { 2.0 }, color));
            }
        }
        painter.circle(s, if hot { 9.0 } else { 7.0 }, Color32::WHITE, Stroke::new(2.5, color));
    }
}

/// Xem trước khi dùng công cụ kéo cắt: ô vuông nằm trên mặt phẳng cắt sẽ đặt
/// (tâm tại điểm dưới chuột) và con trỏ hình cái kéo.
///
/// `target` = mặt cắt sẽ đặt nếu bấm (`None` nếu chuột không trỏ vào bề mặt nào).
pub fn draw_cut_preview(painter: &egui::Painter, vp: &Mat4, rect: Rect, pointer: Pos2, target: Option<(Vec3, Vec3)>) {
    if let Some((point, normal)) = target {
        let n = normal.normalize_or_zero();
        // Cạnh ô vuông theo trục còn lại khi mặt cắt vuông góc với trục, để ô vuông thẳng hàng.
        let a = n.abs();
        let u = if a.z > 0.996 {
            Vec3::X
        } else if a.x > 0.996 || a.y > 0.996 {
            Vec3::Z
        } else {
            let h = n.cross(Vec3::Z);
            if h.length_squared() > 1e-6 { h.normalize() } else { n.any_orthonormal_vector() }
        };
        let v = n.cross(u).normalize_or_zero();
        // Ô vuông cỡ cố định trên màn hình (~70 px), dù camera ở gần hay xa.
        let probe = 0.1;
        let half = match (project(vp, rect, point), project(vp, rect, point + u * probe), project(vp, rect, point + v * probe)) {
            (Some(c), Some(pu), Some(pv)) => {
                let px = c.distance(pu).max(c.distance(pv)) / probe;
                if px > 1e-3 { 35.0 / px } else { probe }
            }
            _ => probe,
        };
        let corners = [point + (u + v) * half, point + (u - v) * half, point - (u + v) * half, point + (v - u) * half];
        let color = plane_color(n);
        let pts = corners.map(|c| project(vp, rect, c));
        if pts.iter().all(Option::is_some) {
            let pts: Vec<Pos2> = pts.iter().map(|p| p.unwrap()).collect();
            let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 45);
            painter.add(Shape::convex_polygon(pts.clone(), fill, Stroke::NONE));
            painter.add(Shape::closed_line(pts, Stroke::new(2.0, color)));
        }
        // Pháp tuyến: hướng phần bị cắt bỏ.
        if let (Some(c), Some(t)) = (project(vp, rect, point), project(vp, rect, point + n * half * 0.8)) {
            painter.arrow(c, t - c, Stroke::new(1.5, color));
        }
    }
    // Con trỏ: chấm định vị đúng điểm bấm, cái kéo bên cạnh.
    painter.circle(pointer, 2.5, Color32::WHITE, Stroke::new(1.5, Color32::BLACK));
    let font = egui::FontId::proportional(22.0);
    let at = pointer + Vec2::new(8.0, 4.0);
    for d in [Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, -1.0), Vec2::new(0.0, 1.0)] {
        painter.text(at + d, egui::Align2::LEFT_TOP, "✂", font.clone(), Color32::WHITE);
    }
    painter.text(at, egui::Align2::LEFT_TOP, "✂", font, Color32::BLACK);
}

fn outline(painter: &egui::Painter, corners: &[Option<Pos2>; 4], color: Color32) {
    if corners.iter().any(|c| c.is_none()) {
        return;
    }
    let pts: Vec<Pos2> = corners.iter().map(|c| c.unwrap()).collect();
    let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28);
    painter.add(Shape::convex_polygon(pts.clone(), fill, Stroke::NONE));
    painter.add(Shape::closed_line(pts, Stroke::new(1.5, color)));
}

/// Trục chính gần nhất của một hướng (để hiển thị).
pub fn nearest_axis(n: Vec3) -> Axis {
    let a = n.abs();
    if a.x >= a.y && a.x >= a.z { Axis::X } else if a.y >= a.z { Axis::Y } else { Axis::Z }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plane_color_follows_axis() {
        assert_eq!(plane_color(Vec3::X), axis_color(0));
        assert_eq!(plane_color(-Vec3::Y), axis_color(1));
        assert_eq!(plane_color(Vec3::new(0.02, 0.0, 1.0)), axis_color(2)); // lệch ~1°
        assert_eq!(plane_color(Vec3::new(1.0, 1.0, 0.0)), FREE_COLOR); // xiên 45°
    }
}
