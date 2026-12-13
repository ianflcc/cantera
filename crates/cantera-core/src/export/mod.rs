mod litematic;
mod schem;

use crate::error::{CanteraError, Result};
use crate::grid::BlockGrid;
use crate::version::McVersion;
use flate2::{write::GzEncoder, Compression};
use std::io::Write;
use std::path::Path;

#[cfg(test)]
pub(crate) use litematic::pack_bits;
pub use litematic::{write_litematic, write_litematic_with_entities};
pub use schem::{write_schem, write_schem_with_entities};

/// Serialization failures are not I/O errors, but the only sink is a writer.
fn nbt_err(e: fastnbt::error::Error) -> CanteraError {
    CanteraError::Io(std::io::Error::other(e))
}

/// Serializes `value` as NBT (root tag named `root`) and gzips it into `w`.
fn write_nbt_gz<T: serde::Serialize>(value: &T, root: &str, w: impl Write) -> Result<()> {
    let bytes = fastnbt::to_bytes_with_opts(value, fastnbt::SerOpts::new().root_name(root))
        .map_err(nbt_err)?;
    let mut gz = GzEncoder::new(w, Compression::default());
    gz.write_all(&bytes)?;
    gz.finish()?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Schem,
    Litematic,
}

impl OutputFormat {
    /// Picks the format from the output file extension.
    pub fn from_path(p: &Path) -> Result<Self> {
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        match ext.as_str() {
            "schem" => Ok(OutputFormat::Schem),
            "litematic" => Ok(OutputFormat::Litematic),
            _ => Err(CanteraError::UnsupportedFormat(ext)),
        }
    }
}

/// Writes `grid` to `path` in the format its extension names. The file is
/// built in memory first, so a failure never leaves a truncated file.
pub fn write_file(grid: &BlockGrid, mc: &McVersion, path: &Path) -> Result<()> {
    write_file_with_entities(grid, mc, path, &[])
}

/// Writes `grid` and `block_entities` to `path` in the format its extension names.
pub fn write_file_with_entities(
    grid: &BlockGrid,
    mc: &McVersion,
    path: &Path,
    block_entities: &[fastnbt::Value],
) -> Result<()> {
    let format = OutputFormat::from_path(path)?;
    let mut bytes = Vec::new();
    match format {
        OutputFormat::Schem => {
            write_schem_with_entities(grid, mc.data_version, block_entities, &mut bytes)?
        }
        OutputFormat::Litematic => {
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("cantera");
            write_litematic_with_entities(grid, mc, name, block_entities, &mut bytes)?
        }
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod test_support {
    use crate::grid::BlockGrid;
    use glam::UVec3;
    use std::io::Read;

    /// 2×3×4 grid with air and two blocks.
    pub fn sample_grid() -> BlockGrid {
        BlockGrid {
            size: UVec3::new(2, 3, 4),
            palette: vec![
                "minecraft:air".into(),
                "minecraft:stone".into(),
                "minecraft:oak_planks".into(),
            ],
            cells: (0..24).map(|i| (i % 3) as u16).collect(),
        }
    }

    pub fn ungzip(bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        flate2::read::MultiGzDecoder::new(bytes)
            .read_to_end(&mut out)
            .unwrap();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_from_extension() {
        assert_eq!(
            OutputFormat::from_path(Path::new("a.SCHEM")).unwrap(),
            OutputFormat::Schem
        );
        assert_eq!(
            OutputFormat::from_path(Path::new("a/b.litematic")).unwrap(),
            OutputFormat::Litematic
        );
        assert!(matches!(
            OutputFormat::from_path(Path::new("x.nbt")),
            Err(CanteraError::UnsupportedFormat(e)) if e == "nbt"
        ));
        assert!(OutputFormat::from_path(Path::new("noext")).is_err());
    }
}
