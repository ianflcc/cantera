use crate::blocks::{BlockTable, Palette};
use crate::error::{CanteraError, Result};
use crate::fill::interior_cells;
use crate::matching::Matcher;
use crate::report::{Report, Stage, Warning};
use crate::sample::SurfaceMap;
use glam::UVec3;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Largest grid (in cells) we are willing to allocate.
pub const MAX_CELLS: u64 = 1 << 28;

const AIR: &str = "minecraft:air";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FillMode {
    Hollow,
    Solid,
}

pub struct GridOptions<'a> {
    pub fill: FillMode,
    /// Use this single block for the whole surface, ignoring color.
    pub force_block: Option<&'a str>,
    /// Block for the inside in `Solid` mode.
    pub interior: Option<&'a str>,
    /// Apply 3D ordered dithering in OKLab space when matching colors.
    pub dither: bool,
    /// Slabs and stairs where the surface's shape asks for them; needs
    /// `data_version` to leave out blocks the target game lacks.
    pub slopes: bool,
    /// Glass in the cells only translucent samples reached.
    pub glass: Option<&'a SurfaceMap>,
    pub data_version: i32,
}

/// Dense block grid; `palette[0]` is air.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockGrid {
    pub size: UVec3,
    pub palette: Vec<String>,
    /// Palette indices ordered `x + z * W + y * W * L`.
    pub cells: Vec<u16>,
}

impl BlockGrid {
    pub fn index(&self, p: UVec3) -> usize {
        p.x as usize
            + p.z as usize * self.size.x as usize
            + p.y as usize * (self.size.x * self.size.z) as usize
    }

    /// Non-air blocks, most used first (ties by id).
    pub fn counts(&self) -> Vec<(String, u64)> {
        let mut n = vec![0u64; self.palette.len()];
        for &c in &self.cells {
            n[c as usize] += 1;
        }
        let mut out: Vec<(String, u64)> = self
            .palette
            .iter()
            .zip(n)
            .skip(1)
            .filter(|(_, n)| *n > 0)
            .map(|(id, n)| (id.clone(), n))
            .collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    pub fn total_blocks(&self) -> u64 {
        self.cells.iter().filter(|&&c| c != 0).count() as u64
    }
}

pub fn check_size(dims: UVec3) -> Result<()> {
    let cells = dims.x as u128 * dims.y as u128 * dims.z as u128;
    if cells > MAX_CELLS as u128 {
        return Err(CanteraError::TooLarge {
            cells: cells.min(u64::MAX as u128) as u64,
            limit: MAX_CELLS,
        });
    }
    Ok(())
}

/// Interns block ids into palette indices; index 0 is air.
struct Interner {
    ids: Vec<String>,
    index: HashMap<String, u16>,
}

impl Interner {
    fn new() -> Self {
        Interner {
            ids: vec![AIR.to_string()],
            index: HashMap::from([(AIR.to_string(), 0)]),
        }
    }

    fn get(&mut self, id: &str) -> u16 {
        if let Some(&i) = self.index.get(id) {
            return i;
        }
        let i = self.ids.len() as u16;
        self.ids.push(id.to_string());
        self.index.insert(id.to_string(), i);
        i
    }
}

/// Adds the `minecraft:` namespace when missing and checks the table knows the block.
fn resolve(table: &BlockTable, id: &str) -> Result<String> {
    let full = if id.contains(':') {
        id.to_string()
    } else {
        format!("minecraft:{id}")
    };
    match table.get(&full) {
        Some(_) => Ok(full),
        None => Err(CanteraError::UnknownBlock(full)),
    }
}

/// Turns sampled surface colors into blocks. Precedence (spec section 2):
/// `force_block` replaces color matching on the surface; the interior uses
/// `interior`, else `force_block`, else the most frequent surface block.
pub fn build_grid(
    dims: UVec3,
    surface: &SurfaceMap,
    palette: &Palette,
    table: &BlockTable,
    opts: &GridOptions,
    report: &dyn Report,
) -> Result<BlockGrid> {
    check_size(dims)?;
    let force = opts.force_block.map(|id| resolve(table, id)).transpose()?;
    let interior = opts.interior.map(|id| resolve(table, id)).transpose()?;
    if force.is_none() && palette.blocks.is_empty() {
        return Err(CanteraError::EmptyPalette);
    }
    if opts.fill == FillMode::Hollow && interior.is_some() {
        report.warn(Warning::InteriorIgnored);
    }

    let mut names = Interner::new();
    let mut grid = BlockGrid {
        size: dims,
        palette: Vec::new(),
        cells: vec![0; dims.x as usize * dims.y as usize * dims.z as usize],
    };

    let mut matcher = force.is_none().then(|| Matcher::new(palette));
    let total = surface.len() as u64;
    let mut used: HashMap<u16, u64> = HashMap::new();
    let cancelled = || {
        if report.is_cancelled() {
            Err(CanteraError::Cancelled)
        } else {
            Ok(())
        }
    };
    for (done, (cell, color)) in surface.iter().enumerate() {
        let block = match (&force, matcher.as_mut()) {
            (Some(id), _) => names.get(id),
            (None, Some(m)) => {
                let idx = if opts.dither {
                    m.nearest_dithered(color.mean(), *cell)
                } else {
                    m.nearest(color.mean())
                };
                names.get(&palette.blocks[idx].id)
            }
            (None, None) => unreachable!("matcher exists whenever no block is forced"),
        };
        let at = grid.index(*cell);
        grid.cells[at] = block;
        *used.entry(block).or_default() += 1;
        if done % 65_536 == 0 {
            cancelled()?;
            report.progress(Stage::Match, done as u64, total);
        }
    }
    report.progress(Stage::Match, total, total);

    if opts.fill == FillMode::Solid {
        cancelled()?;
        report.progress(Stage::Fill, 0, 1);
        let inside = interior_cells(dims, surface);
        report.progress(Stage::Fill, 1, 1);
        cancelled()?;
        if inside.is_empty() {
            report.warn(Warning::MeshLeaks);
        } else {
            let block = match interior.or(force) {
                Some(id) => names.get(&id),
                None => {
                    // Most frequent surface block; ties go to the lowest index
                    // so the choice is deterministic.
                    let (&best, _) = used
                        .iter()
                        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
                        .expect("a closed surface has at least one cell");
                    best
                }
            };
            for cell in inside {
                let at = grid.index(cell);
                grid.cells[at] = block;
            }
        }
    }

    grid.palette = names.ids;
    if opts.slopes {
        crate::slopes::apply_slopes(&mut grid, surface, opts.data_version);
    }
    if let (Some(glass), None) = (opts.glass, opts.force_block) {
        crate::slopes::apply_glass(&mut grid, glass, surface);
    }
    Ok(grid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::unit_cube_mesh;
    use crate::report::{CollectReport, NoReport, Warning};
    use crate::sample::sample_surface;
    use crate::transform::{normalize, SizeSpec, Up};

    const TABLE: &str = r#"{"format":1,"generated_from":["1.20"],"blocks":[
        {"id":"minecraft:red_wool","rgb":[160,39,34],"added":"1.20"},
        {"id":"minecraft:white_wool","rgb":[233,236,236],"added":"1.20"},
        {"id":"minecraft:stone","rgb":[125,125,125],"added":"1.20"}]}"#;

    fn table() -> BlockTable {
        BlockTable::from_json(TABLE).unwrap()
    }

    fn wool_palette(t: &BlockTable) -> Palette {
        Palette {
            blocks: vec![
                t.get("minecraft:red_wool").unwrap().clone(),
                t.get("minecraft:white_wool").unwrap().clone(),
            ],
        }
    }

    /// Cube of side 10 whose surface is uniformly pure red.
    fn red_cube(open: bool) -> (UVec3, SurfaceMap) {
        let mut mesh = unit_cube_mesh(open);
        mesh.materials[0].base_color = [1.0, 0.0, 0.0, 1.0];
        let dims = normalize(&mut mesh, Up::Y, SizeSpec::Size(10)).unwrap();
        (dims, sample_surface(&mesh, dims))
    }

    fn opts<'a>(
        fill: FillMode,
        force: Option<&'a str>,
        interior: Option<&'a str>,
    ) -> GridOptions<'a> {
        GridOptions {
            fill,
            force_block: force,
            interior,
            dither: false,
            slopes: false,
            glass: None,
            data_version: i32::MAX,
        }
    }

    fn build(open: bool, o: &GridOptions, report: &dyn Report) -> Result<BlockGrid> {
        let (dims, surface) = red_cube(open);
        let t = table();
        build_grid(dims, &surface, &wool_palette(&t), &t, o, report)
    }

    struct CancelNow;

    impl Report for CancelNow {
        fn progress(&self, _: Stage, _: u64, _: u64) {}
        fn warn(&self, _: Warning) {}
        fn is_cancelled(&self) -> bool {
            true
        }
    }

    #[test]
    fn matching_stops_when_cancelled() {
        let o = opts(FillMode::Solid, None, None);
        assert!(matches!(
            build(false, &o, &CancelNow),
            Err(CanteraError::Cancelled)
        ));
    }

    #[test]
    fn index_order() {
        let g = BlockGrid {
            size: UVec3::new(2, 3, 4),
            palette: vec!["minecraft:air".into()],
            cells: vec![0; 24],
        };
        assert_eq!(g.index(UVec3::new(1, 2, 3)), 1 + 3 * 2 + 2 * 2 * 4);
    }

    #[test]
    fn too_large() {
        assert!(matches!(
            check_size(UVec3::splat(1024)),
            Err(CanteraError::TooLarge { .. })
        ));
        assert!(check_size(UVec3::new(512, 512, 1024)).is_ok());
        // Must not overflow on absurd dimensions.
        assert!(check_size(UVec3::splat(u32::MAX)).is_err());
    }

    #[test]
    fn hollow_cube_matches_red_wool() {
        let g = build(false, &opts(FillMode::Hollow, None, None), &NoReport).unwrap();
        assert_eq!(g.palette[0], "minecraft:air");
        assert_eq!(g.total_blocks(), 488);
        assert_eq!(g.counts(), vec![("minecraft:red_wool".to_string(), 488)]);
        assert_eq!(g.cells.len(), 1000);
    }

    #[test]
    fn solid_cube_interior_most_frequent() {
        let g = build(false, &opts(FillMode::Solid, None, None), &NoReport).unwrap();
        assert_eq!(g.total_blocks(), 1000);
        assert_eq!(g.counts(), vec![("minecraft:red_wool".to_string(), 1000)]);
    }

    #[test]
    fn interior_override() {
        let o = opts(FillMode::Solid, None, Some("minecraft:stone"));
        let g = build(false, &o, &NoReport).unwrap();
        assert_eq!(
            g.counts(),
            vec![
                ("minecraft:stone".to_string(), 512),
                ("minecraft:red_wool".to_string(), 488)
            ]
        );
    }

    #[test]
    fn force_block() {
        let hollow = build(
            false,
            &opts(FillMode::Hollow, Some("minecraft:stone"), None),
            &NoReport,
        )
        .unwrap();
        assert_eq!(hollow.counts(), vec![("minecraft:stone".to_string(), 488)]);
        let solid = build(
            false,
            &opts(FillMode::Solid, Some("minecraft:stone"), None),
            &NoReport,
        )
        .unwrap();
        assert_eq!(solid.counts(), vec![("minecraft:stone".to_string(), 1000)]);
    }

    #[test]
    fn force_block_needs_no_palette() {
        let (dims, surface) = red_cube(false);
        let t = table();
        let empty = Palette { blocks: vec![] };
        let o = opts(FillMode::Hollow, Some("stone"), None);
        let g = build_grid(dims, &surface, &empty, &t, &o, &NoReport).unwrap();
        assert_eq!(g.counts(), vec![("minecraft:stone".to_string(), 488)]);
        let o = opts(FillMode::Hollow, None, None);
        assert!(matches!(
            build_grid(dims, &surface, &empty, &t, &o, &NoReport),
            Err(CanteraError::EmptyPalette)
        ));
    }

    #[test]
    fn unknown_force_block() {
        let o = opts(FillMode::Hollow, Some("minecraft:nope"), None);
        match build(false, &o, &NoReport) {
            Err(CanteraError::UnknownBlock(id)) => assert_eq!(id, "minecraft:nope"),
            other => panic!("unexpected: {:?}", other.map(|_| ())),
        }
    }

    #[test]
    fn unknown_interior_block() {
        let o = opts(FillMode::Solid, None, Some("minecraft:nope"));
        assert!(matches!(
            build(false, &o, &NoReport),
            Err(CanteraError::UnknownBlock(_))
        ));
    }

    #[test]
    fn hollow_ignores_interior() {
        let report = CollectReport::default();
        let o = opts(FillMode::Hollow, None, Some("minecraft:stone"));
        let g = build(false, &o, &report).unwrap();
        assert_eq!(report.warnings(), vec![Warning::InteriorIgnored]);
        assert_eq!(g.total_blocks(), 488);
    }

    #[test]
    fn leak_warns_and_stays_hollow() {
        let report = CollectReport::default();
        let g = build(true, &opts(FillMode::Solid, None, None), &report).unwrap();
        assert_eq!(report.warnings(), vec![Warning::MeshLeaks]);
        // Without the +Y face the 8x8 centre of the top layer is gone; the
        // rim is still covered by the side faces.
        assert_eq!(g.total_blocks(), 488 - 64);
    }

    #[test]
    fn counts_sort_by_count_then_id() {
        let g = BlockGrid {
            size: UVec3::new(4, 1, 1),
            palette: vec![
                "minecraft:air".into(),
                "minecraft:b".into(),
                "minecraft:a".into(),
            ],
            cells: vec![1, 2, 0, 2],
        };
        assert_eq!(
            g.counts(),
            vec![
                ("minecraft:a".to_string(), 2),
                ("minecraft:b".to_string(), 1)
            ]
        );
        assert_eq!(g.total_blocks(), 3);
    }
}
