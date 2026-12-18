//! Sign models and rasterized block-entity text.
use crate::assets::Layers;
use crate::entity_model::{cube, EntityData};
use crate::model::{BakedModel, BakedQuad};
use glam::{Mat4, Vec3};
use image::{Rgba, RgbaImage};
use rustc_hash::FxHashMap;
use std::hash::{Hash, Hasher};

#[derive(Clone)]
struct Glyph {
    pixels: RgbaImage,
    width: u32,
}
/// Bitmap glyphs loaded once per resource stack.
pub struct Font {
    glyphs: FxHashMap<char, Glyph>,
}
impl Default for Font {
    fn default() -> Self {
        let mut glyphs = FxHashMap::default();
        // Compact 5x7 fallback, with independently readable letters and digits.
        let chars = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789?";
        let patterns = [
            [14, 17, 17, 31, 17, 17, 17],
            [30, 17, 17, 30, 17, 17, 30],
            [14, 17, 16, 16, 16, 17, 14],
            [30, 17, 17, 17, 17, 17, 30],
            [31, 16, 16, 30, 16, 16, 31],
            [31, 16, 16, 30, 16, 16, 16],
            [14, 17, 16, 23, 17, 17, 15],
            [17, 17, 17, 31, 17, 17, 17],
            [14, 4, 4, 4, 4, 4, 14],
            [7, 2, 2, 2, 18, 18, 12],
            [17, 18, 20, 24, 20, 18, 17],
            [16, 16, 16, 16, 16, 16, 31],
            [17, 27, 21, 21, 17, 17, 17],
            [17, 25, 21, 19, 17, 17, 17],
            [14, 17, 17, 17, 17, 17, 14],
            [30, 17, 17, 30, 16, 16, 16],
            [14, 17, 17, 17, 21, 18, 13],
            [30, 17, 17, 30, 20, 18, 17],
            [15, 16, 16, 14, 1, 1, 30],
            [31, 4, 4, 4, 4, 4, 4],
            [17, 17, 17, 17, 17, 17, 14],
            [17, 17, 17, 17, 17, 10, 4],
            [17, 17, 17, 21, 21, 21, 10],
            [17, 17, 10, 4, 10, 17, 17],
            [17, 17, 10, 4, 4, 4, 4],
            [31, 1, 2, 4, 8, 16, 31],
            [14, 17, 19, 21, 25, 17, 14],
            [4, 12, 4, 4, 4, 4, 14],
            [14, 17, 1, 2, 4, 8, 31],
            [30, 1, 1, 14, 1, 1, 30],
            [2, 6, 10, 18, 31, 2, 2],
            [31, 16, 16, 30, 1, 1, 30],
            [14, 16, 16, 30, 17, 17, 14],
            [31, 1, 2, 4, 8, 8, 8],
            [14, 17, 17, 14, 17, 17, 14],
            [14, 17, 17, 15, 1, 1, 14],
            [14, 17, 1, 2, 4, 0, 4],
        ];
        for (ch, rows) in chars.chars().zip(patterns) {
            let mut pixels = RgbaImage::new(5, 7);
            for (y, bits) in rows.into_iter().enumerate() {
                for x in 0..5 {
                    if bits & (1 << (4 - x)) != 0 {
                        pixels.put_pixel(x, y as u32, Rgba([255; 4]));
                    }
                }
            }
            let g = Glyph { pixels, width: 5 };
            glyphs.insert(ch, g.clone());
            if ch.is_ascii_uppercase() {
                glyphs.insert(ch.to_ascii_lowercase(), g);
            }
        }
        Self { glyphs }
    }
}
impl Font {
    pub(crate) fn load(layers: &mut Layers) -> Self {
        let mut result = Self::default();
        fn providers(
            layers: &mut Layers,
            id: &str,
            depth: usize,
            out: &mut Vec<serde_json::Value>,
        ) {
            if depth >= 16 {
                return;
            }
            let (ns, path) = id.split_once(':').unwrap_or(("minecraft", id));
            let Some(json) = layers.json(&format!("assets/{ns}/font/{path}.json")) else {
                return;
            };
            let Some(items) = json.get("providers").and_then(|v| v.as_array()) else {
                return;
            };
            for item in items {
                if item.get("type").and_then(|v| v.as_str()) == Some("reference") {
                    if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                        providers(layers, id, depth + 1, out);
                    }
                } else {
                    out.push(item.clone());
                }
            }
        }
        let mut all = Vec::new();
        providers(layers, "minecraft:default", 0, &mut all);
        // Earlier providers have priority.
        for provider in all.iter().rev() {
            if provider.get("type").and_then(|v| v.as_str()) != Some("bitmap") {
                continue;
            }
            let Some(file) = provider.get("file").and_then(|v| v.as_str()) else {
                continue;
            };
            let (ns, path) = file.split_once(':').unwrap_or(("minecraft", file));
            let Some(bytes) = layers.read(&format!("assets/{ns}/textures/{path}")) else {
                continue;
            };
            let Ok(image) = image::load_from_memory(&bytes) else {
                continue;
            };
            let Some(rows) = provider.get("chars").and_then(|v| v.as_array()) else {
                continue;
            };
            let rows: Vec<&str> = rows.iter().filter_map(|v| v.as_str()).collect();
            result.add_bitmap(
                &image.to_rgba8(),
                &rows,
                provider
                    .get("height")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(8)
                    .clamp(1, 64) as u32,
            );
        }
        result
    }
    fn add_bitmap(&mut self, image: &RgbaImage, rows: &[&str], height: u32) {
        let columns = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0) as u32;
        if columns == 0 || rows.is_empty() {
            return;
        }
        let cw = image.width() / columns;
        let ch = image.height() / rows.len() as u32;
        if cw == 0 || ch == 0 {
            return;
        }
        for (row, chars) in rows.iter().enumerate() {
            for (col, c) in chars.chars().enumerate() {
                if c == '\0' || c == ' ' {
                    continue;
                }
                let mut glyph = RgbaImage::new(cw, ch);
                let mut width = 0;
                for y in 0..ch {
                    for x in 0..cw {
                        let pixel = *image.get_pixel(col as u32 * cw + x, row as u32 * ch + y);
                        if pixel[3] != 0 {
                            width = width.max(x + 1);
                        }
                        glyph.put_pixel(x, y, pixel);
                    }
                }
                if width == 0 {
                    continue;
                }
                let w = ((width * height + ch / 2) / ch).max(1);
                let scaled = image::imageops::resize(
                    &glyph,
                    (cw * height / ch).max(1),
                    height,
                    image::imageops::FilterType::Nearest,
                );
                self.glyphs.insert(
                    c,
                    Glyph {
                        pixels: scaled,
                        width: w,
                    },
                );
            }
        }
    }
    fn glyph(&self, c: char) -> Option<&Glyph> {
        self.glyphs.get(&c).or_else(|| self.glyphs.get(&'?'))
    }
    fn width(&self, c: char) -> u32 {
        if c == ' ' {
            4
        } else {
            self.glyph(c).map_or(5, |g| g.width)
        }
    }
}
/// Minecraft dye RGB values.
pub fn dye_color(color: &str) -> u32 {
    match color.strip_prefix("minecraft:").unwrap_or(color) {
        "white" => 0xf9fffe,
        "orange" => 0xf9801d,
        "magenta" => 0xc74ebd,
        "light_blue" => 0x3ab3da,
        "yellow" => 0xfed83d,
        "lime" => 0x80c71f,
        "pink" => 0xf38baa,
        "gray" => 0x474f52,
        "light_gray" => 0x9d9d97,
        "cyan" => 0x169c9c,
        "purple" => 0x8932b8,
        "blue" => 0x3c44aa,
        "brown" => 0x835432,
        "green" => 0x5e7c16,
        "red" => 0xb02e26,
        _ => 0x1d1d21,
    }
}
/// Rasterize four centered lines at four times the sign's texture resolution.
pub fn render_sign_text(
    font: &Font,
    lines: &[String; 4],
    color: &str,
    glow: bool,
    size: (u32, u32),
) -> RgbaImage {
    let mut image = RgbaImage::new(size.0, size.1);
    let scale = (size.1 / 48).max(1);
    let rgb = dye_color(color);
    let ink = Rgba([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255]);
    let dark = Rgba([ink[0] / 4, ink[1] / 4, ink[2] / 4, 255]);
    let mut mask = RgbaImage::new(size.0, size.1);
    for (row, line) in lines.iter().enumerate() {
        let width: u32 = line
            .chars()
            .map(|c| font.width(c) + 1)
            .sum::<u32>()
            .saturating_sub(1)
            * scale;
        let mut x = (i64::from(size.0) - i64::from(width)) / 2;
        let y = (4 + row as u32 * 10) * scale;
        for c in line.chars() {
            if c != ' ' {
                if let Some(g) = font.glyph(c) {
                    for gy in 0..g.pixels.height() {
                        for gx in 0..g.width.min(g.pixels.width()) {
                            let alpha = g.pixels.get_pixel(gx, gy)[3];
                            if alpha == 0 {
                                continue;
                            }
                            for sy in 0..scale {
                                for sx in 0..scale {
                                    let px = x + i64::from(gx * scale + sx);
                                    let py = y + gy * scale + sy;
                                    if px >= 0 && px < i64::from(size.0) && py < size.1 {
                                        mask.put_pixel(px as u32, py, Rgba([255, 255, 255, alpha]));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            x += i64::from((font.width(c) + 1) * scale);
        }
    }
    if glow {
        for (x, y, p) in mask.enumerate_pixels() {
            if p[3] == 0 {
                continue;
            }
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let xx = x as i64 + i64::from(dx) * i64::from(scale);
                    let yy = y as i64 + i64::from(dy) * i64::from(scale);
                    if xx >= 0 && yy >= 0 && xx < i64::from(size.0) && yy < i64::from(size.1) {
                        image.put_pixel(xx as u32, yy as u32, dark);
                    }
                }
            }
        }
    }
    for (x, y, p) in mask.enumerate_pixels() {
        if p[3] != 0 {
            image.put_pixel(x, y, Rgba([ink[0], ink[1], ink[2], p[3]]));
        }
    }
    image
}
fn transform(state: &str, wall: bool) -> Mat4 {
    if wall {
        return super::facing(state);
    }
    let props = crate::blockstate::properties(state);
    let r = props
        .get("rotation")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0)
        % 16;
    Mat4::from_translation(Vec3::splat(0.5))
        * Mat4::from_rotation_y(-(r as f32) * std::f32::consts::TAU / 16.)
        * Mat4::from_translation(Vec3::splat(-0.5))
}
pub(crate) fn bake(
    state: &str,
    data: &EntityData,
    font: &Font,
    dynamic: &super::dynamic::DynamicTextures,
    block_model: bool,
) -> BakedModel {
    let id = crate::blockstate::base_id(state)
        .strip_prefix("minecraft:")
        .unwrap_or(crate::blockstate::base_id(state));
    let hanging = id.ends_with("_hanging_sign");
    let wall = id.contains("_wall_");
    let wood = id
        .strip_suffix(if hanging {
            if wall {
                "_wall_hanging_sign"
            } else {
                "_hanging_sign"
            }
        } else if wall {
            "_wall_sign"
        } else {
            "_sign"
        })
        .unwrap_or("oak");
    let texture = format!(
        "entity/signs/{}{wood}",
        if hanging { "hanging/" } else { "" }
    );
    let matrix = transform(state, wall);
    let (board, tex_size, z, bottom, height) = if hanging {
        (
            cube([1., 0., 7.], [14., 10., 2.], (0, 12), &texture),
            (64, 64),
            7.,
            0.,
            10.,
        )
    } else if wall {
        (
            cube([-4., 4.5, 14.], [24., 12., 2.], (0, 0), &texture),
            (64, 32),
            14.,
            4.5,
            12.,
        )
    } else {
        (
            cube([-4., 8., 7.], [24., 12., 2.], (0, 0), &texture),
            (64, 32),
            7.,
            8.,
            12.,
        )
    };
    let mut boxes = vec![board];
    let attached = crate::blockstate::properties(state)
        .get("attached")
        .is_some_and(|s| s == "true");
    if hanging {
        if wall {
            boxes.push(cube([0., 10., 7.], [16., 2., 2.], (0, 0), &texture));
            boxes.push(cube([1., 10., 7.], [1., 6., 1.], (0, 6), &texture));
            boxes.push(cube([14., 10., 7.], [1., 6., 1.], (0, 6), &texture));
        } else if attached {
            boxes.push(cube([4., 10., 7.], [1., 6., 1.], (0, 6), &texture));
            boxes.push(cube([11., 10., 7.], [1., 6., 1.], (0, 6), &texture));
        } else {
            boxes.push(cube([2., 10., 7.], [1., 6., 1.], (0, 6), &texture));
            boxes.push(cube([13., 10., 7.], [1., 6., 1.], (0, 6), &texture));
        }
    } else if !wall {
        boxes.push(cube([7., 0., 7.], [2., 14., 2.], (0, 14), &texture));
    }
    let mut model = BakedModel {
        quads: boxes
            .iter()
            .enumerate()
            .flat_map(|(index, (b, t))| {
                let local = if hanging && !wall && !attached && index > 0 {
                    let pivot = Vec3::new(
                        if index == 1 { 2.5 / 16. } else { 13.5 / 16. },
                        10. / 16.,
                        0.5,
                    );
                    let angle = if index == 1 { -0.45 } else { 0.45 };
                    Mat4::from_translation(pivot)
                        * Mat4::from_rotation_z(angle)
                        * Mat4::from_translation(-pivot)
                } else {
                    Mat4::IDENTITY
                };
                b.quads(t, tex_size, matrix * local)
            })
            .collect(),
        boxes: Vec::new(),
        occludes: [false; 6],
        full_cube: false,
        translucent_hint: false,
    };
    for (back, lines, color, glow) in [
        (false, &data.text_front, &data.color_front, data.glow_front),
        (true, &data.text_back, &data.color_back, data.glow_back),
    ] {
        if lines.iter().all(|s| s.trim().is_empty()) {
            continue;
        }
        let size = if hanging { (56, 40) } else { (96, 48) };
        let image = render_sign_text(font, lines, color.as_deref().unwrap_or("black"), glow, size);
        let mut hash = rustc_hash::FxHasher::default();
        image.dimensions().hash(&mut hash);
        image.as_raw().hash(&mut hash);
        let texture = dynamic.insert(hash.finish(), image);
        let (left, right) = if hanging {
            (1. / 16., 15. / 16.)
        } else {
            (-4. / 16., 20. / 16.)
        };
        let y0 = bottom / 16.;
        let y1 = (bottom + height) / 16.;
        let zz = if back {
            (z + 2.) / 16. + 0.01
        } else {
            z / 16. - 0.01
        };
        let points = if back {
            [
                [right, y1, zz],
                [left, y1, zz],
                [left, y0, zz],
                [right, y0, zz],
            ]
        } else {
            [
                [left, y1, zz],
                [right, y1, zz],
                [right, y0, zz],
                [left, y0, zz],
            ]
        };
        model.quads.push(BakedQuad {
            pos: points.map(|p| {
                let mut p = Vec3::from_array(p);
                if block_model && !hanging {
                    let center_z = if wall { 15. / 16. } else { 0.5 };
                    p.x = 0.5 + (p.x - 0.5) * (2. / 3.);
                    p.y = p.y * (2. / 3.) + if wall { 1. / 12. } else { 0.25 };
                    p.z = center_z + (p.z - center_z) * (2. / 3.);
                }
                matrix.transform_point3(p).to_array()
            }),
            // Flip U horizontally while keeping CCW quad winding for front (-Z) and back (+Z).
            uv: [[1., 0.], [0., 0.], [0., 1.], [1., 1.]],
            texture,
            tint: None,
            cull: None,
            normal: matrix
                .transform_vector3(if back { Vec3::Z } else { -Vec3::Z })
                .to_array(),
            shade: false,
            layer: crate::model::RenderLayer::Cutout,
        });
    }
    model
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity_model::EntityData;
    use crate::model::BakedCache;
    use std::sync::Arc;
    fn cache() -> BakedCache {
        BakedCache::new(&[], &[], Arc::new(crate::NoReport)).unwrap()
    }
    fn lines(s: &str) -> [String; 4] {
        [s.into(), String::new(), String::new(), String::new()]
    }
    fn data(s: &str) -> EntityData {
        EntityData {
            text_front: lines(s),
            ..Default::default()
        }
    }
    #[test]
    fn glyph_width_from_alpha_column() {
        let mut pixels = vec![[0; 4]; 16 * 8];
        pixels[16 + 2] = [255; 4];
        pixels[16 + 12] = [255; 4];
        let dir = tempfile::tempdir().unwrap();
        let mut zip = crate::assets::test_jar::Zip::new();
        zip.file(
            "assets/minecraft/font/default.json",
            br#"{"providers":[{"type":"reference","id":"minecraft:include/test"}]}"#,
        );
        zip.file("assets/minecraft/font/include/test.json", br#"{"providers":[{"type":"bitmap","file":"minecraft:font/ascii.png","chars":["AB"]}]}"#);
        zip.file(
            "assets/minecraft/textures/font/ascii.png",
            &crate::assets::test_jar::png(16, 8, &pixels),
        );
        let path = zip.finish(dir.path(), "font.jar");
        let mut layers = Layers(vec![crate::assets::open_zip(&path).unwrap()]);
        let font = Font::load(&mut layers);
        assert_eq!(font.width('A'), 3);
        assert_eq!(font.width('B'), 5);
    }
    #[test]
    fn text_centered() {
        let img = render_sign_text(&Font::default(), &lines("A"), "black", false, (96, 48));
        let xs: Vec<_> = img
            .enumerate_pixels()
            .filter(|(_, _, p)| p[3] > 0)
            .map(|(x, _, _)| x)
            .collect();
        assert!(!xs.is_empty());
        assert!((xs.iter().min().unwrap() + xs.iter().max().unwrap()).abs_diff(95) <= 4);
    }
    #[test]
    fn empty_text_has_no_text_quad() {
        let c = cache();
        let m = c.get_entity("minecraft:oak_sign", &data("   "));
        assert!(m
            .quads
            .iter()
            .all(|q| !q.texture.starts_with("cantera:dyn/")));
    }
    #[test]
    fn non_ascii_falls_back_to_question_mark() {
        let f = Font::default();
        assert_eq!(
            render_sign_text(&f, &lines("\u{e9}\u{1f600}"), "black", false, (96, 48)),
            render_sign_text(&f, &lines("??"), "black", false, (96, 48))
        );
    }
    #[test]
    fn same_text_shares_dynamic_texture() {
        let c = cache();
        let a = c.get_entity("minecraft:oak_sign", &data("hello"));
        let b = c.get_entity("minecraft:birch_sign", &data("hello"));
        let tex = |m: &crate::model::BakedModel| {
            m.quads
                .iter()
                .find(|q| q.texture.starts_with("cantera:dyn/"))
                .unwrap()
                .texture
                .clone()
        };
        assert_eq!(tex(&a), tex(&b));
        assert!(c.dynamic().get(&tex(&a)).is_some());
    }
    #[test]
    fn glow_text_has_outline() {
        let f = Font::default();
        let a = render_sign_text(&f, &lines("A"), "red", false, (96, 48));
        let b = render_sign_text(&f, &lines("A"), "red", true, (96, 48));
        assert!(b.pixels().filter(|p| p[3] > 0).count() > a.pixels().filter(|p| p[3] > 0).count());
    }
    #[test]
    fn dye_colors_match_game_rgb() {
        let colors = [
            ("white", 0xf9fffe),
            ("orange", 0xf9801d),
            ("magenta", 0xc74ebd),
            ("light_blue", 0x3ab3da),
            ("yellow", 0xfed83d),
            ("lime", 0x80c71f),
            ("pink", 0xf38baa),
            ("gray", 0x474f52),
            ("light_gray", 0x9d9d97),
            ("cyan", 0x169c9c),
            ("purple", 0x8932b8),
            ("blue", 0x3c44aa),
            ("brown", 0x835432),
            ("green", 0x5e7c16),
            ("red", 0xb02e26),
            ("black", 0x1d1d21),
        ];
        for (name, rgb) in colors {
            assert_eq!(dye_color(name), rgb);
        }
    }
    #[test]
    fn standing_rotation_16_steps() {
        let c = cache();
        let mut normals = std::collections::HashSet::new();
        for r in 0..16 {
            let m = c.get_entity(
                &format!("minecraft:oak_sign[rotation={r}]"),
                &EntityData::default(),
            );
            let n = m.quads[1].normal;
            normals.insert(((n[0] * 1000.).round() as i32, (n[2] * 1000.).round() as i32));
        }
        assert_eq!(normals.len(), 16);
    }
    #[test]
    fn hanging_sign_chains_follow_attached() {
        let c = cache();
        let a = c.get_entity(
            "minecraft:oak_hanging_sign[attached=true,rotation=0]",
            &EntityData::default(),
        );
        let b = c.get_entity(
            "minecraft:oak_hanging_sign[attached=false,rotation=0]",
            &EntityData::default(),
        );
        assert_ne!(a.quads, b.quads);
    }
    #[test]
    fn unknown_wood_derives_texture_from_id() {
        let c = cache();
        for (id, tex) in [
            ("future_sign", "entity/signs/future"),
            ("future_wall_sign", "entity/signs/future"),
            ("future_hanging_sign", "entity/signs/hanging/future"),
            ("future_wall_hanging_sign", "entity/signs/hanging/future"),
        ] {
            let m = c.get_entity(&format!("minecraft:{id}"), &EntityData::default());
            assert!(m.quads.iter().any(|q| q.texture.as_ref() == tex), "{id}");
        }
    }
}
