//! Reads `.schem` (Sponge v2 and v3) and `.litematic` files into a
//! [`BlockGrid`]. Block states stay in the ids (`name[key=value,...]`), so
//! writing the grid back does not lose stairs' orientation or slabs' half.
//! Block entities and entities are not kept.

use crate::blockstate::{is_air, join};
use crate::error::{CanteraError, Result};
use crate::grid::{check_size, BlockGrid};
use fastnbt::{ByteArray, LongArray};
use flate2::read::MultiGzDecoder;
use glam::{IVec3, UVec3};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::Path;

const AIR: &str = "minecraft:air";

pub struct Imported {
    pub grid: BlockGrid,
    /// World data version the file was written for, when it says.
    pub data_version: Option<i32>,
    /// Blocks with extra data (chests, signs...) that were left out.
    pub block_entities: usize,
}

fn bad(msg: impl Into<String>) -> CanteraError {
    CanteraError::Parse {
        format: "schematic".into(),
        msg: msg.into(),
    }
}

/// Reads the file; the format comes from the extension.
pub fn read_file(path: &Path) -> Result<Imported> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if !matches!(ext.as_str(), "schem" | "litematic") {
        return Err(CanteraError::UnsupportedFormat(ext));
    }
    let mut raw = Vec::new();
    MultiGzDecoder::new(std::fs::File::open(path)?)
        .read_to_end(&mut raw)
        .map_err(|_| bad("not a gzipped NBT file"))?;
    if ext == "schem" {
        read_schem(&raw)
    } else {
        read_litematic(&raw)
    }
}

/// Palette builder: source ids in, grid palette indices out. Every air
/// variant becomes index 0.
struct Palette {
    ids: Vec<String>,
    index: HashMap<String, u16>,
}

impl Palette {
    fn new() -> Self {
        Palette {
            ids: vec![AIR.to_string()],
            index: HashMap::new(),
        }
    }

    fn id(&mut self, id: &str) -> Result<u16> {
        if is_air(id) {
            return Ok(0);
        }
        if let Some(&i) = self.index.get(id) {
            return Ok(i);
        }
        let i = u16::try_from(self.ids.len()).map_err(|_| bad("more than 65535 block kinds"))?;
        self.ids.push(id.to_string());
        self.index.insert(id.to_string(), i);
        Ok(i)
    }
}

fn cells_of(size: UVec3) -> usize {
    size.x as usize * size.y as usize * size.z as usize
}

// ---- Sponge --------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SpongeV2 {
    data_version: Option<i32>,
    width: i16,
    height: i16,
    length: i16,
    palette: BTreeMap<String, i32>,
    block_data: ByteArray,
    #[serde(default)]
    block_entities: Vec<fastnbt::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SpongeV3Root {
    schematic: SpongeV3,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SpongeV3 {
    data_version: Option<i32>,
    width: i16,
    height: i16,
    length: i16,
    blocks: V3Blocks,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct V3Blocks {
    palette: BTreeMap<String, i32>,
    data: ByteArray,
    #[serde(default)]
    block_entities: Vec<fastnbt::Value>,
}

struct Sponge {
    data_version: Option<i32>,
    size: UVec3,
    palette: BTreeMap<String, i32>,
    data: ByteArray,
    block_entities: usize,
}

/// Sizes are stored as unsigned shorts.
fn axes(w: i16, h: i16, l: i16) -> UVec3 {
    UVec3::new(w as u16 as u32, h as u16 as u32, l as u16 as u32)
}

fn read_sponge(raw: &[u8]) -> Result<Sponge> {
    if let Ok(root) = fastnbt::from_bytes::<SpongeV3Root>(raw) {
        let s = root.schematic;
        return Ok(Sponge {
            data_version: s.data_version,
            size: axes(s.width, s.height, s.length),
            palette: s.blocks.palette,
            data: s.blocks.data,
            block_entities: s.blocks.block_entities.len(),
        });
    }
    let s: SpongeV2 = fastnbt::from_bytes(raw).map_err(|e| bad(e.to_string()))?;
    Ok(Sponge {
        data_version: s.data_version,
        size: axes(s.width, s.height, s.length),
        palette: s.palette,
        data: s.block_data,
        block_entities: s.block_entities.len(),
    })
}

fn read_schem(raw: &[u8]) -> Result<Imported> {
    let sponge = read_sponge(raw)?;
    check_size(sponge.size)?;
    let by_index: HashMap<i32, &str> = sponge
        .palette
        .iter()
        .map(|(id, &i)| (i, id.as_str()))
        .collect();
    let mut palette = Palette::new();
    let count = cells_of(sponge.size);
    let mut cells = Vec::with_capacity(count);
    let mut mapped: HashMap<u32, u16> = HashMap::new();
    let (mut value, mut shift) = (0u32, 0u32);
    for &b in sponge.data.iter() {
        let b = b as u8;
        if shift > 28 {
            return Err(bad("block data is corrupt"));
        }
        value |= u32::from(b & 0x7f) << shift;
        if b & 0x80 != 0 {
            shift += 7;
            continue;
        }
        let cell = match mapped.get(&value) {
            Some(&c) => c,
            None => {
                let id = by_index
                    .get(&(value as i32))
                    .ok_or_else(|| bad(format!("block data uses unknown palette entry {value}")))?;
                let c = palette.id(id)?;
                mapped.insert(value, c);
                c
            }
        };
        cells.push(cell);
        (value, shift) = (0, 0);
    }
    if cells.len() != count {
        return Err(bad(format!(
            "block data has {} cells, the size says {count}",
            cells.len()
        )));
    }
    Ok(Imported {
        grid: BlockGrid {
            size: sponge.size,
            palette: palette.ids,
            cells,
        },
        data_version: sponge.data_version,
        block_entities: sponge.block_entities,
    })
}

// ---- Litematica ----------------------------------------------------------

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "PascalCase")]
struct Lite {
    minecraft_data_version: Option<i32>,
    regions: BTreeMap<String, Region>,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "PascalCase")]
struct Region {
    position: Xyz,
    size: Xyz,
    block_state_palette: Vec<LiteState>,
    block_states: LongArray,
    #[serde(default)]
    tile_entities: Vec<fastnbt::Value>,
}

#[derive(Deserialize, Clone, Copy)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "lowercase")]
struct Xyz {
    x: i32,
    y: i32,
    z: i32,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "PascalCase")]
struct LiteState {
    name: String,
    #[serde(default)]
    properties: BTreeMap<String, String>,
}

/// Corner with the smallest coordinates and the size of a region
/// (litematica stores a negative size for a region that extends backwards
/// from its position).
fn extent(r: &Region) -> (IVec3, UVec3) {
    let p = IVec3::new(r.position.x, r.position.y, r.position.z);
    let s = IVec3::new(r.size.x, r.size.y, r.size.z);
    let backwards = |v: i32| if v < 0 { v + 1 } else { 0 };
    let min = p + IVec3::new(backwards(s.x), backwards(s.y), backwards(s.z));
    (min, s.abs().as_uvec3())
}

fn read_litematic(raw: &[u8]) -> Result<Imported> {
    let lite: Lite = fastnbt::from_bytes(raw).map_err(|e| bad(e.to_string()))?;
    if lite.regions.is_empty() {
        return Err(bad("the file has no regions"));
    }
    let extents: Vec<(IVec3, UVec3)> = lite.regions.values().map(extent).collect();
    let lo = extents
        .iter()
        .map(|e| e.0)
        .reduce(IVec3::min)
        .expect("not empty");
    let hi = extents
        .iter()
        .map(|(min, size)| *min + size.as_ivec3())
        .reduce(IVec3::max)
        .expect("not empty");
    let size = (hi - lo).as_uvec3();
    check_size(size)?;
    let mut palette = Palette::new();
    let mut cells = vec![0u16; cells_of(size)];
    let mut block_entities = 0;
    for (region, (min, rsize)) in lite.regions.values().zip(&extents) {
        block_entities += region.tile_entities.len();
        let count = cells_of(*rsize);
        if count == 0 {
            continue;
        }
        let ids: Vec<u16> = region
            .block_state_palette
            .iter()
            .map(|s| palette.id(&join(&s.name, &s.properties)))
            .collect::<Result<_>>()?;
        let bits = u64::from((usize::BITS - ids.len().saturating_sub(1).leading_zeros()).max(2));
        let mask = (1u64 << bits) - 1;
        let longs: Vec<u64> = region.block_states.iter().map(|&l| l as u64).collect();
        if (count as u64 * bits).div_ceil(64) > longs.len() as u64 {
            return Err(bad("block states are shorter than the region"));
        }
        let origin = (*min - lo).as_uvec3();
        let (w, l) = (rsize.x as usize, rsize.z as usize);
        for i in 0..count {
            let start = i as u64 * bits;
            let (word, off) = ((start / 64) as usize, start % 64);
            let mut v = longs[word] >> off;
            if off + bits > 64 {
                v |= longs[word + 1] << (64 - off);
            }
            let cell = *ids
                .get((v & mask) as usize)
                .ok_or_else(|| bad("block states point past the palette"))?;
            let at =
                UVec3::new((i % w) as u32, (i / (w * l)) as u32, ((i / w) % l) as u32) + origin;
            cells[at.x as usize
                + at.z as usize * size.x as usize
                + at.y as usize * (size.x * size.z) as usize] = cell;
        }
    }
    Ok(Imported {
        grid: BlockGrid {
            size,
            palette: palette.ids,
            cells,
        },
        data_version: lite.minecraft_data_version,
        block_entities,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::test_support::ungzip;
    use crate::export::{write_file, write_litematic, write_schem};
    use crate::version;

    fn grid() -> BlockGrid {
        BlockGrid {
            size: UVec3::new(3, 2, 4),
            palette: vec![
                AIR.into(),
                "minecraft:stone".into(),
                "minecraft:oak_stairs[facing=east,half=bottom]".into(),
                "minecraft:oak_slab[type=top,waterlogged=false]".into(),
            ],
            cells: (0..24).map(|i| (i % 4) as u16).collect(),
        }
    }

    fn save(name: &str, grid: &BlockGrid) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        write_file(grid, version::find("1.21.11").unwrap(), &path).unwrap();
        (dir, path)
    }

    #[test]
    fn schem_roundtrip_keeps_block_states() {
        let (_dir, path) = save("a.schem", &grid());
        let got = read_file(&path).unwrap();
        assert_eq!(got.grid, grid());
        assert_eq!(got.data_version, Some(4671));
        assert_eq!(got.block_entities, 0);
    }

    #[test]
    fn import_reads_multi_member_gzip() {
        use flate2::{write::GzEncoder, Compression};
        use std::io::Write;
        let mut buf = Vec::new();
        write_schem(&grid(), 4671, &mut buf).unwrap();
        let raw = ungzip(&buf);
        // Parallel writers emit one gzip member per block of data.
        let mut multi = Vec::new();
        for half in raw.chunks(raw.len().div_ceil(2)) {
            let mut gz = GzEncoder::new(Vec::new(), Compression::default());
            gz.write_all(half).unwrap();
            multi.extend(gz.finish().unwrap());
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("multi.schem");
        std::fs::write(&path, multi).unwrap();
        assert_eq!(read_file(&path).unwrap().grid, grid());
    }

    #[test]
    fn litematic_roundtrip_keeps_block_states() {
        let (_dir, path) = save("a.litematic", &grid());
        let got = read_file(&path).unwrap();
        assert_eq!(got.grid, grid());
        assert_eq!(got.data_version, Some(4671));
    }

    #[test]
    fn air_variants_collapse_into_index_zero() {
        let g = BlockGrid {
            size: UVec3::new(2, 1, 1),
            palette: vec![AIR.into(), "minecraft:cave_air".into()],
            cells: vec![1, 0],
        };
        let mut buf = Vec::new();
        write_schem(&g, 4671, &mut buf).unwrap();
        let got = read_schem(&ungzip(&buf)).unwrap();
        assert_eq!(got.grid.palette, [AIR]);
        assert_eq!(got.grid.cells, [0, 0]);
    }

    #[test]
    fn litematic_palette_larger_than_four_bits_roundtrips() {
        let n = 40usize;
        let g = BlockGrid {
            size: UVec3::new(n as u32, 1, 1),
            palette: std::iter::once(AIR.to_string())
                .chain((1..n).map(|i| format!("minecraft:block_{i}")))
                .collect(),
            cells: (0..n as u16).collect(),
        };
        let mut buf = Vec::new();
        write_litematic(&g, version::latest(), "x", &mut buf).unwrap();
        assert_eq!(read_litematic(&ungzip(&buf)).unwrap().grid, g);
    }

    fn one_block_region(position: Xyz, size: Xyz, id: &str) -> Region {
        let count = (size.x * size.y * size.z).unsigned_abs() as usize;
        Region {
            position,
            size,
            block_state_palette: vec![
                LiteState {
                    name: AIR.into(),
                    properties: BTreeMap::new(),
                },
                LiteState {
                    name: id.into(),
                    properties: BTreeMap::new(),
                },
            ],
            // 2 bits per cell, all of them palette entry 1.
            block_states: LongArray::new(crate::export::pack_bits(&vec![1; count], 2)),
            tile_entities: vec![],
        }
    }

    #[test]
    fn litematic_regions_are_placed_by_position_and_negative_sizes_extend_backwards() {
        let xyz = |x, y, z| Xyz { x, y, z };
        let lite = Lite {
            minecraft_data_version: Some(4671),
            regions: BTreeMap::from([
                (
                    "a".to_string(),
                    one_block_region(xyz(10, 0, 0), xyz(1, 1, 1), "minecraft:stone"),
                ),
                // Two cells wide, extending west from x = 13: covers x 12 and 13.
                (
                    "b".to_string(),
                    one_block_region(xyz(13, 0, 0), xyz(-2, 1, 1), "minecraft:dirt"),
                ),
            ]),
        };
        let raw = fastnbt::to_bytes(&lite).unwrap();
        let got = read_litematic(&raw).unwrap().grid;
        // x from 10 to 13: stone at 0, nothing at 1 and 2... dirt at 2 and 3.
        assert_eq!(got.size, UVec3::new(4, 1, 1));
        let names: Vec<&str> = got
            .cells
            .iter()
            .map(|&c| got.palette[c as usize].as_str())
            .collect();
        assert_eq!(
            names,
            ["minecraft:stone", AIR, "minecraft:dirt", "minecraft:dirt"]
        );
    }

    #[test]
    fn garbage_is_a_parse_error_not_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.schem");
        std::fs::write(&path, b"nope").unwrap();
        assert!(matches!(read_file(&path), Err(CanteraError::Parse { .. })));
        let other = dir.path().join("x.nbt");
        std::fs::write(&other, b"nope").unwrap();
        assert!(matches!(
            read_file(&other),
            Err(CanteraError::UnsupportedFormat(_))
        ));
    }

    #[test]
    fn data_that_disagrees_with_the_size_is_rejected() {
        let mut buf = Vec::new();
        write_schem(&grid(), 4671, &mut buf).unwrap();
        let mut raw = ungzip(&buf);
        // Height is a short right after its name: make it 9 instead of 2.
        let pos = raw.windows(6).position(|w| w == b"Height").unwrap() + 6;
        raw[pos + 1] = 9;
        assert!(read_schem(&raw).is_err());
    }
}
