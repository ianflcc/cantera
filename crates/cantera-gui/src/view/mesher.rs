//! Turns voxels into the faces worth drawing, one 16³ section at a time: a
//! face is visible when its neighbor is air or not a full cube.

use super::shape::{shape_of, Box16, Shape, CUBE};
use cantera_world::{BlockId, EditedWorld};
use glam::IVec3;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

/// Side of a section, in blocks.
pub const SIDE: i32 = 16;
pub const SECTION_CELLS: usize = 4096;

/// Outward offset of each face, in the order +X, -X, +Y, -Y, +Z, -Z.
pub const FACE_DIRS: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// The key of the section holding block `p`.
pub fn section_of(p: IVec3) -> IVec3 {
    p.div_euclid(IVec3::splat(SIDE))
}

/// Position inside its section of cell `i` (`x + z*16 + y*256`).
pub fn local_of(i: usize) -> IVec3 {
    IVec3::new((i & 15) as i32, (i >> 8) as i32, ((i >> 4) & 15) as i32)
}

fn index_of(l: IVec3) -> usize {
    (l.x + l.z * SIDE + l.y * SIDE * SIDE) as usize
}

/// Read access to blocks addressed by signed coordinates; 0 is air.
pub trait Voxels {
    /// Sections that may hold blocks, in no particular order.
    fn section_keys(&self) -> Vec<IVec3>;
    /// Fills `out` (`x + z*16 + y*256`) with the section at `key`; `false`
    /// means it does not exist (all air) and `out` was not written.
    fn read_section(&self, key: IVec3, out: &mut [u32; SECTION_CELLS]) -> bool;
    fn block(&self, p: IVec3) -> u32;
    /// How a block is drawn; full cubes unless told otherwise.
    fn shape(&self, _block: u32) -> &Shape {
        &CUBE
    }
}

/// Blocks are their interned index, so air is 0.
impl Voxels for EditedWorld {
    fn section_keys(&self) -> Vec<IVec3> {
        EditedWorld::section_keys(self)
    }
    fn read_section(&self, key: IVec3, out: &mut [u32; SECTION_CELLS]) -> bool {
        let mut ids = [BlockId::AIR; SECTION_CELLS];
        if !EditedWorld::read_section(self, key, &mut ids) {
            return false;
        }
        for (cell, id) in out.iter_mut().zip(ids) {
            *cell = id.index();
        }
        true
    }
    fn block(&self, p: IVec3) -> u32 {
        self.get(p).index()
    }
}

/// A world whose blocks are drawn with the shapes their ids ask for.
pub struct Shaped<'a> {
    world: &'a EditedWorld,
    /// Per interned block index.
    shapes: Vec<Shape>,
}

impl<'a> Shaped<'a> {
    pub fn new(world: &'a EditedWorld) -> Self {
        let shapes = (0..)
            .map_while(BlockId::from_index)
            .map(|id| shape_of(&id.name()))
            .collect();
        Shaped { world, shapes }
    }
}

impl Voxels for Shaped<'_> {
    fn section_keys(&self) -> Vec<IVec3> {
        Voxels::section_keys(self.world)
    }
    fn read_section(&self, key: IVec3, out: &mut [u32; SECTION_CELLS]) -> bool {
        Voxels::read_section(self.world, key, out)
    }
    fn block(&self, p: IVec3) -> u32 {
        Voxels::block(self.world, p)
    }
    fn shape(&self, block: u32) -> &Shape {
        self.shapes.get(block as usize).unwrap_or(&CUBE)
    }
}

/// Faces of the two crossed planes of a plant, after the six box faces.
pub const CROSS_FACES: std::ops::RangeInclusive<u8> = 6..=9;

/// Normal and two tangent axes `(d, u, v)` of box face `0..6`.
pub fn face_axes(face: u8) -> (usize, usize, usize) {
    let d = (face / 2) as usize;
    (d, (d + 1) % 3, (d + 2) % 3)
}

/// One visible face of one cell (or a greedy-merged rectangle of full cubes),
/// or one plane of a plant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quad {
    pub cell: IVec3,
    /// Index into [`FACE_DIRS`], or one of [`CROSS_FACES`].
    pub face: u8,
    pub block: u32,
    /// The box this face belongs to, in sixteenths of the cell.
    pub min: [u8; 3],
    pub max: [u8; 3],
    /// Cells covered along the face's two tangent axes (`[1, 1]` when unmerged).
    pub span: [u16; 2],
    /// Side of one grid cell in blocks (`1` at full detail; `2` or `4` for LOD).
    pub scale: u8,
}

impl Quad {
    /// A face of the full cube of `cell`.
    pub fn cube_face(cell: IVec3, face: u8, block: u32) -> Quad {
        Quad::merged_cube_face(cell, face, block, [1, 1], 1)
    }

    /// A greedy-merged rectangle of full-cube faces starting at `cell`.
    pub fn merged_cube_face(cell: IVec3, face: u8, block: u32, span: [u16; 2], scale: u8) -> Quad {
        Quad {
            cell,
            face,
            block,
            min: [0; 3],
            max: [16; 3],
            span,
            scale,
        }
    }

    pub fn boxed(cell: IVec3, face: u8, block: u32, (min, max): Box16) -> Quad {
        Quad {
            cell,
            face,
            block,
            min,
            max,
            span: [1, 1],
            scale: 1,
        }
    }
}

/// The faces of the section at `key`. Full-cube faces of the same block and
/// orientation are greedy-merged per layer; non-cube shapes and crossed planes
/// stay unmerged.
pub fn mesh_chunk(v: &impl Voxels, key: IVec3) -> Vec<Quad> {
    let mut cells = [0u32; SECTION_CELLS];
    if !v.read_section(key, &mut cells) {
        return Vec::new();
    }
    let base = key * SIDE;
    let mut quads = Vec::new();

    // Greedy-merge full-cube faces per layer along each of the six directions.
    let mut mask = [0u32; (SIDE * SIDE) as usize];
    for (face, &dir) in FACE_DIRS.iter().enumerate() {
        let (d, u, v_axis) = face_axes(face as u8);
        for s in 0..SIDE {
            for b in 0..SIDE {
                for a in 0..SIDE {
                    let mut l = [0i32; 3];
                    l[d] = s;
                    l[u] = a;
                    l[v_axis] = b;
                    let local = IVec3::from_array(l);
                    let block = cells[index_of(local)];
                    let visible = if block != 0 && matches!(v.shape(block), Shape::Cube) {
                        let n = local + dir;
                        let next =
                            if n.cmpge(IVec3::ZERO).all() && n.cmplt(IVec3::splat(SIDE)).all() {
                                cells[index_of(n)]
                            } else {
                                v.block(base + n)
                            };
                        next == 0 || !matches!(v.shape(next), Shape::Cube)
                    } else {
                        false
                    };
                    mask[(a + b * SIDE) as usize] = if visible { block } else { 0 };
                }
            }
            for b in 0..SIDE {
                let mut a = 0;
                while a < SIDE {
                    let block = mask[(a + b * SIDE) as usize];
                    if block == 0 {
                        a += 1;
                        continue;
                    }
                    let mut w = 1;
                    while a + w < SIDE && mask[(a + w + b * SIDE) as usize] == block {
                        w += 1;
                    }
                    let mut h = 1;
                    'grow: while b + h < SIDE {
                        for k in 0..w {
                            if mask[(a + k + (b + h) * SIDE) as usize] != block {
                                break 'grow;
                            }
                        }
                        h += 1;
                    }
                    for j in 0..h {
                        for k in 0..w {
                            mask[(a + k + (b + j) * SIDE) as usize] = 0;
                        }
                    }
                    let mut l = [0i32; 3];
                    l[d] = s;
                    l[u] = a;
                    l[v_axis] = b;
                    quads.push(Quad::merged_cube_face(
                        base + IVec3::from_array(l),
                        face as u8,
                        block,
                        [w as u16, h as u16],
                        1,
                    ));
                    a += w;
                }
            }
        }
    }

    // Non-cube shapes and crossed planes are emitted unmerged.
    for (i, &block) in cells.iter().enumerate() {
        if block == 0 {
            continue;
        }
        match v.shape(block) {
            Shape::Cube => {}
            Shape::Boxes(boxes) => {
                let cell = base + local_of(i);
                for b in boxes {
                    quads.extend((0..6).map(|f| Quad::boxed(cell, f, block, *b)));
                }
            }
            Shape::Cross => {
                let cell = base + local_of(i);
                quads.extend(CROSS_FACES.map(|f| Quad::boxed(cell, f, block, ([0; 3], [16; 3]))));
            }
        }
    }
    quads
}

/// Distances (in blocks, eye to section center) where a chunk switches between
/// full detail (1), 2× coarse (2) and 4× coarse (4).
pub const LOD_NEAR: f32 = 192.0;
pub const LOD_FAR: f32 = 384.0;
pub const LOD_HYSTERESIS: f32 = 16.0;

/// Target LOD step (`1`, `2`, or `4`) given the chunk's `current` step and
/// `dist` from the camera eye to the section center, with hysteresis to avoid
/// popping back and forth at the boundary.
pub fn lod_level(current: u32, dist: f32) -> u32 {
    match current {
        1 => {
            if dist > LOD_FAR + LOD_HYSTERESIS {
                4
            } else if dist > LOD_NEAR + LOD_HYSTERESIS {
                2
            } else {
                1
            }
        }
        2 => {
            if dist < LOD_NEAR - LOD_HYSTERESIS {
                1
            } else if dist > LOD_FAR + LOD_HYSTERESIS {
                4
            } else {
                2
            }
        }
        _ => {
            if dist < LOD_NEAR - LOD_HYSTERESIS {
                1
            } else if dist < LOD_FAR - LOD_HYSTERESIS {
                2
            } else {
                4
            }
        }
    }
}

/// Most common non-air block in the `step³` sub-cube starting at `origin`
/// inside `cells` (same rule as `cantera-render`'s `representative`).
fn representative(cells: &[u32; SECTION_CELLS], origin: IVec3, step: i32) -> u32 {
    let mut best = 0u32;
    let mut best_n = 0u32;
    let mut seen: [(u32, u32); 8] = [(0, 0); 8];
    let mut used = 0usize;
    for dy in 0..step {
        for dz in 0..step {
            for dx in 0..step {
                let b = cells[index_of(origin + IVec3::new(dx, dy, dz))];
                if b == 0 {
                    continue;
                }
                let i = match seen[..used].iter().position(|(id, _)| *id == b) {
                    Some(i) => i,
                    None if used < seen.len() => {
                        seen[used] = (b, 0);
                        used += 1;
                        used - 1
                    }
                    None => continue,
                };
                seen[i].1 += 1;
                if seen[i].1 > best_n {
                    best_n = seen[i].1;
                    best = b;
                }
            }
        }
    }
    best
}

/// Meshes the section at `key` at coarse resolution `step` (`2` or `4`): each
/// `step³` cell takes its most common non-air block, drawn as greedy-merged
/// full cubes with `scale = step`.
pub fn mesh_chunk_lod(v: &impl Voxels, key: IVec3, step: u32) -> Vec<Quad> {
    if step <= 1 {
        return mesh_chunk(v, key);
    }
    let step_i = step as i32;
    debug_assert!(step == 2 || step == 4);
    let mut cells = [0u32; SECTION_CELLS];
    if !v.read_section(key, &mut cells) {
        return Vec::new();
    }
    let n = SIDE / step_i;
    let n_u = n as usize;
    let mut coarse = vec![0u32; n_u * n_u * n_u];
    for cy in 0..n {
        for cz in 0..n {
            for cx in 0..n {
                let rep = representative(&cells, IVec3::new(cx, cy, cz) * step_i, step_i);
                coarse[(cx + cz * n + cy * n * n) as usize] = rep;
            }
        }
    }
    let at = |x: i32, y: i32, z: i32| coarse[(x + z * n + y * n * n) as usize];
    let base = key * SIDE;
    let mut quads = Vec::new();
    let mut mask = vec![0u32; n_u * n_u];

    for (face, &dir) in FACE_DIRS.iter().enumerate() {
        let (d, u, v_axis) = face_axes(face as u8);
        let positive = face % 2 == 0;
        for s in 0..n {
            for b in 0..n {
                for a in 0..n {
                    let mut c = [0i32; 3];
                    c[d] = s;
                    c[u] = a;
                    c[v_axis] = b;
                    let block = at(c[0], c[1], c[2]);
                    if block == 0 {
                        mask[(a + b * n) as usize] = 0;
                        continue;
                    }
                    let next = if (positive && s + 1 < n) || (!positive && s > 0) {
                        let mut nc = c;
                        nc[d] += dir[d];
                        at(nc[0], nc[1], nc[2])
                    } else {
                        let mut p = [0i32; 3];
                        p[u] = a * step_i + step_i / 2;
                        p[v_axis] = b * step_i + step_i / 2;
                        p[d] = if positive { SIDE } else { -1 };
                        v.block(base + IVec3::from_array(p))
                    };
                    mask[(a + b * n) as usize] = if next == 0 { block } else { 0 };
                }
            }
            for b in 0..n {
                let mut a = 0;
                while a < n {
                    let block = mask[(a + b * n) as usize];
                    if block == 0 {
                        a += 1;
                        continue;
                    }
                    let mut w = 1;
                    while a + w < n && mask[(a + w + b * n) as usize] == block {
                        w += 1;
                    }
                    let mut h = 1;
                    'grow: while b + h < n {
                        for k in 0..w {
                            if mask[(a + k + (b + h) * n) as usize] != block {
                                break 'grow;
                            }
                        }
                        h += 1;
                    }
                    for j in 0..h {
                        for k in 0..w {
                            mask[(a + k + (b + j) * n) as usize] = 0;
                        }
                    }
                    let mut l = [0i32; 3];
                    l[d] = s * step_i;
                    l[u] = a * step_i;
                    l[v_axis] = b * step_i;
                    quads.push(Quad::merged_cube_face(
                        base + IVec3::from_array(l),
                        face as u8,
                        block,
                        [w as u16, h as u16],
                        step as u8,
                    ));
                    a += w;
                }
            }
        }
    }
    quads
}

/// Every non-empty section, meshed in parallel.
pub fn mesh_all(v: &(impl Voxels + Sync)) -> HashMap<IVec3, Vec<Quad>> {
    v.section_keys()
        .into_par_iter()
        .map(|k| (k, mesh_chunk(v, k)))
        .filter(|(_, q)| !q.is_empty())
        .collect()
}

/// The sections `keys`, meshed in parallel. Every key comes back, an empty
/// one too, so the caller can drop the meshes of sections that emptied.
pub fn mesh_keys(v: &(impl Voxels + Sync), keys: &HashSet<IVec3>) -> HashMap<IVec3, Vec<Quad>> {
    keys.par_iter().map(|&k| (k, mesh_chunk(v, k))).collect()
}

/// Sections to re-mesh after `cells` changed: their own section, plus the
/// neighbor section when a cell sits on a section boundary.
pub fn dirty_chunks(cells: impl IntoIterator<Item = IVec3>) -> HashSet<IVec3> {
    let mut out = HashSet::new();
    for cell in cells {
        let key = section_of(cell);
        let local = cell - key * SIDE;
        out.insert(key);
        for (axis, step) in [IVec3::X, IVec3::Y, IVec3::Z].into_iter().enumerate() {
            if local[axis] == 0 {
                out.insert(key - step);
            }
            if local[axis] == SIDE - 1 {
                out.insert(key + step);
            }
        }
    }
    out
}

/// Each key and its six face neighbors.
pub fn with_neighbors(keys: impl IntoIterator<Item = IVec3>) -> HashSet<IVec3> {
    let mut out = HashSet::new();
    for k in keys {
        out.insert(k);
        out.extend(FACE_DIRS.map(|d| k + d));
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

    /// Blocks in a map; every section holding a stored cell (even air)
    /// exists. Block 1 is a cube, 2 a slab, 3 a plant.
    #[derive(Default)]
    struct Map {
        cells: HashMap<IVec3, u32>,
    }

    static SHAPES: std::sync::LazyLock<[Shape; 5]> = std::sync::LazyLock::new(|| {
        [
            Shape::Cube,
            Shape::Cube,
            Shape::Boxes(vec![([0, 0, 0], [16, 8, 16])]),
            Shape::Cross,
            Shape::Cube,
        ]
    });

    impl Map {
        fn solid(n: i32) -> Self {
            let mut m = Map::default();
            for y in 0..n {
                for z in 0..n {
                    for x in 0..n {
                        m.set(IVec3::new(x, y, z), 1);
                    }
                }
            }
            m
        }
        fn set(&mut self, p: IVec3, b: u32) {
            self.cells.insert(p, b);
        }
    }

    impl Voxels for Map {
        fn section_keys(&self) -> Vec<IVec3> {
            let keys: HashSet<IVec3> = self.cells.keys().map(|p| section_of(*p)).collect();
            keys.into_iter().collect()
        }
        fn read_section(&self, key: IVec3, out: &mut [u32; SECTION_CELLS]) -> bool {
            let base = key * SIDE;
            let mut any = false;
            for (i, cell) in out.iter_mut().enumerate() {
                let p = base + local_of(i);
                *cell = self.block(p);
                any |= self.cells.contains_key(&p);
            }
            any
        }
        fn block(&self, p: IVec3) -> u32 {
            self.cells.get(&p).copied().unwrap_or(0)
        }
        fn shape(&self, block: u32) -> &Shape {
            &SHAPES[block as usize]
        }
    }

    fn covered_area(quads: &[Quad]) -> usize {
        quads
            .iter()
            .map(|q| usize::from(q.span[0]) * usize::from(q.span[1]))
            .sum()
    }

    fn total(v: &Map) -> usize {
        mesh_all(v).values().map(|q| covered_area(q)).sum()
    }

    #[test]
    fn solid_cube_has_only_outer_faces() {
        assert_eq!(total(&Map::solid(10)), 6 * 100);
    }

    #[test]
    fn no_faces_between_adjacent_blocks() {
        let mut m = Map::default();
        m.set(IVec3::new(1, 1, 1), 1);
        m.set(IVec3::new(2, 1, 1), 1);
        assert_eq!(total(&m), 10);
    }

    #[test]
    fn section_border_faces_hidden() {
        let mut m = Map::default();
        m.set(IVec3::new(15, 0, 0), 1);
        m.set(IVec3::new(16, 0, 0), 1);
        assert_eq!(total(&m), 10);
        let mut neg = Map::default();
        neg.set(IVec3::new(-1, -1, -1), 1);
        neg.set(IVec3::new(0, -1, -1), 1);
        assert_eq!(total(&neg), 10, "also across the zero line");
    }

    #[test]
    fn negative_coords_mesh() {
        let mut m = Map::default();
        m.set(IVec3::new(-17, -70, -1), 1);
        let all = mesh_all(&m);
        assert_eq!(all.len(), 1);
        let quads = &all[&IVec3::new(-2, -5, -1)];
        assert_eq!(quads.len(), 6);
        assert!(quads.iter().all(|q| q.cell == IVec3::new(-17, -70, -1)));
    }

    #[test]
    fn chunk_corner_and_edge() {
        let m = Map::solid(17);
        assert_eq!(m.section_keys().len(), 8);
        let corner = mesh_chunk(&m, IVec3::ONE);
        let mut faces: Vec<u8> = corner.iter().map(|q| q.face).collect();
        faces.sort();
        assert_eq!(faces, [0, 2, 4]);
        assert!(corner.iter().all(|q| q.cell == IVec3::splat(16)));
        // Edge chunk (1,0,0): x = 16 column, 16 tall and deep; faces on +X,
        // -Y and -Z sides only (3 merged quads covering 16*16 + 16 + 16 faces).
        let edge = mesh_chunk(&m, IVec3::new(1, 0, 0));
        assert_eq!(edge.len(), 3);
        assert_eq!(covered_area(&edge), 16 * 16 + 16 + 16);
    }

    #[test]
    fn single_cell_has_six_faces_in_order() {
        let mut m = Map::default();
        m.set(IVec3::ONE, 1);
        let quads = mesh_chunk(&m, IVec3::ZERO);
        let faces: Vec<u8> = quads.iter().map(|q| q.face).collect();
        assert_eq!(faces, [0, 1, 2, 3, 4, 5]);
        assert!(quads.iter().all(|q| q.block == 1 && q.cell == IVec3::ONE));
    }

    #[test]
    fn empty_chunks_are_omitted() {
        let mut m = Map::default();
        m.set(IVec3::ZERO, 0);
        m.set(IVec3::splat(39), 1);
        assert_eq!(m.section_keys().len(), 2);
        let all = mesh_all(&m);
        assert_eq!(all.keys().copied().collect::<Vec<_>>(), [IVec3::splat(2)]);
    }

    #[test]
    fn mesh_keys_reports_emptied_sections() {
        let mut m = Map::default();
        m.set(IVec3::splat(20), 1);
        let out = mesh_keys(&m, &HashSet::from([IVec3::ONE, IVec3::new(-3, 0, 0)]));
        assert_eq!(out.len(), 2, "asked keys come back even when empty");
        assert_eq!(out[&IVec3::ONE].len(), 6);
        assert!(out[&IVec3::new(-3, 0, 0)].is_empty());
    }

    #[test]
    fn edit_marks_only_touched_chunks() {
        let inner = dirty_chunks([IVec3::new(20, 20, 20)]);
        assert_eq!(inner.into_iter().collect::<Vec<_>>(), [IVec3::ONE]);
        let border = dirty_chunks([IVec3::new(16, 5, 31)]);
        assert_eq!(
            border,
            HashSet::from([
                IVec3::new(1, 0, 1),
                IVec3::new(0, 0, 1),
                IVec3::new(1, 0, 2)
            ])
        );
        // No grid edge any more: the corner cell dirties the sections past it.
        let corner = dirty_chunks([IVec3::new(0, 0, 47)]);
        assert_eq!(
            corner,
            HashSet::from([
                IVec3::new(0, 0, 2),
                IVec3::new(-1, 0, 2),
                IVec3::new(0, -1, 2),
                IVec3::new(0, 0, 3)
            ])
        );
        let below_zero = dirty_chunks([IVec3::new(-1, 5, 5)]);
        assert_eq!(
            below_zero,
            HashSet::from([IVec3::new(-1, 0, 0), IVec3::new(0, 0, 0)])
        );
    }

    #[test]
    fn with_neighbors_counts() {
        assert_eq!(with_neighbors([IVec3::new(-4, 2, 9)]).len(), 7);
        let two = with_neighbors([IVec3::ZERO, IVec3::X]);
        assert_eq!(two.len(), 12, "the shared faces count once");
    }

    #[test]
    fn a_slab_always_draws_its_six_faces_and_exposes_a_cube_beside_it() {
        let mut m = Map::default();
        m.set(IVec3::new(1, 1, 1), 2);
        assert_eq!(mesh_chunk(&m, IVec3::ZERO).len(), 6);
        m.set(IVec3::new(0, 1, 1), 1);
        let quads = mesh_chunk(&m, IVec3::ZERO);
        // The slab keeps 6; the cube beside it shows all 6 (the slab does not hide its +X face).
        assert_eq!(quads.len(), 12);
        let slab_faces = quads.iter().filter(|q| q.block == 2).count();
        assert_eq!(slab_faces, 6);
    }

    #[test]
    fn a_slab_in_the_next_section_does_not_hide_a_cube() {
        let mut m = Map::default();
        m.set(IVec3::new(15, 0, 0), 1);
        m.set(IVec3::new(16, 0, 0), 2);
        assert_eq!(mesh_chunk(&m, IVec3::ZERO).len(), 6);
    }

    #[test]
    fn a_plant_is_four_planes_and_does_not_hide_its_neighbors() {
        let mut m = Map::default();
        m.set(IVec3::new(1, 1, 1), 3);
        m.set(IVec3::new(0, 1, 1), 1);
        let quads = mesh_chunk(&m, IVec3::ZERO);
        let plant: Vec<u8> = quads
            .iter()
            .filter(|q| q.block == 3)
            .map(|q| q.face)
            .collect();
        assert_eq!(plant, [6, 7, 8, 9]);
        assert_eq!(quads.iter().filter(|q| q.block == 1).count(), 6);
    }

    fn stone() -> BlockId {
        BlockId::parse("minecraft:stone").unwrap()
    }

    /// A solid stone box from `min`, `size` blocks across.
    fn solid_world(min: IVec3, size: IVec3) -> EditedWorld {
        let mut base = cantera_world::World::new();
        for y in 0..size.y {
            for z in 0..size.z {
                for x in 0..size.x {
                    base.set(min + IVec3::new(x, y, z), stone());
                }
            }
        }
        EditedWorld::new(std::sync::Arc::new(base))
    }

    #[test]
    fn world_adapter_reads_sections_and_air_outside() {
        let w = solid_world(IVec3::ZERO, IVec3::new(17, 2, 3));
        let s = stone().index();
        let mut keys = Voxels::section_keys(&w);
        keys.sort_by_key(|k| k.to_array());
        assert_eq!(keys, [IVec3::ZERO, IVec3::X]);
        assert_eq!(Voxels::block(&w, IVec3::new(16, 1, 2)), s);
        assert_eq!(Voxels::block(&w, IVec3::new(17, 0, 0)), 0);
        assert_eq!(Voxels::block(&w, IVec3::new(-1, 0, 0)), 0);
        let mut out = [7; SECTION_CELLS];
        assert!(!Voxels::read_section(&w, IVec3::NEG_X, &mut out));
        assert!(Voxels::read_section(&w, IVec3::X, &mut out));
        assert_eq!(out[0], s, "x = 16 is inside");
        assert_eq!(out[1], 0, "x = 17 is past the box");
        // A solid box: only its outer faces.
        assert_eq!(
            mesh_all(&w)
                .values()
                .map(|q| covered_area(q))
                .sum::<usize>(),
            2 * (17 * 2 + 17 * 3 + 2 * 3)
        );
    }

    #[test]
    fn shaped_world_asks_the_ids() {
        let mut w = EditedWorld::new(std::sync::Arc::new(cantera_world::World::new()));
        let slab = BlockId::parse("minecraft:oak_slab[type=bottom]").unwrap();
        let poppy = BlockId::parse("minecraft:poppy").unwrap();
        let e = w.plan_set(
            cantera_world::EditKind::Place,
            &[(IVec3::ZERO, slab), (IVec3::ONE, poppy)],
        );
        w.apply(&e);
        let shaped = Shaped::new(&w);
        assert!(matches!(shaped.shape(slab.index()), Shape::Boxes(_)));
        assert_eq!(*shaped.shape(poppy.index()), Shape::Cross);
        assert_eq!(*shaped.shape(stone().index()), Shape::Cube);
        assert_eq!(
            *shaped.shape(u32::MAX),
            Shape::Cube,
            "unknown ids are cubes"
        );
        assert_eq!(mesh_chunk(&shaped, IVec3::ZERO).len(), 6 + 4);
    }

    #[test]
    fn script_world_below_zero_editable() {
        use crate::view::pick::{neighbor, pick};
        use glam::Vec3;
        let cell = IVec3::new(-500, -60, 0);
        let mut w = solid_world(cell, IVec3::ONE);
        let quads = mesh_all(&w);
        assert_eq!(quads.values().map(Vec::len).sum::<usize>(), 6);
        assert!(quads.contains_key(&section_of(cell)));
        let bounds = w.bounds().unwrap();
        let hit = pick(&w, bounds, Vec3::new(-499.5, -50.0, 0.5), Vec3::NEG_Y).unwrap();
        assert_eq!(hit.cell, cell);
        let above = neighbor(hit.cell, hit.face);
        assert_eq!(above, cell + IVec3::Y);
        let e = w.plan_set(cantera_world::EditKind::Place, &[(above, stone())]);
        w.apply(&e);
        assert_eq!(w.get(above), stone());
    }

    #[test]
    fn small_edits_remesh_in_place_and_big_ones_on_a_thread() {
        assert!(!remesh_is_big(1));
        assert!(!remesh_is_big(20_000));
        assert!(remesh_is_big(20_001));
    }

    /// Reference unmerged cube-face set for one section: `(cell, face, block)`.
    fn unmerged_cube_faces(v: &impl Voxels, key: IVec3) -> HashSet<(IVec3, u8, u32)> {
        let mut cells = [0u32; SECTION_CELLS];
        if !v.read_section(key, &mut cells) {
            return HashSet::new();
        }
        let base = key * SIDE;
        let mut out = HashSet::new();
        for (i, &block) in cells.iter().enumerate() {
            if block == 0 || !matches!(v.shape(block), Shape::Cube) {
                continue;
            }
            let local = local_of(i);
            let cell = base + local;
            for (face, &d) in FACE_DIRS.iter().enumerate() {
                let n = local + d;
                let next = if n.cmpge(IVec3::ZERO).all() && n.cmplt(IVec3::splat(SIDE)).all() {
                    cells[index_of(n)]
                } else {
                    v.block(base + n)
                };
                if next == 0 || !matches!(v.shape(next), Shape::Cube) {
                    out.insert((cell, face as u8, block));
                }
            }
        }
        out
    }

    /// Expands merged quads into the unit `(cell, face, block)` faces they cover.
    fn expand_quads(quads: &[Quad]) -> HashSet<(IVec3, u8, u32)> {
        let mut out = HashSet::new();
        for q in quads {
            if q.face >= 6 {
                continue;
            }
            let (_, u, v) = face_axes(q.face);
            for dv in 0..i32::from(q.span[1]) {
                for du in 0..i32::from(q.span[0]) {
                    let mut p = q.cell.to_array();
                    p[u] += du;
                    p[v] += dv;
                    assert!(
                        out.insert((IVec3::from_array(p), q.face, q.block)),
                        "overlapping quad at {p:?} face {}",
                        q.face
                    );
                }
            }
        }
        out
    }

    #[test]
    fn greedy_same_surface() {
        // 100 deterministic random 1-section worlds with 2 cube block types (1 and 4).
        let mut state: u64 = 0x5eed_cafe_1234_5678;
        let mut next_u32 = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 32) as u32
        };
        for seed in 0..100 {
            let mut m = Map::default();
            for y in 0..SIDE {
                for z in 0..SIDE {
                    for x in 0..SIDE {
                        let r = next_u32() % 5;
                        let b = match r {
                            0 | 1 => 1,
                            2 => 4,
                            _ => 0,
                        };
                        if b != 0 {
                            m.set(IVec3::new(x, y, z), b);
                        }
                    }
                }
            }
            let quads = mesh_chunk(&m, IVec3::ZERO);
            let covered = expand_quads(&quads);
            let expected = unmerged_cube_faces(&m, IVec3::ZERO);
            assert_eq!(covered, expected, "seed {seed}");
            assert!(quads.len() <= expected.len(), "seed {seed}");
        }
    }

    #[test]
    fn flat_floor_is_one_quad() {
        let mut m = Map::default();
        for z in 0..SIDE {
            for x in 0..SIDE {
                m.set(IVec3::new(x, 0, z), 1);
            }
        }
        let quads = mesh_chunk(&m, IVec3::ZERO);
        assert_eq!(
            quads.len(),
            6,
            "one merged quad per side of the 16x1x16 slab"
        );
    }

    #[test]
    fn different_blocks_not_merged() {
        let mut m = Map::default();
        for z in 0..SIDE {
            for x in 0..SIDE {
                let b = if (x + z) % 2 == 0 { 1 } else { 4 };
                m.set(IVec3::new(x, 0, z), b);
            }
        }
        let quads = mesh_chunk(&m, IVec3::ZERO);
        let top = quads.iter().filter(|q| q.face == 2).count();
        assert_eq!(top, 256);
    }

    #[test]
    fn shapes_not_merged() {
        let mut m = Map::default();
        for x in 0..4 {
            m.set(IVec3::new(x, 0, 0), 2); // slab (Shape::Boxes)
        }
        let quads = mesh_chunk(&m, IVec3::ZERO);
        assert_eq!(quads.len(), 4 * 6);
        assert!(quads.iter().all(|q| q.span == [1, 1] && q.scale == 1));
    }

    #[test]
    fn lod_full_section_one_cube() {
        let m = Map::solid(SIDE);
        let quads = mesh_chunk_lod(&m, IVec3::ZERO, 4);
        assert_eq!(quads.len(), 6);
        assert!(quads.iter().all(|q| q.scale == 4 && q.span == [4, 4]));
    }

    #[test]
    fn lod_keeps_silhouette() {
        let mut m = Map::default();
        for y in 0..SIDE {
            m.set(IVec3::new(0, y, 0), 1);
        }
        let quads = mesh_chunk_lod(&m, IVec3::ZERO, 2);
        assert!(!quads.is_empty());
        assert!(quads.iter().all(|q| q.scale == 2));
        // Top of the 1x16x1 tower must still reach y = 16 (cell.y + scale == 16 on face +Y).
        assert!(
            quads
                .iter()
                .any(|q| q.face == 2 && q.cell.y + i32::from(q.scale) == SIDE),
            "tower silhouette lost: {quads:?}"
        );
    }

    #[test]
    fn lod_hysteresis() {
        assert_eq!(lod_level(1, 200.0), 1);
        assert_eq!(lod_level(1, 209.0), 2);
        assert_eq!(lod_level(2, 180.0), 2);
        assert_eq!(lod_level(2, 175.0), 1);
        assert_eq!(lod_level(2, 395.0), 2);
        assert_eq!(lod_level(2, 401.0), 4);
        assert_eq!(lod_level(4, 370.0), 4);
        assert_eq!(lod_level(4, 367.0), 2);
    }
}
