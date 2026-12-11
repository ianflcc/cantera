//! Packs block face textures into one RGBA image for the GPU. Each texture
//! gets a square slot with a 1 px border that repeats its edge pixels, so
//! nearest sampling at a slot's edge never picks up the neighbor.

pub use cantera_core::mesh::Texture;
use cantera_core::{BlockFaces, BlockTable};
use std::collections::HashMap;

/// Largest atlas side; wgpu's default limit for 2D textures.
pub const MAX_SIDE: u32 = 8192;
/// Side of the flat-color tiles used when a block has no texture.
const FLAT_TILE: u32 = 16;

pub struct Atlas {
    pub side: u32,
    pub tile: u32,
    pub rgba: Vec<u8>,
    slots: HashMap<String, [f32; 4]>,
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
    /// scaled (nearest) to the most common width, halved until the atlas
    /// fits `max_side`.
    pub fn build_with_max(tiles: Vec<(String, Texture)>, max_side: u32) -> Atlas {
        let mut seen = std::collections::HashSet::new();
        let tiles: Vec<(String, Texture)> = tiles
            .into_iter()
            .filter(|(k, _)| seen.insert(k.clone()))
            .collect();
        let n = tiles.len().max(1) as u32;
        let cols = (n as f64).sqrt().ceil() as u32;
        let mut tile = most_common_width(&tiles);
        while cols * (tile + 2) > max_side && tile > 1 {
            tile /= 2;
        }
        let cell = tile + 2;
        let side = (cols * cell).next_power_of_two();
        let mut rgba = vec![0u8; (side * side * 4) as usize];
        let mut slots = HashMap::new();
        for (i, (key, tex)) in tiles.into_iter().enumerate() {
            let (ox, oy) = ((i as u32 % cols) * cell, (i as u32 / cols) * cell);
            for y in 0..cell {
                for x in 0..cell {
                    // Border pixels clamp to the nearest inner pixel.
                    let tx = x.saturating_sub(1).min(tile - 1);
                    let ty = y.saturating_sub(1).min(tile - 1);
                    let sx = (tx * tex.width / tile).min(tex.width.saturating_sub(1));
                    let sy = (ty * tex.height / tile).min(tex.height.saturating_sub(1));
                    let mut p = tex
                        .rgba
                        .get((sy * tex.width + sx) as usize)
                        .copied()
                        .unwrap_or([255, 0, 255, 255]);
                    p[3] = 255;
                    let at = (((oy + y) * side + ox + x) * 4) as usize;
                    rgba[at..at + 4].copy_from_slice(&p);
                }
            }
            let s = side as f32;
            slots.insert(
                key,
                [
                    (ox + 1) as f32 / s,
                    (oy + 1) as f32 / s,
                    (ox + 1 + tile) as f32 / s,
                    (oy + 1 + tile) as f32 / s,
                ],
            );
        }
        Atlas {
            side,
            tile,
            rgba,
            slots,
        }
    }

    /// `u0, v0, u1, v1` of a key's slot (inside the border).
    pub fn uv(&self, key: &str) -> Option<[f32; 4]> {
        self.slots.get(key).copied()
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

/// Atlas keys of a block's six faces: its textures when known, else its
/// color from the table as a flat tile (gray when the table lacks it).
pub fn block_keys(id: &str, faces: Option<&BlockFaces>, table: &BlockTable) -> [String; 6] {
    match faces {
        Some(f) => std::array::from_fn(|i| f.faces[i].key.clone()),
        None => {
            let rgb = table.get(id).map_or([128, 128, 128], |b| b.rgb);
            std::array::from_fn(|_| hex(rgb))
        }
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

    /// Top-left pixel of a key's slot, including the 1 px border.
    fn slot_origin(a: &Atlas, key: &str) -> (u32, u32) {
        let uv = a.uv(key).unwrap();
        let x = (uv[0] * a.side as f32).round() as u32 - 1;
        let y = (uv[1] * a.side as f32).round() as u32 - 1;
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
    fn border_repeats_edge_pixels() {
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
        assert_eq!(px(&a, x + 1, y + 1), pa);
        assert_eq!(px(&a, x, y + 1), pa, "left border repeats the left column");
        assert_eq!(px(&a, x, y + 2), pc);
        assert_eq!(px(&a, x + 1, y), pa, "top border repeats the top row");
        assert_eq!(px(&a, x, y), pa, "corner repeats the corner");
        assert_eq!(px(&a, x + 3, y + 3), [40, 0, 0, 255], "alpha forced opaque");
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
        assert_eq!(px(&a, x + 1, y + 1), [255, 0, 0, 255]);
        assert_eq!(px(&a, x + 16, y + 1), [0, 0, 255, 255]);
        assert_eq!(px(&a, x + 8, y + 1), [255, 0, 0, 255]);
        assert_eq!(px(&a, x + 9, y + 1), [0, 0, 255, 255]);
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
        let keys = block_keys("minecraft:red_wool", None, &table);
        assert_eq!(keys, std::array::from_fn(|_| "#a02722".to_string()));
        let (key, tex) = flat_tile([160, 39, 34]);
        assert_eq!(key, "#a02722");
        assert_eq!((tex.width, tex.height), (16, 16));
        assert!(tex.rgba.iter().all(|p| *p == [160, 39, 34, 255]));
    }
}
