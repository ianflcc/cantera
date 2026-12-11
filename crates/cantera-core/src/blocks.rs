use crate::error::{CanteraError, Result};
use crate::report::{Report, Warning};
use crate::version::{find, McVersion};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const BUNDLED_TABLE: &str = include_str!("../../../data/blocks.json");
const WOOL: &str = include_str!("../../../data/palettes/wool.txt");
const CONCRETE: &str = include_str!("../../../data/palettes/concrete.txt");
const TERRACOTTA: &str = include_str!("../../../data/palettes/terracotta.txt");
const SURVIVAL_EXCLUDE: &str = include_str!("../../../data/palettes/survival-exclude.txt");

/// Built-in palette names accepted by `--palette`.
pub const PRESETS: &[&str] = &["all", "survival", "wool", "concrete", "terracotta"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockColor {
    pub id: String,
    pub rgb: [u8; 3],
    /// Name of the first Minecraft version that has this block.
    pub added: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockTable {
    pub format: u32,
    pub generated_from: Vec<String>,
    pub blocks: Vec<BlockColor>,
}

fn parse_err(msg: impl ToString) -> CanteraError {
    CanteraError::Parse {
        format: "blocks.json".into(),
        msg: msg.to_string(),
    }
}

impl BlockTable {
    pub fn bundled() -> Result<Self> {
        Self::from_json(BUNDLED_TABLE)
    }

    pub fn from_json(s: &str) -> Result<Self> {
        let table: BlockTable = serde_json::from_str(s).map_err(parse_err)?;
        if table.format != 1 {
            return Err(parse_err(format!(
                "unsupported table format {} (expected 1)",
                table.format
            )));
        }
        Ok(table)
    }

    pub fn load(path: &Path) -> Result<Self> {
        Self::from_json(&std::fs::read_to_string(path)?)
    }

    /// Pretty JSON with one block per line, so regenerated tables diff well.
    pub fn to_json(&self) -> Result<String> {
        let generated_from = serde_json::to_string(&self.generated_from).map_err(parse_err)?;
        let blocks = self
            .blocks
            .iter()
            .map(|b| {
                Ok(format!(
                    "    {}",
                    serde_json::to_string(b).map_err(parse_err)?
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(format!(
            "{{\n  \"format\": {},\n  \"generated_from\": {generated_from},\n  \"blocks\": [\n{}\n  ]\n}}\n",
            self.format,
            blocks.join(",\n")
        ))
    }

    pub fn get(&self, id: &str) -> Option<&BlockColor> {
        self.blocks.iter().find(|b| b.id == id)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PaletteSource {
    Preset(String),
    File(PathBuf),
}

/// Blocks a conversion may use.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    pub blocks: Vec<BlockColor>,
}

/// One block id per line; blank lines and `#` comments are skipped; ids
/// without a namespace get `minecraft:`.
pub fn parse_palette_txt(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            if l.contains(':') {
                l.to_string()
            } else {
                format!("minecraft:{l}")
            }
        })
        .collect()
}

/// Resolves a palette against a color table, dropping blocks newer than `mc`.
pub fn build_palette(
    table: &BlockTable,
    src: &PaletteSource,
    mc: &McVersion,
    report: &dyn Report,
) -> Result<Palette> {
    let candidates: Vec<&BlockColor> = match src {
        PaletteSource::Preset(name) if name == "all" => table.blocks.iter().collect(),
        PaletteSource::Preset(name) if name == "survival" => {
            let excluded: HashSet<String> =
                parse_palette_txt(SURVIVAL_EXCLUDE).into_iter().collect();
            table
                .blocks
                .iter()
                .filter(|b| !excluded.contains(&b.id))
                .collect()
        }
        PaletteSource::Preset(name) => {
            let text = match name.as_str() {
                "wool" => WOOL,
                "concrete" => CONCRETE,
                "terracotta" => TERRACOTTA,
                other => {
                    return Err(CanteraError::Parse {
                        format: "palette".into(),
                        msg: format!(
                            "unknown palette preset {other:?}; presets: {}",
                            PRESETS.join(", ")
                        ),
                    })
                }
            };
            lookup(table, parse_palette_txt(text), report)
        }
        PaletteSource::File(path) => lookup(
            table,
            parse_palette_txt(&std::fs::read_to_string(path)?),
            report,
        ),
    };

    let mut blocks = Vec::new();
    for block in candidates {
        if find(&block.added)?.data_version <= mc.data_version {
            blocks.push(block.clone());
        } else {
            report.warn(Warning::BlockFilteredByVersion {
                id: block.id.clone(),
            });
        }
    }
    if blocks.is_empty() {
        return Err(CanteraError::EmptyPalette);
    }
    Ok(Palette { blocks })
}

/// Looks ids up in the table (warning about unknown ones), dropping duplicates.
fn lookup<'a>(table: &'a BlockTable, ids: Vec<String>, report: &dyn Report) -> Vec<&'a BlockColor> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for id in ids.into_iter().filter(|id| seen.insert(id.clone())) {
        match table.get(&id) {
            Some(block) => found.push(block),
            None => report.warn(Warning::UnknownPaletteBlock { id }),
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{CollectReport, NoReport};
    use crate::version::find;

    const TABLE: &str = r#"{"format":1,"generated_from":["1.20","1.21"],"blocks":[
        {"id":"minecraft:stone","rgb":[125,125,125],"added":"1.20"},
        {"id":"minecraft:cherry_planks","rgb":[226,178,172],"added":"1.20"},
        {"id":"minecraft:tuff_bricks","rgb":[98,102,95],"added":"1.21"},
        {"id":"minecraft:bedrock","rgb":[85,85,85],"added":"1.20"},
        {"id":"minecraft:white_wool","rgb":[233,236,236],"added":"1.20"}]}"#;

    fn table() -> BlockTable {
        BlockTable::from_json(TABLE).unwrap()
    }

    fn ids(p: &Palette) -> Vec<&str> {
        p.blocks.iter().map(|b| b.id.as_str()).collect()
    }

    fn build(src: PaletteSource, version: &str, report: &dyn Report) -> Result<Palette> {
        build_palette(&table(), &src, find(version).unwrap(), report)
    }

    fn preset(name: &str) -> PaletteSource {
        PaletteSource::Preset(name.into())
    }

    #[test]
    fn parse_txt_comments() {
        assert_eq!(
            parse_palette_txt("# hi\n\nstone\nminecraft:dirt\n"),
            ["minecraft:stone", "minecraft:dirt"]
        );
        assert_eq!(
            parse_palette_txt("  stone  \r\n#x\r\n"),
            ["minecraft:stone"]
        );
    }

    #[test]
    fn table_json_roundtrip_and_get() {
        let t = table();
        assert_eq!(t.generated_from, ["1.20", "1.21"]);
        assert_eq!(t.get("minecraft:stone").unwrap().rgb, [125, 125, 125]);
        assert!(t.get("minecraft:nope").is_none());
    }

    #[test]
    fn wrong_format_or_bad_json_is_a_parse_error() {
        for bad in [
            r#"{"format":2,"generated_from":[],"blocks":[]}"#,
            "not json",
        ] {
            assert!(matches!(
                BlockTable::from_json(bad),
                Err(CanteraError::Parse { .. })
            ));
        }
    }

    #[test]
    fn load_reads_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.json");
        std::fs::write(&path, TABLE).unwrap();
        assert_eq!(BlockTable::load(&path).unwrap().blocks.len(), 5);
        assert!(matches!(
            BlockTable::load(&dir.path().join("missing.json")),
            Err(CanteraError::Io(_))
        ));
    }

    #[test]
    fn bundled_table_is_sane() {
        let t = BlockTable::bundled().unwrap();
        assert!(
            (200..=400).contains(&t.blocks.len()),
            "{} blocks",
            t.blocks.len()
        );
        for id in [
            "minecraft:white_wool",
            "minecraft:stone",
            "minecraft:white_concrete",
        ] {
            assert!(t.get(id).is_some(), "{id} missing");
        }
        for id in [
            "minecraft:glass",
            "minecraft:sand",
            "minecraft:tnt",
            "minecraft:oak_leaves",
        ] {
            assert!(t.get(id).is_none(), "{id} must not be in the table");
        }
        for b in &t.blocks {
            assert!(
                find(&b.added).is_ok(),
                "{} added in unknown version {}",
                b.id,
                b.added
            );
        }
        for name in PRESETS {
            let p = build_palette(&t, &preset(name), crate::version::latest(), &NoReport);
            assert!(p.is_ok(), "preset {name}: {p:?}");
        }
    }

    #[test]
    fn bundled_parses() {
        assert!(BlockTable::bundled().is_ok());
    }

    #[test]
    fn all_keeps_every_block_for_latest() {
        let p = build(preset("all"), crate::version::latest().name, &NoReport).unwrap();
        assert_eq!(p.blocks.len(), 5);
    }

    #[test]
    fn version_filter() {
        let report = CollectReport::default();
        let p = build(preset("all"), "1.20.4", &report).unwrap();
        assert!(!ids(&p).contains(&"minecraft:tuff_bricks"));
        assert!(ids(&p).contains(&"minecraft:stone"));
        assert_eq!(
            report.warnings(),
            vec![Warning::BlockFilteredByVersion {
                id: "minecraft:tuff_bricks".into()
            }]
        );
    }

    #[test]
    fn survival_excludes_bedrock() {
        let p = build(preset("survival"), "1.21", &NoReport).unwrap();
        assert!(!ids(&p).contains(&"minecraft:bedrock"));
        assert!(ids(&p).contains(&"minecraft:stone"));
    }

    #[test]
    fn wool_preset_picks_only_wool() {
        let report = CollectReport::default();
        let p = build(preset("wool"), "1.21", &report).unwrap();
        assert_eq!(ids(&p), ["minecraft:white_wool"]);
        // The other 15 wool colors are not in this table.
        assert_eq!(report.warnings().len(), 15);
    }

    #[test]
    fn unknown_palette_id_warns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.txt");
        std::fs::write(&path, "# mine\nminecraft:nope\nstone\nstone\n").unwrap();
        let report = CollectReport::default();
        let p = build(PaletteSource::File(path), "1.21", &report).unwrap();
        assert_eq!(ids(&p), ["minecraft:stone"]); // duplicate collapsed
        assert_eq!(
            report.warnings(),
            vec![Warning::UnknownPaletteBlock {
                id: "minecraft:nope".into()
            }]
        );
    }

    #[test]
    fn empty_palette_errors() {
        let no_wool = BlockTable::from_json(
            r#"{"format":1,"generated_from":[],"blocks":[{"id":"minecraft:stone","rgb":[1,2,3],"added":"1.20"}]}"#,
        )
        .unwrap();
        let r = build_palette(&no_wool, &preset("wool"), find("1.21").unwrap(), &NoReport);
        assert!(matches!(r, Err(CanteraError::EmptyPalette)));
    }

    #[test]
    fn unknown_preset_is_an_error() {
        assert!(matches!(
            build(preset("nope"), "1.21", &NoReport),
            Err(CanteraError::Parse { .. })
        ));
    }

    #[test]
    fn every_listed_preset_is_recognized() {
        for name in PRESETS {
            // This table lacks concrete/terracotta, so EmptyPalette is fine;
            // an unrecognized name would be a Parse error.
            let r = build(preset(name), "1.21", &NoReport);
            assert!(
                matches!(r, Ok(_) | Err(CanteraError::EmptyPalette)),
                "{name}: {r:?}"
            );
        }
    }
}
