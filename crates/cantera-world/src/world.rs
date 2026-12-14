//! A sparse world: only the 16³ sections that were ever touched exist.

use crate::block::BlockId;
use crate::geom::{local, section_key, IBox};
use crate::section::{Section, SIDE, VOLUME};
use glam::IVec3;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

/// Blocks keyed by section; a missing section is all air. Sections are
/// shared copy-on-write, so cloning a world is cheap.
#[derive(Clone, Default)]
pub struct World {
    pub(crate) sections: FxHashMap<IVec3, Arc<Section>>,
    /// Sections touched since the last [`World::take_dirty`].
    dirty: FxHashSet<IVec3>,
    /// Block entities by position, each with the block it belongs to.
    pub(crate) entities: FxHashMap<IVec3, (BlockId, fastnbt::Value)>,
}

/// What a section holds, as [`World::read_section`] reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    /// The section was never touched (or is all air): `out` is not written.
    Missing,
    /// One block fills the whole section: `out` is not written.
    Uniform(BlockId),
    /// Mixed blocks: `out` holds the 4096 cells, `x + z*16 + y*256`.
    Cells,
}

impl World {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, p: IVec3) -> BlockId {
        self.sections
            .get(&section_key(p))
            .map_or(BlockId::AIR, |s| s.get(local(p)))
    }

    pub fn set(&mut self, p: IVec3, b: BlockId) {
        let key = section_key(p);
        if b == BlockId::AIR && !self.sections.contains_key(&key) {
            return;
        }
        self.dirty.insert(key);
        let section = self
            .sections
            .entry(key)
            .or_insert_with(|| Arc::new(Section::Uniform(BlockId::AIR)));
        Arc::make_mut(section).set(local(p), b);
        if self.entities.get(&p).is_some_and(|(owner, _)| *owner != b) {
            self.entities.remove(&p);
        }
    }

    pub(crate) fn mark_dirty(&mut self, key: IVec3) {
        self.dirty.insert(key);
    }

    /// Puts `s` at `key`, replacing what was there, and marks it dirty. A
    /// uniform air section (what [`Section::from_raw`] makes of all-air
    /// content) removes the key instead.
    pub(crate) fn insert_raw_section(&mut self, key: IVec3, s: Section) {
        self.dirty.insert(key);
        match s {
            Section::Uniform(b) if b.is_air() => {
                self.sections.remove(&key);
            }
            s => {
                self.sections.insert(key, Arc::new(s));
            }
        }
    }

    /// Sets many cells at once, in parallel over sections. When a cell
    /// appears twice, the later entry wins.
    pub fn set_many(&mut self, cells: &[(IVec3, BlockId)]) {
        let mut groups: FxHashMap<IVec3, Vec<(usize, BlockId)>> = FxHashMap::default();
        for &(p, b) in cells {
            groups
                .entry(section_key(p))
                .or_default()
                .push((local(p), b));
        }
        let keys: Vec<IVec3> = groups.keys().copied().collect();
        self.update_sections(keys, |key, section| {
            for &(i, b) in &groups[&key] {
                section.set(i, b);
            }
        });
    }

    /// Takes the sections at `keys` out (a missing one is all air), runs
    /// `f` on each in parallel and puts back the ones that are not
    /// `Uniform(AIR)`. Every bulk operation goes through here.
    pub(crate) fn update_sections(
        &mut self,
        keys: impl IntoIterator<Item = IVec3>,
        f: impl Fn(IVec3, &mut Section) + Sync,
    ) {
        let unique: FxHashSet<IVec3> = keys.into_iter().collect();
        self.dirty.extend(unique.iter().copied());
        let mut work: Vec<(IVec3, Arc<Section>)> = unique
            .into_iter()
            .map(|k| {
                let s = self
                    .sections
                    .remove(&k)
                    .unwrap_or_else(|| Arc::new(Section::Uniform(BlockId::AIR)));
                (k, s)
            })
            .collect();
        work.par_iter_mut()
            .for_each(|(k, s)| f(*k, Arc::make_mut(s)));
        self.sections.extend(
            work.into_iter()
                .filter(|(_, s)| !matches!(**s, Section::Uniform(BlockId::AIR))),
        );
        self.prune_entities();
    }

    /// Smallest box holding every non-air block.
    pub fn bounds(&self) -> Option<IBox> {
        self.sections
            .par_iter()
            .filter_map(|(&key, s)| section_bounds(key, s, |b| !b.is_air()))
            .reduce_with(|a, b| a.union(&b))
    }

    /// Non-air blocks, most used first (ties by name).
    pub fn counts(&self) -> Vec<(BlockId, u64)> {
        let merged = self
            .sections
            .par_iter()
            .fold(FxHashMap::default, |mut acc, (_, s)| {
                for (b, n) in s.counts() {
                    *acc.entry(b).or_insert(0u64) += n as u64;
                }
                acc
            })
            .reduce(FxHashMap::default, |mut a, b| {
                for (k, v) in b {
                    *a.entry(k).or_insert(0) += v;
                }
                a
            });
        let mut out: Vec<(BlockId, u64)> =
            merged.into_iter().filter(|(b, _)| !b.is_air()).collect();
        out.sort_by_cached_key(|&(b, n)| (std::cmp::Reverse(n), b.name()));
        out
    }

    pub fn total_blocks(&self) -> u64 {
        self.counts().iter().map(|(_, n)| n).sum()
    }

    /// Keys of the sections that exist, in no particular order.
    pub fn section_keys(&self) -> Vec<IVec3> {
        self.sections.keys().copied().collect()
    }

    /// Copies the 4096 cells of the section at `key` into `out` when it
    /// holds mixed blocks; see [`SectionKind`].
    pub fn read_section(&self, key: IVec3, out: &mut [BlockId; 4096]) -> SectionKind {
        match self.sections.get(&key).map(|s| &**s) {
            None => SectionKind::Missing,
            Some(Section::Uniform(b)) if b.is_air() => SectionKind::Missing,
            Some(Section::Uniform(b)) => SectionKind::Uniform(*b),
            Some(s) if s.is_air() => SectionKind::Missing,
            Some(s) => {
                for (i, cell) in out.iter_mut().enumerate() {
                    *cell = s.get(i);
                }
                SectionKind::Cells
            }
        }
    }

    /// The sections changed (or emptied) since the last call, for
    /// incremental re-meshing. Cloning a world clones its pending changes.
    pub fn take_dirty(&mut self) -> Vec<IVec3> {
        self.dirty.drain().collect()
    }

    /// Empties the world. Unlike `*world = World::new()` it remembers which
    /// sections held blocks, so a renderer that kept their meshes drops them.
    pub fn clear_all(&mut self) {
        self.dirty.extend(self.sections.keys().copied());
        self.sections.clear();
        self.entities.clear();
    }

    /// Number of 16³ sections that exist (the ones never touched do not).
    pub fn section_count(&self) -> usize {
        self.sections.len()
    }

    /// Approximate heap use of the world, in bytes.
    pub fn memory_bytes(&self) -> usize {
        // A hash map slot plus its control byte.
        let entry = std::mem::size_of::<(IVec3, Arc<Section>)>() + 1;
        // An `Arc` allocation carries two reference counts.
        let arc_header = 2 * std::mem::size_of::<usize>();
        std::mem::size_of::<World>()
            + self.sections.capacity() * entry
            + self
                .sections
                .values()
                .map(|s| s.memory_bytes() + arc_header)
                .sum::<usize>()
    }

    /// Drops stale palette entries everywhere and removes all-air sections.
    pub fn compact(&mut self) {
        self.sections
            .par_iter_mut()
            .for_each(|(_, s)| Arc::make_mut(s).compact());
        self.sections.retain(|_, s| !s.is_air());
        self.sections.shrink_to_fit();
    }
}

/// Box of the non-air blocks of one section.
/// The box around the cells of the section at `key` whose block passes
/// `keep` (asked once per palette entry).
pub(crate) fn section_bounds(
    key: IVec3,
    s: &Section,
    keep: impl Fn(BlockId) -> bool,
) -> Option<IBox> {
    let full = IBox::of_section(key);
    match s {
        Section::Uniform(b) => keep(*b).then_some(full),
        Section::Paletted { palette, .. } => {
            let kept: Vec<bool> = palette.iter().map(|&b| keep(b)).collect();
            let mut found: Option<IBox> = None;
            for i in (0..VOLUME).filter(|&i| kept[s.palette_index(i)]) {
                let i = i as i32;
                let p = full.min + IVec3::new(i % SIDE, i / (SIDE * SIDE), (i / SIDE) % SIDE);
                let cell = IBox { min: p, max: p };
                found = Some(found.map_or(cell, |b| b.union(&cell)));
            }
            found
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::BlockId;

    fn block(name: &str) -> BlockId {
        BlockId::parse(name).unwrap()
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

    #[test]
    fn get_set_across_zero() {
        let mut w = World::new();
        let (s, d) = (block("stone"), block("dirt"));
        w.set(IVec3::new(-1, 0, 0), s);
        w.set(IVec3::new(0, 0, 0), d);
        assert_eq!(w.sections.len(), 2);
        assert_eq!(w.get(IVec3::new(-1, 0, 0)), s);
        assert_eq!(w.get(IVec3::new(0, 0, 0)), d);
        assert_eq!(w.get(IVec3::new(1, 0, 0)), BlockId::AIR);
        assert_eq!(w.get(IVec3::new(-1000, 5, 9)), BlockId::AIR);
    }

    #[test]
    fn bounds_ignore_air_and_stale_palette() {
        let mut w = World::new();
        assert_eq!(w.bounds(), None);
        w.set(IVec3::new(3, -4, 5), block("stone"));
        w.set(IVec3::new(-20, 7, 5), block("stone"));
        assert_eq!(
            w.bounds(),
            Some(IBox::new(IVec3::new(-20, -4, 5), IVec3::new(3, 7, 5)))
        );
        w.set(IVec3::new(3, -4, 5), BlockId::AIR);
        w.set(IVec3::new(-20, 7, 5), BlockId::AIR);
        assert_eq!(w.bounds(), None);
        assert_eq!(w.total_blocks(), 0);
    }

    #[test]
    fn set_many_matches_set() {
        let ids = [block("stone"), block("dirt"), block("glass"), BlockId::AIR];
        let mut rng = XorShift(12345);
        let cells: Vec<(IVec3, BlockId)> = (0..100_000)
            .map(|_| {
                let p = IVec3::new(rng.range(-50, 50), rng.range(-20, 20), rng.range(-50, 50));
                (p, ids[(rng.next() % 4) as usize])
            })
            .collect();
        let mut a = World::new();
        a.set_many(&cells);
        let mut b = World::new();
        for &(p, id) in &cells {
            b.set(p, id);
        }
        for x in -50..=50 {
            for y in -20..=20 {
                for z in -50..=50 {
                    let p = IVec3::new(x, y, z);
                    assert_eq!(a.get(p), b.get(p), "{p}");
                }
            }
        }
        assert_eq!(a.counts(), b.counts());
    }

    #[test]
    fn counts_sorted_most_used_first() {
        let mut w = World::new();
        let (s, d, g) = (block("stone"), block("dirt"), block("glass"));
        for x in 0..5 {
            w.set(IVec3::new(x, 0, 0), s);
        }
        for x in 0..2 {
            w.set(IVec3::new(x, 1, 0), g);
            w.set(IVec3::new(x, 2, 40), d);
        }
        // Dirt and glass tie: ordered by name.
        assert_eq!(w.counts(), vec![(s, 5), (d, 2), (g, 2)]);
        assert_eq!(w.total_blocks(), 9);
    }

    #[test]
    fn compact_removes_empty_sections() {
        let mut w = World::new();
        let s = block("stone");
        for x in -40..40 {
            w.set(IVec3::new(x, x, -x), s);
        }
        let full = w.memory_bytes();
        for x in -40..40 {
            w.set(IVec3::new(x, x, -x), BlockId::AIR);
        }
        w.compact();
        assert_eq!(w.sections.len(), 0);
        assert!(w.memory_bytes() < full);
        assert!(w.memory_bytes() < 1024, "{}", w.memory_bytes());
    }

    #[test]
    fn compact_keeps_blocks() {
        let mut w = World::new();
        let s = block("stone");
        w.set(IVec3::new(1, 2, 3), s);
        w.set(IVec3::new(1, 2, 4), block("dirt"));
        w.set(IVec3::new(1, 2, 4), BlockId::AIR);
        w.compact();
        assert_eq!(w.get(IVec3::new(1, 2, 3)), s);
        assert_eq!(w.counts(), vec![(s, 1)]);
    }

    #[test]
    fn read_section_reports_missing_uniform_and_cells() {
        let mut w = World::new();
        let (s, d) = (block("stone"), block("dirt"));
        let mut out = [BlockId::AIR; 4096];
        assert_eq!(w.read_section(IVec3::ZERO, &mut out), SectionKind::Missing);
        w.fill(
            &crate::shape::Cuboid(IBox::new(IVec3::ZERO, IVec3::splat(15))),
            &crate::pattern::Pattern::Block(s),
        );
        assert_eq!(
            w.read_section(IVec3::ZERO, &mut out),
            SectionKind::Uniform(s)
        );
        w.set(IVec3::new(1, 2, 3), d);
        assert_eq!(w.read_section(IVec3::ZERO, &mut out), SectionKind::Cells);
        assert_eq!(out[1 + 3 * 16 + 2 * 256], d);
        assert_eq!(out[0], s);
        // An all-air section left behind reads as missing.
        let mut a = World::new();
        a.set(IVec3::new(-1, -1, -1), s);
        a.set(IVec3::new(-1, -1, -1), BlockId::AIR);
        assert_eq!(
            a.read_section(IVec3::splat(-1), &mut out),
            SectionKind::Missing
        );
        assert_eq!(w.section_keys(), vec![IVec3::ZERO]);
    }

    #[test]
    fn clearing_everything_reports_the_sections_it_emptied() {
        let mut w = World::new();
        w.set(IVec3::new(1, 1, 1), block("stone"));
        w.set(IVec3::new(40, 1, 1), block("stone"));
        w.take_dirty();
        w.clear_all();
        assert_eq!(w.total_blocks(), 0);
        let mut d = w.take_dirty();
        d.sort_by_key(|k| k.to_array());
        assert_eq!(d, vec![IVec3::new(0, 0, 0), IVec3::new(2, 0, 0)]);
    }

    #[test]
    fn dirty_sections_are_reported_once() {
        let mut w = World::new();
        let s = block("stone");
        assert!(w.take_dirty().is_empty());
        w.set(IVec3::new(1, 1, 1), s);
        w.set(IVec3::new(20, 1, 1), s);
        w.set(IVec3::new(2, 1, 1), s);
        let mut d = w.take_dirty();
        d.sort_by_key(|k| k.to_array());
        assert_eq!(d, vec![IVec3::new(0, 0, 0), IVec3::new(1, 0, 0)]);
        assert!(w.take_dirty().is_empty());
        w.fill(
            &crate::shape::Ellipsoid::sphere(IVec3::new(8, 8, 8), 12.0),
            &crate::pattern::Pattern::Block(s),
        );
        assert!(w.take_dirty().len() > 1);
        // Removing the last block still reports the section: its mesh must go.
        let mut x = World::new();
        x.set(IVec3::ZERO, s);
        x.take_dirty();
        x.set(IVec3::ZERO, BlockId::AIR);
        assert_eq!(x.take_dirty(), vec![IVec3::ZERO]);
    }
}
