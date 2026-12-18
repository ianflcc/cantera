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
/// Linear RGB fixed point scale for deterministic face bucket sums.
const COLOR_ONE: f32 = (1 << 8) as f32;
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
    /// Minimum and maximum sample coordinates, quantized to sixteenths.
    /// They are meaningful only when `n` is nonzero.
    pub lo: [u8; 3],
    pub hi: [u8; 3],
    /// Which faces (bit per [`dominant_face`] index) some sample's normal
    /// points to most.
    pub faces: u8,
    /// Sum of source alpha for translucent samples.
    pub alpha_sum: f32,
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

    fn add(&mut self, rgb: Vec3, alpha: f32, p: Vec3, cell: UVec3, normal: Vec3) {
        let pos = p - cell.as_vec3();
        for k in 0..3 {
            let value = (pos[k].clamp(0.0, 1.0) * 16.0).round() as u8;
            if self.n == 0 {
                self.lo[k] = value;
                self.hi[k] = value;
            } else {
                self.lo[k] = self.lo[k].min(value);
                self.hi[k] = self.hi[k].max(value);
            }
        }
        self.sum += rgb;
        self.n += 1;
        self.alpha_sum += alpha;
        for k in 0..3 {
            self.nsum[k] += (normal[k] * NORMAL_ONE).round() as i64;
        }
        self.faces |= 1 << dominant_face(normal);
        let f = p - cell.as_vec3();
        self.sub |=
            1 << (u32::from(f.x >= 0.5) | u32::from(f.y >= 0.5) << 1 | u32::from(f.z >= 0.5) << 2);
    }

    fn absorb(&mut self, o: CellColor) {
        if o.n != 0 {
            for k in 0..3 {
                if self.n == 0 {
                    self.lo[k] = o.lo[k];
                    self.hi[k] = o.hi[k];
                } else {
                    self.lo[k] = self.lo[k].min(o.lo[k]);
                    self.hi[k] = self.hi[k].max(o.hi[k]);
                }
            }
        }
        self.sum += o.sum;
        self.n += o.n;
        self.alpha_sum += o.alpha_sum;
        for k in 0..3 {
            self.nsum[k] += o.nsum[k];
        }
        self.faces |= o.faces;
        self.sub |= o.sub;
    }
}

/// Per-face colors of one cell, kept apart from [`CellColor`] so sampling
/// pays for them only when the palette has distinct face colors.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FaceColors {
    /// Fixed point linear RGB sums per [`dominant_face`] index. Samples are
    /// quantized before summing, making parallel reductions deterministic.
    pub sum: [[u32; 3]; 6],
    pub n: [u32; 6],
}

impl FaceColors {
    /// Mean linear RGB for one face bucket, or `None` when it has no samples.
    pub fn mean(&self, face: usize) -> Option<Vec3> {
        let n = *self.n.get(face)?;
        if n == 0 {
            return None;
        }
        let s = self.sum[face];
        Some(Vec3::new(s[0] as f32, s[1] as f32, s[2] as f32) / (n as f32 * COLOR_ONE))
    }

    fn add(&mut self, rgb: Vec3, normal: Vec3) {
        let face = dominant_face(normal);
        for k in 0..3 {
            self.sum[face][k] += (rgb[k].clamp(0.0, 1.0) * COLOR_ONE).round() as u32;
        }
        self.n[face] += 1;
    }

    fn absorb(&mut self, o: FaceColors) {
        for face in 0..6 {
            for k in 0..3 {
                self.sum[face][k] += o.sum[face][k];
            }
            self.n[face] += o.n[face];
        }
    }
}

fn dominant_face(normal: Vec3) -> usize {
    let a = normal.abs();
    if a.y >= a.x && a.y >= a.z {
        if normal.y < 0.0 {
            0
        } else {
            1
        }
    } else if a.z >= a.x {
        if normal.z < 0.0 {
            2
        } else {
            3
        }
    } else if normal.x < 0.0 {
        4
    } else {
        5
    }
}

/// Whether each face (Down, Up, North, South, West, East) has no occupied
/// neighbour in the surface map.
pub fn exposed(cell: UVec3, surface: &SurfaceMap) -> [bool; 6] {
    let p = cell.as_ivec3();
    [
        glam::IVec3::NEG_Y,
        glam::IVec3::Y,
        glam::IVec3::NEG_Z,
        glam::IVec3::Z,
        glam::IVec3::NEG_X,
        glam::IVec3::X,
    ]
    .map(|d| {
        let n = p + d;
        !n.cmpge(glam::IVec3::ZERO).all() || !surface.contains_key(&n.as_uvec3())
    })
}

/// What sampling a model leaves: the opaque surface, and the cells only
/// partly transparent samples reached (glass panes, windows).
#[derive(Debug, Clone, Default)]
pub struct Sampling {
    pub surface: SurfaceMap,
    pub glass: SurfaceMap,
    /// Per-face colors of the surface cells; empty unless asked for.
    pub faces: FaceMap,
}

pub type SurfaceMap = HashMap<UVec3, CellColor>;
pub type FaceMap = HashMap<UVec3, FaceColors>;

const DEFAULT_MATERIAL: Material = Material {
    base_color: [0.5, 0.5, 0.5, 1.0],
    texture: None,
};

fn merge_maps<T: Default>(
    mut a: HashMap<UVec3, T>,
    mut b: HashMap<UVec3, T>,
    absorb: fn(&mut T, T),
) -> HashMap<UVec3, T> {
    if a.len() < b.len() {
        std::mem::swap(&mut a, &mut b);
    }
    for (cell, c) in b {
        absorb(a.entry(cell).or_default(), c);
    }
    a
}

fn merge(a: Sampling, b: Sampling) -> Sampling {
    Sampling {
        surface: merge_maps(a.surface, b.surface, CellColor::absorb),
        glass: merge_maps(a.glass, b.glass, CellColor::absorb),
        faces: merge_maps(a.faces, b.faces, FaceColors::absorb),
    }
}

fn sample_triangle(mesh: &Mesh, t: usize, dims: UVec3, faces: bool, out: &mut Sampling) {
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
    if !longest.is_finite() {
        return;
    }
    let max_n = dims.max_element().saturating_mul(4).max(1024);
    let n = ((longest / STEP).ceil() as u32).clamp(1, max_n);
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
                    out.glass
                        .entry(cell)
                        .or_default()
                        .add(rgb, rgba[3], p, cell, normal);
                }
                continue;
            }
            out.surface
                .entry(cell)
                .or_default()
                .add(rgb, rgba[3], p, cell, normal);
            if faces {
                out.faces.entry(cell).or_default().add(rgb, normal);
            }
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
    sample_with_faces(mesh, dims, false, report)
}

/// [`sample_with_glass`] that also fills [`Sampling::faces`] when `faces`.
pub fn sample_with_faces(
    mesh: &Mesh,
    dims: UVec3,
    faces: bool,
    report: &dyn Report,
) -> Result<Sampling> {
    (0..mesh.triangles.len())
        .into_par_iter()
        .try_fold(Sampling::default, |mut map, t| {
            if t % CANCEL_EVERY == 0 && report.is_cancelled() {
                return Err(CanteraError::Cancelled);
            }
            sample_triangle(mesh, t, dims, faces, &mut map);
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

    fn sample_faces(mesh: &Mesh, dims: UVec3) -> Sampling {
        sample_with_faces(mesh, dims, true, &NoReport).unwrap()
    }

    #[test]
    fn cube_mesh_fills_six_buckets() {
        let mut mesh = unit_cube_mesh(false);
        let dims = normalize(&mut mesh, Up::Y, SizeSpec::Size(4)).unwrap();
        let s = sample_faces(&mesh, dims);
        let buckets: [u32; 6] =
            std::array::from_fn(|face| s.faces.values().map(|cell| cell.n[face]).sum());
        assert!(buckets.iter().all(|&n| n > 0), "{buckets:?}");
        assert!(s.faces.values().all(|cell| {
            cell.sum
                .iter()
                .zip(cell.n)
                .all(|(sum, n)| n != 0 || *sum == [0; 3])
        }));
        let mask = s.surface.values().fold(0u8, |m, c| m | c.faces);
        assert_eq!(mask, 0b11_1111);
    }

    #[test]
    fn faces_only_sampled_on_request() {
        let mut mesh = unit_cube_mesh(false);
        let dims = normalize(&mut mesh, Up::Y, SizeSpec::Size(6)).unwrap();
        let plain = sample_with_glass(&mesh, dims, &NoReport).unwrap();
        let with = sample_faces(&mesh, dims);
        assert!(plain.faces.is_empty());
        assert_eq!(plain.surface, with.surface);
        assert_eq!(
            with.faces.keys().collect::<HashSet<_>>(),
            with.surface.keys().collect::<HashSet<_>>()
        );
        for (cell, colors) in &with.faces {
            let mask = (0..6).fold(0u8, |m, f| m | (u8::from(colors.n[f] > 0) << f));
            assert_eq!(mask, with.surface[cell].faces, "{cell}");
        }
    }

    #[test]
    fn plane_fills_one_bucket() {
        let mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X * 3.0, Vec3::new(0.0, 0.0, 3.0)],
            uvs: None,
            colors: None,
            triangles: vec![[0, 1, 2]],
            tri_material: vec![0],
            materials: vec![Material {
                base_color: [1.0; 4],
                texture: None,
            }],
        };
        let s = sample_faces(&mesh, UVec3::splat(4));
        assert!(s
            .faces
            .values()
            .any(|c| c.n.iter().filter(|&&n| n > 0).count() == 1));
        assert!(s.surface.values().all(|c| c.faces.count_ones() == 1));
    }

    #[test]
    fn exposed_faces_of_corner_cell() {
        let at = UVec3::new(2, 2, 2);
        let mut surface = SurfaceMap::new();
        surface.insert(at, CellColor::default());
        surface.insert(at + UVec3::X, CellColor::default());
        let faces = exposed(at, &surface);
        assert_eq!(faces, [true, true, true, true, true, false]);
    }

    #[test]
    fn memory_growth_bounded() {
        // Every surface cell moves through the hash maps several times, so
        // the per-face colors live apart in `FaceColors`.
        assert!(std::mem::size_of::<CellColor>() <= 56);
    }

    #[test]
    fn sampled_box_extents_survive_reduction() {
        let mut a = CellColor::default();
        let mut b = CellColor::default();
        a.add(
            Vec3::ONE,
            1.0,
            Vec3::new(0.75, 0.375, 0.125),
            UVec3::ZERO,
            Vec3::Y,
        );
        b.add(
            Vec3::ONE,
            1.0,
            Vec3::new(0.125, 0.125, 0.875),
            UVec3::ZERO,
            Vec3::Y,
        );
        a.absorb(b);
        assert_eq!((a.lo, a.hi), ([2, 2, 2], [12, 6, 14]));
    }

    #[test]
    fn large_cell_keeps_normal_and_face_mean() {
        let mut cell = CellColor::default();
        let mut faces = FaceColors::default();
        let rgb = Vec3::new(0.25, 0.5, 0.75);
        for _ in 0..100_000 {
            cell.add(rgb, 1.0, Vec3::ZERO, UVec3::ZERO, Vec3::Y);
            faces.add(rgb, Vec3::Y);
        }
        assert!(cell.normal().abs_diff_eq(Vec3::Y, 1e-6));
        assert!(faces
            .mean(1)
            .unwrap()
            .abs_diff_eq(Vec3::new(0.25, 0.5, 0.75), 1e-6));
    }

    proptest::proptest! {
        #[test]
        fn bucket_sums_order_independent(samples in proptest::collection::vec(
            (proptest::array::uniform3(0.0f32..=1.0), proptest::array::uniform3(-1.0f32..=1.0)), 1..100
        )) {
            let mut forward = FaceColors::default();
            let mut reverse = FaceColors::default();
            for (rgb, normal) in &samples {
                forward.add(Vec3::from_array(*rgb), Vec3::from_array(*normal).normalize_or_zero());
            }
            for (rgb, normal) in samples.iter().rev() {
                reverse.add(Vec3::from_array(*rgb), Vec3::from_array(*normal).normalize_or_zero());
            }
            proptest::prop_assert_eq!(forward, reverse);
        }
    }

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
