//! Regions of space. A block is inside a shape when its center
//! (`p + 0.5`) is.

use crate::geom::IBox;
use glam::{DVec2, DVec3, IVec2, IVec3};
use std::ops::RangeInclusive;

/// How much of a box a shape covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    None,
    Partial,
    Full,
}

pub trait Shape: Sync {
    /// A box holding every block of the shape.
    fn bounds(&self) -> IBox;
    fn contains(&self, p: IVec3) -> bool;
    /// `Partial` is always a safe answer; `Full` and `None` let bulk
    /// operations skip the per-block test.
    fn coverage(&self, _b: &IBox) -> Coverage {
        Coverage::Partial
    }
}

fn center(p: IVec3) -> DVec3 {
    p.as_dvec3() + 0.5
}

/// The 8 corner blocks of `b`.
fn corners(b: &IBox) -> impl Iterator<Item = IVec3> + '_ {
    (0..8).map(|i| {
        IVec3::new(
            if i & 1 == 0 { b.min.x } else { b.max.x },
            if i & 2 == 0 { b.min.y } else { b.max.y },
            if i & 4 == 0 { b.min.z } else { b.max.z },
        )
    })
}

/// Coverage of a convex shape: `Full` when every corner block is inside,
/// `None` when the box misses the bounds or the block center nearest to
/// `nearest_to` is outside.
fn convex_coverage(shape: &dyn Shape, b: &IBox, nearest: impl Fn(&IBox) -> IVec3) -> Coverage {
    let Some(b) = b.intersect(&shape.bounds()).map(|i| (i, i == *b)) else {
        return Coverage::None;
    };
    let (inside, whole) = b;
    if whole && corners(&inside).all(|p| shape.contains(p)) {
        Coverage::Full
    } else if !shape.contains(nearest(&inside)) {
        Coverage::None
    } else {
        Coverage::Partial
    }
}

/// The block of `b` whose center is nearest to `point`.
fn nearest_block(b: &IBox, point: DVec3) -> IVec3 {
    (point - 0.5).round().as_ivec3().clamp(b.min, b.max)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cuboid(pub IBox);

impl Shape for Cuboid {
    fn bounds(&self) -> IBox {
        self.0
    }

    fn contains(&self, p: IVec3) -> bool {
        self.0.contains(p)
    }

    fn coverage(&self, b: &IBox) -> Coverage {
        match self.0.intersect(b) {
            None => Coverage::None,
            Some(i) if i == *b => Coverage::Full,
            Some(_) => Coverage::Partial,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ellipsoid {
    pub center: DVec3,
    pub radii: DVec3,
}

impl Ellipsoid {
    /// A ball of radius `r` around the center of block `center`.
    pub fn sphere(center: IVec3, r: f64) -> Self {
        Ellipsoid {
            center: self::center(center),
            radii: DVec3::splat(r),
        }
    }
}

impl Shape for Ellipsoid {
    fn bounds(&self) -> IBox {
        let lo = (self.center - self.radii - 0.5).ceil().as_ivec3();
        let hi = (self.center + self.radii - 0.5).floor().as_ivec3();
        IBox::new(lo, hi.max(lo))
    }

    fn contains(&self, p: IVec3) -> bool {
        // A little slack, so a block exactly on the surface (a 9-12-8-17
        // quadruple on a radius-17 sphere) is not lost to rounding.
        ((center(p) - self.center) / self.radii).length_squared() <= 1.0 + 1e-9
    }

    fn coverage(&self, b: &IBox) -> Coverage {
        convex_coverage(self, b, |b| nearest_block(b, self.center))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn unit(self) -> IVec3 {
        match self {
            Axis::X => IVec3::X,
            Axis::Y => IVec3::Y,
            Axis::Z => IVec3::Z,
        }
    }

    /// The coordinate along the axis and the other two.
    fn split(self, v: DVec3) -> (f64, DVec2) {
        match self {
            Axis::X => (v.x, DVec2::new(v.y, v.z)),
            Axis::Y => (v.y, DVec2::new(v.x, v.z)),
            Axis::Z => (v.z, DVec2::new(v.x, v.y)),
        }
    }
}

/// A round column `length` blocks long, starting at block `base` and going
/// along `axis` (towards minus when `length` is negative).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cylinder {
    pub base: IVec3,
    pub axis: Axis,
    pub radius: f64,
    pub length: i32,
}

impl Cylinder {
    /// First and last block on the axis, lowest first.
    fn ends(&self) -> (IVec3, IVec3) {
        let far = self.base + self.axis.unit() * (self.length - self.length.signum());
        (self.base.min(far), self.base.max(far))
    }
}

impl Shape for Cylinder {
    fn bounds(&self) -> IBox {
        let (lo, hi) = self.ends();
        let r = self.radius.max(0.0).floor() as i32;
        let spread = IVec3::splat(r) * (IVec3::ONE - self.axis.unit());
        IBox::new(lo - spread, hi + spread)
    }

    fn contains(&self, p: IVec3) -> bool {
        if self.length == 0 {
            return false;
        }
        let (lo, hi) = self.ends();
        let (along, across) = self.axis.split((p - self.base).as_dvec3());
        let (lo_a, _) = self.axis.split((lo - self.base).as_dvec3());
        let (hi_a, _) = self.axis.split((hi - self.base).as_dvec3());
        (lo_a..=hi_a).contains(&along) && across.length_squared() <= self.radius * self.radius
    }

    fn coverage(&self, b: &IBox) -> Coverage {
        if self.length == 0 {
            return Coverage::None;
        }
        convex_coverage(self, b, |b| nearest_block(b, center(self.base)))
    }
}

/// A vertical prism: the polygon `points` (X, Z corners, in block-corner
/// space, any winding) extruded over `y`. Inside is decided by the
/// even-odd rule, so the polygon may be concave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prism {
    pub points: Vec<IVec2>,
    pub y: RangeInclusive<i32>,
}

impl Shape for Prism {
    fn bounds(&self) -> IBox {
        let lo = self.points.iter().copied().reduce(IVec2::min);
        let hi = self.points.iter().copied().reduce(IVec2::max);
        let (lo, hi) = match (lo, hi) {
            (Some(lo), Some(hi)) => (lo, (hi - 1).max(lo)),
            _ => (IVec2::ZERO, IVec2::ZERO),
        };
        IBox::new(
            IVec3::new(lo.x, *self.y.start(), lo.y),
            IVec3::new(hi.x, *self.y.end(), hi.y),
        )
    }

    fn contains(&self, p: IVec3) -> bool {
        if !self.y.contains(&p.y) || self.points.len() < 3 {
            return false;
        }
        let (x, z) = (p.x as f64 + 0.5, p.z as f64 + 0.5);
        let mut inside = false;
        let n = self.points.len();
        for i in 0..n {
            let a = self.points[i].as_dvec2();
            let b = self.points[(i + 1) % n].as_dvec2();
            if (a.y > z) != (b.y > z) && x < a.x + (z - a.y) / (b.y - a.y) * (b.x - a.x) {
                inside = !inside;
            }
        }
        inside
    }
}

/// A ring: the blocks within `minor` of the circle of radius `major`
/// around `center`, lying in the plane perpendicular to `axis`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Torus {
    pub center: IVec3,
    pub major: f64,
    pub minor: f64,
    pub axis: Axis,
}

impl Shape for Torus {
    fn bounds(&self) -> IBox {
        let reach = (self.major + self.minor).max(0.0).floor() as i32;
        let thick = self.minor.max(0.0).floor() as i32;
        let along = self.axis.unit();
        let spread = IVec3::splat(reach) * (IVec3::ONE - along) + along * thick;
        IBox::new(self.center - spread, self.center + spread)
    }

    fn contains(&self, p: IVec3) -> bool {
        let (along, across) = self.axis.split((p - self.center).as_dvec3());
        let ring = across.length() - self.major;
        ring * ring + along * along <= self.minor * self.minor + 1e-9
    }
}

/// The upper half (`y >= center.y`) of a ball of `radius` around block
/// `center`; `hollow` keeps a shell one block thick and leaves the inside
/// empty, open at the bottom.
pub fn dome(center: IVec3, radius: f64, hollow: bool) -> impl Shape {
    Dome {
        ball: Ellipsoid::sphere(center, radius),
        floor: center.y,
        radius,
        hollow,
    }
}

struct Dome {
    ball: Ellipsoid,
    floor: i32,
    radius: f64,
    hollow: bool,
}

impl Shape for Dome {
    fn bounds(&self) -> IBox {
        let b = self.ball.bounds();
        IBox::new(
            IVec3::new(b.min.x, self.floor, b.min.z),
            b.max.max(IVec3::new(b.min.x, self.floor, b.min.z)),
        )
    }

    fn contains(&self, p: IVec3) -> bool {
        if p.y < self.floor || !self.ball.contains(p) {
            return false;
        }
        if !self.hollow {
            return true;
        }
        let inner = (self.radius - 1.0).max(0.0);
        (center(p) - self.ball.center).length_squared() > inner * inner + 1e-9
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(shape: &dyn Shape) -> usize {
        let b = shape.bounds();
        let mut n = 0;
        for x in b.min.x..=b.max.x {
            for y in b.min.y..=b.max.y {
                for z in b.min.z..=b.max.z {
                    n += shape.contains(IVec3::new(x, y, z)) as usize;
                }
            }
        }
        n
    }

    #[test]
    fn torus_contains_ring_not_hole() {
        let c = IVec3::new(10, 20, 30);
        let t = Torus {
            center: c,
            major: 6.0,
            minor: 2.0,
            axis: Axis::Y,
        };
        assert!(t.contains(c + IVec3::new(6, 0, 0)));
        assert!(t.contains(c + IVec3::new(0, 0, -6)));
        assert!(t.contains(c + IVec3::new(6, 2, 0)));
        assert!(!t.contains(c));
        assert!(!t.contains(c + IVec3::new(6, 3, 0)));
        assert!(!t.contains(c + IVec3::new(9, 0, 0)));
        // Every block of the ring is inside the declared bounds.
        let b = t.bounds();
        assert!(b.contains(c + IVec3::new(8, 0, 0)) && b.contains(c + IVec3::new(0, 2, -8)));
        assert!(count(&t) > 100);
    }

    #[test]
    fn torus_axis_changes_orientation() {
        let t = Torus {
            center: IVec3::ZERO,
            major: 5.0,
            minor: 1.0,
            axis: Axis::X,
        };
        assert!(t.contains(IVec3::new(0, 5, 0)));
        assert!(!t.contains(IVec3::new(5, 0, 0)));
    }

    #[test]
    fn dome_is_upper_half_only() {
        let c = IVec3::new(0, 10, 0);
        let d = dome(c, 8.0, false);
        assert!(d.contains(c));
        assert!(d.contains(c + IVec3::new(0, 7, 0)));
        assert!(!d.contains(c + IVec3::new(0, -1, 0)));
        assert!(d.bounds().min.y == 10);
        // Half a ball, give or take the rounding of the cut.
        let ball = count(&Ellipsoid::sphere(c, 8.0));
        let half = count(&d);
        assert!(
            half * 2 >= ball && half * 2 <= ball + 2 * 17 * 17,
            "{half} {ball}"
        );
    }

    #[test]
    fn hollow_dome_has_a_one_block_shell() {
        let c = IVec3::new(0, 0, 0);
        let d = dome(c, 8.0, true);
        assert!(!d.contains(c));
        assert!(!d.contains(c + IVec3::new(0, 5, 0)));
        assert!(!d.contains(c + IVec3::new(0, 7, 0)));
        assert!(d.contains(c + IVec3::new(0, 8, 0)));
        assert!(!d.contains(c + IVec3::new(0, -1, 0)));
        assert!(count(&d) < count(&dome(c, 8.0, false)) / 2);
    }
}
