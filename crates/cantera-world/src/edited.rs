//! Hand edits as a layer over a base [`World`]: the base can be swapped (a
//! script ran again) and the edits stay. The layer is a map of sections in
//! which [`NO_EDIT`] means "show the base"; air is an edit like any other
//! block. Cloning is cheap: layer sections are shared copy-on-write.

use crate::block::{BlockId, NO_EDIT};
use crate::geom::{local, section_key, IBox};
use crate::section::{Section, SIDE, VOLUME};
use crate::world::{SectionKind, World};
use cantera_core::edit::EditKind;
use glam::IVec3;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub enum WorldChange {
    /// One cell. `before` is the layer's state (`None`: no edit there).
    Cell {
        pos: IVec3,
        before: Option<BlockId>,
        after: BlockId,
    },
    /// Every cell of `region`, which lies inside one section and over which
    /// the layer was uniformly `before`.
    Box {
        region: IBox,
        before: Option<BlockId>,
        after: BlockId,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorldEdit {
    pub kind: EditKind,
    pub changes: Vec<WorldChange>,
}

impl WorldEdit {
    /// Approximate memory held by this edit in the undo history.
    pub fn bytes(&self) -> usize {
        let names = match &self.kind {
            EditKind::Replace { from, to } => from.len() + to.len(),
            _ => 0,
        };
        std::mem::size_of::<WorldEdit>()
            + self.changes.len() * std::mem::size_of::<WorldChange>()
            + names
    }
}

fn layer_value(b: BlockId) -> Option<BlockId> {
    (b != NO_EDIT).then_some(b)
}

/// World position of cell `i` of the section at `key`.
fn cell_pos(key: IVec3, i: usize) -> IVec3 {
    let i = i as i32;
    key * SIDE + IVec3::new(i % SIDE, i / (SIDE * SIDE), (i / SIDE) % SIDE)
}

fn box_cells(r: IBox) -> impl Iterator<Item = IVec3> {
    (r.min.y..=r.max.y).flat_map(move |y| {
        (r.min.z..=r.max.z).flat_map(move |z| (r.min.x..=r.max.x).map(move |x| IVec3::new(x, y, z)))
    })
}

/// `true` when some cell is not air (cave and void air count as air).
fn any_solid(cells: &[BlockId]) -> bool {
    let mut last_air = BlockId::AIR;
    cells.iter().any(|&b| {
        if b == BlockId::AIR || b == last_air {
            return false;
        }
        if b.is_air() {
            last_air = b;
            return false;
        }
        true
    })
}

#[derive(Clone, Copy)]
enum Target {
    Cell(usize),
    Region(IBox),
}

/// A base world plus a layer of hand edits.
#[derive(Clone)]
pub struct EditedWorld {
    base: Arc<World>,
    /// Never holds a `Uniform(NO_EDIT)` section.
    edits: Arc<FxHashMap<IVec3, Arc<Section>>>,
}

impl EditedWorld {
    pub fn new(base: Arc<World>) -> Self {
        EditedWorld {
            base,
            edits: Arc::default(),
        }
    }

    pub fn base(&self) -> &Arc<World> {
        &self.base
    }

    /// The base, unshared first if a snapshot still holds it.
    pub fn base_mut(&mut self) -> &mut World {
        Arc::make_mut(&mut self.base)
    }

    /// Swaps the base, keeping every edit.
    pub fn rebase(&mut self, base: Arc<World>) {
        self.base = base;
    }

    /// Applies `d` to the base, keeping every edit; see
    /// [`World::apply_delta`].
    pub fn apply_base_delta(&mut self, d: &crate::Delta) -> cantera_core::Result<Vec<IVec3>> {
        self.base_mut().apply_delta(d)
    }

    fn layer(&self, p: IVec3) -> Option<BlockId> {
        self.edits
            .get(&section_key(p))
            .and_then(|s| layer_value(s.get(local(p))))
    }

    pub fn get(&self, p: IVec3) -> BlockId {
        self.layer(p).unwrap_or_else(|| self.base.get(p))
    }

    /// The hand edit at `p`, if any (air included).
    pub fn edit_at(&self, p: IVec3) -> Option<BlockId> {
        self.layer(p)
    }

    /// A box around every block shown: the base's bounds and the non-air
    /// edits. Larger than needed where edits cleared base blocks.
    pub fn bounds(&self) -> Option<IBox> {
        let edits = self
            .edits
            .par_iter()
            .filter_map(|(&key, s)| {
                crate::world::section_bounds(key, s, |b| b != NO_EDIT && !b.is_air())
            })
            .reduce_with(|a, b| a.union(&b));
        match (self.base.bounds(), edits) {
            (Some(a), Some(b)) => Some(a.union(&b)),
            (a, b) => a.or(b),
        }
    }

    /// Number of edited cells.
    pub fn edit_count(&self) -> u64 {
        self.edits
            .values()
            .flat_map(|s| s.counts())
            .filter(|(b, _)| *b != NO_EDIT)
            .map(|(_, n)| n as u64)
            .sum()
    }

    /// Keys of the sections the base or the layer holds, each once.
    pub fn section_keys(&self) -> Vec<IVec3> {
        let mut keys: FxHashSet<IVec3> = self.base.sections.keys().copied().collect();
        keys.extend(self.edits.keys().copied());
        keys.into_iter().collect()
    }

    /// Writes the 4096 shown cells of the section at `key` into `out`
    /// (`x + z*16 + y*256`); `false` when they are all air.
    pub fn read_section(&self, key: IVec3, out: &mut [BlockId; 4096]) -> bool {
        match self.base.read_section(key, out) {
            SectionKind::Missing => out.fill(BlockId::AIR),
            SectionKind::Uniform(b) => out.fill(b),
            SectionKind::Cells => {}
        }
        match self.edits.get(&key).map(|s| &**s) {
            None => {}
            Some(Section::Uniform(b)) => out.fill(*b),
            Some(s) => {
                for (i, cell) in out.iter_mut().enumerate() {
                    let v = s.get(i);
                    if v != NO_EDIT {
                        *cell = v;
                    }
                }
            }
        }
        any_solid(out)
    }

    /// Changes that set each cell to its block. Cells that already show
    /// their block are left out; for a cell listed twice the last wins.
    pub fn plan_set(&self, kind: EditKind, cells: &[(IVec3, BlockId)]) -> WorldEdit {
        let mut index: FxHashMap<IVec3, usize> = FxHashMap::default();
        // (pos, layer before, shown before, after)
        let mut pending: Vec<(IVec3, Option<BlockId>, BlockId, BlockId)> = Vec::new();
        for &(pos, after) in cells {
            match index.get(&pos) {
                Some(&i) => pending[i].3 = after,
                None => {
                    index.insert(pos, pending.len());
                    let before = self.layer(pos);
                    let shown = before.unwrap_or_else(|| self.base.get(pos));
                    pending.push((pos, before, shown, after));
                }
            }
        }
        let changes = pending
            .into_iter()
            .filter(|c| c.2 != c.3)
            .map(|(pos, before, _, after)| WorldChange::Cell { pos, before, after })
            .collect();
        WorldEdit { kind, changes }
    }

    /// Changes that make every cell of `region` an edit of `block`, even
    /// where the base already shows it: the fill survives a new base. One
    /// [`WorldChange::Box`] per section where the layer is uniform.
    pub fn plan_fill(&self, kind: EditKind, region: IBox, block: BlockId) -> WorldEdit {
        let keys: Vec<IVec3> = region.sections().collect();
        let changes = keys
            .par_iter()
            .flat_map_iter(|&key| {
                let sub = region
                    .intersect(&IBox::of_section(key))
                    .expect("the region touches its own sections");
                let one = |before| {
                    vec![WorldChange::Box {
                        region: sub,
                        before,
                        after: block,
                    }]
                };
                match self.edits.get(&key).map(|s| &**s) {
                    None => one(None),
                    Some(Section::Uniform(b)) if *b == block => Vec::new(),
                    Some(Section::Uniform(b)) => one(Some(*b)),
                    Some(s) => box_cells(sub)
                        .filter_map(|pos| {
                            let v = s.get(local(pos));
                            (v != block).then(|| WorldChange::Cell {
                                pos,
                                before: layer_value(v),
                                after: block,
                            })
                        })
                        .collect(),
                }
            })
            .collect();
        WorldEdit { kind, changes }
    }

    /// Every cell showing `from` (inside `region`, or anywhere in the
    /// sections that exist) becomes `to`. Sections are scanned in parallel.
    pub fn plan_replace(&self, region: Option<IBox>, from: BlockId, to: BlockId) -> WorldEdit {
        let kind = EditKind::Replace {
            from: from.name().to_string(),
            to: to.name().to_string(),
        };
        if from == to {
            return WorldEdit {
                kind,
                changes: Vec::new(),
            };
        }
        let keys: Vec<IVec3> = match region {
            Some(r) => r.sections().collect(),
            None => self.section_keys(),
        };
        let changes = keys
            .par_iter()
            .flat_map_iter(|&key| self.replace_in_section(key, region, from, to))
            .collect();
        WorldEdit { kind, changes }
    }

    fn replace_in_section(
        &self,
        key: IVec3,
        region: Option<IBox>,
        from: BlockId,
        to: BlockId,
    ) -> Vec<WorldChange> {
        let full = IBox::of_section(key);
        let sub = match region {
            Some(r) => r
                .intersect(&full)
                .expect("the region touches its own sections"),
            None => full,
        };
        let layer = self.edits.get(&key).map(|s| &**s);
        let base = self.base.sections.get(&key).map(|s| &**s);
        let uniform = match (layer, base) {
            (Some(Section::Uniform(b)), _) => Some((Some(*b), *b)),
            (None, None) => Some((None, BlockId::AIR)),
            (None, Some(Section::Uniform(b))) => Some((None, *b)),
            _ => None,
        };
        if let Some((before, shown)) = uniform {
            return if shown == from {
                vec![WorldChange::Box {
                    region: sub,
                    before,
                    after: to,
                }]
            } else {
                Vec::new()
            };
        }
        box_cells(sub)
            .filter_map(|pos| {
                let i = local(pos);
                let before = layer.and_then(|s| layer_value(s.get(i)));
                let shown = before.unwrap_or_else(|| base.map_or(BlockId::AIR, |s| s.get(i)));
                (shown == from).then_some(WorldChange::Cell {
                    pos,
                    before,
                    after: to,
                })
            })
            .collect()
    }

    pub fn apply(&mut self, e: &WorldEdit) {
        self.write(e.changes.iter().map(|c| match *c {
            WorldChange::Cell { pos, after, .. } => {
                (section_key(pos), Target::Cell(local(pos)), after)
            }
            WorldChange::Box { region, after, .. } => {
                (section_key(region.min), Target::Region(region), after)
            }
        }));
    }

    pub fn revert(&mut self, e: &WorldEdit) {
        self.write(e.changes.iter().rev().map(|c| match *c {
            WorldChange::Cell { pos, before, .. } => (
                section_key(pos),
                Target::Cell(local(pos)),
                before.unwrap_or(NO_EDIT),
            ),
            WorldChange::Box { region, before, .. } => (
                section_key(region.min),
                Target::Region(region),
                before.unwrap_or(NO_EDIT),
            ),
        }));
    }

    /// Writes layer values, grouped by section and in parallel over
    /// sections; the order within a section is kept.
    fn write(&mut self, ops: impl Iterator<Item = (IVec3, Target, BlockId)>) {
        let mut groups: FxHashMap<IVec3, Vec<(Target, BlockId)>> = FxHashMap::default();
        for (key, t, v) in ops {
            groups.entry(key).or_default().push((t, v));
        }
        let edits = Arc::make_mut(&mut self.edits);
        let mut work: Vec<_> = groups
            .into_iter()
            .map(|(k, ops)| {
                let s = edits
                    .remove(&k)
                    .unwrap_or_else(|| Arc::new(Section::Uniform(NO_EDIT)));
                (k, s, ops)
            })
            .collect();
        work.par_iter_mut().for_each(|(key, s, ops)| {
            let full = IBox::of_section(*key);
            for &(t, v) in ops.iter() {
                match t {
                    Target::Cell(i) => Arc::make_mut(s).set(i, v),
                    Target::Region(r) if r == full => *s = Arc::new(Section::Uniform(v)),
                    Target::Region(r) => {
                        let s = Arc::make_mut(s);
                        for p in box_cells(r) {
                            s.set(local(p), v);
                        }
                    }
                }
            }
            if matches!(**s, Section::Paletted { .. }) {
                Arc::make_mut(s).compact();
            }
        });
        edits.extend(
            work.into_iter()
                .filter(|(_, s, _)| !matches!(**s, Section::Uniform(NO_EDIT)))
                .map(|(k, s, _)| (k, s)),
        );
    }

    /// The edited cells and their blocks, ordered by `(y, z, x)`.
    pub fn edits(&self) -> Vec<(IVec3, BlockId)> {
        let mut out: Vec<(IVec3, BlockId)> = self
            .edits
            .par_iter()
            .flat_map_iter(|(&key, s)| {
                (0..VOLUME)
                    .filter_map(move |i| layer_value(s.get(i)).map(|b| (cell_pos(key, i), b)))
            })
            .collect();
        out.par_sort_unstable_by_key(|(p, _)| (p.y, p.z, p.x));
        out
    }

    /// The base with the edits written in, as a plain world (sections the
    /// layer does not touch stay shared with the base).
    pub fn materialize(&self) -> World {
        let mut w = (*self.base).clone();
        let edits = &self.edits;
        w.update_sections(edits.keys().copied(), |key, s| match &*edits[&key] {
            Section::Uniform(b) => *s = Section::Uniform(*b),
            layer => {
                for i in 0..VOLUME {
                    let v = layer.get(i);
                    if v != NO_EDIT {
                        s.set(i, v);
                    }
                }
                s.compact();
            }
        });
        w.take_dirty();
        w
    }

    /// Non-air blocks shown, most used first (ties by name), like
    /// [`World::counts`]: the base's counts corrected section by section.
    pub fn counts(&self) -> Vec<(BlockId, u64)> {
        let delta = self
            .edits
            .par_iter()
            .fold(
                FxHashMap::default,
                |mut acc: FxHashMap<BlockId, i64>, (key, layer)| {
                    let base = self.base.sections.get(key);
                    match &**layer {
                        Section::Uniform(b) => {
                            match base {
                                Some(s) => {
                                    for (u, n) in s.counts() {
                                        *acc.entry(u).or_insert(0) -= n as i64;
                                    }
                                }
                                None => *acc.entry(BlockId::AIR).or_insert(0) -= VOLUME as i64,
                            }
                            *acc.entry(*b).or_insert(0) += VOLUME as i64;
                        }
                        layer => {
                            for i in 0..VOLUME {
                                let v = layer.get(i);
                                if v != NO_EDIT {
                                    let under = base.map_or(BlockId::AIR, |s| s.get(i));
                                    *acc.entry(under).or_insert(0) -= 1;
                                    *acc.entry(v).or_insert(0) += 1;
                                }
                            }
                        }
                    }
                    acc
                },
            )
            .reduce(FxHashMap::default, |mut a, b| {
                for (k, v) in b {
                    *a.entry(k).or_insert(0) += v;
                }
                a
            });
        let mut totals: FxHashMap<BlockId, i64> = self
            .base
            .counts()
            .into_iter()
            .map(|(b, n)| (b, n as i64))
            .collect();
        for (b, d) in delta {
            *totals.entry(b).or_insert(0) += d;
        }
        let mut out: Vec<(BlockId, u64)> = totals
            .into_iter()
            .filter(|&(b, n)| n > 0 && !b.is_air())
            .map(|(b, n)| (b, n as u64))
            .collect();
        out.sort_by_cached_key(|&(b, n)| (std::cmp::Reverse(n), b.name()));
        out
    }
}

/// Undo/redo history for an [`EditedWorld`], bounded by memory: past the
/// limit the oldest edits leave the history (they stay applied). Same
/// semantics as `cantera_core::edit::EditStack`.
pub struct WorldEditStack {
    done: VecDeque<WorldEdit>,
    undone: Vec<WorldEdit>,
    bytes: usize,
    limit: usize,
}

impl WorldEditStack {
    pub const DEFAULT_LIMIT: usize = 256 * 1024 * 1024;

    pub fn new(limit_bytes: usize) -> Self {
        WorldEditStack {
            done: VecDeque::new(),
            undone: Vec::new(),
            bytes: 0,
            limit: limit_bytes,
        }
    }

    /// Applies `e` and records it. Returns `true` when old history had to
    /// be dropped to stay under the limit. Empty edits are ignored.
    pub fn push(&mut self, w: &mut EditedWorld, e: WorldEdit) -> bool {
        if e.changes.is_empty() {
            return false;
        }
        w.apply(&e);
        self.push_applied(e)
    }

    /// Records an edit that is already applied. Same result as
    /// [`WorldEditStack::push`].
    pub fn push_applied(&mut self, e: WorldEdit) -> bool {
        if e.changes.is_empty() {
            return false;
        }
        for old in self.undone.drain(..) {
            self.bytes -= old.bytes();
        }
        self.bytes += e.bytes();
        self.done.push_back(e);
        let mut trimmed = false;
        while self.bytes > self.limit {
            let Some(old) = self.done.pop_front() else {
                break;
            };
            self.bytes -= old.bytes();
            trimmed = true;
        }
        trimmed
    }

    pub fn undo(&mut self, w: &mut EditedWorld) -> bool {
        match self.done.pop_back() {
            Some(e) => {
                w.revert(&e);
                self.undone.push(e);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self, w: &mut EditedWorld) -> bool {
        match self.undone.pop() {
            Some(e) => {
                w.apply(&e);
                self.done.push_back(e);
                true
            }
            None => false,
        }
    }

    /// The edit `undo` would revert.
    pub fn next_undo(&self) -> Option<&WorldEdit> {
        self.done.back()
    }

    /// The edit `redo` would re-apply.
    pub fn next_redo(&self) -> Option<&WorldEdit> {
        self.undone.last()
    }

    /// Edits that can be undone.
    pub fn len(&self) -> usize {
        self.done.len()
    }

    pub fn is_empty(&self) -> bool {
        self.done.is_empty()
    }

    pub fn clear(&mut self) {
        self.done.clear();
        self.undone.clear();
        self.bytes = 0;
    }
}
