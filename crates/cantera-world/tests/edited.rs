use cantera_world::{BlockId, EditKind, EditedWorld, IBox, IVec3, World, WorldEditStack};
use std::collections::{HashMap, HashSet};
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
    fn pos(&mut self, r: i32) -> IVec3 {
        IVec3::new(self.range(-r, r), self.range(-r, r), self.range(-r, r))
    }
}

fn block(name: &str) -> BlockId {
    BlockId::parse(name).unwrap()
}

fn random_base(rng: &mut XorShift) -> World {
    let ids = [block("stone"), block("dirt"), block("glass")];
    let mut w = World::new();
    for _ in 0..20_000 {
        let p = rng.pos(40);
        w.set(p, ids[(rng.next() % 3) as usize]);
    }
    w
}

fn palette() -> [BlockId; 5] {
    [
        block("stone"),
        block("dirt"),
        block("glass"),
        BlockId::AIR,
        block("oak_planks"),
    ]
}

/// Applies 500 random edits to `ew` through `stack`, mirroring them in
/// `reference` (the shown block per edited cell); returns the cells touched.
fn random_edits(
    rng: &mut XorShift,
    ew: &mut EditedWorld,
    stack: &mut WorldEditStack,
    reference: &mut HashMap<IVec3, BlockId>,
    mut after_each: impl FnMut(&EditedWorld, &HashMap<IVec3, BlockId>, &[IVec3], &mut XorShift),
) -> HashSet<IVec3> {
    let ids = palette();
    let mut touched = HashSet::new();
    for _ in 0..500 {
        let b = ids[(rng.next() % 5) as usize];
        let cells: Vec<IVec3> = if rng.next().is_multiple_of(2) {
            let n = rng.range(1, 50);
            let cells: Vec<(IVec3, BlockId)> = (0..n)
                .map(|_| (rng.pos(45), ids[(rng.next() % 5) as usize]))
                .collect();
            let e = ew.plan_set(EditKind::Paint, &cells);
            stack.push(ew, e);
            for &(p, id) in &cells {
                reference.insert(p, id);
            }
            cells.iter().map(|c| c.0).collect()
        } else {
            let a = rng.pos(45);
            let s = IVec3::new(rng.range(0, 20), rng.range(0, 20), rng.range(0, 20));
            let region = IBox::new(a, a + s);
            let e = ew.plan_fill(EditKind::Region, region, b);
            stack.push(ew, e);
            let mut cells = Vec::new();
            for x in region.min.x..=region.max.x {
                for y in region.min.y..=region.max.y {
                    for z in region.min.z..=region.max.z {
                        let p = IVec3::new(x, y, z);
                        reference.insert(p, b);
                        cells.push(p);
                    }
                }
            }
            cells
        };
        after_each(ew, reference, &cells, rng);
        touched.extend(cells);
    }
    touched
}

fn shown(base: &World, reference: &HashMap<IVec3, BlockId>, p: IVec3) -> BlockId {
    reference.get(&p).copied().unwrap_or_else(|| base.get(p))
}

#[test]
fn random_edits_match_reference() {
    let mut rng = XorShift(0x5EED_1234_ABCD_0001);
    let base = Arc::new(random_base(&mut rng));
    let mut ew = EditedWorld::new(base.clone());
    let mut stack = WorldEditStack::new(usize::MAX);
    let mut reference = HashMap::new();
    let check_base = base.clone();
    let touched = random_edits(
        &mut rng,
        &mut ew,
        &mut stack,
        &mut reference,
        |ew, reference, cells, rng| {
            for &p in cells {
                assert_eq!(ew.get(p), shown(&check_base, reference, p), "{p}");
            }
            for _ in 0..1000 {
                let p = rng.pos(50);
                assert_eq!(ew.get(p), shown(&check_base, reference, p), "{p}");
            }
        },
    );
    assert!(ew.edit_count() > 0);
    while stack.undo(&mut ew) {}
    assert_eq!(ew.edit_count(), 0);
    for &p in &touched {
        assert_eq!(ew.get(p), base.get(p), "{p}");
        assert_eq!(ew.edit_at(p), None, "{p}");
    }
}

#[test]
fn air_is_an_edit() {
    let mut base = World::new();
    base.set(IVec3::ZERO, block("stone"));
    let mut ew = EditedWorld::new(Arc::new(base));
    let e = ew.plan_set(EditKind::Remove, &[(IVec3::ZERO, BlockId::AIR)]);
    ew.apply(&e);
    assert_eq!(ew.get(IVec3::ZERO), BlockId::AIR);
    assert_eq!(ew.edit_at(IVec3::ZERO), Some(BlockId::AIR));
    assert_eq!(ew.edit_count(), 1);
    ew.revert(&e);
    assert_eq!(ew.get(IVec3::ZERO), block("stone"));
    assert_eq!(ew.edit_count(), 0);
}

#[test]
fn plan_set_drops_no_ops_and_keeps_the_last_duplicate() {
    let mut base = World::new();
    base.set(IVec3::ZERO, block("stone"));
    let ew = EditedWorld::new(Arc::new(base));
    let p = IVec3::new(5, 0, 0);
    let e = ew.plan_set(
        EditKind::Paint,
        &[
            (IVec3::ZERO, block("stone")),
            (p, block("dirt")),
            (p, block("glass")),
            (IVec3::new(9, 9, 9), block("dirt")),
            (IVec3::new(9, 9, 9), BlockId::AIR),
        ],
    );
    assert_eq!(e.changes.len(), 1, "{:?}", e.changes);
    let mut ew = ew;
    ew.apply(&e);
    assert_eq!(ew.get(p), block("glass"));
}

#[test]
fn rebase_keeps_layer() {
    let mut a = World::new();
    a.set(IVec3::new(1, 2, 3), block("stone"));
    a.set(IVec3::new(4, 4, 4), block("stone"));
    let mut ew = EditedWorld::new(Arc::new(a));
    let e = ew.plan_set(EditKind::Paint, &[(IVec3::new(1, 2, 3), block("glass"))]);
    ew.apply(&e);
    let mut b = World::new();
    b.set(IVec3::new(1, 2, 3), block("dirt"));
    b.set(IVec3::new(7, 7, 7), block("dirt"));
    ew.rebase(Arc::new(b));
    assert_eq!(ew.get(IVec3::new(1, 2, 3)), block("glass"));
    assert_eq!(ew.get(IVec3::new(7, 7, 7)), block("dirt"));
    assert_eq!(ew.get(IVec3::new(4, 4, 4)), BlockId::AIR);
}

#[test]
fn materialize_matches_get() {
    let mut rng = XorShift(0xC0FF_EE00_1234_5678);
    let base = Arc::new(random_base(&mut rng));
    let mut ew = EditedWorld::new(base);
    let mut stack = WorldEditStack::new(usize::MAX);
    let mut reference = HashMap::new();
    random_edits(
        &mut rng,
        &mut ew,
        &mut stack,
        &mut reference,
        |_, _, _, _| {},
    );
    let m = ew.materialize();
    let r = 66;
    for x in -r..=r {
        for y in -r..=r {
            for z in -r..=r {
                let p = IVec3::new(x, y, z);
                assert_eq!(m.get(p), ew.get(p), "{p}");
            }
        }
    }
    assert_eq!(m.counts(), ew.counts());
    let mut buf = [BlockId::AIR; 4096];
    let mut keys = ew.section_keys();
    keys.sort_by_key(|k| k.to_array());
    keys.dedup();
    assert_eq!(keys.len(), ew.section_keys().len(), "keys are unique");
    for key in keys {
        let any = ew.read_section(key, &mut buf);
        for (i, &b) in buf.iter().enumerate() {
            let i = i as i32;
            let p = key * 16 + IVec3::new(i % 16, i / 256, (i / 16) % 16);
            assert_eq!(b, ew.get(p), "{p}");
        }
        assert_eq!(any, buf.iter().any(|b| !b.is_air()), "{key}");
    }
}

#[test]
fn big_fill_is_cheap() {
    let mut ew = EditedWorld::new(Arc::new(World::new()));
    let stone = block("stone");
    let region = IBox::new(IVec3::ZERO, IVec3::new(399, 249, 99));
    let e = ew.plan_fill(EditKind::Region, region, stone);
    assert!(e.bytes() < 1 << 20, "{}", e.bytes());
    ew.apply(&e);
    assert_eq!(ew.edit_count(), 10_000_000);
    assert_eq!(ew.materialize().counts(), vec![(stone, 10_000_000)]);
    assert_eq!(ew.counts(), vec![(stone, 10_000_000)]);
    ew.revert(&e);
    assert_eq!(ew.edit_count(), 0);
}

#[test]
fn undo_limit_drops_oldest() {
    let mut ew = EditedWorld::new(Arc::new(World::new()));
    let one = ew.plan_set(EditKind::Place, &[(IVec3::ZERO, block("stone"))]);
    let mut stack = WorldEditStack::new(one.bytes() * 3);
    let mut trimmed = false;
    for x in 0..5 {
        let e = ew.plan_set(EditKind::Place, &[(IVec3::new(x, 0, 0), block("stone"))]);
        trimmed |= stack.push(&mut ew, e);
    }
    assert!(trimmed);
    assert!(stack.len() < 5);
    while stack.undo(&mut ew) {}
    assert_eq!(ew.edit_at(IVec3::ZERO), Some(block("stone")));
    assert_eq!(ew.edit_at(IVec3::new(4, 0, 0)), None);
    assert!(stack.redo(&mut ew));
    assert!(stack.next_redo().is_some());
}

#[test]
fn plan_replace_matches_get() {
    let mut rng = XorShift(0xABCD_EF01_2345_6789);
    let base = Arc::new(random_base(&mut rng));
    let mut ew = EditedWorld::new(base);
    let mut stack = WorldEditStack::new(usize::MAX);
    let mut reference = HashMap::new();
    random_edits(
        &mut rng,
        &mut ew,
        &mut stack,
        &mut reference,
        |_, _, _, _| {},
    );
    let before = ew.clone();
    let (dirt, gold) = (block("dirt"), block("gold_block"));
    let region = IBox::new(IVec3::new(-30, -10, -20), IVec3::new(25, 30, 17));
    let e = ew.plan_replace(Some(region), dirt, gold);
    stack.push(&mut ew, e);
    let r = 60;
    for x in -r..=r {
        for y in -r..=r {
            for z in -r..=r {
                let p = IVec3::new(x, y, z);
                let old = before.get(p);
                let want = if old == dirt && region.contains(p) {
                    gold
                } else {
                    old
                };
                assert_eq!(ew.get(p), want, "{p}");
            }
        }
    }
    stack.undo(&mut ew);
    assert_eq!(ew.edits(), before.edits());
}

#[test]
fn bounds_cover_the_base_and_the_non_air_edits() {
    let mut base = World::new();
    base.set(IVec3::new(-3, 0, 2), block("stone"));
    let mut w = EditedWorld::new(Arc::new(base));
    assert_eq!(
        w.bounds(),
        Some(IBox::new(IVec3::new(-3, 0, 2), IVec3::new(-3, 0, 2)))
    );
    let e = w.plan_set(
        EditKind::Place,
        &[
            (IVec3::new(40, -60, 2), block("dirt")),
            (IVec3::new(90, 0, 0), BlockId::AIR),
        ],
    );
    w.apply(&e);
    assert_eq!(
        w.bounds(),
        Some(IBox::new(IVec3::new(-3, -60, 2), IVec3::new(40, 0, 2)))
    );
    let e = w.plan_fill(
        EditKind::Region,
        IBox::new(IVec3::splat(100), IVec3::splat(131)),
        block("glass"),
    );
    w.apply(&e);
    assert_eq!(w.bounds().unwrap().max, IVec3::splat(131));
    assert_eq!(EditedWorld::new(Arc::new(World::new())).bounds(), None);
}

#[test]
fn intern_keeps_modded_ids() {
    let b = BlockId::intern(" Foo:Baz ");
    assert_eq!(&*b.name(), "foo:baz");
    assert_eq!(BlockId::intern("stone"), block("stone"));
}
