//! Reads Minecraft client jars and resource packs: which texture each face
//! of a full-cube block uses. Shared by `colors build` and the texture
//! library, so the preview shows what the colors were computed from.

use crate::error::{CanteraError, Result};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

pub(crate) const BLOCKSTATES: &str = "assets/minecraft/blockstates/";
/// Longest model parent / texture alias chain we follow.
const MAX_CHAIN: usize = 16;

pub(crate) fn err(msg: impl ToString) -> CanteraError {
    CanteraError::ColorTable(msg.to_string())
}

pub(crate) fn open_zip(path: &Path) -> Result<ZipArchive<File>> {
    let file = File::open(path).map_err(|e| err(format!("{}: {e}", path.display())))?;
    ZipArchive::new(file).map_err(|e| err(format!("{}: not a readable zip ({e})", path.display())))
}

/// Archives in priority order: the first one that has a file wins.
pub(crate) struct Layers(pub(crate) Vec<ZipArchive<File>>);

impl Layers {
    pub(crate) fn read(&mut self, path: &str) -> Option<Vec<u8>> {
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

    pub(crate) fn json(&mut self, path: &str) -> Option<Value> {
        serde_json::from_slice(&self.read(path)?).ok()
    }

    /// Every block that has a blockstate file in any layer.
    pub(crate) fn block_names(&self) -> BTreeSet<String> {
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
    /// Every face shows this texture variable (plants, thin blocks).
    Single(&'static str),
    /// A model whose first element is a full cube: the texture of each face
    /// sits in the variables `__f0`..`__f5` (see [`resolve_model`]).
    Elements,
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

/// Like [`cube_kind`], plus the models of blocks that are not cubes but
/// have a texture worth showing in the preview.
fn preview_kind(parent: &str) -> Option<Cube> {
    cube_kind(parent).or(match parent {
        "block/slab" | "block/slab_top" | "block/stairs" | "block/inner_stairs"
        | "block/outer_stairs" => Some(Cube::BottomTop),
        "block/cross" | "block/tinted_cross" => Some(Cube::Single("cross")),
        "block/carpet" => Some(Cube::Single("wool")),
        "block/fence_post" => Some(Cube::Single("texture")),
        "block/template_wall_post" => Some(Cube::Single("wall")),
        "block/template_glass_pane_post" => Some(Cube::Single("pane")),
        "block/template_torch" => Some(Cube::Single("torch")),
        _ => None,
    })
}

/// Texture variable of each face, in the order +X, -X, +Y, -Y, +Z, -Z
/// (east, west, up, down, south, north).
fn faces(cube: Cube) -> [&'static str; 6] {
    match cube {
        Cube::Single(variable) => [variable; 6],
        Cube::Elements => ["__f0", "__f1", "__f2", "__f3", "__f4", "__f5"],
        Cube::All => ["all"; 6],
        Cube::Column => ["side", "side", "end", "end", "side", "side"],
        Cube::BottomTop => ["side", "side", "top", "bottom", "side", "side"],
        Cube::Full => ["east", "west", "up", "down", "south", "north"],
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

/// When the first element of `model` is a full cube, stores the texture
/// reference of each face (+X, -X, +Y, -Y, +Z, -Z) under `__f0`..`__f5`
/// (unless a child model already set it) and returns `true`.
fn full_cube_faces(model: &Value, textures: &mut HashMap<String, String>) -> bool {
    let Some(element) = model
        .get("elements")
        .and_then(Value::as_array)
        .and_then(|e| e.first())
    else {
        return false;
    };
    let corner = |key: &str| -> Option<Vec<f64>> {
        element
            .get(key)?
            .as_array()?
            .iter()
            .map(Value::as_f64)
            .collect()
    };
    if corner("from") != Some(vec![0.0; 3]) || corner("to") != Some(vec![16.0; 3]) {
        return false;
    }
    let sides = ["east", "west", "up", "down", "south", "north"];
    let faces = element.get("faces");
    let found: Vec<Option<&str>> = sides
        .iter()
        .map(|side| faces?.get(side)?.get("texture")?.as_str())
        .collect();
    if found.iter().any(Option::is_none) {
        return false;
    }
    for (i, texture) in found.into_iter().flatten().enumerate() {
        textures
            .entry(format!("__f{i}"))
            .or_insert_with(|| texture.to_string());
    }
    true
}

/// The model of any state, for the preview: the default one when there
/// is, else the first variant or the first part of a multipart state.
fn preview_model(json: &Value) -> Option<String> {
    if let Some(model) = blockstate_model(json) {
        return Some(model);
    }
    let entry = match json.get("variants").and_then(Value::as_object) {
        Some(variants) => variants.get("").or_else(|| variants.values().next())?,
        None => json.get("multipart")?.as_array()?.first()?.get("apply")?,
    };
    let first = match entry {
        Value::Array(list) => list.first()?,
        single => single,
    };
    Some(first.get("model")?.as_str()?.to_string())
}

/// Follows the `parent` chain to a known cube model, collecting texture
/// variables (a child overrides its parent).
fn resolve_model(
    layers: &mut Layers,
    model: &str,
    kind: fn(&str) -> Option<Cube>,
    elements: bool,
) -> Option<(Cube, HashMap<String, String>)> {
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
        if elements && full_cube_faces(&json, &mut textures) {
            return Some((Cube::Elements, textures));
        }
        let parent = strip_minecraft(json.get("parent")?.as_str()?);
        if let Some(cube) = kind(parent) {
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

/// Texture paths of a block's six faces in the order +X, -X, +Y, -Y, +Z, -Z,
/// for the default state. `None` for blocks that are not plain cubes.
pub(crate) fn face_textures(layers: &mut Layers, block: &str) -> Option<[String; 6]> {
    let name = strip_minecraft(block);
    let state = layers.json(&format!("{BLOCKSTATES}{name}.json"))?;
    let model = blockstate_model(&state)?;
    face_paths(layers, &model, cube_kind, false)
}

/// Like [`face_textures`], but also for slabs, stairs, plants, carpets,
/// fences and the like (whichever state comes first), so the preview can
/// show something closer to the game. Never used for colors.
pub(crate) fn preview_face_textures(layers: &mut Layers, block: &str) -> Option<[String; 6]> {
    let name = strip_minecraft(block);
    let state = layers.json(&format!("{BLOCKSTATES}{name}.json"))?;
    let model = preview_model(&state)?;
    face_paths(layers, &model, preview_kind, true)
}

fn face_paths(
    layers: &mut Layers,
    model: &str,
    kind: fn(&str) -> Option<Cube>,
    elements: bool,
) -> Option<[String; 6]> {
    let (cube, textures) = resolve_model(layers, model, kind, elements)?;
    let mut out: [String; 6] = Default::default();
    for (slot, face) in out.iter_mut().zip(faces(cube)) {
        *slot = texture_path(&resolve_texture(&textures, face)?);
    }
    Some(out)
}

pub(crate) fn read_version(
    zip: &mut ZipArchive<File>,
) -> std::result::Result<(String, i64), String> {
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

/// Fake jars and resource packs for tests; nothing from Mojang.
#[cfg(test)]
pub(crate) mod test_jar {
    use std::io::{Cursor, Write};
    use std::path::{Path, PathBuf};
    use zip::write::SimpleFileOptions;

    pub(crate) fn png(w: u32, h: u32, px: &[[u8; 4]]) -> Vec<u8> {
        let mut img = image::RgbaImage::new(w, h);
        for (i, p) in px.iter().enumerate() {
            img.put_pixel(i as u32 % w, i as u32 / w, image::Rgba(*p));
        }
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    pub(crate) fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        png(w, h, &vec![rgba; (w * h) as usize])
    }

    /// Builds a zip in a temp dir; a "jar" is just a zip with game-shaped paths.
    pub(crate) struct Zip(zip::ZipWriter<Cursor<Vec<u8>>>);

    impl Zip {
        pub(crate) fn new() -> Self {
            Zip(zip::ZipWriter::new(Cursor::new(Vec::new())))
        }

        pub(crate) fn file(&mut self, path: &str, bytes: &[u8]) {
            self.0
                .start_file(path, SimpleFileOptions::default())
                .unwrap();
            self.0.write_all(bytes).unwrap();
        }

        pub(crate) fn blockstate(&mut self, name: &str, json: &str) {
            self.file(
                &format!("assets/minecraft/blockstates/{name}.json"),
                json.as_bytes(),
            );
        }

        pub(crate) fn version(&mut self, id: &str, world: i64) {
            let json = format!(r#"{{"id":"{id}","world_version":{world}}}"#);
            self.file("version.json", json.as_bytes());
        }

        pub(crate) fn cube_all(&mut self, name: &str, texture: Vec<u8>) {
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

        pub(crate) fn cube_bottom_top(
            &mut self,
            name: &str,
            top: Vec<u8>,
            bottom: Vec<u8>,
            side: Vec<u8>,
        ) {
            self.file(
                &format!("assets/minecraft/blockstates/{name}.json"),
                format!(r#"{{"variants":{{"":{{"model":"minecraft:block/{name}"}}}}}}"#).as_bytes(),
            );
            self.file(
                &format!("assets/minecraft/models/block/{name}.json"),
                format!(
                    r#"{{"parent":"minecraft:block/cube_bottom_top","textures":{{"top":"minecraft:block/{name}_top","bottom":"minecraft:block/{name}_bottom","side":"minecraft:block/{name}_side"}}}}"#
                )
                .as_bytes(),
            );
            for (suffix, png) in [("top", top), ("bottom", bottom), ("side", side)] {
                self.file(
                    &format!("assets/minecraft/textures/block/{name}_{suffix}.png"),
                    &png,
                );
            }
        }

        pub(crate) fn oak_log(&mut self) {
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

        pub(crate) fn finish(self, dir: &Path, name: &str) -> PathBuf {
            let path = dir.join(name);
            std::fs::write(&path, self.0.finish().unwrap().into_inner()).unwrap();
            path
        }
    }

    /// The jar described in the plan (Task 15 step 2).
    pub(crate) fn fake_jar(dir: &Path) -> PathBuf {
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
}
