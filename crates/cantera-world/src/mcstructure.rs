//! Bedrock `.mcstructure` export: little-endian NBT that the Bedrock
//! structure block loads. Only blocks with a known Bedrock twin are
//! written; the rest are left as air and reported, never given an invented id.

use crate::block::BlockId;
use crate::geom::IBox;
use crate::world::World;
use cantera_core::blockstate::{base_id, properties};
use cantera_core::{CanteraError, Report, Result, Warning};
use glam::IVec3;
use rustc_hash::FxHashMap;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Deserialize)]
struct Table {
    same: Vec<String>,
    renamed: BTreeMap<String, String>,
    wood: Vec<String>,
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        serde_json::from_str(include_str!("../../cantera-core/data/bedrock_blocks.json"))
            .expect("bedrock_blocks.json is valid")
    })
}

/// Block state value in a Bedrock palette entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum State {
    Byte(i8),
    Int(i32),
    Str(String),
}

/// A Bedrock block: `minecraft:` name plus its states.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Bedrock {
    pub name: String,
    pub states: Vec<(String, State)>,
}

fn plain(name: &str) -> Bedrock {
    Bedrock {
        name: format!("minecraft:{name}"),
        states: Vec::new(),
    }
}

/// The Bedrock block for a Java block (id with states), if there is one.
pub fn to_bedrock(java: &str) -> Option<Bedrock> {
    let t = table();
    let base = base_id(java);
    let short = base.strip_prefix("minecraft:").unwrap_or(base);
    if short == "air" || short == "cave_air" || short == "void_air" {
        return Some(plain("air"));
    }
    let props = properties(java);
    let prop = |k: &str| props.get(k).map(String::as_str);
    for w in &t.wood {
        if short == format!("{w}_stairs") {
            let dir = match prop("facing")? {
                "east" => 0,
                "west" => 1,
                "south" => 2,
                "north" => 3,
                _ => return None,
            };
            return Some(Bedrock {
                name: format!("minecraft:{short}"),
                states: vec![
                    (
                        "upside_down_bit".into(),
                        State::Byte(i8::from(prop("half") == Some("top"))),
                    ),
                    ("weirdo_direction".into(), State::Int(dir)),
                ],
            });
        }
        if short == format!("{w}_slab") {
            return Some(match prop("type") {
                Some("double") => plain(&format!("{w}_double_slab")),
                ty => Bedrock {
                    name: format!("minecraft:{short}"),
                    states: vec![(
                        "top_slot_bit".into(),
                        State::Byte(i8::from(ty == Some("top"))),
                    )],
                },
            });
        }
        if short == format!("{w}_log") {
            let axis = prop("axis").unwrap_or("y");
            return Some(Bedrock {
                name: format!("minecraft:{short}"),
                states: vec![("pillar_axis".into(), State::Str(axis.into()))],
            });
        }
    }
    if let Some(n) = t.renamed.get(short) {
        return Some(plain(n));
    }
    t.same.iter().any(|s| s == short).then(|| plain(short))
}

/// Little-endian NBT, just the tags a structure file needs.
struct Le(Vec<u8>);

impl Le {
    fn head(&mut self, tag: u8, name: &str) {
        self.0.push(tag);
        self.0.extend((name.len() as u16).to_le_bytes());
        self.0.extend(name.as_bytes());
    }
    fn int(&mut self, name: &str, v: i32) {
        self.head(3, name);
        self.0.extend(v.to_le_bytes());
    }
    fn string_payload(&mut self, s: &str) {
        self.0.extend((s.len() as u16).to_le_bytes());
        self.0.extend(s.as_bytes());
    }
    fn string(&mut self, name: &str, s: &str) {
        self.head(8, name);
        self.string_payload(s);
    }
    fn byte(&mut self, name: &str, v: i8) {
        self.head(1, name);
        self.0.push(v as u8);
    }
    fn list(&mut self, name: &str, tag: u8, len: usize) {
        self.head(9, name);
        self.0.push(tag);
        self.0.extend((len as i32).to_le_bytes());
    }
    fn int_list(&mut self, name: &str, v: &[i32]) {
        self.list(name, 3, v.len());
        for x in v {
            self.0.extend(x.to_le_bytes());
        }
    }
    fn compound(&mut self, name: &str) {
        self.head(10, name);
    }
    fn end(&mut self) {
        self.0.push(0);
    }
}

/// What `save_mcstructure` wrote.
#[derive(Debug, Clone)]
pub struct McstructureSummary {
    pub region: IBox,
    /// Blocks written (not air).
    pub blocks: u64,
    /// Java blocks with no Bedrock twin, left as air: `(id, count)`, most first.
    pub unmapped: Vec<(String, u64)>,
}

/// Most cells one file may span: the index lists are held in memory and a
/// structure block loads far less than this anyway.
const MAX_CELLS: u64 = 32_000_000;

/// Block version tag Bedrock stores with each palette entry.
const BLOCK_VERSION: i32 = 18_090_528;

impl World {
    /// Writes `region` (by default every block) as a Bedrock `.mcstructure`.
    /// Blocks without a Bedrock equivalent come out as air and are listed in
    /// the summary (and warned about), so a file never holds an invalid id.
    pub fn save_mcstructure(
        &self,
        path: &Path,
        region: Option<IBox>,
        report: &dyn Report,
    ) -> Result<McstructureSummary> {
        let region = match region {
            Some(r) => r,
            None => self.bounds().ok_or(CanteraError::EmptyWorld)?,
        };
        let size = region.size();
        let cells = u64::from(size.x) * u64::from(size.y) * u64::from(size.z);
        if cells > MAX_CELLS {
            return Err(CanteraError::TooLarge {
                cells,
                limit: MAX_CELLS,
            });
        }
        let mut palette: Vec<Bedrock> = vec![plain("air")];
        let mut index_of: FxHashMap<Bedrock, i32> = FxHashMap::default();
        index_of.insert(plain("air"), 0);
        let mut by_block: FxHashMap<BlockId, Option<i32>> = FxHashMap::default();
        let mut unmapped: FxHashMap<String, u64> = FxHashMap::default();
        let mut indices: Vec<i32> = Vec::with_capacity(cells as usize);
        let mut blocks = 0u64;
        for x in 0..size.x as i32 {
            for y in 0..size.y as i32 {
                for z in 0..size.z as i32 {
                    let b = self.get(region.min + IVec3::new(x, y, z));
                    if b.is_air() {
                        indices.push(0);
                        continue;
                    }
                    let slot = *by_block.entry(b).or_insert_with(|| {
                        to_bedrock(&b.name()).map(|bd| {
                            *index_of.entry(bd.clone()).or_insert_with(|| {
                                palette.push(bd);
                                palette.len() as i32 - 1
                            })
                        })
                    });
                    match slot {
                        Some(i) => {
                            blocks += 1;
                            indices.push(i);
                        }
                        None => {
                            *unmapped.entry(base_id(&b.name()).to_string()).or_default() += 1;
                            indices.push(0);
                        }
                    }
                }
            }
        }
        let mut unmapped: Vec<(String, u64)> = unmapped.into_iter().collect();
        unmapped.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (id, _) in &unmapped {
            report.warn(Warning::NoBedrockEquivalent { id: id.clone() });
        }
        let dropped = self.entities(Some(&region)).len();
        if dropped > 0 {
            report.warn(Warning::BlockEntitiesDropped { count: dropped });
        }

        let mut n = Le(Vec::new());
        n.compound("");
        n.int("format_version", 1);
        n.int_list("size", &[size.x as i32, size.y as i32, size.z as i32]);
        n.compound("structure");
        n.list("block_indices", 9, 2);
        for layer in 0..2 {
            n.0.push(3);
            n.0.extend((indices.len() as i32).to_le_bytes());
            for &i in &indices {
                n.0.extend((if layer == 0 { i } else { -1 }).to_le_bytes());
            }
        }
        n.list("entities", 10, 0);
        n.compound("palette");
        n.compound("default");
        n.list("block_palette", 10, palette.len());
        for b in &palette {
            n.string("name", &b.name);
            n.compound("states");
            for (k, v) in &b.states {
                match v {
                    State::Byte(x) => n.byte(k, *x),
                    State::Int(x) => n.int(k, *x),
                    State::Str(s) => n.string(k, s),
                }
            }
            n.end();
            n.int("version", BLOCK_VERSION);
            n.end();
        }
        n.compound("block_position_data");
        n.end();
        n.end(); // default
        n.end(); // palette
        n.end(); // structure
        n.int_list("structure_world_origin", &[0, 0, 0]);
        n.end();

        let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("build");
        let tmp = path.with_file_name(format!("{file_name}.tmp"));
        let written = std::fs::write(&tmp, &n.0).and_then(|()| std::fs::rename(&tmp, path));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(McstructureSummary {
            region,
            blocks,
            unmapped,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cantera_core::CollectReport;

    fn block(name: &str) -> BlockId {
        BlockId::parse(name).unwrap()
    }

    fn find(hay: &[u8], needle: &[u8]) -> bool {
        hay.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn mcstructure_unmapped_block_is_reported_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = World::new();
        w.set(IVec3::new(0, 0, 0), block("stone"));
        w.set(IVec3::new(1, 0, 0), block("cake[bites=0]"));
        let report = CollectReport::default();
        let path = dir.path().join("a.mcstructure");
        let s = w.save_mcstructure(&path, None, &report).unwrap();
        assert_eq!(s.blocks, 1);
        assert_eq!(s.unmapped, vec![("minecraft:cake".to_string(), 1)]);
        assert_eq!(report.warnings().len(), 1);
        let bytes = std::fs::read(&path).unwrap();
        assert!(find(&bytes, b"minecraft:stone"));
        assert!(!find(&bytes, b"cake"), "no invented id in the file");
        assert!(!dir.path().join("a.mcstructure.tmp").exists());
    }

    #[test]
    fn mcstructure_is_little_endian_with_indices_x_y_z() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = World::new();
        // 2 wide (x), 2 tall (y), 1 long (z): index = (x * 2 + y) * 1 + z.
        w.set(IVec3::new(0, 0, 0), block("stone"));
        w.set(IVec3::new(1, 1, 0), block("oak_planks"));
        let path = dir.path().join("a.mcstructure");
        w.save_mcstructure(&path, None, &cantera_core::NoReport)
            .unwrap();
        let b = std::fs::read(&path).unwrap();
        assert_eq!(&b[..3], &[10, 0, 0], "compound tag, empty name (LE length)");
        // size list: tag 9, name "size", int type, len 3 (LE), then 2,2,1.
        let at = b.windows(4).position(|w| w == b"size").unwrap() + 4;
        assert_eq!(&b[at..at + 5], &[3, 3, 0, 0, 0]);
        assert_eq!(&b[at + 5..at + 17], &[2, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0]);
        let at = b.windows(13).position(|w| w == b"block_indices").unwrap() + 13;
        // list of 2 lists; first holds 4 ints: stone, air, air, planks.
        assert_eq!(&b[at..at + 5], &[9, 2, 0, 0, 0]);
        assert_eq!(&b[at + 5..at + 10], &[3, 4, 0, 0, 0]);
        let ints: Vec<i32> = b[at + 10..at + 26]
            .chunks(4)
            .map(|c| i32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        assert_eq!(ints, vec![1, 0, 0, 2]);
    }

    #[test]
    fn stairs_slabs_and_logs_translate_their_states() {
        let s = to_bedrock("minecraft:oak_stairs[facing=south,half=top,shape=straight]").unwrap();
        assert_eq!(s.name, "minecraft:oak_stairs");
        assert!(s
            .states
            .contains(&("weirdo_direction".into(), State::Int(2))));
        assert!(s
            .states
            .contains(&("upside_down_bit".into(), State::Byte(1))));
        let l = to_bedrock("minecraft:birch_log[axis=x]").unwrap();
        assert!(l
            .states
            .contains(&("pillar_axis".into(), State::Str("x".into()))));
        assert_eq!(
            to_bedrock("minecraft:oak_slab[type=double]").unwrap().name,
            "minecraft:oak_double_slab"
        );
        assert_eq!(
            to_bedrock("minecraft:bricks").unwrap().name,
            "minecraft:brick_block"
        );
        assert!(to_bedrock("minecraft:cake").is_none());
        assert!(to_bedrock("minecraft:oak_stairs[facing=up]").is_none());
    }

    #[test]
    fn a_sparse_build_spanning_too_many_cells_is_refused_not_allocated() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = World::new();
        w.set(IVec3::new(0, 0, 0), block("stone"));
        w.set(IVec3::new(400, 100, 1000), block("stone"));
        let e = w.save_mcstructure(
            &dir.path().join("a.mcstructure"),
            None,
            &cantera_core::NoReport,
        );
        assert!(matches!(e, Err(CanteraError::TooLarge { .. })), "{e:?}");
        assert!(!dir.path().join("a.mcstructure").exists());
    }

    #[test]
    fn empty_world_cannot_be_saved() {
        let dir = tempfile::tempdir().unwrap();
        let e = World::new().save_mcstructure(
            &dir.path().join("a.mcstructure"),
            None,
            &cantera_core::NoReport,
        );
        assert!(matches!(e, Err(CanteraError::EmptyWorld)));
    }
}
