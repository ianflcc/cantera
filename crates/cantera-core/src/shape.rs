//! What a block looks like beyond the full cube: slabs, stairs, doors,
//! trapdoors, plants, posts, thin layers, and which textures stand in for
//! blocks the texture library has no cube model for. Decided from the block
//! id and its state (`minecraft:oak_stairs[facing=east,half=bottom]`).

use crate::blockstate::{base_id, properties};
use std::collections::BTreeMap;

/// A box inside a cell, in sixteenths: `(min, max)`.
pub type Box16 = ([u8; 3], [u8; 3]);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    /// A full cube, drawn only where its faces are visible.
    Cube,
    /// Smaller boxes; every face of every box is drawn.
    Boxes(Vec<Box16>),
    /// Two crossed planes, as flowers and grass.
    Cross,
}

/// The shape of every plain block, for lookups that return a reference.
pub static CUBE: Shape = Shape::Cube;

/// Plants drawn as two crossed planes (besides the `*_sapling` and
/// `*_tulip` families).
const CROSS: [&str; 22] = [
    "short_grass",
    "grass",
    "tall_grass",
    "fern",
    "large_fern",
    "dead_bush",
    "dandelion",
    "poppy",
    "blue_orchid",
    "allium",
    "azure_bluet",
    "oxeye_daisy",
    "cornflower",
    "lily_of_the_valley",
    "wither_rose",
    "lilac",
    "rose_bush",
    "peony",
    "sugar_cane",
    "sweet_berry_bush",
    "red_mushroom",
    "brown_mushroom",
];

fn name_of(id: &str) -> &str {
    let id = base_id(id);
    id.strip_prefix("minecraft:").unwrap_or(id)
}

fn bottom_half() -> Box16 {
    ([0, 0, 0], [16, 8, 16])
}

fn top_half() -> Box16 {
    ([0, 8, 0], [16, 16, 16])
}

fn stairs(props: &BTreeMap<String, String>) -> Shape {
    let top = props.get("half").is_some_and(|h| h == "top");
    // The tall step sits on the side the stairs face.
    let step = |lo_y: u8, hi_y: u8| match props.get("facing").map(String::as_str) {
        Some("east") => ([8, lo_y, 0], [16, hi_y, 16]),
        Some("west") => ([0, lo_y, 0], [8, hi_y, 16]),
        Some("south") => ([0, lo_y, 8], [16, hi_y, 16]),
        _ => ([0, lo_y, 0], [16, hi_y, 8]),
    };
    if top {
        Shape::Boxes(vec![top_half(), step(0, 8)])
    } else {
        Shape::Boxes(vec![bottom_half(), step(8, 16)])
    }
}

/// Thin 3/16 vertical panel on the side opposite `facing` (Minecraft door /
/// open trapdoor convention).
fn panel_facing(facing: &str) -> Box16 {
    match facing {
        "south" => ([0, 0, 0], [16, 16, 3]),
        "east" => ([0, 0, 0], [3, 16, 16]),
        "west" => ([13, 0, 0], [16, 16, 16]),
        _ => ([0, 0, 13], [16, 16, 16]), // north
    }
}

fn door(props: &BTreeMap<String, String>) -> Shape {
    let facing = props.get("facing").map(String::as_str).unwrap_or("north");
    let open = props.get("open").is_some_and(|v| v == "true");
    let right = props.get("hinge").is_some_and(|v| v == "right");
    let eff = if !open {
        facing
    } else {
        match (facing, right) {
            ("north", false) => "east",
            ("north", true) => "west",
            ("south", false) => "west",
            ("south", true) => "east",
            ("east", false) => "south",
            ("east", true) => "north",
            ("west", false) => "north",
            ("west", true) => "south",
            _ => facing,
        }
    };
    Shape::Boxes(vec![panel_facing(eff)])
}

fn trapdoor(props: &BTreeMap<String, String>) -> Shape {
    if props.get("open").is_some_and(|v| v == "true") {
        let facing = props.get("facing").map(String::as_str).unwrap_or("north");
        return Shape::Boxes(vec![panel_facing(facing)]);
    }
    if props.get("half").is_some_and(|v| v == "top") {
        Shape::Boxes(vec![([0, 13, 0], [16, 16, 16])])
    } else {
        Shape::Boxes(vec![([0, 0, 0], [16, 3, 16])])
    }
}

/// The shape to draw for a block id.
pub fn shape_of(id: &str) -> Shape {
    let name = name_of(id);
    let state = || properties(id);
    if name.ends_with("_slab") {
        return match state().get("type").map(String::as_str) {
            Some("top") => Shape::Boxes(vec![top_half()]),
            Some("double") => Shape::Cube,
            _ => Shape::Boxes(vec![bottom_half()]),
        };
    }
    if name.ends_with("_stairs") {
        return stairs(&state());
    }
    if name.ends_with("_trapdoor") {
        return trapdoor(&state());
    }
    if name.ends_with("_door") {
        return door(&state());
    }
    if name.ends_with("_carpet") {
        return Shape::Boxes(vec![([0, 0, 0], [16, 1, 16])]);
    }
    if name == "snow" {
        let layers = state()
            .get("layers")
            .and_then(|l| l.parse::<u8>().ok())
            .unwrap_or(1)
            .clamp(1, 8);
        return if layers == 8 {
            Shape::Cube
        } else {
            Shape::Boxes(vec![([0, 0, 0], [16, layers * 2, 16])])
        };
    }
    if name.ends_with("_fence") || name.ends_with("_fence_gate") {
        let gate = name.ends_with("_gate");
        return Shape::Boxes(vec![if gate {
            ([0, 5, 6], [16, 16, 10])
        } else {
            ([6, 0, 6], [10, 16, 10])
        }]);
    }
    if name.ends_with("_wall") && !name.ends_with("_wall_sign") {
        return Shape::Boxes(vec![([4, 0, 4], [12, 16, 12])]);
    }
    if name.ends_with("_pane") || name == "iron_bars" {
        return Shape::Boxes(vec![([7, 0, 7], [9, 16, 9])]);
    }
    if matches!(name, "torch" | "redstone_torch" | "soul_torch") {
        return Shape::Boxes(vec![([7, 0, 7], [9, 10, 9])]);
    }
    if name.ends_with("_sapling") || name.ends_with("_tulip") || CROSS.contains(&name) {
        return Shape::Cross;
    }
    Shape::Cube
}

/// Blocks whose textures stand in for `id` when the texture library has
/// none: `id` itself first, then the full block it is made of.
pub fn texture_sources(id: &str) -> Vec<String> {
    let base = base_id(id);
    let mut out = vec![base.to_string()];
    let (ns, name) = base.split_once(':').unwrap_or(("minecraft", base));
    for suffix in [
        "_slab",
        "_stairs",
        "_wall",
        "_fence",
        "_fence_gate",
        "_pane",
    ] {
        if let Some(stem) = name.strip_suffix(suffix) {
            for candidate in [
                stem.to_string(),
                format!("{stem}s"),
                format!("{stem}_planks"),
                format!("{stem}_block"),
                format!("{stem}_bricks"),
            ] {
                out.push(format!("{ns}:{candidate}"));
            }
        }
    }
    if let Some(stem) = name.strip_suffix("_carpet") {
        out.push(format!("{ns}:{stem}_wool"));
        out.push(format!("{ns}:{stem}_block"));
    }
    if name == "snow" {
        out.push(format!("{ns}:snow_block"));
    }
    out
}

/// The multiplier a texture gets in the game's default biome, and which
/// faces (in the order +X, -X, +Y, -Y, +Z, -Z) it applies to.
pub fn tint_of(id: &str) -> Option<([u8; 3], [bool; 6])> {
    const GRASS: [u8; 3] = [145, 189, 89];
    const FOLIAGE: [u8; 3] = [119, 171, 47];
    const ALL: [bool; 6] = [true; 6];
    let name = name_of(id);
    match name {
        "grass_block" => Some((GRASS, [false, false, true, false, false, false])),
        "short_grass" | "grass" | "tall_grass" | "fern" | "large_fern" | "sugar_cane" => {
            Some((GRASS, ALL))
        }
        "spruce_leaves" => Some(([97, 153, 97], ALL)),
        "birch_leaves" => Some(([128, 167, 85], ALL)),
        "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves"
        | "mangrove_leaves" | "vine" => Some((FOLIAGE, ALL)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: [u8; 3] = [16, 16, 16];

    fn boxes(id: &str) -> Vec<Box16> {
        match shape_of(id) {
            Shape::Boxes(b) => b,
            other => panic!("{id}: {other:?}"),
        }
    }

    #[test]
    fn plain_blocks_are_cubes() {
        assert_eq!(shape_of("minecraft:stone"), Shape::Cube);
        assert_eq!(shape_of("minecraft:stone_bricks"), Shape::Cube);
        assert_eq!(shape_of("mod:thing"), Shape::Cube);
    }

    #[test]
    fn slabs_follow_their_type() {
        assert_eq!(boxes("minecraft:oak_slab"), [([0, 0, 0], [16, 8, 16])]);
        assert_eq!(
            boxes("minecraft:oak_slab[type=bottom,waterlogged=false]"),
            [([0, 0, 0], [16, 8, 16])]
        );
        assert_eq!(
            boxes("minecraft:oak_slab[type=top]"),
            [([0, 8, 0], [16, 16, 16])]
        );
        assert_eq!(shape_of("minecraft:oak_slab[type=double]"), Shape::Cube);
    }

    #[test]
    fn stairs_rise_toward_their_facing() {
        let east = boxes("minecraft:oak_stairs[facing=east,half=bottom]");
        assert_eq!(east, [([0, 0, 0], [16, 8, 16]), ([8, 8, 0], [16, 16, 16])]);
        let north = boxes("minecraft:oak_stairs[facing=north,half=bottom]");
        assert_eq!(north[1], ([0, 8, 0], [16, 16, 8]));
        let south = boxes("minecraft:oak_stairs[facing=south]");
        assert_eq!(south[1], ([0, 8, 8], [16, 16, 16]));
        let west = boxes("minecraft:oak_stairs[facing=west]");
        assert_eq!(west[1], ([0, 8, 0], [8, 16, 16]));
        let upside_down = boxes("minecraft:oak_stairs[facing=east,half=top]");
        assert_eq!(
            upside_down,
            [([0, 8, 0], [16, 16, 16]), ([8, 0, 0], [16, 8, 16])]
        );
    }

    #[test]
    fn doors_and_trapdoors_are_thin_panels() {
        assert_eq!(
            boxes("minecraft:oak_door[facing=north,open=false]"),
            [([0, 0, 13], [16, 16, 16])]
        );
        assert_eq!(
            boxes("minecraft:oak_door[facing=north,open=true,hinge=left]"),
            [([0, 0, 0], [3, 16, 16])]
        );
        assert_eq!(
            boxes("minecraft:oak_trapdoor[half=top,open=false]"),
            [([0, 13, 0], [16, 16, 16])]
        );
        assert_eq!(
            boxes("minecraft:oak_trapdoor[facing=south,open=true]"),
            [([0, 0, 0], [16, 16, 3])]
        );
    }

    #[test]
    fn plants_are_crossed_planes() {
        for id in [
            "minecraft:short_grass",
            "minecraft:oak_sapling",
            "minecraft:red_tulip",
            "minecraft:poppy",
        ] {
            assert_eq!(shape_of(id), Shape::Cross, "{id}");
        }
    }

    #[test]
    fn thin_things() {
        assert_eq!(boxes("minecraft:white_carpet"), [([0, 0, 0], [16, 1, 16])]);
        assert_eq!(
            boxes("minecraft:snow[layers=3]"),
            [([0, 0, 0], [16, 6, 16])]
        );
        assert_eq!(shape_of("minecraft:snow[layers=8]"), Shape::Cube);
        assert_eq!(boxes("minecraft:oak_fence"), [([6, 0, 6], [10, 16, 10])]);
        assert_eq!(boxes("minecraft:stone_wall"), [([4, 0, 4], [12, 16, 12])]);
        assert_eq!(boxes("minecraft:glass_pane"), [([7, 0, 7], [9, 16, 9])]);
        assert_eq!(boxes("minecraft:torch"), [([7, 0, 7], [9, 10, 9])]);
        assert_eq!(shape_of("minecraft:wall_torch"), Shape::Cube);
    }

    #[test]
    fn boxes_stay_inside_the_cell() {
        for id in [
            "minecraft:oak_stairs[facing=east]",
            "minecraft:oak_slab[type=top]",
            "minecraft:oak_door[facing=west]",
            "minecraft:oak_trapdoor[half=bottom]",
            "minecraft:snow[layers=7]",
            "minecraft:oak_fence_gate",
        ] {
            for (min, max) in boxes(id) {
                assert!((0..3).all(|i| min[i] < max[i] && max[i] <= FULL[i]), "{id}");
            }
        }
    }

    #[test]
    fn stand_in_textures_name_the_full_block() {
        let s = texture_sources("minecraft:oak_stairs[facing=east]");
        assert_eq!(s[0], "minecraft:oak_stairs");
        assert!(s.contains(&"minecraft:oak_planks".to_string()));
        assert!(texture_sources("minecraft:stone_brick_slab")
            .contains(&"minecraft:stone_bricks".to_string()));
        assert!(texture_sources("minecraft:quartz_slab")
            .contains(&"minecraft:quartz_block".to_string()));
        assert!(texture_sources("minecraft:red_carpet").contains(&"minecraft:red_wool".to_string()));
        assert_eq!(texture_sources("minecraft:stone"), ["minecraft:stone"]);
    }

    #[test]
    fn grass_and_leaves_are_tinted_on_the_right_faces() {
        let (_, faces) = tint_of("minecraft:grass_block[snowy=false]").unwrap();
        assert_eq!(faces, [false, false, true, false, false, false]);
        assert!(tint_of("minecraft:oak_leaves[persistent=true]").unwrap().1 == [true; 6]);
        assert!(tint_of("minecraft:stone").is_none());
        assert!(tint_of("minecraft:azalea_leaves").is_none());
    }
}
