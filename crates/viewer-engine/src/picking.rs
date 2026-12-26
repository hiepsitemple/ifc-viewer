//! Chọn đối tượng bằng raycast trên CPU.
//!
//! Hai bước: (1) tia × hộp bao từng phần tử để loại nhanh, sắp theo khoảng cách;
//! (2) tia × tam giác (Möller–Trumbore) của các ứng viên, dừng sớm khi ứng viên
//! kế tiếp ở xa hơn điểm trúng tốt nhất. Bỏ qua phần tử đang ẩn và phần bị mặt cắt loại bỏ.

use glam::Vec3;
use ifc_core::{Aabb, ElementIndex, ModelGeometry};

use crate::camera::Ray;
use crate::section::ClipPlanes;

#[derive(Debug, Clone, Copy)]
pub struct Hit {
    pub element: ElementIndex,
    pub distance: f32,
    pub point: Vec3,
    /// Pháp tuyến mặt bị trúng, quay về phía camera.
    pub normal: Vec3,
}

/// Chỉ mục tam giác theo phần tử, dựng một lần sau khi tải.
pub struct PickIndex {
    /// `ranges_of[e]` = các đoạn index (transparent, start, count) của phần tử `e`.
    ranges_of: Vec<Vec<(bool, u32, u32)>>,
}

impl PickIndex {
    pub fn new(geom: &ModelGeometry, element_count: usize) -> Self {
        let mut ranges_of = vec![Vec::new(); element_count];
        for r in &geom.ranges {
            ranges_of[r.element as usize].push((r.transparent, r.start, r.count));
        }
        Self { ranges_of }
    }

    /// Gọi `f` cho từng tam giác của phần tử `e`; `f` trả `true` để dừng sớm.
    pub fn any_triangle(&self, geom: &ModelGeometry, e: ElementIndex, mut f: impl FnMut([Vec3; 3]) -> bool) -> bool {
        for &(transparent, start, count) in self.ranges_of.get(e as usize).map(|v| v.as_slice()).unwrap_or(&[]) {
            let idx = if transparent { &geom.transparent_indices } else { &geom.opaque_indices };
            for tri in idx[start as usize..(start + count) as usize].chunks_exact(3) {
                if f(std::array::from_fn(|k| Vec3::from(geom.vertices[tri[k] as usize].position))) {
                    return true;
                }
            }
        }
        false
    }

    /// Các tam giác của phần tử `e` (toạ độ cảnh).
    pub fn triangles(&self, geom: &ModelGeometry, e: ElementIndex) -> Vec<[Vec3; 3]> {
        let mut out = Vec::new();
        for &(transparent, start, count) in self.ranges_of.get(e as usize).map(|v| v.as_slice()).unwrap_or(&[]) {
            let idx = if transparent { &geom.transparent_indices } else { &geom.opaque_indices };
            for tri in idx[start as usize..(start + count) as usize].chunks_exact(3) {
                out.push(std::array::from_fn(|k| Vec3::from(geom.vertices[tri[k] as usize].position)));
            }
        }
        out
    }

    pub fn pick(
        &self,
        geom: &ModelGeometry,
        ray: Ray,
        visible: impl Fn(ElementIndex) -> bool,
        clip: &ClipPlanes,
    ) -> Option<Hit> {
        let inv = Vec3::new(1.0 / ray.dir.x, 1.0 / ray.dir.y, 1.0 / ray.dir.z);
        let mut candidates: Vec<(f32, ElementIndex)> = geom
            .element_bounds
            .iter()
            .enumerate()
            .filter(|(i, b)| b.is_valid() && !self.ranges_of[*i].is_empty() && visible(*i as ElementIndex))
            .filter_map(|(i, b)| ray_aabb(ray.origin, inv, b).map(|t| (t, i as ElementIndex)))
            .collect();
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut best: Option<Hit> = None;
        for (t_box, element) in candidates {
            if best.is_some_and(|h| t_box > h.distance) {
                break;
            }
            for &(transparent, start, count) in &self.ranges_of[element as usize] {
                let idx = if transparent { &geom.transparent_indices } else { &geom.opaque_indices };
                for tri in idx[start as usize..(start + count) as usize].chunks_exact(3) {
                    let p = |k: usize| Vec3::from(geom.vertices[tri[k] as usize].position);
                    if let Some(t) = ray_triangle(ray.origin, ray.dir, p(0), p(1), p(2)) {
                        if best.is_none_or(|h| t < h.distance) {
                            let point = ray.origin + ray.dir * t;
                            if clip.keeps(point) {
                                let n = (p(1) - p(0)).cross(p(2) - p(0)).normalize_or_zero();
                                let normal = if n.dot(ray.dir) > 0.0 { -n } else { n };
                                best = Some(Hit { element, distance: t, point, normal });
                            }
                        }
                    }
                }
            }
        }
        best
    }
}

/// Khoảng cách vào hộp (slab test), hoặc `None` nếu trượt.
fn ray_aabb(origin: Vec3, inv_dir: Vec3, b: &Aabb) -> Option<f32> {
    let t1 = (Vec3::from(b.min) - origin) * inv_dir;
    let t2 = (Vec3::from(b.max) - origin) * inv_dir;
    let tmin = t1.min(t2).max_element();
    let tmax = t1.max(t2).min_element();
    (tmax >= tmin.max(0.0)).then_some(tmin.max(0.0))
}

/// Möller–Trumbore, hai mặt.
fn ray_triangle(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let e1 = b - a;
    let e2 = c - a;
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 1e-5).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangle_hit_and_miss() {
        let (a, b, c) = (Vec3::ZERO, Vec3::X, Vec3::Y);
        let t = ray_triangle(Vec3::new(0.2, 0.2, 5.0), -Vec3::Z, a, b, c).unwrap();
        assert!((t - 5.0).abs() < 1e-5);
        assert!(ray_triangle(Vec3::new(2.0, 2.0, 5.0), -Vec3::Z, a, b, c).is_none());
    }

    #[test]
    fn aabb_slab() {
        let b = Aabb { min: [0.0; 3], max: [1.0; 3] };
        let o = Vec3::new(0.5, 0.5, 3.0);
        let d = -Vec3::Z;
        let inv = Vec3::new(1.0 / d.x, 1.0 / d.y, 1.0 / d.z);
        assert!((ray_aabb(o, inv, &b).unwrap() - 2.0).abs() < 1e-5);
    }
}
