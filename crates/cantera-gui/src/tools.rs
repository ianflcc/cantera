//! Block editing tools: what a click with each tool does to the grid, plus
//! brushes, mirror symmetry and region (selection) operations.

use crate::view::pick::{neighbor, Hit};
use cantera_core::{BlockRef, Edit, EditKind, EditedGrid};
use glam::{IVec3, UVec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Orbit,
    Place,
    Remove,
    Paint,
    Eyedropper,
    /// Marks the two corners of a region.
    Select,
}

impl Tool {
    /// Tools in toolbar order with their labels; keys 1-5 pick the editing ones.
    pub const ALL: [(Tool, &'static str); 6] = [
        (Tool::Orbit, "Orbit"),
        (Tool::Place, "Place"),
        (Tool::Remove, "Remove"),
        (Tool::Paint, "Paint"),
        (Tool::Eyedropper, "Eyedropper"),
        (Tool::Select, "Select"),
    ];

    /// Tools whose clicks use the brush and the symmetry.
    pub fn uses_brush(self) -> bool {
        matches!(self, Tool::Place | Tool::Remove | Tool::Paint)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrushShape {
    Cube,
    Sphere,
}

/// The cells one click touches around its center.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brush {
    /// 0 is a single cell, 1 a 3×3×3 cube, 2 a 5×5×5 one...
    pub radius: u32,
    pub shape: BrushShape,
}

impl Default for Brush {
    fn default() -> Self {
        Brush {
            radius: 0,
            shape: BrushShape::Cube,
        }
    }
}

/// Largest brush radius offered.
pub const MAX_RADIUS: u32 = 8;

/// Axes to mirror across, through the middle of the grid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Symmetry {
    pub x: bool,
    pub y: bool,
    pub z: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ToolOptions {
    pub brush: Brush,
    pub symmetry: Symmetry,
}

/// The cells of `brush` around `center` that lie inside the grid.
pub fn brush_cells(center: UVec3, brush: Brush, size: UVec3) -> Vec<UVec3> {
    let r = brush.radius.min(MAX_RADIUS) as i32;
    let c = center.as_ivec3();
    let mut cells = Vec::new();
    for dy in -r..=r {
        for dz in -r..=r {
            for dx in -r..=r {
                let d = IVec3::new(dx, dy, dz);
                if brush.shape == BrushShape::Sphere && d.length_squared() > r * r {
                    continue;
                }
                let p = c + d;
                if p.cmpge(IVec3::ZERO).all() && p.cmplt(size.as_ivec3()).all() {
                    cells.push(p.as_uvec3());
                }
            }
        }
    }
    cells
}

/// `cells` plus their mirror images across the enabled axes, without
/// repeats (cells on an axis of symmetry mirror onto themselves).
pub fn mirror_cells(cells: &[UVec3], size: UVec3, sym: Symmetry) -> Vec<UVec3> {
    let mut out: Vec<UVec3> = cells.to_vec();
    for (on, axis) in [(sym.x, 0usize), (sym.y, 1), (sym.z, 2)] {
        if !on {
            continue;
        }
        let flipped: Vec<UVec3> = out
            .iter()
            .map(|&p| {
                let mut q = p;
                q[axis] = size[axis] - 1 - p[axis];
                q
            })
            .collect();
        out.extend(flipped);
    }
    out.sort_by_key(|p| (p.y, p.z, p.x));
    out.dedup();
    out
}

pub enum ToolAction {
    Nothing,
    Edit(Edit),
    SetActive(BlockRef),
}

fn edit(e: Edit) -> ToolAction {
    if e.changes.is_empty() {
        ToolAction::Nothing
    } else {
        ToolAction::Edit(e)
    }
}

/// The cells a click at `center` affects: brush, then symmetry.
fn touched(center: UVec3, grid: &EditedGrid, opts: &ToolOptions) -> Vec<UVec3> {
    let size = grid.size();
    mirror_cells(&brush_cells(center, opts.brush, size), size, opts.symmetry)
}

/// `p` as a cell of a grid of `size`, when it lies inside it.
fn in_grid(size: UVec3, p: IVec3) -> Option<UVec3> {
    (p.cmpge(IVec3::ZERO).all() && p.cmplt(size.as_ivec3()).all()).then(|| p.as_uvec3())
}

/// What clicking `hit` with `tool` does; `active` is the block to place or
/// paint with.
pub fn apply_tool(
    tool: Tool,
    hit: Hit,
    active: BlockRef,
    grid: &EditedGrid,
    opts: &ToolOptions,
) -> ToolAction {
    let set = |kind: EditKind, center: UVec3, block: BlockRef, only_if: fn(BlockRef) -> bool| {
        let cells = touched(center, grid, opts);
        edit(grid.plan_fill(kind, cells, block, only_if))
    };
    match tool {
        Tool::Orbit | Tool::Select => ToolAction::Nothing,
        Tool::Place => match in_grid(grid.size(), neighbor(hit.cell, hit.face)) {
            Some(at) if active != 0 => set(EditKind::Place, at, active, |now| now == 0),
            _ => ToolAction::Nothing,
        },
        Tool::Remove => set(EditKind::Remove, hit.cell.as_uvec3(), 0, |_| true),
        Tool::Paint if active != 0 => {
            set(EditKind::Paint, hit.cell.as_uvec3(), active, |now| now != 0)
        }
        Tool::Paint => ToolAction::Nothing,
        Tool::Eyedropper => ToolAction::SetActive(grid.cell(hit.cell.as_uvec3())),
    }
}

/// The cells to outline under the cursor: where Place would put the new
/// block, the hit cell for the other tools, each with its mirror images.
pub fn outline_cells(tool: Tool, hit: Hit, size: UVec3, symmetry: Symmetry) -> Vec<UVec3> {
    let center = match tool {
        Tool::Orbit => None,
        Tool::Place => in_grid(size, neighbor(hit.cell, hit.face)),
        _ => Some(hit.cell.as_uvec3()),
    };
    match center {
        Some(c) if tool.uses_brush() => mirror_cells(&[c], size, symmetry),
        Some(c) => vec![c],
        None => Vec::new(),
    }
}

/// Two opposite corners of a box of cells; both are inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub a: UVec3,
    pub b: UVec3,
}

impl Selection {
    pub fn min(&self) -> UVec3 {
        self.a.min(self.b)
    }

    /// The last cell of the box (inclusive).
    pub fn max(&self) -> UVec3 {
        self.a.max(self.b)
    }

    pub fn len(&self) -> u64 {
        let d = self.max() - self.min() + UVec3::ONE;
        u64::from(d.x) * u64::from(d.y) * u64::from(d.z)
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// The box clamped to a grid of `size`; `None` when it lies outside.
    pub fn clamped(&self, size: UVec3) -> Option<Selection> {
        if size.cmpeq(UVec3::ZERO).any() {
            return None;
        }
        let last = size - UVec3::ONE;
        let (lo, hi) = (self.min(), self.max());
        lo.cmple(last).all().then(|| Selection {
            a: lo,
            b: hi.min(last),
        })
    }

    pub fn cells(&self) -> impl Iterator<Item = UVec3> {
        let (lo, hi) = (self.min(), self.max());
        (lo.y..=hi.y).flat_map(move |y| {
            (lo.z..=hi.z).flat_map(move |z| (lo.x..=hi.x).map(move |x| UVec3::new(x, y, z)))
        })
    }
}

/// Every cell of the selection becomes `block` (air included).
pub fn fill_selection(sel: Selection, block: BlockRef, grid: &EditedGrid) -> Edit {
    match sel.clamped(grid.size()) {
        Some(sel) => grid.plan_fill(EditKind::Region, sel.cells(), block, |_| true),
        None => Edit {
            kind: EditKind::Region,
            changes: Vec::new(),
        },
    }
}

/// Cells of the selection showing `from` become `to`.
pub fn replace_in_selection(
    sel: Selection,
    from: BlockRef,
    to: BlockRef,
    grid: &EditedGrid,
) -> Edit {
    match sel.clamped(grid.size()) {
        Some(sel) => grid.plan_fill(EditKind::Region, sel.cells(), to, |now| now == from),
        None => Edit {
            kind: EditKind::Region,
            changes: Vec::new(),
        },
    }
}

/// Hollows the box: the inside becomes air, the outer shell stays. A box
/// at most two cells thick in some direction has no inside, so it is
/// left as it is.
pub fn hollow_selection(sel: Selection, grid: &EditedGrid) -> Edit {
    let empty = Edit {
        kind: EditKind::Region,
        changes: Vec::new(),
    };
    let Some(sel) = sel.clamped(grid.size()) else {
        return empty;
    };
    let (lo, hi) = (sel.min(), sel.max());
    if (hi - lo).cmplt(UVec3::splat(2)).any() {
        return empty;
    }
    let inner = Selection {
        a: lo + UVec3::ONE,
        b: hi - UVec3::ONE,
    };
    grid.plan_fill(EditKind::Region, inner.cells(), 0, |_| true)
}

/// The cell to outline under the cursor, ignoring the brush (used by tests
/// of the single-cell case).
#[cfg(test)]
fn outline_cell(tool: Tool, hit: Hit, size: UVec3) -> Option<UVec3> {
    outline_cells(tool, hit, size, Symmetry::default())
        .first()
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cantera_core::BlockGrid;
    use glam::UVec3;
    use std::sync::Arc;

    /// 3³ grid: bottom layer stone, the rest air.
    fn grid() -> EditedGrid {
        let mut cells = vec![0; 27];
        cells[..9].fill(1);
        EditedGrid::new(Arc::new(BlockGrid {
            size: UVec3::splat(3),
            palette: vec!["minecraft:air".into(), "minecraft:stone".into()],
            cells,
        }))
    }

    fn changes(a: ToolAction) -> Vec<(UVec3, BlockRef)> {
        match a {
            ToolAction::Edit(e) => e.changes.iter().map(|c| (c.pos, c.after)).collect(),
            _ => panic!("expected an edit"),
        }
    }

    const TOP: Hit = Hit {
        cell: IVec3::new(1, 0, 1),
        face: 2,
    };

    #[test]
    fn place_goes_on_the_hit_face() {
        let mut g = grid();
        let dirt = g.intern("minecraft:dirt");
        let a = apply_tool(Tool::Place, TOP, dirt, &g, &ToolOptions::default());
        assert_eq!(changes(a), [(UVec3::new(1, 1, 1), dirt)]);
    }

    #[test]
    fn place_outside_grid_is_nothing() {
        let g = grid();
        let side = Hit {
            cell: IVec3::new(2, 0, 1),
            face: 0,
        };
        assert!(matches!(
            apply_tool(Tool::Place, side, 1, &g, &ToolOptions::default()),
            ToolAction::Nothing
        ));
        assert!(
            matches!(
                apply_tool(Tool::Place, TOP, 0, &g, &ToolOptions::default()),
                ToolAction::Nothing
            ),
            "placing air"
        );
    }

    #[test]
    fn remove_sets_air() {
        let g = grid();
        assert_eq!(
            changes(apply_tool(
                Tool::Remove,
                TOP,
                1,
                &g,
                &ToolOptions::default()
            )),
            [(TOP.cell.as_uvec3(), 0)]
        );
    }

    #[test]
    fn paint_changes_hit_cell() {
        let mut g = grid();
        let dirt = g.intern("minecraft:dirt");
        assert_eq!(
            changes(apply_tool(
                Tool::Paint,
                TOP,
                dirt,
                &g,
                &ToolOptions::default()
            )),
            [(TOP.cell.as_uvec3(), dirt)]
        );
    }

    #[test]
    fn paint_with_same_block_is_nothing() {
        let g = grid();
        assert!(matches!(
            apply_tool(Tool::Paint, TOP, 1, &g, &ToolOptions::default()),
            ToolAction::Nothing
        ));
    }

    #[test]
    fn eyedropper_sets_active() {
        let g = grid();
        assert!(matches!(
            apply_tool(Tool::Eyedropper, TOP, 0, &g, &ToolOptions::default()),
            ToolAction::SetActive(1)
        ));
    }

    #[test]
    fn place_outlines_the_new_cell() {
        let size = UVec3::splat(3);
        assert_eq!(
            outline_cell(Tool::Place, TOP, size),
            Some(UVec3::new(1, 1, 1))
        );
        assert_eq!(
            outline_cell(Tool::Paint, TOP, size),
            Some(TOP.cell.as_uvec3())
        );
        assert_eq!(
            outline_cell(Tool::Remove, TOP, size),
            Some(TOP.cell.as_uvec3())
        );
        assert_eq!(outline_cell(Tool::Orbit, TOP, size), None);
        let edge = Hit {
            cell: IVec3::new(2, 0, 1),
            face: 0,
        };
        assert_eq!(outline_cell(Tool::Place, edge, size), None);
    }

    #[test]
    fn orbit_does_nothing() {
        let g = grid();
        assert!(matches!(
            apply_tool(Tool::Orbit, TOP, 1, &g, &ToolOptions::default()),
            ToolAction::Nothing
        ));
    }

    fn opts(radius: u32, shape: BrushShape, symmetry: Symmetry) -> ToolOptions {
        ToolOptions {
            brush: Brush { radius, shape },
            symmetry,
        }
    }

    fn cells_of(a: ToolAction) -> Vec<UVec3> {
        let mut v: Vec<UVec3> = changes(a).into_iter().map(|c| c.0).collect();
        v.sort_by_key(|p| (p.y, p.z, p.x));
        v
    }

    #[test]
    fn cube_and_sphere_brushes() {
        let size = UVec3::splat(9);
        let c = UVec3::splat(4);
        let cube = |r| Brush {
            radius: r,
            shape: BrushShape::Cube,
        };
        assert_eq!(brush_cells(c, cube(0), size), [c]);
        assert_eq!(brush_cells(c, cube(1), size).len(), 27);
        assert_eq!(brush_cells(c, cube(2), size).len(), 125);
        let sphere = Brush {
            radius: 1,
            shape: BrushShape::Sphere,
        };
        // The center and its six face neighbors.
        assert_eq!(brush_cells(c, sphere, size).len(), 7);
    }

    #[test]
    fn brush_is_clipped_to_the_grid() {
        let size = UVec3::splat(3);
        let cube = Brush {
            radius: 1,
            shape: BrushShape::Cube,
        };
        assert_eq!(brush_cells(UVec3::ZERO, cube, size).len(), 8);
        assert_eq!(brush_cells(UVec3::new(2, 2, 2), cube, size).len(), 8);
        let huge = Brush {
            radius: 1000,
            shape: BrushShape::Cube,
        };
        assert_eq!(brush_cells(UVec3::ONE, huge, size).len(), 27);
    }

    #[test]
    fn mirror_across_one_and_two_axes() {
        let size = UVec3::new(5, 4, 5);
        let p = UVec3::new(1, 0, 1);
        let x = Symmetry {
            x: true,
            ..Symmetry::default()
        };
        assert_eq!(mirror_cells(&[p], size, x), [p, UVec3::new(3, 0, 1)]);
        let xz = Symmetry {
            x: true,
            z: true,
            ..Symmetry::default()
        };
        let all = mirror_cells(&[p], size, xz);
        assert_eq!(all.len(), 4);
        for q in [(1, 0, 1), (3, 0, 1), (1, 0, 3), (3, 0, 3)] {
            assert!(all.contains(&UVec3::new(q.0, q.1, q.2)), "{q:?}");
        }
        // z = 2 is the middle of 5: mirroring in z changes nothing there.
        let on_axis = UVec3::new(1, 0, 2);
        assert_eq!(mirror_cells(&[on_axis], size, xz).len(), 2);
    }

    #[test]
    fn a_cell_on_the_axis_is_not_doubled() {
        let size = UVec3::splat(5);
        let sym = Symmetry {
            x: true,
            y: true,
            z: true,
        };
        assert_eq!(mirror_cells(&[UVec3::splat(2)], size, sym).len(), 1);
        assert_eq!(mirror_cells(&[UVec3::ZERO], size, sym).len(), 8);
        let none = mirror_cells(&[UVec3::ZERO], size, Symmetry::default());
        assert_eq!(none, [UVec3::ZERO]);
    }

    #[test]
    fn mirror_stays_inside_the_grid() {
        let size = UVec3::new(7, 3, 2);
        let sym = Symmetry {
            x: true,
            y: true,
            z: true,
        };
        for p in brush_cells(
            UVec3::new(6, 2, 1),
            Brush {
                radius: 2,
                shape: BrushShape::Cube,
            },
            size,
        ) {
            assert!(mirror_cells(&[p], size, sym)
                .iter()
                .all(|q| q.cmplt(size).all()));
        }
    }

    #[test]
    fn place_with_a_brush_only_fills_air() {
        let mut g = grid();
        let dirt = g.intern("minecraft:dirt");
        let o = opts(1, BrushShape::Cube, Symmetry::default());
        // Around (1,1,1): the layer y=0 is stone, y=1 and y=2 are air.
        let cells = cells_of(apply_tool(Tool::Place, TOP, dirt, &g, &o));
        assert_eq!(cells.len(), 18);
        assert!(cells.iter().all(|c| c.y >= 1));
    }

    #[test]
    fn paint_with_a_brush_skips_air() {
        let mut g = grid();
        let dirt = g.intern("minecraft:dirt");
        let o = opts(1, BrushShape::Cube, Symmetry::default());
        let cells = cells_of(apply_tool(Tool::Paint, TOP, dirt, &g, &o));
        assert_eq!(cells.len(), 9, "only the stone layer");
        assert!(cells.iter().all(|c| c.y == 0));
    }

    #[test]
    fn remove_with_symmetry_clears_both_sides() {
        let g = grid();
        let sym = Symmetry {
            x: true,
            ..Symmetry::default()
        };
        let hit = Hit {
            cell: IVec3::new(0, 0, 1),
            face: 2,
        };
        let cells = cells_of(apply_tool(
            Tool::Remove,
            hit,
            0,
            &g,
            &opts(0, BrushShape::Cube, sym),
        ));
        assert_eq!(cells, [UVec3::new(0, 0, 1), UVec3::new(2, 0, 1)]);
    }

    #[test]
    fn outlines_show_the_mirror_images() {
        let size = UVec3::splat(3);
        let sym = Symmetry {
            x: true,
            ..Symmetry::default()
        };
        let hit = Hit {
            cell: IVec3::new(0, 0, 1),
            face: 2,
        };
        let cells = outline_cells(Tool::Paint, hit, size, sym);
        assert_eq!(cells, [UVec3::new(0, 0, 1), UVec3::new(2, 0, 1)]);
        assert!(outline_cells(Tool::Orbit, hit, size, sym).is_empty());
        // Select outlines only the hit cell, never mirrored.
        assert_eq!(
            outline_cells(Tool::Select, hit, size, sym),
            [hit.cell.as_uvec3()]
        );
    }

    #[test]
    fn selection_box_is_order_independent() {
        let s = Selection {
            a: UVec3::new(2, 0, 3),
            b: UVec3::new(0, 1, 1),
        };
        assert_eq!(
            (s.min(), s.max()),
            (UVec3::new(0, 0, 1), UVec3::new(2, 1, 3))
        );
        assert_eq!(s.len(), 3 * 2 * 3);
        assert_eq!(s.cells().count() as u64, s.len());
    }

    #[test]
    fn selection_is_clamped_to_the_grid() {
        let s = Selection {
            a: UVec3::new(1, 1, 1),
            b: UVec3::new(9, 9, 9),
        };
        let c = s.clamped(UVec3::splat(3)).unwrap();
        assert_eq!((c.min(), c.max()), (UVec3::ONE, UVec3::splat(2)));
        let outside = Selection {
            a: UVec3::splat(5),
            b: UVec3::splat(6),
        };
        assert!(outside.clamped(UVec3::splat(3)).is_none());
    }

    #[test]
    fn fill_sets_every_cell_and_skips_what_already_matches() {
        let mut g = grid();
        let dirt = g.intern("minecraft:dirt");
        let sel = Selection {
            a: UVec3::ZERO,
            b: UVec3::new(2, 1, 0),
        };
        let e = fill_selection(sel, dirt, &g);
        assert_eq!(e.changes.len(), 6);
        assert!(matches!(e.kind, EditKind::Region));
        g.apply(&e);
        assert!(fill_selection(sel, dirt, &g).changes.is_empty());
        // A selection beyond the grid does nothing, and does not panic.
        let far = Selection {
            a: UVec3::splat(50),
            b: UVec3::splat(60),
        };
        assert!(fill_selection(far, dirt, &g).changes.is_empty());
    }

    #[test]
    fn filling_with_air_clears() {
        let g = grid();
        let all = Selection {
            a: UVec3::ZERO,
            b: UVec3::splat(2),
        };
        assert_eq!(
            fill_selection(all, 0, &g).changes.len(),
            9,
            "only the stone layer changes"
        );
    }

    #[test]
    fn replace_in_selection_only_touches_the_source_block() {
        let mut g = grid();
        let dirt = g.intern("minecraft:dirt");
        let sel = Selection {
            a: UVec3::ZERO,
            b: UVec3::new(1, 2, 1),
        };
        let e = replace_in_selection(sel, 1, dirt, &g);
        // Stone cells inside the box: the 2×2 of layer 0.
        assert_eq!(e.changes.len(), 4);
        assert!(replace_in_selection(sel, dirt, 1, &g).changes.is_empty());
    }

    #[test]
    fn hollow_keeps_the_shell() {
        let g = EditedGrid::new(Arc::new(BlockGrid {
            size: UVec3::splat(4),
            palette: vec!["minecraft:air".into(), "minecraft:stone".into()],
            cells: vec![1; 64],
        }));
        let all = Selection {
            a: UVec3::ZERO,
            b: UVec3::splat(3),
        };
        let e = hollow_selection(all, &g);
        assert_eq!(e.changes.len(), 8, "the 2×2×2 inside of a 4×4×4 box");
        assert!(e.changes.iter().all(|c| c.after == 0));
        let thin = Selection {
            a: UVec3::ZERO,
            b: UVec3::new(3, 1, 3),
        };
        assert!(hollow_selection(thin, &g).changes.is_empty());
    }
}
