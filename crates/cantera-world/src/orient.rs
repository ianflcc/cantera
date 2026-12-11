//! Turning and mirroring a build turns the blocks' states too: a stair that
//! faced north must face east after a quarter turn, a door's hinge changes
//! side in a mirror, a fence's `north=true` becomes `east=true`.

use cantera_core::blockstate::{base_id, join, properties};
use std::collections::BTreeMap;

/// A mirror, then a turn: positions and block states are mirrored first (x
/// and/or z flipped), then turned `quarter_turns` times clockwise seen from
/// above.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Orient {
    pub quarter_turns: u8,
    pub mirror_x: bool,
    pub mirror_z: bool,
}

impl Orient {
    pub const IDENTITY: Orient = Orient {
        quarter_turns: 0,
        mirror_x: false,
        mirror_z: false,
    };

    pub fn turned(degrees: i32) -> Option<Orient> {
        (degrees % 90 == 0).then(|| Orient {
            quarter_turns: (degrees / 90).rem_euclid(4) as u8,
            ..Orient::IDENTITY
        })
    }

    pub fn is_identity(&self) -> bool {
        *self == Orient::IDENTITY
    }

    /// An odd number of mirrors swaps left and right.
    fn flips_handedness(&self) -> bool {
        self.mirror_x != self.mirror_z
    }

    /// The offset `(x, z)` after the mirror and the turn.
    pub fn offset(&self, mut x: i32, mut z: i32) -> (i32, i32) {
        if self.mirror_x {
            x = -x;
        }
        if self.mirror_z {
            z = -z;
        }
        for _ in 0..self.quarter_turns % 4 {
            (x, z) = (-z, x);
        }
        (x, z)
    }

    /// Undoes [`Orient::offset`]: the original `(x, z)` of a turned one.
    pub fn unoffset(&self, mut x: i32, mut z: i32) -> (i32, i32) {
        for _ in 0..(4 - self.quarter_turns % 4) % 4 {
            (x, z) = (-z, x);
        }
        if self.mirror_x {
            x = -x;
        }
        if self.mirror_z {
            z = -z;
        }
        (x, z)
    }

    /// The direction (`north`, `east`, `south`, `west`) after mirror and turn.
    fn direction(&self, d: &str) -> Option<&'static str> {
        const ORDER: [&str; 4] = ["north", "east", "south", "west"];
        let mut i = ORDER.iter().position(|o| *o == d)?;
        // North/south lie along z, east/west along x.
        if (self.mirror_z && i % 2 == 0) || (self.mirror_x && i % 2 == 1) {
            i = (i + 2) % 4;
        }
        Some(ORDER[(i + self.quarter_turns as usize) % 4])
    }

    /// The block state `name` (as `BlockId::name` gives it) after the
    /// mirror and the turn. Names without anything direction-dependent come
    /// back unchanged.
    pub fn state(&self, name: &str) -> String {
        if self.is_identity() {
            return name.to_string();
        }
        let props = properties(name);
        if props.is_empty() {
            return name.to_string();
        }
        let base = base_id(name);
        let mut out: BTreeMap<String, String> = BTreeMap::new();
        for (key, value) in &props {
            match key.as_str() {
                "facing" | "face_direction" => {
                    let v = self.direction(value).map_or(value.clone(), String::from);
                    out.insert(key.clone(), v);
                }
                "axis" => {
                    let v = if self.quarter_turns % 2 == 1 && value != "y" {
                        if value == "x" { "z" } else { "x" }.to_string()
                    } else {
                        value.clone()
                    };
                    out.insert(key.clone(), v);
                }
                "rotation" => {
                    let r: i32 = value.parse().unwrap_or(0);
                    let mut r = r;
                    if self.mirror_x {
                        r = -r;
                    }
                    if self.mirror_z {
                        r = 8 - r;
                    }
                    r += 4 * i32::from(self.quarter_turns);
                    out.insert(key.clone(), r.rem_euclid(16).to_string());
                }
                "north" | "east" | "south" | "west" => {
                    // The value travels to the side the direction moves to.
                    let to = self.direction(key).unwrap_or("north");
                    out.insert(to.to_string(), value.clone());
                }
                "hinge" => {
                    out.insert(key.clone(), self.swap_sides(value));
                }
                "type" if base.ends_with("chest") => {
                    out.insert(key.clone(), self.swap_sides(value));
                }
                "shape" => {
                    out.insert(key.clone(), self.shape(base, value));
                }
                "orientation" => {
                    out.insert(key.clone(), self.words(value));
                }
                _ => {
                    out.insert(key.clone(), value.clone());
                }
            }
        }
        join(base, &out)
    }

    fn swap_sides(&self, v: &str) -> String {
        if !self.flips_handedness() {
            return v.to_string();
        }
        match v {
            "left" => "right",
            "right" => "left",
            other => other,
        }
        .to_string()
    }

    /// Words joined by `_` with every direction word moved.
    fn words(&self, v: &str) -> String {
        v.split('_')
            .map(|w| self.direction(w).unwrap_or(w))
            .collect::<Vec<_>>()
            .join("_")
    }

    fn shape(&self, base: &str, value: &str) -> String {
        if value.contains("left") || value.contains("right") {
            // Stairs: inner_left, outer_right...
            return value
                .split('_')
                .map(|w| match (w, self.flips_handedness()) {
                    ("left", true) => "right",
                    ("right", true) => "left",
                    (w, _) => w,
                })
                .collect::<Vec<_>>()
                .join("_");
        }
        if base.ends_with("rail") {
            return self.rail(value);
        }
        // Redstone dust and walls use `none`/`low`/`tall`/`side`/`up`: no
        // direction inside the value.
        value.to_string()
    }

    /// `north_south`, `ascending_east`, `south_west`... with the directions
    /// moved; the pair of a corner is kept in the order the game names it
    /// (north or south first).
    fn rail(&self, v: &str) -> String {
        let words: Vec<&str> = v.split('_').collect();
        let moved: Vec<&str> = words
            .iter()
            .map(|w| self.direction(w).unwrap_or(w))
            .collect();
        match words.as_slice() {
            ["ascending", _] => moved.join("_"),
            [a, b] if self.direction(a).is_some() && self.direction(b).is_some() => {
                let (a, b) = (moved[0], moved[1]);
                let rank = |d: &str| match d {
                    "north" => 0,
                    "south" => 1,
                    "east" => 2,
                    _ => 3,
                };
                let (first, second) = if rank(a) <= rank(b) { (a, b) } else { (b, a) };
                format!("{first}_{second}")
            }
            _ => v.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(k: u8) -> Orient {
        Orient {
            quarter_turns: k,
            ..Orient::IDENTITY
        }
    }

    fn mx() -> Orient {
        Orient {
            mirror_x: true,
            ..Orient::IDENTITY
        }
    }

    fn mz() -> Orient {
        Orient {
            mirror_z: true,
            ..Orient::IDENTITY
        }
    }

    #[test]
    fn positions_turn_clockwise_seen_from_above() {
        // North (z-1) goes to east (x+1) after one quarter turn.
        assert_eq!(turn(1).offset(0, -1), (1, 0));
        assert_eq!(turn(2).offset(0, -1), (0, 1));
        assert_eq!(turn(3).offset(0, -1), (-1, 0));
        assert_eq!(turn(4).offset(3, 5), (3, 5));
        assert_eq!(mx().offset(3, 5), (-3, 5));
        assert_eq!(mz().offset(3, 5), (3, -5));
        // Mirror first, then turn.
        let both = Orient {
            quarter_turns: 1,
            mirror_x: true,
            mirror_z: false,
        };
        assert_eq!(both.offset(2, 0), (0, -2));
    }

    #[test]
    fn unoffset_undoes_offset_for_every_orientation() {
        for k in 0..4 {
            for mx in [false, true] {
                for mz in [false, true] {
                    let o = Orient {
                        quarter_turns: k,
                        mirror_x: mx,
                        mirror_z: mz,
                    };
                    for (x, z) in [(0, 0), (3, -7), (-5, 2), (11, 11)] {
                        let (a, b) = o.offset(x, z);
                        assert_eq!(o.unoffset(a, b), (x, z), "{o:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn four_turns_are_the_identity_for_every_state() {
        let names = [
            "minecraft:oak_stairs[facing=north,half=top,shape=inner_left]",
            "minecraft:oak_door[facing=east,half=lower,hinge=left,open=true]",
            "minecraft:oak_fence[east=true,north=false,south=true,west=false]",
            "minecraft:oak_log[axis=x]",
            "minecraft:oak_sign[rotation=5]",
            "minecraft:rail[shape=south_west]",
            "minecraft:cobblestone_wall[east=tall,north=low,south=none,up=true,west=low]",
            "minecraft:chest[facing=west,type=left]",
        ];
        for n in names {
            let mut s = n.to_string();
            for _ in 0..4 {
                s = turn(1).state(&s);
            }
            assert_eq!(s, n);
        }
    }

    #[test]
    fn stairs_door_and_fence_after_a_quarter_turn() {
        assert_eq!(
            turn(1).state("minecraft:oak_stairs[facing=north,half=bottom]"),
            "minecraft:oak_stairs[facing=east,half=bottom]"
        );
        assert_eq!(
            turn(2).state("minecraft:oak_door[facing=east,half=lower,hinge=left]"),
            "minecraft:oak_door[facing=west,half=lower,hinge=left]"
        );
        assert_eq!(
            turn(1).state("minecraft:oak_fence[east=true,north=false,south=false,west=false]"),
            "minecraft:oak_fence[east=false,north=false,south=true,west=false]"
        );
        assert_eq!(
            turn(1).state("minecraft:oak_log[axis=x]"),
            "minecraft:oak_log[axis=z]"
        );
        assert_eq!(
            turn(2).state("minecraft:oak_log[axis=x]"),
            "minecraft:oak_log[axis=x]"
        );
        assert_eq!(
            turn(1).state("minecraft:oak_log[axis=y]"),
            "minecraft:oak_log[axis=y]"
        );
        // Up/down facings (pistons, dispensers) never move.
        assert_eq!(
            turn(1).state("minecraft:piston[facing=up]"),
            "minecraft:piston[facing=up]"
        );
    }

    #[test]
    fn mirrors_flip_facing_and_swap_handedness() {
        // x mirror: east <-> west, north stays; the hinge switches sides.
        assert_eq!(
            mx().state("minecraft:oak_stairs[facing=east,shape=inner_left]"),
            "minecraft:oak_stairs[facing=west,shape=inner_right]"
        );
        assert_eq!(
            mx().state("minecraft:oak_stairs[facing=north,shape=outer_left]"),
            "minecraft:oak_stairs[facing=north,shape=outer_right]"
        );
        assert_eq!(
            mz().state("minecraft:oak_door[facing=north,hinge=left,half=upper]"),
            "minecraft:oak_door[facing=south,half=upper,hinge=right]"
        );
        assert_eq!(
            mx().state("minecraft:chest[facing=north,type=left]"),
            "minecraft:chest[facing=north,type=right]"
        );
        // Mirroring in both x and z is the same as a half turn: no swap.
        let both = Orient {
            mirror_x: true,
            mirror_z: true,
            ..Orient::IDENTITY
        };
        assert_eq!(
            both.state("minecraft:oak_door[facing=north,hinge=left,half=upper]"),
            turn(2).state("minecraft:oak_door[facing=north,hinge=left,half=upper]")
        );
    }

    #[test]
    fn signs_banners_and_heads_rotate_by_sixteenths() {
        assert_eq!(
            turn(1).state("minecraft:oak_sign[rotation=0]"),
            "minecraft:oak_sign[rotation=4]"
        );
        assert_eq!(
            turn(3).state("minecraft:oak_sign[rotation=14]"),
            "minecraft:oak_sign[rotation=10]"
        );
        // Facing west (4) mirrored along x faces east (12); mirrored along z it stays west.
        assert_eq!(
            mx().state("minecraft:oak_sign[rotation=4]"),
            "minecraft:oak_sign[rotation=12]"
        );
        assert_eq!(
            mz().state("minecraft:oak_sign[rotation=4]"),
            "minecraft:oak_sign[rotation=4]"
        );
        assert_eq!(
            mz().state("minecraft:oak_sign[rotation=0]"),
            "minecraft:oak_sign[rotation=8]"
        );
    }

    #[test]
    fn rails_and_vines() {
        assert_eq!(
            turn(1).state("minecraft:rail[shape=north_south]"),
            "minecraft:rail[shape=east_west]"
        );
        assert_eq!(
            turn(1).state("minecraft:rail[shape=south_east]"),
            "minecraft:rail[shape=south_west]"
        );
        assert_eq!(
            turn(1).state("minecraft:powered_rail[shape=ascending_north,powered=true]"),
            "minecraft:powered_rail[powered=true,shape=ascending_east]"
        );
        assert_eq!(
            mx().state("minecraft:rail[shape=north_east]"),
            "minecraft:rail[shape=north_west]"
        );
        assert_eq!(
            turn(2).state("minecraft:vine[north=true,east=false,south=false,up=true,west=false]"),
            "minecraft:vine[east=false,north=false,south=true,up=true,west=false]"
        );
    }

    #[test]
    fn blocks_without_direction_are_untouched() {
        for n in [
            "minecraft:stone",
            "minecraft:oak_slab[type=top,waterlogged=false]",
            "minecraft:lever[face=wall,facing=north,powered=false]",
        ] {
            assert!(!n.is_empty());
        }
        assert_eq!(turn(1).state("minecraft:stone"), "minecraft:stone");
        assert_eq!(
            turn(1).state("minecraft:oak_slab[type=top]"),
            "minecraft:oak_slab[type=top]"
        );
        assert_eq!(
            turn(1).state("minecraft:lever[face=wall,facing=north,powered=false]"),
            "minecraft:lever[face=wall,facing=east,powered=false]"
        );
    }
}
