use crate::error::{CanteraError, Result};
use crate::mesh::{Material, Mesh};
use crate::report::{NoReport, Report};
use glam::{UVec3, Vec2, Vec3};
use rayon::prelude::*;
use std::collections::HashMap;

/// Maximum distance between neighbouring sample points, in blocks.
const STEP: f32 = 0.5;
/// Triangles below this area are treated as degenerate and skipped.
const MIN_AREA: f32 = 1e-12;
const ALPHA_CUTOFF: f32 = 0.5;
/// Samples at least this opaque but below the cutoff are glass, not holes.
const GLASS_MIN_ALPHA: f32 = 0.1;
/// Fixed-point scale of the summed normals, so sums do not depend on the
/// order threads add them in.
const NORMAL_ONE: f32 = (1 << 20) as f32;
/// Triangles between cancellation polls.
const CANCEL_EVERY: usize = 4096;

/// Running sum of linear RGB samples that landed in one cell.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CellColor {
    pub sum: Vec3,
    pub n: u32,
    /// Sum of the surface normals of the samples, in units of `2^-20`
    /// (integers, so the sum is the same in any order).
    pub nsum: [i64; 3],
    /// Which of the 8 half-cells (bit `x | y << 1 | z << 2`) hold a sample.
    pub sub: u8,
}

impl CellColor {
    pub fn mean(&self) -> Vec3 {
        self.sum / self.n.max(1) as f32
    }

    /// The mean surface normal (unit length), or zero when the samples
    /// cancel out or carry none.
    pub fn normal(&self) -> Vec3 {
        let v = Vec3::new(
            self.nsum[0] as f32,
            self.nsum[1] as f32,
            self.nsum[2] as f32,
        );
        v.normalize_or_zero()
    }

    /// How much the samples' normals agree: 1 for one flat triangle, about
    /// 0.7 where two faces at a right angle meet in the cell.
    pub fn coherence(&self) -> f32 {
        let v = Vec3::new(
            self.nsum[0] as f32,
            self.nsum[1] as f32,
            self.nsum[2] as f32,
        );
        v.length() / (self.n.max(1) as f32 * NORMAL_ONE)
    }

    /// The fraction of the cell's 8 half-cells the surface passes through.
    pub fn fill(&self) -> f32 {
        self.sub.count_ones() as f32 / 8.0
    }

    fn add(&mut self, rgb: Vec3, p: Vec3, cell: UVec3, normal: Vec3) {
        self.sum += rgb;
        self.n += 1;
        for k in 0..3 {
            self.nsum[k] += (normal[k] * NORMAL_ONE).round() as i64;
        }
        let f = p - cell.as_vec3();
        self.sub |=
            1 << (u32::from(f.x >= 0.5) | u32::from(f.y >= 0.5) << 1 | u32::from(f.z >= 0.5) << 2);
    }

    fn absorb(&mut self, o: CellColor) {
        self.sum += o.sum;
        self.n += o.n;
        for k in 0..3 {
            self.nsum[k] += o.nsum[k];
        }
        self.sub |= o.sub;
    }
}

/// What sampling a model leaves: the opaque surface, and the cells only
/// partly transparent samples reached (glass panes, windows).
#[derive(Debug, Clone, Default)]
pub struct Sampling {
    pub surface: SurfaceMap,
    pub glass: SurfaceMap,
}

pub type SurfaceMap = HashMap<UVec3, CellColor>;

const DEFAULT_MATERIAL: Material = Material {
    base_color: [0.5, 0.5, 0.5, 1.0],
    texture: None,
};

fn merge_maps(mut a: SurfaceMap, mut b: SurfaceMap) -> SurfaceMap {
    if a.len() < b.len() {
        std::mem::swap(&mut a, &mut b);
    }
    for (cell, c) in b {
        a.entry(cell).or_default().absorb(c);
    }
    a
}

fn merge(a: Sampling, b: Sampling) -> Sampling {
    Sampling {
        surface: merge_maps(a.surface, b.surface),
        glass: merge_maps(a.glass, b.glass),
    }
}

fn sample_triangle(mesh: &Mesh, t: usize, dims: UVec3, out: &mut Sampling) {
    let tri = mesh.triangles[t];
    let idx = tri.map(|i| i as usize);
    let (Some(&a), Some(&b), Some(&c)) = (
        mesh.positions.get(idx[0]),
        mesh.positions.get(idx[1]),
        mesh.positions.get(idx[2]),
    ) else {
        return;
    };
    if !(a.is_finite() && b.is_finite() && c.is_finite()) {
        return;
    }
    let normal = (b - a).cross(c - a);
    if normal.length() * 0.5 < MIN_AREA {
        return;
    }
    let normal = normal.normalize();
    let material = mesh
        .tri_material
        .get(t)
        .and_then(|&m| mesh.materials.get(m as usize))
        .unwrap_or(&DEFAULT_MATERIAL);
    let uvs = mesh
        .uvs
        .as_ref()
        .and_then(|u| Some([*u.get(idx[0])?, *u.get(idx[1])?, *u.get(idx[2])?]));
    let colors = mesh
        .colors
        .as_ref()
        .and_then(|v| Some([*v.get(idx[0])?, *v.get(idx[1])?, *v.get(idx[2])?]));

    let longest = (b - a).length().max((c - b).length()).max((a - c).length());
    let n = ((longest / STEP).ceil() as u32).max(1);
    let max_cell = (dims.max(UVec3::ONE) - UVec3::ONE).as_vec3();
    for i in 0..=n {
        for j in 0..=(n - i) {
            let (wb, wc) = (i as f32 / n as f32, j as f32 / n as f32);
            let wa = 1.0 - wb - wc;
            let p = a + (b - a) * wb + (c - a) * wc;

            let mut rgba = material.base_color;
            if let (Some(uv), Some(tex)) = (uvs, material.texture.as_ref()) {
                let uv: Vec2 = uv[0] * wa + uv[1] * wb + uv[2] * wc;
                let tc = tex.sample_bilinear(uv);
                rgba = std::array::from_fn(|k| rgba[k] * tc[k]);
            }
            if let Some(vc) = colors {
                rgba = std::array::from_fn(|k| {
                    rgba[k] * (vc[0][k] * wa + vc[1][k] * wb + vc[2][k] * wc)
                });
            }
            let cell = p.floor().clamp(Vec3::ZERO, max_cell).as_uvec3();
            let rgb = Vec3::new(rgba[0], rgba[1], rgba[2]);
            if rgba[3] < ALPHA_CUTOFF {
                if rgba[3] >= GLASS_MIN_ALPHA {
                    out.glass.entry(cell).or_default().add(rgb, p, cell, normal);
                }
                continue;
            }
            out.surface
                .entry(cell)
                .or_default()
                .add(rgb, p, cell, normal);
        }
    }
}

/// Densely samples every triangle (spacing <= 0.5 block) and averages the
/// linear color of the points falling in each cell. Degenerate and
/// non-finite triangles are skipped; points with alpha < 0.5 are dropped.
pub fn sample_surface(mesh: &Mesh, dims: UVec3) -> SurfaceMap {
    sample_surface_with(mesh, dims, &NoReport).expect("NoReport never cancels")
}

/// [`sample_surface`] that stops with `Cancelled` when `report` asks to.
pub fn sample_surface_with(mesh: &Mesh, dims: UVec3, report: &dyn Report) -> Result<SurfaceMap> {
    Ok(sample_with_glass(mesh, dims, report)?.surface)
}

/// [`sample_surface_with`] that also keeps the translucent cells (alpha from
/// 0.1 to 0.5, which the surface drops).
pub fn sample_with_glass(mesh: &Mesh, dims: UVec3, report: &dyn Report) -> Result<Sampling> {
    (0..mesh.triangles.len())
        .into_par_iter()
        .try_fold(Sampling::default, |mut map, t| {
            if t % CANCEL_EVERY == 0 && report.is_cancelled() {
                return Err(CanteraError::Cancelled);
            }
            sample_triangle(mesh, t, dims, &mut map);
            Ok(map)
        })
        .try_reduce(Sampling::default, |a, b| Ok(merge(a, b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{unit_cube_mesh, Material, Texture};
    use crate::report::{Stage, Warning};
    use crate::transform::{normalize, SizeSpec, Up};
    use glam::Vec2;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Asks to cancel on every poll, counting the polls.
    struct CancelNow(AtomicUsize);

    impl Report for CancelNow {
        fn progress(&self, _: Stage, _: u64, _: u64) {}
        fn warn(&self, _: Warning) {}
        fn is_cancelled(&self) -> bool {
            self.0.fetch_add(1, Ordering::Relaxed);
            true
        }
    }

    #[test]
    fn sampling_stops_when_cancelled() {
        let mut mesh = unit_cube_mesh(false);
        let dims = normalize(&mut mesh, Up::Y, SizeSpec::Size(200)).unwrap();
        let r = CancelNow(AtomicUsize::new(0));
        assert!(matches!(
            sample_surface_with(&mesh, dims, &r),
            Err(CanteraError::Cancelled)
        ));
        assert!(r.0.load(Ordering::Relaxed) >= 1);
    }

    #[test]
    fn not_cancelled_sampling_matches_old_function() {
        let mut mesh = unit_cube_mesh(false);
        let dims = normalize(&mut mesh, Up::Y, SizeSpec::Size(12)).unwrap();
        assert_eq!(
            sample_surface_with(&mesh, dims, &NoReport).unwrap(),
            sample_surface(&mesh, dims)
        );
    }

    fn triangle_mesh(a: Vec3, b: Vec3, c: Vec3, material: Material) -> Mesh {
        Mesh {
            positions: vec![a, b, c],
            uvs: None,
            colors: None,
            triangles: vec![[0, 1, 2]],
            tri_material: vec![0],
            materials: vec![material],
        }
    }

    fn gray() -> Material {
        Material {
            base_color: [0.5, 0.5, 0.5, 1.0],
            texture: None,
        }
    }

    #[test]
    fn cube_shell_has_no_holes() {
        let mut mesh = unit_cube_mesh(false);
        let dims = normalize(&mut mesh, Up::Y, SizeSpec::Size(10)).unwrap();
        assert_eq!(dims, UVec3::splat(10));
        let map = sample_surface(&mesh, dims);
        assert_eq!(map.len(), 10 * 10 * 10 - 8 * 8 * 8);
        for c in map.keys() {
            assert!(c.max_element() < 10, "{c}");
            assert!([c.x, c.y, c.z].iter().any(|&v| v == 0 || v == 9), "{c}");
        }
    }

    #[test]
    fn alpha_cutout_discarded() {
        let mut mesh = triangle_mesh(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(3.0, 0.0, 0.0),
            Vec3::new(0.0, 3.0, 0.0),
            Material {
                base_color: [1.0; 4],
                texture: Some(Texture {
                    width: 1,
                    height: 1,
                    rgba: vec![[255, 0, 0, 0]],
                }),
            },
        );
        mesh.uvs = Some(vec![Vec2::ZERO; 3]);
        assert!(sample_surface(&mesh, UVec3::new(4, 4, 1)).is_empty());
    }

    #[test]
    fn huge_triangle_no_gaps() {
        let mesh = triangle_mesh(
            Vec3::ZERO,
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 100.0),
            gray(),
        );
        let map = sample_surface(&mesh, UVec3::new(100, 1, 100));
        for x in 0..100u32 {
            for z in 0..100u32 {
                if x + z <= 98 {
                    assert!(map.contains_key(&UVec3::new(x, 0, z)), "gap at ({x},0,{z})");
                }
            }
        }
    }

    #[test]
    fn degenerate_triangles_skipped() {
        let mut mesh = triangle_mesh(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(3.0, 0.0, 0.0),
            Vec3::new(0.0, 3.0, 0.0),
            gray(),
        );
        let reference = sample_surface(&mesh, UVec3::new(4, 4, 1));
        let base = mesh.positions.len() as u32;
        mesh.positions.extend([
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(2.0, 2.0, 0.0),
            Vec3::new(3.0, 3.0, 0.0), // collinear: zero area
            Vec3::new(f32::NAN, 0.0, 0.0),
            Vec3::new(f32::INFINITY, 0.0, 0.0),
        ]);
        mesh.triangles.push([base, base + 1, base + 2]);
        mesh.triangles.push([0, 1, base + 3]);
        mesh.triangles.push([0, 1, base + 4]);
        mesh.tri_material.extend([0, 0, 0]);
        let map = sample_surface(&mesh, UVec3::new(4, 4, 1));
        assert!(!map.is_empty());
        assert_eq!(
            map.keys().collect::<HashSet<_>>(),
            reference.keys().collect::<HashSet<_>>()
        );
    }

    #[test]
    fn uniform_red_material_mean_is_red() {
        let mesh = triangle_mesh(
            Vec3::ZERO,
            Vec3::new(3.0, 0.0, 0.0),
            Vec3::new(0.0, 3.0, 0.0),
            Material {
                base_color: [1.0, 0.0, 0.0, 1.0],
                texture: None,
            },
        );
        let map = sample_surface(&mesh, UVec3::new(4, 4, 1));
        assert!(!map.is_empty());
        for cell in map.values() {
            assert!((cell.mean() - Vec3::X).abs().max_element() < 1e-5);
        }
    }

    #[test]
    fn vertex_colors_stay_inside_their_hull() {
        let mut mesh = triangle_mesh(
            Vec3::ZERO,
            Vec3::new(8.0, 0.0, 0.0),
            Vec3::new(0.0, 8.0, 0.0),
            Material {
                base_color: [1.0; 4],
                texture: None,
            },
        );
        mesh.colors = Some(vec![
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
        ]);
        let map = sample_surface(&mesh, UVec3::new(8, 8, 1));
        // Cell at the origin corner is dominated by the red vertex.
        let near_red = map[&UVec3::new(0, 0, 0)].mean();
        assert!(
            near_red.x > 0.6 && near_red.y < 0.3 && near_red.z < 0.3,
            "{near_red}"
        );
        // Barycentric weights sum to 1, so channels do too.
        for cell in map.values() {
            let m = cell.mean();
            assert!((m.x + m.y + m.z - 1.0).abs() < 1e-4, "{m}");
        }
    }

    #[test]
    fn texture_is_sampled_with_uvs() {
        let mut mesh = triangle_mesh(
            Vec3::ZERO,
            Vec3::new(4.0, 0.0, 0.0),
            Vec3::new(0.0, 4.0, 0.0),
            Material {
                base_color: [1.0; 4],
                texture: Some(Texture {
                    width: 1,
                    height: 1,
                    rgba: vec![[0, 255, 0, 255]],
                }),
            },
        );
        mesh.uvs = Some(vec![Vec2::new(0.5, 0.5); 3]);
        let map = sample_surface(&mesh, UVec3::new(4, 4, 1));
        for cell in map.values() {
            assert!((cell.mean() - Vec3::Y).abs().max_element() < 1e-5);
        }
    }
}
