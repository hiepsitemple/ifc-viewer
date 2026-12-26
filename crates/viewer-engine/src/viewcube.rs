//! ViewCube kiểu AutoCAD ở góc trên phải khung 3D.
//!
//! Khối lập phương xoay theo camera. Mỗi mặt chia 3×3 ô: ô giữa = nhìn thẳng mặt đó, ô cạnh =
//! nhìn chéo theo cạnh, ô góc = nhìn trục đo (isometric) theo góc. Kéo trên khối để xoay tự do.

use crate::i18n::tr;
use egui::{Color32, Pos2, Rect, Stroke, Vec2};
use glam::{IVec3, Mat4, Vec3};

/// Ngưỡng chia ô trên mỗi mặt (toạ độ khối trong [-1, 1]).
const SPLIT: f32 = 0.55;
/// Kích thước khung chứa khối (điểm).
pub const SIZE: f32 = 120.0;

/// Sáu mặt: (trục, dấu, nhãn). Quy ước IFC: Z lên, mặt "Trước" nhìn từ phía -Y.
const FACES: [(usize, i32, &str); 6] = [
    (2, 1, "TRÊN"),
    (2, -1, "DƯỚI"),
    (1, -1, "TRƯỚC"),
    (1, 1, "SAU"),
    (0, 1, "PHẢI"),
    (0, -1, "TRÁI"),
];

/// Nhãn mặt đã dịch (khoá là nhãn tiếng Việt trong `FACES`).
fn face_label(l: &'static str) -> &'static str {
    match l {
        "TRÊN" => tr("TRÊN"),
        "DƯỚI" => tr("DƯỚI"),
        "TRƯỚC" => tr("TRƯỚC"),
        "SAU" => tr("SAU"),
        "PHẢI" => tr("PHẢI"),
        "TRÁI" => tr("TRÁI"),
        o => o,
    }
}

/// Khung của ViewCube trong khung nhìn `viewport`.
pub fn rect(viewport: Rect) -> Rect {
    Rect::from_min_size(Pos2::new(viewport.right() - SIZE - 8.0, viewport.top() + 8.0), Vec2::splat(SIZE))
}

/// Nút "Về góc nhìn mặc định" ngay dưới khối.
pub fn home_rect(viewport: Rect) -> Rect {
    let r = rect(viewport);
    Rect::from_center_size(Pos2::new(r.left() + 14.0, r.top() + 14.0), Vec2::splat(22.0))
}

fn rotation(view: &Mat4) -> glam::Mat3 {
    glam::Mat3::from_mat4(*view)
}

/// Bán kính hình chiếu của khối (điểm): khối cạnh 2 chiếu vừa vòng tròn bán kính √3.
fn scale(r: Rect) -> f32 {
    r.width() * 0.5 * 0.82 / 3f32.sqrt()
}

/// Điểm trên khối (toạ độ [-1,1]³) → màn hình, kèm độ sâu (lớn = gần camera).
fn project(rot: &glam::Mat3, r: Rect, p: Vec3) -> (Pos2, f32) {
    let v = *rot * p;
    let s = scale(r);
    (Pos2::new(r.center().x + v.x * s, r.center().y - v.y * s), v.z)
}

/// Điểm trên mặt `(axis, sign)` với hai toạ độ còn lại (u, v).
fn face_point(axis: usize, sign: i32, u: f32, v: f32) -> Vec3 {
    let mut p = [0.0; 3];
    p[axis] = sign as f32;
    let (a, b) = other_axes(axis);
    p[a] = u;
    p[b] = v;
    Vec3::from_array(p)
}

fn other_axes(axis: usize) -> (usize, usize) {
    match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    }
}

fn face_normal(axis: usize, sign: i32) -> Vec3 {
    face_point(axis, sign, 0.0, 0.0)
}

fn cell_index(t: f32) -> i32 {
    if t > SPLIT {
        1
    } else if t < -SPLIT {
        -1
    } else {
        0
    }
}

/// Khoảng toạ độ của ô chỉ số `i` (-1, 0, 1).
fn cell_range(i: i32) -> (f32, f32) {
    match i {
        -1 => (-1.0, -SPLIT),
        0 => (-SPLIT, SPLIT),
        _ => (SPLIT, 1.0),
    }
}

/// Hướng (từ tâm khối ra phía camera) của vùng dưới `p`, hoặc None nếu không trúng khối.
pub fn pick(view: &Mat4, r: Rect, p: Pos2) -> Option<IVec3> {
    let rot = rotation(view);
    let inv = rot.transpose();
    let s = scale(r);
    let (x, y) = ((p.x - r.center().x) / s, (r.center().y - p.y) / s);
    let mut best: Option<(f32, IVec3)> = None;
    for (axis, sign, _) in FACES {
        let n = rot * face_normal(axis, sign);
        if n.z <= 1e-4 {
            continue; // mặt quay lưng
        }
        // Mặt phẳng trong không gian nhìn: n·q = 1 (khối cạnh 2, tâm gốc). Chiếu song song theo z.
        let z = (1.0 - n.x * x - n.y * y) / n.z;
        let q = inv * Vec3::new(x, y, z);
        let (a, b) = other_axes(axis);
        let (u, v) = (q[a], q[b]);
        if u.abs() > 1.0 || v.abs() > 1.0 {
            continue;
        }
        if best.is_some_and(|(bz, _)| bz >= z) {
            continue;
        }
        let mut d = [0i32; 3];
        d[axis] = sign;
        d[a] = cell_index(u);
        d[b] = cell_index(v);
        best = Some((z, IVec3::from_array(d)));
    }
    best.map(|(_, d)| d)
}

/// (yaw, pitch) của camera nhìn theo hướng `d` (từ tâm ra mắt).
pub fn angles(d: IVec3, current_yaw: f32) -> (f32, f32) {
    let v = d.as_vec3().normalize();
    let horizontal = (v.x * v.x + v.y * v.y).sqrt();
    let pitch = v.z.atan2(horizontal).clamp(-1.5607, 1.5607);
    let yaw = if horizontal < 1e-4 {
        // Nhìn thẳng từ trên / dưới: giữ hướng Bắc (+Y) lên trên như AutoCAD.
        let _ = current_yaw;
        -std::f32::consts::FRAC_PI_2
    } else {
        v.y.atan2(v.x)
    };
    (yaw, pitch)
}

/// Vẽ khối. `hover`: vùng đang rê chuột (tô sáng).
pub fn draw(painter: &egui::Painter, view: &Mat4, r: Rect, hover: Option<IVec3>, dark: bool) {
    let rot = rotation(view);
    let (face_fill, edge, text, hot) = if dark {
        (Color32::from_rgb(70, 76, 88), Color32::from_rgb(150, 160, 175), Color32::from_rgb(225, 230, 238), Color32::from_rgb(70, 140, 230))
    } else {
        (Color32::from_rgb(232, 236, 242), Color32::from_rgb(120, 130, 145), Color32::from_rgb(55, 62, 75), Color32::from_rgb(90, 160, 240))
    };

    // Vòng la bàn dưới đáy khối (mặt phẳng z = -1), có chữ B (Bắc = +Y).
    let ring: Vec<Pos2> = (0..=48)
        .map(|i| {
            let t = i as f32 / 48.0 * std::f32::consts::TAU;
            project(&rot, r, Vec3::new(1.55 * t.cos(), 1.55 * t.sin(), -1.0)).0
        })
        .collect();
    painter.add(egui::Shape::line(ring, Stroke::new(2.0, edge.gamma_multiply(0.6))));
    for (p, word) in [(Vec3::new(0.0, 1.75, -1.0), tr("Bắc")), (Vec3::new(0.0, -1.75, -1.0), tr("Nam")), (Vec3::new(1.75, 0.0, -1.0), tr("Đông")), (Vec3::new(-1.75, 0.0, -1.0), tr("Tây"))] {
        // Chữ cái đầu của hướng (N/S/E/W, B/N/Đ/T, 北/南/東/西…).
        let label: String = word.chars().take(1).collect();
        let (pos, depth) = project(&rot, r, p);
        let c = if depth > -0.5 { text } else { text.gamma_multiply(0.5) };
        painter.text(pos, egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(12.5), c);
    }

    // Mặt hướng về camera, xa vẽ trước.
    let mut faces: Vec<(f32, usize, i32, &str)> = FACES
        .iter()
        .filter_map(|&(axis, sign, label)| {
            let n = rot * face_normal(axis, sign);
            (n.z > 1e-4).then_some((n.z, axis, sign, face_label(label)))
        })
        .collect();
    faces.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (nz, axis, sign, label) in faces {
        let quad = |u0: f32, u1: f32, v0: f32, v1: f32| -> Vec<Pos2> {
            [(u0, v0), (u1, v0), (u1, v1), (u0, v1)].iter().map(|&(u, v)| project(&rot, r, face_point(axis, sign, u, v)).0).collect()
        };
        // Mặt nghiêng hơn thì tối hơn một chút, dễ thấy khối.
        let shade = 0.82 + 0.18 * nz;
        let fill = Color32::from_rgb(
            (face_fill.r() as f32 * shade) as u8,
            (face_fill.g() as f32 * shade) as u8,
            (face_fill.b() as f32 * shade) as u8,
        );
        painter.add(egui::Shape::convex_polygon(quad(-1.0, 1.0, -1.0, 1.0), fill, Stroke::new(1.0, edge)));
        // Ô đang rê chuột
        if let Some(h) = hover.filter(|h| h[axis] == sign) {
            let (a, b) = other_axes(axis);
            let (u0, u1) = cell_range(h[a]);
            let (v0, v1) = cell_range(h[b]);
            painter.add(egui::Shape::convex_polygon(quad(u0, u1, v0, v1), hot.gamma_multiply(0.75), Stroke::NONE));
        }
        if nz > 0.25 {
            let (c, _) = project(&rot, r, face_normal(axis, sign));
            let size = 9.0 + 4.0 * nz;
            painter.text(c, egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(size), text);
        }
    }
}

/// Nút nhà nhỏ (về góc nhìn mặc định).
pub fn draw_home(painter: &egui::Painter, r: Rect, hovered: bool, dark: bool) {
    let c = if hovered {
        Color32::from_rgb(70, 140, 230)
    } else if dark {
        Color32::from_rgb(200, 205, 215)
    } else {
        Color32::from_rgb(80, 88, 100)
    };
    painter.text(r.center(), egui::Align2::CENTER_CENTER, "\u{E2C2}", egui::FontId::proportional(15.0), c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::OrbitCamera;

    fn cam(yaw: f32, pitch: f32) -> Mat4 {
        let c = OrbitCamera { yaw, pitch, ..Default::default() };
        c.view()
    }

    #[test]
    fn center_click_picks_facing_face() {
        let r = Rect::from_min_size(Pos2::ZERO, Vec2::splat(SIZE));
        // Nhìn từ trước (-Y): tâm khối là mặt TRƯỚC.
        let (yaw, pitch) = angles(IVec3::new(0, -1, 0), 0.0);
        assert_eq!(pick(&cam(yaw, pitch), r, r.center()), Some(IVec3::new(0, -1, 0)));
        // Nhìn từ trên: tâm là mặt TRÊN; phía trên màn hình là +Y (Bắc).
        let (yaw, pitch) = angles(IVec3::new(0, 0, 1), 0.0);
        let v = cam(yaw, pitch);
        assert_eq!(pick(&v, r, r.center()), Some(IVec3::new(0, 0, 1)));
        let s = scale(r);
        assert_eq!(pick(&v, r, r.center() - Vec2::new(0.0, 0.9 * s)), Some(IVec3::new(0, 1, 1)));
        // Ngoài khối
        assert_eq!(pick(&v, r, r.min), None);
    }

    #[test]
    fn corner_view_angles() {
        let (yaw, pitch) = angles(IVec3::new(1, -1, 1), 0.0);
        assert!((yaw + std::f32::consts::FRAC_PI_4).abs() < 1e-5);
        assert!((pitch - (1.0f32 / 2f32.sqrt()).atan()).abs() < 1e-5);
    }
}
