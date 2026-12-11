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
