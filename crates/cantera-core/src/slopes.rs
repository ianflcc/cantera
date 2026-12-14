//! Slabs, stairs and glass from what sampling saw inside each cell: how much
//! of the cell the surface fills, which way it faces, and which cells only
//! translucent texels reached. Everything here only changes which block
//! stands in a cell that already holds one (or, for glass, in an air cell
//! the surface did not reach): a model never gets more blocks than without.

use crate::color::{linear_to_oklab, srgb8_to_linear};
use crate::grid::BlockGrid;
use crate::registry::BlockRegistry;
use crate::sample::{CellColor, SurfaceMap};
use crate::version;
use glam::{IVec3, UVec3, Vec3};
use std::collections::HashMap;

/// Half-cells of the lower and upper layers (bit = `x | y << 1 | z << 2`).
const LOWER: u8 = 0x33;
const UPPER: u8 = 0xCC;
/// A stair needs the surface to lean between about 18 and 72 degrees from
/// the vertical, and to have a clear horizontal direction.
const TILT: std::ops::RangeInclusive<f32> = 0.30..=0.95;
const MIN_HORIZONTAL: f32 = 0.30;
/// Below this the cell holds an edge or corner between faces, not a slope.
const MIN_COHERENCE: f32 = 0.9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Facing {
    North,
    South,
    East,
    West,
}

impl Facing {
    fn name(self) -> &'static str {
        match self {
            Facing::North => "north",
            Facing::South => "south",
            Facing::East => "east",
            Facing::West => "west",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellShape {
    Full,
    SlabBottom,
    SlabTop,
    /// `facing` is the side of the tall back (uphill); `top` is an upside
    /// down stair, for surfaces that face down.
    Stairs {
        facing: Facing,
        top: bool,
    },
    Empty,
}

/// What stands around a cell: the surface cells, to tell which side of a
/// sample is the outside.
pub struct Neighbors<'a> {
    surface: &'a SurfaceMap,
    at: UVec3,
}

impl<'a> Neighbors<'a> {
    pub fn new(surface: &'a SurfaceMap, at: UVec3) -> Self {
        Neighbors { surface, at }
    }

    pub fn occupied(&self, d: IVec3) -> bool {
        let p = self.at.as_ivec3() + d;
        p.cmpge(IVec3::ZERO).all() && self.surface.contains_key(&p.as_uvec3())
    }
}

/// The unit step along the axis `n` points most along.
fn step(n: Vec3) -> IVec3 {
    let a = n.abs();
    if a.x >= a.y && a.x >= a.z {
        IVec3::new(n.x.signum() as i32, 0, 0)
    } else if a.y >= a.z {
        IVec3::new(0, n.y.signum() as i32, 0)
    } else {
        IVec3::new(0, 0, n.z.signum() as i32)
    }
}

/// Which block shape fits the cell. A cell the surface leaves in a single
/// half (lower or upper) becomes a slab there; a cell crossed by a sloped
/// surface becomes a stair climbing the slope; anything else stays full.
pub fn choose_shape(cell: &CellColor, nb: &Neighbors) -> CellShape {
    let sub = cell.sub;
    if sub == 0 {
        return CellShape::Full;
    }
    if sub & UPPER == 0 {
        return CellShape::SlabBottom;
    }
    if sub & LOWER == 0 {
        return CellShape::SlabTop;
    }
    let mut n = cell.normal();
    if n == Vec3::ZERO || cell.coherence() < MIN_COHERENCE {
        return CellShape::Full;
    }
    // Windings differ between models: the outside is the side with air.
    let s = step(n);
    if nb.occupied(s) && !nb.occupied(-s) {
        n = -n;
    }
    let horizontal = Vec3::new(n.x, 0.0, n.z);
    if !TILT.contains(&n.y.abs()) || horizontal.length() < MIN_HORIZONTAL {
        return CellShape::Full;
    }
    // Uphill is against the horizontal part of the normal.
    let facing = if n.x.abs() >= n.z.abs() {
        if n.x > 0.0 {
            Facing::West
        } else {
            Facing::East
        }
    } else if n.z > 0.0 {
        Facing::North
    } else {
        Facing::South
    };
    CellShape::Stairs {
        facing,
        top: n.y < 0.0,
    }
}

/// The block id for `base` as a `suffix` (`"stairs"`, `"slab"`) variant, if
/// the game has it by `data_version`: `oak_planks` -> `oak_stairs`,
/// `stone_bricks` -> `stone_brick_stairs`.
fn variant(base: &str, suffix: &str, data_version: i32) -> Option<String> {
    let name = base.strip_prefix("minecraft:").unwrap_or(base);
    let stems = [
        name.to_string(),
        name.strip_suffix("_planks").unwrap_or(name).to_string(),
        name.strip_suffix("_block").unwrap_or(name).to_string(),
        name.strip_suffix('s').unwrap_or(name).to_string(),
    ];
    let reg = BlockRegistry::bundled();
    stems.iter().find_map(|stem| {
        let id = format!("minecraft:{stem}_{suffix}");
        let info = reg.get(&id)?;
        version::find(&info.added)
            .is_ok_and(|v| v.data_version <= data_version)
            .then_some(id)
    })
}

fn intern(grid: &mut BlockGrid, id: &str) -> u16 {
    match grid.palette.iter().position(|p| p == id) {
        Some(i) => i as u16,
        None => {
            grid.palette.push(id.to_string());
            (grid.palette.len() - 1) as u16
        }
    }
}

/// Sorted surface cells: the order work is done in, whatever the map's.
fn sorted(surface: &SurfaceMap) -> Vec<UVec3> {
    let mut cells: Vec<UVec3> = surface.keys().copied().collect();
    cells.sort_unstable_by_key(|c| (c.y, c.z, c.x));
    cells
}

/// Turns surface cells into slabs and stairs of their material where the
/// shape says so and the game has that block. Never adds a block.
pub fn apply_slopes(grid: &mut BlockGrid, surface: &SurfaceMap, data_version: i32) {
    let cells = sorted(surface);
    let mut shapes: HashMap<UVec3, CellShape> = cells
        .iter()
        .map(|&c| (c, choose_shape(&surface[&c], &Neighbors::new(surface, c))))
        .collect();
    // A top slab under a bottom slab is a whole block of a surface that
    // is nothing like that thick: keep one full block, drop the other.
    for &c in &cells {
        let up = c + UVec3::Y;
        if shapes.get(&c) == Some(&CellShape::SlabTop)
            && shapes.get(&up) == Some(&CellShape::SlabBottom)
        {
            shapes.insert(c, CellShape::Full);
            shapes.insert(up, CellShape::Empty);
        }
    }
    for &c in &cells {
        let at = grid.index(c);
        let current = grid.palette[grid.cells[at] as usize].clone();
        let id = match shapes[&c] {
            CellShape::Full => continue,
            CellShape::Empty => {
                grid.cells[at] = 0;
                continue;
            }
            CellShape::SlabBottom => {
                variant(&current, "slab", data_version).map(|b| format!("{b}[type=bottom]"))
            }
            CellShape::SlabTop => {
                variant(&current, "slab", data_version).map(|b| format!("{b}[type=top]"))
            }
            CellShape::Stairs { facing, top } => {
                variant(&current, "stairs", data_version).map(|b| {
                    format!(
                        "{b}[facing={},half={},shape=straight]",
                        facing.name(),
                        if top { "top" } else { "bottom" }
                    )
                })
            }
        };
        if let Some(id) = id {
            grid.cells[at] = intern(grid, &id);
        }
    }
}

/// `(color name, sRGB)` of the stained glass panes' dyes; white is plain glass.
const GLASS: [(&str, [u8; 3]); 16] = [
    ("white", [249, 255, 254]),
    ("orange", [249, 128, 29]),
    ("magenta", [199, 78, 189]),
    ("light_blue", [58, 179, 218]),
    ("yellow", [254, 216, 61]),
    ("lime", [128, 199, 31]),
    ("pink", [243, 139, 170]),
    ("gray", [71, 79, 82]),
    ("light_gray", [157, 157, 151]),
    ("cyan", [22, 156, 156]),
    ("purple", [137, 50, 184]),
    ("blue", [60, 68, 170]),
    ("brown", [131, 84, 50]),
    ("green", [94, 124, 22]),
    ("red", [176, 46, 38]),
    ("black", [29, 29, 33]),
];

/// The glass block closest in color to `linear` (a mean linear RGB).
pub fn glass_for(linear: Vec3) -> &'static str {
    let lab = linear_to_oklab(linear);
    let nearest = GLASS
        .iter()
        .enumerate()
        .map(|(i, (_, rgb))| {
            let c = Vec3::new(
                srgb8_to_linear(rgb[0]),
                srgb8_to_linear(rgb[1]),
                srgb8_to_linear(rgb[2]),
            );
            (i, (linear_to_oklab(c) - lab).length_squared())
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
        .unwrap_or(0);
    match nearest {
        0 => "minecraft:glass",
        1 => "minecraft:orange_stained_glass",
        2 => "minecraft:magenta_stained_glass",
        3 => "minecraft:light_blue_stained_glass",
        4 => "minecraft:yellow_stained_glass",
        5 => "minecraft:lime_stained_glass",
        6 => "minecraft:pink_stained_glass",
        7 => "minecraft:gray_stained_glass",
        8 => "minecraft:light_gray_stained_glass",
        9 => "minecraft:cyan_stained_glass",
        10 => "minecraft:purple_stained_glass",
        11 => "minecraft:blue_stained_glass",
        12 => "minecraft:brown_stained_glass",
        13 => "minecraft:green_stained_glass",
        14 => "minecraft:red_stained_glass",
        _ => "minecraft:black_stained_glass",
    }
}

/// Puts glass in the cells only translucent samples reached; an opaque
/// cell keeps its block. Returns how many cells became glass.
pub fn apply_glass(grid: &mut BlockGrid, glass: &SurfaceMap, surface: &SurfaceMap) -> usize {
    let mut n = 0;
    for c in sorted(glass) {
        if surface.contains_key(&c) {
            continue;
        }
        let at = grid.index(c);
        if grid.cells[at] != 0 {
            continue;
        }
        let id = glass_for(glass[&c].mean());
        grid.cells[at] = intern(grid, id);
        n += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{Material, Mesh};
    use crate::report::NoReport;
    use crate::sample::{sample_surface, sample_with_glass};

    const LATEST: i32 = 4671;

    fn cell(sub: u8, n: [f32; 3]) -> CellColor {
        let s = |v: f32| (v * (1 << 20) as f32) as i64 * 4;
        CellColor {
            sum: Vec3::ONE * 4.0,
            n: 4,
            nsum: [s(n[0]), s(n[1]), s(n[2])],
            sub,
        }
    }

    fn shape(c: &CellColor) -> CellShape {
        choose_shape(c, &Neighbors::new(&SurfaceMap::new(), UVec3::splat(5)))
    }

    #[test]
    fn fill_below_threshold_becomes_bottom_slab() {
        let low = cell(0x03, [0.0, 1.0, 0.0]);
        assert!(low.fill() <= 0.25);
        assert_eq!(shape(&low), CellShape::SlabBottom);
        assert_eq!(shape(&cell(0xC0, [0.0, 1.0, 0.0])), CellShape::SlabTop);
        assert_eq!(shape(&cell(0xFF, [0.0, 1.0, 0.0])), CellShape::Full);
        assert_eq!(shape(&cell(0, [0.0, 1.0, 0.0])), CellShape::Full);
    }

    #[test]
    fn diagonal_surface_becomes_stairs_facing_uphill() {
        // A top surface rising towards +x leans its normal to -x.
        let up_east = cell(0x99, [-0.7, 0.7, 0.0]);
        assert_eq!(
            shape(&up_east),
            CellShape::Stairs {
                facing: Facing::East,
                top: false
            }
        );
        let up_north = cell(0x99, [0.0, 0.7, 0.7]);
        assert_eq!(
            shape(&up_north),
            CellShape::Stairs {
                facing: Facing::North,
                top: false
            }
        );
        // A ceiling sloping the same way: upside-down stairs.
        let ceiling = cell(0x66, [0.7, -0.7, 0.0]);
        assert_eq!(
            shape(&ceiling),
            CellShape::Stairs {
                facing: Facing::West,
                top: true
            }
        );
        // Too steep or too flat stays a full block.
        assert_eq!(shape(&cell(0x99, [-0.99, 0.1, 0.0])), CellShape::Full);
        // An edge between two faces is not a slope: the normals disagree.
        let mut edge = cell(0x99, [-0.7, 0.7, 0.0]);
        edge.nsum = [-(1 << 20) * 2, (1 << 20) * 2, 0];
        assert!(edge.coherence() < 0.8);
        assert_eq!(shape(&edge), CellShape::Full);
        assert_eq!(shape(&cell(0x99, [-0.1, 0.99, 0.0])), CellShape::Full);
    }

    #[test]
    fn normal_is_flipped_towards_the_air_side() {
        // The winding says the surface faces up-and-west, but the cell on
        // that side is solid: the outside is east.
        let c = cell(0x99, [-0.7, 0.7, 0.0]);
        let mut surface = SurfaceMap::new();
        surface.insert(UVec3::new(4, 5, 5), c);
        let nb = Neighbors::new(&surface, UVec3::new(5, 5, 5));
        assert_eq!(
            choose_shape(&c, &nb),
            CellShape::Stairs {
                facing: Facing::West,
                top: true
            }
        );
    }

    #[test]
    fn stairs_are_only_used_when_the_game_has_them() {
        assert_eq!(
            variant("minecraft:oak_planks", "stairs", LATEST).as_deref(),
            Some("minecraft:oak_stairs")
        );
        assert_eq!(
            variant("minecraft:stone_bricks", "slab", LATEST).as_deref(),
            Some("minecraft:stone_brick_slab")
        );
        assert_eq!(variant("minecraft:red_wool", "slab", LATEST), None);
        // Cut copper stairs did not exist in 1.16 (data version 2586).
        assert_eq!(variant("minecraft:cut_copper", "stairs", 2586), None);
        assert!(variant("minecraft:cut_copper", "stairs", LATEST).is_some());
    }

    fn grid_of(block: &str, cells: &[UVec3], size: UVec3) -> BlockGrid {
        let mut g = BlockGrid {
            size,
            palette: vec!["minecraft:air".into(), block.into()],
            cells: vec![0; (size.x * size.y * size.z) as usize],
        };
        for &c in cells {
            let i = g.index(c);
            g.cells[i] = 1;
        }
        g
    }

    #[test]
    fn apply_slopes_swaps_in_place_and_never_adds_blocks() {
        let size = UVec3::new(8, 8, 8);
        let mut surface = SurfaceMap::new();
        let stairs = UVec3::new(2, 2, 2);
        let slab = UVec3::new(4, 2, 2);
        let wool = UVec3::new(6, 2, 2);
        surface.insert(stairs, cell(0x99, [-0.7, 0.7, 0.0]));
        surface.insert(slab, cell(0x33, [0.0, 1.0, 0.0]));
        surface.insert(wool, cell(0x33, [0.0, 1.0, 0.0]));
        let mut g = grid_of("minecraft:oak_planks", &[stairs, slab], size);
        let i = g.index(wool);
        g.palette.push("minecraft:red_wool".into());
        g.cells[i] = 2;
        let before = g.total_blocks();
        apply_slopes(&mut g, &surface, LATEST);
        assert_eq!(g.total_blocks(), before);
        let name = |g: &BlockGrid, c| g.palette[g.cells[g.index(c)] as usize].clone();
        assert_eq!(
            name(&g, stairs),
            "minecraft:oak_stairs[facing=east,half=bottom,shape=straight]"
        );
        assert_eq!(name(&g, slab), "minecraft:oak_slab[type=bottom]");
        assert_eq!(
            name(&g, wool),
            "minecraft:red_wool",
            "no slab of wool exists"
        );
    }

    #[test]
    fn one_voxel_thick_wall_never_doubles_blocks() {
        // A thin sheet on a cell boundary: samples fall just below and just
        // above it, so the cell under holds an upper layer and the cell over
        // a lower one. Two slabs would make it a block thick.
        let size = UVec3::new(4, 4, 4);
        let mut surface = SurfaceMap::new();
        for x in 0..4 {
            for z in 0..4 {
                surface.insert(UVec3::new(x, 1, z), cell(0xC0, [0.0, 1.0, 0.0]));
                surface.insert(UVec3::new(x, 2, z), cell(0x03, [0.0, 1.0, 0.0]));
            }
        }
        let cells: Vec<UVec3> = surface.keys().copied().collect();
        let mut g = grid_of("minecraft:stone", &cells, size);
        let before = g.total_blocks();
        apply_slopes(&mut g, &surface, LATEST);
        assert_eq!(g.total_blocks(), before / 2, "one block thick, not two");
        for x in 0..4 {
            for z in 0..4 {
                let lower = &g.palette[g.cells[g.index(UVec3::new(x, 1, z))] as usize];
                assert_eq!(lower, "minecraft:stone");
                assert_eq!(g.cells[g.index(UVec3::new(x, 2, z))], 0);
            }
        }
    }

    /// A 2x2 quad at `z = 1` facing +z, with the given alpha.
    fn quad(alpha: f32, color: [f32; 3]) -> Mesh {
        let mut m = crate::mesh::unit_cube_mesh(true);
        m.materials[0] = Material {
            base_color: [color[0], color[1], color[2], alpha],
            texture: None,
        };
        m
    }

    #[test]
    fn alpha_hole_stays_empty() {
        let dims = UVec3::splat(8);
        let mesh = quad(0.02, [1.0, 0.0, 0.0]);
        let s = sample_with_glass(&mesh, dims, &NoReport).unwrap();
        assert!(s.surface.is_empty() && s.glass.is_empty());
    }

    #[test]
    fn translucent_texture_becomes_stained_glass_when_enabled() {
        let red = [
            srgb8_to_linear(176),
            srgb8_to_linear(46),
            srgb8_to_linear(38),
        ];
        let mut mesh = quad(0.3, red);
        let dims = crate::transform::normalize(
            &mut mesh,
            crate::transform::Up::Y,
            crate::transform::SizeSpec::Size(8),
        )
        .unwrap();
        let s = sample_with_glass(&mesh, dims, &NoReport).unwrap();
        assert!(s.surface.is_empty(), "opaque sampling never sees it");
        assert!(!s.glass.is_empty());
        let mut g = BlockGrid {
            size: dims,
            palette: vec!["minecraft:air".into()],
            cells: vec![0; (dims.x * dims.y * dims.z) as usize],
        };
        let n = apply_glass(&mut g, &s.glass, &s.surface);
        assert_eq!(n, s.glass.len());
        assert!(
            g.palette.iter().any(|p| p == "minecraft:red_stained_glass"),
            "{:?}",
            g.palette
        );
        // Without the glass pass the grid stays empty, as today.
        assert_eq!(sample_surface(&mesh, dims).len(), 0);
    }

    #[test]
    fn glass_colors_pick_the_nearest_dye() {
        let lin = |r, g, b| Vec3::new(srgb8_to_linear(r), srgb8_to_linear(g), srgb8_to_linear(b));
        assert_eq!(glass_for(lin(255, 255, 255)), "minecraft:glass");
        assert_eq!(glass_for(lin(30, 60, 200)), "minecraft:blue_stained_glass");
        assert_eq!(glass_for(lin(10, 10, 10)), "minecraft:black_stained_glass");
        assert_eq!(
            glass_for(lin(250, 220, 60)),
            "minecraft:yellow_stained_glass"
        );
    }

    #[test]
    fn opaque_cells_keep_their_block_under_glass() {
        let mut surface = SurfaceMap::new();
        let c = UVec3::new(1, 1, 1);
        surface.insert(c, cell(0xFF, [0.0, 1.0, 0.0]));
        let mut g = grid_of("minecraft:stone", &[c], UVec3::splat(3));
        let mut glass = SurfaceMap::new();
        glass.insert(c, cell(0xFF, [0.0, 1.0, 0.0]));
        assert_eq!(apply_glass(&mut g, &glass, &surface), 0);
        assert_eq!(g.palette[g.cells[g.index(c)] as usize], "minecraft:stone");
    }

    #[test]
    fn shape_data_does_not_depend_on_the_thread_count() {
        let mut mesh = crate::mesh::unit_cube_mesh(false);
        let dims = crate::transform::normalize(
            &mut mesh,
            crate::transform::Up::Y,
            crate::transform::SizeSpec::Size(24),
        )
        .unwrap();
        let run = |threads: usize| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| sample_surface(&mesh, dims))
        };
        let (a, b) = (run(1), run(7));
        assert_eq!(a.len(), b.len());
        for (cell, c) in &a {
            assert_eq!(
                (c.nsum, c.sub, c.n),
                (b[cell].nsum, b[cell].sub, b[cell].n),
                "{cell}"
            );
        }
    }
}
