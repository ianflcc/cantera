//! The `*.edits.json` file: the hand-edit layer saved next to a script, so
//! the GUI can lay it over every new run and Python can apply it too.
//!
//! ```json
//! {"format": 1, "mc_version": "1.21.4", "edits": [
//!   [x, y, z, "minecraft:stone"],
//!   [x0, y0, z0, x1, y1, z1, "minecraft:air"]
//! ]}
//! ```
//!
//! Box corners are both inside and may come in any order. Later entries
//! win over earlier ones.

use crate::block::BlockId;
use crate::edited::{EditedWorld, WorldChange, WorldEdit};
use crate::geom::{local, section_key, IBox};
use crate::section::Section;
use crate::world::World;
use cantera_core::edit::EditKind;
use cantera_core::{CanteraError, Result};
use glam::IVec3;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

/// The format version this cantera writes and the newest it reads.
pub const EDITS_FORMAT: u64 = 1;

#[derive(Debug, Clone, PartialEq)]
pub enum EditEntry {
    Cell(IVec3, String),
    Box(IBox, String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct EditsFile {
    pub mc_version: String,
    pub edits: Vec<EditEntry>,
}

fn bad(msg: impl Into<String>) -> CanteraError {
    CanteraError::Parse {
        format: "edits.json".into(),
        msg: msg.into(),
    }
}

fn parse_entry(i: usize, v: &Value) -> Result<EditEntry> {
    let what = || {
        format!("edit {i}: expected [x, y, z, \"block\"] or [x0, y0, z0, x1, y1, z1, \"block\"]")
    };
    let a = v.as_array().ok_or_else(|| bad(what()))?;
    let (name, nums) = match a.split_last() {
        Some((Value::String(s), nums)) if nums.len() == 3 || nums.len() == 6 => (s.clone(), nums),
        _ => return Err(bad(what())),
    };
    let mut c = [0i32; 6];
    for (dst, n) in c.iter_mut().zip(nums) {
        *dst = n
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(|| bad(format!("edit {i}: {n} is not a block coordinate")))?;
    }
    let p = IVec3::new(c[0], c[1], c[2]);
    Ok(if nums.len() == 3 {
        EditEntry::Cell(p, name)
    } else {
        EditEntry::Box(IBox::new(p, IVec3::new(c[3], c[4], c[5])), name)
    })
}

/// What an entry does once its block is known: the section it writes and
/// the part of that section.
enum Op {
    Cell(IVec3),
    Region(IBox),
}

impl EditsFile {
    pub fn read(path: &Path) -> Result<EditsFile> {
        let text = std::fs::read_to_string(path)?;
        let v: Value = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
        let format = v
            .get("format")
            .and_then(Value::as_u64)
            .ok_or_else(|| bad("missing \"format\""))?;
        if format > EDITS_FORMAT {
            return Err(bad(format!(
                "format {format} was written by a newer cantera (this one reads up to {EDITS_FORMAT}); update cantera"
            )));
        }
        let mc_version = v
            .get("mc_version")
            .and_then(Value::as_str)
            .ok_or_else(|| bad("missing \"mc_version\""))?
            .to_string();
        let edits = v
            .get("edits")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("missing \"edits\""))?
            .iter()
            .enumerate()
            .map(|(i, e)| parse_entry(i, e))
            .collect::<Result<_>>()?;
        Ok(EditsFile { mc_version, edits })
    }

    /// Writes `<path>.tmp` and renames it over `path`, so a crash never
    /// leaves half a file. One entry per line.
    pub fn write_atomic(&self, path: &Path) -> Result<()> {
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let json = |e: serde_json::Error| CanteraError::Io(e.into());
        {
            let mut w = BufWriter::new(std::fs::File::create(&tmp)?);
            write!(w, "{{\"format\": {EDITS_FORMAT}, \"mc_version\": ")?;
            serde_json::to_writer(&mut w, &self.mc_version).map_err(json)?;
            w.write_all(b", \"edits\": [")?;
            for (i, e) in self.edits.iter().enumerate() {
                w.write_all(if i == 0 { b"\n  [" } else { b",\n  [" })?;
                let name = match e {
                    EditEntry::Cell(p, name) => {
                        write!(w, "{}, {}, {}, ", p.x, p.y, p.z)?;
                        name
                    }
                    EditEntry::Box(b, name) => {
                        let (a, z) = (b.min, b.max);
                        write!(w, "{}, {}, {}, {}, {}, {}, ", a.x, a.y, a.z, z.x, z.y, z.z)?;
                        name
                    }
                };
                serde_json::to_writer(&mut w, name).map_err(json)?;
                w.write_all(b"]")?;
            }
            w.write_all(if self.edits.is_empty() {
                b"]}\n"
            } else {
                b"\n]}\n"
            })?;
            w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// The layer of `w` as entries: runs along `x` of one block become
    /// boxes one block high and deep, lone cells stay cells.
    pub fn from_world(w: &EditedWorld, mc_version: &str) -> EditsFile {
        let mut names: FxHashMap<BlockId, String> = FxHashMap::default();
        let mut edits = Vec::new();
        let mut run: Option<(IVec3, IVec3, BlockId)> = None;
        let mut flush = |run: (IVec3, IVec3, BlockId), edits: &mut Vec<EditEntry>| {
            let (a, z, b) = run;
            let name = names
                .entry(b)
                .or_insert_with(|| b.name().to_string())
                .clone();
            edits.push(if a == z {
                EditEntry::Cell(a, name)
            } else {
                EditEntry::Box(IBox::new(a, z), name)
            });
        };
        for (p, b) in w.edits() {
            match &mut run {
                Some((_, end, rb)) if *rb == b && *end + IVec3::X == p => *end = p,
                _ => {
                    if let Some(r) = run.replace((p, p, b)) {
                        flush(r, &mut edits);
                    }
                }
            }
        }
        if let Some(r) = run {
            flush(r, &mut edits);
        }
        EditsFile {
            mc_version: mc_version.to_string(),
            edits,
        }
    }

    /// The entries as section writes in file order, and the block names
    /// that are not blocks (each once, in order of first use).
    fn ops(&self) -> (Vec<(IVec3, Op, BlockId)>, Vec<String>) {
        let mut known: FxHashMap<&str, Option<BlockId>> = FxHashMap::default();
        let mut unknown = Vec::new();
        let mut ops = Vec::new();
        for e in &self.edits {
            let name = match e {
                EditEntry::Cell(_, n) | EditEntry::Box(_, n) => n.as_str(),
            };
            let block = *known.entry(name).or_insert_with(|| {
                let b = BlockId::parse(name).ok();
                if b.is_none() {
                    unknown.push(name.to_string());
                }
                b
            });
            let Some(block) = block else { continue };
            match e {
                EditEntry::Cell(p, _) => ops.push((section_key(*p), Op::Cell(*p), block)),
                EditEntry::Box(r, _) => ops.extend(r.sections().map(|key| {
                    let sub = r
                        .intersect(&IBox::of_section(key))
                        .expect("the box touches its own sections");
                    (key, Op::Region(sub), block)
                })),
            }
        }
        (ops, unknown)
    }

    /// Writes every entry into the layer of `w` (an edit even where the
    /// base already shows that block, so it survives a new base). Entries
    /// naming no block are skipped and their names returned. This is not
    /// an undoable edit.
    pub fn apply_to(&self, w: &mut EditedWorld) -> Result<Vec<String>> {
        let (ops, unknown) = self.ops();
        let changes = ops
            .into_iter()
            .map(|(_, op, after)| match op {
                Op::Cell(pos) => WorldChange::Cell {
                    pos,
                    before: None,
                    after,
                },
                Op::Region(region) => WorldChange::Box {
                    region,
                    before: None,
                    after,
                },
            })
            .collect();
        w.apply(&WorldEdit {
            kind: EditKind::Region,
            changes,
        });
        Ok(unknown)
    }

    /// Like [`EditsFile::apply_to`] on a plain world: the blocks are set,
    /// in parallel over sections.
    pub fn apply_to_world(&self, w: &mut World) -> Result<Vec<String>> {
        let (ops, unknown) = self.ops();
        let mut groups: FxHashMap<IVec3, Vec<(Op, BlockId)>> = FxHashMap::default();
        for (key, op, b) in ops {
            groups.entry(key).or_default().push((op, b));
        }
        w.update_sections(groups.keys().copied().collect::<Vec<_>>(), |key, s| {
            let full = IBox::of_section(key);
            for (op, b) in &groups[&key] {
                match op {
                    Op::Cell(p) => s.set(local(*p), *b),
                    Op::Region(r) if *r == full => *s = Section::Uniform(*b),
                    Op::Region(r) => {
                        for y in r.min.y..=r.max.y {
                            for z in r.min.z..=r.max.z {
                                for x in r.min.x..=r.max.x {
                                    s.set(local(IVec3::new(x, y, z)), *b);
                                }
                            }
                        }
                    }
                }
            }
        });
        Ok(unknown)
    }
}
