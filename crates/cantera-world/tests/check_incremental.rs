use cantera_world::{BlockId, CheckOptions, IVec3, Issue, IssueKind, World};
use rustc_hash::FxHashMap;
use std::sync::atomic::AtomicBool;

type Row = (IssueKind, Option<[i32; 3]>, Option<BlockId>, String);

struct Rng(u64);

impl Rng {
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

const BLOCKS: &[&str] = &[
    "air",
    "stone",
    "stone",
    "oak_planks",
    "tuff_bricks",
    "torch",
    "wall_torch[facing=north]",
    "wall_torch[facing=east]",
    "lantern[hanging=true]",
    "lantern[hanging=false]",
    "poppy",
    "white_carpet",
    "tall_grass[half=lower]",
    "tall_grass[half=upper]",
    "oak_door[half=lower,facing=south]",
    "oak_door[half=upper,facing=south]",
    "red_bed[part=foot,facing=east]",
    "red_bed[part=head,facing=east]",
    "red_bed[part=head,facing=north]",
    "water",
    "lava",
    "ladder[facing=west]",
];

fn ids() -> Vec<BlockId> {
    BLOCKS.iter().map(|b| BlockId::parse(b).unwrap()).collect()
}

/// A patchy floor across several sections with random blocks over it,
/// including whole doors, beds and tall plants next to broken ones.
fn random_world(seed: u64) -> World {
    let ids = ids();
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut w = World::new();
    let stone = BlockId::parse("stone").unwrap();
    for x in -20..20 {
        for z in -20..20 {
            if !rng.next().is_multiple_of(5) {
                w.set(IVec3::new(x, -1, z), stone);
            }
        }
    }
    for _ in 0..600 {
        let p = IVec3::new(rng.range(-20, 19), rng.range(-1, 20), rng.range(-20, 19));
        w.set(p, ids[rng.next() as usize % ids.len()]);
    }
    for _ in 0..20 {
        let p = IVec3::new(rng.range(-20, 19), 0, rng.range(-20, 18));
        w.set(p, ids[14]);
        w.set(p + IVec3::Y, ids[15]);
        let q = p + IVec3::new(0, 4, 0);
        w.set(q, ids[16]);
        w.set(q + IVec3::X, ids[17]);
    }
    w
}

fn opts() -> CheckOptions {
    CheckOptions {
        floating: true,
        ground: None,
        limit: usize::MAX,
        data_version: cantera_core::version::find("1.20").unwrap().data_version,
    }
}

fn rows<'a>(issues: impl IntoIterator<Item = &'a Issue>) -> Vec<Row> {
    let mut out: Vec<Row> = issues
        .into_iter()
        .map(|i| {
            (
                i.kind,
                i.pos.map(|p| p.to_array()),
                i.block,
                i.message.clone(),
            )
        })
        .collect();
    out.sort_by(|a, b| (a.0, a.1, &a.3).cmp(&(b.0, b.1, &b.3)));
    out
}

fn all_sections(w: &World) -> FxHashMap<IVec3, Vec<Row>> {
    w.check_sections(&w.section_keys(), &opts())
        .into_iter()
        .map(|(k, v)| (k, rows(&v)))
        .collect()
}

#[test]
fn sections_union_equals_full_check() {
    let never = AtomicBool::new(false);
    for seed in 0..50 {
        let w = random_world(seed);
        let bounds = w.bounds().unwrap();
        let o = opts();
        let full = w.check(bounds, &o);
        let mut parts: Vec<Issue> = w
            .check_sections(&w.section_keys(), &o)
            .into_iter()
            .flat_map(|(_, v)| v)
            .collect();
        parts.extend(w.check_too_new(&o));
        parts.extend(w.check_floating(bounds, &o, &never).unwrap().unwrap());
        assert_eq!(rows(&parts), rows(&full.issues), "seed {seed}");
        assert!(full.issues.iter().any(|i| i.kind == IssueKind::TooNew));
        assert!(full.issues.iter().any(|i| i.kind == IssueKind::Unsupported));
    }
}

#[test]
fn check_sections_answers_every_key_once() {
    let w = random_world(7);
    let mut keys = w.section_keys();
    keys.push(IVec3::new(50, 50, 50));
    let got: Vec<IVec3> = w
        .check_sections(&keys, &opts())
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(got, keys);
}

#[test]
fn incremental_matches_full() {
    let ids = ids();
    let mut w = random_world(99);
    let mut cache = all_sections(&w);
    let mut rng = Rng(12345);
    for step in 0..100 {
        let mut touched = Vec::new();
        for _ in 0..rng.range(1, 6) {
            let p = IVec3::new(rng.range(-20, 19), rng.range(-1, 20), rng.range(-20, 19));
            w.set(p, ids[rng.next() as usize % ids.len()]);
            touched.push(p.div_euclid(IVec3::splat(16)));
        }
        let mut keys = Vec::new();
        for k in touched {
            keys.push(k);
            for d in [IVec3::X, IVec3::Y, IVec3::Z] {
                keys.push(k + d);
                keys.push(k - d);
            }
        }
        keys.sort_unstable_by_key(|k| k.to_array());
        keys.dedup();
        for (k, v) in w.check_sections(&keys, &opts()) {
            cache.insert(k, rows(&v));
        }
        let fresh = all_sections(&w);
        let nonempty = |m: &FxHashMap<IVec3, Vec<Row>>| {
            let mut v: Vec<_> = m
                .iter()
                .filter(|(_, r)| !r.is_empty())
                .map(|(k, r)| (k.to_array(), r.clone()))
                .collect();
            v.sort();
            v
        };
        assert_eq!(nonempty(&cache), nonempty(&fresh), "step {step}");
    }
}

#[test]
fn floating_cancels() {
    let w = random_world(3);
    let cancel = AtomicBool::new(true);
    assert!(w
        .check_floating(w.bounds().unwrap(), &opts(), &cancel)
        .is_none());
}

#[test]
fn floating_over_the_limit_is_a_note() {
    let mut w = World::new();
    let stone = BlockId::parse("stone").unwrap();
    w.set(IVec3::ZERO, stone);
    w.set(IVec3::splat(1000), stone);
    let never = AtomicBool::new(false);
    let note = w
        .check_floating(w.bounds().unwrap(), &opts(), &never)
        .unwrap()
        .unwrap_err();
    assert!(note.starts_with("floating: skipped"), "{note}");
}
