//! `colors build`: derive the block color table from Minecraft client jars
//! (plus optional resource packs layered on top, as the game does).

use crate::assets::{err, face_textures, open_zip, read_version, Layers};
use crate::blocks::{parse_palette_txt, BlockColor, BlockTable};
use crate::color::{linear_to_srgb8, srgb8_to_linear};
use crate::error::Result;
use crate::report::{Report, Stage};
use glam::Vec3;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

const DENYLIST: &str = include_str!("../../../data/denylist.txt");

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
    let mut sum = Vec3::ZERO;
    for path in face_textures(layers, name)? {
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
        let mut zip = open_zip(jar)?;
        let (id, world_version) =
            read_version(&mut zip).map_err(|m| err(format!("{}: {m}", jar.display())))?;
        let mut archives = Vec::new();
        for pack in resource_packs.iter().rev() {
            archives.push(open_zip(pack)?);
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
    use crate::assets::test_jar::*;
    use crate::color::{linear_to_srgb8, srgb8_to_linear};
    use crate::error::CanteraError;
    use crate::report::NoReport;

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
