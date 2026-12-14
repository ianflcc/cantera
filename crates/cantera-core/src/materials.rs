//! The shopping list of a build for Survival: how many of each item, in
//! stacks, and how many shulker boxes (27 stacks each) carry them.

use crate::error::{CanteraError, Result};
use std::collections::BTreeMap;
use std::path::Path;

/// Stacks in a shulker box.
pub const SHULKER_SLOTS: u64 = 27;

#[derive(Debug, Clone, PartialEq)]
pub struct MaterialLine {
    /// The item, like `minecraft:oak_planks` (block states removed).
    pub id: String,
    pub count: u64,
    /// Items per stack: 64, 16 or 1.
    pub stack: u32,
    /// Stacks needed (the last one may be partial).
    pub stacks: u64,
    /// Shulker boxes this line alone would fill: `stacks / 27`.
    pub shulkers: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialsFormat {
    Text,
    Markdown,
    Csv,
}

impl MaterialsFormat {
    pub fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "text" | "txt" => Some(Self::Text),
            "md" | "markdown" => Some(Self::Markdown),
            "csv" => Some(Self::Csv),
            _ => None,
        }
    }

    /// `.csv`, `.md` or `.txt`.
    pub fn from_path(path: &Path) -> Result<Self> {
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(Self::parse)
            .ok_or_else(|| {
                CanteraError::InvalidArgument(format!(
                    "{}: the materials list is written as .csv, .md or .txt",
                    path.display()
                ))
            })
    }
}

/// Blocks that are not items you can hold.
const NOT_ITEMS: [&str; 12] = [
    "air",
    "cave_air",
    "void_air",
    "water",
    "lava",
    "fire",
    "soul_fire",
    "bubble_column",
    "moving_piston",
    "piston_head",
    "nether_portal",
    "end_portal",
];

/// Items per stack of a block's item.
pub fn stack_size(id: &str) -> u32 {
    let name = id.strip_prefix("minecraft:").unwrap_or(id);
    if name.ends_with("_bed")
        || name.ends_with("shulker_box")
        || name == "cake"
        || name.ends_with("_boat")
    {
        1
    } else if name.ends_with("_sign")
        || name.ends_with("_banner")
        || name.ends_with("_wall_banner")
        || name == "ender_pearl"
        || name == "bucket"
    {
        16
    } else {
        64
    }
}

/// `(item id, items this placed block stands for)`: states are dropped,
/// the upper half of a door or tall plant and the head of a bed are not
/// items of their own, and a double slab is two.
fn item_of(full: &str) -> Option<(String, u64)> {
    let (base, states) = match full.split_once('[') {
        Some((b, s)) => (b, s.trim_end_matches(']')),
        None => (full, ""),
    };
    let id = if base.contains(':') {
        base.to_string()
    } else {
        format!("minecraft:{base}")
    };
    let short = id.strip_prefix("minecraft:").unwrap_or(&id);
    if NOT_ITEMS.contains(&short) {
        return None;
    }
    let has = |kv: &str| states.split(',').any(|s| s == kv);
    let tall = short.ends_with("_door")
        || matches!(
            short,
            "tall_grass"
                | "large_fern"
                | "sunflower"
                | "lilac"
                | "rose_bush"
                | "peony"
                | "tall_seagrass"
                | "pitcher_plant"
        );
    if (tall && has("half=upper")) || (short.ends_with("_bed") && has("part=head")) {
        return None;
    }
    // A wall sign or banner is the same item as its standing twin.
    let item = short
        .replace("_wall_sign", "_sign")
        .replace("_wall_banner", "_banner")
        .replace("_wall_hanging_sign", "_hanging_sign");
    let n = if has("type=double") { 2 } else { 1 };
    Some((format!("minecraft:{item}"), n))
}

/// Folds placed blocks (with or without states) into items, most needed
/// first (ties by id).
pub fn shulker_summary(counts: &[(String, u64)]) -> Vec<MaterialLine> {
    let mut by_item: BTreeMap<String, u64> = BTreeMap::new();
    for (full, n) in counts {
        if let Some((id, per)) = item_of(full) {
            *by_item.entry(id).or_default() += n * per;
        }
    }
    let mut lines: Vec<MaterialLine> = by_item
        .into_iter()
        .map(|(id, count)| {
            let stack = stack_size(&id);
            let stacks = count.div_ceil(u64::from(stack));
            MaterialLine {
                shulkers: stacks as f64 / SHULKER_SLOTS as f64,
                id,
                count,
                stack,
                stacks,
            }
        })
        .collect();
    lines.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.id.cmp(&b.id)));
    lines
}

/// Whole shulker boxes needed to carry everything at once.
pub fn total_shulkers(lines: &[MaterialLine]) -> u64 {
    lines
        .iter()
        .map(|l| l.stacks)
        .sum::<u64>()
        .div_ceil(SHULKER_SLOTS)
}

fn short(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

/// The list as text, a Markdown table or CSV. With `stacks`, each line also
/// gives its stacks and shulker boxes; an empty build gives just the header.
pub fn render(lines: &[MaterialLine], format: MaterialsFormat, stacks: bool) -> String {
    let mut out = String::new();
    match format {
        MaterialsFormat::Csv => {
            out.push_str(if stacks {
                "item,count,stack,stacks,shulkers\n"
            } else {
                "item,count\n"
            });
            for l in lines {
                if stacks {
                    out += &format!(
                        "{},{},{},{},{:.2}\n",
                        short(&l.id),
                        l.count,
                        l.stack,
                        l.stacks,
                        l.shulkers
                    );
                } else {
                    out += &format!("{},{}\n", short(&l.id), l.count);
                }
            }
        }
        MaterialsFormat::Markdown => {
            if stacks {
                out.push_str("| Item | Count | Stack | Stacks | Shulkers |\n");
                out.push_str("| --- | ---: | ---: | ---: | ---: |\n");
            } else {
                out.push_str("| Item | Count |\n| --- | ---: |\n");
            }
            for l in lines {
                if stacks {
                    out += &format!(
                        "| {} | {} | {} | {} | {:.2} |\n",
                        short(&l.id),
                        l.count,
                        l.stack,
                        l.stacks,
                        l.shulkers
                    );
                } else {
                    out += &format!("| {} | {} |\n", short(&l.id), l.count);
                }
            }
            if stacks && !lines.is_empty() {
                let total: u64 = lines.iter().map(|l| l.count).sum();
                let st: u64 = lines.iter().map(|l| l.stacks).sum();
                out += &format!(
                    "| **Total** | {total} | | {st} | {} |\n",
                    total_shulkers(lines)
                );
            }
        }
        MaterialsFormat::Text => {
            if lines.is_empty() {
                return "no blocks\n".to_string();
            }
            let width = lines.iter().map(|l| short(&l.id).len()).max().unwrap_or(0);
            for l in lines {
                if stacks {
                    out += &format!(
                        "{:<width$}  {:>9}  {:>6} stacks  {:>6.2} shulkers\n",
                        short(&l.id),
                        l.count,
                        l.stacks,
                        l.shulkers
                    );
                } else {
                    out += &format!("{:<width$}  {:>9}\n", short(&l.id), l.count);
                }
            }
            if stacks {
                out += &format!("{} shulker boxes in all\n", total_shulkers(lines));
            }
        }
    }
    out
}

/// Writes the list to `path`; the format comes from its extension.
pub fn write_file(counts: &[(String, u64)], path: &Path) -> Result<()> {
    let format = MaterialsFormat::from_path(path)?;
    let text = render(&shulker_summary(counts), format, true);
    std::fs::write(path, text)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(v: &[(&str, u64)]) -> Vec<(String, u64)> {
        v.iter().map(|(a, b)| (a.to_string(), *b)).collect()
    }

    #[test]
    fn shulker_summary_counts_1728_per_box() {
        let lines = shulker_summary(&counts(&[("minecraft:stone", 1728)]));
        assert_eq!(lines[0].stacks, 27);
        assert_eq!(lines[0].shulkers, 1.0);
        assert_eq!(total_shulkers(&lines), 1);
        let lines = shulker_summary(&counts(&[("minecraft:stone", 1729)]));
        assert_eq!(lines[0].stacks, 28);
        assert_eq!(total_shulkers(&lines), 2);
    }

    #[test]
    fn stack_sizes_16_for_signs_and_banners_1_for_beds_and_64_default() {
        assert_eq!(stack_size("minecraft:oak_sign"), 16);
        assert_eq!(stack_size("minecraft:red_banner"), 16);
        assert_eq!(stack_size("minecraft:red_bed"), 1);
        assert_eq!(stack_size("minecraft:white_shulker_box"), 1);
        assert_eq!(stack_size("minecraft:stone"), 64);
        let lines = shulker_summary(&counts(&[("minecraft:oak_sign", 17)]));
        assert_eq!((lines[0].stack, lines[0].stacks), (16, 2));
    }

    #[test]
    fn states_merge_and_non_items_are_left_out() {
        let lines = shulker_summary(&counts(&[
            (
                "minecraft:oak_stairs[facing=north,half=bottom,shape=straight]",
                3,
            ),
            (
                "minecraft:oak_stairs[facing=east,half=top,shape=straight]",
                4,
            ),
            ("minecraft:water[level=0]", 99),
            ("minecraft:air", 5),
            ("minecraft:oak_door[half=lower,facing=north]", 1),
            ("minecraft:oak_door[half=upper,facing=north]", 1),
            ("minecraft:red_bed[part=foot]", 1),
            ("minecraft:red_bed[part=head]", 1),
            ("minecraft:oak_slab[type=double]", 2),
            ("minecraft:oak_wall_sign[facing=north]", 1),
            ("minecraft:oak_sign[rotation=3]", 1),
        ]));
        let get = |id: &str| lines.iter().find(|l| l.id == id).map(|l| l.count);
        assert_eq!(get("minecraft:oak_stairs"), Some(7));
        assert_eq!(get("minecraft:oak_door"), Some(1));
        assert_eq!(get("minecraft:red_bed"), Some(1));
        assert_eq!(get("minecraft:oak_slab"), Some(4));
        assert_eq!(get("minecraft:oak_sign"), Some(2));
        assert_eq!(get("minecraft:water"), None);
        assert_eq!(get("minecraft:air"), None);
        // Most needed first.
        assert_eq!(lines[0].id, "minecraft:oak_stairs");
    }

    #[test]
    fn csv_has_header_and_one_line_per_block() {
        let lines = shulker_summary(&counts(&[("minecraft:stone", 100), ("minecraft:dirt", 5)]));
        let csv = render(&lines, MaterialsFormat::Csv, false);
        assert_eq!(csv, "item,count\nstone,100\ndirt,5\n");
        let csv = render(&lines, MaterialsFormat::Csv, true);
        let rows: Vec<&str> = csv.lines().collect();
        assert_eq!(rows[0], "item,count,stack,stacks,shulkers");
        assert_eq!(rows[1], "stone,100,64,2,0.07");
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn markdown_table_is_valid() {
        let lines = shulker_summary(&counts(&[("minecraft:stone", 100), ("minecraft:dirt", 5)]));
        for stacks in [false, true] {
            let md = render(&lines, MaterialsFormat::Markdown, stacks);
            let rows: Vec<&str> = md.lines().collect();
            let cols = rows[0].matches('|').count();
            assert!(rows.iter().all(|r| r.starts_with('|') && r.ends_with('|')));
            assert!(
                rows.iter().all(|r| r.matches('|').count() == cols),
                "every row has the header's columns:\n{md}"
            );
            assert!(rows[1].contains("---"));
        }
    }

    #[test]
    fn empty_world_materials_is_empty_not_error() {
        let lines = shulker_summary(&[]);
        assert!(lines.is_empty());
        assert_eq!(total_shulkers(&lines), 0);
        assert_eq!(
            render(&lines, MaterialsFormat::Csv, true),
            "item,count,stack,stacks,shulkers\n"
        );
        assert!(
            render(&lines, MaterialsFormat::Markdown, false)
                .lines()
                .count()
                == 2
        );
        assert_eq!(render(&lines, MaterialsFormat::Text, true), "no blocks\n");
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("m.csv");
        write_file(&[], &p).unwrap();
        assert!(std::fs::read_to_string(p)
            .unwrap()
            .starts_with("item,count"));
    }

    #[test]
    fn the_file_format_comes_from_the_extension() {
        let dir = tempfile::tempdir().unwrap();
        let c = counts(&[("minecraft:stone", 3)]);
        for (name, needle) in [
            ("a.md", "| stone | 3 |"),
            ("a.csv", "stone,3,"),
            ("a.txt", "stone"),
        ] {
            let p = dir.path().join(name);
            write_file(&c, &p).unwrap();
            assert!(
                std::fs::read_to_string(p).unwrap().contains(needle),
                "{name}"
            );
        }
        let e = write_file(&c, &dir.path().join("a.json"))
            .unwrap_err()
            .to_string();
        assert!(e.contains(".csv, .md or .txt"), "{e}");
    }
}
