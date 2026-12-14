//! Block entities: the extra data of signs, chests, barrels and banners.
//! A world keeps one NBT compound per block position, beside its sections
//! (zero cost when there are none), and only while the block that owns it
//! is still there.

use crate::block::BlockId;
use crate::geom::IBox;
use crate::world::World;
use cantera_core::blockstate::base_id;
use cantera_core::{CanteraError, Result};
use fastnbt::{IntArray, Value};
use glam::IVec3;
use std::collections::HashMap;

pub use fastnbt::Value as Nbt;

/// First data version that writes item counts as ints and banner patterns
/// as `{color, pattern}` (Minecraft 1.20.5).
const COMPONENTS: i32 = 3837;
/// First data version whose text components are plain NBT, not JSON
/// strings (Minecraft 1.21.5).
const NBT_TEXT: i32 = 4325;

/// Longest line a sign shows (about 90 pixels of the default font).
pub const MAX_SIGN_LINE: usize = 15;
/// Slots of a chest or barrel.
pub const CONTAINER_SLOTS: u8 = 27;
const MAX_PATTERNS: usize = 16;

pub const DYES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// `(name, 1.20 code)` of every banner pattern.
const BANNER_PATTERNS: [(&str, &str); 40] = [
    ("base", "b"),
    ("square_bottom_left", "bl"),
    ("square_bottom_right", "br"),
    ("square_top_left", "tl"),
    ("square_top_right", "tr"),
    ("stripe_bottom", "bs"),
    ("stripe_top", "ts"),
    ("stripe_left", "ls"),
    ("stripe_right", "rs"),
    ("stripe_center", "cs"),
    ("stripe_middle", "ms"),
    ("stripe_downright", "drs"),
    ("stripe_downleft", "dls"),
    ("small_stripes", "ss"),
    ("cross", "cr"),
    ("straight_cross", "sc"),
    ("triangle_bottom", "bt"),
    ("triangle_top", "tt"),
    ("triangles_bottom", "bts"),
    ("triangles_top", "tts"),
    ("diagonal_left", "ld"),
    ("diagonal_up_right", "rd"),
    ("diagonal_up_left", "lud"),
    ("diagonal_right", "rud"),
    ("circle", "mc"),
    ("rhombus", "mr"),
    ("half_vertical", "vh"),
    ("half_horizontal", "hh"),
    ("half_vertical_right", "vhr"),
    ("half_horizontal_bottom", "hhb"),
    ("border", "bo"),
    ("curly_border", "cbo"),
    ("gradient", "gra"),
    ("gradient_up", "gru"),
    ("bricks", "bri"),
    ("globe", "glb"),
    ("creeper", "cre"),
    ("skull", "sku"),
    ("flower", "flo"),
    ("mojang", "moj"),
];

fn fail(msg: impl Into<String>) -> CanteraError {
    CanteraError::InvalidArgument(msg.into())
}

fn compound(fields: Vec<(&str, Value)>) -> Value {
    Value::Compound(
        fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect::<HashMap<_, _>>(),
    )
}

fn namespaced(id: &str) -> String {
    if id.contains(':') {
        id.to_string()
    } else {
        format!("minecraft:{id}")
    }
}

fn dye(color: &str, what: &str) -> Result<usize> {
    let name = color.strip_prefix("minecraft:").unwrap_or(color);
    DYES.iter().position(|d| *d == name).ok_or_else(|| {
        fail(format!(
            "{what}: unknown color {color:?}; use one of {}",
            DYES.join(", ")
        ))
    })
}

/// One text line as the sign stores it.
fn text_line(line: &str, data_version: i32) -> Value {
    if data_version >= NBT_TEXT {
        Value::String(line.to_string())
    } else {
        let mut json = String::from("{\"text\":\"");
        for c in line.chars() {
            match c {
                '"' => json.push_str("\\\""),
                '\\' => json.push_str("\\\\"),
                c => json.push(c),
            }
        }
        json.push_str("\"}");
        Value::String(json)
    }
}

fn side(lines: &[String; 4], glow: bool, color: &str, data_version: i32) -> Value {
    compound(vec![
        (
            "messages",
            Value::List(lines.iter().map(|l| text_line(l, data_version)).collect()),
        ),
        ("color", Value::String(color.to_string())),
        ("has_glowing_text", Value::Byte(glow as i8)),
    ])
}

/// The block entity of a sign with up to four `lines` of at most
/// [`MAX_SIGN_LINE`] characters on its front.
pub fn sign(
    lines: &[&str],
    glow: bool,
    color: &str,
    hanging: bool,
    data_version: i32,
) -> Result<Value> {
    if lines.len() > 4 {
        return Err(fail(format!(
            "a sign has 4 lines, got {}; join or drop some lines",
            lines.len()
        )));
    }
    let color_name = color.strip_prefix("minecraft:").unwrap_or(color);
    dye(color_name, "sign")?;
    let mut padded: [String; 4] = Default::default();
    for (i, line) in lines.iter().enumerate() {
        if line.chars().any(char::is_control) {
            return Err(fail(format!(
                "sign line {} has a control character; write plain text",
                i + 1
            )));
        }
        let n = line.chars().count();
        if n > MAX_SIGN_LINE {
            return Err(fail(format!(
                "sign line {} has {n} characters but a line shows {MAX_SIGN_LINE}; split it over the 4 lines: {line:?}",
                i + 1
            )));
        }
        padded[i] = line.to_string();
    }
    let blank: [String; 4] = Default::default();
    Ok(compound(vec![
        (
            "id",
            Value::String(
                if hanging {
                    "minecraft:hanging_sign"
                } else {
                    "minecraft:sign"
                }
                .into(),
            ),
        ),
        ("front_text", side(&padded, glow, color_name, data_version)),
        ("back_text", side(&blank, false, "black", data_version)),
        ("is_waxed", Value::Byte(0)),
    ]))
}

/// The block entity of a chest or barrel (`id` is `"minecraft:chest"`,
/// `"minecraft:barrel"`...) holding `items` as `(item, count, slot)`.
pub fn container(id: &str, items: &[(&str, u8, u8)], data_version: i32) -> Result<Value> {
    let mut used = [false; CONTAINER_SLOTS as usize];
    let mut list = Vec::new();
    for &(item, count, slot) in items {
        if slot >= CONTAINER_SLOTS {
            return Err(fail(format!(
                "slot {slot} does not exist; slots are 0 to {}",
                CONTAINER_SLOTS - 1
            )));
        }
        if std::mem::replace(&mut used[slot as usize], true) {
            return Err(fail(format!("slot {slot} is used twice")));
        }
        if !(1..=64).contains(&count) {
            return Err(fail(format!(
                "{item}: count must be between 1 and 64, got {count}"
            )));
        }
        let valid = !item.is_empty()
            && item
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_:/.-".contains(c));
        if !valid {
            return Err(fail(format!(
                "{item:?} is not an item id such as \"bread\" or \"minecraft:diamond\""
            )));
        }
        let mut fields = vec![
            ("Slot", Value::Byte(slot as i8)),
            ("id", Value::String(namespaced(item))),
        ];
        if data_version >= COMPONENTS {
            fields.push(("count", Value::Int(count as i32)));
        } else {
            fields.push(("Count", Value::Byte(count as i8)));
        }
        list.push(compound(fields));
    }
    Ok(compound(vec![
        ("id", Value::String(namespaced(id))),
        ("Items", Value::List(list)),
    ]))
}

/// The block entity of a banner with `patterns` as `(pattern, color)`;
/// pattern names are those of the game (`"stripe_top"`, `"creeper"`...).
pub fn banner(patterns: &[(&str, &str)], data_version: i32) -> Result<Value> {
    if patterns.len() > MAX_PATTERNS {
        return Err(fail(format!(
            "a banner takes at most {MAX_PATTERNS} patterns, got {}",
            patterns.len()
        )));
    }
    let mut list = Vec::new();
    for &(pattern, color) in patterns {
        let name = pattern.strip_prefix("minecraft:").unwrap_or(pattern);
        let Some(&(_, code)) = BANNER_PATTERNS.iter().find(|(n, _)| *n == name) else {
            return Err(fail(format!(
                "unknown banner pattern {pattern:?}; use one of {}",
                BANNER_PATTERNS.map(|p| p.0).join(", ")
            )));
        };
        let color_id = dye(color, "banner")?;
        list.push(if data_version >= COMPONENTS {
            compound(vec![
                ("color", Value::String(DYES[color_id].into())),
                ("pattern", Value::String(format!("minecraft:{name}"))),
            ])
        } else {
            compound(vec![
                ("Color", Value::Int(color_id as i32)),
                ("Pattern", Value::String(code.into())),
            ])
        });
    }
    let key = if data_version >= COMPONENTS {
        "patterns"
    } else {
        "Patterns"
    };
    Ok(compound(vec![
        ("id", Value::String("minecraft:banner".into())),
        (key, Value::List(list)),
    ]))
}

/// The position and data of a block entity as a schematic or litematic
/// stores it (`Pos` + `Id`, or `x`/`y`/`z` + `id`), in the form
/// [`World::set_entity`] keeps: no position, `id` in lower case.
pub fn from_file(v: &Value) -> Option<(IVec3, Value)> {
    let Value::Compound(map) = v else { return None };
    let mut out = map.clone();
    let pos = if let Some(Value::IntArray(a)) = out.remove("Pos") {
        if a.len() != 3 {
            return None;
        }
        IVec3::new(a[0], a[1], a[2])
    } else {
        let int = |m: &mut HashMap<String, Value>, k: &str| match m.remove(k) {
            Some(Value::Int(i)) => Some(i),
            _ => None,
        };
        IVec3::new(
            int(&mut out, "x")?,
            int(&mut out, "y")?,
            int(&mut out, "z")?,
        )
    };
    if let Some(id) = out.remove("Id") {
        out.insert("id".into(), id);
    }
    // Sponge v3 nests the data.
    if let Some(Value::Compound(data)) = out.remove("Data") {
        out.extend(data);
    }
    out.contains_key("id")
        .then_some((pos, Value::Compound(out)))
}

/// A litematic tile entity: data plus `x`, `y`, `z` relative to the region.
pub(crate) fn to_litematic(rel: IVec3, v: &Value) -> Value {
    let Value::Compound(map) = v else {
        return v.clone();
    };
    let mut out = map.clone();
    out.insert("x".into(), Value::Int(rel.x));
    out.insert("y".into(), Value::Int(rel.y));
    out.insert("z".into(), Value::Int(rel.z));
    Value::Compound(out)
}

/// A Sponge v2 block entity: data plus `Id` and `Pos` relative to the origin.
pub(crate) fn to_schem(rel: IVec3, v: &Value) -> Value {
    let Value::Compound(map) = v else {
        return v.clone();
    };
    let mut out = map.clone();
    if let Some(id) = out.remove("id") {
        out.insert("Id".into(), id);
    }
    out.insert(
        "Pos".into(),
        Value::IntArray(IntArray::new(vec![rel.x, rel.y, rel.z])),
    );
    Value::Compound(out)
}

/// A chunk's block entity: data plus the absolute `x`, `y`, `z`.
pub(crate) fn to_chunk(at: IVec3, v: &Value) -> Value {
    to_litematic(at, v)
}

fn base_name(block: &str) -> String {
    let id = base_id(block);
    id.strip_prefix("minecraft:").unwrap_or(id).to_string()
}

impl World {
    /// Attaches `nbt` (the block entity without its position) to the block
    /// at `p`. Returns `false`, doing nothing, when `p` is air. The entity
    /// goes away when another block replaces that one.
    pub fn set_entity(&mut self, p: IVec3, nbt: Value) -> bool {
        let block = self.get(p);
        if block.is_air() {
            return false;
        }
        self.entities.insert(p, (block, nbt));
        true
    }

    /// The block entity at `p`, if the block that owns it is still there.
    pub fn entity(&self, p: IVec3) -> Option<&Value> {
        self.entities
            .get(&p)
            .filter(|(block, _)| *block == self.get(p))
            .map(|(_, v)| v)
    }

    /// Every block entity in `region` (all of them for `None`), by position.
    pub fn entities(&self, region: Option<&IBox>) -> Vec<(IVec3, &Value)> {
        let mut list: Vec<(IVec3, &Value)> = self
            .entities
            .iter()
            .filter(|(p, (block, _))| {
                region.is_none_or(|r| r.contains(**p)) && *block == self.get(**p)
            })
            .map(|(p, (_, v))| (*p, v))
            .collect();
        list.sort_unstable_by_key(|(p, _)| (p.x, p.y, p.z));
        list
    }

    pub fn entity_count(&self) -> usize {
        self.entities(None).len()
    }

    /// Forgets entities whose block is gone or was replaced.
    pub(crate) fn prune_entities(&mut self) {
        if self.entities.is_empty() {
            return;
        }
        let stale: Vec<IVec3> = self
            .entities
            .iter()
            .filter(|(p, (block, _))| *block != self.get(**p))
            .map(|(p, _)| *p)
            .collect();
        for p in stale {
            self.entities.remove(&p);
        }
    }

    fn place(&mut self, p: IVec3, block: BlockId, nbt: Value) {
        self.set(p, block);
        self.set_entity(p, nbt);
    }

    /// Puts the sign block `block` (`"oak_sign[rotation=4]"`,
    /// `"oak_wall_sign[facing=north]"`, a hanging sign...) at `p` with
    /// `lines` of text.
    pub fn place_sign(
        &mut self,
        p: IVec3,
        block: &str,
        lines: &[&str],
        glow: bool,
        color: &str,
        data_version: i32,
    ) -> Result<()> {
        let name = base_name(block);
        if !name.ends_with("_sign") {
            return Err(fail(format!(
                "{block:?} is not a sign: use a block such as \"oak_sign[rotation=0]\", \"oak_wall_sign[facing=north]\" or \"oak_hanging_sign\""
            )));
        }
        let nbt = sign(lines, glow, color, name.contains("hanging"), data_version)?;
        let id = BlockId::parse(block)?;
        self.place(p, id, nbt);
        Ok(())
    }

    /// A chest at `p` facing `facing` holding `items` as `(item, count, slot)`.
    pub fn place_chest(
        &mut self,
        p: IVec3,
        facing: &str,
        items: &[(&str, u8, u8)],
        data_version: i32,
    ) -> Result<()> {
        let nbt = container("minecraft:chest", items, data_version)?;
        let id = BlockId::parse(&format!("chest[facing={facing}]"))?;
        self.place(p, id, nbt);
        Ok(())
    }

    /// A barrel at `p` (opening up) holding `items`.
    pub fn place_barrel(
        &mut self,
        p: IVec3,
        items: &[(&str, u8, u8)],
        data_version: i32,
    ) -> Result<()> {
        let nbt = container("minecraft:barrel", items, data_version)?;
        let id = BlockId::parse("barrel[facing=up]")?;
        self.place(p, id, nbt);
        Ok(())
    }

    /// A standing banner of `color` at `p`, turned `rotation` (0 to 15),
    /// with `patterns` as `(pattern, color)` from the bottom layer up.
    pub fn place_banner(
        &mut self,
        p: IVec3,
        color: &str,
        patterns: &[(&str, &str)],
        rotation: u8,
        data_version: i32,
    ) -> Result<()> {
        if rotation > 15 {
            return Err(fail(format!(
                "banner rotation must be 0 to 15, got {rotation}"
            )));
        }
        let c = DYES[dye(color, "banner")?];
        let nbt = banner(patterns, data_version)?;
        let id = BlockId::parse(&format!("{c}_banner[rotation={rotation}]"))?;
        self.place(p, id, nbt);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pattern::Pattern;
    use crate::shape::Cuboid;

    const NEW: i32 = 4671;
    const OLD: i32 = 3463;

    fn get<'a>(v: &'a Value, key: &str) -> &'a Value {
        let Value::Compound(m) = v else {
            panic!("not a compound")
        };
        m.get(key).unwrap_or_else(|| panic!("no {key}"))
    }

    fn text(v: &Value) -> String {
        match v {
            Value::String(s) => s.clone(),
            other => panic!("{other:?}"),
        }
    }

    fn message(v: &Value, i: usize) -> String {
        let Value::List(l) = get(get(v, "front_text"), "messages") else {
            panic!()
        };
        text(&l[i])
    }

    #[test]
    fn sign_text_is_json_before_1_21_5_and_plain_after() {
        let old = sign(&["Hola", "\"mundo\""], false, "black", false, OLD).unwrap();
        assert_eq!(message(&old, 0), "{\"text\":\"Hola\"}");
        assert_eq!(message(&old, 1), "{\"text\":\"\\\"mundo\\\"\"}");
        assert_eq!(message(&old, 3), "{\"text\":\"\"}");
        let new = sign(&["Hola"], true, "red", false, NEW).unwrap();
        assert_eq!(message(&new, 0), "Hola");
        assert_eq!(
            *get(get(&new, "front_text"), "has_glowing_text"),
            Value::Byte(1)
        );
        assert_eq!(text(get(get(&new, "front_text"), "color")), "red");
        assert_eq!(text(get(&new, "id")), "minecraft:sign");
    }

    #[test]
    fn more_than_four_lines_errors() {
        let e = sign(&["a", "b", "c", "d", "e"], false, "black", false, NEW).unwrap_err();
        assert!(e.to_string().contains("4 lines"), "{e}");
    }

    #[test]
    fn line_longer_than_limit_errors() {
        let e = sign(
            &["ok", "this line is far too long"],
            false,
            "black",
            false,
            NEW,
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("line 2") && e.contains("25 characters"), "{e}");
        assert!(sign(&["123456789012345"], false, "black", false, NEW).is_ok());
        assert!(sign(&["1234567890123456"], false, "black", false, NEW).is_err());
        assert!(sign(&["a\nb"], false, "black", false, NEW).is_err());
        assert!(sign(&["a"], false, "mauve", false, NEW).is_err());
    }

    #[test]
    fn sign_on_non_sign_block_errors() {
        let mut w = World::new();
        let e = w
            .place_sign(IVec3::ZERO, "oak_planks", &["hi"], false, "black", NEW)
            .unwrap_err()
            .to_string();
        assert!(e.contains("is not a sign") && e.contains("oak_sign"), "{e}");
        assert_eq!(w.total_blocks(), 0, "nothing was placed");
        assert_eq!(w.entity_count(), 0);
    }

    #[test]
    fn placed_sign_has_block_and_entity() {
        let mut w = World::new();
        let p = IVec3::new(3, 4, 5);
        w.place_sign(
            p,
            "oak_wall_sign[facing=north]",
            &["Pan"],
            false,
            "black",
            NEW,
        )
        .unwrap();
        assert_eq!(&*w.get(p).name(), "minecraft:oak_wall_sign[facing=north]");
        assert_eq!(message(w.entity(p).unwrap(), 0), "Pan");
        w.place_sign(
            IVec3::new(0, 0, 0),
            "oak_hanging_sign",
            &["x"],
            false,
            "black",
            NEW,
        )
        .unwrap();
        assert_eq!(
            text(get(w.entity(IVec3::ZERO).unwrap(), "id")),
            "minecraft:hanging_sign"
        );
    }

    #[test]
    fn set_block_removes_entity() {
        let mut w = World::new();
        let p = IVec3::new(1, 1, 1);
        w.place_sign(p, "oak_sign", &["a"], false, "black", NEW)
            .unwrap();
        assert!(w.entity(p).is_some());
        w.set(p, BlockId::parse("stone").unwrap());
        assert!(w.entity(p).is_none());
        assert_eq!(w.entity_count(), 0);
        // Putting a sign back later does not resurrect the old text.
        w.set(p, BlockId::parse("oak_sign").unwrap());
        assert!(w.entity(p).is_none());
        // Bulk operations drop them too.
        w.place_chest(p, "north", &[("bread", 3, 0)], NEW).unwrap();
        assert!(w.entity(p).is_some());
        w.fill(
            &Cuboid(IBox::new(IVec3::ZERO, IVec3::splat(3))),
            &Pattern::Block(BlockId::parse("stone").unwrap()),
        );
        assert_eq!(w.entities(None).len(), 0);
        w.clear_all();
        assert!(w.entities.is_empty());
    }

    #[test]
    fn sign_element_set_many_keeps_other_entities() {
        let mut w = World::new();
        let (a, b) = (IVec3::new(0, 0, 0), IVec3::new(5, 0, 0));
        w.place_sign(a, "oak_sign", &["a"], false, "black", NEW)
            .unwrap();
        w.place_sign(b, "oak_sign", &["b"], false, "black", NEW)
            .unwrap();
        w.set_many(&[(a, BlockId::parse("stone").unwrap())]);
        assert!(w.entity(a).is_none());
        assert_eq!(message(w.entity(b).unwrap(), 0), "b");
    }

    #[test]
    fn container_items_follow_the_version_format() {
        let items = [("bread", 5, 0), ("minecraft:diamond", 64, 26)];
        let new = container("chest", &items, NEW).unwrap();
        let Value::List(l) = get(&new, "Items") else {
            panic!()
        };
        assert_eq!(*get(&l[0], "count"), Value::Int(5));
        assert_eq!(text(get(&l[1], "id")), "minecraft:diamond");
        assert_eq!(*get(&l[1], "Slot"), Value::Byte(26));
        let old = container("chest", &items, OLD).unwrap();
        let Value::List(l) = get(&old, "Items") else {
            panic!()
        };
        assert_eq!(*get(&l[0], "Count"), Value::Byte(5));
        assert_eq!(text(get(&old, "id")), "minecraft:chest");
    }

    #[test]
    fn container_validates() {
        assert!(container("chest", &[("bread", 1, 27)], NEW).is_err());
        assert!(container("chest", &[("bread", 0, 1)], NEW).is_err());
        assert!(container("chest", &[("bread", 65, 1)], NEW).is_err());
        assert!(container("chest", &[("bread", 1, 1), ("apple", 1, 1)], NEW).is_err());
        assert!(container("chest", &[("Bread!", 1, 1)], NEW).is_err());
        assert!(container("chest", &[], NEW).is_ok());
    }

    #[test]
    fn banner_formats_and_errors() {
        let new = banner(&[("stripe_top", "red")], NEW).unwrap();
        let Value::List(l) = get(&new, "patterns") else {
            panic!()
        };
        assert_eq!(text(get(&l[0], "pattern")), "minecraft:stripe_top");
        assert_eq!(text(get(&l[0], "color")), "red");
        let old = banner(&[("minecraft:creeper", "black")], OLD).unwrap();
        let Value::List(l) = get(&old, "Patterns") else {
            panic!()
        };
        assert_eq!(text(get(&l[0], "Pattern")), "cre");
        assert_eq!(*get(&l[0], "Color"), Value::Int(15));
        assert!(banner(&[("stripey", "red")], NEW).is_err());
        assert!(banner(&[("cross", "purplish")], NEW).is_err());
        let mut w = World::new();
        assert!(w.place_banner(IVec3::ZERO, "red", &[], 16, NEW).is_err());
        w.place_banner(IVec3::ZERO, "light_blue", &[("cross", "white")], 4, NEW)
            .unwrap();
        assert_eq!(
            &*w.get(IVec3::ZERO).name(),
            "minecraft:light_blue_banner[rotation=4]"
        );
    }

    #[test]
    fn file_forms_round_trip() {
        let v = sign(&["hi"], false, "black", false, NEW).unwrap();
        let rel = IVec3::new(2, 3, 4);
        for file in [to_schem(rel, &v), to_litematic(rel, &v), to_chunk(rel, &v)] {
            let (p, back) = from_file(&file).unwrap();
            assert_eq!(p, rel);
            assert_eq!(back, v);
        }
        let schem = to_schem(rel, &v);
        assert!(matches!(get(&schem, "Pos"), Value::IntArray(_)));
        assert_eq!(text(get(&schem, "Id")), "minecraft:sign");
        assert!(from_file(&Value::Int(3)).is_none());
        assert!(from_file(&compound(vec![("x", Value::Int(1))])).is_none());
    }

    fn shop() -> World {
        let mut w = World::new();
        w.fill(
            &Cuboid(IBox::new(IVec3::new(0, 0, 0), IVec3::new(4, 0, 4))),
            &Pattern::Block(BlockId::parse("stone").unwrap()),
        );
        w.place_sign(
            IVec3::new(1, 1, 1),
            "oak_sign[rotation=4]",
            &["Tienda", "de pan"],
            false,
            "black",
            NEW,
        )
        .unwrap();
        w.place_chest(IVec3::new(3, 1, 2), "west", &[("bread", 9, 4)], NEW)
            .unwrap();
        w
    }

    #[test]
    fn template_copy_paste_keeps_entities() {
        let w = shop();
        let t = w.copy_region(IBox::new(IVec3::ZERO, IVec3::new(4, 1, 4)), IVec3::ZERO);
        let mut dest = World::new();
        dest.paste(
            &t,
            IVec3::new(100, 10, 100),
            crate::orient::Orient::default(),
            crate::template::PasteMode::Replace,
        );
        let p = IVec3::new(101, 11, 101);
        assert_eq!(message(dest.entity(p).unwrap(), 0), "Tienda");
        assert!(dest.entity(IVec3::new(103, 11, 102)).is_some());
        // Turned: the sign's text goes where its block goes.
        let mut turned = World::new();
        turned.paste(
            &t,
            IVec3::ZERO,
            crate::orient::Orient::turned(90).unwrap(),
            crate::template::PasteMode::Replace,
        );
        let signs: Vec<_> = turned
            .entities(None)
            .into_iter()
            .filter(|(_, v)| text(get(v, "id")) == "minecraft:sign")
            .collect();
        assert_eq!(signs.len(), 1);
        assert!(!turned.get(signs[0].0).is_air());
        // Copying only part of the world copies only its entities.
        let part = w.copy_region(IBox::new(IVec3::ZERO, IVec3::new(2, 1, 2)), IVec3::ZERO);
        assert_eq!(part.cells().entity_count(), 1);
    }

    #[test]
    fn litematic_and_schem_roundtrip_keep_entities() {
        use cantera_core::{version::find, NoReport};
        let dir = tempfile::tempdir().unwrap();
        let w = shop();
        let mc = find("1.21.11").unwrap();
        for ext in ["litematic", "schem"] {
            let path = dir.path().join(format!("shop.{ext}"));
            w.save(&path, mc, None, &NoReport).unwrap();
            let t = crate::template::Template::load(&path, IVec3::ZERO).unwrap();
            let cells = t.cells();
            let sign = cells
                .entity(IVec3::new(1, 1, 1))
                .unwrap_or_else(|| panic!("{ext}"));
            assert_eq!(message(sign, 0), "Tienda", "{ext}");
            assert_eq!(message(sign, 1), "de pan", "{ext}");
            assert_eq!(text(get(sign, "id")), "minecraft:sign");
            let chest = cells.entity(IVec3::new(3, 1, 2)).unwrap();
            assert_eq!(chest, w.entity(IVec3::new(3, 1, 2)).unwrap(), "{ext}");
        }
    }

    #[test]
    fn saves_are_byte_identical_with_entities() {
        use cantera_core::{version::find, NoReport};
        let dir = tempfile::tempdir().unwrap();
        let mc = find("1.21.11").unwrap();
        let bytes = |n: &str| {
            let path = dir.path().join(n);
            shop().save(&path, mc, None, &NoReport).unwrap();
            let raw = std::fs::read(&path).unwrap();
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut flate2::read::MultiGzDecoder::new(&raw[..]), &mut out)
                .unwrap();
            out
        };
        // Litematic carries a timestamp; the schematic is the stable one.
        assert_eq!(bytes("a.schem"), bytes("b.schem"));
    }
}
