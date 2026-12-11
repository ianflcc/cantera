//! Phase 1 acceptance: a 2000×384×2000 world with ground and 10 000
//! spheres fits in 500 MB, and a sub-region saves to both formats and reads
//! back with the same blocks. Slow; run with
//! `cargo test -p cantera-world --release -- --ignored big_world`.

use cantera_core::version::find;
use cantera_core::NoReport;
use cantera_world::{mix, BlockId, Cuboid, Ellipsoid, IBox, IVec3, World};
use std::time::Instant;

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

#[test]
#[ignore]
fn big_world() {
    let start = Instant::now();
    let mut w = World::new();
    let ground = mix(
        &[
            (block("grass_block"), 6),
            (block("dirt"), 3),
            (block("coarse_dirt"), 1),
        ],
        1,
    )
    .unwrap();
    w.fill(
        &Cuboid(IBox::new(IVec3::ZERO, IVec3::new(1999, 3, 1999))),
        &ground,
    );
    let ground_time = start.elapsed();

    let rock = mix(
        &[
            (block("stone"), 5),
            (block("andesite"), 3),
            (block("tuff"), 2),
        ],
        2,
    )
    .unwrap();
    let mut rng = XorShift(2026);
    for _ in 0..10_000 {
        // Whole spheres only, so the world stays inside 2000×384×2000.
        let r = rng.range(4, 12);
        let center = IVec3::new(
            rng.range(r, 1999 - r),
            rng.range(r, 383 - r),
            rng.range(r, 1999 - r),
        );
        w.fill(&Ellipsoid::sphere(center, r as f64), &rock);
    }
    let build_time = start.elapsed();

    let bounds = w.bounds().unwrap();
    assert!(IBox::new(IVec3::ZERO, IVec3::new(1999, 383, 1999)).intersect(&bounds) == Some(bounds));
    let memory = w.memory_bytes();
    println!(
        "ground {ground_time:.2?}, spheres {:.2?}, {:.1} MB, {} blocks",
        build_time - ground_time,
        memory as f64 / (1 << 20) as f64,
        w.total_blocks()
    );
    assert!(memory < 500 * 1024 * 1024, "{memory} bytes");

    let dir = tempfile::tempdir().unwrap();
    let mc = find("1.21.11").unwrap();
    let region = IBox::new(IVec3::ZERO, IVec3::new(299, 119, 299));
    let mut read_counts = Vec::new();
    for name in ["sub.litematic", "sub.schem"] {
        let path = dir.path().join(name);
        let t = Instant::now();
        let summary = w.save(&path, mc, Some(region), &NoReport).unwrap();
        let saved = t.elapsed();
        let read = cantera_core::import::read_file(&path).unwrap();
        println!(
            "{name}: saved in {saved:.2?}, {} bytes, {} blocks",
            std::fs::metadata(&path).unwrap().len(),
            summary.total_blocks
        );
        assert_eq!(read.grid.counts(), summary.counts, "{name}");
        read_counts.push(read.grid.counts());
    }
    assert_eq!(read_counts[0], read_counts[1]);
    println!("total {:.2?}", start.elapsed());
}
