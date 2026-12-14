//! Weathering by exposure: snow on what the sky sees, moss near water and
//! cracks on exposed edges. Every decision is read from the world as it was
//! before the call and from the position and the seed, so the result does
//! not depend on thread counts or visiting order.

use crate::block::BlockId;
use crate::geom::{local, IBox};
use crate::terrain::skip_set;
use crate::world::{SectionKind, World};
use cantera_core::blockstate::{base_id, join, properties};
use cantera_core::shape::{shape_of, Shape};
use glam::IVec3;
use rayon::prelude::*;
use rustc_hash::FxHashMap;

/// What to weather and how much.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherOpts {
    /// Snow falls on the tops the sky sees at this height or above.
    pub snow_above: Option<i32>,
    /// Stone bricks and cobblestone within this many blocks of water turn
    /// mossy.
    pub moss_near_water: Option<u32>,
    /// Chance (`0.0..=1.0`) that an exposed edge of cracked-able bricks
    /// cracks.
    pub wear: f64,
    pub seed: u64,
}

/// Farthest a block may be from water to turn mossy.
pub const MAX_MOSS_RADIUS: u32 = 32;

/// `(plain, weathered)` pairs: the base name of a block and its mossy one.
const MOSSY: [(&str, &str); 3] = [
    ("stone_brick", "mossy_stone_brick"),
    ("cobblestone", "mossy_cobblestone"),
    ("stone_bricks", "mossy_stone_bricks"),
];
const CRACKED: [(&str, &str); 4] = [
    ("stone_bricks", "cracked_stone_bricks"),
    ("deepslate_bricks", "cracked_deepslate_bricks"),
    ("nether_bricks", "cracked_nether_bricks"),
    (
        "polished_blackstone_bricks",
        "cracked_polished_blackstone_bricks",
    ),
];
const NO_SNOW: [&str; 14] = [
    "air",
    "cave_air",
    "void_air",
    "water",
    "lava",
    "ice",
    "packed_ice",
    "blue_ice",
    "frosted_ice",
    "snow",
    "snow_block",
    "powder_snow",
    "barrier",
    "bubble_column",
];

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// A number in `0..1` from a position, a seed and a stream.
fn unit(p: IVec3, seed: u64, stream: u64) -> f64 {
    let packed = (p.x as u32 as u64 & 0x1F_FFFF)
        | ((p.y as u32 as u64 & 0x1F_FFFF) << 21)
        | ((p.z as u32 as u64 & 0x1F_FFFF) << 42);
    (splitmix64(packed ^ splitmix64(seed ^ stream)) >> 11) as f64 / (1u64 << 53) as f64
}

/// What a block can become, decided once per distinct block.
#[derive(Clone, Copy, Default)]
struct Class {
    /// Snow can lie on its top.
    snow: bool,
    water: bool,
    mossy: Option<BlockId>,
    cracked: Option<BlockId>,
}

fn swap_base(id: &str, from: &str, to: &str) -> Option<String> {
    let base = base_id(id);
    let name = base.strip_prefix("minecraft:").unwrap_or(base);
    // `stone_brick` also names stairs, slabs and walls of the block.
    let rest = name.strip_prefix(from)?;
    let ok = rest.is_empty()
        || (from.ends_with("brick") && matches!(rest, "_stairs" | "_slab" | "_wall"))
        || (from == "cobblestone" && matches!(rest, "_stairs" | "_slab" | "_wall"));
    ok.then(|| join(&format!("minecraft:{to}{rest}"), &properties(id)))
}

fn classify(id: BlockId) -> Class {
    let full = id.name();
    let base = base_id(&full);
    let name = base.strip_prefix("minecraft:").unwrap_or(base);
    let mut c = Class {
        water: name == "water",
        ..Class::default()
    };
    c.snow = !NO_SNOW.contains(&name) && shape_of(&full) == Shape::Cube;
    let parse = |s: Option<String>| s.and_then(|s| BlockId::parse(&s).ok());
    c.mossy = MOSSY
        .iter()
        .find_map(|(a, b)| parse(swap_base(&full, a, b)));
    c.cracked = CRACKED
        .iter()
        .find_map(|(a, b)| parse(swap_base(&full, a, b)).filter(|_| name == *a));
    c
}

/// Water cells bucketed in cubes of `size`, to ask "is there water within r".
struct WaterIndex {
    size: i32,
    buckets: FxHashMap<IVec3, Vec<IVec3>>,
}

impl WaterIndex {
    fn near(&self, p: IVec3, r: i32) -> bool {
        let (lo, hi) = (
            (p - IVec3::splat(r)).div_euclid(IVec3::splat(self.size)),
            (p + IVec3::splat(r)).div_euclid(IVec3::splat(self.size)),
        );
        let r2 = (r as i64) * (r as i64);
        for x in lo.x..=hi.x {
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    if let Some(cells) = self.buckets.get(&IVec3::new(x, y, z)) {
                        if cells
                            .iter()
                            .any(|w| (*w - p).as_i64vec3().length_squared() <= r2)
                        {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

impl World {
    /// Paints `region` by exposure and returns how many blocks it changed
    /// or added: snow (a one-layer `snow`) on the sky-facing tops at
    /// `snow_above` or higher, moss near water, cracks on exposed edges
    /// (blocks with two or more open faces). Each block gets at most one
    /// change; the same `seed` always gives the same result.
    pub fn weather(&mut self, region: IBox, opts: &WeatherOpts) -> u64 {
        let wear = opts.wear.clamp(0.0, 1.0);
        let moss = opts.moss_near_water.map(|r| r.min(MAX_MOSS_RADIUS) as i32);
        if self.sections.is_empty() || (opts.snow_above.is_none() && moss.is_none() && wear <= 0.0)
        {
            return 0;
        }
        let keys = self.keys_in(region);
        if keys.is_empty() {
            return 0;
        }
        let classes: FxHashMap<BlockId, Class> = self
            .counts()
            .into_iter()
            .map(|(b, _)| (b, classify(b)))
            .collect();
        let class_of = |b: BlockId| classes.get(&b).copied().unwrap_or_default();
        let snow = BlockId::parse("snow").expect("snow is a block");
        let skip = skip_set(&[]);
        let bounds = self.bounds().expect("not empty");

        // Water within reach of the region, bucketed.
        let water = moss.map(|r| {
            let size = r.max(1);
            let reach = IBox::new(region.min - IVec3::splat(r), region.max + IVec3::splat(r));
            let mut buckets: FxHashMap<IVec3, Vec<IVec3>> = FxHashMap::default();
            let mut ids = [BlockId::AIR; 4096];
            let mut wanted: Vec<IVec3> = self.keys_in(reach);
            wanted.sort_unstable_by_key(|k| k.to_array());
            for key in wanted {
                let kind = self.read_section(key, &mut ids);
                let at = |i: usize| match kind {
                    SectionKind::Missing => BlockId::AIR,
                    SectionKind::Uniform(b) => b,
                    SectionKind::Cells => ids[i],
                };
                let Some(r) = IBox::of_section(key).intersect(&reach) else {
                    continue;
                };
                for y in r.min.y..=r.max.y {
                    for z in r.min.z..=r.max.z {
                        for x in r.min.x..=r.max.x {
                            let p = IVec3::new(x, y, z);
                            if class_of(at(local(p))).water {
                                buckets
                                    .entry(p.div_euclid(IVec3::splat(size)))
                                    .or_default()
                                    .push(p);
                            }
                        }
                    }
                }
            }
            WaterIndex { size, buckets }
        });

        let world: &World = self;
        let mut sorted = keys;
        sorted.sort_unstable_by_key(|k| k.to_array());
        let batches: Vec<Vec<(IVec3, BlockId)>> = sorted
            .par_iter()
            .map(|&key| {
                let mut ids = [BlockId::AIR; 4096];
                let kind = world.read_section(key, &mut ids);
                let mut out = Vec::new();
                let Some(r) = IBox::of_section(key).intersect(&region) else {
                    return out;
                };
                let open = |p: IVec3| world.get(p).is_air();
                for y in r.min.y..=r.max.y {
                    for z in r.min.z..=r.max.z {
                        for x in r.min.x..=r.max.x {
                            let p = IVec3::new(x, y, z);
                            let id = match kind {
                                SectionKind::Missing => continue,
                                SectionKind::Uniform(b) => b,
                                SectionKind::Cells => ids[local(p)],
                            };
                            if id.is_air() {
                                continue;
                            }
                            let class = class_of(id);
                            if let (Some(near), Some(water), Some(to)) =
                                (moss, water.as_ref(), class.mossy)
                            {
                                if water.near(p, near) {
                                    out.push((p, to));
                                    continue;
                                }
                            }
                            if wear > 0.0 {
                                if let Some(to) = class.cracked {
                                    let faces = [
                                        IVec3::X,
                                        IVec3::NEG_X,
                                        IVec3::Y,
                                        IVec3::NEG_Y,
                                        IVec3::Z,
                                        IVec3::NEG_Z,
                                    ]
                                    .iter()
                                    .filter(|d| open(p + **d))
                                    .count();
                                    if faces >= 2 && unit(p, opts.seed, 0xC4AC) < wear {
                                        out.push((p, to));
                                        continue;
                                    }
                                }
                            }
                            if let Some(from) = opts.snow_above {
                                // The cell above may sit one past the region.
                                let above = p + IVec3::Y;
                                if class.snow
                                    && p.y >= from
                                    && above.y <= region.max.y + 1
                                    && open(above)
                                    && world.top_of(p.x, p.z, bounds.min.y, bounds.max.y, &skip)
                                        == p.y
                                {
                                    out.push((above, snow));
                                }
                            }
                        }
                    }
                }
                out
            })
            .collect();
        let mut changes: Vec<(IVec3, BlockId)> = batches.into_iter().flatten().collect();
        changes.sort_unstable_by_key(|(p, _)| (p.x, p.y, p.z));
        changes.dedup_by_key(|(p, _)| *p);
        let n = changes.len() as u64;
        self.set_many(&changes);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pattern::Pattern;
    use crate::shape::Cuboid;

    fn block(name: &str) -> BlockId {
        BlockId::parse(name).unwrap()
    }

    fn name(w: &World, x: i32, y: i32, z: i32) -> String {
        w.get(IVec3::new(x, y, z)).name().to_string()
    }

    fn fill(w: &mut World, a: (i32, i32, i32), b: (i32, i32, i32), id: &str) {
        w.fill(
            &Cuboid(IBox::new(IVec3::from(a), IVec3::from(b))),
            &Pattern::Block(block(id)),
        );
    }

    fn all() -> IBox {
        IBox::new(IVec3::splat(-100), IVec3::splat(100))
    }

    fn snow_only(above: i32) -> WeatherOpts {
        WeatherOpts {
            snow_above: Some(above),
            moss_near_water: None,
            wear: 0.0,
            seed: 0,
        }
    }

    #[test]
    fn snow_only_on_sky_exposed_tops() {
        let mut w = World::new();
        fill(&mut w, (0, 0, 0), (9, 5, 9), "stone");
        fill(&mut w, (0, 0, 20), (9, 2, 29), "stone");
        let n = w.weather(all(), &snow_only(4));
        // Only the 10x10 roof at y=5 is high enough.
        assert_eq!(n, 100);
        assert_eq!(name(&w, 4, 6, 4), "minecraft:snow");
        assert!(w.get(IVec3::new(4, 3, 24)).is_air());
        assert!(w.get(IVec3::new(4, 6, 24)).is_air());
        // Side faces get nothing.
        assert!(w.get(IVec3::new(10, 5, 4)).is_air());
    }

    #[test]
    fn snow_not_under_overhang() {
        let mut w = World::new();
        fill(&mut w, (0, 0, 0), (9, 0, 9), "stone");
        fill(&mut w, (0, 5, 0), (4, 5, 9), "stone");
        w.weather(all(), &snow_only(0));
        // Under the slab: no snow on the floor; on the slab: snow.
        assert!(w.get(IVec3::new(2, 1, 4)).is_air());
        assert_eq!(name(&w, 2, 6, 4), "minecraft:snow");
        assert_eq!(name(&w, 7, 1, 4), "minecraft:snow");
    }

    #[test]
    fn snow_skips_blocks_that_cannot_hold_it() {
        let mut w = World::new();
        fill(&mut w, (0, 0, 0), (2, 0, 2), "ice");
        fill(&mut w, (5, 0, 0), (7, 0, 2), "water");
        fill(&mut w, (10, 0, 0), (12, 0, 2), "oak_slab");
        fill(&mut w, (15, 0, 0), (17, 0, 2), "oak_planks");
        let n = w.weather(all(), &snow_only(0));
        assert_eq!(n, 9);
        assert!(w.get(IVec3::new(1, 1, 1)).is_air());
        assert!(w.get(IVec3::new(6, 1, 1)).is_air());
        assert!(w.get(IVec3::new(11, 1, 1)).is_air());
    }

    #[test]
    fn moss_within_radius_of_water() {
        let mut w = World::new();
        fill(&mut w, (0, 0, 0), (20, 0, 0), "stone_bricks");
        fill(
            &mut w,
            (0, 0, 1),
            (20, 0, 1),
            "cobblestone_stairs[facing=north]",
        );
        w.set(IVec3::new(0, 1, 0), block("water"));
        let opts = WeatherOpts {
            snow_above: None,
            moss_near_water: Some(5),
            wear: 0.0,
            seed: 0,
        };
        w.weather(all(), &opts);
        assert_eq!(name(&w, 0, 0, 0), "minecraft:mossy_stone_bricks");
        assert_eq!(name(&w, 4, 0, 0), "minecraft:mossy_stone_bricks");
        assert_eq!(name(&w, 5, 0, 0), "minecraft:stone_bricks");
        assert_eq!(name(&w, 20, 0, 0), "minecraft:stone_bricks");
        assert_eq!(
            name(&w, 1, 0, 1),
            "minecraft:mossy_cobblestone_stairs[facing=north]"
        );
        assert_eq!(
            name(&w, 18, 0, 1),
            "minecraft:cobblestone_stairs[facing=north]"
        );
    }

    #[test]
    fn wear_hits_edges_and_not_flat_faces() {
        let mut w = World::new();
        fill(&mut w, (0, 0, 0), (9, 9, 9), "stone_bricks");
        let opts = WeatherOpts {
            snow_above: None,
            moss_near_water: None,
            wear: 1.0,
            seed: 7,
        };
        let n = w.weather(all(), &opts);
        // Edges and corners of the cube: 8 corners + 12 edges of 8.
        assert_eq!(n, 8 + 12 * 8);
        assert_eq!(name(&w, 0, 0, 0), "minecraft:cracked_stone_bricks");
        assert_eq!(name(&w, 4, 0, 0), "minecraft:cracked_stone_bricks");
        assert_eq!(name(&w, 4, 4, 0), "minecraft:stone_bricks");
        assert_eq!(name(&w, 4, 4, 4), "minecraft:stone_bricks");
    }

    #[test]
    fn wear_same_seed_same_result_any_thread_count() {
        let build = || {
            let mut w = World::new();
            fill(&mut w, (0, 0, 0), (40, 12, 40), "stone_bricks");
            w
        };
        let opts = WeatherOpts {
            snow_above: Some(5),
            moss_near_water: None,
            wear: 0.4,
            seed: 99,
        };
        let run = |threads: usize| {
            let mut w = build();
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            let n = pool.install(|| w.weather(all(), &opts));
            (n, w.fingerprint())
        };
        let (n1, f1) = run(1);
        let (n4, f4) = run(4);
        assert_eq!((n1, &f1), (n4, &f4));
        assert!(n1 > 0);
        // A different seed cracks different blocks.
        let mut other = build();
        other.weather(all(), &WeatherOpts { seed: 100, ..opts });
        assert_ne!(other.fingerprint(), f1);
        // About `wear` of the exposed edges.
        let mut w = build();
        w.weather(
            all(),
            &WeatherOpts {
                snow_above: None,
                ..opts
            },
        );
        let cracked = w
            .counts()
            .into_iter()
            .find(|(b, _)| &*b.name() == "minecraft:cracked_stone_bricks")
            .map_or(0, |c| c.1);
        assert!(cracked > 100 && cracked < 500, "{cracked}");
    }

    #[test]
    fn empty_world_is_noop() {
        let mut w = World::new();
        let all_on = WeatherOpts {
            snow_above: Some(0),
            moss_near_water: Some(4),
            wear: 1.0,
            seed: 1,
        };
        assert_eq!(w.weather(all(), &all_on), 0);
        assert_eq!(w.section_count(), 0);
        // One section, region elsewhere: nothing happens, nothing is made.
        w.set(IVec3::ZERO, block("stone"));
        let before = w.section_count();
        let far = IBox::new(IVec3::splat(1000), IVec3::splat(1010));
        assert_eq!(w.weather(far, &all_on), 0);
        assert_eq!(w.section_count(), before);
        // A single block weathers without panicking.
        assert_eq!(w.weather(all(), &all_on), 1);
    }

    #[test]
    fn each_block_changes_at_most_once() {
        let mut w = World::new();
        fill(&mut w, (0, 0, 0), (9, 0, 9), "stone_bricks");
        w.set(IVec3::new(0, 1, 0), block("water"));
        let n = w.weather(
            all(),
            &WeatherOpts {
                snow_above: Some(0),
                moss_near_water: Some(30),
                wear: 1.0,
                seed: 0,
            },
        );
        // The 100 bricks turn mossy and nothing else changes: a block gets
        // one change, so mossy bricks take no snow or cracks.
        assert_eq!(n, 100);
        assert_eq!(name(&w, 5, 0, 5), "minecraft:mossy_stone_bricks");
    }
}
