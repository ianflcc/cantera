//! Bulk edits: every operation collects the sections it touches and
//! processes them in parallel, with O(1) paths for fully covered sections.

use crate::block::BlockId;
use crate::geom::{local, IBox};
use crate::pattern::Pattern;
use crate::section::Section;
use crate::shape::{Coverage, Cuboid, Shape};
use crate::world::World;
use glam::IVec3;

/// Calls `f` for every block of `b`, X fastest.
fn each(b: &IBox, mut f: impl FnMut(IVec3)) {
    for y in b.min.y..=b.max.y {
        for z in b.min.z..=b.max.z {
            for x in b.min.x..=b.max.x {
                f(IVec3::new(x, y, z));
            }
        }
    }
}

/// The blocks of a 3D Bresenham line, both ends included.
pub(crate) fn line_points(a: IVec3, b: IVec3) -> Vec<IVec3> {
    let d = (b - a).abs();
    let step = (b - a).signum();
    let n = d.max_element();
    let mut p = a;
    let mut out = Vec::with_capacity(n as usize + 1);
    out.push(p);
    // Each axis advances when its accumulated share of the major axis
    // reaches half a step; the major axis advances every time.
    let mut acc = IVec3::ZERO;
    for _ in 0..n {
        acc += d;
        for axis in 0..3 {
            if acc[axis] * 2 >= n {
                p[axis] += step[axis];
                acc[axis] -= n;
            }
        }
        out.push(p);
    }
    out
}

impl World {
    /// Sets every block of `shape` to `pat`.
    pub fn fill(&mut self, shape: &dyn Shape, pat: &Pattern) {
        let bounds = shape.bounds();
        self.update_sections(bounds.sections(), |key, section| {
            let sb = IBox::of_section(key);
            match (shape.coverage(&sb), pat) {
                (Coverage::None, _) => {}
                (Coverage::Full, Pattern::Block(b)) => *section = Section::Uniform(*b),
                (Coverage::Full, _) => each(&sb, |p| section.set(local(p), pat.at(p))),
                (Coverage::Partial, _) => {
                    if let Some(r) = sb.intersect(&bounds) {
                        each(&r, |p| {
                            if shape.contains(p) {
                                section.set(local(p), pat.at(p));
                            }
                        });
                    }
                }
            }
        });
    }

    /// Fills the six faces of `b`, leaving the inside as it was.
    pub fn fill_hollow(&mut self, b: IBox, pat: &Pattern) {
        let (lo, hi) = (b.min, b.max);
        for axis in 0..3 {
            for side in [lo[axis], hi[axis]] {
                let (mut a, mut c) = (lo, hi);
                a[axis] = side;
                c[axis] = side;
                self.fill(&Cuboid(IBox::new(a, c)), pat);
            }
        }
    }

    /// Turns every block of `shape` into air.
    pub fn clear(&mut self, shape: &dyn Shape) {
        self.fill(shape, &Pattern::Block(BlockId::AIR));
    }

    /// Inside `shape`, every `from` block becomes `to`.
    pub fn replace(&mut self, shape: &dyn Shape, from: BlockId, to: &Pattern) {
        let bounds = shape.bounds();
        // Only air can be `from` in a section that does not exist; any other
        // block is only in the sections that do, so a shape much bigger than
        // the build (a far-flung build, `replace` over its whole bounds)
        // does not walk the sections between.
        let keys: Vec<IVec3> =
            if from.is_air() || bounds.section_span() <= self.sections.len() as u64 {
                bounds.sections().collect()
            } else {
                self.sections
                    .keys()
                    .copied()
                    .filter(|&k| IBox::of_section(k).intersect(&bounds).is_some())
                    .collect()
            };
        self.update_sections(keys, |key, section| {
            let has_from = match section {
                Section::Uniform(b) => *b == from,
                Section::Paletted { palette, .. } => palette.contains(&from),
            };
            if !has_from {
                return;
            }
            let sb = IBox::of_section(key);
            let coverage = shape.coverage(&sb);
            match (coverage, to) {
                (Coverage::None, _) => {}
                (Coverage::Full, Pattern::Block(b)) => section.replace_all(from, *b),
                _ => {
                    let r = if coverage == Coverage::Full {
                        Some(sb)
                    } else {
                        sb.intersect(&bounds)
                    };
                    let Some(r) = r else { return };
                    each(&r, |p| {
                        let i = local(p);
                        if section.get(i) == from && shape.contains(p) {
                            section.set(i, to.at(p));
                        }
                    });
                }
            }
        });
    }

    /// A straight line of blocks from `a` to `b`, both included.
    pub fn line(&mut self, a: IVec3, b: IVec3, pat: &Pattern) {
        let cells: Vec<(IVec3, BlockId)> = line_points(a, b)
            .into_iter()
            .map(|p| (p, pat.at(p)))
            .collect();
        self.set_many(&cells);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BlockId;
    use crate::pattern::mix;
    use crate::section::Section;
    use crate::shape::{Axis, Cylinder, Ellipsoid, Prism};
    use glam::{DVec3, IVec2};

    fn block(name: &str) -> BlockId {
        BlockId::parse(name).unwrap()
    }

    /// Fills `shape` with `pat` cell by cell, the slow obvious way.
    fn brute(shape: &dyn Shape, pat: &Pattern) -> World {
        let mut w = World::new();
        let b = shape.bounds();
        for x in b.min.x..=b.max.x {
            for y in b.min.y..=b.max.y {
                for z in b.min.z..=b.max.z {
                    let p = IVec3::new(x, y, z);
                    if shape.contains(p) {
                        w.set(p, pat.at(p));
                    }
                }
            }
        }
        w
    }

    fn assert_same(a: &World, b: &World, region: IBox) {
        let region = IBox::new(region.min - IVec3::ONE, region.max + IVec3::ONE);
        for x in region.min.x..=region.max.x {
            for y in region.min.y..=region.max.y {
                for z in region.min.z..=region.max.z {
                    let p = IVec3::new(x, y, z);
                    assert_eq!(a.get(p), b.get(p), "{p}");
                }
            }
        }
        assert_eq!(a.counts(), b.counts());
    }

    fn check_shape(shape: &dyn Shape) -> World {
        let pat = Pattern::Block(block("stone"));
        let mut w = World::new();
        w.fill(shape, &pat);
        assert_same(&w, &brute(shape, &pat), shape.bounds());
        w
    }

    #[test]
    fn sphere_matches_brute_force() {
        let w = check_shape(&Ellipsoid::sphere(IVec3::new(-3, 5, 7), 10.0));
        let expected = 4.0 / 3.0 * std::f64::consts::PI * 1000.0;
        let got = w.total_blocks() as f64;
        assert!((got / expected - 1.0).abs() < 0.03, "{got} vs {expected}");
        // A sphere's center block is the given center.
        assert_eq!(w.get(IVec3::new(-3, 5, 7)), block("stone"));
        assert_eq!(w.get(IVec3::new(-3, 15, 7)), block("stone"));
        assert_eq!(w.get(IVec3::new(-3, 16, 7)), BlockId::AIR);
    }

    #[test]
    fn ellipsoid_matches_brute_force() {
        check_shape(&Ellipsoid {
            center: DVec3::new(-20.0, 3.3, 0.5),
            radii: DVec3::new(25.0, 6.0, 13.5),
        });
    }

    #[test]
    fn cylinder_each_axis_matches_brute_force() {
        for axis in [Axis::X, Axis::Y, Axis::Z] {
            let c = Cylinder {
                base: IVec3::new(-9, 2, 30),
                axis,
                radius: 7.5,
                length: 40,
            };
            let w = check_shape(&c);
            assert_eq!(w.get(c.base), block("stone"));
            let end = c.base + axis.unit() * 39;
            assert_eq!(w.get(end), block("stone"));
            assert_eq!(w.get(end + axis.unit()), BlockId::AIR);
            assert_eq!(w.get(c.base - axis.unit()), BlockId::AIR);
        }
    }

    #[test]
    fn prism_l_shape_matches_brute_force() {
        let l = Prism {
            points: vec![
                IVec2::new(-10, -10),
                IVec2::new(20, -10),
                IVec2::new(20, 0),
                IVec2::new(0, 0),
                IVec2::new(0, 25),
                IVec2::new(-10, 25),
            ],
            y: -3..=18,
        };
        let w = check_shape(&l);
        // 30×10 + 10×25 blocks per layer, 22 layers.
        assert_eq!(w.total_blocks(), (300 + 250) * 22);
        assert_eq!(w.get(IVec3::new(5, 0, 5)), BlockId::AIR);
        assert_eq!(w.get(IVec3::new(-10, -3, 24)), block("stone"));
    }

    #[test]
    fn coverage_never_lies() {
        let shapes: Vec<Box<dyn Shape>> = vec![
            Box::new(Ellipsoid::sphere(IVec3::new(-3, 5, 7), 40.0)),
            Box::new(Ellipsoid {
                center: DVec3::new(0.0, 0.0, 0.0),
                radii: DVec3::new(50.0, 20.0, 35.0),
            }),
            Box::new(Cylinder {
                base: IVec3::new(-40, -5, 3),
                axis: Axis::X,
                radius: 30.0,
                length: 90,
            }),
            Box::new(Cuboid(IBox::new(
                IVec3::new(-20, 0, 7),
                IVec3::new(40, 33, 50),
            ))),
        ];
        for (n, shape) in shapes.iter().enumerate() {
            let (mut full, mut none) = (0, 0);
            for key in shape.bounds().sections() {
                let sb = IBox::of_section(key);
                let mut cells = Vec::new();
                each(&sb, |p| cells.push(shape.contains(p)));
                match shape.coverage(&sb) {
                    Coverage::Full => {
                        full += 1;
                        assert!(cells.iter().all(|&c| c), "{key} not full");
                    }
                    Coverage::None => {
                        none += 1;
                        assert!(cells.iter().all(|&c| !c), "{key} not empty");
                    }
                    Coverage::Partial => {}
                }
            }
            // A cuboid's own bounds never miss it; the round shapes must
            // use both fast paths.
            let round = n < 3;
            assert!(
                full > 0 && (none > 0 || !round),
                "shape {n}: {full} full, {none} none"
            );
        }
    }

    #[test]
    fn full_sections_become_uniform() {
        let mut w = World::new();
        w.fill(
            &Cuboid(IBox::new(IVec3::ZERO, IVec3::splat(63))),
            &Pattern::Block(block("stone")),
        );
        assert_eq!(w.sections.len(), 64);
        assert!(w
            .sections
            .values()
            .all(|s| matches!(**s, Section::Uniform(_))));
        assert!(w.memory_bytes() < 64 * 128, "{}", w.memory_bytes());
        assert_eq!(w.total_blocks(), 64 * 64 * 64);
    }

    #[test]
    fn fill_hollow_leaves_inside_empty() {
        let mut w = World::new();
        let b = IBox::new(IVec3::new(-5, 0, -5), IVec3::new(4, 9, 4));
        w.fill_hollow(b, &Pattern::Block(block("stone")));
        assert_eq!(w.total_blocks(), 1000 - 512);
        assert_eq!(w.get(IVec3::new(0, 5, 0)), BlockId::AIR);
        assert_eq!(w.get(IVec3::new(-5, 5, 0)), block("stone"));
    }

    #[test]
    fn replace_only_touches_from() {
        let (s, d, g) = (block("stone"), block("dirt"), block("glass"));
        let mut w = World::new();
        for x in -20..20 {
            w.set(IVec3::new(x, 0, 0), if x % 2 == 0 { s } else { d });
        }
        w.replace(
            &Cuboid(IBox::new(IVec3::new(-10, -5, -5), IVec3::new(9, 5, 5))),
            s,
            &Pattern::Block(g),
        );
        for x in -20..20 {
            let want = match (x % 2 == 0, (-10..=9).contains(&x)) {
                (true, true) => g,
                (true, false) => s,
                (false, _) => d,
            };
            assert_eq!(w.get(IVec3::new(x, 0, 0)), want, "x={x}");
        }
        assert_eq!(w.get(IVec3::new(0, 1, 0)), BlockId::AIR);
    }

    #[test]
    fn replace_full_section_uses_palette_swap() {
        let (s, g) = (block("stone"), block("glass"));
        let mut w = World::new();
        let all = Cuboid(IBox::new(IVec3::ZERO, IVec3::splat(31)));
        w.fill(&all, &Pattern::Block(s));
        w.replace(&all, s, &Pattern::Block(g));
        assert!(w
            .sections
            .values()
            .all(|sec| matches!(**sec, Section::Uniform(b) if b == g)));
    }

    #[test]
    fn line_endpoints_and_length() {
        let mut w = World::new();
        let (a, b) = (IVec3::ZERO, IVec3::new(10, 3, -4));
        w.line(a, b, &Pattern::Block(block("stone")));
        assert_eq!(w.total_blocks(), 11);
        assert_eq!(w.get(a), block("stone"));
        assert_eq!(w.get(b), block("stone"));
        let pts = line_points(a, b);
        assert_eq!(pts.len(), 11);
        for pair in pts.windows(2) {
            let d = (pair[1] - pair[0]).abs();
            assert!(d.max_element() <= 1, "{pair:?}");
        }
        assert_eq!(line_points(b, b), vec![b]);
    }

    #[test]
    fn mix_is_deterministic_and_weighted() {
        let (s, d, g) = (block("stone"), block("dirt"), block("glass"));
        let pat = mix(&[(s, 70), (d, 20), (g, 10)], 42).unwrap();
        let region = IBox::new(IVec3::new(-50, 0, -50), IVec3::new(49, 9, 49));
        let build = || {
            let mut w = World::new();
            w.fill(&Cuboid(region), &pat);
            w.fill(&Ellipsoid::sphere(IVec3::new(-30, 4, 10), 9.0), &pat);
            w
        };
        let a = build();
        let single = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let b = single.install(build);
        assert_same(&a, &b, region);

        let counts = a.counts();
        let total = 100_000.0;
        for (id, want) in [(s, 0.7), (d, 0.2), (g, 0.1)] {
            let got = counts.iter().find(|(b, _)| *b == id).unwrap().1 as f64 / total;
            assert!((got - want).abs() < 0.02, "{id:?}: {got}");
        }
        let other = mix(&[(s, 70), (d, 20), (g, 10)], 43).unwrap();
        assert_ne!(
            (0..50)
                .map(|x| pat.at(IVec3::new(x, 0, 0)))
                .collect::<Vec<_>>(),
            (0..50)
                .map(|x| other.at(IVec3::new(x, 0, 0)))
                .collect::<Vec<_>>()
        );
        assert!(mix(&[], 1).is_err());
        assert!(mix(&[(s, 0)], 1).is_err());
    }

    #[test]
    fn mix_weights_that_add_up_past_u32_still_pick_every_entry() {
        let (s, d, g) = (block("stone"), block("dirt"), block("glass"));
        let pat = mix(&[(s, u32::MAX), (d, u32::MAX), (g, u32::MAX)], 1).unwrap();
        let picked: std::collections::HashSet<BlockId> =
            (0..300).map(|x| pat.at(IVec3::new(x, 0, 0))).collect();
        assert_eq!(picked.len(), 3);
    }

    /// Random shapes (negative coordinates included) against the per-block
    /// `get` of a world filled one block at a time.
    #[test]
    fn random_shapes_match_per_block_fill() {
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
            fn real(&mut self, lo: f64, hi: f64) -> f64 {
                lo + (self.next() >> 11) as f64 / (1u64 << 53) as f64 * (hi - lo)
            }
        }
        let mut rng = XorShift(0x2545_F491_4F6C_DD1D);
        let pat = mix(&[(block("stone"), 2), (block("dirt"), 1)], 11).unwrap();
        for round in 0..40 {
            let pos =
                |r: &mut XorShift| IVec3::new(r.range(-40, 40), r.range(-40, 40), r.range(-40, 40));
            let shape: Box<dyn Shape> = match round % 4 {
                0 => Box::new(Ellipsoid {
                    center: DVec3::new(
                        rng.real(-30.0, 30.0),
                        rng.real(-30.0, 30.0),
                        rng.real(-30.0, 30.0),
                    ),
                    radii: DVec3::new(
                        rng.real(0.3, 20.0),
                        rng.real(0.3, 20.0),
                        rng.real(0.3, 20.0),
                    ),
                }),
                1 => Box::new(Cylinder {
                    base: pos(&mut rng),
                    axis: [Axis::X, Axis::Y, Axis::Z][rng.range(0, 2) as usize],
                    radius: rng.real(0.3, 15.0),
                    length: rng.range(-45, 45).max(-45) + (rng.range(0, 1) * 2 - 1),
                }),
                2 => Box::new(Cuboid(IBox::new(pos(&mut rng), pos(&mut rng)))),
                _ => Box::new(Prism {
                    points: (0..rng.range(3, 8))
                        .map(|_| IVec2::new(rng.range(-30, 30), rng.range(-30, 30)))
                        .collect(),
                    y: rng.range(-10, 0)..=rng.range(0, 10),
                }),
            };
            let expected = brute(&*shape, &pat);
            // fill, then clear/replace on top of it.
            let mut w = World::new();
            w.fill(&*shape, &pat);
            assert_same(&w, &expected, shape.bounds());
            w.replace(&*shape, block("stone"), &Pattern::Block(block("glass")));
            let b = shape.bounds();
            for p in [b.min, b.max, (b.min + b.max) / 2] {
                let want = match expected.get(p) {
                    id if id == block("stone") => block("glass"),
                    id => id,
                };
                assert_eq!(w.get(p), want, "{p}");
            }
            w.clear(&*shape);
            assert_eq!(w.bounds(), None, "round {round}");
        }
    }

    #[test]
    fn replace_over_a_far_flung_build_visits_only_its_sections() {
        let (s, g) = (block("stone"), block("glass"));
        let mut w = World::new();
        let far = 400_000_000;
        for p in [
            IVec3::new(-far, 0, 0),
            IVec3::new(far, 5, -far),
            IVec3::new(3, 3, 3),
        ] {
            w.set(p, s);
        }
        let everything = Cuboid(w.bounds().unwrap());
        w.replace(&everything, s, &Pattern::Block(g));
        assert_eq!(w.counts(), vec![(g, 3)]);
        assert_eq!(w.section_count(), 3);
        // Air as `from` still reaches the sections that do not exist.
        let small = Cuboid(IBox::new(IVec3::splat(100), IVec3::splat(103)));
        w.replace(&small, BlockId::AIR, &Pattern::Block(s));
        assert_eq!(w.get(IVec3::splat(101)), s);
    }

    #[test]
    fn clear_returns_to_empty() {
        let mut w = World::new();
        let sphere = Ellipsoid::sphere(IVec3::new(-8, -8, 8), 12.0);
        w.fill(&sphere, &Pattern::Block(block("stone")));
        assert!(w.bounds().is_some());
        w.clear(&sphere);
        assert_eq!(w.bounds(), None);
    }
}
