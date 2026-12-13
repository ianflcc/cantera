use crate::blocks::Palette;
use crate::color::{linear_to_oklab, linear_to_srgb8, srgb8_to_linear};
use glam::{UVec3, Vec3};
use std::collections::HashMap;

/// 3D 4×4×4 ordered Bayer threshold in `[-0.5, 0.5]` for deterministic
/// spatial dithering in OKLab space.
fn bayer3d(cell: UVec3) -> f32 {
    let x = cell.x & 3;
    let y = cell.y & 3;
    let z = cell.z & 3;
    // Bit-interleave the 2-bit coordinates (reversed bit order per axis) into 0..64.
    let mut v = 0u32;
    for bit in 0..2 {
        let bx = (x >> (1 - bit)) & 1;
        let by = (y >> (1 - bit)) & 1;
        let bz = (z >> (1 - bit)) & 1;
        let gx = bx ^ by;
        let gy = by ^ bz;
        let gz = bz;
        v = (v << 3) | (gx << 2) | (gy << 1) | gz;
    }
    (v as f32 + 0.5) / 64.0 - 0.5
}

/// Nearest-palette-color lookup in OKLab, memoized per sRGB8 color.
pub struct Matcher {
    palette_lab: Vec<Vec3>,
    cache: HashMap<u32, usize>,
}

impl Matcher {
    /// `palette` must not be empty (`build_palette` guarantees it).
    pub fn new(palette: &Palette) -> Self {
        assert!(!palette.blocks.is_empty(), "palette must not be empty");
        let palette_lab = palette
            .blocks
            .iter()
            .map(|b| linear_to_oklab(srgb_to_linear(b.rgb)))
            .collect();
        Matcher {
            palette_lab,
            cache: HashMap::new(),
        }
    }

    /// Index into `palette.blocks` of the closest block. The input is first
    /// rounded to sRGB8, so a cache hit is always exactly what a fresh
    /// computation would return. Ties go to the lowest index.
    pub fn nearest(&mut self, linear_rgb: Vec3) -> usize {
        let rgb = [
            linear_to_srgb8(linear_rgb.x),
            linear_to_srgb8(linear_rgb.y),
            linear_to_srgb8(linear_rgb.z),
        ];
        let key = u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]);
        if let Some(&i) = self.cache.get(&key) {
            return i;
        }
        let lab = linear_to_oklab(srgb_to_linear(rgb));
        let mut best = (0, f32::INFINITY);
        for (i, p) in self.palette_lab.iter().enumerate() {
            let d = p.distance_squared(lab);
            if d < best.1 {
                best = (i, d);
            }
        }
        self.cache.insert(key, best.0);
        best.0
    }

    /// Nearest palette block with deterministic 3D ordered dithering in OKLab
    /// space to soften flat color bands on reduced palettes.
    pub fn nearest_dithered(&self, linear_rgb: Vec3, cell: UVec3) -> usize {
        let rgb = [
            linear_to_srgb8(linear_rgb.x),
            linear_to_srgb8(linear_rgb.y),
            linear_to_srgb8(linear_rgb.z),
        ];
        let t = bayer3d(cell);
        let lab = linear_to_oklab(srgb_to_linear(rgb)) + Vec3::new(t * 0.08, t * 0.04, t * 0.04);
        let mut best = (0, f32::INFINITY);
        for (i, p) in self.palette_lab.iter().enumerate() {
            let d = p.distance_squared(lab);
            if d < best.1 {
                best = (i, d);
            }
        }
        best.0
    }
}

fn srgb_to_linear(rgb: [u8; 3]) -> Vec3 {
    Vec3::new(
        srgb8_to_linear(rgb[0]),
        srgb8_to_linear(rgb[1]),
        srgb8_to_linear(rgb[2]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::BlockColor;

    fn palette(colors: &[[u8; 3]]) -> Palette {
        Palette {
            blocks: colors
                .iter()
                .enumerate()
                .map(|(i, &rgb)| BlockColor {
                    id: format!("minecraft:b{i}"),
                    rgb,
                    added: "1.20".into(),
                })
                .collect(),
        }
    }

    #[test]
    fn exact_color_maps_to_itself() {
        let p = palette(&[[0, 0, 0], [255, 255, 255], [200, 30, 30]]);
        let mut m = Matcher::new(&p);
        for (i, b) in p.blocks.iter().enumerate() {
            assert_eq!(m.nearest(srgb_to_linear(b.rgb)), i);
        }
    }

    #[test]
    fn nearest_by_oklab() {
        let p = palette(&[[0, 0, 0], [255, 255, 255], [255, 0, 0]]);
        assert_eq!(Matcher::new(&p).nearest(srgb_to_linear([200, 30, 30])), 2);
        assert_eq!(Matcher::new(&p).nearest(srgb_to_linear([20, 20, 20])), 0);
        assert_eq!(Matcher::new(&p).nearest(srgb_to_linear([240, 235, 250])), 1);
    }

    #[test]
    fn cache_does_not_change_result() {
        let p = palette(&[
            [125, 125, 125],
            [233, 236, 236],
            [160, 82, 45],
            [30, 90, 160],
            [60, 140, 60],
            [200, 180, 40],
        ]);
        let mut reused = Matcher::new(&p);
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u32 as f32 / u32::MAX as f32
        };
        for _ in 0..1000 {
            let c = Vec3::new(next(), next(), next());
            let fresh = Matcher::new(&p).nearest(c);
            assert_eq!(reused.nearest(c), fresh);
            // A second lookup hits the cache and must agree.
            assert_eq!(reused.nearest(c), fresh);
        }
    }

    #[test]
    fn nearby_colors_share_one_rounded_key() {
        let p = palette(&[[0, 0, 0], [255, 255, 255]]);
        let mut m = Matcher::new(&p);
        let c = srgb_to_linear([100, 100, 100]);
        let a = m.nearest(c);
        let b = m.nearest(c + Vec3::splat(1e-6));
        assert_eq!(a, b);
    }

    #[test]
    fn ties_go_to_the_first_block() {
        let p = palette(&[[10, 20, 30], [10, 20, 30]]);
        assert_eq!(Matcher::new(&p).nearest(srgb_to_linear([10, 20, 30])), 0);
    }
}
