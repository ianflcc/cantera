//! Curves through control points, sampled by arc length, and tubes swept
//! along them (curved bridges, organic walls, roots).

use crate::block::BlockId;
use crate::ops::line_points;
use crate::pattern::Pattern;
use crate::world::World;
use cantera_core::{CanteraError, Result};
use glam::{DVec3, IVec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurveKind {
    /// Passes through every control point.
    CatmullRom,
    /// Piecewise cubic Bézier: `3n + 1` points, every third one on the curve.
    Bezier,
    /// Straight segments between the points.
    Polyline,
}

/// Biggest tube radius: the ball of offsets is built once per sweep.
const MAX_SWEEP_RADIUS: f64 = 32.0;

fn fail(msg: impl Into<String>) -> CanteraError {
    CanteraError::InvalidArgument(msg.into())
}

/// Dense samples of the curve, and which of them are control points.
fn dense(points: &[DVec3], kind: CurveKind) -> Result<Vec<(DVec3, bool)>> {
    let n = points.len();
    if n < 2 {
        return Err(fail("a curve needs at least 2 points"));
    }
    if points.iter().any(|p| !p.is_finite()) {
        return Err(fail("curve points must be finite numbers"));
    }
    let mut out = vec![(points[0], true)];
    // Samples per segment: enough that the polyline error stays far below
    // half a block.
    let steps = |len: f64| ((len * 4.0).ceil() as usize).clamp(8, 4096);
    match kind {
        CurveKind::Polyline => {
            for w in points.windows(2) {
                let k = steps(w[0].distance(w[1]));
                for i in 1..=k {
                    let t = i as f64 / k as f64;
                    out.push((w[0].lerp(w[1], t), i == k));
                }
            }
        }
        CurveKind::CatmullRom => {
            let at = |i: isize| points[i.clamp(0, n as isize - 1) as usize];
            for i in 0..n as isize - 1 {
                let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
                let k = steps(p1.distance(p2));
                for j in 1..=k {
                    let t = j as f64 / k as f64;
                    let (t2, t3) = (t * t, t * t * t);
                    let p = 0.5
                        * (2.0 * p1
                            + (p2 - p0) * t
                            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                            + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t3);
                    out.push((p, j == k));
                }
            }
        }
        CurveKind::Bezier => {
            if n < 4 || !(n - 1).is_multiple_of(3) {
                return Err(fail(format!(
                    "a Bézier curve needs 3n+1 points (4, 7, 10...), got {n}"
                )));
            }
            for s in (0..n - 1).step_by(3) {
                let (p0, p1, p2, p3) = (points[s], points[s + 1], points[s + 2], points[s + 3]);
                let k = steps(p0.distance(p1) + p1.distance(p2) + p2.distance(p3));
                for j in 1..=k {
                    let t = j as f64 / k as f64;
                    let u = 1.0 - t;
                    let p = u * u * u * p0
                        + 3.0 * u * u * t * p1
                        + 3.0 * u * t * t * p2
                        + t * t * t * p3;
                    out.push((p, j == k));
                }
            }
        }
    }
    Ok(out)
}

/// The blocks along the curve, one every `spacing` blocks of arc length
/// (and always the blocks of the control points the curve passes through,
/// the first and last included). Consecutive repeats are dropped.
pub fn spline(points: &[DVec3], kind: CurveKind, spacing: f64) -> Result<Vec<IVec3>> {
    if !(spacing.is_finite() && spacing > 0.0) {
        return Err(fail("spacing must be a number above 0"));
    }
    let samples = dense(points, kind)?;
    let to_block = |p: DVec3| p.round().as_ivec3();
    let mut out: Vec<IVec3> = vec![to_block(samples[0].0)];
    let mut push = |p: IVec3| {
        if out.last() != Some(&p) {
            out.push(p);
        }
    };
    let (mut walked, mut next) = (0.0f64, spacing);
    for pair in samples.windows(2) {
        let ((a, _), (b, knot)) = (pair[0], pair[1]);
        let len = a.distance(b);
        while next <= walked + len && len > 0.0 {
            push(to_block(a.lerp(b, (next - walked) / len)));
            next += spacing;
        }
        walked += len;
        if knot {
            push(to_block(b));
        }
    }
    Ok(out)
}

impl World {
    /// A tube of `radius` blocks along `path`. Gaps between consecutive path
    /// points are bridged with straight lines first, so the tube never
    /// breaks whatever the spacing of the points.
    pub fn sweep(&mut self, path: &[IVec3], radius: f64, pat: &Pattern) -> Result<()> {
        if !(radius.is_finite() && radius >= 0.0) {
            return Err(fail("sweep radius must be 0 or more"));
        }
        if radius > MAX_SWEEP_RADIUS {
            return Err(fail(format!(
                "sweep radius {radius} is too large (the limit is {MAX_SWEEP_RADIUS}); fill a Sphere or Ellipsoid for something that big"
            )));
        }
        if path.is_empty() {
            return Ok(());
        }
        let mut centers: Vec<IVec3> = Vec::new();
        for pair in path.windows(2) {
            centers.extend(line_points(pair[0], pair[1]));
        }
        if path.len() == 1 {
            centers.push(path[0]);
        }
        let r = radius.floor() as i32;
        let reach = radius * radius + 1e-9;
        // Offsets of one ball, computed once.
        let mut ball = Vec::new();
        for dy in -r..=r {
            for dz in -r..=r {
                for dx in -r..=r {
                    let d = IVec3::new(dx, dy, dz);
                    if (d.as_dvec3()).length_squared() <= reach {
                        ball.push(d);
                    }
                }
            }
        }
        let mut cells: Vec<IVec3> = centers
            .iter()
            .flat_map(|c| ball.iter().map(move |d| *c + *d))
            .collect();
        cells.sort_unstable_by_key(|p| (p.x, p.y, p.z));
        cells.dedup();
        let cells: Vec<(IVec3, BlockId)> = cells.into_iter().map(|p| (p, pat.at(p))).collect();
        self.set_many(&cells);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn block(name: &str) -> BlockId {
        BlockId::parse(name).unwrap()
    }

    fn pts() -> Vec<DVec3> {
        vec![
            DVec3::new(0.0, 0.0, 0.0),
            DVec3::new(10.0, 4.0, 3.0),
            DVec3::new(20.0, 0.0, 12.0),
            DVec3::new(31.0, 6.0, 8.0),
        ]
    }

    #[test]
    fn catmull_rom_passes_through_control_points() {
        let path = spline(&pts(), CurveKind::CatmullRom, 1.0).unwrap();
        for p in pts() {
            assert!(path.contains(&p.round().as_ivec3()), "{p}");
        }
        assert_eq!(path[0], IVec3::ZERO);
        assert_eq!(*path.last().unwrap(), IVec3::new(31, 6, 8));
    }

    #[test]
    fn bezier_passes_through_end_points_and_checks_the_count() {
        let p = [
            DVec3::new(0.0, 0.0, 0.0),
            DVec3::new(5.0, 10.0, 0.0),
            DVec3::new(15.0, 10.0, 0.0),
            DVec3::new(20.0, 0.0, 0.0),
        ];
        let path = spline(&p, CurveKind::Bezier, 1.0).unwrap();
        assert_eq!(path[0], IVec3::ZERO);
        assert_eq!(*path.last().unwrap(), IVec3::new(20, 0, 0));
        // It bulges up between the ends.
        assert!(path.iter().any(|c| c.y >= 7));
        let e = spline(&p[..3], CurveKind::Bezier, 1.0).unwrap_err();
        assert!(e.to_string().contains("3n+1"));
    }

    #[test]
    fn spline_is_deterministic_and_validates() {
        let a = spline(&pts(), CurveKind::CatmullRom, 0.75).unwrap();
        let b = spline(&pts(), CurveKind::CatmullRom, 0.75).unwrap();
        assert_eq!(a, b);
        assert!(spline(&pts()[..1], CurveKind::CatmullRom, 1.0).is_err());
        assert!(spline(&pts(), CurveKind::CatmullRom, 0.0).is_err());
        assert!(spline(&pts(), CurveKind::CatmullRom, f64::NAN).is_err());
        let mut bad = pts();
        bad[1].x = f64::INFINITY;
        assert!(spline(&bad, CurveKind::Polyline, 1.0).is_err());
    }

    #[test]
    fn spline_steps_stay_within_spacing() {
        let path = spline(&pts(), CurveKind::CatmullRom, 1.0).unwrap();
        for w in path.windows(2) {
            let d = (w[1] - w[0]).abs().max_element();
            assert!(d <= 2, "{:?} -> {:?}", w[0], w[1]);
        }
    }

    #[test]
    fn sweep_connected_26_neighbors() {
        let path = spline(&pts(), CurveKind::CatmullRom, 1.0).unwrap();
        let mut w = World::new();
        w.sweep(&path, 2.0, &Pattern::Block(block("stone")))
            .unwrap();
        let cells: HashSet<IVec3> = {
            let b = w.bounds().unwrap();
            let mut s = HashSet::new();
            for x in b.min.x..=b.max.x {
                for y in b.min.y..=b.max.y {
                    for z in b.min.z..=b.max.z {
                        let p = IVec3::new(x, y, z);
                        if !w.get(p).is_air() {
                            s.insert(p);
                        }
                    }
                }
            }
            s
        };
        let start = *cells.iter().next().unwrap();
        let mut seen: HashSet<IVec3> = HashSet::from([start]);
        let mut stack = vec![start];
        while let Some(p) = stack.pop() {
            for d in 0..27 {
                let n = p + IVec3::new(d % 3 - 1, d / 3 % 3 - 1, d / 9 - 1);
                if cells.contains(&n) && seen.insert(n) {
                    stack.push(n);
                }
            }
        }
        assert_eq!(seen.len(), cells.len(), "the tube is in one piece");
        assert!(cells.len() > 300);
    }

    #[test]
    fn sweep_bridges_far_apart_points() {
        let mut w = World::new();
        w.sweep(
            &[IVec3::ZERO, IVec3::new(20, 0, 0)],
            0.0,
            &Pattern::Block(block("stone")),
        )
        .unwrap();
        assert_eq!(w.total_blocks(), 21);
    }

    #[test]
    fn sweep_edge_cases() {
        let mut w = World::new();
        let p = Pattern::Block(block("stone"));
        w.sweep(&[], 3.0, &p).unwrap();
        assert_eq!(w.total_blocks(), 0);
        w.sweep(&[IVec3::new(5, 5, 5)], 1.0, &p).unwrap();
        assert_eq!(w.total_blocks(), 7);
        assert!(w.sweep(&[IVec3::ZERO], -1.0, &p).is_err());
        assert!(w.sweep(&[IVec3::ZERO], f64::NAN, &p).is_err());
        assert!(w.sweep(&[IVec3::ZERO], 1e9, &p).is_err());
    }
}
