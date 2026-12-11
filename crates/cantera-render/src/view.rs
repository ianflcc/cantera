//! Cameras: where to look from for each kind of view, fitted to what is
//! being shown so the whole thing is in the picture.

use cantera_world::IBox;
use glam::{Mat4, Vec3, Vec4};

/// Which way a side view looks from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    North,
    South,
    East,
    West,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    /// Isometric from one of the four corners (0..=3), counted clockwise
    /// from the north-east.
    Iso { corner: u8 },
    /// Straight down, north at the top of the picture.
    Top,
    /// Horizontal, from the given side.
    Side(Side),
    /// A free perspective camera.
    Free {
        eye: Vec3,
        target: Vec3,
        fov_deg: f32,
    },
}

impl Default for View {
    fn default() -> Self {
        View::Iso { corner: 0 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub view_proj: Mat4,
    pub eye: Vec3,
    /// Direction the camera looks (orthographic cameras only meaningful).
    pub forward: Vec3,
    pub ortho: bool,
    /// Pixels one block covers at the center of the picture; picks the LOD.
    pub pixels_per_block: f32,
    /// Perspective only: pixels one block covers at distance 1; a block at
    /// distance d covers `focal_px / d`.
    pub focal_px: f32,
    pub width: u32,
    pub height: u32,
}

const ISO_PITCH_DEG: f32 = 35.264;

fn corners(b: &IBox) -> [Vec3; 8] {
    let lo = b.min.as_vec3();
    let hi = (b.max + glam::IVec3::ONE).as_vec3();
    std::array::from_fn(|i| {
        Vec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        )
    })
}

/// A camera for `view` that frames `bounds` in a `width` x `height` image.
pub fn camera(view: &View, bounds: &IBox, width: u32, height: u32) -> Camera {
    let (w, h) = (width.max(1), height.max(1));
    let aspect = w as f32 / h as f32;
    let lo = bounds.min.as_vec3();
    let hi = (bounds.max + glam::IVec3::ONE).as_vec3();
    let center = (lo + hi) / 2.0;
    let radius = ((hi - lo).length() / 2.0).max(1.0);
    match *view {
        View::Free {
            eye,
            target,
            fov_deg,
        } => {
            let fov = fov_deg.clamp(5.0, 150.0).to_radians();
            let forward = (target - eye).normalize_or_zero();
            let dist = (target - eye).length().max(0.01);
            let far = (dist + radius * 4.0).max(1000.0) * 4.0;
            let proj = Mat4::perspective_rh(fov, aspect, 0.05, far);
            let up = if forward.cross(Vec3::Y).length_squared() < 1e-6 {
                Vec3::Z
            } else {
                Vec3::Y
            };
            Camera {
                view_proj: proj * Mat4::look_at_rh(eye, target, up),
                eye,
                forward,
                ortho: false,
                pixels_per_block: h as f32 / (2.0 * (fov / 2.0).tan() * dist),
                focal_px: h as f32 / (2.0 * (fov / 2.0).tan()),
                width: w,
                height: h,
            }
        }
        _ => {
            let (dir, up) = match *view {
                View::Iso { corner } => {
                    let yaw = (45.0 + 90.0 * f32::from(corner % 4)).to_radians();
                    let pitch = ISO_PITCH_DEG.to_radians();
                    (
                        Vec3::new(
                            pitch.cos() * yaw.sin(),
                            pitch.sin(),
                            pitch.cos() * yaw.cos(),
                        ),
                        Vec3::Y,
                    )
                }
                View::Top => (Vec3::Y, Vec3::NEG_Z),
                View::Side(side) => (
                    match side {
                        Side::North => Vec3::NEG_Z,
                        Side::South => Vec3::Z,
                        Side::East => Vec3::X,
                        Side::West => Vec3::NEG_X,
                    },
                    Vec3::Y,
                ),
                View::Free { .. } => unreachable!(),
            };
            let eye = center + dir * (radius * 2.0 + 2.0);
            let look = Mat4::look_at_rh(eye, center, up);
            // Fit the box in view space.
            let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for c in corners(bounds) {
                let v = look.transform_point3(c);
                min = min.min(v);
                max = max.max(v);
            }
            let pad = 1.04;
            let (cx, cy) = ((min.x + max.x) / 2.0, (min.y + max.y) / 2.0);
            let (mut hw, mut hh) = (
                ((max.x - min.x) / 2.0 * pad).max(0.5),
                ((max.y - min.y) / 2.0 * pad).max(0.5),
            );
            if hw / hh < aspect {
                hw = hh * aspect;
            } else {
                hh = hw / aspect;
            }
            // Distances along the view direction; may start behind the eye.
            let (near, far) = (-max.z - 1.0, -min.z + 1.0);
            let proj = Mat4::orthographic_rh(cx - hw, cx + hw, cy - hh, cy + hh, near, far);
            Camera {
                view_proj: proj * look,
                eye,
                forward: -dir,
                ortho: true,
                pixels_per_block: h as f32 / (2.0 * hh),
                focal_px: 0.0,
                width: w,
                height: h,
            }
        }
    }
}

impl Camera {
    /// Pixel position and depth (0..1) of a world point; `None` behind the
    /// camera.
    pub fn project(&self, p: Vec3) -> Option<(f32, f32, f32)> {
        let c = self.view_proj * Vec4::new(p.x, p.y, p.z, 1.0);
        if c.w <= 1e-6 {
            return None;
        }
        let n = c.truncate() / c.w;
        Some((
            (n.x * 0.5 + 0.5) * self.width as f32,
            (1.0 - (n.y * 0.5 + 0.5)) * self.height as f32,
            n.z,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::IVec3;

    fn bx() -> IBox {
        IBox::new(IVec3::new(-10, 0, -20), IVec3::new(29, 15, 19))
    }

    fn all_inside(cam: &Camera, b: &IBox) {
        for c in corners(b) {
            let (x, y, z) = cam.project(c).expect("in front");
            assert!(x >= -1.0 && x <= cam.width as f32 + 1.0, "x {x}");
            assert!(y >= -1.0 && y <= cam.height as f32 + 1.0, "y {y}");
            assert!((0.0..=1.0).contains(&z), "depth {z}");
        }
    }

    #[test]
    fn every_fixed_view_fits_the_box_at_any_aspect() {
        let views = [
            View::Iso { corner: 0 },
            View::Iso { corner: 1 },
            View::Iso { corner: 2 },
            View::Iso { corner: 3 },
            View::Top,
            View::Side(Side::North),
            View::Side(Side::South),
            View::Side(Side::East),
            View::Side(Side::West),
        ];
        for v in views {
            for (w, h) in [(800, 600), (300, 900), (1000, 1000)] {
                all_inside(&camera(&v, &bx(), w, h), &bx());
            }
        }
    }

    #[test]
    fn top_view_has_north_up_and_east_right() {
        let cam = camera(&View::Top, &bx(), 400, 400);
        let (x1, y1, _) = cam.project(Vec3::new(0.0, 5.0, 0.0)).unwrap();
        let (x2, y2, _) = cam.project(Vec3::new(10.0, 5.0, 0.0)).unwrap();
        let (x3, y3, _) = cam.project(Vec3::new(0.0, 5.0, -10.0)).unwrap();
        assert!(x2 > x1 && (y2 - y1).abs() < 1e-3, "east is right");
        assert!(y3 < y1 && (x3 - x1).abs() < 1e-3, "north is up");
    }

    #[test]
    fn higher_is_up_in_the_picture_for_iso_and_side() {
        for v in [View::Iso { corner: 2 }, View::Side(Side::East)] {
            let cam = camera(&v, &bx(), 400, 300);
            let (_, low, _) = cam.project(Vec3::new(5.0, 0.0, 0.0)).unwrap();
            let (_, high, _) = cam.project(Vec3::new(5.0, 10.0, 0.0)).unwrap();
            assert!(high < low);
        }
    }

    #[test]
    fn nearer_points_have_smaller_depth() {
        let cam = camera(&View::Iso { corner: 0 }, &bx(), 400, 300);
        let toward_eye = cam.eye - Vec3::new(10.0, 8.0, 0.0);
        let near = Vec3::new(10.0, 8.0, 0.0) + toward_eye.normalize() * 5.0;
        let (_, _, dn) = cam.project(near).unwrap();
        let (_, _, df) = cam.project(Vec3::new(10.0, 8.0, 0.0)).unwrap();
        assert!(dn < df);
    }

    #[test]
    fn free_camera_looks_at_its_target() {
        let cam = camera(
            &View::Free {
                eye: Vec3::new(50.0, 40.0, 50.0),
                target: Vec3::new(10.0, 5.0, 0.0),
                fov_deg: 60.0,
            },
            &bx(),
            640,
            480,
        );
        let (x, y, _) = cam.project(Vec3::new(10.0, 5.0, 0.0)).unwrap();
        assert!((x - 320.0).abs() < 0.5 && (y - 240.0).abs() < 0.5);
        assert!(cam
            .project(
                Vec3::new(100.0, 40.0, 100.0)
                    + (Vec3::new(50.0, 40.0, 50.0) - Vec3::new(10.0, 5.0, 0.0))
            )
            .is_none());
        assert!(!cam.ortho && cam.pixels_per_block > 1.0);
    }

    #[test]
    fn pixels_per_block_matches_the_projection() {
        let cam = camera(&View::Top, &bx(), 800, 800);
        let (x1, _, _) = cam.project(Vec3::new(0.0, 5.0, 0.0)).unwrap();
        let (x2, _, _) = cam.project(Vec3::new(1.0, 5.0, 0.0)).unwrap();
        assert!(((x2 - x1) - cam.pixels_per_block).abs() < 0.01);
    }

    #[test]
    fn degenerate_boxes_and_sizes_do_not_break() {
        let one = IBox::new(IVec3::ZERO, IVec3::ZERO);
        for v in [View::Top, View::Iso { corner: 0 }] {
            let cam = camera(&v, &one, 1, 1);
            assert!(cam.project(Vec3::splat(0.5)).is_some());
            assert!(cam.pixels_per_block.is_finite());
        }
        // Looking straight down with a free camera must not produce NaN.
        let cam = camera(
            &View::Free {
                eye: Vec3::new(0.0, 10.0, 0.0),
                target: Vec3::ZERO,
                fov_deg: 50.0,
            },
            &one,
            100,
            100,
        );
        assert!(cam.view_proj.to_cols_array().iter().all(|v| v.is_finite()));
    }
}
