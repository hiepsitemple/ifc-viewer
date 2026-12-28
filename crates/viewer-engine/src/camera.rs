//! Camera quỹ đạo (orbit) theo trục Z hướng lên (quy ước IFC).

use glam::{Mat4, Vec2, Vec3, Vec4};
use ifc_core::Aabb;

#[derive(Debug, Clone)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub distance: f32,
    /// Góc quay quanh Z (radian).
    pub yaw: f32,
    /// Góc ngẩng (radian), giới hạn trong (-π/2, π/2).
    pub pitch: f32,
    /// Góc nhìn dọc (radian).
    pub fov_y: f32,
    /// Kích thước mô hình, dùng để chọn near/far hợp lý.
    pub scene_radius: f32,
    /// Chiếu song song (orthographic) thay vì phối cảnh.
    pub ortho: bool,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            target: Vec3::ZERO,
            distance: 20.0,
            yaw: -std::f32::consts::FRAC_PI_4 * 1.5,
            pitch: 0.5,
            fov_y: 45f32.to_radians(),
            scene_radius: 10.0,
            ortho: false,
        }
    }
}

/// Một tia trong không gian mô hình.
#[derive(Debug, Clone, Copy)]
pub struct Ray {
    pub origin: Vec3,
    pub dir: Vec3,
}

impl OrbitCamera {
    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + Vec3::new(cp * cy, cp * sy, sp) * self.distance
    }

    pub fn view(&self) -> Mat4 {
        look_at_rh(self.eye(), self.target, Vec3::Z)
    }

    fn near_far(&self) -> (f32, f32) {
        let far = (self.distance + self.scene_radius * 2.0).max(1.0) * 1.5;
        let near = (self.distance - self.scene_radius * 2.0).max(far / 10_000.0).max(0.01);
        (near, far)
    }

    pub fn projection(&self, aspect: f32) -> Mat4 {
        if self.ortho {
            // Cùng khung nhìn với phối cảnh tại điểm target: zoom (distance) vẫn đổi cỡ hình.
            let half_h = self.distance * (self.fov_y * 0.5).tan();
            let half_w = half_h * aspect.max(1e-3);
            let depth = self.scene_radius * 3.0 + 1.0;
            return orthographic_rh(half_w, half_h, self.distance - depth, self.distance + depth);
        }
        let (near, far) = self.near_far();
        perspective_rh(self.fov_y, aspect.max(1e-3), near, far)
    }

    /// Điểm nhìn dùng cho ánh sáng: chiếu song song thì đặt rất xa để hướng nhìn như nhau mọi nơi.
    pub fn light_eye(&self) -> Vec3 {
        if self.ortho {
            self.target + (self.eye() - self.target).normalize_or_zero() * (self.distance + self.scene_radius) * 1000.0
        } else {
            self.eye()
        }
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        self.projection(aspect) * self.view()
    }

    /// Xoay theo độ dời chuột (pixel).
    pub fn orbit(&mut self, delta: Vec2) {
        self.yaw -= delta.x * 0.008;
        self.pitch = (self.pitch + delta.y * 0.008).clamp(-1.55, 1.55);
    }

    /// Dịch chuyển theo độ dời chuột (pixel) trong viewport cao `viewport_h` pixel.
    pub fn pan(&mut self, delta: Vec2, viewport_h: f32) {
        let world_per_px = 2.0 * self.distance * (self.fov_y * 0.5).tan() / viewport_h.max(1.0);
        let forward = (self.target - self.eye()).normalize_or_zero();
        let right = forward.cross(Vec3::Z).normalize_or_zero();
        let up = right.cross(forward);
        self.target += (-right * delta.x + up * delta.y) * world_per_px;
    }

    /// Phóng to/thu nhỏ về phía điểm `toward` (nếu có), `factor` < 1 là phóng to.
    pub fn zoom(&mut self, factor: f32, toward: Option<Vec3>) {
        let factor = factor.clamp(0.2, 5.0);
        let new_distance = (self.distance * factor).clamp(0.05, self.scene_radius * 50.0 + 100.0);
        if let Some(p) = toward {
            // Giữ điểm dưới con trỏ đứng yên: kéo target về phía p theo cùng tỉ lệ.
            let t = 1.0 - new_distance / self.distance;
            self.target += (p - self.target) * t;
        }
        self.distance = new_distance;
    }

    /// Đưa toàn bộ hộp bao vào khung nhìn.
    pub fn fit(&mut self, bounds: &Aabb, aspect: f32) {
        if !bounds.is_valid() {
            return;
        }
        let center = Vec3::from(bounds.center());
        let radius = (Vec3::from(bounds.size()).length() * 0.5).max(0.1);
        // Góc nửa nhìn nhỏ hơn giữa chiều dọc và chiều ngang.
        let half_v = self.fov_y * 0.5;
        let half_h = (half_v.tan() * aspect.max(0.1)).atan();
        let half_fov = half_v.min(half_h);
        self.target = center;
        self.distance = radius / half_fov.sin() * 1.05;
        self.scene_radius = self.scene_radius.max(radius);
    }

    /// Tia đi qua điểm `ndc` (toạ độ chuẩn hoá -1..1, y hướng lên).
    pub fn ray(&self, ndc: Vec2, aspect: f32) -> Ray {
        let inv = self.view_proj(aspect).inverse();
        let near = inv.project_point3(ndc.extend(0.0));
        let far = inv.project_point3(ndc.extend(1.0));
        Ray { origin: near, dir: (far - near).normalize_or_zero() }
    }
}

/// Ma trận nhìn hệ tay phải.
pub fn look_at_rh(eye: Vec3, center: Vec3, up: Vec3) -> Mat4 {
    let f = (center - eye).normalize();
    let s = f.cross(up).normalize();
    let u = s.cross(f);
    Mat4::from_cols(
        Vec4::new(s.x, u.x, -f.x, 0.0),
        Vec4::new(s.y, u.y, -f.y, 0.0),
        Vec4::new(s.z, u.z, -f.z, 0.0),
        Vec4::new(-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0),
    )
}

/// Phép chiếu song song hệ tay phải, độ sâu 0..1 (quy ước wgpu). `near` có thể âm.
pub fn orthographic_rh(half_w: f32, half_h: f32, near: f32, far: f32) -> Mat4 {
    let r = 1.0 / (near - far);
    Mat4::from_cols(
        Vec4::new(1.0 / half_w, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 1.0 / half_h, 0.0, 0.0),
        Vec4::new(0.0, 0.0, r, 0.0),
        Vec4::new(0.0, 0.0, r * near, 1.0),
    )
}

/// Phép chiếu phối cảnh hệ tay phải, độ sâu 0..1 (quy ước wgpu).
pub fn perspective_rh(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fov_y * 0.5).tan();
    let r = far / (near - far);
    Mat4::from_cols(
        Vec4::new(f / aspect, 0.0, 0.0, 0.0),
        Vec4::new(0.0, f, 0.0, 0.0),
        Vec4::new(0.0, 0.0, r, -1.0),
        Vec4::new(0.0, 0.0, r * near, 0.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_puts_box_in_front_of_camera() {
        let mut c = OrbitCamera::default();
        let b = Aabb { min: [0.0; 3], max: [10.0, 6.0, 6.0] };
        c.fit(&b, 1.5);
        assert!((c.target - Vec3::new(5.0, 3.0, 3.0)).length() < 1e-4);
        let r = c.ray(Vec2::ZERO, 1.5);
        // Tia giữa màn hình đi qua tâm hộp.
        let to_center = (c.target - r.origin).normalize();
        assert!(r.dir.dot(to_center) > 0.999);
    }

    #[test]
    fn ortho_rays_are_parallel_and_keep_the_target_in_view() {
        let mut c = OrbitCamera { ortho: true, ..Default::default() };
        let b = Aabb { min: [0.0; 3], max: [10.0, 6.0, 6.0] };
        c.fit(&b, 1.5);
        let mid = c.ray(Vec2::ZERO, 1.5);
        let side = c.ray(Vec2::new(0.8, -0.5), 1.5);
        assert!(mid.dir.dot(side.dir) > 0.9999, "tia song song");
        let to_center = (c.target - mid.origin).normalize();
        assert!(mid.dir.dot(to_center) > 0.999);
        // Điểm target nằm trong khoảng độ sâu 0..1.
        let p = c.view_proj(1.5).project_point3(c.target);
        assert!(p.z > 0.0 && p.z < 1.0 && p.x.abs() < 1e-4);
    }
}
