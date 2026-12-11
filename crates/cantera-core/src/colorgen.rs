//! `colors build`: derive the block color table from Minecraft client jars
//! (plus optional resource packs layered on top, as the game does).

use crate::blocks::{parse_palette_txt, BlockColor, BlockTable};
use crate::color::{linear_to_srgb8, srgb8_to_linear};
use crate::error::{CanteraError, Result};
use crate::report::{Report, Stage};
use glam::Vec3;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use zip::ZipArchive;

const DENYLIST: &str = include_str!("../../../data/denylist.txt");
const BLOCKSTATES: &str = "assets/minecraft/blockstates/";
/// Longest model parent / texture alias chain we follow.
const MAX_CHAIN: usize = 16;

fn err(msg: impl ToString) -> CanteraError {
    CanteraError::ColorTable(msg.to_string())
}

fn open(path: &Path) -> Result<ZipArchive<File>> {
    let file = File::open(path).map_err(|e| err(format!("{}: {e}", path.display())))?;
    ZipArchive::new(file).map_err(|e| err(format!("{}: not a readable zip ({e})", path.display())))
}

/// Archives in priority order: the first one that has a file wins.
struct Layers(Vec<ZipArchive<File>>);

impl Layers {
    fn read(&mut self, path: &str) -> Option<Vec<u8>> {
        for zip in &mut self.0 {
            if let Ok(mut file) = zip.by_name(path) {
                let mut buf = Vec::new();
                if file.read_to_end(&mut buf).is_ok() {
                    return Some(buf);
                }
            }
        }
        None
    }

    fn json(&mut self, path: &str) -> Option<Value> {
        serde_json::from_slice(&self.read(path)?).ok()
    }

    /// Every block that has a blockstate file in any layer.
    fn block_names(&self) -> BTreeSet<String> {
        self.0
            .iter()
            .flat_map(|z| z.file_names())
            .filter_map(|n| n.strip_prefix(BLOCKSTATES)?.strip_suffix(".json"))
            .filter(|n| !n.contains('/'))
            .map(String::from)
            .collect()
    }
}

#[derive(Clone, Copy)]
enum Cube {
    All,
    Column,
    BottomTop,
    Full,
}

fn cube_kind(parent: &str) -> Option<Cube> {
    match parent {
        "block/cube_all" | "block/cube_mirrored_all" => Some(Cube::All),
        "block/cube_column" => Some(Cube::Column),
        "block/cube_bottom_top" => Some(Cube::BottomTop),
        "block/cube" => Some(Cube::Full),
        _ => None,
    }
}

/// Texture variable of each of the six faces.
fn faces(cube: Cube) -> [&'static str; 6] {
    match cube {
        Cube::All => ["all"; 6],
        Cube::Column => ["end", "end", "side", "side", "side", "side"],
        Cube::BottomTop => ["top", "bottom", "side", "side", "side", "side"],
        Cube::Full => ["up", "down", "north", "south", "east", "west"],
    }
}

fn strip_minecraft(s: &str) -> &str {
    s.strip_prefix("minecraft:").unwrap_or(s)
}

/// Model used for the default state: the only `""` variant, or `axis=y`.
fn blockstate_model(json: &Value) -> Option<String> {
    let variants = json.get("variants")?.as_object()?;
    let entry = if variants.len() == 1 && variants.contains_key("") {
        variants.get("")?
    } else if !variants.is_empty() && variants.keys().all(|k| k.starts_with("axis=")) {
        variants.get("axis=y")?
    } else {
        return None;
    };
    // Random-variant lists: every entry has the same colors, take the first.
    let first = match entry {
        Value::Array(list) => list.first()?,
        single => single,
    };
    Some(first.get("model")?.as_str()?.to_string())
}

/// Follows the `parent` chain to a known cube model, collecting texture
/// variables (a child overrides its parent).
fn resolve_model(layers: &mut Layers, model: &str) -> Option<(Cube, HashMap<String, String>)> {
    let mut textures = HashMap::new();
    let mut current = strip_minecraft(model).to_string();
    for _ in 0..MAX_CHAIN {
        if current.contains(':') {
            return None;
        }
        let json = layers.json(&format!("assets/minecraft/models/{current}.json"))?;
        if let Some(map) = json.get("textures").and_then(Value::as_object) {
            for (name, value) in map {
                if let Some(value) = value.as_str() {
                    textures
                        .entry(name.clone())
                        .or_insert_with(|| value.to_string());
                }
            }
        }
        let parent = strip_minecraft(json.get("parent")?.as_str()?);
        if let Some(cube) = cube_kind(parent) {
            return Some((cube, textures));
        }
        current = parent.to_string();
    }
    None
}

/// Resolves `#alias` chains down to a texture reference.
fn resolve_texture(textures: &HashMap<String, String>, variable: &str) -> Option<String> {
    let mut value = textures.get(variable)?.as_str();
    for _ in 0..MAX_CHAIN {
        match value.strip_prefix('#') {
            Some(next) => value = textures.get(next)?.as_str(),
            None => return Some(value.to_string()),
        }
    }
    None
}

fn texture_path(reference: &str) -> String {
    match reference.split_once(':') {
        Some((namespace, path)) => format!("assets/{namespace}/textures/{path}.png"),
        None => format!("assets/minecraft/textures/{reference}.png"),
    }
}

/// Mean linear color of a texture's first frame (animated textures are
/// vertical strips of squares); `None` when any pixel is not fully opaque.
fn mean_linear(png: &[u8]) -> Option<Vec3> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let (width, height) = img.dimensions();
    if width == 0 {
        return None;
    }
    let rows = height.min(width);
    let mut sum = Vec3::ZERO;
    for y in 0..rows {
        for x in 0..width {
            let p = img.get_pixel(x, y).0;
            if p[3] != 255 {
                return None;
            }
            sum += Vec3::new(
                srgb8_to_linear(p[0]),
                srgb8_to_linear(p[1]),
                srgb8_to_linear(p[2]),
            );
        }
    }
    Some(sum / (width * rows) as f32)
}

fn block_color(
    layers: &mut Layers,
    name: &str,
    cache: &mut HashMap<String, Option<Vec3>>,
) -> Option<[u8; 3]> {
    let state = layers.json(&format!("{BLOCKSTATES}{name}.json"))?;
    let (cube, textures) = resolve_model(layers, &blockstate_model(&state)?)?;
    let mut sum = Vec3::ZERO;
    for face in faces(cube) {
        let path = texture_path(&resolve_texture(&textures, face)?);
        let mean = match cache.get(&path) {
            Some(cached) => *cached,
            None => {
                let mean = layers.read(&path).and_then(|bytes| mean_linear(&bytes));
                cache.insert(path, mean);
                mean
            }
        }?;
        sum += mean;
    }
    let mean = sum / 6.0;
    Some([
        linear_to_srgb8(mean.x),
        linear_to_srgb8(mean.y),
        linear_to_srgb8(mean.z),
    ])
}

struct JarColors {
    id: String,
    world_version: i64,
    colors: BTreeMap<String, [u8; 3]>,
}

fn read_version(zip: &mut ZipArchive<File>) -> std::result::Result<(String, i64), String> {
    let mut text = String::new();
    zip.by_name("version.json")
        .map_err(|_| "no version.json (is this a client jar?)".to_string())?
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    let json: Value = serde_json::from_str(&text).map_err(|e| format!("bad version.json: {e}"))?;
    let id = json
        .get("id")
        .and_then(Value::as_str)
        .ok_or("version.json has no id")?;
    let world = json
        .get("world_version")
        .and_then(Value::as_i64)
        .ok_or("version.json has no world_version")?;
    Ok((id.to_string(), world))
}

/// Builds the color table from one or more client jars. Resource packs are
/// layered on top (a later pack beats an earlier one, and all beat the jar).
/// Colors come from the newest jar; `added` is the oldest jar that has the block.
pub fn build_table(
    jars: &[PathBuf],
    resource_packs: &[PathBuf],
    report: &dyn Report,
) -> Result<BlockTable> {
    if jars.is_empty() {
        return Err(err("at least one client jar is required"));
    }
    let denied: HashSet<String> = parse_palette_txt(DENYLIST).into_iter().collect();

    let mut found = Vec::new();
    for (i, jar) in jars.iter().enumerate() {
        report.progress(Stage::Load, i as u64, jars.len() as u64);
        let mut zip = open(jar)?;
        let (id, world_version) =
            read_version(&mut zip).map_err(|m| err(format!("{}: {m}", jar.display())))?;
        let mut archives = Vec::new();
        for pack in resource_packs.iter().rev() {
            archives.push(open(pack)?);
        }
        archives.push(zip);
        let layers = &mut Layers(archives);
        let mut cache = HashMap::new();
        let colors = layers
            .block_names()
            .into_iter()
            .filter(|name| !denied.contains(&format!("minecraft:{name}")))
            .filter_map(|name| {
                let rgb = block_color(layers, &name, &mut cache)?;
                Some((format!("minecraft:{name}"), rgb))
            })
            .collect();
        found.push(JarColors {
            id,
            world_version,
            colors,
        });
    }
    report.progress(Stage::Load, jars.len() as u64, jars.len() as u64);

    found.sort_by_key(|j| j.world_version);
    let newest = found.last().expect("at least one jar");
    let blocks = newest
        .colors
        .iter()
        .map(|(id, &rgb)| {
            let oldest = found
                .iter()
                .find(|j| j.colors.contains_key(id))
                .unwrap_or(newest);
            BlockColor {
                id: id.clone(),
                rgb,
                added: oldest.id.clone(),
            }
        })
        .collect();
    Ok(BlockTable {
        format: 1,
        generated_from: found.iter().map(|j| j.id.clone()).collect(),
        blocks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{linear_to_srgb8, srgb8_to_linear};
    use crate::error::CanteraError;
    use crate::report::NoReport;
    use std::io::{Cursor, Write};
    use std::path::Path;
    use zip::write::SimpleFileOptions;

    fn png(w: u32, h: u32, px: &[[u8; 4]]) -> Vec<u8> {
        let mut img = image::RgbaImage::new(w, h);
        for (i, p) in px.iter().enumerate() {
            img.put_pixel(i as u32 % w, i as u32 / w, image::Rgba(*p));
        }
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        png(w, h, &vec![rgba; (w * h) as usize])
    }

    /// Builds a zip in a temp dir; a "jar" is just a zip with game-shaped paths.
    struct Zip(zip::ZipWriter<Cursor<Vec<u8>>>);

    impl Zip {
        fn new() -> Self {
            Zip(zip::ZipWriter::new(Cursor::new(Vec::new())))
        }

        fn file(&mut self, path: &str, bytes: &[u8]) {
            self.0
                .start_file(path, SimpleFileOptions::default())
                .unwrap();
            self.0.write_all(bytes).unwrap();
        }

        fn version(&mut self, id: &str, world: i64) {
            let json = format!(r#"{{"id":"{id}","world_version":{world}}}"#);
            self.file("version.json", json.as_bytes());
        }

        fn cube_all(&mut self, name: &str, texture: Vec<u8>) {
            self.file(
                &format!("assets/minecraft/blockstates/{name}.json"),
                format!(r#"{{"variants":{{"":{{"model":"minecraft:block/{name}"}}}}}}"#).as_bytes(),
            );
            self.file(
                &format!("assets/minecraft/models/block/{name}.json"),
                format!(
                    r#"{{"parent":"minecraft:block/cube_all","textures":{{"all":"minecraft:block/{name}"}}}}"#
                )
                .as_bytes(),
            );
            self.file(
                &format!("assets/minecraft/textures/block/{name}.png"),
                &texture,
            );
        }

        fn oak_log(&mut self) {
            self.file(
                "assets/minecraft/blockstates/oak_log.json",
                br#"{"variants":{
                    "axis=x":{"model":"minecraft:block/oak_log_horizontal","x":90,"y":90},
                    "axis=y":{"model":"minecraft:block/oak_log"},
                    "axis=z":{"model":"minecraft:block/oak_log_horizontal","x":90}}}"#,
            );
            self.file(
                "assets/minecraft/models/block/oak_log.json",
                br#"{"parent":"minecraft:block/cube_column","textures":{
                    "end":"minecraft:block/oak_log_top","side":"minecraft:block/oak_log"}}"#,
            );
            self.file(
                "assets/minecraft/models/block/oak_log_horizontal.json",
                br#"{"parent":"minecraft:block/cube_column_horizontal","textures":{
                    "end":"minecraft:block/oak_log_top","side":"minecraft:block/oak_log"}}"#,
            );
            self.file(
                "assets/minecraft/textures/block/oak_log_top.png",
                &solid(2, 2, [200, 0, 0, 255]),
            );
            self.file(
                "assets/minecraft/textures/block/oak_log.png",
                &solid(2, 2, [0, 0, 200, 255]),
            );
        }

        fn finish(self, dir: &Path, name: &str) -> PathBuf {
            let path = dir.join(name);
            std::fs::write(&path, self.0.finish().unwrap().into_inner()).unwrap();
            path
        }
    }

    /// The jar described in the plan (Task 15 step 2).
    fn fake_jar(dir: &Path) -> PathBuf {
        let mut z = Zip::new();
        z.version("1.21.4", 4189);
        z.cube_all("stone", solid(2, 2, [100, 100, 100, 255]));
        z.oak_log();
        z.cube_all("glass", solid(2, 2, [200, 200, 200, 128]));
        // Not a cube: parent chain ends in an unknown model.
        z.file(
            "assets/minecraft/blockstates/oak_stairs.json",
            br#"{"variants":{"":{"model":"minecraft:block/oak_stairs"}}}"#,
        );
        z.file(
            "assets/minecraft/models/block/oak_stairs.json",
            br#"{"parent":"minecraft:block/stairs","textures":{"bottom":"minecraft:block/stone"}}"#,
        );
        z.cube_all("sand", solid(2, 2, [220, 200, 150, 255]));
        // Animated: 2x4 strip, the first frame is the top 2x2.
        let mut strip = vec![[10, 10, 10, 255]; 4];
        strip.extend(vec![[250, 250, 250, 255]; 4]);
        z.cube_all("lava_like", png(2, 4, &strip));
        z.finish(dir, "1.21.4.jar")
    }

    fn ids(t: &BlockTable) -> Vec<&str> {
        t.blocks.iter().map(|b| b.id.as_str()).collect()
    }

    fn rgb(t: &BlockTable, id: &str) -> [u8; 3] {
        t.get(id).unwrap_or_else(|| panic!("{id} missing")).rgb
    }

    #[test]
    fn fake_jar_table() {
        let dir = tempfile::tempdir().unwrap();
        let t = build_table(&[fake_jar(dir.path())], &[], &NoReport).unwrap();
        assert_eq!(
            ids(&t),
            [
                "minecraft:lava_like",
                "minecraft:oak_log",
                "minecraft:stone"
            ]
        );
        assert_eq!(rgb(&t, "minecraft:stone"), [100, 100, 100]);
        assert_eq!(rgb(&t, "minecraft:lava_like"), [10, 10, 10]);
        let lin = srgb8_to_linear(200);
        assert_eq!(
            rgb(&t, "minecraft:oak_log"),
            [
                linear_to_srgb8(2.0 * lin / 6.0),
                0,
                linear_to_srgb8(4.0 * lin / 6.0)
            ]
        );
        assert!(t.blocks.iter().all(|b| b.added == "1.21.4"));
        assert_eq!(t.generated_from, ["1.21.4"]);
        assert_eq!(t.format, 1);
    }

    #[test]
    fn two_jars_added_is_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Zip::new();
        a.version("1.20", 3463);
        a.cube_all("stone", solid(2, 2, [90, 90, 90, 255]));
        let a = a.finish(dir.path(), "a.jar");
        let mut b = Zip::new();
        b.version("1.21.4", 4189);
        b.cube_all("stone", solid(2, 2, [100, 100, 100, 255]));
        b.oak_log();
        let b = b.finish(dir.path(), "b.jar");

        // Order on the command line must not matter.
        for jars in [[a.clone(), b.clone()], [b, a]] {
            let t = build_table(&jars, &[], &NoReport).unwrap();
            assert_eq!(t.get("minecraft:stone").unwrap().added, "1.20");
            assert_eq!(t.get("minecraft:oak_log").unwrap().added, "1.21.4");
            // Colors come from the newest jar.
            assert_eq!(rgb(&t, "minecraft:stone"), [100, 100, 100]);
            assert_eq!(t.generated_from, ["1.20", "1.21.4"]);
        }
    }

    #[test]
    fn blocks_missing_from_the_newest_jar_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Zip::new();
        a.version("1.20", 3463);
        a.cube_all("stone", solid(2, 2, [90, 90, 90, 255]));
        a.cube_all("removed_block", solid(2, 2, [1, 2, 3, 255]));
        let a = a.finish(dir.path(), "a.jar");
        let mut b = Zip::new();
        b.version("1.21.4", 4189);
        b.cube_all("stone", solid(2, 2, [100, 100, 100, 255]));
        let b = b.finish(dir.path(), "b.jar");
        let t = build_table(&[a, b], &[], &NoReport).unwrap();
        assert_eq!(ids(&t), ["minecraft:stone"]);
    }

    #[test]
    fn resource_pack_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let jar = fake_jar(dir.path());
        let mut pack = Zip::new();
        pack.file(
            "assets/minecraft/textures/block/stone.png",
            &solid(2, 2, [50, 50, 50, 255]),
        );
        let pack = pack.finish(dir.path(), "pack.zip");
        let t = build_table(&[jar], &[pack], &NoReport).unwrap();
        assert_eq!(rgb(&t, "minecraft:stone"), [50, 50, 50]);
    }

    #[test]
    fn later_resource_pack_wins() {
        let dir = tempfile::tempdir().unwrap();
        let jar = fake_jar(dir.path());
        let mut first = Zip::new();
        first.file(
            "assets/minecraft/textures/block/stone.png",
            &solid(2, 2, [50, 50, 50, 255]),
        );
        let first = first.finish(dir.path(), "first.zip");
        let mut second = Zip::new();
        second.file(
            "assets/minecraft/textures/block/stone.png",
            &solid(2, 2, [60, 60, 60, 255]),
        );
        let second = second.finish(dir.path(), "second.zip");
        let t = build_table(&[jar], &[first, second], &NoReport).unwrap();
        assert_eq!(rgb(&t, "minecraft:stone"), [60, 60, 60]);
    }

    #[test]
    fn resource_pack_can_add_a_block_model() {
        let dir = tempfile::tempdir().unwrap();
        let jar = fake_jar(dir.path());
        let mut pack = Zip::new();
        pack.cube_all("ruby_block", solid(2, 2, [150, 10, 20, 255]));
        let pack = pack.finish(dir.path(), "pack.zip");
        let t = build_table(&[jar], &[pack], &NoReport).unwrap();
        assert_eq!(rgb(&t, "minecraft:ruby_block"), [150, 10, 20]);
    }

    #[test]
    fn unsupported_blockstates_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let mut z = Zip::new();
        z.version("1.21.4", 4189);
        z.cube_all("stone", solid(2, 2, [100, 100, 100, 255]));
        z.file(
            "assets/minecraft/blockstates/fence.json",
            br#"{"multipart":[{"apply":{"model":"minecraft:block/stone"}}]}"#,
        );
        z.file(
            "assets/minecraft/blockstates/grass.json",
            br#"{"variants":{"snowy=false":{"model":"minecraft:block/stone"},"snowy=true":{"model":"minecraft:block/stone"}}}"#,
        );
        z.file("assets/minecraft/blockstates/broken.json", b"{ not json");
        let t = build_table(&[z.finish(dir.path(), "j.jar")], &[], &NoReport).unwrap();
        assert_eq!(ids(&t), ["minecraft:stone"]);
    }

    #[test]
    fn variant_arrays_and_texture_aliases_resolve() {
        let dir = tempfile::tempdir().unwrap();
        let mut z = Zip::new();
        z.version("1.21.4", 4189);
        z.file(
            "assets/minecraft/blockstates/dirt.json",
            br##"{"variants":{"":[{"model":"minecraft:block/dirt"},{"model":"minecraft:block/dirt","y":90}]}}"##,
        );
        z.file(
            "assets/minecraft/models/block/dirt.json",
            br##"{"parent":"minecraft:block/cube_bottom_top","textures":{"particle":"#side","top":"#side","bottom":"#side","side":"minecraft:block/dirt"}}"##,
        );
        z.file(
            "assets/minecraft/textures/block/dirt.png",
            &solid(2, 2, [134, 96, 67, 255]),
        );
        let t = build_table(&[z.finish(dir.path(), "j.jar")], &[], &NoReport).unwrap();
        assert_eq!(rgb(&t, "minecraft:dirt"), [134, 96, 67]);
    }

    #[test]
    fn child_model_overrides_parent_textures() {
        let dir = tempfile::tempdir().unwrap();
        let mut z = Zip::new();
        z.version("1.21.4", 4189);
        z.file(
            "assets/minecraft/blockstates/b.json",
            br#"{"variants":{"":{"model":"minecraft:block/b"}}}"#,
        );
        z.file(
            "assets/minecraft/models/block/b.json",
            br#"{"parent":"minecraft:block/base","textures":{"all":"minecraft:block/child"}}"#,
        );
        z.file(
            "assets/minecraft/models/block/base.json",
            br#"{"parent":"minecraft:block/cube_all","textures":{"all":"minecraft:block/parent"}}"#,
        );
        z.file(
            "assets/minecraft/textures/block/child.png",
            &solid(2, 2, [11, 22, 33, 255]),
        );
        z.file(
            "assets/minecraft/textures/block/parent.png",
            &solid(2, 2, [99, 99, 99, 255]),
        );
        let t = build_table(&[z.finish(dir.path(), "j.jar")], &[], &NoReport).unwrap();
        assert_eq!(rgb(&t, "minecraft:b"), [11, 22, 33]);
    }

    #[test]
    fn missing_version_json_is_a_color_table_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut z = Zip::new();
        z.cube_all("stone", solid(2, 2, [1, 1, 1, 255]));
        let jar = z.finish(dir.path(), "j.jar");
        assert!(matches!(
            build_table(&[jar], &[], &NoReport),
            Err(CanteraError::ColorTable(_))
        ));
    }

    #[test]
    fn unreadable_inputs_are_color_table_errors() {
        let dir = tempfile::tempdir().unwrap();
        let not_zip = dir.path().join("x.jar");
        std::fs::write(&not_zip, b"definitely not a zip").unwrap();
        assert!(matches!(
            build_table(&[not_zip], &[], &NoReport),
            Err(CanteraError::ColorTable(_))
        ));
        let missing = dir.path().join("missing.jar");
        assert!(matches!(
            build_table(&[missing], &[], &NoReport),
            Err(CanteraError::ColorTable(_))
        ));
        assert!(matches!(
            build_table(&[], &[], &NoReport),
            Err(CanteraError::ColorTable(_))
        ));
    }

    #[test]
    fn denylist_covers_technical_blocks() {
        let denied = parse_palette_txt(DENYLIST);
        for id in [
            "barrier",
            "structure_block",
            "test_instance_block",
            "tnt",
            "sand",
        ] {
            assert!(denied.contains(&format!("minecraft:{id}")), "{id}");
        }
    }

    #[test]
    fn table_roundtrips_through_json() {
        let dir = tempfile::tempdir().unwrap();
        let t = build_table(&[fake_jar(dir.path())], &[], &NoReport).unwrap();
        let json = t.to_json().unwrap();
        assert_eq!(BlockTable::from_json(&json).unwrap(), t);
        assert_eq!(json.lines().filter(|l| l.contains("\"id\"")).count(), 3);
    }
}
