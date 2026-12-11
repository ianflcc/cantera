//! Block editing tools: what a click with each tool does to the grid.

use crate::view::pick::{neighbor, Hit};
use cantera_core::{BlockRef, Edit, EditKind, EditedGrid};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Orbit,
    Place,
    Remove,
    Paint,
    Eyedropper,
}

impl Tool {
    /// Tools in toolbar order with their labels; keys 1-4 pick the editing ones.
    pub const ALL: [(Tool, &'static str); 5] = [
        (Tool::Orbit, "Orbit"),
        (Tool::Place, "Place"),
        (Tool::Remove, "Remove"),
        (Tool::Paint, "Paint"),
        (Tool::Eyedropper, "Eyedropper"),
    ];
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

/// What clicking `hit` with `tool` does; `active` is the block to place or
/// paint with.
pub fn apply_tool(tool: Tool, hit: Hit, active: BlockRef, grid: &EditedGrid) -> ToolAction {
    match tool {
        Tool::Orbit => ToolAction::Nothing,
        Tool::Place => match neighbor(grid.size(), hit.cell, hit.face) {
            Some(at) if active != 0 && grid.cell(at) == 0 => {
                edit(grid.plan_set(EditKind::Place, &[(at, active)]))
            }
            _ => ToolAction::Nothing,
        },
        Tool::Remove => edit(grid.plan_set(EditKind::Remove, &[(hit.cell, 0)])),
        Tool::Paint if active != 0 => edit(grid.plan_set(EditKind::Paint, &[(hit.cell, active)])),
        Tool::Paint => ToolAction::Nothing,
        Tool::Eyedropper => ToolAction::SetActive(grid.cell(hit.cell)),
    }
}

/// The cell to outline under the cursor: where Place would put the new
/// block, the hit cell for the other tools.
pub fn outline_cell(tool: Tool, hit: Hit, size: glam::UVec3) -> Option<glam::UVec3> {
    match tool {
        Tool::Orbit => None,
        Tool::Place => neighbor(size, hit.cell, hit.face),
        _ => Some(hit.cell),
    }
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
        cell: UVec3::new(1, 0, 1),
        face: 2,
    };

    #[test]
    fn place_goes_on_the_hit_face() {
        let mut g = grid();
        let dirt = g.intern("minecraft:dirt");
        let a = apply_tool(Tool::Place, TOP, dirt, &g);
        assert_eq!(changes(a), [(UVec3::new(1, 1, 1), dirt)]);
    }

    #[test]
    fn place_outside_grid_is_nothing() {
        let g = grid();
        let side = Hit {
            cell: UVec3::new(2, 0, 1),
            face: 0,
        };
        assert!(matches!(
            apply_tool(Tool::Place, side, 1, &g),
            ToolAction::Nothing
        ));
        assert!(
            matches!(apply_tool(Tool::Place, TOP, 0, &g), ToolAction::Nothing),
            "placing air"
        );
    }

    #[test]
    fn remove_sets_air() {
        let g = grid();
        assert_eq!(
            changes(apply_tool(Tool::Remove, TOP, 1, &g)),
            [(TOP.cell, 0)]
        );
    }

    #[test]
    fn paint_changes_hit_cell() {
        let mut g = grid();
        let dirt = g.intern("minecraft:dirt");
        assert_eq!(
            changes(apply_tool(Tool::Paint, TOP, dirt, &g)),
            [(TOP.cell, dirt)]
        );
    }

    #[test]
    fn paint_with_same_block_is_nothing() {
        let g = grid();
        assert!(matches!(
            apply_tool(Tool::Paint, TOP, 1, &g),
            ToolAction::Nothing
        ));
    }

    #[test]
    fn eyedropper_sets_active() {
        let g = grid();
        assert!(matches!(
            apply_tool(Tool::Eyedropper, TOP, 0, &g),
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
        assert_eq!(outline_cell(Tool::Paint, TOP, size), Some(TOP.cell));
        assert_eq!(outline_cell(Tool::Remove, TOP, size), Some(TOP.cell));
        assert_eq!(outline_cell(Tool::Orbit, TOP, size), None);
        let edge = Hit {
            cell: UVec3::new(2, 0, 1),
            face: 0,
        };
        assert_eq!(outline_cell(Tool::Place, edge, size), None);
    }

    #[test]
    fn orbit_does_nothing() {
        let g = grid();
        assert!(matches!(
            apply_tool(Tool::Orbit, TOP, 1, &g),
            ToolAction::Nothing
        ));
    }
}
