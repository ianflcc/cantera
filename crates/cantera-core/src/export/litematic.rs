use super::write_nbt_gz;
use crate::blockstate::{base_id, properties};
use crate::error::Result;
use crate::grid::BlockGrid;
use crate::version::{litematic_version, McVersion};
use fastnbt::LongArray;
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Litematic {
    minecraft_data_version: i32,
    version: i32,
    sub_version: i32,
    metadata: Metadata,
    regions: BTreeMap<String, Region>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Metadata {
    name: String,
    author: String,
    description: String,
    region_count: i32,
    total_blocks: i32,
    total_volume: i32,
    enclosing_size: Xyz,
    time_created: i64,
    time_modified: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Region {
    position: Xyz,
    size: Xyz,
    block_state_palette: Vec<State>,
    block_states: LongArray,
    entities: Vec<i32>,
    tile_entities: Vec<fastnbt::Value>,
    pending_block_ticks: Vec<i32>,
    pending_fluid_ticks: Vec<i32>,
}

#[derive(Serialize)]
struct Xyz {
    x: i32,
    y: i32,
    z: i32,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct State {
    name: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    properties: BTreeMap<String, String>,
}

/// Bits per palette entry: `max(2, ceil(log2(len)))`.
pub(crate) fn bits_for(palette_len: usize) -> u32 {
    let needed = usize::BITS - palette_len.saturating_sub(1).leading_zeros();
    needed.max(2)
}

/// Packs values contiguously, `bits` each; a value may straddle two longs.
pub(crate) fn pack_bits(values: &[u16], bits: u32) -> Vec<i64> {
    let mut out = vec![0i64; (values.len() * bits as usize).div_ceil(64)];
    for (i, &v) in values.iter().enumerate() {
        let start = i as u64 * bits as u64;
        let (lo, hi) = (
            (start >> 6) as usize,
            (((i as u64 + 1) * bits as u64 - 1) >> 6) as usize,
        );
        let off = (start & 63) as u32;
        out[lo] |= ((v as u64) << off) as i64;
        if hi != lo {
            out[hi] |= ((v as u64) >> (64 - off)) as i64;
        }
    }
    out
}

/// Writes a gzipped Litematica file with a single region called `name`.
pub fn write_litematic(grid: &BlockGrid, mc: &McVersion, name: &str, w: impl Write) -> Result<()> {
    write_litematic_with_entities(grid, mc, name, &[], w)
}

/// Writes a gzipped Litematica file with a single region called `name` and
/// preserves `tile_entities`.
pub fn write_litematic_with_entities(
    grid: &BlockGrid,
    mc: &McVersion,
    name: &str,
    tile_entities: &[fastnbt::Value],
    w: impl Write,
) -> Result<()> {
    let size = || Xyz {
        x: grid.size.x as i32,
        y: grid.size.y as i32,
        z: grid.size.z as i32,
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let (version, sub_version) = litematic_version(mc.data_version);
    let region = Region {
        position: Xyz { x: 0, y: 0, z: 0 },
        size: size(),
        block_state_palette: grid
            .palette
            .iter()
            .map(|id| State {
                name: base_id(id).to_string(),
                properties: properties(id),
            })
            .collect(),
        block_states: LongArray::new(pack_bits(&grid.cells, bits_for(grid.palette.len()))),
        entities: Vec::new(),
        tile_entities: tile_entities.to_vec(),
        pending_block_ticks: Vec::new(),
        pending_fluid_ticks: Vec::new(),
    };
    let file = Litematic {
        minecraft_data_version: mc.data_version,
        version,
        sub_version,
        metadata: Metadata {
            name: name.to_string(),
            author: "cantera".into(),
            description: String::new(),
            region_count: 1,
            total_blocks: grid.total_blocks() as i32,
            total_volume: grid.cells.len() as i32,
            enclosing_size: size(),
            time_created: now,
            time_modified: now,
        },
        regions: BTreeMap::from([(name.to_string(), region)]),
    };
    write_nbt_gz(&file, "", w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::test_support::{sample_grid, ungzip};
    use crate::version::{find, litematic_version};
    use serde::Deserialize;
    use std::collections::BTreeMap;

    #[test]
    fn bits_for_palette_sizes() {
        for (len, bits) in [(1, 2), (2, 2), (4, 2), (5, 3), (17, 5), (256, 8), (257, 9)] {
            assert_eq!(bits_for(len), bits, "palette of {len}");
        }
    }

    #[test]
    fn pack_crosses_long() {
        let mut values = vec![0u16; 12];
        values.push(31);
        assert_eq!(
            pack_bits(&values, 5),
            vec![0xF000_0000_0000_0000u64 as i64, 1]
        );
    }

    pub(crate) fn unpack_bits(longs: &[i64], bits: u32, count: usize) -> Vec<u16> {
        (0..count)
            .map(|i| {
                let start = i as u64 * bits as u64;
                let (lo, off) = ((start >> 6) as usize, (start & 63) as u32);
                let mut v = (longs[lo] as u64) >> off;
                if off + bits > 64 {
                    v |= (longs[lo + 1] as u64) << (64 - off);
                }
                (v & ((1u64 << bits) - 1)) as u16
            })
            .collect()
    }

    #[test]
    fn pack_roundtrip() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        for bits in 2..=9u32 {
            for len in 1..200usize {
                let values: Vec<u16> = (0..len)
                    .map(|_| {
                        state ^= state << 13;
                        state ^= state >> 7;
                        state ^= state << 17;
                        (state % (1 << bits)) as u16
                    })
                    .collect();
                let packed = pack_bits(&values, bits);
                assert_eq!(packed.len(), (len * bits as usize).div_ceil(64));
                assert_eq!(
                    unpack_bits(&packed, bits, len),
                    values,
                    "bits {bits} len {len}"
                );
            }
        }
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Lite {
        minecraft_data_version: i32,
        version: i32,
        sub_version: i32,
        metadata: Meta,
        regions: BTreeMap<String, Region>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Meta {
        name: String,
        author: String,
        region_count: i32,
        total_blocks: i32,
        total_volume: i32,
        enclosing_size: Xyz,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Region {
        position: Xyz,
        size: Xyz,
        block_state_palette: Vec<State>,
        block_states: fastnbt::LongArray,
        entities: Vec<fastnbt::Value>,
        tile_entities: Vec<fastnbt::Value>,
    }

    #[derive(Deserialize, Debug, PartialEq)]
    struct Xyz {
        x: i32,
        y: i32,
        z: i32,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct State {
        name: String,
    }

    fn roundtrip(grid: &BlockGrid, version: &str) -> Lite {
        let mc = find(version).unwrap();
        let mut buf = Vec::new();
        write_litematic(grid, mc, "castle", &mut buf).unwrap();
        fastnbt::from_bytes(&ungzip(&buf)).unwrap()
    }

    #[test]
    fn litematic_roundtrip() {
        let grid = sample_grid();
        let l = roundtrip(&grid, "1.21.4");
        let mc = find("1.21.4").unwrap();
        assert_eq!(l.minecraft_data_version, mc.data_version);
        assert_eq!(
            (l.version, l.sub_version),
            litematic_version(mc.data_version)
        );
        assert_eq!(l.metadata.name, "castle");
        assert_eq!(l.metadata.author, "cantera");
        assert_eq!(l.metadata.region_count, 1);
        assert_eq!(l.metadata.total_blocks as u64, grid.total_blocks());
        assert_eq!(l.metadata.total_volume, 24);
        assert_eq!(l.metadata.enclosing_size, Xyz { x: 2, y: 3, z: 4 });

        let region = &l.regions["castle"];
        assert_eq!(region.position, Xyz { x: 0, y: 0, z: 0 });
        assert_eq!(region.size, Xyz { x: 2, y: 3, z: 4 });
        assert_eq!(region.block_state_palette[0].name, "minecraft:air");
        assert_eq!(region.block_state_palette.len(), grid.palette.len());
        assert!(region.entities.is_empty() && region.tile_entities.is_empty());
        let bits = bits_for(grid.palette.len());
        let longs = region.block_states.clone().into_inner();
        assert_eq!(unpack_bits(&longs, bits, 24), grid.cells);
    }

    #[test]
    fn litematic_with_a_large_palette_crosses_longs() {
        let size = glam::UVec3::new(3, 3, 3);
        let palette: Vec<String> = std::iter::once("minecraft:air".to_string())
            .chain((1..20).map(|i| format!("minecraft:block_{i}")))
            .collect();
        let cells: Vec<u16> = (0..27).map(|i| (i * 7 % 20) as u16).collect();
        let grid = BlockGrid {
            size,
            palette,
            cells,
        };
        let l = roundtrip(&grid, "1.20");
        let region = &l.regions["castle"];
        let longs = region.block_states.clone().into_inner();
        assert_eq!(unpack_bits(&longs, 5, 27), grid.cells);
        assert_eq!(l.version, 6);
    }
}
