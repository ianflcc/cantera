use cantera_world::{
    decode_delta, decode_known, encode_delta, encode_known, BlockId, Delta, EditedWorld, IVec3,
    Known, World,
};
use std::sync::Arc;

struct XorShift(u64);
impl XorShift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() % (hi - lo + 1) as u64) as i32
    }
}

fn block(name: &str) -> BlockId {
    BlockId::parse(name).unwrap()
}

const NAMES: [&str; 20] = [
    "stone",
    "dirt",
    "glass",
    "oak_planks",
    "cobblestone",
    "bricks",
    "oak_log",
    "spruce_planks",
    "birch_planks",
    "sandstone",
    "red_wool",
    "white_wool",
    "blue_wool",
    "gold_block",
    "iron_block",
    "glowstone",
    "bookshelf",
    "oak_stairs[facing=east]",
    "stone_bricks",
    "terracotta",
];

/// A village-like world: hollow houses of random blocks on a stone floor.
fn village(seed: u64) -> World {
    let ids: Vec<BlockId> = NAMES.iter().map(|n| block(n)).collect();
    let mut rng = XorShift(seed);
    let mut w = World::new();
    for x in -40..40 {
        for z in -40..40 {
            w.set(IVec3::new(x, -1, z), ids[0]);
        }
    }
    for _ in 0..25 {
        let (x0, z0) = (rng.range(-40, 30), rng.range(-40, 30));
        let (sx, sy, sz) = (rng.range(3, 9), rng.range(3, 7), rng.range(3, 9));
        let wall = ids[(rng.next() % 20) as usize];
        let roof = ids[(rng.next() % 20) as usize];
        for x in x0..=x0 + sx {
            for y in 0..=sy {
                for z in z0..=z0 + sz {
                    let edge = x == x0 || x == x0 + sx || z == z0 || z == z0 + sz;
                    if y == sy {
                        w.set(IVec3::new(x, y, z), roof);
                    } else if edge {
                        w.set(IVec3::new(x, y, z), wall);
                    }
                }
            }
        }
    }
    w
}

fn roundtrip(d: &Delta) -> Delta {
    let mut bytes = Vec::new();
    encode_delta(d, &mut bytes);
    decode_delta(&bytes).unwrap()
}

#[test]
fn roundtrip_keeps_fingerprint() {
    let w = village(0x1234_5678_9ABC_DEF0);
    let d = w.delta_since(&Known::default());
    assert!(d.changed.len() > 10);
    assert!(d.removed.is_empty());
    let back = roundtrip(&d);
    assert_eq!(back.changed.len(), d.changed.len());
    let mut copy = World::new();
    let touched = copy.apply_delta(&back).unwrap();
    assert_eq!(touched.len(), d.changed.len());
    assert_eq!(copy.fingerprint(), w.fingerprint());
    // The copy's hashes are the sender's, so the next delta is empty.
    let known = copy.section_hashes();
    let mut bytes = Vec::new();
    encode_known(&known, &mut bytes);
    let known = decode_known(&bytes).unwrap();
    assert_eq!(known, copy.section_hashes());
    let again = w.delta_since(&known);
    assert!(again.changed.is_empty() && again.removed.is_empty());
}

#[test]
fn known_equal_means_empty() {
    let w = village(7);
    let d = w.delta_since(&w.section_hashes());
    assert!(d.changed.is_empty());
    assert!(d.removed.is_empty());
}

#[test]
fn one_block_one_section() {
    let mut w = village(8);
    let known = w.section_hashes();
    let p = IVec3::new(3, 40, -5);
    w.set(p, block("gold_block"));
    let d = w.delta_since(&known);
    assert_eq!(d.changed.len(), 1);
    assert_eq!(d.changed[0].key, IVec3::new(0, 2, -1));
    assert!(d.removed.is_empty());
}

#[test]
fn removed_section_listed() {
    let mut w = World::new();
    w.set(IVec3::new(1, 1, 1), block("stone"));
    w.set(IVec3::new(20, 1, 1), block("stone"));
    let known = w.section_hashes();
    w.set(IVec3::new(1, 1, 1), BlockId::AIR);
    let d = w.delta_since(&known);
    assert_eq!(d.removed, vec![IVec3::ZERO]);
    assert!(d.changed.is_empty());
    let mut copy = World::new();
    copy.apply_delta(&w.delta_since(&Known::default())).unwrap();
    assert_eq!(copy.section_count(), 1);
}

/// A destination with some blocks, and a two-section delta whose second
/// section has three palette entries at two bits.
fn bad_setup() -> (World, Delta) {
    let mut dst = World::new();
    dst.set(IVec3::new(2, 2, 2), block("glass"));
    let mut src = World::new();
    src.set(IVec3::new(-30, 0, 0), block("dirt"));
    src.set(IVec3::new(0, 0, 0), block("stone"));
    src.set(IVec3::new(1, 0, 0), block("dirt"));
    let mut d = src.delta_since(&Known::default());
    d.changed.sort_by_key(|s| s.key.x);
    assert_eq!(d.changed[1].palette.len(), 3);
    assert_eq!(d.changed[1].bits, 2);
    (dst, d)
}

#[test]
fn bad_delta_leaves_world_untouched() {
    type Break = fn(&mut Delta);
    let cases: [(&str, Break); 4] = [
        ("bits 3", |d| d.changed[1].bits = 3),
        ("short data", |d| {
            d.changed[1].data.pop();
        }),
        ("index outside the palette", |d| {
            d.changed[1].data[0] = u64::MAX
        }),
        ("unknown block", |d| {
            d.changed[1].palette[1] = Arc::from("minecraft:not_a_real_block")
        }),
    ];
    for (what, break_it) in cases {
        let (mut dst, mut d) = bad_setup();
        let before = dst.fingerprint();
        break_it(&mut d);
        let d = roundtrip(&d);
        assert!(dst.apply_delta(&d).is_err(), "{what}");
        assert_eq!(dst.fingerprint(), before, "{what}");
        assert!(dst.take_dirty().len() <= 1, "{what}");
    }
    let (_, d) = bad_setup();
    let mut bytes = Vec::new();
    encode_delta(&d, &mut bytes);
    assert!(decode_delta(&bytes[..bytes.len() / 2]).is_err());
    bytes.push(0);
    assert!(decode_delta(&bytes).is_err(), "trailing bytes");
}

#[test]
fn palette_by_name_not_id() {
    let (stone, dirt) = (block("stone"), block("dirt"));
    let mut a = World::new();
    let mut b = World::new();
    for x in 0..16 {
        a.set(IVec3::new(x, 0, 0), if x % 2 == 0 { stone } else { dirt });
    }
    // B holds other blocks in another palette order.
    for x in (0..16).rev() {
        b.set(
            IVec3::new(x, 0, 0),
            if x % 3 == 0 { dirt } else { block("glass") },
        );
    }
    let d = roundtrip(&a.delta_since(&b.section_hashes()));
    assert_eq!(d.changed.len(), 1);
    assert!(d.changed[0]
        .palette
        .iter()
        .any(|n| &**n == "minecraft:stone"));
    b.apply_delta(&d).unwrap();
    assert_eq!(b.fingerprint(), a.fingerprint());
    assert_eq!(b.section_hashes(), a.section_hashes());
}

#[test]
fn decode_huge_count_is_error() {
    let mut bytes = u32::MAX.to_le_bytes().to_vec();
    bytes.extend([0u8; 10]);
    assert!(decode_delta(&bytes).is_err());
    assert!(decode_known(&bytes).is_err());
}

#[test]
fn edited_world_takes_base_delta() {
    let src = village(9);
    let mut ew = EditedWorld::new(Arc::new(World::new()));
    let e = ew.plan_set(
        cantera_world::EditKind::Place,
        &[(IVec3::new(0, 100, 0), block("glass"))],
    );
    ew.apply(&e);
    let keys = ew
        .apply_base_delta(&src.delta_since(&Known::default()))
        .unwrap();
    assert!(!keys.is_empty());
    assert_eq!(ew.base().fingerprint(), src.fingerprint());
    assert_eq!(ew.get(IVec3::new(0, 100, 0)), block("glass"));
}
