//! The performance targets of the plan: `fill` of 100 million blocks under
//! a second, export of 100 million blocks under ten.

use cantera_core::version::find;
use cantera_world::{
    mix, write_litematic, write_schem, BlockId, Cuboid, Ellipsoid, IBox, IVec3, Pattern, World,
};
use criterion::{criterion_group, criterion_main, Criterion};
use std::time::Duration;

fn block(name: &str) -> BlockId {
    BlockId::parse(name).unwrap()
}

/// 1000 × 100 × 1000: one hundred million blocks.
fn big_box() -> Cuboid {
    Cuboid(IBox::new(IVec3::ZERO, IVec3::new(999, 99, 999)))
}

fn stone_mix() -> Pattern {
    mix(
        &[
            (block("stone"), 70),
            (block("andesite"), 20),
            (block("cobblestone"), 10),
        ],
        7,
    )
    .unwrap()
}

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

fn benches(c: &mut Criterion) {
    let stone = Pattern::Block(block("stone"));
    c.bench_function("fill_cuboid_100m", |b| {
        b.iter(|| {
            let mut w = World::new();
            w.fill(&big_box(), &stone);
            w
        })
    });
    c.bench_function("fill_mix_100m", |b| {
        b.iter(|| {
            let mut w = World::new();
            w.fill(&big_box(), &stone_mix());
            w
        })
    });
    c.bench_function("spheres_10k", |b| {
        b.iter(|| {
            let mut w = World::new();
            let mut rng = XorShift(99);
            let pat = stone_mix();
            for _ in 0..10_000 {
                let center = IVec3::new(rng.range(0, 1999), rng.range(0, 383), rng.range(0, 1999));
                let r = rng.range(4, 12) as f64;
                w.fill(&Ellipsoid::sphere(center, r), &pat);
            }
            w
        })
    });
    c.bench_function("set_many_1m_random", |b| {
        let mut rng = XorShift(5);
        let ids = [block("stone"), block("dirt"), block("glass")];
        let cells: Vec<(IVec3, BlockId)> = (0..1_000_000)
            .map(|_| {
                let p = IVec3::new(rng.range(0, 999), rng.range(0, 99), rng.range(0, 999));
                (p, ids[(rng.next() % 3) as usize])
            })
            .collect();
        b.iter(|| {
            let mut w = World::new();
            w.set_many(&cells);
            w
        })
    });
    let mut mixed = World::new();
    mixed.fill(&big_box(), &stone_mix());
    c.bench_function("replace_100m", |b| {
        b.iter(|| {
            let mut w = mixed.clone();
            w.replace(&big_box(), block("stone"), &Pattern::Block(block("glass")));
            w
        })
    });
    let region = big_box().0;
    let mc = find("1.21.11").unwrap();
    c.bench_function("export_litematic_100m", |b| {
        b.iter(|| write_litematic(&mixed, &region, mc, "bench", std::io::sink()).unwrap())
    });
    c.bench_function("export_schem_100m", |b| {
        b.iter(|| write_schem(&mixed, &region, mc.data_version, std::io::sink()).unwrap())
    });
}

criterion_group! {
    name = world;
    config = Criterion::default().sample_size(10).measurement_time(Duration::from_secs(20));
    targets = benches
}
criterion_main!(world);
