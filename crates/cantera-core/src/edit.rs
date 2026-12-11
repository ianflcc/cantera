//! Hand edits on top of an immutable base grid, with undo/redo. Edits are
//! stored by position and block name, so a recomputed base (another palette)
//! keeps them. Cloning an [`EditedGrid`] is cheap (the overlay is shared
//! until one copy changes), so background work can take a snapshot.

use crate::grid::BlockGrid;
use glam::UVec3;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;

/// Index into [`EditedGrid::names`]; 0 is air. Stable for the grid's lifetime.
pub type BlockRef = u32;

const AIR: &str = "minecraft:air";

#[derive(Debug, Clone, PartialEq)]
pub struct CellChange {
    pub pos: UVec3,
    /// `None`: the base showed through before this change.
    pub before: Option<BlockRef>,
    pub after: BlockRef,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EditKind {
    Place,
    Remove,
    Paint,
    /// A region operation: fill, clear or replace inside a selection.
    Region,
    Replace {
        from: String,
        to: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub kind: EditKind,
    pub changes: Vec<CellChange>,
}

impl Edit {
    /// Approximate memory held by this edit in the undo history.
    pub fn bytes(&self) -> usize {
        let names = match &self.kind {
            EditKind::Replace { from, to } => from.len() + to.len(),
            _ => 0,
        };
        std::mem::size_of::<Edit>() + self.changes.len() * std::mem::size_of::<CellChange>() + names
    }
}

#[derive(Clone)]
pub struct EditedGrid {
    base: Arc<BlockGrid>,
    names: Vec<String>,
    index: HashMap<String, BlockRef>,
    /// Base palette index -> name ref.
    base_map: Vec<BlockRef>,
    /// Cells per name ref in the base.
    base_counts: Vec<u64>,
    overlay: Arc<HashMap<UVec3, BlockRef>>,
}

impl EditedGrid {
    pub fn new(base: Arc<BlockGrid>) -> Self {
        let mut g = EditedGrid {
            base: base.clone(),
            names: vec![AIR.to_string()],
            index: HashMap::from([(AIR.to_string(), 0)]),
            base_map: Vec::new(),
            base_counts: Vec::new(),
            overlay: Arc::new(HashMap::new()),
        };
        g.set_base(base);
        g
    }

    fn set_base(&mut self, base: Arc<BlockGrid>) {
        self.base_map = base.palette.iter().map(|id| self.intern(id)).collect();
        let mut counts = vec![0u64; self.names.len()];
        for &c in &base.cells {
            counts[self.base_map[c as usize] as usize] += 1;
        }
        self.base_counts = counts;
        self.base = base;
    }

    pub fn size(&self) -> UVec3 {
        self.base.size
    }

    pub fn base(&self) -> &Arc<BlockGrid> {
        &self.base
    }

    fn contains(&self, p: UVec3) -> bool {
        p.cmplt(self.base.size).all()
    }

    pub fn cell(&self, p: UVec3) -> BlockRef {
        match self.overlay.get(&p) {
            Some(&r) => r,
            None => self.base_map[self.base.cells[self.base.index(p)] as usize],
        }
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn intern(&mut self, id: &str) -> BlockRef {
        if let Some(&r) = self.index.get(id) {
            return r;
        }
        let r = self.names.len() as BlockRef;
        self.names.push(id.to_string());
        self.index.insert(id.to_string(), r);
        r
    }

    /// Changes that set each cell to its block; no-op and out-of-bounds
    /// cells are left out.
    pub fn plan_set(&self, kind: EditKind, cells: &[(UVec3, BlockRef)]) -> Edit {
        let mut pending: HashMap<UVec3, BlockRef> = HashMap::new();
        let mut changes = Vec::new();
        for &(pos, after) in cells {
            if !self.contains(pos) {
                continue;
            }
            let before = match pending.get(&pos) {
                Some(&r) => Some(r),
                None => self.overlay.get(&pos).copied(),
            };
            let current = pending.get(&pos).copied().unwrap_or_else(|| self.cell(pos));
            if current == after {
                continue;
            }
            pending.insert(pos, after);
            changes.push(CellChange { pos, before, after });
        }
        Edit { kind, changes }
    }

    /// Changes that set the cells of `cells` to `after` where `only_if`
    /// accepts the block now there. The cells must be distinct (a region
    /// is); out-of-bounds and no-op cells are left out. Unlike
    /// [`EditedGrid::plan_set`] it keeps no per-cell bookkeeping, so it
    /// stays cheap for regions of millions of cells.
    pub fn plan_fill(
        &self,
        kind: EditKind,
        cells: impl IntoIterator<Item = UVec3>,
        after: BlockRef,
        only_if: impl Fn(BlockRef) -> bool,
    ) -> Edit {
        let changes = cells
            .into_iter()
            .filter(|&pos| self.contains(pos))
            .filter_map(|pos| {
                let current = self.cell(pos);
                (current != after && only_if(current)).then(|| CellChange {
                    pos,
                    before: self.overlay.get(&pos).copied(),
                    after,
                })
            })
            .collect();
        Edit { kind, changes }
    }

    /// Position of a base cell index (inverse of [`BlockGrid::index`]).
    fn position(&self, i: usize) -> UVec3 {
        let s = self.base.size;
        let (w, l) = (s.x as usize, s.z as usize);
        UVec3::new((i % w) as u32, (i / (w * l)) as u32, ((i / w) % l) as u32)
    }

    /// Every cell currently showing `from` becomes `to`. One pass over the
    /// base plus one over the overlay, so it stays fast on huge grids.
    pub fn plan_replace(&mut self, from: &str, to: &str) -> Edit {
        let to_ref = self.intern(to);
        let kind = EditKind::Replace {
            from: from.to_string(),
            to: to.to_string(),
        };
        let from_ref = match self.index.get(from) {
            Some(&r) if r != to_ref => r,
            _ => {
                return Edit {
                    kind,
                    changes: Vec::new(),
                }
            }
        };
        let mut changes: Vec<CellChange> = self
            .base
            .cells
            .iter()
            .enumerate()
            .filter(|(_, &c)| self.base_map[c as usize] == from_ref)
            .map(|(i, _)| self.position(i))
            .filter(|p| !self.overlay.contains_key(p))
            .map(|pos| CellChange {
                pos,
                before: None,
                after: to_ref,
            })
            .collect();
        changes.extend(
            self.overlay
                .iter()
                .filter(|(_, &r)| r == from_ref)
                .map(|(&pos, &r)| CellChange {
                    pos,
                    before: Some(r),
                    after: to_ref,
                }),
        );
        Edit { kind, changes }
    }

    pub fn apply(&mut self, e: &Edit) {
        let overlay = Arc::make_mut(&mut self.overlay);
        for c in &e.changes {
            overlay.insert(c.pos, c.after);
        }
    }

    pub fn revert(&mut self, e: &Edit) {
        let overlay = Arc::make_mut(&mut self.overlay);
        for c in e.changes.iter().rev() {
            match c.before {
                Some(r) => overlay.insert(c.pos, r),
                None => overlay.remove(&c.pos),
            };
        }
    }

    /// The edited cells and their blocks, by name (for saving a project).
    pub fn overlay_cells(&self) -> Vec<(UVec3, &str)> {
        let mut out: Vec<(UVec3, &str)> = self
            .overlay
            .iter()
            .map(|(&p, &r)| (p, self.names[r as usize].as_str()))
            .collect();
        out.sort_by_key(|(p, _)| (p.y, p.z, p.x));
        out
    }

    /// Sets cells directly, outside the undo history (loading a project).
    /// Out-of-bounds cells are skipped; returns how many were set.
    pub fn restore_overlay<'a>(
        &mut self,
        cells: impl IntoIterator<Item = (UVec3, &'a str)>,
    ) -> usize {
        let mut n = 0;
        for (pos, id) in cells {
            if self.contains(pos) {
                let r = self.intern(id);
                Arc::make_mut(&mut self.overlay).insert(pos, r);
                n += 1;
            }
        }
        n
    }

    /// Swaps the base for one of the same size, keeping every edit. Returns
    /// `false` (and changes nothing) when the size differs.
    pub fn rebase(&mut self, base: Arc<BlockGrid>) -> bool {
        if base.size != self.base.size {
            return false;
        }
        self.set_base(base);
        true
    }

    pub fn overlay_len(&self) -> usize {
        self.overlay.len()
    }

    pub fn overlay_blocks(&self) -> BTreeSet<&str> {
        self.overlay
            .values()
            .map(|&r| self.names[r as usize].as_str())
            .collect()
    }

    /// Cells per name ref after the edits.
    fn ref_counts(&self) -> Vec<u64> {
        let mut n = self.base_counts.clone();
        n.resize(self.names.len(), 0);
        for (&pos, &after) in self.overlay.iter() {
            let under = self.base_map[self.base.cells[self.base.index(pos)] as usize];
            n[under as usize] -= 1;
            n[after as usize] += 1;
        }
        n
    }

    /// Non-air blocks, most used first (same order as [`BlockGrid::counts`]).
    pub fn counts(&self) -> Vec<(String, u64)> {
        let mut out: Vec<(String, u64)> = self
            .ref_counts()
            .into_iter()
            .enumerate()
            .skip(1)
            .filter(|(_, n)| *n > 0)
            .map(|(r, n)| (self.names[r].clone(), n))
            .collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// The edited result as a plain grid (for export): air at 0, only ids
    /// that are actually used.
    pub fn materialize(&self) -> BlockGrid {
        let used = self.ref_counts();
        let mut palette = vec![AIR.to_string()];
        let mut remap = vec![0u16; self.names.len()];
        for (r, &n) in used.iter().enumerate().skip(1) {
            if n > 0 {
                remap[r] = palette.len() as u16;
                palette.push(self.names[r].clone());
            }
        }
        let mut cells: Vec<u16> = self
            .base
            .cells
            .iter()
            .map(|&c| remap[self.base_map[c as usize] as usize])
            .collect();
        for (&pos, &r) in self.overlay.iter() {
            cells[self.base.index(pos)] = remap[r as usize];
        }
        BlockGrid {
            size: self.base.size,
            palette,
            cells,
        }
    }
}

/// Undo/redo history, bounded by memory: past the limit the oldest edits
/// leave the history (they stay applied).
pub struct EditStack {
    done: VecDeque<Edit>,
    undone: Vec<Edit>,
    bytes: usize,
    limit: usize,
}

impl EditStack {
    pub const DEFAULT_LIMIT: usize = 256 * 1024 * 1024;

    pub fn new(limit_bytes: usize) -> Self {
        EditStack {
            done: VecDeque::new(),
            undone: Vec::new(),
            bytes: 0,
            limit: limit_bytes,
        }
    }

    /// Applies `e` and records it. Returns `true` when old history had to
    /// be dropped to stay under the limit. Empty edits are ignored.
    pub fn push(&mut self, grid: &mut EditedGrid, e: Edit) -> bool {
        if e.changes.is_empty() {
            return false;
        }
        grid.apply(&e);
        self.push_applied(e)
    }

    /// Records an edit that is already applied (it was applied to a copy of
    /// the grid in the background). Same result as [`EditStack::push`].
    pub fn push_applied(&mut self, e: Edit) -> bool {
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

    pub fn undo(&mut self, grid: &mut EditedGrid) -> bool {
        match self.done.pop_back() {
            Some(e) => {
                grid.revert(&e);
                self.undone.push(e);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self, grid: &mut EditedGrid) -> bool {
        match self.undone.pop() {
            Some(e) => {
                grid.apply(&e);
                self.done.push_back(e);
                true
            }
            None => false,
        }
    }

    /// The edit `undo` would revert.
    pub fn next_undo(&self) -> Option<&Edit> {
        self.done.back()
    }

    /// The edit `redo` would re-apply.
    pub fn next_redo(&self) -> Option<&Edit> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::test_support::sample_grid;

    const STONE: &str = "minecraft:stone";
    const DIRT: &str = "minecraft:dirt";
    const OAK: &str = "minecraft:oak_planks";

    fn stone3() -> Arc<BlockGrid> {
        Arc::new(BlockGrid {
            size: UVec3::splat(3),
            palette: vec!["minecraft:air".into(), STONE.into()],
            cells: vec![1; 27],
        })
    }

    fn name(g: &EditedGrid, p: UVec3) -> &str {
        &g.names()[g.cell(p) as usize]
    }

    fn all_cells(size: UVec3) -> impl Iterator<Item = UVec3> {
        (0..size.y).flat_map(move |y| {
            (0..size.z).flat_map(move |z| (0..size.x).map(move |x| UVec3::new(x, y, z)))
        })
    }

    #[test]
    fn place_remove_paint_change_cells() {
        let mut g = EditedGrid::new(stone3());
        let dirt = g.intern(DIRT);
        let p = UVec3::new(1, 1, 1);
        let e = g.plan_set(EditKind::Paint, &[(p, dirt)]);
        g.apply(&e);
        assert_eq!(name(&g, p), DIRT);
        let e = g.plan_set(EditKind::Remove, &[(p, 0)]);
        g.apply(&e);
        assert_eq!(g.cell(p), 0);
        let e = g.plan_set(EditKind::Place, &[(p, dirt)]);
        g.apply(&e);
        assert_eq!(name(&g, p), DIRT);
        assert_eq!(name(&g, UVec3::ZERO), STONE);
    }

    #[test]
    fn undo_then_redo_restores_exact_grids() {
        let mut g = EditedGrid::new(Arc::new(sample_grid()));
        let mut stack = EditStack::new(EditStack::DEFAULT_LIMIT);
        let before = g.materialize();
        let dirt = g.intern(DIRT);
        let e = g.plan_set(
            EditKind::Paint,
            &[(UVec3::ZERO, dirt), (UVec3::new(1, 2, 3), 0)],
        );
        stack.push(&mut g, e);
        let after = g.materialize();
        assert_ne!(before, after);
        assert!(stack.undo(&mut g));
        assert_eq!(g.materialize(), before);
        assert!(!stack.undo(&mut g));
        assert!(stack.redo(&mut g));
        assert_eq!(g.materialize(), after);
        assert!(!stack.redo(&mut g));
    }

    #[test]
    fn replace_touches_only_source_cells() {
        let mut g = EditedGrid::new(Arc::new(sample_grid()));
        let e = g.plan_replace(STONE, DIRT);
        assert_eq!(e.changes.len(), 8);
        assert_eq!(
            e.kind,
            EditKind::Replace {
                from: STONE.into(),
                to: DIRT.into()
            }
        );
        g.apply(&e);
        assert_eq!(
            g.counts(),
            vec![(DIRT.to_string(), 8), (OAK.to_string(), 8)]
        );
    }

    #[test]
    fn replace_sees_edits_and_matches_plan_set() {
        let mut g = EditedGrid::new(Arc::new(sample_grid()));
        let dirt = g.intern(DIRT);
        let stone = g.intern(STONE);
        // One stone cell painted dirt, one air cell painted stone.
        let air_cell = UVec3::ZERO;
        let stone_cell = all_cells(g.size()).find(|&p| g.cell(p) == stone).unwrap();
        let e = g.plan_set(EditKind::Paint, &[(stone_cell, dirt), (air_cell, stone)]);
        g.apply(&e);
        let e = g.plan_replace(STONE, OAK);
        let oak = g.intern(OAK);
        let mut got: Vec<UVec3> = e.changes.iter().map(|c| c.pos).collect();
        got.sort_by_key(|p| (p.y, p.z, p.x));
        let mut want: Vec<UVec3> = all_cells(g.size())
            .filter(|&p| g.cell(p) == stone)
            .collect();
        want.sort_by_key(|p| (p.y, p.z, p.x));
        assert_eq!(got, want);
        assert!(got.contains(&air_cell) && !got.contains(&stone_cell));
        let painted = e.changes.iter().find(|c| c.pos == air_cell).unwrap();
        assert_eq!(painted.before, Some(stone), "keeps the overlay value");
        let mut stack = EditStack::new(EditStack::DEFAULT_LIMIT);
        let before = g.materialize();
        stack.push(&mut g, e);
        assert!(all_cells(g.size()).all(|p| g.cell(p) != stone));
        assert!(all_cells(g.size()).any(|p| g.cell(p) == oak));
        stack.undo(&mut g);
        assert_eq!(g.materialize(), before);
        assert!(g.plan_replace(OAK, OAK).changes.is_empty());
        assert!(g.plan_replace("minecraft:nope", OAK).changes.is_empty());
    }

    #[test]
    fn clones_are_independent_snapshots() {
        let mut g = EditedGrid::new(stone3());
        let snapshot = g.clone();
        let e = g.plan_set(EditKind::Remove, &[(UVec3::ZERO, 0)]);
        g.apply(&e);
        assert_eq!(g.cell(UVec3::ZERO), 0);
        assert_eq!(name(&snapshot, UVec3::ZERO), STONE);
    }

    #[test]
    fn push_applied_records_without_applying() {
        let mut g = EditedGrid::new(stone3());
        let mut copy = g.clone();
        let e = copy.plan_set(EditKind::Remove, &[(UVec3::ZERO, 0)]);
        copy.apply(&e);
        let mut stack = EditStack::new(EditStack::DEFAULT_LIMIT);
        stack.push_applied(e);
        assert_eq!(
            name(&g, UVec3::ZERO),
            STONE,
            "the stack does not touch grids"
        );
        assert!(stack.undo(&mut copy));
        assert_eq!(name(&copy, UVec3::ZERO), STONE);
        assert!(stack.redo(&mut g));
        assert_eq!(g.cell(UVec3::ZERO), 0);
    }

    #[test]
    fn overlay_cells_roundtrip_through_restore() {
        let mut g = EditedGrid::new(Arc::new(sample_grid()));
        let dirt = g.intern(DIRT);
        let e = g.plan_set(
            EditKind::Paint,
            &[(UVec3::new(1, 2, 3), dirt), (UVec3::X, 0)],
        );
        g.apply(&e);
        let saved: Vec<(UVec3, String)> = g
            .overlay_cells()
            .into_iter()
            .map(|(p, id)| (p, id.to_string()))
            .collect();
        assert_eq!(
            saved,
            [
                (UVec3::X, "minecraft:air".to_string()),
                (UVec3::new(1, 2, 3), DIRT.to_string())
            ]
        );
        let mut fresh = EditedGrid::new(Arc::new(sample_grid()));
        let n = fresh.restore_overlay(
            saved
                .iter()
                .map(|(p, id)| (*p, id.as_str()))
                .chain([(UVec3::splat(9), STONE)]),
        );
        assert_eq!(n, 2, "out of bounds is skipped");
        assert_eq!(fresh.materialize(), g.materialize());
    }

    #[test]
    fn materialize_equals_applying_in_order() {
        let base = sample_grid();
        let mut g = EditedGrid::new(Arc::new(base.clone()));
        let mut stack = EditStack::new(EditStack::DEFAULT_LIMIT);
        let dirt = g.intern(DIRT);
        let gold = g.intern("minecraft:gold_block");
        let a = UVec3::new(0, 1, 2);
        let b = UVec3::new(1, 0, 0);
        for (kind, cells) in [
            (EditKind::Paint, vec![(a, dirt), (b, dirt)]),
            (EditKind::Remove, vec![(b, 0)]),
            (EditKind::Paint, vec![(a, gold)]),
        ] {
            let e = g.plan_set(kind, &cells);
            stack.push(&mut g, e);
        }
        let mut expected: Vec<String> = base
            .cells
            .iter()
            .map(|&c| base.palette[c as usize].clone())
            .collect();
        expected[base.index(a)] = "minecraft:gold_block".into();
        expected[base.index(b)] = "minecraft:air".into();
        let m = g.materialize();
        assert_eq!(m.size, base.size);
        assert_eq!(m.palette[0], "minecraft:air");
        let got: Vec<String> = m
            .cells
            .iter()
            .map(|&c| m.palette[c as usize].clone())
            .collect();
        assert_eq!(got, expected);
        assert!(
            !m.palette.contains(&DIRT.to_string()),
            "unused ids are dropped"
        );
    }

    #[test]
    fn counts_match_materialize() {
        let mut g = EditedGrid::new(Arc::new(sample_grid()));
        let dirt = g.intern(DIRT);
        let e = g.plan_set(
            EditKind::Paint,
            &[
                (UVec3::ZERO, dirt),
                (UVec3::new(1, 0, 0), dirt),
                (UVec3::new(0, 2, 3), 0),
            ],
        );
        g.apply(&e);
        assert_eq!(g.counts(), g.materialize().counts());
    }

    #[test]
    fn rebase_keeps_overlay_with_new_palette_indices() {
        let mut g = EditedGrid::new(Arc::new(sample_grid()));
        let dirt = g.intern(DIRT);
        let e = g.plan_set(EditKind::Paint, &[(UVec3::ZERO, dirt)]);
        g.apply(&e);
        let base2 = BlockGrid {
            size: UVec3::new(2, 3, 4),
            palette: vec!["minecraft:air".into(), OAK.into(), STONE.into()],
            cells: vec![1; 24],
        };
        assert!(g.rebase(Arc::new(base2)));
        assert_eq!(name(&g, UVec3::ZERO), DIRT);
        assert_eq!(name(&g, UVec3::new(1, 0, 0)), OAK);
        assert_eq!(g.cell(UVec3::ZERO), dirt, "refs stay valid");
    }

    #[test]
    fn undone_edit_reveals_new_base() {
        let mut g = EditedGrid::new(Arc::new(sample_grid()));
        let mut stack = EditStack::new(EditStack::DEFAULT_LIMIT);
        let dirt = g.intern(DIRT);
        let e = g.plan_set(EditKind::Paint, &[(UVec3::ZERO, dirt)]);
        stack.push(&mut g, e);
        let base2 = BlockGrid {
            size: UVec3::new(2, 3, 4),
            palette: vec!["minecraft:air".into(), OAK.into()],
            cells: vec![1; 24],
        };
        g.rebase(Arc::new(base2));
        stack.undo(&mut g);
        assert_eq!(name(&g, UVec3::ZERO), OAK);
    }

    #[test]
    fn rebase_rejects_other_size() {
        let mut g = EditedGrid::new(Arc::new(sample_grid()));
        let before = g.materialize();
        assert!(!g.rebase(stone3()));
        assert_eq!(g.materialize(), before);
    }

    #[test]
    fn memory_limit_trims_oldest_history_not_result() {
        let mut g = EditedGrid::new(stone3());
        let dirt = g.intern(DIRT);
        let cells = [
            UVec3::new(0, 0, 0),
            UVec3::new(1, 0, 0),
            UVec3::new(2, 0, 0),
        ];
        let one = g.plan_set(EditKind::Paint, &[(cells[0], dirt)]).bytes();
        let mut stack = EditStack::new(2 * one);
        let mut trimmed = Vec::new();
        for p in cells {
            let e = g.plan_set(EditKind::Paint, &[(p, dirt)]);
            trimmed.push(stack.push(&mut g, e));
        }
        assert_eq!(trimmed, [false, false, true]);
        assert_eq!(stack.len(), 2);
        assert_eq!(
            g.counts(),
            vec![(STONE.to_string(), 24), (DIRT.to_string(), 3)]
        );
    }

    #[test]
    fn next_undo_and_redo_peek_the_edits() {
        let mut g = EditedGrid::new(stone3());
        let mut stack = EditStack::new(EditStack::DEFAULT_LIMIT);
        assert!(stack.next_undo().is_none());
        let e = g.plan_set(EditKind::Remove, &[(UVec3::ZERO, 0)]);
        stack.push(&mut g, e.clone());
        assert_eq!(stack.next_undo(), Some(&e));
        assert!(stack.next_redo().is_none());
        stack.undo(&mut g);
        assert_eq!(stack.next_redo(), Some(&e));
        assert!(stack.next_undo().is_none());
    }

    #[test]
    fn noop_and_out_of_bounds_cells_are_skipped() {
        let mut g = EditedGrid::new(stone3());
        let stone = g.intern(STONE);
        let e = g.plan_set(
            EditKind::Paint,
            &[(UVec3::ZERO, stone), (UVec3::splat(3), 0)],
        );
        assert!(e.changes.is_empty());
        let mut stack = EditStack::new(EditStack::DEFAULT_LIMIT);
        stack.push(&mut g, e);
        assert!(stack.is_empty());
        assert_eq!(all_cells(g.size()).count(), 27);
    }

    #[test]
    fn plan_fill_skips_no_ops_and_respects_the_filter() {
        let mut g = EditedGrid::new(std::sync::Arc::new(sample_grid()));
        let dirt = g.intern(DIRT);
        let all: Vec<UVec3> = (0..3)
            .flat_map(|y| (0..2).map(move |x| UVec3::new(x, y, 0)))
            .collect();
        let e = g.plan_fill(EditKind::Region, all.clone(), dirt, |_| true);
        assert!(e
            .changes
            .iter()
            .all(|c| c.after == dirt && c.before.is_none()));
        let air_only = g.plan_fill(EditKind::Region, all.clone(), dirt, |r| r == 0);
        assert!(air_only.changes.iter().all(|c| g.cell(c.pos) == 0));
        assert!(air_only.changes.len() < e.changes.len());
        g.apply(&e);
        let again = g.plan_fill(EditKind::Region, all, dirt, |_| true);
        assert!(again.changes.is_empty(), "already dirt");
        let outside = g.plan_fill(EditKind::Region, [UVec3::splat(99)], dirt, |_| true);
        assert!(outside.changes.is_empty());
    }
}
