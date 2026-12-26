//! Mặt cắt (section plane) và hộp cắt (clipping box).

use crate::i18n::tr;
use glam::{Vec3, Vec4};
use ifc_core::Aabb;

/// Tối đa 6 mặt phẳng (đủ cho một hộp cắt).
pub const MAX_PLANES: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn index(self) -> usize {
        self as usize
    }
    pub fn label(self) -> &'static str {
        match self {
            Axis::X => "X",
            Axis::Y => "Y",
            Axis::Z => tr("Z (cao độ)"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SectionMode {
    Off,
    /// Một mặt cắt vuông góc trục, giữ phía nhỏ hơn `offset` (hoặc lớn hơn nếu `flip`).
    Plane { axis: Axis, offset: f32, flip: bool },
    /// Hộp cắt: chỉ giữ phần bên trong.
    Box { min: [f32; 3], max: [f32; 3] },
    /// Mặt cắt tự do qua `point`, bỏ phần phía `normal` (phía camera lúc đặt bằng công cụ kéo).
    Free { point: [f32; 3], normal: [f32; 3] },
}

/// Mặt phẳng dạng `n·p + d >= 0` là phần được giữ lại.
#[derive(Debug, Clone, Default)]
pub struct ClipPlanes {
    pub planes: Vec<Vec4>,
}

impl ClipPlanes {
    pub fn keeps(&self, p: Vec3) -> bool {
        self.planes.iter().all(|pl| pl.truncate().dot(p) + pl.w >= -1e-4)
    }
}

impl SectionMode {
    pub fn planes(&self) -> ClipPlanes {
        let mut planes = Vec::new();
        match *self {
            SectionMode::Off => {}
            SectionMode::Plane { axis, offset, flip } => {
                let mut n = Vec3::ZERO;
                n[axis.index()] = if flip { 1.0 } else { -1.0 };
                // Giữ p[axis] <= offset  ⇔  -p + offset >= 0
                planes.push(n.extend(if flip { -offset } else { offset }));
            }
            SectionMode::Free { point, normal } => {
                // Giữ n·(p - point) <= 0  ⇔  -n·p + n·point >= 0
                let n = Vec3::from(normal).normalize_or_zero();
                planes.push((-n).extend(n.dot(Vec3::from(point))));
            }
            SectionMode::Box { min, max } => {
                for i in 0..3 {
                    let mut n = Vec3::ZERO;
                    n[i] = 1.0;
                    planes.push(n.extend(-min[i])); // p >= min
                    planes.push((-n).extend(max[i])); // p <= max
                }
            }
        }
        ClipPlanes { planes }
    }

    /// Mặt cắt đặt bằng công cụ kéo tại điểm `point` trên mặt có pháp tuyến `normal`
    /// (quay về phía camera): bỏ phần nằm giữa mặt đó và camera.
    /// Pháp tuyến gần trùng một trục (lệch < ~5°) được căn thẳng theo trục đó.
    pub fn from_pick(point: Vec3, normal: Vec3) -> Self {
        let n = normal.normalize_or_zero();
        let abs = n.abs();
        let i = if abs.x >= abs.y && abs.x >= abs.z { 0 } else if abs.y >= abs.z { 1 } else { 2 };
        if abs[i] > 0.996 {
            let axis = [Axis::X, Axis::Y, Axis::Z][i];
            // Plane giữ phía nhỏ hơn offset khi !flip: pháp tuyến dương → bỏ phía lớn hơn.
            return SectionMode::Plane { axis, offset: point[i], flip: n[i] < 0.0 };
        }
        SectionMode::Free { point: point.to_array(), normal: n.to_array() }
    }

    /// Hộp cắt mặc định = hộp bao mô hình.
    pub fn default_box(bounds: &Aabb) -> Self {
        SectionMode::Box { min: bounds.min, max: bounds.max }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plane_keeps_lower_side() {
        let c = SectionMode::Plane { axis: Axis::Z, offset: 3.0, flip: false }.planes();
        assert!(c.keeps(Vec3::new(0.0, 0.0, 1.0)));
        assert!(!c.keeps(Vec3::new(0.0, 0.0, 4.0)));
        let c = SectionMode::Plane { axis: Axis::Z, offset: 3.0, flip: true }.planes();
        assert!(c.keeps(Vec3::new(0.0, 0.0, 4.0)));
    }

    #[test]
    fn pick_removes_camera_side() {
        // Mặt hướng +X (camera ở phía +X): bỏ phần x > 2.
        let s = SectionMode::from_pick(Vec3::new(2.0, 0.0, 0.0), Vec3::X);
        assert_eq!(s, SectionMode::Plane { axis: Axis::X, offset: 2.0, flip: false });
        let c = s.planes();
        assert!(c.keeps(Vec3::new(1.0, 0.0, 0.0)) && !c.keeps(Vec3::new(3.0, 0.0, 0.0)));
        // Mặt hướng -Z: bỏ phần z < 1.
        let c = SectionMode::from_pick(Vec3::new(0.0, 0.0, 1.0), -Vec3::Z).planes();
        assert!(c.keeps(Vec3::new(0.0, 0.0, 2.0)) && !c.keeps(Vec3::ZERO));
        // Mặt xiên: mặt cắt tự do.
        let n = Vec3::new(1.0, 1.0, 0.0).normalize();
        let s = SectionMode::from_pick(Vec3::ZERO, n);
        assert!(matches!(s, SectionMode::Free { .. }));
        let c = s.planes();
        assert!(c.keeps(-n) && !c.keeps(n));
    }

    #[test]
    fn box_keeps_inside() {
        let c = SectionMode::Box { min: [0.0; 3], max: [1.0; 3] }.planes();
        assert!(c.keeps(Vec3::splat(0.5)));
        assert!(!c.keeps(Vec3::new(1.5, 0.5, 0.5)));
    }
}
