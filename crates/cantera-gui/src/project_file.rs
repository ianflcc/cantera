//! The `.cantera` project file: the model, its settings and the hand edits,
//! so work can go on another day. It is gzipped JSON; edited cells are
//! `[x, y, z, index into palette]`.

use cantera_core::{CanteraError, EditedGrid, GridParams, ModelParams, Result};
use flate2::{read::MultiGzDecoder, write::GzEncoder, Compression};
use glam::UVec3;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const EXTENSION: &str = "cantera";
const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectFile {
    pub format: u32,
    /// The model (or schematic) the edits were made on.
    pub path: PathBuf,
    pub model: ModelParams,
    pub grid: GridParams,
    /// Block used by Place and Paint.
    pub active: Option<String>,
    pub palette: Vec<String>,
    pub cells: Vec<[u32; 4]>,
}

impl ProjectFile {
    pub fn new(
        path: PathBuf,
        model: ModelParams,
        grid: GridParams,
        active: Option<String>,
        edited: &EditedGrid,
    ) -> Self {
        let mut palette: Vec<String> = Vec::new();
        let cells = edited
            .overlay_cells()
            .into_iter()
            .map(|(p, id)| {
                let i = palette.iter().position(|n| n == id).unwrap_or_else(|| {
                    palette.push(id.to_string());
                    palette.len() - 1
                });
                [p.x, p.y, p.z, i as u32]
            })
            .collect();
        ProjectFile {
            format: FORMAT,
            path,
            model,
            grid,
            active,
            palette,
            cells,
        }
    }

    /// The edits as `(cell, block id)`; cells naming a missing palette
    /// entry are dropped.
    pub fn edits(&self) -> impl Iterator<Item = (UVec3, &str)> {
        self.cells.iter().filter_map(|&[x, y, z, i]| {
            let id = self.palette.get(i as usize)?;
            Some((UVec3::new(x, y, z), id.as_str()))
        })
    }
}

fn bad(msg: impl Into<String>) -> CanteraError {
    CanteraError::Parse {
        format: "cantera project".into(),
        msg: msg.into(),
    }
}

pub fn write(file: &ProjectFile, path: &Path) -> Result<()> {
    let mut json = Vec::new();
    serde_json::to_writer(&mut json, file).map_err(|e| bad(e.to_string()))?;
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&json)?;
    // Built in memory first: a failure never leaves a truncated project.
    std::fs::write(path, gz.finish()?)?;
    Ok(())
}

pub fn read(path: &Path) -> Result<ProjectFile> {
    let mut json = Vec::new();
    MultiGzDecoder::new(std::fs::File::open(path)?)
        .read_to_end(&mut json)
        .map_err(|_| bad("not a cantera project file"))?;
    let file: ProjectFile = serde_json::from_slice(&json).map_err(|e| bad(e.to_string()))?;
    if file.format != FORMAT {
        return Err(bad(format!(
            "format {} was made by another version of cantera",
            file.format
        )));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cantera_core::{BlockGrid, EditKind, SizeSpec};
    use std::sync::Arc;

    fn edited() -> EditedGrid {
        let mut g = EditedGrid::new(Arc::new(BlockGrid {
            size: UVec3::splat(2),
            palette: vec!["minecraft:air".into(), "minecraft:stone".into()],
            cells: vec![1; 8],
        }));
        let gold = g.intern("minecraft:gold_block");
        let e = g.plan_set(
            EditKind::Paint,
            &[
                (UVec3::ZERO, gold),
                (UVec3::new(1, 1, 0), gold),
                (UVec3::ONE, 0),
            ],
        );
        g.apply(&e);
        g
    }

    fn file() -> ProjectFile {
        ProjectFile::new(
            "models/a.stl".into(),
            ModelParams {
                size: SizeSpec::Height(40),
                up: None,
            },
            GridParams::default(),
            Some("minecraft:dirt".into()),
            &edited(),
        )
    }

    #[test]
    fn edits_are_stored_once_per_block() {
        let f = file();
        assert_eq!(f.palette, ["minecraft:gold_block", "minecraft:air"]);
        let edits: Vec<_> = f.edits().collect();
        assert_eq!(edits.len(), 3);
        assert!(edits.contains(&(UVec3::ONE, "minecraft:air")));
    }

    #[test]
    fn roundtrip_keeps_everything() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.cantera");
        let f = file();
        write(&f, &path).unwrap();
        assert_eq!(read(&path).unwrap(), f);
    }

    #[test]
    fn rejects_other_files_and_newer_formats() {
        let dir = tempfile::tempdir().unwrap();
        let junk = dir.path().join("junk.cantera");
        std::fs::write(&junk, b"hello").unwrap();
        assert!(matches!(read(&junk), Err(CanteraError::Parse { .. })));

        let mut f = file();
        f.format = 99;
        let newer = dir.path().join("new.cantera");
        write(&f, &newer).unwrap();
        let msg = read(&newer).unwrap_err().to_string();
        assert!(msg.contains("another version"), "{msg}");
    }

    #[test]
    fn a_cell_with_a_missing_palette_entry_is_dropped() {
        let mut f = file();
        f.cells.push([0, 0, 1, 99]);
        assert_eq!(f.edits().count(), 3);
    }
}
