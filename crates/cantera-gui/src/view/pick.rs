//! Which cell (and which of its faces) is under the mouse: clip the ray to
//! the grid's box, then walk it cell by cell (Amanatides & Woo).

use super::mesher::{offset, Voxels, FACE_DIRS};
use glam::{UVec3, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub cell: UVec3,
    /// Face of `cell` the ray came in through (index into `FACE_DIRS`).
    pub face: u8,
}

/// Axis of the largest (or, with `min`, smallest) component; ties go to
/// the lowest axis so results are deterministic.
fn arg(v: Vec3, min: bool) -> usize {
    let mut best = 0;
    for a in 1..3 {
        if (min && v[a] < v[best]) || (!min && v[a] > v[best]) {
            best = a;
        }
    }
    best
}

/// Face on the `axis` side the ray enters from when moving along `dir`.
fn entry_face(axis: usize, dir: f32) -> u8 {
    (axis * 2) as u8 + u8::from(dir > 0.0)
}

pub fn pick(v: &impl Voxels, origin: Vec3, dir: Vec3) -> Option<Hit> {
    let size = v.size();
    let hi = size.as_vec3();
    if !(origin.is_finite() && dir.is_finite()) || dir == Vec3::ZERO {
        return None;
    }
    // Slab test against [0, size].
    let (mut t_enter, mut t_exit, mut enter_axis) = (f32::NEG_INFINITY, f32::INFINITY, None);
    for a in 0..3 {
        if dir[a] == 0.0 {
            if origin[a] < 0.0 || origin[a] > hi[a] {
                return None;
            }
            continue;
        }
        let (t0, t1) = ((0.0 - origin[a]) / dir[a], (hi[a] - origin[a]) / dir[a]);
        let (near, far) = (t0.min(t1), t0.max(t1));
        if near > t_enter {
            t_enter = near;
            enter_axis = Some(a);
        }
        t_exit = t_exit.min(far);
    }
    if t_exit < t_enter.max(0.0) {
        return None;
    }
    let inside = t_enter <= 0.0;
    let (start, mut face) = if inside {
        let a = arg(dir.abs(), false);
        (origin, entry_face(a, dir[a]))
    } else {
        let a = enter_axis?;
        (origin + dir * t_enter, entry_face(a, dir[a]))
    };
    let max_cell = (size - UVec3::ONE).as_vec3();
    let mut cell = start.floor().clamp(Vec3::ZERO, max_cell).as_ivec3();

    let step = dir.signum().as_ivec3();
    let t_delta = (Vec3::ONE / dir.abs()).min(Vec3::splat(f32::MAX));
    let mut t_max = Vec3::ZERO;
    for a in 0..3 {
        t_max[a] = if dir[a] > 0.0 {
            (cell[a] as f32 + 1.0 - start[a]) / dir[a]
        } else if dir[a] < 0.0 {
            (cell[a] as f32 - start[a]) / dir[a]
        } else {
            f32::INFINITY
        };
    }
    let limit = size.as_ivec3();
    loop {
        let c = cell.as_uvec3();
        if v.block(c) != 0 {
            return Some(Hit { cell: c, face });
        }
        let a = arg(t_max, true);
        cell[a] += step[a];
        if cell[a] < 0 || cell[a] >= limit[a] {
            return None;
        }
        face = entry_face(a, dir[a]);
        t_max[a] += t_delta[a];
    }
}

/// The cell next to `cell` across `face`, if inside the grid.
pub fn neighbor(size: UVec3, cell: UVec3, face: u8) -> Option<UVec3> {
    offset(size, cell, FACE_DIRS[face as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sparse {
        size: UVec3,
        solid: Vec<UVec3>,
    }

    impl Voxels for Sparse {
        fn size(&self) -> UVec3 {
            self.size
        }
        fn block(&self, p: UVec3) -> u32 {
            u32::from(self.solid.contains(&p))
        }
    }

    fn grid(solid: &[[u32; 3]]) -> Sparse {
        Sparse {
            size: UVec3::splat(4),
            solid: solid.iter().map(|&c| UVec3::from(c)).collect(),
        }
    }

    fn all_solid() -> Sparse {
        let mut solid = Vec::new();
        for x in 0..4 {
            for y in 0..4 {
                for z in 0..4 {
                    solid.push([x, y, z]);
                }
            }
        }
        grid(&solid)
    }

    #[test]
    fn hits_first_solid_cell() {
        let g = grid(&[[2, 0, 0], [3, 0, 0]]);
        let hit = pick(&g, Vec3::new(-5.0, 0.5, 0.5), Vec3::X);
        assert_eq!(
            hit,
            Some(Hit {
                cell: UVec3::new(2, 0, 0),
                face: 1
            })
        );
    }

    #[test]
    fn misses_return_none() {
        let g = all_solid();
        assert_eq!(pick(&g, Vec3::new(-5.0, 10.0, 0.5), Vec3::X), None);
        assert_eq!(pick(&g, Vec3::new(-5.0, 0.5, 0.5), Vec3::NEG_X), None);
        let empty = grid(&[]);
        assert_eq!(pick(&empty, Vec3::new(-5.0, 0.5, 0.5), Vec3::X), None);
    }

    #[test]
    fn grazing_an_edge_is_deterministic() {
        let g = all_solid();
        let hit = pick(&g, Vec3::new(-1.0, 1.0, 0.5), Vec3::X);
        assert_eq!(
            hit,
            Some(Hit {
                cell: UVec3::new(0, 1, 0),
                face: 1
            })
        );
        // Exactly along the top face of the grid: touches it, no NaN/panic.
        let top = pick(&g, Vec3::new(-1.0, 4.0, 0.5), Vec3::X);
        assert!(top.is_none() || top.unwrap().cell.y == 3);
    }

    #[test]
    fn axis_aligned_dir_with_zero_components() {
        let g = grid(&[[1, 0, 1]]);
        let hit = pick(&g, Vec3::new(1.5, 10.0, 1.5), Vec3::NEG_Y);
        assert_eq!(
            hit,
            Some(Hit {
                cell: UVec3::new(1, 0, 1),
                face: 2
            })
        );
    }

    #[test]
    fn diagonal_ray_enters_through_the_right_face() {
        let g = grid(&[[0, 0, 0]]);
        let dir = Vec3::new(1.0, -1.0, 1.0).normalize();
        let hit = pick(&g, Vec3::new(-0.5, 1.6, -0.5), dir);
        assert_eq!(
            hit,
            Some(Hit {
                cell: UVec3::ZERO,
                face: 2
            })
        );
    }

    #[test]
    fn origin_inside_grid() {
        let g = grid(&[[2, 2, 2], [2, 0, 0]]);
        let inside_solid = pick(&g, Vec3::splat(2.5), Vec3::new(1.0, 0.2, 0.0).normalize());
        assert_eq!(
            inside_solid,
            Some(Hit {
                cell: UVec3::splat(2),
                face: 1
            })
        );
        let inside_air = pick(&g, Vec3::splat(0.5), Vec3::X);
        assert_eq!(
            inside_air,
            Some(Hit {
                cell: UVec3::new(2, 0, 0),
                face: 1
            })
        );
    }

    #[test]
    fn neighbor_out_of_bounds_is_none() {
        let size = UVec3::splat(4);
        assert_eq!(neighbor(size, UVec3::new(3, 0, 0), 0), None);
        assert_eq!(neighbor(size, UVec3::ZERO, 1), None);
        assert_eq!(neighbor(size, UVec3::ONE, 2), Some(UVec3::new(1, 2, 1)));
    }
}
