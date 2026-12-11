use crate::color::srgb8_to_linear;
use glam::{Vec2, Vec3};

/// sRGB texture, row 0 = top.
#[derive(Debug, Clone, PartialEq)]
pub struct Texture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<[u8; 4]>,
}

#[derive(Debug, Clone)]
pub struct Material {
    /// Linear RGBA.
    pub base_color: [f32; 4],
    pub texture: Option<Texture>,
}

#[derive(Debug, Clone)]
pub struct Mesh {
    pub positions: Vec<Vec3>,
    pub uvs: Option<Vec<Vec2>>,
    /// Per-vertex linear RGBA.
    pub colors: Option<Vec<[f32; 4]>>,
    pub triangles: Vec<[u32; 3]>,
    pub tri_material: Vec<u32>,
    pub materials: Vec<Material>,
}

impl Texture {
    /// Bilinear sample returning linear RGBA. Wraps (repeat); uv (0,0) is the
    /// top-left corner of the top-left texel, texel centers sit at `(i+0.5)/size`.
    pub fn sample_bilinear(&self, uv: Vec2) -> [f32; 4] {
        let (w, h) = (self.width as i64, self.height as i64);
        let x = uv.x * self.width as f32 - 0.5;
        let y = uv.y * self.height as f32 - 0.5;
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let texel = |xi: i64, yi: i64| -> [f32; 4] {
            let p = self.rgba[(yi.rem_euclid(h) * w + xi.rem_euclid(w)) as usize];
            [
                srgb8_to_linear(p[0]),
                srgb8_to_linear(p[1]),
                srgb8_to_linear(p[2]),
                p[3] as f32 / 255.0,
            ]
        };
        let (xi, yi) = (x0 as i64, y0 as i64);
        let (t00, t10) = (texel(xi, yi), texel(xi + 1, yi));
        let (t01, t11) = (texel(xi, yi + 1), texel(xi + 1, yi + 1));
        std::array::from_fn(|c| {
            let top = t00[c] + (t10[c] - t00[c]) * fx;
            let bottom = t01[c] + (t11[c] - t01[c]) * fx;
            top + (bottom - top) * fy
        })
    }
}

/// Unit cube 0..1 (12 triangles, one gray material, no UVs). With
/// `remove_face` the two triangles of the +Y face are dropped, leaving a leak.
#[doc(hidden)]
pub fn unit_cube_mesh(remove_face: bool) -> Mesh {
    let positions = vec![
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(1.0, 1.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 1.0),
        Vec3::new(1.0, 1.0, 1.0),
        Vec3::new(0.0, 1.0, 1.0),
    ];
    // The +Y face (vertices 2, 3, 6, 7) comes last so it is easy to drop.
    let quads: [[u32; 4]; 6] = [
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [0, 4, 7, 3],
        [1, 2, 6, 5],
        [3, 7, 6, 2],
    ];
    let mut triangles: Vec<[u32; 3]> = quads
        .iter()
        .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
        .collect();
    if remove_face {
        triangles.truncate(10);
    }
    Mesh {
        tri_material: vec![0; triangles.len()],
        positions,
        uvs: None,
        colors: None,
        triangles,
        materials: vec![Material {
            base_color: [0.5, 0.5, 0.5, 1.0],
            texture: None,
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red_blue() -> Texture {
        Texture {
            width: 2,
            height: 1,
            rgba: vec![[255, 0, 0, 255], [0, 0, 255, 255]],
        }
    }

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
    }

    #[test]
    fn texel_center_is_exact_color() {
        let c = red_blue().sample_bilinear(Vec2::new(0.25, 0.5));
        assert!(close(c, [1.0, 0.0, 0.0, 1.0]), "{c:?}");
    }

    #[test]
    fn uv_wraps() {
        let t = red_blue();
        let a = t.sample_bilinear(Vec2::new(1.25, 0.5));
        let b = t.sample_bilinear(Vec2::new(0.25, 0.5));
        assert!(close(a, b), "{a:?} vs {b:?}");
    }

    #[test]
    fn blend_happens_in_linear_space() {
        let c = red_blue().sample_bilinear(Vec2::new(0.5, 0.5));
        assert!(close(c, [0.5, 0.0, 0.5, 1.0]), "{c:?}");
    }
}
