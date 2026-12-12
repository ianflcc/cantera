//! Packs block face textures into one RGBA image for the GPU, with mipmaps
//! so distant blocks do not shimmer. Each texture sits in the middle of a
//! cell twice its size; the margin repeats the texture (it tiles), so
//! filtering at a slot's edge never picks up a neighbor, and halving the
//! cell for each mip level never mixes two textures.

use super::shape::tint_of;
pub use cantera_core::mesh::Texture;
use cantera_core::BlockFaces;
use std::collections::HashMap;

/// Largest atlas side; wgpu's default limit for 2D textures.
pub const MAX_SIDE: u32 = 8192;
/// Side of the flat-color tiles used when a block has no texture.
const FLAT_TILE: u32 = 16;

pub struct Atlas {
    pub side: u32,
    /// Texture side in pixels (a power of two).
    pub tile: u32,
    /// Level 0.
    pub rgba: Vec<u8>,
    /// Levels 1.. (each half the side of the previous), down to 1 px tiles.
    pub mips: Vec<Vec<u8>>,
    slots: HashMap<String, [f32; 4]>,
}

/// Halves an RGBA image of side `side` with a 2×2 box filter.
fn downsample(rgba: &[u8], side: u32) -> Vec<u8> {
    let half = side / 2;
    let mut out = vec![0u8; (half * half * 4) as usize];
    for y in 0..half {
        for x in 0..half {
            for c in 0..4 {
                let at = |dx: u32, dy: u32| {
                    rgba[(((2 * y + dy) * side + 2 * x + dx) * 4 + c) as usize] as u32
                };
                let sum = at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1);
                out[((y * half + x) * 4 + c) as usize] = ((sum + 2) / 4) as u8;
            }
        }
    }
    out
}

/// Largest power of two not above `n` (at least 1).
fn pow2_floor(n: u32) -> u32 {
    1 << (u32::BITS - 1 - n.max(1).leading_zeros())
}

/// Width shared by most textures; ties go to the smaller one.
fn most_common_width(tiles: &[(String, Texture)]) -> u32 {
    let mut n: HashMap<u32, usize> = HashMap::new();
    for (_, t) in tiles {
        *n.entry(t.width).or_default() += 1;
    }
    n.into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .map_or(FLAT_TILE, |(w, _)| w.max(1))
}

impl Atlas {
    pub fn build(tiles: Vec<(String, Texture)>) -> Atlas {
        Atlas::build_with_max(tiles, MAX_SIDE)
    }

    /// One slot per distinct key (first texture wins). Every texture is
    /// scaled (nearest) to the most common width (rounded down to a power of
    /// two), halved until the atlas fits `max_side`.
    pub fn build_with_max(tiles: Vec<(String, Texture)>, max_side: u32) -> Atlas {
        let mut seen = std::collections::HashSet::new();
        let tiles: Vec<(String, Texture)> = tiles
            .into_iter()
            .filter(|(k, _)| seen.insert(k.clone()))
            .collect();
        let n = tiles.len().max(1) as u32;
        let cols = (n as f64).sqrt().ceil() as u32;
        let mut tile = pow2_floor(most_common_width(&tiles));
        while cols * tile * 2 > max_side && tile > 1 {
            tile /= 2;
        }
        let cell = tile * 2;
        let margin = tile / 2;
        let side = (cols * cell).next_power_of_two();
        let mut rgba = vec![0u8; (side * side * 4) as usize];
        let mut slots = HashMap::new();
        for (i, (key, tex)) in tiles.into_iter().enumerate() {
            let (ox, oy) = ((i as u32 % cols) * cell, (i as u32 / cols) * cell);
            for y in 0..cell {
                for x in 0..cell {
                    // The margin wraps around: textures tile seamlessly.
                    let tx = (x + tile - margin) % tile;
                    let ty = (y + tile - margin) % tile;
                    let sx = (tx * tex.width / tile).min(tex.width.saturating_sub(1));
                    let sy = (ty * tex.height / tile).min(tex.height.saturating_sub(1));
                    let p = tex
                        .rgba
                        .get((sy * tex.width + sx) as usize)
                        .copied()
                        .unwrap_or([255, 0, 255, 255]);
                    let at = (((oy + y) * side + ox + x) * 4) as usize;
                    rgba[at..at + 4].copy_from_slice(&p);
                }
            }
            let s = side as f32;
            slots.insert(
                key,
                [
                    (ox + margin) as f32 / s,
                    (oy + margin) as f32 / s,
                    (ox + margin + tile) as f32 / s,
                    (oy + margin + tile) as f32 / s,
                ],
            );
        }
        // Down to 1 px textures in 2 px cells: a 2×2 box never spans cells.
        let mut mips: Vec<Vec<u8>> = Vec::new();
        let mut level_tile = tile;
        let mut level_side = side;
        while level_tile > 1 {
            let next = downsample(mips.last().unwrap_or(&rgba), level_side);
            level_side /= 2;
            level_tile /= 2;
            mips.push(next);
        }
        Atlas {
            side,
            tile,
            rgba,
            mips,
            slots,
        }
    }

    /// Number of mip levels, level 0 included.
    pub fn levels(&self) -> u32 {
        self.mips.len() as u32 + 1
    }

    /// `u0, v0, u1, v1` of a key's slot (inside the margin).
    pub fn uv(&self, key: &str) -> Option<[f32; 4]> {
        self.slots.get(key).copied()
    }

    /// `u0, v0, width, height` of a key's slot (inside the margin).
    pub fn slot(&self, key: &str) -> Option<[f32; 4]> {
        self.slots
            .get(key)
            .map(|&[u0, v0, u1, v1]| [u0, v0, u1 - u0, v1 - v0])
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

/// Atlas key of face `i` of block `id` whose texture is `key`: tinted
/// faces get their own slot, since the same texture is plain elsewhere.
fn face_key(id: &str, i: usize, key: &str) -> String {
    match tint_of(id) {
        Some((rgb, on)) if on[i] => format!("{key}{}", hex(rgb)),
        _ => key.to_string(),
    }
}

/// Atlas keys of a block's six faces: its textures when known, else `rgb`
/// as a flat tile.
pub fn block_keys(id: &str, faces: Option<&BlockFaces>, rgb: [u8; 3]) -> [String; 6] {
    match faces {
        Some(f) => std::array::from_fn(|i| face_key(id, i, &f.faces[i].key)),
        None => std::array::from_fn(|_| hex(rgb)),
    }
}

/// The tiles [`block_keys`] names for a block, tints applied; flat color
/// blocks need no tile of their own beyond [`flat_tile`].
pub fn block_tiles(id: &str, faces: &BlockFaces) -> Vec<(String, Texture)> {
    let tint = tint_of(id);
    (0..6)
        .map(|i| {
            let face = &faces.faces[i];
            let texture = match tint {
                Some((rgb, on)) if on[i] => multiply(&face.image, rgb),
                _ => face.image.clone(),
            };
            (face_key(id, i, &face.key), texture)
        })
        .collect()
}

/// `texture` with every pixel's color multiplied by `rgb / 255`.
fn multiply(texture: &Texture, rgb: [u8; 3]) -> Texture {
    let scale = |c: u8, m: u8| ((u32::from(c) * u32::from(m) + 127) / 255) as u8;
    Texture {
        width: texture.width,
        height: texture.height,
        rgba: texture
            .rgba
            .iter()
            .map(|p| {
                [
                    scale(p[0], rgb[0]),
                    scale(p[1], rgb[1]),
                    scale(p[2], rgb[2]),
                    p[3],
                ]
            })
            .collect(),
    }
}

/// A solid tile for a flat color, keyed `#rrggbb`.
pub fn flat_tile(rgb: [u8; 3]) -> (String, Texture) {
    let n = FLAT_TILE;
    let texture = Texture {
        width: n,
        height: n,
        rgba: vec![[rgb[0], rgb[1], rgb[2], 255]; (n * n) as usize],
    };
    (hex(rgb), texture)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cantera_core::BlockTable;

    fn solid(n: u32, rgba: [u8; 4]) -> Texture {
        Texture {
            width: n,
            height: n,
            rgba: vec![rgba; (n * n) as usize],
        }
    }

    fn px(a: &Atlas, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * a.side + x) * 4) as usize;
        a.rgba[i..i + 4].try_into().unwrap()
    }

    /// First pixel of a key's texture (inside the margin).
    fn slot_origin(a: &Atlas, key: &str) -> (u32, u32) {
        let uv = a.uv(key).unwrap();
        let x = (uv[0] * a.side as f32).round() as u32;
        let y = (uv[1] * a.side as f32).round() as u32;
        (x, y)
    }

    #[test]
    fn identical_keys_share_one_slot() {
        let a = Atlas::build(vec![
            ("a".into(), solid(16, [1, 1, 1, 255])),
            ("b".into(), solid(16, [2, 2, 2, 255])),
            ("a".into(), solid(16, [1, 1, 1, 255])),
        ]);
        assert_eq!(a.len(), 2);
        assert_ne!(a.uv("a"), a.uv("b"));
        assert!(a.uv("c").is_none());
    }

    #[test]
    fn margin_wraps_the_texture() {
        let (pa, pb, pc, pd) = (
            [10, 0, 0, 255],
            [20, 0, 0, 255],
            [30, 0, 0, 255],
            [40, 0, 0, 128],
        );
        let checker = Texture {
            width: 2,
            height: 2,
            rgba: vec![pa, pb, pc, pd],
        };
        let a = Atlas::build(vec![("c".into(), checker)]);
        assert_eq!(a.tile, 2);
        let (x, y) = slot_origin(&a, "c");
        assert_eq!(px(&a, x, y), pa);
        assert_eq!(px(&a, x + 1, y), pb);
        assert_eq!(px(&a, x - 1, y), pb, "left margin is the right column");
        assert_eq!(px(&a, x, y - 1), pc, "top margin is the bottom row");
        assert_eq!(
            px(&a, x - 1, y - 1),
            pd,
            "corner; the alpha is kept for cutouts"
        );
        assert_eq!(px(&a, x + 2, y + 2), pa, "bottom-right margin wraps");
    }

    #[test]
    fn mip_levels_never_mix_textures() {
        let colors: Vec<[u8; 4]> = (0..5).map(|i| [i * 50, 255 - i * 50, 7, 255]).collect();
        let a = Atlas::build(
            colors
                .iter()
                .enumerate()
                .map(|(i, c)| (format!("t{i}"), solid(16, *c)))
                .collect(),
        );
        assert_eq!(a.tile, 16);
        assert_eq!(a.levels(), 5, "16, 8, 4, 2, 1 px");
        for (level, img) in std::iter::once(&a.rgba).chain(&a.mips).enumerate() {
            let side = a.side >> level;
            assert_eq!(img.len(), (side * side * 4) as usize);
            for (i, c) in colors.iter().enumerate() {
                let uv = a.uv(&format!("t{i}")).unwrap();
                let tile = a.tile >> level;
                // The whole cell, margin included.
                let half = tile as f32 / 2.0;
                let x0 = (uv[0] * side as f32 - half).round() as u32;
                let y0 = (uv[1] * side as f32 - half).round() as u32;
                for y in y0..y0 + tile * 2 {
                    for x in x0..x0 + tile * 2 {
                        let at = ((y * side + x) * 4) as usize;
                        assert_eq!(&img[at..at + 4], c, "level {level} texture {i}");
                    }
                }
            }
        }
    }

    #[test]
    fn odd_widths_round_down_to_a_power_of_two() {
        let a = Atlas::build(vec![("a".into(), solid(24, [1, 2, 3, 255]))]);
        assert_eq!(a.tile, 16);
        assert_eq!(a.levels(), 5);
    }

    #[test]
    fn mixed_sizes_scale_to_most_common() {
        let mut big = solid(32, [255, 0, 0, 255]);
        for y in 0..32 {
            for x in 16..32 {
                big.rgba[y * 32 + x] = [0, 0, 255, 255];
            }
        }
        let a = Atlas::build(vec![
            ("x".into(), solid(16, [1, 1, 1, 255])),
            ("y".into(), solid(16, [2, 2, 2, 255])),
            ("z".into(), solid(16, [3, 3, 3, 255])),
            ("big".into(), big),
        ]);
        assert_eq!(a.tile, 16);
        let (x, y) = slot_origin(&a, "big");
        assert_eq!(px(&a, x, y), [255, 0, 0, 255]);
        assert_eq!(px(&a, x + 15, y), [0, 0, 255, 255]);
        assert_eq!(px(&a, x + 7, y), [255, 0, 0, 255]);
        assert_eq!(px(&a, x + 8, y), [0, 0, 255, 255]);
    }

    #[test]
    fn huge_tiles_shrink_to_fit() {
        let tiles = (0..40)
            .map(|i| (format!("t{i}"), solid(64, [i as u8, 0, 0, 255])))
            .collect();
        let a = Atlas::build_with_max(tiles, 256);
        assert!(a.side <= 256);
        assert!(a.tile < 64);
        assert_eq!(a.rgba.len(), (a.side * a.side * 4) as usize);
        assert_eq!(a.len(), 40);
    }

    #[test]
    fn missing_faces_use_table_color() {
        let table = BlockTable::from_json(
            r#"{"format":1,"generated_from":["1.20"],"blocks":[
            {"id":"minecraft:red_wool","rgb":[160,39,34],"added":"1.20"}]}"#,
        )
        .unwrap();
        let rgb = table.get("minecraft:red_wool").unwrap().rgb;
        let keys = block_keys("minecraft:red_wool", None, rgb);
        assert_eq!(keys, std::array::from_fn(|_| "#a02722".to_string()));
        let (key, tex) = flat_tile([160, 39, 34]);
        assert_eq!(key, "#a02722");
        assert_eq!((tex.width, tex.height), (16, 16));
        assert!(tex.rgba.iter().all(|p| *p == [160, 39, 34, 255]));
    }

    fn faces_of(gray: u8) -> BlockFaces {
        BlockFaces {
            faces: std::array::from_fn(|i| {
                std::sync::Arc::new(cantera_core::FaceTexture {
                    key: format!("t{i}"),
                    image: solid(2, [gray, gray, gray, 255]),
                })
            }),
        }
    }

    #[test]
    fn tinted_faces_get_their_own_slot_and_color() {
        let faces = faces_of(200);
        let tiles = block_tiles("minecraft:grass_block[snowy=false]", &faces);
        let keys = block_keys("minecraft:grass_block[snowy=false]", Some(&faces), [0; 3]);
        assert_eq!(tiles.iter().map(|t| t.0.clone()).collect::<Vec<_>>(), keys);
        // Only the top (+Y, index 2) is tinted.
        assert_eq!(keys[2], "t2#91bd59");
        assert_eq!(keys[0], "t0");
        assert_eq!(tiles[0].1.rgba[0], [200, 200, 200, 255]);
        let tinted = tiles[2].1.rgba[0];
        assert_eq!(tinted, [114, 148, 70, 255]);
    }

    #[test]
    fn untinted_blocks_keep_their_texture_keys() {
        let faces = faces_of(50);
        let keys = block_keys("minecraft:stone", Some(&faces), [0; 3]);
        assert_eq!(keys, std::array::from_fn(|i| format!("t{i}")));
        let tiles = block_tiles("minecraft:stone", &faces);
        assert!(tiles.iter().all(|t| t.1.rgba[0] == [50, 50, 50, 255]));
    }
}
