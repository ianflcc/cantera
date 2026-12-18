use super::write_nbt_gz;
use crate::error::{CanteraError, Result};
use crate::grid::BlockGrid;
use fastnbt::{ByteArray, IntArray};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Write;

/// Sponge schematic axes use the unsigned value of an NBT short.
const MAX_AXIS: u32 = u16::MAX as u32;

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Schem<'a> {
    version: i32,
    data_version: i32,
    width: i16,
    height: i16,
    length: i16,
    offset: IntArray,
    palette_max: i32,
    palette: BTreeMap<&'a str, i32>,
    block_data: ByteArray,
    block_entities: &'a [fastnbt::Value],
}

/// LEB128-style varints, as used by `BlockData`.
pub(crate) fn encode_varints(values: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len());
    for &v in values {
        let mut v = v as u32;
        while v >= 0x80 {
            out.push((v & 0x7F) as u8 | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }
    out
}

/// Writes a gzipped Sponge Schematic v2 (`.schem`).
pub fn write_schem(grid: &BlockGrid, data_version: i32, w: impl Write) -> Result<()> {
    write_schem_with_entities(grid, data_version, &[], w)
}

/// Writes `grid` and `block_entities` as a gzipped Sponge Schematic v2.
pub fn write_schem_with_entities(
    grid: &BlockGrid,
    data_version: i32,
    block_entities: &[fastnbt::Value],
    w: impl Write,
) -> Result<()> {
    let size = grid.size;
    if let Some(axis) = [size.x, size.y, size.z].into_iter().find(|&a| a > MAX_AXIS) {
        return Err(CanteraError::TooLarge {
            cells: axis as u64,
            limit: MAX_AXIS as u64,
        });
    }
    let schem = Schem {
        version: 2,
        data_version,
        width: size.x as u16 as i16,
        height: size.y as u16 as i16,
        length: size.z as u16 as i16,
        offset: IntArray::new(vec![0, 0, 0]),
        palette_max: grid.palette.len() as i32,
        palette: grid
            .palette
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i as i32))
            .collect(),
        block_data: ByteArray::new(
            encode_varints(&grid.cells)
                .into_iter()
                .map(|b| b as i8)
                .collect(),
        ),
        block_entities,
    };
    write_nbt_gz(&schem, "Schematic", w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::test_support::{sample_grid, ungzip};
    use serde::Deserialize;
    use std::collections::BTreeMap;

    #[test]
    fn varints() {
        assert_eq!(
            encode_varints(&[0, 127, 128, 300]),
            [0x00, 0x7F, 0x80, 0x01, 0xAC, 0x02]
        );
    }

    #[test]
    fn varints_of_the_largest_index() {
        assert_eq!(encode_varints(&[u16::MAX]), [0xFF, 0xFF, 0x03]);
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Schem {
        version: i32,
        data_version: i32,
        width: i16,
        height: i16,
        length: i16,
        offset: fastnbt::IntArray,
        palette_max: i32,
        palette: BTreeMap<String, i32>,
        block_data: fastnbt::ByteArray,
        block_entities: Vec<fastnbt::Value>,
    }

    fn decode_varints(bytes: &[i8]) -> Vec<u16> {
        let (mut out, mut value, mut shift) = (Vec::new(), 0u32, 0);
        for &b in bytes {
            value |= ((b as u8 & 0x7F) as u32) << shift;
            if b as u8 & 0x80 == 0 {
                out.push(value as u16);
                value = 0;
                shift = 0;
            } else {
                shift += 7;
            }
        }
        out
    }

    #[test]
    fn schem_roundtrip() {
        let grid = sample_grid();
        let mut buf = Vec::new();
        write_schem(&grid, 3700, &mut buf).unwrap();
        let raw = ungzip(&buf);
        // Root compound is named "Schematic".
        assert_eq!(&raw[..3], &[0x0A, 0x00, 0x09]);
        assert_eq!(&raw[3..12], b"Schematic");

        let s: Schem = fastnbt::from_bytes(&raw).unwrap();
        assert_eq!((s.version, s.data_version), (2, 3700));
        assert_eq!((s.width, s.height, s.length), (2, 3, 4));
        assert_eq!(s.offset.into_inner(), vec![0, 0, 0]);
        assert_eq!(s.palette["minecraft:air"], 0);
        assert_eq!(s.palette.len(), grid.palette.len());
        assert_eq!(s.palette_max as usize, grid.palette.len());
        assert!(s.block_entities.is_empty());
        for (i, id) in grid.palette.iter().enumerate() {
            assert_eq!(s.palette[id], i as i32);
        }
        assert_eq!(decode_varints(&s.block_data.into_inner()), grid.cells);
    }

    #[test]
    fn exports_an_axis_at_the_unsigned_short_limit() {
        let grid = BlockGrid {
            size: glam::UVec3::new(MAX_AXIS, 1, 1),
            palette: vec!["minecraft:air".into()],
            cells: vec![0; MAX_AXIS as usize],
        };
        let mut buf = Vec::new();
        write_schem(&grid, 3700, &mut buf).unwrap();
        let s: Schem = fastnbt::from_bytes(&ungzip(&buf)).unwrap();
        assert_eq!(s.width as u16, u16::MAX);
        assert_eq!(s.block_data.into_inner().len(), u16::MAX as usize);
    }

    #[test]
    fn rejects_axes_longer_than_a_short() {
        let grid = BlockGrid {
            size: glam::UVec3::new(MAX_AXIS + 1, 1, 1),
            palette: vec!["minecraft:air".into()],
            cells: vec![0; MAX_AXIS as usize + 1],
        };
        assert!(write_schem(&grid, 3700, Vec::new()).is_err());
    }
}
