//! Landscapes without loops over blocks: heightmaps to terrain, dense arrays
//! in and out, column queries, brushes and scattering. Heightmaps and
//! per-column block maps are row-major over `(x, z)`: cell `(i, j)` is the
//! column at `(x0 + i, z0 + j)`, stored at `i * nz + j`.

use crate::block::{intern_unchecked, BlockId};
use crate::geom::{local, IBox};
use crate::ops::line_points;
use crate::pattern::Pattern;
use crate::section::Section;
use crate::shape::{Coverage, Shape};
use crate::world::{SectionKind, World};
use glam::{IVec2, IVec3};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

/// A column with no block to report.
pub const NO_HEIGHT: i32 = i32::MIN;

/// What a terrain layer is made of.
#[derive(Clone, Debug)]
pub enum Layer {
    /// The same pattern in every column.
    Same(Pattern),
    /// One block per column (a biome map), laid out like the heightmap.
    PerColumn(Vec<BlockId>),
}

impl Layer {
    fn at(&self, column: usize, p: IVec3) -> BlockId {
        match self {
            Layer::Same(pat) => pat.at(p),
            Layer::PerColumn(blocks) => blocks[column],
        }
    }
}

/// The ids that count as empty when looking for a surface: every kind of
/// air plus the blocks the caller wants to see through (leaves, water...).
pub fn skip_set(ignore: &[BlockId]) -> FxHashSet<BlockId> {
    let mut set: FxHashSet<BlockId> = ignore.iter().copied().collect();
    set.insert(BlockId::AIR);
    set.insert(intern_unchecked("minecraft:cave_air"));
    set.insert(intern_unchecked("minecraft:void_air"));
    set
}

/// A rectangle of columns: `nx` × `nz` starting at `(x0, z0)`.
#[derive(Clone, Copy, Debug)]
pub struct Columns {
    pub x0: i32,
    pub z0: i32,
    pub nx: usize,
    pub nz: usize,
}

impl Columns {
    pub fn len(&self) -> usize {
        self.nx * self.nz
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn pos(&self, k: usize) -> (i32, i32) {
        (
            self.x0 + (k / self.nz) as i32,
            self.z0 + (k % self.nz) as i32,
        )
    }

    pub(crate) fn index(&self, x: i32, z: i32) -> Option<usize> {
        let (i, j) = (x.checked_sub(self.x0)?, z.checked_sub(self.z0)?);
        (i >= 0 && j >= 0 && (i as usize) < self.nx && (j as usize) < self.nz)
            .then(|| i as usize * self.nz + j as usize)
    }
}

impl World {
    /// Turns a heightmap into ground: the block at the height is `top`, the
    /// `depth` blocks under it are `fill` and everything below, down to
    /// `bottom`, is `deep`. Only cells from `bottom` up to each column's
    /// height are written; what is above stays as it was.
    #[allow(clippy::too_many_arguments)]
    pub fn terrain(
        &mut self,
        cols: Columns,
        heights: &[i32],
        bottom: i32,
        top: &Layer,
        fill: &Layer,
        depth: i32,
        deep: &Layer,
    ) {
        assert_eq!(heights.len(), cols.len());
        let Some(&max_h) = heights.iter().max() else {
            return;
        };
        if max_h < bottom {
            return;
        }
        let region = IBox::new(
            IVec3::new(cols.x0, bottom, cols.z0),
            IVec3::new(
                cols.x0 + cols.nx as i32 - 1,
                max_h,
                cols.z0 + cols.nz as i32 - 1,
            ),
        );
        let depth = depth.max(0);
        self.update_sections(region.sections(), |key, section| {
            let sb = IBox::of_section(key);
            let Some(area) = sb.intersect(&region) else {
                return;
            };
            // A section entirely inside the grid and under every column's
            // fill is one block of `deep`: no cell is visited.
            if let Layer::Same(Pattern::Block(b)) = deep {
                if area.min.x == sb.min.x
                    && area.max.x == sb.max.x
                    && area.min.z == sb.min.z
                    && area.max.z == sb.max.z
                    && sb.min.y >= bottom
                {
                    let mut min_h = i32::MAX;
                    for x in sb.min.x..=sb.max.x {
                        for z in sb.min.z..=sb.max.z {
                            min_h = min_h.min(heights[cols.index(x, z).unwrap()]);
                        }
                    }
                    if sb.max.y < min_h.saturating_sub(depth) {
                        *section = Section::Uniform(*b);
                        return;
                    }
                }
            }
            for x in area.min.x..=area.max.x {
                for z in area.min.z..=area.max.z {
                    let c = cols.index(x, z).unwrap();
                    let h = heights[c];
                    for y in area.min.y..=area.max.y.min(h) {
                        let p = IVec3::new(x, y, z);
                        let layer = if y == h {
                            top
                        } else if y >= h.saturating_sub(depth) {
                            fill
                        } else {
                            deep
                        };
                        section.set(local(p), layer.at(c, p));
                    }
                }
            }
        });
    }

    /// Sets every air cell of `shape` to `pat`; other blocks stay.
    pub fn fill_air(&mut self, shape: &dyn Shape, pat: &Pattern) {
        let air = skip_set(&[]);
        let bounds = shape.bounds();
        self.update_sections(bounds.sections(), |key, section| {
            let sb = IBox::of_section(key);
            let coverage = shape.coverage(&sb);
            if coverage == Coverage::None {
                return;
            }
            if let (Section::Uniform(u), Pattern::Block(b), Coverage::Full) =
                (&*section, pat, coverage)
            {
                if air.contains(u) {
                    *section = Section::Uniform(*b);
                    return;
                }
            }
            let Some(r) = sb.intersect(&bounds) else {
                return;
            };
            for y in r.min.y..=r.max.y {
                for z in r.min.z..=r.max.z {
                    for x in r.min.x..=r.max.x {
                        let p = IVec3::new(x, y, z);
                        let i = local(p);
                        if air.contains(&section.get(i)) && shape.contains(p) {
                            section.set(i, pat.at(p));
                        }
                    }
                }
            }
        });
    }

    /// The ids of `region` as a dense array, `[x][y][z]` row-major (`z`
    /// fastest), 0 for air. Parallel over slabs of one section's width.
    pub fn to_array(&self, region: IBox) -> Vec<u32> {
        let size = region.size();
        let (nx, ny, nz) = (size.x as usize, size.y as usize, size.z as usize);
        let mut out = vec![0u32; nx * ny * nz];
        if out.is_empty() {
            return out;
        }
        // Slabs of x that share one section column, so each section is
        // decoded once per slab.
        let mut slabs: Vec<(i32, i32, &mut [u32])> = Vec::new();
        let mut rest = &mut out[..];
        let mut x = region.min.x;
        loop {
            let end = ((x >> 4) * 16 + 15).min(region.max.x);
            let (slab, tail) = rest.split_at_mut((end - x + 1) as usize * ny * nz);
            slabs.push((x, end, slab));
            rest = tail;
            let Some(next) = end.checked_add(1) else {
                break;
            };
            if next > region.max.x {
                break;
            }
            x = next;
        }
        slabs.par_iter_mut().for_each(|(x_lo, x_hi, slab)| {
            let mut cells = [BlockId::AIR; 4096];
            let keys = IBox::new(
                IVec3::new(*x_lo, region.min.y, region.min.z),
                IVec3::new(*x_hi, region.max.y, region.max.z),
            );
            for key in keys.sections() {
                let kind = self.read_section(key, &mut cells);
                if kind == SectionKind::Missing {
                    continue;
                }
                let Some(r) = IBox::of_section(key).intersect(&keys) else {
                    continue;
                };
                for x in r.min.x..=r.max.x {
                    for y in r.min.y..=r.max.y {
                        for z in r.min.z..=r.max.z {
                            let id = match kind {
                                SectionKind::Uniform(b) => b,
                                _ => cells[local(IVec3::new(x, y, z))],
                            };
                            let at = ((x - *x_lo) as usize * ny + (y - region.min.y) as usize) * nz
                                + (z - region.min.z) as usize;
                            slab[at] = id.index();
                        }
                    }
                }
            }
        });
        out
    }

    /// Writes a dense `[x][y][z]` array of ids with its corner at `origin`.
    /// With `skip_air`, cells holding 0 (air) leave the world as it is.
    /// Every id must already be a known block (see [`BlockId::from_index`]).
    pub fn from_array(&mut self, ids: &[BlockId], dims: IVec3, origin: IVec3, skip_air: bool) {
        assert_eq!(
            ids.len(),
            (dims.x as usize) * (dims.y as usize) * (dims.z as usize)
        );
        if ids.is_empty() {
            return;
        }
        let region = IBox::new(origin, origin + dims - IVec3::ONE);
        let (ny, nz) = (dims.y as usize, dims.z as usize);
        self.update_sections(region.sections(), |key, section| {
            let Some(r) = IBox::of_section(key).intersect(&region) else {
                return;
            };
            for x in r.min.x..=r.max.x {
                for y in r.min.y..=r.max.y {
                    for z in r.min.z..=r.max.z {
                        let at = ((x - origin.x) as usize * ny + (y - origin.y) as usize) * nz
                            + (z - origin.z) as usize;
                        let id = ids[at];
                        if skip_air && id == BlockId::AIR {
                            continue;
                        }
                        section.set(local(IVec3::new(x, y, z)), id);
                    }
                }
            }
        });
    }

    /// For every column of `cols`, the `y` of the highest block between
    /// `y_min` and `y_max` that is not in `skip` (see [`skip_set`]), or
    /// [`NO_HEIGHT`].
    pub fn column_tops(
        &self,
        cols: Columns,
        y_min: i32,
        y_max: i32,
        skip: &FxHashSet<BlockId>,
    ) -> Vec<i32> {
        (0..cols.len())
            .into_par_iter()
            .map(|k| {
                let (x, z) = cols.pos(k);
                self.top_of(x, z, y_min, y_max, skip)
            })
            .collect()
    }

    /// Highest non-skipped block of one column within `y_min..=y_max`.
    pub fn top_of(&self, x: i32, z: i32, y_min: i32, y_max: i32, skip: &FxHashSet<BlockId>) -> i32 {
        if y_min > y_max {
            return NO_HEIGHT;
        }
        for sy in (y_min >> 4..=y_max >> 4).rev() {
            let Some(s) = self.sections.get(&IVec3::new(x >> 4, sy, z >> 4)) else {
                continue;
            };
            let hi = y_max.min(sy * 16 + 15);
            let lo = y_min.max(sy * 16);
            if let Section::Uniform(b) = &**s {
                if !skip.contains(b) {
                    return hi;
                }
                continue;
            }
            for y in (lo..=hi).rev() {
                if !skip.contains(&s.get(local(IVec3::new(x, y, z)))) {
                    return y;
                }
            }
        }
        NO_HEIGHT
    }

    /// Positions of every block equal to `block` inside `region`, sorted.
    pub fn find(&self, region: IBox, block: BlockId) -> Vec<IVec3> {
        let keys = self.keys_in(region);
        let mut out: Vec<IVec3> = keys
            .par_iter()
            .flat_map_iter(|&key| {
                let mut found = Vec::new();
                let Some(r) = IBox::of_section(key).intersect(&region) else {
                    return found.into_iter();
                };
                let s = &self.sections[&key];
                let may_hold = match &**s {
                    Section::Uniform(b) => *b == block,
                    Section::Paletted { palette, .. } => palette.contains(&block),
                };
                if may_hold {
                    for y in r.min.y..=r.max.y {
                        for z in r.min.z..=r.max.z {
                            for x in r.min.x..=r.max.x {
                                let p = IVec3::new(x, y, z);
                                if s.get(local(p)) == block {
                                    found.push(p);
                                }
                            }
                        }
                    }
                }
                found.into_iter()
            })
            .collect();
        out.par_sort_unstable_by_key(|p| (p.x, p.y, p.z));
        out
    }

    /// How many blocks of `region` are `block` (or, with `None`, not air).
    pub fn count_in(&self, region: IBox, block: Option<BlockId>) -> u64 {
        let air = skip_set(&[]);
        self.keys_in(region)
            .par_iter()
            .map(|&key| {
                let s = &self.sections[&key];
                let full = IBox::of_section(key);
                let want = |b: BlockId| match block {
                    Some(t) => b == t,
                    None => !air.contains(&b),
                };
                if region.intersect(&full) == Some(full) {
                    return s
                        .counts()
                        .iter()
                        .filter(|(b, _)| want(*b))
                        .map(|(_, n)| *n as u64)
                        .sum();
                }
                let r = full.intersect(&region).unwrap();
                let mut n = 0u64;
                for y in r.min.y..=r.max.y {
                    for z in r.min.z..=r.max.z {
                        for x in r.min.x..=r.max.x {
                            n += want(s.get(local(IVec3::new(x, y, z)))) as u64;
                        }
                    }
                }
                n
            })
            .sum()
    }

    /// The sections of `region` that exist, walking whichever is fewer: the
    /// region's sections or the world's.
    pub(crate) fn keys_in(&self, region: IBox) -> Vec<IVec3> {
        if region.section_span() <= self.sections.len() as u64 {
            region
                .sections()
                .filter(|k| self.sections.contains_key(k))
                .collect()
        } else {
            self.sections
                .keys()
                .filter(|k| IBox::of_section(**k).intersect(&region).is_some())
                .copied()
                .collect()
        }
    }

    /// Non-air blocks of `region` that touch air (or the world's emptiness)
    /// on any of their six sides: the visible shell of a build.
    pub fn exposed(&self, region: IBox) -> Vec<IVec3> {
        let pad = IBox::new(region.min - IVec3::ONE, region.max + IVec3::ONE);
        let dense = self.to_array(pad);
        let size = pad.size();
        let (ny, nz) = (size.y as usize, size.z as usize);
        let mut distinct: Vec<u32> = dense.par_iter().copied().collect();
        distinct.par_sort_unstable();
        distinct.dedup();
        let air = skip_set(&[]);
        let is_air: FxHashMap<u32, bool> = distinct
            .iter()
            .map(|&i| (i, air.contains(&BlockId(i))))
            .collect();
        let at = |x: usize, y: usize, z: usize| dense[(x * ny + y) * nz + z];
        let mut out: Vec<IVec3> = (1..size.x as usize - 1)
            .into_par_iter()
            .flat_map_iter(|x| {
                let mut row = Vec::new();
                for y in 1..ny - 1 {
                    for z in 1..nz - 1 {
                        if is_air[&at(x, y, z)] {
                            continue;
                        }
                        let open = [
                            at(x - 1, y, z),
                            at(x + 1, y, z),
                            at(x, y - 1, z),
                            at(x, y + 1, z),
                            at(x, y, z - 1),
                            at(x, y, z + 1),
                        ]
                        .iter()
                        .any(|n| is_air[n]);
                        if open {
                            row.push(pad.min + IVec3::new(x as i32, y as i32, z as i32));
                        }
                    }
                }
                row.into_iter()
            })
            .collect();
        out.par_sort_unstable_by_key(|p| (p.x, p.y, p.z));
        out
    }

    /// Moves the surface of every column from `old` to `new` height, keeping
    /// the surface block on top and growing or cutting the layer under it.
    pub fn reshape_columns(&mut self, cols: Columns, old: &[i32], new: &[i32], y_min: i32) {
        let mut cells: Vec<(IVec3, BlockId)> = Vec::new();
        let air = skip_set(&[]);
        for k in 0..cols.len() {
            let (o, n) = (old[k], new[k]);
            if o == NO_HEIGHT || o == n {
                continue;
            }
            let (x, z) = cols.pos(k);
            let top = self.get(IVec3::new(x, o, z));
            let under = if o > y_min {
                self.get(IVec3::new(x, o - 1, z))
            } else {
                top
            };
            let under = if air.contains(&under) { top } else { under };
            if n > o {
                cells.extend((o..n).map(|y| (IVec3::new(x, y, z), under)));
            } else {
                cells.extend((n + 1..=o).map(|y| (IVec3::new(x, y, z), BlockId::AIR)));
            }
            cells.push((IVec3::new(x, n, z), top));
        }
        self.set_many(&cells);
    }

    /// Blurs the ground of `region` `iterations` times (3×3 average).
    pub fn smooth(&mut self, region: IBox, iterations: u32, ignore: &[BlockId]) {
        let (cols, old) = self.surface_heights(region, ignore);
        let mut h: Vec<f32> = old
            .iter()
            .map(|&v| if v == NO_HEIGHT { f32::NAN } else { v as f32 })
            .collect();
        for _ in 0..iterations {
            h = blur(&cols, &h);
        }
        self.reshape_columns(cols, &old, &round_heights(&h, &old), region.min.y);
    }

    /// Thermal erosion: ground steeper than `talus` blocks per step slides
    /// down to its lower neighbours, `iterations` times.
    pub fn erode(&mut self, region: IBox, iterations: u32, talus: f32, ignore: &[BlockId]) {
        let (cols, old) = self.surface_heights(region, ignore);
        let mut h: Vec<f32> = old
            .iter()
            .map(|&v| if v == NO_HEIGHT { f32::NAN } else { v as f32 })
            .collect();
        for _ in 0..iterations {
            h = slide(&cols, &h, talus);
        }
        self.reshape_columns(cols, &old, &round_heights(&h, &old), region.min.y);
    }

    /// Replaces the top `depth` blocks of every column of `region` with `pat`.
    pub fn overlay(&mut self, region: IBox, pat: &Pattern, depth: i32, ignore: &[BlockId]) {
        let (cols, tops) = self.surface_heights(region, ignore);
        let mut cells = Vec::new();
        for (k, &h) in tops.iter().enumerate() {
            if h == NO_HEIGHT {
                continue;
            }
            let (x, z) = cols.pos(k);
            for y in (h - depth.max(1) + 1).max(region.min.y)..=h {
                let p = IVec3::new(x, y, z);
                cells.push((p, pat.at(p)));
            }
        }
        self.set_many(&cells);
    }

    fn surface_heights(&self, region: IBox, ignore: &[BlockId]) -> (Columns, Vec<i32>) {
        let s = region.size();
        let cols = Columns {
            x0: region.min.x,
            z0: region.min.z,
            nx: s.x as usize,
            nz: s.z as usize,
        };
        let tops = self.column_tops(cols, region.min.y, region.max.y, &skip_set(ignore));
        (cols, tops)
    }

    /// Lays `pat` along the polyline `points` (`x`, `z`), `width` blocks
    /// wide. Without `y` the road follows the ground, replacing its top
    /// block; with `y` it is flat at that height.
    pub fn road(
        &mut self,
        points: &[IVec2],
        width: i32,
        pat: &Pattern,
        y: Option<i32>,
        ignore: &[BlockId],
    ) {
        let r = (width.max(1) as f64 - 1.0) / 2.0;
        let reach = r.ceil() as i32;
        let mut columns: FxHashSet<(i32, i32)> = FxHashSet::default();
        let mut segments: Vec<(IVec2, IVec2)> = points.windows(2).map(|w| (w[0], w[1])).collect();
        if points.len() == 1 {
            segments.push((points[0], points[0]));
        }
        for (a, b) in segments {
            for p in line_points(IVec3::new(a.x, 0, a.y), IVec3::new(b.x, 0, b.y)) {
                for dz in -reach..=reach {
                    for dx in -reach..=reach {
                        if ((dx * dx + dz * dz) as f64) <= r * r + 0.25 {
                            columns.insert((p.x + dx, p.z + dz));
                        }
                    }
                }
            }
        }
        let skip = skip_set(ignore);
        let (lo, hi) = (
            self.bounds().map_or(0, |b| b.min.y),
            self.bounds().map_or(0, |b| b.max.y),
        );
        let mut cells: Vec<(IVec3, BlockId)> = columns
            .into_iter()
            .filter_map(|(x, z)| {
                let h = match y {
                    Some(h) => h,
                    None => match self.top_of(x, z, lo, hi, &skip) {
                        NO_HEIGHT => return None,
                        h => h,
                    },
                };
                let p = IVec3::new(x, h, z);
                Some((p, pat.at(p)))
            })
            .collect();
        cells.sort_unstable_by_key(|(p, _)| (p.x, p.y, p.z));
        self.set_many(&cells);
    }

    /// Poisson-disk points over the ground of `region`: no two closer than
    /// `min_dist`, each as the position just above the surface. Columns with
    /// no ground are dropped. The same seed gives the same points.
    pub fn scatter(
        &self,
        region: IBox,
        min_dist: f64,
        seed: u64,
        ignore: &[BlockId],
    ) -> Vec<IVec3> {
        let s = region.size();
        // Points are rounded to block positions, which can bring two of them
        // up to sqrt(2) closer: sample with that much margin so `min_dist`
        // holds between the blocks.
        let pts = poisson(
            s.x as f64,
            s.z as f64,
            min_dist + std::f64::consts::SQRT_2,
            seed,
        );
        let skip = skip_set(ignore);
        pts.into_iter()
            .filter_map(|(px, pz)| {
                let (x, z) = (region.min.x + px as i32, region.min.z + pz as i32);
                match self.top_of(x, z, region.min.y, region.max.y, &skip) {
                    NO_HEIGHT => None,
                    h => Some(IVec3::new(x, h + 1, z)),
                }
            })
            .collect()
    }
}

/// 3×3 average that ignores columns without ground.
fn blur(cols: &Columns, h: &[f32]) -> Vec<f32> {
    (0..h.len())
        .into_par_iter()
        .map(|k| {
            if h[k].is_nan() {
                return f32::NAN;
            }
            let (i, j) = ((k / cols.nz) as i64, (k % cols.nz) as i64);
            let (mut sum, mut n) = (0f32, 0f32);
            for di in -1..=1 {
                for dj in -1..=1 {
                    let (a, b) = (i + di, j + dj);
                    if a < 0 || b < 0 || a >= cols.nx as i64 || b >= cols.nz as i64 {
                        continue;
                    }
                    let v = h[a as usize * cols.nz + b as usize];
                    if !v.is_nan() {
                        sum += v;
                        n += 1.0;
                    }
                }
            }
            sum / n
        })
        .collect()
}

/// One round of thermal erosion: each column gives a quarter of its excess
/// over `talus` to every lower neighbour.
fn slide(cols: &Columns, h: &[f32], talus: f32) -> Vec<f32> {
    let flow = |a: f32, b: f32| {
        if a.is_nan() || b.is_nan() {
            0.0
        } else {
            ((a - b - talus) * 0.25).max(0.0)
        }
    };
    (0..h.len())
        .into_par_iter()
        .map(|k| {
            if h[k].is_nan() {
                return f32::NAN;
            }
            let (i, j) = ((k / cols.nz) as i64, (k % cols.nz) as i64);
            let mut v = h[k];
            for (di, dj) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let (a, b) = (i + di, j + dj);
                if a < 0 || b < 0 || a >= cols.nx as i64 || b >= cols.nz as i64 {
                    continue;
                }
                let n = h[a as usize * cols.nz + b as usize];
                v += flow(n, h[k]) - flow(h[k], n);
            }
            v
        })
        .collect()
}

fn round_heights(h: &[f32], old: &[i32]) -> Vec<i32> {
    h.iter()
        .zip(old)
        .map(|(&v, &o)| {
            if o == NO_HEIGHT {
                NO_HEIGHT
            } else {
                v.round() as i32
            }
        })
        .collect()
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Bridson's Poisson-disk sampling over `[0, w) × [0, h)`.
pub fn poisson(w: f64, h: f64, r: f64, seed: u64) -> Vec<(f64, f64)> {
    if w <= 0.0 || h <= 0.0 || r <= 0.0 {
        return Vec::new();
    }
    let mut state = splitmix64(seed);
    let mut rnd = move || {
        state = splitmix64(state);
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let cell = r / std::f64::consts::SQRT_2;
    let (gw, gh) = (
        (w / cell).ceil() as usize + 1,
        (h / cell).ceil() as usize + 1,
    );
    let mut grid = vec![usize::MAX; gw * gh];
    let mut points: Vec<(f64, f64)> = Vec::new();
    let mut active: Vec<usize> = Vec::new();
    let add = |p: (f64, f64),
               grid: &mut [usize],
               points: &mut Vec<(f64, f64)>,
               active: &mut Vec<usize>| {
        grid[(p.0 / cell) as usize * gh + (p.1 / cell) as usize] = points.len();
        active.push(points.len());
        points.push(p);
    };
    add((rnd() * w, rnd() * h), &mut grid, &mut points, &mut active);
    while !active.is_empty() {
        let at = (rnd() * active.len() as f64) as usize % active.len();
        let (px, pz) = points[active[at]];
        let mut found = false;
        for _ in 0..30 {
            let (angle, dist) = (rnd() * std::f64::consts::TAU, r * (1.0 + rnd()));
            let q = (px + angle.cos() * dist, pz + angle.sin() * dist);
            if q.0 < 0.0 || q.1 < 0.0 || q.0 >= w || q.1 >= h {
                continue;
            }
            let (gx, gz) = ((q.0 / cell) as i64, (q.1 / cell) as i64);
            let clear = (-2..=2).all(|dx| {
                (-2..=2).all(|dz| {
                    let (a, b) = (gx + dx, gz + dz);
                    if a < 0 || b < 0 || a >= gw as i64 || b >= gh as i64 {
                        return true;
                    }
                    let n = grid[a as usize * gh + b as usize];
                    n == usize::MAX || {
                        let o = points[n];
                        (o.0 - q.0).powi(2) + (o.1 - q.1).powi(2) >= r * r
                    }
                })
            });
            if clear {
                add(q, &mut grid, &mut points, &mut active);
                found = true;
                break;
            }
        }
        if !found {
            active.swap_remove(at);
        }
    }
    points
}

impl BlockId {
    /// The block with interned index `index`, if there is one.
    pub fn from_index(index: u32) -> Option<BlockId> {
        crate::block::known(index).then_some(BlockId(index))
    }

    /// Interns `id` without checking the registry, like ids read from
    /// files: for names that came from a model's palette or a mod.
    pub fn intern(id: &str) -> BlockId {
        crate::block::intern_unchecked(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::Cuboid;

    fn block(name: &str) -> BlockId {
        BlockId::parse(name).unwrap()
    }

    fn solid(b: &str) -> Layer {
        Layer::Same(Pattern::Block(block(b)))
    }

    fn cols(nx: usize, nz: usize) -> Columns {
        Columns {
            x0: 0,
            z0: 0,
            nx,
            nz,
        }
    }

    #[test]
    fn terrain_layers_follow_the_heightmap() {
        let mut w = World::new();
        // Columns of height 5 and 40 side by side, over 20 × 20.
        let heights: Vec<i32> = (0..20)
            .flat_map(|i| (0..20).map(move |_| if i < 10 { 5 } else { 40 }))
            .collect();
        w.terrain(
            cols(20, 20),
            &heights,
            0,
            &solid("grass_block"),
            &solid("dirt"),
            3,
            &solid("stone"),
        );
        for (x, h) in [(2, 5), (15, 40)] {
            assert_eq!(&*w.get(IVec3::new(x, h, 3)).name(), "minecraft:grass_block");
            assert_eq!(&*w.get(IVec3::new(x, h - 1, 3)).name(), "minecraft:dirt");
            assert_eq!(&*w.get(IVec3::new(x, h - 3, 3)).name(), "minecraft:dirt");
            if h > 3 {
                assert_eq!(&*w.get(IVec3::new(x, h - 4, 3)).name(), "minecraft:stone");
            }
            assert_eq!(&*w.get(IVec3::new(x, 0, 3)).name(), "minecraft:stone");
            assert!(w.get(IVec3::new(x, h + 1, 3)).is_air());
        }
        // The far column's deep rock is whole uniform sections, not cells.
        assert!(w.section_count() >= 3 * 2);
    }

    #[test]
    fn terrain_uses_a_block_map_for_the_top() {
        let mut w = World::new();
        let sand = block("sand");
        let grass = block("grass_block");
        let top: Vec<BlockId> = (0..16)
            .flat_map(|i| (0..16).map(move |_| if i < 8 { sand } else { grass }))
            .collect();
        w.terrain(
            cols(16, 16),
            &vec![10; 256],
            0,
            &Layer::PerColumn(top),
            &solid("dirt"),
            2,
            &solid("stone"),
        );
        assert_eq!(w.get(IVec3::new(3, 10, 5)), sand);
        assert_eq!(w.get(IVec3::new(12, 10, 5)), grass);
    }

    #[test]
    fn terrain_keeps_what_is_above_and_outside() {
        let mut w = World::new();
        w.set(IVec3::new(2, 30, 2), block("glass"));
        w.set(IVec3::new(99, 5, 99), block("glass"));
        w.terrain(
            cols(8, 8),
            &vec![10; 64],
            0,
            &solid("grass_block"),
            &solid("dirt"),
            1,
            &solid("stone"),
        );
        assert_eq!(&*w.get(IVec3::new(2, 30, 2)).name(), "minecraft:glass");
        assert_eq!(&*w.get(IVec3::new(99, 5, 99)).name(), "minecraft:glass");
    }

    #[test]
    fn array_round_trip_across_unaligned_sections() {
        let mut w = World::new();
        w.box_for_test(IVec3::new(-5, 3, -9), IVec3::new(30, 20, 11), "stone");
        w.set(IVec3::new(7, 8, 1), block("oak_planks"));
        let region = IBox::new(IVec3::new(-3, 2, -7), IVec3::new(27, 18, 9));
        let arr = w.to_array(region);
        let size = region.size();
        assert_eq!(arr.len(), (size.x * size.y * size.z) as usize);
        let at = |p: IVec3| {
            let d = p - region.min;
            arr[(d.x as usize * size.y as usize + d.y as usize) * size.z as usize + d.z as usize]
        };
        for p in [
            IVec3::new(-3, 2, -7),
            IVec3::new(7, 8, 1),
            IVec3::new(27, 18, 9),
            IVec3::new(0, 10, 0),
        ] {
            assert_eq!(at(p), w.get(p).index(), "{p}");
        }
        let ids: Vec<BlockId> = arr
            .iter()
            .map(|&i| BlockId::from_index(i).unwrap())
            .collect();
        let mut copy = World::new();
        copy.from_array(&ids, size.as_ivec3(), region.min, false);
        assert_eq!(copy.to_array(region), arr);
    }

    #[test]
    fn from_array_can_skip_air() {
        let mut w = World::new();
        w.set(IVec3::new(0, 0, 0), block("stone"));
        let ids = vec![BlockId::AIR, block("dirt")];
        w.from_array(&ids, IVec3::new(1, 1, 2), IVec3::new(0, 0, 0), true);
        assert_eq!(&*w.get(IVec3::new(0, 0, 0)).name(), "minecraft:stone");
        assert_eq!(&*w.get(IVec3::new(0, 0, 1)).name(), "minecraft:dirt");
        w.from_array(&ids, IVec3::new(1, 1, 2), IVec3::new(0, 0, 0), false);
        assert!(w.get(IVec3::new(0, 0, 0)).is_air());
    }

    #[test]
    fn column_tops_see_through_what_is_ignored() {
        let mut w = World::new();
        w.terrain(
            cols(4, 4),
            &[10; 16],
            0,
            &solid("grass_block"),
            &solid("dirt"),
            1,
            &solid("stone"),
        );
        w.set(IVec3::new(1, 11, 1), block("oak_log"));
        w.set(IVec3::new(1, 12, 1), block("oak_leaves"));
        let none = skip_set(&[]);
        let leaves = skip_set(&[block("oak_leaves"), block("oak_log")]);
        let all = w.column_tops(cols(4, 4), 0, 100, &none);
        assert_eq!(all[4 + 1], 12);
        assert_eq!(all[0], 10);
        let seen = w.column_tops(cols(4, 4), 0, 100, &leaves);
        assert_eq!(seen[4 + 1], 10);
        assert_eq!(w.column_tops(cols(2, 2), 20, 30, &none), vec![NO_HEIGHT; 4]);
    }

    #[test]
    fn find_and_count_respect_the_region() {
        let mut w = World::new();
        for p in [(1, 1, 1), (20, 5, -3), (40, 40, 40)] {
            w.set(IVec3::new(p.0, p.1, p.2), block("gold_block"));
        }
        w.set(IVec3::new(2, 1, 1), block("stone"));
        let all = IBox::new(IVec3::splat(-100), IVec3::splat(100));
        assert_eq!(w.find(all, block("gold_block")).len(), 3);
        assert_eq!(w.find(all, block("gold_block"))[0], IVec3::new(1, 1, 1));
        let part = IBox::new(IVec3::new(0, 0, -5), IVec3::new(25, 10, 5));
        assert_eq!(w.count_in(part, Some(block("gold_block"))), 2);
        assert_eq!(w.count_in(part, None), 3);
        assert_eq!(w.count_in(all, None), 4);
    }

    #[test]
    fn exposed_is_the_shell_of_a_solid_cube() {
        let mut w = World::new();
        w.box_for_test(IVec3::ZERO, IVec3::splat(4), "stone");
        let region = IBox::new(IVec3::ZERO, IVec3::splat(4));
        // 5³ cube: all but the 3³ inside.
        assert_eq!(w.exposed(region).len(), 125 - 27);
    }

    #[test]
    fn smoothing_flattens_a_spike_and_keeps_the_surface_block() {
        let mut w = World::new();
        let mut h = vec![10; 15 * 15];
        h[7 * 15 + 7] = 20;
        w.terrain(
            cols(15, 15),
            &h,
            0,
            &solid("grass_block"),
            &solid("dirt"),
            2,
            &solid("stone"),
        );
        let region = IBox::new(IVec3::ZERO, IVec3::new(14, 40, 14));
        w.smooth(region, 2, &[]);
        let s = skip_set(&[]);
        let tops = w.column_tops(cols(15, 15), 0, 40, &s);
        assert!(tops[7 * 15 + 7] < 20, "{}", tops[7 * 15 + 7]);
        assert!(tops.iter().all(|&t| t >= 10));
        for k in [0usize, 7 * 15 + 7, 100] {
            let (x, z) = ((k / 15) as i32, (k % 15) as i32);
            assert_eq!(
                &*w.get(IVec3::new(x, tops[k], z)).name(),
                "minecraft:grass_block",
                "{k}"
            );
        }
    }

    #[test]
    fn erosion_lowers_a_tall_pillar_and_conserves_roughly() {
        let mut w = World::new();
        let mut h = vec![10; 21 * 21];
        h[10 * 21 + 10] = 30;
        w.terrain(
            cols(21, 21),
            &h,
            0,
            &solid("grass_block"),
            &solid("dirt"),
            2,
            &solid("stone"),
        );
        let region = IBox::new(IVec3::ZERO, IVec3::new(20, 40, 20));
        w.erode(region, 10, 1.0, &[]);
        let tops = w.column_tops(cols(21, 21), 0, 40, &skip_set(&[]));
        assert!(tops[10 * 21 + 10] < 30);
        assert!(
            tops[10 * 21 + 11] > 10,
            "the material went to the neighbours"
        );
    }

    #[test]
    fn overlay_replaces_the_top_layers() {
        let mut w = World::new();
        w.terrain(
            cols(6, 6),
            &[8; 36],
            0,
            &solid("stone"),
            &solid("stone"),
            2,
            &solid("stone"),
        );
        let region = IBox::new(IVec3::ZERO, IVec3::new(5, 20, 5));
        w.overlay(region, &Pattern::Block(block("snow_block")), 2, &[]);
        assert_eq!(&*w.get(IVec3::new(2, 8, 2)).name(), "minecraft:snow_block");
        assert_eq!(&*w.get(IVec3::new(2, 7, 2)).name(), "minecraft:snow_block");
        assert_eq!(&*w.get(IVec3::new(2, 6, 2)).name(), "minecraft:stone");
    }

    #[test]
    fn poisson_points_respect_the_distance_and_the_seed() {
        let a = poisson(100.0, 100.0, 6.0, 1);
        assert_eq!(a, poisson(100.0, 100.0, 6.0, 1));
        assert_ne!(a, poisson(100.0, 100.0, 6.0, 2));
        assert!(a.len() > 100, "{}", a.len());
        for (i, p) in a.iter().enumerate() {
            assert!(p.0 >= 0.0 && p.0 < 100.0 && p.1 >= 0.0 && p.1 < 100.0);
            for q in &a[i + 1..] {
                assert!((p.0 - q.0).hypot(p.1 - q.1) >= 6.0 - 1e-9);
            }
        }
    }

    #[test]
    fn scatter_lands_on_the_ground() {
        let mut w = World::new();
        w.terrain(
            cols(60, 60),
            &vec![12; 3600],
            0,
            &solid("grass_block"),
            &solid("dirt"),
            2,
            &solid("stone"),
        );
        let region = IBox::new(IVec3::ZERO, IVec3::new(59, 40, 59));
        let pts = w.scatter(region, 5.0, 4, &[]);
        assert!(pts.len() > 20);
        for (i, p) in pts.iter().enumerate() {
            for q in &pts[i + 1..] {
                let d = (p.x - q.x).pow(2) + (p.z - q.z).pow(2);
                assert!(d >= 25, "{p} and {q} are closer than 5 blocks");
            }
        }
        assert!(pts.iter().all(|p| p.y == 13 && region.contains(*p)));
        // Off the ground: nothing to land on.
        let sky = IBox::new(IVec3::new(0, 30, 0), IVec3::new(59, 40, 59));
        assert!(w.scatter(sky, 5.0, 4, &[]).is_empty());
    }

    #[test]
    fn a_road_follows_the_ground_or_stays_flat() {
        let mut w = World::new();
        let heights: Vec<i32> = (0..40)
            .flat_map(|i| (0..40).map(move |_| 10 + i / 10))
            .collect();
        w.terrain(
            cols(40, 40),
            &heights,
            0,
            &solid("grass_block"),
            &solid("dirt"),
            2,
            &solid("stone"),
        );
        let road = Pattern::Block(block("stone_bricks"));
        w.road(
            &[IVec2::new(2, 20), IVec2::new(37, 20)],
            3,
            &road,
            None,
            &[],
        );
        assert_eq!(
            &*w.get(IVec3::new(5, 10, 20)).name(),
            "minecraft:stone_bricks"
        );
        assert_eq!(
            &*w.get(IVec3::new(35, 13, 21)).name(),
            "minecraft:stone_bricks"
        );
        assert_eq!(
            &*w.get(IVec3::new(5, 10, 23)).name(),
            "minecraft:grass_block"
        );
        w.road(
            &[IVec2::new(2, 5), IVec2::new(37, 5)],
            1,
            &road,
            Some(30),
            &[],
        );
        assert_eq!(
            &*w.get(IVec3::new(20, 30, 5)).name(),
            "minecraft:stone_bricks"
        );
    }

    #[test]
    fn fill_air_only_touches_air() {
        let mut w = World::new();
        w.box_for_test(IVec3::new(0, 0, 0), IVec3::new(9, 4, 9), "stone");
        w.fill_air(
            &Cuboid(IBox::new(IVec3::ZERO, IVec3::new(9, 9, 9))),
            &Pattern::Block(block("water")),
        );
        assert_eq!(&*w.get(IVec3::new(3, 2, 3)).name(), "minecraft:stone");
        assert_eq!(&*w.get(IVec3::new(3, 7, 3)).name(), "minecraft:water");
        // A whole empty section turns to water in one step.
        w.fill_air(
            &Cuboid(IBox::new(IVec3::new(100, 0, 0), IVec3::new(131, 15, 15))),
            &Pattern::Block(block("water")),
        );
        assert_eq!(
            w.count_in(
                IBox::new(IVec3::new(100, 0, 0), IVec3::new(131, 15, 15)),
                Some(block("water"))
            ),
            32 * 16 * 16
        );
    }

    impl World {
        fn box_for_test(&mut self, a: IVec3, b: IVec3, name: &str) {
            self.fill(&Cuboid(IBox::new(a, b)), &Pattern::Block(block(name)));
        }
    }

    #[test]
    fn terrain_of_a_big_map_stays_small() {
        let mut w = World::new();
        let n = 512usize;
        let heights = vec![64; n * n];
        w.terrain(
            cols(n, n),
            &heights,
            0,
            &solid("grass_block"),
            &solid("dirt"),
            3,
            &solid("stone"),
        );
        // 512² columns, 5 sections tall: a handful of bytes per column (2000² would be ~32 MB).
        assert!(w.memory_bytes() < n * n * 16, "{}", w.memory_bytes());
    }
}
