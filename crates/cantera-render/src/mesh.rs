//! Greedy meshing of 16³ sections: only faces that can be seen, merged into
//! the biggest rectangles of one block, at full resolution or coarser
//! (`lod` 1, 2, 3 = cells of 2³, 4³, 8³ blocks) for far views.

use crate::look::{look, Look};
use cantera_core::shape::{shape_of, Box16, Shape};
use cantera_world::{BlockId, SectionKind, World};
use glam::IVec3;
use rustc_hash::FxHashMap;

/// A flat rectangle of one block face. `size` is 0 along the face's normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub min: [f32; 3],
    pub size: [f32; 3],
    /// 0:+x 1:-x 2:+y 3:-y 4:+z 5:-z
    pub face: u8,
    pub rgba: [u8; 4],
}

impl Quad {
    pub fn axis(&self) -> usize {
        usize::from(self.face / 2)
    }

    pub fn positive(&self) -> bool {
        self.face.is_multiple_of(2)
    }

    pub fn corners(&self) -> [[f32; 3]; 4] {
        let d = self.axis();
        let (u, v) = ((d + 1) % 3, (d + 2) % 3);
        let at = |du: f32, dv: f32| {
            let mut p = self.min;
            p[u] += du;
            p[v] += dv;
            p
        };
        [
            at(0.0, 0.0),
            at(self.size[u], 0.0),
            at(self.size[u], self.size[v]),
            at(0.0, self.size[v]),
        ]
    }

    pub fn max(&self) -> [f32; 3] {
        [
            self.min[0] + self.size[0],
            self.min[1] + self.size[1],
            self.min[2] + self.size[2],
        ]
    }

    pub fn is_clear(&self) -> bool {
        self.rgba[3] < 255
    }
}

/// What one section turns into.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub opaque: Vec<Quad>,
    pub clear: Vec<Quad>,
    pub lod: u8,
}

impl Mesh {
    pub fn quad_count(&self) -> usize {
        self.opaque.len() + self.clear.len()
    }
}

/// Brightness of a face, so shapes read without real lighting.
pub const SHADE: [f32; 6] = [0.72, 0.72, 1.0, 0.5, 0.86, 0.86];

pub const MAX_LOD: u8 = 3;

/// Cells of a section at some `lod`, `n` per side.
struct Grid {
    n: usize,
    cells: Vec<BlockId>,
}

impl Grid {
    fn at(&self, x: usize, y: usize, z: usize) -> BlockId {
        self.cells[x + z * self.n + y * self.n * self.n]
    }
}

/// The block that stands for the `step³` blocks starting at `p`: the most
/// common visible one, so a thin wall does not vanish when seen from far.
fn representative(world: &World, p: IVec3, step: i32) -> BlockId {
    let mut best = BlockId::AIR;
    let mut best_n = 0;
    let mut seen: [(BlockId, u32); 8] = [(BlockId::AIR, 0); 8];
    let mut used = 0;
    for dy in 0..step {
        for dz in 0..step {
            for dx in 0..step {
                let b = world.get(p + IVec3::new(dx, dy, dz));
                if look(b).invisible {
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

fn load_grid(world: &World, key: IVec3, lod: u8) -> Option<Grid> {
    let origin = key * 16;
    let mut cells = Box::new([BlockId::AIR; 4096]);
    let kind = world.read_section(key, &mut cells);
    if kind == SectionKind::Missing {
        return None;
    }
    if lod == 0 {
        return Some(Grid {
            n: 16,
            cells: match kind {
                SectionKind::Uniform(b) => vec![b; 4096],
                _ => cells.to_vec(),
            },
        });
    }
    let step = 1i32 << lod;
    let n = (16 / step) as usize;
    let mut out = Vec::with_capacity(n * n * n);
    for y in 0..n {
        for z in 0..n {
            for x in 0..n {
                let p = origin + IVec3::new(x as i32, y as i32, z as i32) * step;
                out.push(representative(world, p, step));
            }
        }
    }
    Some(Grid { n, cells: out })
}

/// Whether a face of full-cube `a` is seen when `b` is next to it.
/// Non-cubic neighbors (stairs, slabs, doors, fences...) never hide a full
/// cube's face.
fn exposed(a: &Look, a_id: BlockId, b: &Look, b_id: BlockId, b_is_cube: bool) -> bool {
    if a.invisible {
        return false;
    }
    if b.invisible || !b_is_cube {
        return true;
    }
    if b.alpha == 255 {
        return false;
    }
    // Next to something see-through: seen unless it is the same block.
    a.alpha == 255 || a_id != b_id
}

fn rgba(l: &Look) -> [u8; 4] {
    [l.rgb[0], l.rgb[1], l.rgb[2], l.alpha]
}

fn push_box16(mesh: &mut Mesh, cell: IVec3, (lo, hi): Box16, color: [u8; 4]) {
    let x0 = cell.x as f32 + lo[0] as f32 / 16.0;
    let y0 = cell.y as f32 + lo[1] as f32 / 16.0;
    let z0 = cell.z as f32 + lo[2] as f32 / 16.0;
    let dx = (hi[0] - lo[0]) as f32 / 16.0;
    let dy = (hi[1] - lo[1]) as f32 / 16.0;
    let dz = (hi[2] - lo[2]) as f32 / 16.0;
    let faces = [
        ([x0 + dx, y0, z0], [0.0, dy, dz], 0u8), // +x
        ([x0, y0, z0], [0.0, dy, dz], 1u8),      // -x
        ([x0, y0 + dy, z0], [dx, 0.0, dz], 2u8), // +y
        ([x0, y0, z0], [dx, 0.0, dz], 3u8),      // -y
        ([x0, y0, z0 + dz], [dx, dy, 0.0], 4u8), // +z
        ([x0, y0, z0], [dx, dy, 0.0], 5u8),      // -z
    ];
    let target = if color[3] < 255 {
        &mut mesh.clear
    } else {
        &mut mesh.opaque
    };
    for (min, size, face) in faces {
        target.push(Quad {
            min,
            size,
            face,
            rgba: color,
        });
    }
}

/// Meshes the section at `key`. `lod` 0 is every block (including non-cubic
/// shapes like stairs, slabs, doors, fences and plants).
pub fn mesh_section(world: &World, key: IVec3, lod: u8) -> Mesh {
    let lod = lod.min(MAX_LOD);
    let mut mesh = Mesh {
        lod,
        ..Mesh::default()
    };
    let Some(grid) = load_grid(world, key, lod) else {
        return mesh;
    };
    let n = grid.n;
    let step = 1i32 << lod;
    let origin = key * 16;
    let mut looks: FxHashMap<BlockId, Look> = FxHashMap::default();
    let mut look_of = |b: BlockId| *looks.entry(b).or_insert_with(|| look(b));
    let mut shapes: FxHashMap<BlockId, Shape> = FxHashMap::default();
    let is_cube_cached = |shapes: &mut FxHashMap<BlockId, Shape>, b: BlockId| -> bool {
        if lod > 0 {
            return true;
        }
        matches!(
            shapes.entry(b).or_insert_with(|| shape_of(&b.name())),
            Shape::Cube
        )
    };
    // The block just outside a face of the section, for boundary cell (a, b).
    let outside = |face: usize, a: usize, b: usize| -> BlockId {
        let d = face / 2;
        let (u, v) = ((d + 1) % 3, (d + 2) % 3);
        let mut p = [0i32; 3];
        p[u] = a as i32 * step + step / 2;
        p[v] = b as i32 * step + step / 2;
        p[d] = if face.is_multiple_of(2) { 16 } else { -1 };
        world.get(origin + IVec3::from_array(p))
    };
    let mut mask: Vec<Option<BlockId>> = vec![None; n * n];
    for face in 0..6usize {
        let d = face / 2;
        let positive = face % 2 == 0;
        let (u, v) = ((d + 1) % 3, (d + 2) % 3);
        for s in 0..n {
            for b in 0..n {
                for a in 0..n {
                    let mut c = [0usize; 3];
                    c[d] = s;
                    c[u] = a;
                    c[v] = b;
                    let here = grid.at(c[0], c[1], c[2]);
                    let lh = look_of(here);
                    if lh.invisible || !is_cube_cached(&mut shapes, here) {
                        mask[a + b * n] = None;
                        continue;
                    }
                    let inside = if positive { s + 1 < n } else { s > 0 };
                    let next = if inside {
                        let mut e = c;
                        if positive {
                            e[d] += 1;
                        } else {
                            e[d] -= 1;
                        }
                        grid.at(e[0], e[1], e[2])
                    } else {
                        outside(face, a, b)
                    };
                    let ln = look_of(next);
                    let next_cube = is_cube_cached(&mut shapes, next);
                    mask[a + b * n] = exposed(&lh, here, &ln, next, next_cube).then_some(here);
                }
            }
            // Merge equal neighbours into rectangles.
            for b in 0..n {
                let mut a = 0;
                while a < n {
                    let Some(id) = mask[a + b * n] else {
                        a += 1;
                        continue;
                    };
                    let mut w = 1;
                    while a + w < n && mask[a + w + b * n] == Some(id) {
                        w += 1;
                    }
                    let mut h = 1;
                    'grow: while b + h < n {
                        for k in 0..w {
                            if mask[a + k + (b + h) * n] != Some(id) {
                                break 'grow;
                            }
                        }
                        h += 1;
                    }
                    for j in 0..h {
                        for k in 0..w {
                            mask[a + k + (b + j) * n] = None;
                        }
                    }
                    let mut min = [origin.x as f32, origin.y as f32, origin.z as f32];
                    min[d] += ((s as i32 + i32::from(positive)) * step) as f32;
                    min[u] += (a as i32 * step) as f32;
                    min[v] += (b as i32 * step) as f32;
                    let mut size = [0.0f32; 3];
                    size[u] = (w as i32 * step) as f32;
                    size[v] = (h as i32 * step) as f32;
                    let quad = Quad {
                        min,
                        size,
                        face: face as u8,
                        rgba: rgba(&look_of(id)),
                    };
                    if quad.is_clear() {
                        mesh.clear.push(quad);
                    } else {
                        mesh.opaque.push(quad);
                    }
                    a += w;
                }
            }
        }
    }
    // Emit non-cubic shapes (stairs, slabs, doors, fences, plants...) at LOD 0.
    if lod == 0 {
        for y in 0..n {
            for z in 0..n {
                for x in 0..n {
                    let here = grid.at(x, y, z);
                    let lh = look_of(here);
                    if lh.invisible {
                        continue;
                    }
                    let shape = shapes
                        .entry(here)
                        .or_insert_with(|| shape_of(&here.name()))
                        .clone();
                    let cell = origin + IVec3::new(x as i32, y as i32, z as i32);
                    let color = rgba(&lh);
                    match shape {
                        Shape::Cube => {}
                        Shape::Boxes(boxes) => {
                            for b16 in boxes {
                                push_box16(&mut mesh, cell, b16, color);
                            }
                        }
                        Shape::Cross => {
                            push_box16(&mut mesh, cell, ([2, 0, 7], [14, 14, 9]), color);
                            push_box16(&mut mesh, cell, ([7, 0, 2], [9, 14, 14]), color);
                        }
                    }
                }
            }
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use cantera_world::{Cuboid, IBox, Pattern};

    fn block(n: &str) -> BlockId {
        BlockId::parse(n).unwrap()
    }

    fn cube(w: &mut World, lo: IVec3, hi: IVec3, b: &str) {
        w.fill(&Cuboid(IBox::new(lo, hi)), &Pattern::Block(block(b)));
    }

    fn area(m: &Mesh) -> i64 {
        m.opaque
            .iter()
            .chain(&m.clear)
            .map(|q| {
                let d = q.axis();
                let (u, v) = ((d + 1) % 3, (d + 2) % 3);
                (q.size[u] * q.size[v]).round() as i64
            })
            .sum()
    }

    #[test]
    fn a_full_section_is_six_quads() {
        let mut w = World::new();
        cube(&mut w, IVec3::ZERO, IVec3::splat(15), "stone");
        let m = mesh_section(&w, IVec3::ZERO, 0);
        assert_eq!(m.opaque.len(), 6);
        assert_eq!(area(&m), 6 * 256);
        assert!(m.clear.is_empty());
    }

    #[test]
    fn hidden_faces_between_neighbours_are_dropped() {
        let mut w = World::new();
        cube(&mut w, IVec3::ZERO, IVec3::new(31, 15, 15), "stone");
        let a = mesh_section(&w, IVec3::ZERO, 0);
        let b = mesh_section(&w, IVec3::X, 0);
        // The +x face of the first and the -x face of the second are inside.
        assert_eq!(a.opaque.len(), 5);
        assert_eq!(b.opaque.len(), 5);
    }

    #[test]
    fn different_blocks_do_not_merge_and_area_is_right() {
        let mut w = World::new();
        cube(&mut w, IVec3::ZERO, IVec3::new(7, 0, 15), "stone");
        cube(&mut w, IVec3::new(8, 0, 0), IVec3::new(15, 0, 15), "dirt");
        let m = mesh_section(&w, IVec3::ZERO, 0);
        let top = m.opaque.iter().filter(|q| q.face == 2).count();
        assert_eq!(top, 2);
        // Top and bottom 2 x 256, four sides 16 wide and 1 tall.
        assert_eq!(area(&m), 2 * 256 + 2 * 16 + 2 * 16);
    }

    #[test]
    fn glass_is_clear_and_does_not_hide_what_is_behind() {
        let mut w = World::new();
        cube(&mut w, IVec3::ZERO, IVec3::new(3, 3, 3), "stone");
        cube(&mut w, IVec3::new(4, 0, 0), IVec3::new(7, 3, 3), "glass");
        let m = mesh_section(&w, IVec3::ZERO, 0);
        // The stone face touching glass is still drawn.
        assert!(m.opaque.iter().any(|q| q.face == 0 && q.min[0] == 4.0));
        assert!(m.clear.iter().all(|q| q.rgba[3] < 255));
        // The glass face against the stone is hidden by it.
        assert!(!m.clear.iter().any(|q| q.face == 1 && q.min[0] == 4.0));
        // Two glass blocks side by side hide each other's faces.
        let mut w2 = World::new();
        cube(&mut w2, IVec3::ZERO, IVec3::new(1, 0, 0), "glass");
        assert_eq!(mesh_section(&w2, IVec3::ZERO, 0).clear.len(), 6);
    }

    #[test]
    fn air_and_missing_sections_mesh_to_nothing() {
        let w = World::new();
        assert_eq!(mesh_section(&w, IVec3::ZERO, 0).quad_count(), 0);
        let mut w = World::new();
        w.set(IVec3::ZERO, block("stone"));
        w.set(IVec3::ZERO, BlockId::AIR);
        assert_eq!(mesh_section(&w, IVec3::ZERO, 0).quad_count(), 0);
    }

    #[test]
    fn faces_on_the_section_border_know_the_neighbour() {
        let mut w = World::new();
        w.set(IVec3::new(15, 5, 5), block("stone"));
        assert_eq!(mesh_section(&w, IVec3::ZERO, 0).opaque.len(), 6);
        w.set(IVec3::new(16, 5, 5), block("stone"));
        assert_eq!(mesh_section(&w, IVec3::ZERO, 0).opaque.len(), 5);
        let mut n = World::new();
        n.set(IVec3::new(-1, 0, 0), block("stone"));
        n.set(IVec3::new(0, 0, 0), block("stone"));
        assert_eq!(mesh_section(&n, IVec3::new(-1, 0, 0), 0).opaque.len(), 5);
    }

    #[test]
    fn lod_keeps_the_silhouette_with_fewer_cells() {
        let mut w = World::new();
        cube(&mut w, IVec3::ZERO, IVec3::splat(15), "stone");
        let m = mesh_section(&w, IVec3::ZERO, 2);
        assert_eq!(m.opaque.len(), 6);
        assert_eq!(area(&m), 6 * 256);
        // A wall two blocks thick survives the downsampling by 2.
        let mut t = World::new();
        cube(&mut t, IVec3::ZERO, IVec3::new(15, 15, 1), "stone");
        assert!(mesh_section(&t, IVec3::ZERO, 1).quad_count() > 0);
        let mut s = World::new();
        for i in 0..8 {
            s.set(IVec3::new(i * 2, i * 2, 0), block("stone"));
        }
        assert!(
            mesh_section(&s, IVec3::ZERO, 0).quad_count()
                > mesh_section(&s, IVec3::ZERO, 3).quad_count()
        );
    }

    #[test]
    fn quad_corners_follow_the_face() {
        let q = Quad {
            min: [1.0, 2.0, 3.0],
            size: [0.0, 4.0, 5.0],
            face: 0,
            rgba: [0; 4],
        };
        let c = q.corners();
        assert_eq!(c[0], [1.0, 2.0, 3.0]);
        assert_eq!(c[2], [1.0, 6.0, 8.0]);
        assert_eq!(q.max(), [1.0, 6.0, 8.0]);
    }
}
