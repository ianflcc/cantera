use crate::blocks::Palette;
use crate::slopes::Facing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    None,
    Axis(Axis),
    Facing(Facing),
}

impl Orientation {
    pub fn state(self, id: &str) -> String {
        let prop = match self {
            Self::None => return id.to_string(),
            Self::Axis(a) => match a {
                Axis::X => "axis=x",
                Axis::Y => "axis=y",
                Axis::Z => "axis=z",
            },
            Self::Facing(f) => match f {
                Facing::North => "facing=north",
                Facing::South => "facing=south",
                Facing::West => "facing=west",
                Facing::East => "facing=east",
            },
        };
        format!("{id}[{prop}]")
    }
}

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
    face_lab: Vec<[Vec3; 6]>,
    orientations: Vec<Vec<Orientation>>,
    has_distinct_faces: bool,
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
        let catalog = crate::catalog::active();
        let has_distinct_faces = palette.has_face_colors();
        let face_lab = palette
            .blocks
            .iter()
            .map(|b| {
                b.faces
                    .unwrap_or([b.rgb; 6])
                    .map(|c| linear_to_oklab(srgb_to_linear(c)))
            })
            .collect();
        let orientations = palette
            .blocks
            .iter()
            .map(|b| {
                let Some(info) = catalog.get(&b.id) else {
                    return vec![Orientation::None];
                };
                let props = &info.info.properties;
                let list: Vec<Orientation> = if let Some(values) = props.get("axis") {
                    [("y", Axis::Y), ("x", Axis::X), ("z", Axis::Z)]
                        .into_iter()
                        .filter(|(s, _)| values.iter().any(|v| v == s))
                        .map(|(_, a)| Orientation::Axis(a))
                        .collect()
                } else if let Some(values) = props.get("facing") {
                    [
                        ("north", Facing::North),
                        ("east", Facing::East),
                        ("south", Facing::South),
                        ("west", Facing::West),
                    ]
                    .into_iter()
                    .filter(|(s, _)| values.iter().any(|v| v == s))
                    .map(|(_, f)| Orientation::Facing(f))
                    .collect()
                } else {
                    Vec::new()
                };
                if list.is_empty() {
                    vec![Orientation::None]
                } else {
                    list
                }
            })
            .collect();
        Matcher {
            palette_lab,
            face_lab,
            orientations,
            has_distinct_faces,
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

    pub fn has_face_colors(&self) -> bool {
        self.has_distinct_faces
    }

    /// Match the exposed, sampled faces against up to eight mean-color candidates.
    pub fn nearest_faces(&mut self, faces: &[Option<Vec3>; 6]) -> (usize, Orientation) {
        let colors: Vec<Vec3> = faces.iter().flatten().copied().collect();
        if colors.is_empty() {
            return (self.nearest(Vec3::ZERO), Orientation::None);
        }
        let mean = colors.iter().copied().sum::<Vec3>() / colors.len() as f32;
        if !self.has_distinct_faces {
            return (self.nearest(mean), Orientation::None);
        }
        let lab = linear_to_oklab(mean);
        let labs = faces.map(|c| c.map(linear_to_oklab));
        let mut top = [(usize::MAX, f32::INFINITY); 8];
        for (i, p) in self.palette_lab.iter().enumerate() {
            let candidate = (i, p.distance_squared(lab));
            if let Some(pos) = top.iter().position(|entry| {
                candidate
                    .1
                    .total_cmp(&entry.1)
                    .then(candidate.0.cmp(&entry.0))
                    .is_lt()
            }) {
                top.copy_within(pos..7, pos + 1);
                top[pos] = candidate;
            }
        }
        let mut best = (0, Orientation::None, f32::INFINITY);
        for &(i, _) in top.iter().filter(|(i, _)| *i != usize::MAX) {
            for &orientation in &self.orientations[i] {
                let map = match orientation {
                    Orientation::None
                    | Orientation::Axis(Axis::Y)
                    | Orientation::Facing(Facing::North) => [0, 1, 2, 3, 4, 5],
                    Orientation::Axis(Axis::X) => [4, 5, 2, 3, 0, 1],
                    Orientation::Axis(Axis::Z) => [2, 3, 0, 1, 4, 5],
                    Orientation::Facing(Facing::East) => [0, 1, 4, 5, 3, 2],
                    Orientation::Facing(Facing::South) => [0, 1, 3, 2, 5, 4],
                    Orientation::Facing(Facing::West) => [0, 1, 5, 4, 2, 3],
                };
                let error: f32 = labs
                    .iter()
                    .enumerate()
                    .filter_map(|(face, c)| {
                        c.map(|c| c.distance_squared(self.face_lab[i][map[face]]))
                    })
                    .sum();
                if error < best.2 || (error == best.2 && i < best.0) {
                    best = (i, orientation, error);
                }
            }
        }
        (best.0, best.1)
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
                    faces: None,
                    opacity: None,
                    added: "1.20".into(),
                })
                .collect(),
        }
    }

    #[test]
    fn log_axis_chosen_from_top_vs_side() {
        let mut p = palette(&[[120, 120, 120], [90, 90, 90]]);
        p.blocks[0].id = "minecraft:oak_log".into();
        p.blocks[0].faces = Some([[220; 3], [220; 3], [50; 3], [50; 3], [50; 3], [50; 3]]);
        let mut m = Matcher::new(&p);
        let mut f = [Some(srgb_to_linear([50; 3])); 6];
        f[0] = Some(srgb_to_linear([220; 3]));
        f[1] = f[0];
        assert_eq!(m.nearest_faces(&f), (0, Orientation::Axis(Axis::Y)));
        f = [Some(srgb_to_linear([50; 3])); 6];
        f[4] = Some(srgb_to_linear([220; 3]));
        f[5] = f[4];
        assert_eq!(m.nearest_faces(&f), (0, Orientation::Axis(Axis::X)));
    }

    #[test]
    fn pumpkin_facing_follows_face() {
        let mut p = palette(&[[120; 3]]);
        p.blocks[0].id = "minecraft:carved_pumpkin".into();
        p.blocks[0].faces = Some([[50; 3], [50; 3], [220; 3], [50; 3], [50; 3], [50; 3]]);
        let mut f = [None; 6];
        f[5] = Some(srgb_to_linear([220; 3]));
        assert_eq!(
            Matcher::new(&p).nearest_faces(&f),
            (0, Orientation::Facing(Facing::East))
        );
    }

    #[test]
    fn single_exposed_face_ignores_hidden() {
        let mut p = palette(&[[120; 3], [100; 3]]);
        p.blocks[0].faces = Some([[0; 3], [0; 3], [200; 3], [0; 3], [0; 3], [0; 3]]);
        let mut f = [None; 6];
        f[2] = Some(srgb_to_linear([200; 3]));
        assert_eq!(Matcher::new(&p).nearest_faces(&f).0, 0);
    }

    #[test]
    fn uniform_faces_same_as_nearest() {
        let mut p = palette(&[[20; 3], [200; 3]]);
        for b in &mut p.blocks {
            b.faces = Some([b.rgb; 6]);
        }
        let c = srgb_to_linear([100; 3]);
        let mut m = Matcher::new(&p);
        assert_eq!(m.nearest_faces(&[Some(c); 6]).0, m.nearest(c));
    }

    proptest::proptest! {
        #[test]
        fn prefilter_top8_keeps_optimum(colors in proptest::collection::vec(proptest::array::uniform3(proptest::num::u8::ANY), 1..=8), sample in proptest::array::uniform3(proptest::num::u8::ANY)) {
            let mut p = palette(&colors);
            for b in &mut p.blocks { b.faces = Some([b.rgb; 6]); }
            let c = srgb_to_linear(sample);
            let mut m = Matcher::new(&p);
            let actual = m.nearest_faces(&[Some(c); 6]).0;
            let lab = linear_to_oklab(srgb_to_linear(sample));
            let optimum = p.blocks.iter().enumerate().min_by(|(ia,a),(ib,b)| {
                linear_to_oklab(srgb_to_linear(a.rgb)).distance_squared(lab).total_cmp(&linear_to_oklab(srgb_to_linear(b.rgb)).distance_squared(lab)).then(ia.cmp(ib))
            }).unwrap().0;
            proptest::prop_assert_eq!(actual, optimum);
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
