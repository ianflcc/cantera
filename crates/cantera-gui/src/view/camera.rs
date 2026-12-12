//! Orbit camera around the model: drag to orbit, pan, scroll to zoom.

use glam::{Mat4, UVec3, Vec2, Vec3};

const FOV_Y: f32 = std::f32::consts::FRAC_PI_4;
const ORBIT_SPEED: f32 = 0.01;
const PAN_SPEED: f32 = 0.0015;
const MIN_DISTANCE: f32 = 1.0;
const MAX_DISTANCE: f32 = 10_000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitCamera {
    pub target: Vec3,
    /// Radians around +Y.
    pub yaw: f32,
    /// Radians above the horizon.
    pub pitch: f32,
    pub distance: f32,
}

fn max_pitch() -> f32 {
    89f32.to_radians()
}

impl OrbitCamera {
    /// Looks at the center of a `size` grid from far enough to see all of it.
    pub fn framing(size: UVec3) -> Self {
        let extent = size.as_vec3();
        let radius = (extent.length() / 2.0).max(0.5);
        OrbitCamera {
            target: extent / 2.0,
            yaw: 45f32.to_radians(),
            pitch: 30f32.to_radians(),
            distance: (radius / (FOV_Y / 2.0).sin() * 1.05).clamp(MIN_DISTANCE, MAX_DISTANCE),
        }
    }

    pub fn orbit(&mut self, delta: Vec2) {
        self.yaw -= delta.x * ORBIT_SPEED;
        self.pitch = (self.pitch + delta.y * ORBIT_SPEED).clamp(-max_pitch(), max_pitch());
    }

    pub fn pan(&mut self, delta: Vec2) {
        let forward = (self.target - self.eye()).normalize();
        let right = forward.cross(Vec3::Y).normalize();
        let up = right.cross(forward);
        self.target += (-right * delta.x + up * delta.y) * self.distance * PAN_SPEED;
    }

    pub fn zoom(&mut self, scroll: f32) {
        self.distance = (self.distance * 0.9f32.powf(scroll)).clamp(MIN_DISTANCE, MAX_DISTANCE);
    }

    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + Vec3::new(cp * sy, sp, cp * cy) * self.distance
    }

    /// World to clip space (depth 0..1, as wgpu expects).
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let far = self.distance * 4.0 + 1000.0;
        Mat4::perspective_rh(FOV_Y, aspect, 0.1, far)
            * Mat4::look_at_rh(self.eye(), self.target, Vec3::Y)
    }

    /// World-space ray through a point in normalized device coordinates.
    pub fn ray(&self, ndc: Vec2, aspect: f32) -> (Vec3, Vec3) {
        let inv = self.view_proj(aspect).inverse();
        let near = inv.project_point3(ndc.extend(0.0));
        let far = inv.project_point3(ndc.extend(1.0));
        (near, (far - near).normalize())
    }
}

/// Conservative frustum test (Gribb–Hartmann planes for wgpu 0..1 depth):
/// returns `false` only when the whole box lies outside at least one plane.
pub fn aabb_visible(view_proj: Mat4, min: Vec3, max: Vec3) -> bool {
    let r0 = view_proj.row(0);
    let r1 = view_proj.row(1);
    let r2 = view_proj.row(2);
    let r3 = view_proj.row(3);
    let planes = [
        r3 + r0, // left
        r3 - r0, // right
        r3 + r1, // bottom
        r3 - r1, // top
        r2,      // near (z >= 0)
        r3 - r2, // far  (z <= w)
    ];
    for p in planes {
        let px = if p.x >= 0.0 { max.x } else { min.x };
        let py = if p.y >= 0.0 { max.y } else { min.y };
        let pz = if p.z >= 0.0 { max.z } else { min.z };
        if p.x * px + p.y * py + p.z * pz + p.w < 0.0 {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_centers_the_model() {
        let size = UVec3::new(10, 20, 30);
        let cam = OrbitCamera::framing(size);
        assert!(cam.target.abs_diff_eq(Vec3::new(5.0, 10.0, 15.0), 1e-5));
        let vp = cam.view_proj(1.0);
        for i in 0..8 {
            let corner = Vec3::new(
                if i & 1 == 0 { 0.0 } else { 10.0 },
                if i & 2 == 0 { 0.0 } else { 20.0 },
                if i & 4 == 0 { 0.0 } else { 30.0 },
            );
            let ndc = vp.project_point3(corner);
            assert!(
                ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0,
                "{corner} -> {ndc}"
            );
            assert!((0.0..=1.0).contains(&ndc.z), "depth {ndc}");
        }
    }

    #[test]
    fn center_ray_hits_target() {
        let mut cam = OrbitCamera::framing(UVec3::new(8, 8, 8));
        cam.orbit(Vec2::new(37.0, -12.0));
        let (origin, dir) = cam.ray(Vec2::ZERO, 1.6);
        assert!((dir.length() - 1.0).abs() < 1e-4);
        let to_target = cam.target - origin;
        let miss = (to_target - dir * to_target.dot(dir)).length();
        assert!(miss < 1e-3, "missed by {miss}");
    }

    #[test]
    fn pitch_is_clamped() {
        let mut cam = OrbitCamera::framing(UVec3::ONE);
        cam.orbit(Vec2::new(0.0, 1e6));
        assert!(cam.pitch.abs() <= 89f32.to_radians() + 1e-6);
        cam.orbit(Vec2::new(0.0, -1e6));
        assert!(cam.pitch.abs() <= 89f32.to_radians() + 1e-6);
    }

    #[test]
    fn zoom_is_clamped() {
        let mut cam = OrbitCamera::framing(UVec3::splat(10));
        cam.zoom(1000.0);
        assert_eq!(cam.distance, 1.0);
        cam.zoom(-1000.0);
        assert_eq!(cam.distance, 10_000.0);
    }

    #[test]
    fn pan_moves_target_sideways() {
        let mut cam = OrbitCamera::framing(UVec3::splat(10));
        let eye_to_target = cam.target - cam.eye();
        let before = cam.target;
        cam.pan(Vec2::new(100.0, 0.0));
        let moved = cam.target - before;
        assert!(moved.length() > 0.0);
        assert!(
            moved.dot(eye_to_target).abs() < 1e-3,
            "pan stays in the view plane"
        );
    }

    fn test_vp() -> Mat4 {
        let cam = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 10.0,
        };
        // Eye is at (0, 0, 10), looking toward -Z at (0, 0, 0).
        cam.view_proj(1.0)
    }

    #[test]
    fn box_in_front_visible() {
        let vp = test_vp();
        assert!(aabb_visible(
            vp,
            Vec3::new(-1.0, -1.0, -1.0),
            Vec3::new(1.0, 1.0, 1.0)
        ));
    }

    #[test]
    fn box_behind_hidden() {
        let vp = test_vp();
        // Behind the eye (eye is at z = 10, looking toward -Z).
        assert!(!aabb_visible(
            vp,
            Vec3::new(-1.0, -1.0, 15.0),
            Vec3::new(1.0, 1.0, 20.0)
        ));
        // Far to the right outside frustum.
        assert!(!aabb_visible(
            vp,
            Vec3::new(100.0, -1.0, -1.0),
            Vec3::new(110.0, 1.0, 1.0)
        ));
    }

    #[test]
    fn box_crossing_near_plane_visible() {
        let vp = test_vp();
        // Eye is at z = 10, near plane is at z = 9.9.
        assert!(aabb_visible(
            vp,
            Vec3::new(-1.0, -1.0, 9.0),
            Vec3::new(1.0, 1.0, 11.0)
        ));
    }

    #[test]
    fn huge_box_around_camera_visible() {
        let vp = test_vp();
        assert!(aabb_visible(vp, Vec3::splat(-1000.0), Vec3::splat(1000.0)));
    }
}
