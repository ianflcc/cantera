use crate::sample::SurfaceMap;
use glam::UVec3;
use std::collections::VecDeque;

/// Dense bit set over the padded bounding box.
struct Bits(Vec<u64>);

impl Bits {
    fn new(len: usize) -> Self {
        Bits(vec![0; len.div_ceil(64)])
    }
    fn get(&self, i: usize) -> bool {
        self.0[i >> 6] >> (i & 63) & 1 == 1
    }
    fn set(&mut self, i: usize) {
        self.0[i >> 6] |= 1 << (i & 63);
    }
}

/// Cells enclosed by the surface: everything the outside cannot reach by
/// 6-neighbour flood fill. Empty when the surface leaks (or encloses nothing).
pub fn interior_cells(dims: UVec3, surface: &SurfaceMap) -> Vec<UVec3> {
    // One cell of margin on every side so the fill can walk around the model.
    let (w, h, l) = (
        dims.x as usize + 2,
        dims.y as usize + 2,
        dims.z as usize + 2,
    );
    let index = |x: usize, y: usize, z: usize| x + z * w + y * w * l;
    // Surface cells start out "visited" so the fill treats them as walls;
    // whatever is still unvisited afterwards is interior.
    let mut visited = Bits::new(w * h * l);
    for c in surface.keys() {
        visited.set(index(c.x as usize + 1, c.y as usize + 1, c.z as usize + 1));
    }

    let mut queue = VecDeque::from([(0usize, 0usize, 0usize)]);
    visited.set(index(0, 0, 0));
    while let Some((x, y, z)) = queue.pop_front() {
        let neighbours = [
            (x.wrapping_sub(1), y, z),
            (x + 1, y, z),
            (x, y.wrapping_sub(1), z),
            (x, y + 1, z),
            (x, y, z.wrapping_sub(1)),
            (x, y, z + 1),
        ];
        for (nx, ny, nz) in neighbours {
            if nx < w && ny < h && nz < l {
                let i = index(nx, ny, nz);
                if !visited.get(i) {
                    visited.set(i);
                    queue.push_back((nx, ny, nz));
                }
            }
        }
    }

    let mut inside = Vec::new();
    for y in 1..h - 1 {
        for z in 1..l - 1 {
            for x in 1..w - 1 {
                if !visited.get(index(x, y, z)) {
                    inside.push(UVec3::new(x as u32 - 1, y as u32 - 1, z as u32 - 1));
                }
            }
        }
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::unit_cube_mesh;
    use crate::sample::sample_surface;
    use crate::transform::{normalize, SizeSpec, Up};

    fn cube_surface(remove_face: bool) -> (UVec3, SurfaceMap) {
        let mut mesh = unit_cube_mesh(remove_face);
        let dims = normalize(&mut mesh, Up::Y, SizeSpec::Size(10)).unwrap();
        (dims, sample_surface(&mesh, dims))
    }

    #[test]
    fn closed_cube_has_512_interior() {
        let (dims, surface) = cube_surface(false);
        assert_eq!(interior_cells(dims, &surface).len(), 8 * 8 * 8);
    }

    #[test]
    fn open_cube_leaks() {
        let (dims, surface) = cube_surface(true);
        assert!(interior_cells(dims, &surface).is_empty());
    }

    #[test]
    fn interior_excludes_surface() {
        let (dims, surface) = cube_surface(false);
        let inner = interior_cells(dims, &surface);
        assert!(inner.iter().all(|c| !surface.contains_key(c)));
        assert!(inner.iter().all(|c| c.cmplt(dims).all()));
        assert!(inner.contains(&UVec3::new(5, 5, 5)));
        assert!(!inner.contains(&UVec3::new(0, 5, 5)));
    }

    #[test]
    fn flat_surface_has_no_interior() {
        let dims = UVec3::new(4, 1, 4);
        let surface: SurfaceMap = (0..4)
            .flat_map(|x| (0..4).map(move |z| UVec3::new(x, 0, z)))
            .map(|c| {
                (
                    c,
                    crate::sample::CellColor {
                        sum: glam::Vec3::ONE,
                        n: 1,
                        ..Default::default()
                    },
                )
            })
            .collect();
        assert!(interior_cells(dims, &surface).is_empty());
    }
}
