//! Looking at a build without a picture: a text summary an agent can reason
//! about, and a fingerprint that says whether two builds are identical.

use crate::block::BlockId;
use crate::geom::{local, IBox};
use crate::section::Section;
use crate::terrain::skip_set;
use crate::world::World;
use cantera_core::blockstate::base_id;
use glam::IVec3;
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// A hash of a name that does not depend on the process (block ids do).
fn name_hash(name: &str) -> u64 {
    name.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

/// `1234567` as `1,234,567`.
fn format_count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// How a block reads in a summary: `oak_stairs`, not `minecraft:oak_stairs[...]`.
fn short(id: BlockId) -> String {
    let name = id.name();
    let base = base_id(&name);
    base.strip_prefix("minecraft:").unwrap_or(base).to_string()
}

impl World {
    /// A 64-bit hash of every block and its position, the same for the same
    /// build in any process, on any number of threads, however it was made
    /// (a uniform section equals the same cells set one by one).
    pub fn fingerprint(&self) -> u64 {
        let air = skip_set(&[]);
        let mut hashes: FxHashMap<BlockId, u64> = FxHashMap::default();
        for (b, _) in self.counts() {
            hashes.insert(b, name_hash(&b.name()));
        }
        self.sections
            .par_iter()
            .map(|(key, s)| {
                let cell = |i: usize| {
                    let b = s.get(i);
                    if air.contains(&b) {
                        0
                    } else {
                        hashes[&b]
                    }
                };
                let mut h = 0u64;
                let mut any = false;
                for i in 0..4096 {
                    let c = cell(i);
                    any |= c != 0;
                    h = splitmix64(h ^ c).wrapping_add(i as u64);
                }
                if !any {
                    return 0;
                }
                let k = (key.x as u32 as u64)
                    | (key.y as u32 as u64) << 21
                    | (key.z as u32 as u64) << 42;
                splitmix64(h ^ splitmix64(k))
            })
            .reduce(|| 0, u64::wrapping_add)
    }

    /// Per height, how many blocks of each kind (by base name) `region` holds.
    fn layer_counts(&self, region: IBox) -> (Vec<String>, BTreeMap<i32, FxHashMap<u32, u64>>) {
        let counts = self.counts();
        let mut names: Vec<String> = counts.iter().map(|(b, _)| short(*b)).collect();
        names.sort();
        names.dedup();
        let index: FxHashMap<BlockId, u32> = counts
            .iter()
            .map(|(b, _)| (*b, names.binary_search(&short(*b)).unwrap() as u32))
            .collect();
        let air = skip_set(&[]);
        let merged = self
            .keys_in(region)
            .par_iter()
            .fold(FxHashMap::<(i32, u32), u64>::default, |mut acc, &key| {
                let s = &self.sections[&key];
                let full = IBox::of_section(key);
                let inside = region.intersect(&full);
                let Some(r) = inside else { return acc };
                if let Section::Uniform(b) = &**s {
                    if let Some(&i) = index.get(b) {
                        for y in r.min.y..=r.max.y {
                            let n = (r.max.x - r.min.x + 1) as u64 * (r.max.z - r.min.z + 1) as u64;
                            *acc.entry((y, i)).or_default() += n;
                        }
                    }
                    return acc;
                }
                for y in r.min.y..=r.max.y {
                    for z in r.min.z..=r.max.z {
                        for x in r.min.x..=r.max.x {
                            let b = s.get(local(IVec3::new(x, y, z)));
                            if !air.contains(&b) {
                                *acc.entry((y, index[&b])).or_default() += 1;
                            }
                        }
                    }
                }
                acc
            })
            .reduce(FxHashMap::default, |mut a, b| {
                for (k, v) in b {
                    *a.entry(k).or_default() += v;
                }
                a
            });
        let mut by_y: BTreeMap<i32, FxHashMap<u32, u64>> = BTreeMap::new();
        for ((y, i), n) in merged {
            *by_y.entry(y).or_default().entry(i).or_default() += n;
        }
        (names, by_y)
    }

    /// A plain-text summary of `region`: size, how full it is, the main
    /// blocks and what each band of heights is made of.
    pub fn describe(&self, region: IBox, top: usize) -> String {
        let (names, by_y) = self.layer_counts(region);
        if by_y.is_empty() {
            return "empty: no blocks in this region".into();
        }
        let size = region.size();
        let total: u64 = by_y.values().flat_map(|m| m.values()).sum();
        let mut out = String::new();
        let (a, b) = (region.min, region.max);
        out += &format!(
            "Region x {}..{} ({}), y {}..{} ({}), z {}..{} ({})\n",
            a.x, b.x, size.x, a.y, b.y, size.y, a.z, b.z, size.z
        );
        let volume = region.volume().max(1);
        out += &format!(
            "{} blocks, {:.1}% of the box. {} sections in the world.\n",
            format_count(total),
            total as f64 * 100.0 / volume as f64,
            self.section_count()
        );

        let mut overall: FxHashMap<u32, u64> = FxHashMap::default();
        for m in by_y.values() {
            for (&i, &n) in m {
                *overall.entry(i).or_default() += n;
            }
        }
        out += "Main blocks:\n";
        out += &ranked(&names, &overall, total, top, "  ");

        // Bands: consecutive heights whose most used block is the same.
        let lead = |m: &FxHashMap<u32, u64>| {
            m.iter()
                .max_by_key(|(i, n)| (**n, std::cmp::Reverse(**i)))
                .map(|(i, _)| *i)
        };
        let mut bands: Vec<(i32, i32, FxHashMap<u32, u64>)> = Vec::new();
        for (&y, m) in &by_y {
            match bands.last_mut() {
                Some((_, end, acc)) if *end + 1 == y && lead(acc) == lead(m) => {
                    *end = y;
                    for (&i, &n) in m {
                        *acc.entry(i).or_default() += n;
                    }
                }
                _ => bands.push((y, y, m.clone())),
            }
        }
        out += "Layers, from the bottom:\n";
        for (lo, hi, m) in bands.iter().take(40) {
            let n: u64 = m.values().sum();
            let layers = (hi - lo + 1) as u64;
            let span = if lo == hi {
                format!("y {lo}")
            } else {
                format!("y {lo}..{hi}")
            };
            out += &format!(
                "  {span}: {}/layer, {}\n",
                format_count(n / layers),
                ranked(&names, m, n, 3, "").trim_end().replace('\n', ", ")
            );
        }
        if bands.len() > 40 {
            out += &format!("  ... and {} more bands\n", bands.len() - 40);
        }
        out
    }
}

/// `name 40% (1,234)` for the `limit` most used blocks, one per line.
fn ranked(
    names: &[String],
    m: &FxHashMap<u32, u64>,
    total: u64,
    limit: usize,
    indent: &str,
) -> String {
    let mut rows: Vec<(&u32, &u64)> = m.iter().collect();
    rows.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let mut out = String::new();
    for (i, n) in rows.iter().take(limit) {
        out += &format!(
            "{indent}{} {:.0}% ({})\n",
            names[**i as usize],
            **n as f64 * 100.0 / total.max(1) as f64,
            format_count(**n)
        );
    }
    if rows.len() > limit {
        let rest: u64 = rows.iter().skip(limit).map(|(_, n)| **n).sum();
        out += &format!(
            "{indent}{} other kinds ({})\n",
            rows.len() - limit,
            format_count(rest)
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pattern::Pattern;
    use crate::shape::Cuboid;

    fn block(name: &str) -> BlockId {
        BlockId::parse(name).unwrap()
    }

    fn fill(w: &mut World, a: IVec3, b: IVec3, name: &str) {
        w.fill(&Cuboid(IBox::new(a, b)), &Pattern::Block(block(name)));
    }

    #[test]
    fn fingerprints_ignore_how_a_build_was_made() {
        let mut a = World::new();
        fill(&mut a, IVec3::ZERO, IVec3::new(31, 3, 31), "stone");
        let mut b = World::new();
        for x in 0..32 {
            for y in 0..4 {
                for z in 0..32 {
                    b.set(IVec3::new(x, y, z), block("stone"));
                }
            }
        }
        assert_eq!(a.fingerprint(), b.fingerprint());
        b.set(IVec3::new(5, 2, 5), block("dirt"));
        assert_ne!(a.fingerprint(), b.fingerprint());
        b.set(IVec3::new(5, 2, 5), block("stone"));
        assert_eq!(a.fingerprint(), b.fingerprint());
        // Where it is matters, and so does the block state.
        let mut c = World::new();
        fill(&mut c, IVec3::new(1, 0, 0), IVec3::new(32, 3, 31), "stone");
        assert_ne!(a.fingerprint(), c.fingerprint());
        let (mut s1, mut s2) = (World::new(), World::new());
        s1.set(IVec3::ZERO, block("oak_stairs[facing=north]"));
        s2.set(IVec3::ZERO, block("oak_stairs[facing=south]"));
        assert_ne!(s1.fingerprint(), s2.fingerprint());
        assert_eq!(World::new().fingerprint(), 0);
        // Air written explicitly changes nothing.
        let mut d = a.clone();
        d.set(IVec3::new(100, 100, 100), BlockId::AIR);
        assert_eq!(d.fingerprint(), a.fingerprint());
    }

    #[test]
    fn describe_lists_size_blocks_and_bands() {
        let mut w = World::new();
        fill(&mut w, IVec3::ZERO, IVec3::new(19, 4, 19), "stone");
        fill(
            &mut w,
            IVec3::new(0, 5, 0),
            IVec3::new(19, 5, 19),
            "grass_block",
        );
        fill(
            &mut w,
            IVec3::new(5, 6, 5),
            IVec3::new(14, 12, 14),
            "oak_planks",
        );
        let text = w.describe(w.bounds().unwrap(), 5);
        assert!(
            text.contains("x 0..19 (20), y 0..12 (13), z 0..19 (20)"),
            "{text}"
        );
        assert!(text.contains("stone"), "{text}");
        assert!(
            text.contains("y 0..4: 400/layer, stone 100% (2,000)"),
            "{text}"
        );
        assert!(text.contains("y 5: 400/layer, grass_block"), "{text}");
        assert!(text.contains("y 6..12: 100/layer, oak_planks"), "{text}");
        assert_eq!(
            World::new().describe(IBox::new(IVec3::ZERO, IVec3::ONE), 5),
            "empty: no blocks in this region"
        );
    }

    #[test]
    fn describe_a_part_counts_only_that_part() {
        let mut w = World::new();
        fill(&mut w, IVec3::ZERO, IVec3::new(19, 4, 19), "stone");
        let part = IBox::new(IVec3::ZERO, IVec3::new(9, 1, 9));
        let text = w.describe(part, 5);
        assert!(text.contains("200 blocks"), "{text}");
    }
}
