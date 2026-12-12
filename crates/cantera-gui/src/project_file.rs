//! The `.cantera` project file: where the build came from, its settings and
//! the hand edits, so work can go on another day. It is gzipped JSON; edited
//! cells are `[x, y, z, "block id"]` in world coordinates.

use cantera_core::{CanteraError, GridParams, ModelParams, Result};
use cantera_world::EditedWorld;
use flate2::{read::MultiGzDecoder, write::GzEncoder, Compression};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const EXTENSION: &str = "cantera";
const FORMAT: u32 = 2;

/// What the edits were made on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    /// A model (or schematic) and the settings it was converted with.
    Model {
        path: PathBuf,
        model: ModelParams,
        grid: GridParams,
    },
    /// A Python build script.
    Script { path: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectFile {
    pub format: u32,
    pub source: Source,
    /// Block used by Place and Paint.
    pub active: Option<String>,
    pub edits: Vec<(i32, i32, i32, String)>,
}

impl ProjectFile {
    pub fn new(source: Source, active: Option<String>, world: &EditedWorld) -> Self {
        let edits = world
            .edits()
            .into_iter()
            .map(|(p, id)| (p.x, p.y, p.z, id.name().to_string()))
            .collect();
        ProjectFile {
            format: FORMAT,
            source,
            active,
            edits,
        }
    }
}

/// A project written by cantera before the world was unbounded.
#[derive(Deserialize)]
struct FormatOne {
    path: PathBuf,
    model: ModelParams,
    grid: GridParams,
    active: Option<String>,
    palette: Vec<String>,
    cells: Vec<[u32; 4]>,
}

impl From<FormatOne> for ProjectFile {
    fn from(v1: FormatOne) -> Self {
        // Grid cells keep their values as world cells; a cell naming a
        // missing palette entry is dropped.
        let mut edits: Vec<(i32, i32, i32, String)> = v1
            .cells
            .iter()
            .filter_map(|&[x, y, z, i]| {
                let id = v1.palette.get(i as usize)?;
                Some((x as i32, y as i32, z as i32, id.clone()))
            })
            .collect();
        edits.sort_by_key(|e| (e.1, e.2, e.0));
        ProjectFile {
            format: FORMAT,
            source: Source::Model {
                path: v1.path,
                model: v1.model,
                grid: v1.grid,
            },
            active: v1.active,
            edits,
        }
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
    #[derive(Deserialize)]
    struct Probe {
        format: u32,
    }
    let probe: Probe = serde_json::from_slice(&json).map_err(|e| bad(e.to_string()))?;
    match probe.format {
        1 => {
            let v1: FormatOne = serde_json::from_slice(&json).map_err(|e| bad(e.to_string()))?;
            Ok(v1.into())
        }
        FORMAT => serde_json::from_slice(&json).map_err(|e| bad(e.to_string())),
        other => Err(bad(format!(
            "format {other} was made by another version of cantera"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cantera_core::{EditKind, SizeSpec};
    use cantera_world::{BlockId, IVec3, World};
    use std::sync::Arc;

    fn edited() -> EditedWorld {
        let stone = BlockId::parse("minecraft:stone").unwrap();
        let mut base = World::new();
        for y in 0..2 {
            for z in 0..2 {
                for x in 0..2 {
                    base.set(IVec3::new(x, y, z), stone);
                }
            }
        }
        base.set(IVec3::new(-500, -60, 3), stone);
        let mut w = EditedWorld::new(Arc::new(base));
        let gold = BlockId::parse("minecraft:gold_block").unwrap();
        let e = w.plan_set(
            EditKind::Paint,
            &[
                (IVec3::ZERO, gold),
                (IVec3::new(1, 1, 0), gold),
                (IVec3::ONE, BlockId::AIR),
                (IVec3::new(-500, -60, 3), gold),
            ],
        );
        w.apply(&e);
        w
    }

    fn model_source() -> Source {
        Source::Model {
            path: "models/a.stl".into(),
            model: ModelParams {
                size: SizeSpec::Height(40),
                up: None,
            },
            grid: GridParams::default(),
        }
    }

    fn file() -> ProjectFile {
        ProjectFile::new(model_source(), Some("minecraft:dirt".into()), &edited())
    }

    #[test]
    fn edits_are_stored_with_signed_cells_and_names() {
        let f = file();
        assert_eq!(f.format, 2);
        assert_eq!(f.edits.len(), 4);
        assert!(f.edits.contains(&(1, 1, 1, "minecraft:air".into())));
        assert!(f
            .edits
            .contains(&(-500, -60, 3, "minecraft:gold_block".into())));
    }

    #[test]
    fn roundtrip_keeps_everything() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.cantera");
        let f = file();
        write(&f, &path).unwrap();
        assert_eq!(read(&path).unwrap(), f);
        let script = ProjectFile::new(
            Source::Script {
                path: "build.py".into(),
            },
            None,
            &edited(),
        );
        write(&script, &path).unwrap();
        assert_eq!(read(&path).unwrap(), script);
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
    fn reads_format_1_project() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/v1.cantera");
        let f = read(&path).unwrap();
        assert_eq!(f.format, 2);
        assert_eq!(f.source, model_source());
        assert_eq!(f.active.as_deref(), Some("minecraft:dirt"));
        assert_eq!(
            f.edits,
            [
                (0, 0, 0, "minecraft:gold_block".to_string()),
                (1, 1, 0, "minecraft:gold_block".to_string()),
                (1, 1, 1, "minecraft:air".to_string()),
            ]
        );
    }
}
