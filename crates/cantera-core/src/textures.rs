//! Game textures for previews, read at run time from the user's own client
//! jars and resource packs (nothing from Mojang ships with cantera).

use crate::assets::{err, face_textures, open_zip, preview_face_textures, read_version, Layers};
use crate::error::Result;
use crate::mesh::Texture;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// One face texture; `key` is its path inside the archives (a dedup key).
#[derive(Debug, PartialEq)]
pub struct FaceTexture {
    pub key: String,
    /// First animation frame, sRGB.
    pub image: Texture,
}

/// The six faces of a block in the order +X, -X, +Y, -Y, +Z, -Z.
#[derive(Debug, Clone)]
pub struct BlockFaces {
    pub faces: [Arc<FaceTexture>; 6],
}

pub struct TextureLibrary {
    layers: Layers,
    cache: HashMap<String, Option<Arc<FaceTexture>>>,
}

/// Decodes a PNG and keeps its first frame (animations are vertical strips).
fn first_frame(png: &[u8]) -> Option<Texture> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let (width, height) = img.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let rows = height.min(width);
    let rgba = (0..rows)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| img.get_pixel(x, y).0)
        .collect();
    Some(Texture {
        width,
        height: rows,
        rgba,
    })
}

/// `(id, world_version)` from a client jar's `version.json`.
pub fn jar_version(jar: &Path) -> Result<(String, i64)> {
    let mut zip = open_zip(jar)?;
    read_version(&mut zip).map_err(|m| err(format!("{}: {m}", jar.display())))
}

impl TextureLibrary {
    /// Packs win over jars (a later pack over an earlier one); among jars the
    /// newest `world_version` wins, as in `colors build`.
    pub fn open(jars: &[PathBuf], packs: &[PathBuf]) -> Result<Self> {
        if jars.is_empty() {
            return Err(err("at least one client jar is required"));
        }
        let mut versioned = Vec::new();
        for jar in jars {
            let mut zip = open_zip(jar)?;
            let (_, world) =
                read_version(&mut zip).map_err(|m| err(format!("{}: {m}", jar.display())))?;
            versioned.push((world, zip));
        }
        versioned.sort_by_key(|(world, _)| std::cmp::Reverse(*world));
        let mut archives = Vec::new();
        for pack in packs.iter().rev() {
            archives.push(open_zip(pack)?);
        }
        archives.extend(versioned.into_iter().map(|(_, zip)| zip));
        Ok(TextureLibrary {
            layers: Layers(archives),
            cache: HashMap::new(),
        })
    }

    /// `None` when the block is unknown, not a plain cube, or a texture is
    /// missing or unreadable.
    pub fn faces(&mut self, block_id: &str) -> Option<BlockFaces> {
        let paths = face_textures(&mut self.layers, block_id)?;
        self.load(paths)
    }

    /// Like [`TextureLibrary::faces`], but also for blocks that are not
    /// cubes (slabs, stairs, plants, carpets, fences...): the textures of
    /// their first state, for drawing them in a preview.
    pub fn preview_faces(&mut self, block_id: &str) -> Option<BlockFaces> {
        let paths = preview_face_textures(&mut self.layers, block_id)?;
        self.load(paths)
    }

    fn load(&mut self, paths: [String; 6]) -> Option<BlockFaces> {
        let mut faces = Vec::with_capacity(6);
        for path in paths {
            let texture = match self.cache.get(&path) {
                Some(cached) => cached.clone(),
                None => {
                    let loaded =
                        self.layers
                            .read(&path)
                            .and_then(|b| first_frame(&b))
                            .map(|image| {
                                Arc::new(FaceTexture {
                                    key: path.clone(),
                                    image,
                                })
                            });
                    self.cache.insert(path, loaded.clone());
                    loaded
                }
            }?;
            faces.push(texture);
        }
        Some(BlockFaces {
            faces: faces.try_into().ok()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::test_jar::*;
    use crate::color::{linear_to_srgb8, srgb8_to_linear};
    use crate::colorgen::build_table;
    use crate::error::CanteraError;
    use crate::report::NoReport;
    use glam::Vec3;

    fn pixel(f: &FaceTexture) -> [u8; 4] {
        f.image.rgba[0]
    }

    #[test]
    fn cube_all_has_six_equal_faces() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = TextureLibrary::open(&[fake_jar(dir.path())], &[]).unwrap();
        let f = lib.faces("minecraft:stone").unwrap();
        for face in &f.faces {
            assert!(Arc::ptr_eq(face, &f.faces[0]));
        }
        assert_eq!(pixel(&f.faces[0]), [100, 100, 100, 255]);
        assert_eq!(f.faces[0].key, "assets/minecraft/textures/block/stone.png");
        assert!(lib.faces("stone").is_some());
    }

    #[test]
    fn column_puts_ends_on_y() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = TextureLibrary::open(&[fake_jar(dir.path())], &[]).unwrap();
        let f = lib.faces("minecraft:oak_log").unwrap();
        let colors: Vec<_> = f.faces.iter().map(|t| pixel(t)).collect();
        let (end, side) = ([200, 0, 0, 255], [0, 0, 200, 255]);
        assert_eq!(colors, [side, side, end, end, side, side]);
    }

    #[test]
    fn bottom_top_faces() {
        let dir = tempfile::tempdir().unwrap();
        let mut z = Zip::new();
        z.version("1.21.4", 4189);
        z.cube_bottom_top(
            "sandstone",
            solid(2, 2, [1, 1, 1, 255]),
            solid(2, 2, [2, 2, 2, 255]),
            solid(2, 2, [3, 3, 3, 255]),
        );
        let jar = z.finish(dir.path(), "j.jar");
        let mut lib = TextureLibrary::open(&[jar], &[]).unwrap();
        let f = lib.faces("sandstone").unwrap();
        let colors: Vec<_> = f.faces.iter().map(|t| pixel(t)[0]).collect();
        assert_eq!(colors, [3, 3, 1, 2, 3, 3]);
    }

    #[test]
    fn animated_texture_uses_first_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = TextureLibrary::open(&[fake_jar(dir.path())], &[]).unwrap();
        let f = lib.faces("lava_like").unwrap();
        let img = &f.faces[0].image;
        assert_eq!((img.width, img.height), (2, 2));
        assert!(img.rgba.iter().all(|p| *p == [10, 10, 10, 255]));
    }

    #[test]
    fn resource_pack_overrides_jar() {
        let dir = tempfile::tempdir().unwrap();
        let jar = fake_jar(dir.path());
        let mut pack = Zip::new();
        pack.file(
            "assets/minecraft/textures/block/stone.png",
            &solid(2, 2, [0, 255, 0, 255]),
        );
        let pack = pack.finish(dir.path(), "pack.zip");
        let mut lib = TextureLibrary::open(&[jar], &[pack]).unwrap();
        assert_eq!(
            pixel(&lib.faces("stone").unwrap().faces[0]),
            [0, 255, 0, 255]
        );
    }

    #[test]
    fn newest_jar_wins() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Zip::new();
        a.version("1.20", 3000);
        a.cube_all("stone", solid(2, 2, [1, 1, 1, 255]));
        let a = a.finish(dir.path(), "a.jar");
        let mut b = Zip::new();
        b.version("1.21", 4000);
        b.cube_all("stone", solid(2, 2, [2, 2, 2, 255]));
        let b = b.finish(dir.path(), "b.jar");
        for jars in [[a.clone(), b.clone()], [b, a]] {
            let mut lib = TextureLibrary::open(&jars, &[]).unwrap();
            assert_eq!(pixel(&lib.faces("stone").unwrap().faces[0]), [2, 2, 2, 255]);
        }
    }

    /// A jar with a slab (first state is `type=bottom`), a plant and a fence.
    fn shapes_jar(dir: &Path) -> PathBuf {
        let mut z = Zip::new();
        z.version("1.21.4", 4189);
        z.cube_all("oak_planks", solid(2, 2, [160, 130, 80, 255]));
        z.file(
            "assets/minecraft/blockstates/oak_slab.json",
            br#"{"variants":{"type=bottom":{"model":"minecraft:block/oak_slab"},
                "type=double":{"model":"minecraft:block/oak_planks"}}}"#,
        );
        z.file(
            "assets/minecraft/models/block/oak_slab.json",
            br#"{"parent":"minecraft:block/slab","textures":{"bottom":"minecraft:block/oak_planks",
                "top":"minecraft:block/oak_planks","side":"minecraft:block/oak_planks"}}"#,
        );
        z.file(
            "assets/minecraft/blockstates/short_grass.json",
            br#"{"variants":{"":{"model":"minecraft:block/short_grass"}}}"#,
        );
        z.file(
            "assets/minecraft/models/block/short_grass.json",
            br#"{"parent":"minecraft:block/tinted_cross","textures":{"cross":"minecraft:block/short_grass"}}"#,
        );
        z.file(
            "assets/minecraft/textures/block/short_grass.png",
            &solid(2, 2, [90, 90, 90, 255]),
        );
        z.file(
            "assets/minecraft/blockstates/oak_fence.json",
            br#"{"multipart":[{"apply":{"model":"minecraft:block/oak_fence_post"}},
                {"when":{"north":"true"},"apply":{"model":"minecraft:block/oak_fence_side"}}]}"#,
        );
        z.file(
            "assets/minecraft/models/block/oak_fence_post.json",
            br#"{"parent":"minecraft:block/fence_post","textures":{"texture":"minecraft:block/oak_planks"}}"#,
        );
        z.finish(dir, "shapes.jar")
    }

    #[test]
    fn preview_reads_cubes_written_as_elements() {
        // Like the grass block: `block/block` plus one full-cube element.
        let dir = tempfile::tempdir().unwrap();
        let mut z = Zip::new();
        z.version("1.21.4", 4189);
        z.file(
            "assets/minecraft/blockstates/grassy.json",
            br#"{"variants":{"snowy=false":[{"model":"minecraft:block/grassy"},
                {"model":"minecraft:block/grassy","y":90}]}}"#,
        );
        z.file(
            "assets/minecraft/models/block/grassy.json",
            br##"{"parent":"block/block","textures":{"bottom":"block/dirt","top":"block/grassy_top",
                "side":"block/grassy_side"},
                "elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{
                  "down":{"texture":"#bottom"},"up":{"texture":"#top"},
                  "north":{"texture":"#side"},"south":{"texture":"#side"},
                  "west":{"texture":"#side"},"east":{"texture":"#side"}}}]}"##,
        );
        for (name, c) in [("dirt", 1u8), ("grassy_top", 2), ("grassy_side", 3)] {
            z.file(
                &format!("assets/minecraft/textures/block/{name}.png"),
                &solid(2, 2, [c, c, c, 255]),
            );
        }
        let jar = z.finish(dir.path(), "grassy.jar");
        let mut lib = TextureLibrary::open(&[jar], &[]).unwrap();
        assert!(
            lib.faces("minecraft:grassy").is_none(),
            "not a cube model for colors"
        );
        let f = lib.preview_faces("minecraft:grassy").unwrap();
        let tones: Vec<u8> = f.faces.iter().map(|f| pixel(f)[0]).collect();
        // +X, -X, +Y (top), -Y (bottom), +Z, -Z.
        assert_eq!(tones, [3, 3, 2, 1, 3, 3]);
    }

    #[test]
    fn a_partial_element_is_not_taken_for_a_cube() {
        let dir = tempfile::tempdir().unwrap();
        let mut z = Zip::new();
        z.version("1.21.4", 4189);
        z.file(
            "assets/minecraft/blockstates/half.json",
            br#"{"variants":{"":{"model":"minecraft:block/half"}}}"#,
        );
        z.file(
            "assets/minecraft/models/block/half.json",
            br##"{"parent":"block/block","textures":{"t":"block/half"},
                "elements":[{"from":[0,0,0],"to":[16,8,16],"faces":{
                  "down":{"texture":"#t"},"up":{"texture":"#t"},"north":{"texture":"#t"},
                  "south":{"texture":"#t"},"west":{"texture":"#t"},"east":{"texture":"#t"}}}]}"##,
        );
        let jar = z.finish(dir.path(), "half.jar");
        let mut lib = TextureLibrary::open(&[jar], &[]).unwrap();
        assert!(lib.preview_faces("minecraft:half").is_none());
    }

    #[test]
    fn preview_faces_cover_shapes_the_color_table_skips() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = TextureLibrary::open(&[shapes_jar(dir.path())], &[]).unwrap();
        for id in [
            "minecraft:oak_slab",
            "minecraft:short_grass",
            "minecraft:oak_fence",
        ] {
            assert!(lib.faces(id).is_none(), "{id} is not a plain cube");
            assert!(lib.preview_faces(id).is_some(), "{id} has a preview");
        }
        let grass = lib.preview_faces("minecraft:short_grass").unwrap();
        assert!(grass.faces.iter().all(|f| pixel(f) == [90, 90, 90, 255]));
        // Plain cubes resolve the same either way.
        assert_eq!(
            lib.faces("minecraft:oak_planks").unwrap().faces[0].key,
            lib.preview_faces("minecraft:oak_planks").unwrap().faces[0].key
        );
        assert!(lib.preview_faces("minecraft:nope").is_none());
    }

    #[test]
    fn unknown_block_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = TextureLibrary::open(&[fake_jar(dir.path())], &[]).unwrap();
        assert!(lib.faces("minecraft:nope").is_none());
        assert!(lib.faces("oak_stairs").is_none());
    }

    #[test]
    fn mean_of_faces_equals_colors_build() {
        let dir = tempfile::tempdir().unwrap();
        let jar = fake_jar(dir.path());
        let table = build_table(std::slice::from_ref(&jar), &[], &NoReport).unwrap();
        let mut lib = TextureLibrary::open(&[jar], &[]).unwrap();
        for block in &table.blocks {
            let f = lib.faces(&block.id).unwrap();
            let mut sum = Vec3::ZERO;
            for face in &f.faces {
                let img = &face.image;
                let mut s = Vec3::ZERO;
                for p in &img.rgba {
                    s += Vec3::new(
                        srgb8_to_linear(p[0]),
                        srgb8_to_linear(p[1]),
                        srgb8_to_linear(p[2]),
                    );
                }
                sum += s / img.rgba.len() as f32;
            }
            let mean = sum / 6.0;
            let rgb = [
                linear_to_srgb8(mean.x),
                linear_to_srgb8(mean.y),
                linear_to_srgb8(mean.z),
            ];
            assert_eq!(rgb, block.rgb, "{}", block.id);
        }
    }

    #[test]
    fn jar_version_reads_version_json() {
        let dir = tempfile::tempdir().unwrap();
        let jar = fake_jar(dir.path());
        assert_eq!(jar_version(&jar).unwrap(), ("1.21.4".to_string(), 4189));
        assert!(jar_version(&dir.path().join("missing.jar")).is_err());
    }

    #[test]
    fn no_jars_is_an_error() {
        assert!(matches!(
            TextureLibrary::open(&[], &[]),
            Err(CanteraError::ColorTable(_))
        ));
    }
}
