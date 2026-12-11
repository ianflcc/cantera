//! Turns a voxel grid into the faces worth drawing, chunk by chunk: a face
//! is visible when its neighbor is air or outside the grid.

use super::shape::{shape_of, Box16, Shape, CUBE};
use cantera_core::EditedGrid;
use glam::{IVec3, UVec3};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

pub const CHUNK: u32 = 16;

/// Outward offset of each face, in the order +X, -X, +Y, -Y, +Z, -Z.
pub const FACE_DIRS: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// Read access to a grid of block refs; 0 is air.
pub trait Voxels {
    fn size(&self) -> UVec3;
    fn block(&self, p: UVec3) -> u32;
    /// How a block is drawn; full cubes unless told otherwise.
    fn shape(&self, _block: u32) -> &Shape {
        &CUBE
    }
}

impl Voxels for EditedGrid {
    fn size(&self) -> UVec3 {
        EditedGrid::size(self)
    }
    fn block(&self, p: UVec3) -> u32 {
        self.cell(p)
    }
}

/// A grid whose blocks are drawn with the shapes their ids ask for.
pub struct Shaped<'a> {
    grid: &'a EditedGrid,
    /// Per block ref of the grid.
    shapes: Vec<Shape>,
}

impl<'a> Shaped<'a> {
    pub fn new(grid: &'a EditedGrid) -> Self {
        Shaped {
            grid,
            shapes: grid.names().iter().map(|n| shape_of(n)).collect(),
        }
    }
}

impl Voxels for Shaped<'_> {
    fn size(&self) -> UVec3 {
        self.grid.size()
    }
    fn block(&self, p: UVec3) -> u32 {
        self.grid.cell(p)
    }
    fn shape(&self, block: u32) -> &Shape {
        self.shapes.get(block as usize).unwrap_or(&CUBE)
    }
}

/// Faces of the two crossed planes of a plant, after the six box faces.
pub const CROSS_FACES: std::ops::RangeInclusive<u8> = 6..=9;

/// One visible face of one cell, or one plane of a plant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quad {
    pub cell: UVec3,
    /// Index into [`FACE_DIRS`], or one of [`CROSS_FACES`].
    pub face: u8,
    pub block: u32,
    /// The box this face belongs to, in sixteenths of the cell.
    pub min: [u8; 3],
    pub max: [u8; 3],
}

impl Quad {
    /// A face of the full cube of `cell`.
    pub fn cube_face(cell: UVec3, face: u8, block: u32) -> Quad {
        Quad::boxed(cell, face, block, ([0; 3], [16; 3]))
    }

    pub fn boxed(cell: UVec3, face: u8, block: u32, (min, max): Box16) -> Quad {
        Quad {
            cell,
            face,
            block,
            min,
            max,
        }
    }
}

pub fn chunk_count(size: UVec3) -> UVec3 {
    (size + UVec3::splat(CHUNK - 1)) / CHUNK
}

/// `p + d` when it lies inside a grid of `size`.
pub fn offset(size: UVec3, p: UVec3, d: IVec3) -> Option<UVec3> {
    let q = p.as_ivec3() + d;
    (q.cmpge(IVec3::ZERO).all() && q.cmplt(size.as_ivec3()).all()).then(|| q.as_uvec3())
}

pub fn mesh_chunk(v: &impl Voxels, chunk: UVec3) -> Vec<Quad> {
    let size = v.size();
    let lo = chunk * CHUNK;
    let hi = (lo + UVec3::splat(CHUNK)).min(size);
    let mut quads = Vec::new();
    for y in lo.y..hi.y {
        for z in lo.z..hi.z {
            for x in lo.x..hi.x {
                let cell = UVec3::new(x, y, z);
                let block = v.block(cell);
                if block == 0 {
                    continue;
                }
                match v.shape(block) {
                    Shape::Cube => {
                        for (face, &d) in FACE_DIRS.iter().enumerate() {
                            let open = match offset(size, cell, d) {
                                Some(n) => {
                                    let next = v.block(n);
                                    next == 0 || *v.shape(next) != Shape::Cube
                                }
                                None => true,
                            };
                            if open {
                                quads.push(Quad::cube_face(cell, face as u8, block));
                            }
                        }
                    }
                    Shape::Boxes(boxes) => {
                        for b in boxes {
                            quads.extend((0..6).map(|f| Quad::boxed(cell, f, block, *b)));
                        }
                    }
                    Shape::Cross => {
                        quads.extend(
                            CROSS_FACES.map(|f| Quad::boxed(cell, f, block, ([0; 3], [16; 3]))),
                        );
                    }
                }
            }
        }
    }
    quads
}

/// Every non-empty chunk, meshed in parallel.
pub fn mesh_all(v: &(impl Voxels + Sync)) -> HashMap<UVec3, Vec<Quad>> {
    let n = chunk_count(v.size());
    let chunks: Vec<UVec3> = (0..n.y)
        .flat_map(|y| (0..n.z).flat_map(move |z| (0..n.x).map(move |x| UVec3::new(x, y, z))))
        .collect();
    chunks
        .into_par_iter()
        .map(|c| (c, mesh_chunk(v, c)))
        .filter(|(_, q)| !q.is_empty())
        .collect()
}

/// Chunks to re-mesh after `cells` changed: their own chunk, plus the
/// neighbor chunk when a cell sits on a chunk boundary.
pub fn dirty_chunks(size: UVec3, cells: impl IntoIterator<Item = UVec3>) -> HashSet<UVec3> {
    let count = chunk_count(size);
    let mut out = HashSet::new();
    for cell in cells {
        let c = cell / CHUNK;
        out.insert(c);
        for axis in 0..3 {
            let mut step = UVec3::ZERO;
            step[axis] = 1;
            if cell[axis] % CHUNK == 0 && c[axis] > 0 {
                out.insert(c - step);
            }
            if cell[axis] % CHUNK == CHUNK - 1 && c[axis] + 1 < count[axis] {
                out.insert(c + step);
            }
        }
    }
    out
}

/// Edits touching more cells than this are re-meshed whole on a thread:
/// meshing the dirty chunks on the interface thread would stall the window.
const REMESH_SYNC_CELLS: usize = 20_000;

pub fn remesh_is_big(cells: usize) -> bool {
    cells > REMESH_SYNC_CELLS
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dense {
        size: UVec3,
        cells: Vec<u32>,
    }

    impl Dense {
        fn new(size: UVec3) -> Self {
            Dense {
                size,
                cells: vec![0; (size.x * size.y * size.z) as usize],
            }
        }
        fn solid(size: UVec3) -> Self {
            let mut d = Dense::new(size);
            d.cells.fill(1);
            d
        }
        fn set(&mut self, p: UVec3, b: u32) {
            let i = p.x + p.z * self.size.x + p.y * self.size.x * self.size.z;
            self.cells[i as usize] = b;
        }
    }

    impl Voxels for Dense {
        fn size(&self) -> UVec3 {
            self.size
        }
        fn block(&self, p: UVec3) -> u32 {
            self.cells[(p.x + p.z * self.size.x + p.y * self.size.x * self.size.z) as usize]
        }
    }

    fn total(v: &Dense) -> usize {
        mesh_all(v).values().map(Vec::len).sum()
    }

    #[test]
    fn solid_cube_has_only_outer_faces() {
        assert_eq!(total(&Dense::solid(UVec3::splat(10))), 6 * 100);
    }

    #[test]
    fn no_faces_between_adjacent_blocks() {
        let mut d = Dense::new(UVec3::new(4, 4, 4));
        d.set(UVec3::new(1, 1, 1), 1);
        d.set(UVec3::new(2, 1, 1), 2);
        assert_eq!(total(&d), 10);
    }

    #[test]
    fn chunk_corner_and_edge() {
        let d = Dense::solid(UVec3::splat(17));
        assert_eq!(chunk_count(d.size()), UVec3::splat(2));
        let corner = mesh_chunk(&d, UVec3::ONE);
        let mut faces: Vec<u8> = corner.iter().map(|q| q.face).collect();
        faces.sort();
        assert_eq!(faces, [0, 2, 4]);
        assert!(corner.iter().all(|q| q.cell == UVec3::splat(16)));
        // Edge chunk (1,0,0): x = 16 column, 16 tall and deep; faces on +X,
        // -Y and -Z sides only.
        let edge = mesh_chunk(&d, UVec3::new(1, 0, 0));
        assert_eq!(edge.len(), 16 * 16 + 16 + 16);
    }

    #[test]
    fn single_cell_has_six_faces_in_order() {
        let mut d = Dense::new(UVec3::splat(3));
        d.set(UVec3::ONE, 7);
        let quads = mesh_chunk(&d, UVec3::ZERO);
        let faces: Vec<u8> = quads.iter().map(|q| q.face).collect();
        assert_eq!(faces, [0, 1, 2, 3, 4, 5]);
        assert!(quads.iter().all(|q| q.block == 7 && q.cell == UVec3::ONE));
    }

    #[test]
    fn empty_chunks_are_omitted() {
        let mut d = Dense::new(UVec3::splat(40));
        d.set(UVec3::splat(39), 1);
        let all = mesh_all(&d);
        assert_eq!(all.keys().copied().collect::<Vec<_>>(), [UVec3::splat(2)]);
    }

    #[test]
    fn edit_marks_only_touched_chunks() {
        let size = UVec3::splat(48);
        let inner = dirty_chunks(size, [UVec3::new(20, 20, 20)]);
        assert_eq!(inner.into_iter().collect::<Vec<_>>(), [UVec3::ONE]);
        let border = dirty_chunks(size, [UVec3::new(16, 5, 31)]);
        assert_eq!(
            border,
            HashSet::from([
                UVec3::new(1, 0, 1),
                UVec3::new(0, 0, 1),
                UVec3::new(1, 0, 2)
            ])
        );
        let edge_of_grid = dirty_chunks(size, [UVec3::new(0, 0, 47)]);
        assert_eq!(
            edge_of_grid.into_iter().collect::<Vec<_>>(),
            [UVec3::new(0, 0, 2)]
        );
    }

    struct Shapes {
        inner: Dense,
        shapes: Vec<Shape>,
    }

    impl Voxels for Shapes {
        fn size(&self) -> UVec3 {
            self.inner.size
        }
        fn block(&self, p: UVec3) -> u32 {
            self.inner.block(p)
        }
        fn shape(&self, block: u32) -> &Shape {
            &self.shapes[block as usize]
        }
    }

    /// Block 1 is a cube, 2 a slab, 3 a plant.
    fn shaped(size: UVec3) -> Shapes {
        Shapes {
            inner: Dense::new(size),
            shapes: vec![
                Shape::Cube,
                Shape::Cube,
                Shape::Boxes(vec![([0, 0, 0], [16, 8, 16])]),
                Shape::Cross,
            ],
        }
    }

    #[test]
    fn a_slab_always_draws_its_six_faces_and_exposes_a_cube_beside_it() {
        let mut v = shaped(UVec3::splat(3));
        v.inner.set(UVec3::new(1, 1, 1), 2);
        assert_eq!(mesh_chunk(&v, UVec3::ZERO).len(), 6);
        v.inner.set(UVec3::new(0, 1, 1), 1);
        let quads = mesh_chunk(&v, UVec3::ZERO);
        // The slab keeps 6; the cube beside it shows all 6 (the slab does not hide its +X face).
        assert_eq!(quads.len(), 12);
        let slab_faces = quads.iter().filter(|q| q.block == 2).count();
        assert_eq!(slab_faces, 6);
    }

    #[test]
    fn a_plant_is_four_planes_and_does_not_hide_its_neighbors() {
        let mut v = shaped(UVec3::splat(3));
        v.inner.set(UVec3::new(1, 1, 1), 3);
        v.inner.set(UVec3::new(0, 1, 1), 1);
        let quads = mesh_chunk(&v, UVec3::ZERO);
        let plant: Vec<u8> = quads
            .iter()
            .filter(|q| q.block == 3)
            .map(|q| q.face)
            .collect();
        assert_eq!(plant, [6, 7, 8, 9]);
        assert_eq!(quads.iter().filter(|q| q.block == 1).count(), 6);
    }

    #[test]
    fn shaped_grid_asks_the_ids() {
        use cantera_core::BlockGrid;
        let mut g = EditedGrid::new(std::sync::Arc::new(BlockGrid {
            size: UVec3::splat(2),
            palette: vec!["minecraft:air".into(), "minecraft:stone".into()],
            cells: vec![0; 8],
        }));
        let slab = g.intern("minecraft:oak_slab[type=bottom]");
        let poppy = g.intern("minecraft:poppy");
        let e = g.plan_set(
            cantera_core::EditKind::Place,
            &[(UVec3::ZERO, slab), (UVec3::ONE, poppy)],
        );
        g.apply(&e);
        let shaped = Shaped::new(&g);
        assert!(matches!(shaped.shape(slab), Shape::Boxes(_)));
        assert_eq!(*shaped.shape(poppy), Shape::Cross);
        assert_eq!(*shaped.shape(1), Shape::Cube);
        assert_eq!(*shaped.shape(999), Shape::Cube, "unknown refs are cubes");
        assert_eq!(mesh_chunk(&shaped, UVec3::ZERO).len(), 6 + 4);
    }

    #[test]
    fn small_edits_remesh_in_place_and_big_ones_on_a_thread() {
        assert!(!remesh_is_big(1));
        assert!(!remesh_is_big(20_000));
        assert!(remesh_is_big(20_001));
    }
}
