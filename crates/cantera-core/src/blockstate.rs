//! Block ids that carry a state, as in schematics and commands:
//! `minecraft:oak_stairs[facing=east,half=bottom]`. A plain id has none.

use std::collections::BTreeMap;

/// The id without its state: `minecraft:stone` for `minecraft:stone[x=y]`.
pub fn base_id(id: &str) -> &str {
    id.split_once('[').map_or(id, |(name, _)| name)
}

/// The `key=value` pairs of the state, sorted by key. A malformed pair
/// (no `=`) is skipped.
pub fn properties(id: &str) -> BTreeMap<String, String> {
    let Some((_, rest)) = id.split_once('[') else {
        return BTreeMap::new();
    };
    rest.trim_end_matches(']')
        .split(',')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

/// `name` plus `props` as an id; keys come out sorted so equal states
/// always give the same string.
pub fn join(name: &str, props: &BTreeMap<String, String>) -> String {
    if props.is_empty() {
        return name.to_string();
    }
    let pairs: Vec<String> = props.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{name}[{}]", pairs.join(","))
}

/// `true` for the blocks that are empty space.
pub fn is_air(id: &str) -> bool {
    matches!(
        base_id(id),
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_ids_have_no_state() {
        assert_eq!(base_id("minecraft:stone"), "minecraft:stone");
        assert!(properties("minecraft:stone").is_empty());
        assert_eq!(join("minecraft:stone", &BTreeMap::new()), "minecraft:stone");
    }

    #[test]
    fn state_splits_and_joins_sorted() {
        let id = "minecraft:oak_stairs[half=bottom,facing=east]";
        assert_eq!(base_id(id), "minecraft:oak_stairs");
        let props = properties(id);
        assert_eq!(props["facing"], "east");
        assert_eq!(props["half"], "bottom");
        assert_eq!(
            join(base_id(id), &props),
            "minecraft:oak_stairs[facing=east,half=bottom]"
        );
    }

    #[test]
    fn malformed_pairs_are_skipped() {
        assert_eq!(properties("a:b[x=1,oops]").len(), 1);
    }

    #[test]
    fn air_variants() {
        for id in ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"] {
            assert!(is_air(id));
        }
        assert!(!is_air("minecraft:stone"));
    }
}
