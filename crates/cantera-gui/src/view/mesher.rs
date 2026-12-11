//! Turns a voxel grid into the faces worth drawing, chunk by chunk: a face
//! is visible when its neighbor is air or outside the grid.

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
}

impl Voxels for EditedGrid {
    fn size(&self) -> UVec3 {
        EditedGrid::size(self)
    }
    fn block(&self, p: UVec3) -> u32 {
        self.cell(p)
    }
}

/// One visible face of one cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quad {
    pub cell: UVec3,
    /// Index into [`FACE_DIRS`].
    pub face: u8,
    pub block: u32,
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
                for (face, &d) in FACE_DIRS.iter().enumerate() {
                    let open = match offset(size, cell, d) {
                        Some(n) => v.block(n) == 0,
                        None => true,
                    };
                    if open {
                        quads.push(Quad {
                            cell,
                            face: face as u8,
                            block,
                        });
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

    #[test]
    fn small_edits_remesh_in_place_and_big_ones_on_a_thread() {
        assert!(!remesh_is_big(1));
        assert!(!remesh_is_big(20_000));
        assert!(remesh_is_big(20_001));
    }
}
