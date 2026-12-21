//! Mặt cắt (section plane) và hộp cắt (clipping box).

use glam::{Vec3, Vec4};
use ifc_core::Aabb;

/// Tối đa 6 mặt phẳng (đủ cho một hộp cắt).
pub const MAX_PLANES: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
            Axis::Z => "Z (cao độ)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SectionMode {
    Off,
    /// Một mặt cắt vuông góc trục, giữ phía nhỏ hơn `offset` (hoặc lớn hơn nếu `flip`).
    Plane { axis: Axis, offset: f32, flip: bool },
    /// Hộp cắt: chỉ giữ phần bên trong.
    Box { min: [f32; 3], max: [f32; 3] },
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
    fn box_keeps_inside() {
        let c = SectionMode::Box { min: [0.0; 3], max: [1.0; 3] }.planes();
        assert!(c.keeps(Vec3::splat(0.5)));
        assert!(!c.keeps(Vec3::new(1.5, 0.5, 0.5)));
    }
}
