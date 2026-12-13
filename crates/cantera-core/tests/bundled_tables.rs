//! The bundled data tables record the real introduction version of each block.
use cantera_core::registry::BlockRegistry;
use cantera_core::{version, BlockTable};

fn added(id: &str) -> String {
    BlockTable::bundled()
        .unwrap()
        .get(id)
        .unwrap_or_else(|| panic!("{id} missing"))
        .added
        .clone()
}

fn newer(a: &str, b: &str) -> bool {
    version::find(a).unwrap().data_version > version::find(b).unwrap().data_version
}

#[test]
fn blocks_added_in_intermediate_versions() {
    assert_eq!(added("minecraft:tuff_bricks"), "1.21");
    assert_eq!(added("minecraft:stone"), "1.20");
    // pale_oak_planks arrived with 1.21.2, not with 1.21.11.
    assert_eq!(added("minecraft:pale_oak_planks"), "1.21.2");
    assert!(newer("1.21.3", &added("minecraft:pale_oak_planks")));
    assert!(!newer("1.21.1", &added("minecraft:pale_oak_planks")));
}

#[test]
fn versions_table_has_1_21_9_and_1_21_10() {
    assert!(version::find("1.21.9").is_ok());
    assert!(version::find("1.21.10").is_ok());
    let names: Vec<_> = version::VERSIONS.iter().map(|v| v.name).collect();
    let pos = |n: &str| names.iter().position(|x| *x == n).unwrap();
    assert!(pos("1.21.8") < pos("1.21.9"));
    assert!(pos("1.21.10") < pos("1.21.11"));
}

#[test]
fn block_states_added_matches_blocks() {
    let table = BlockTable::bundled().unwrap();
    let registry = BlockRegistry::bundled();
    let mut compared = 0;
    for b in &registry.blocks {
        if let Some(c) = table.get(&b.id) {
            assert_eq!(b.added, c.added, "{}", b.id);
            compared += 1;
        }
    }
    assert!(compared > 100, "only {compared} shared blocks");
}
