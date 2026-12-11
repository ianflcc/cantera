//! Every block of the game and the values each state property takes, read
//! from the blockstate files of client jars. Builds use it to validate the
//! block names they are given (`crates/cantera-core/data/block_states.json`).

use crate::assets::{err, open_zip, read_version, Layers, BLOCKSTATES};
use crate::blockstate::base_id;
use crate::error::{CanteraError, Result};
use crate::report::{Report, Stage};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::OnceLock;

const BUNDLED: &str = include_str!("../data/block_states.json");
/// Blocks with no blockstate file in some jars; always registered.
const AIR: [&str; 3] = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockInfo {
    pub id: String,
    /// Name of the first Minecraft version that has this block.
    pub added: String,
    /// Values of each state property, sorted and deduplicated.
    pub properties: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockRegistry {
    pub format: u32,
    pub generated_from: Vec<String>,
    /// Sorted by `id`.
    pub blocks: Vec<BlockInfo>,
}

fn parse_err(msg: impl ToString) -> CanteraError {
    CanteraError::Parse {
        format: "block_states.json".into(),
        msg: msg.to_string(),
    }
}

impl BlockRegistry {
    /// The registry shipped with cantera, parsed once.
    pub fn bundled() -> &'static BlockRegistry {
        static REGISTRY: OnceLock<BlockRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| Self::from_json(BUNDLED).expect("bundled block_states.json"))
    }

    pub fn from_json(s: &str) -> Result<Self> {
        let registry: BlockRegistry = serde_json::from_str(s).map_err(parse_err)?;
        if registry.format != 1 {
            return Err(parse_err(format!(
                "unsupported registry format {} (expected 1)",
                registry.format
            )));
        }
        Ok(registry)
    }

    /// Pretty JSON with one block per line, so regenerated files diff well.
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
            "{{
  \"format\": {},
  \"generated_from\": {generated_from},
  \"blocks\": [
{}
  ]
}}
",
            self.format,
            blocks.join(
                ",
"
            )
        ))
    }

    /// The block of `id`, ignoring any state it carries.
    pub fn get(&self, id: &str) -> Option<&BlockInfo> {
        let base = base_id(id);
        self.blocks
            .binary_search_by(|b| b.id.as_str().cmp(base))
            .ok()
            .map(|i| &self.blocks[i])
    }
}

type Properties = BTreeMap<String, BTreeSet<String>>;

fn add_pairs(props: &mut Properties, key: &str) {
    for (k, v) in key.split(',').filter_map(|pair| pair.split_once('=')) {
        props
            .entry(k.trim().to_string())
            .or_default()
            .insert(v.trim().to_string());
    }
}

/// Walks a multipart `when`: `{key: "a|b"}`, or `OR` / `AND` lists of those.
fn add_condition(props: &mut Properties, when: &Value) {
    let Some(map) = when.as_object() else {
        return;
    };
    for (key, value) in map {
        match value {
            Value::Array(list) if key == "OR" || key == "AND" => {
                for item in list {
                    add_condition(props, item);
                }
            }
            Value::String(s) => {
                for v in s.split('|') {
                    props.entry(key.clone()).or_default().insert(v.to_string());
                }
            }
            Value::Bool(_) | Value::Number(_) => {
                props
                    .entry(key.clone())
                    .or_default()
                    .insert(value.to_string());
            }
            _ => {}
        }
    }
}

fn state_properties(json: &Value) -> Properties {
    let mut props = Properties::new();
    if let Some(variants) = json.get("variants").and_then(Value::as_object) {
        for key in variants.keys() {
            add_pairs(&mut props, key);
        }
    }
    if let Some(parts) = json.get("multipart").and_then(Value::as_array) {
        let mut conditions = Properties::new();
        for part in parts {
            if let Some(when) = part.get("when") {
                add_condition(&mut conditions, when);
            }
        }
        for (key, mut values) in conditions {
            complete_multipart(&mut values);
            props.entry(key).or_default().extend(values);
        }
    }
    props
}

/// Multipart conditions only name the values that draw something, so the
/// "nothing here" value is missing: `false` for fence sides, `none` for
/// wall and redstone sides.
fn complete_multipart(values: &mut BTreeSet<String>) {
    let all_in = |set: &[&str]| values.iter().all(|v| set.contains(&v.as_str()));
    if all_in(&["true", "false"]) {
        values.extend(["false".to_string(), "true".to_string()]);
    } else if all_in(&["low", "tall", "side", "up", "none"]) {
        values.insert("none".to_string());
    }
}

struct JarStates {
    id: String,
    world_version: i64,
    blocks: BTreeMap<String, Properties>,
}

/// Builds the registry from one or more client jars. Properties come from
/// the newest jar; `added` is the oldest jar that has the block.
pub fn build_registry(jars: &[PathBuf], report: &dyn Report) -> Result<BlockRegistry> {
    if jars.is_empty() {
        return Err(err("at least one client jar is required"));
    }
    let mut found = Vec::new();
    for (i, jar) in jars.iter().enumerate() {
        report.progress(Stage::Load, i as u64, jars.len() as u64);
        let mut zip = open_zip(jar)?;
        let (id, world_version) =
            read_version(&mut zip).map_err(|m| err(format!("{}: {m}", jar.display())))?;
        let layers = &mut Layers(vec![zip]);
        let blocks = layers
            .block_names()
            .into_iter()
            .filter_map(|name| {
                let json = layers.json(&format!("{BLOCKSTATES}{name}.json"))?;
                Some((format!("minecraft:{name}"), state_properties(&json)))
            })
            .collect();
        found.push(JarStates {
            id,
            world_version,
            blocks,
        });
    }
    report.progress(Stage::Load, jars.len() as u64, jars.len() as u64);

    found.sort_by_key(|j| j.world_version);
    let oldest = found[0].id.clone();
    let newest = found.last().expect("at least one jar");
    let mut blocks: Vec<BlockInfo> = newest
        .blocks
        .iter()
        .map(|(id, props)| BlockInfo {
            id: id.clone(),
            added: found
                .iter()
                .find(|j| j.blocks.contains_key(id))
                .unwrap_or(newest)
                .id
                .clone(),
            properties: props
                .iter()
                .map(|(k, v)| (k.clone(), v.iter().cloned().collect()))
                .collect(),
        })
        .collect();
    for air in AIR {
        if !blocks.iter().any(|b| b.id == air) {
            blocks.push(BlockInfo {
                id: air.to_string(),
                added: oldest.clone(),
                properties: BTreeMap::new(),
            });
        }
    }
    blocks.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(BlockRegistry {
        format: 1,
        generated_from: found.iter().map(|j| j.id.clone()).collect(),
        blocks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::test_jar::*;
    use crate::error::CanteraError;
    use crate::report::NoReport;
    use std::path::Path;

    fn props(r: &BlockRegistry, id: &str) -> BTreeMap<String, Vec<String>> {
        r.get(id)
            .unwrap_or_else(|| panic!("{id} missing"))
            .properties
            .clone()
    }

    fn map(pairs: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.iter().map(|s| s.to_string()).collect()))
            .collect()
    }

    fn jar(dir: &Path, file: &str, version: &str, world: i64, states: &[(&str, &str)]) -> PathBuf {
        let mut z = Zip::new();
        z.version(version, world);
        for (name, json) in states {
            z.blockstate(name, json);
        }
        z.finish(dir, file)
    }

    #[test]
    fn properties_from_variants() {
        let dir = tempfile::tempdir().unwrap();
        let j = jar(
            dir.path(),
            "a.jar",
            "1.21.4",
            4189,
            &[(
                "oak_stairs",
                r#"{"variants":{
                    "facing=east,half=bottom,shape=straight":{"model":"m"},
                    "facing=north,half=top,shape=inner_left":[{"model":"m"}]}}"#,
            )],
        );
        let r = build_registry(&[j], &NoReport).unwrap();
        assert_eq!(
            props(&r, "minecraft:oak_stairs"),
            map(&[
                ("facing", &["east", "north"]),
                ("half", &["bottom", "top"]),
                ("shape", &["inner_left", "straight"]),
            ])
        );
    }

    #[test]
    fn properties_from_multipart() {
        let dir = tempfile::tempdir().unwrap();
        let j = jar(
            dir.path(),
            "a.jar",
            "1.21.4",
            4189,
            &[(
                "oak_fence",
                r#"{"multipart":[
                    {"apply":{"model":"post"}},
                    {"when":{"north":"true"},"apply":{"model":"side"}},
                    {"when":{"east":"true|false"},"apply":{"model":"side"}},
                    {"when":{"OR":[{"west":"true"},{"AND":[{"south":"low"},{"up":"false"}]}]},
                     "apply":{"model":"side"}}]}"#,
            )],
        );
        let r = build_registry(&[j], &NoReport).unwrap();
        assert_eq!(
            props(&r, "minecraft:oak_fence"),
            // Multipart only names the values that draw something; the
            // "nothing here" value (`false`, `none`) is added back.
            map(&[
                ("east", &["false", "true"]),
                ("north", &["false", "true"]),
                ("south", &["low", "none"]),
                ("up", &["false", "true"]),
                ("west", &["false", "true"]),
            ])
        );
    }

    #[test]
    fn variant_with_empty_key_has_no_properties() {
        let dir = tempfile::tempdir().unwrap();
        let j = jar(
            dir.path(),
            "a.jar",
            "1.21.4",
            4189,
            &[("stone", r#"{"variants":{"":{"model":"m"}}}"#)],
        );
        let r = build_registry(&[j], &NoReport).unwrap();
        assert!(props(&r, "minecraft:stone").is_empty());
    }

    #[test]
    fn two_jars_added_is_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let stone = ("stone", r#"{"variants":{"":{"model":"m"}}}"#);
        let a = jar(
            dir.path(),
            "a.jar",
            "1.20",
            3463,
            &[stone, ("removed", r#"{"variants":{"":{"model":"m"}}}"#)],
        );
        let b = jar(
            dir.path(),
            "b.jar",
            "1.21.4",
            4189,
            &[stone, ("tuff_bricks", r#"{"variants":{"":{"model":"m"}}}"#)],
        );
        for jars in [[a.clone(), b.clone()], [b, a]] {
            let r = build_registry(&jars, &NoReport).unwrap();
            assert_eq!(r.get("minecraft:stone").unwrap().added, "1.20");
            assert_eq!(r.get("minecraft:tuff_bricks").unwrap().added, "1.21.4");
            assert!(r.get("minecraft:removed").is_none());
            // Air has no blockstate file in these jars but is always there.
            assert_eq!(r.get("minecraft:air").unwrap().added, "1.20");
            assert!(r.get("minecraft:cave_air").is_some());
            assert_eq!(r.generated_from, ["1.20", "1.21.4"]);
            let ids: Vec<&str> = r.blocks.iter().map(|b| b.id.as_str()).collect();
            let mut sorted = ids.clone();
            sorted.sort();
            assert_eq!(ids, sorted);
        }
    }

    #[test]
    fn json_roundtrip_and_get() {
        let dir = tempfile::tempdir().unwrap();
        let j = jar(
            dir.path(),
            "a.jar",
            "1.21.4",
            4189,
            &[
                ("stone", r#"{"variants":{"":{"model":"m"}}}"#),
                (
                    "oak_stairs",
                    r#"{"variants":{"facing=east":{"model":"m"},"facing=west":{"model":"m"}}}"#,
                ),
            ],
        );
        let r = build_registry(&[j], &NoReport).unwrap();
        assert_eq!(r.format, 1);
        let back = BlockRegistry::from_json(&r.to_json().unwrap()).unwrap();
        assert_eq!(back, r);
        assert_eq!(
            r.get("minecraft:oak_stairs[facing=east]").unwrap().id,
            "minecraft:oak_stairs"
        );
        assert!(r.get("minecraft:nope").is_none());
        let bad = r
            .to_json()
            .unwrap()
            .replace("\"format\": 1", "\"format\": 2");
        assert!(matches!(
            BlockRegistry::from_json(&bad),
            Err(CanteraError::Parse { .. })
        ));
    }

    #[test]
    fn bundled_has_common_blocks() {
        let r = BlockRegistry::bundled();
        for id in [
            "minecraft:air",
            "minecraft:stone",
            "minecraft:oak_door",
            "minecraft:torch",
        ] {
            assert!(r.get(id).is_some(), "{id} missing");
        }
        assert_eq!(
            r.get("minecraft:oak_door").unwrap().properties["half"],
            ["lower", "upper"]
        );
    }
}
