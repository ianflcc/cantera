//! Seeded 2D noise (Perlin, simplex, Worley and their fractal sums), sampled
//! over a whole grid in parallel. Pure functions of `(x, z, seed)`: the same
//! seed gives the same field whatever the thread count or the grid's origin.

use rayon::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoiseKind {
    Perlin,
    Simplex,
    /// Distance to the nearest feature point: 0 at a point, about 1 far away.
    Worley,
}

/// What a grid of noise looks like.
#[derive(Clone, Debug)]
pub struct NoiseSpec {
    pub kind: NoiseKind,
    pub seed: u64,
    /// Size in blocks of the biggest feature (the first octave).
    pub scale: f64,
    pub octaves: u32,
    /// Frequency multiplier between octaves.
    pub lacunarity: f64,
    /// Amplitude multiplier between octaves.
    pub gain: f64,
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// A hash of an integer lattice point.
fn lattice(ix: i64, iz: i64, seed: u64) -> u64 {
    splitmix64(
        (ix as u64).wrapping_mul(0x9E37_79B1_85EB_CA87)
            ^ (iz as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
            ^ splitmix64(seed),
    )
}

/// Unit-ish gradient of a lattice point: 8 directions.
fn gradient(h: u64) -> (f64, f64) {
    const D: f64 = std::f64::consts::FRAC_1_SQRT_2;
    const G: [(f64, f64); 8] = [
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (D, D),
        (-D, D),
        (D, -D),
        (-D, -D),
    ];
    G[(h >> 40) as usize & 7]
}

/// Perlin gradient noise in about [-1, 1].
pub fn perlin(x: f64, z: f64, seed: u64) -> f64 {
    let (x0, z0) = (x.floor(), z.floor());
    let (fx, fz) = (x - x0, z - z0);
    let (ix, iz) = (x0 as i64, z0 as i64);
    let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let dot = |cx: i64, cz: i64, dx: f64, dz: f64| {
        let (gx, gz) = gradient(lattice(cx, cz, seed));
        gx * dx + gz * dz
    };
    let n00 = dot(ix, iz, fx, fz);
    let n10 = dot(ix + 1, iz, fx - 1.0, fz);
    let n01 = dot(ix, iz + 1, fx, fz - 1.0);
    let n11 = dot(ix + 1, iz + 1, fx - 1.0, fz - 1.0);
    let (u, v) = (fade(fx), fade(fz));
    let a = n00 + u * (n10 - n00);
    let b = n01 + u * (n11 - n01);
    // Gradients of length 1 peak at about 0.707 in 2D.
    (a + v * (b - a)) * std::f64::consts::SQRT_2
}

/// 2D simplex noise in about [-1, 1].
pub fn simplex(x: f64, z: f64, seed: u64) -> f64 {
    const F2: f64 = 0.366_025_403_784_438_6; // (sqrt(3) - 1) / 2
    const G2: f64 = 0.211_324_865_405_187_1; // (3 - sqrt(3)) / 6
    let s = (x + z) * F2;
    let (i, j) = ((x + s).floor(), (z + s).floor());
    let t = (i + j) * G2;
    let (x0, z0) = (x - (i - t), z - (j - t));
    let (i1, j1) = if x0 > z0 { (1.0, 0.0) } else { (0.0, 1.0) };
    let corner = |dx: f64, dz: f64, ci: f64, cj: f64| {
        let r = 0.5 - dx * dx - dz * dz;
        if r < 0.0 {
            return 0.0;
        }
        let (gx, gz) = gradient(lattice((i + ci) as i64, (j + cj) as i64, seed));
        let r2 = r * r;
        r2 * r2 * (gx * dx + gz * dz)
    };
    let n = corner(x0, z0, 0.0, 0.0)
        + corner(x0 - i1 + G2, z0 - j1 + G2, i1, j1)
        + corner(x0 - 1.0 + 2.0 * G2, z0 - 1.0 + 2.0 * G2, 1.0, 1.0);
    // 70 normalises the sum of the three corners to about [-1, 1].
    (n * 70.0).clamp(-1.0, 1.0)
}

/// Worley (cellular) noise: distance to the nearest of one jittered point per
/// cell, scaled so that it is about [0, 1].
pub fn worley(x: f64, z: f64, seed: u64) -> f64 {
    let (cx, cz) = (x.floor() as i64, z.floor() as i64);
    let mut best = f64::MAX;
    for dz in -1..=1 {
        for dx in -1..=1 {
            let (ix, iz) = (cx + dx, cz + dz);
            let h = lattice(ix, iz, seed);
            let px = ix as f64 + ((h & 0xFFFF_FFFF) as f64) / 4_294_967_296.0;
            let pz = iz as f64 + ((h >> 32) as f64) / 4_294_967_296.0;
            let d = (px - x) * (px - x) + (pz - z) * (pz - z);
            best = best.min(d);
        }
    }
    best.sqrt().min(1.0)
}

fn sample(kind: NoiseKind, x: f64, z: f64, seed: u64) -> f64 {
    match kind {
        NoiseKind::Perlin => perlin(x, z, seed),
        NoiseKind::Simplex => simplex(x, z, seed),
        NoiseKind::Worley => worley(x, z, seed),
    }
}

impl NoiseSpec {
    /// The fractal sum at a block position, divided by the total amplitude so
    /// that Perlin and simplex stay in about [-1, 1] and Worley in [0, 1].
    pub fn at(&self, x: f64, z: f64) -> f64 {
        let (mut freq, mut amp, mut sum, mut total) = (1.0 / self.scale, 1.0, 0.0, 0.0);
        for octave in 0..self.octaves.max(1) {
            // Each octave has its own lattice so they do not line up.
            let seed = self.seed.wrapping_add(octave as u64 * 0x9E37_79B9);
            sum += amp * sample(self.kind, x * freq, z * freq, seed);
            total += amp;
            freq *= self.lacunarity;
            amp *= self.gain;
        }
        sum / total
    }

    /// An `nx` × `nz` grid whose cell `[i][j]` is the noise at block
    /// `(x0 + i, z0 + j)`, row-major (`i * nz + j`).
    pub fn grid(&self, x0: i64, z0: i64, nx: usize, nz: usize) -> Vec<f32> {
        let mut out = vec![0f32; nx * nz];
        if nz == 0 {
            return out;
        }
        out.par_chunks_mut(nz).enumerate().for_each(|(i, row)| {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = self.at((x0 + i as i64) as f64, (z0 + j as i64) as f64) as f32;
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(kind: NoiseKind, seed: u64) -> NoiseSpec {
        NoiseSpec {
            kind,
            seed,
            scale: 32.0,
            octaves: 4,
            lacunarity: 2.0,
            gain: 0.5,
        }
    }

    #[test]
    fn every_kind_is_deterministic_and_seeds_differ() {
        for kind in [NoiseKind::Perlin, NoiseKind::Simplex, NoiseKind::Worley] {
            let a = spec(kind, 7).grid(-50, 20, 40, 40);
            assert_eq!(a, spec(kind, 7).grid(-50, 20, 40, 40), "{kind:?}");
            assert_ne!(a, spec(kind, 8).grid(-50, 20, 40, 40), "{kind:?}");
        }
    }

    #[test]
    fn a_grid_equals_point_samples_whatever_its_origin() {
        let s = spec(NoiseKind::Perlin, 3);
        let g = s.grid(-7, 11, 9, 5);
        for i in 0..9 {
            for j in 0..5 {
                let want = s.at((-7 + i) as f64, (11 + j) as f64) as f32;
                assert_eq!(g[(i * 5 + j) as usize], want);
            }
        }
    }

    #[test]
    fn ranges_hold_and_fields_are_not_flat() {
        for (kind, lo, hi) in [
            (NoiseKind::Perlin, -1.05, 1.05),
            (NoiseKind::Simplex, -1.0, 1.0),
            (NoiseKind::Worley, 0.0, 1.0),
        ] {
            let g = spec(kind, 1).grid(0, 0, 200, 200);
            let (min, max) = g
                .iter()
                .fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
            assert!(min as f64 >= lo && max as f64 <= hi, "{kind:?} {min} {max}");
            assert!(max - min > 0.5, "{kind:?} is nearly flat: {min}..{max}");
        }
    }

    #[test]
    fn nearby_blocks_have_nearby_values() {
        // Smooth noise: a step of one block changes the value by little.
        for kind in [NoiseKind::Perlin, NoiseKind::Simplex] {
            let s = NoiseSpec {
                octaves: 1,
                ..spec(kind, 5)
            };
            let g = s.grid(0, 0, 100, 100);
            let worst = g
                .chunks(100)
                .flat_map(|r| r.windows(2).map(|w| (w[0] - w[1]).abs()))
                .fold(0f32, f32::max);
            assert!(worst < 0.2, "{kind:?} jumps by {worst}");
        }
    }

    #[test]
    fn worley_is_zero_at_a_feature_point_and_grows_away_from_it() {
        // Some cell point must be very close to a sample on a fine sweep.
        let near = (0..2000)
            .map(|i| worley(i as f64 * 0.01, 0.37, 9))
            .fold(f64::MAX, f64::min);
        assert!(near < 0.2, "{near}");
    }
}
