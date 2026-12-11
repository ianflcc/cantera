//! Integer boxes and the mapping from block positions to sections.

use crate::section::{Section, SIDE};
use glam::{IVec3, UVec3};

/// An axis-aligned box of blocks; both corners are inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IBox {
    pub min: IVec3,
    pub max: IVec3,
}

impl IBox {
    /// The box spanning two opposite corners, in any order.
    pub fn new(a: IVec3, b: IVec3) -> Self {
        IBox {
            min: a.min(b),
            max: a.max(b),
        }
    }

    pub fn size(&self) -> UVec3 {
        (self.max - self.min + IVec3::ONE).as_uvec3()
    }

    pub fn volume(&self) -> u64 {
        let s = self.size().as_u64vec3();
        s.x * s.y * s.z
    }

    pub fn contains(&self, p: IVec3) -> bool {
        p.cmpge(self.min).all() && p.cmple(self.max).all()
    }

    pub fn intersect(&self, other: &IBox) -> Option<IBox> {
        let min = self.min.max(other.min);
        let max = self.max.min(other.max);
        min.cmple(max).all().then_some(IBox { min, max })
    }

    pub fn union(&self, other: &IBox) -> IBox {
        IBox {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// Keys of the sections this box touches.
    pub fn sections(&self) -> impl Iterator<Item = IVec3> {
        let (lo, hi) = (section_key(self.min), section_key(self.max));
        (lo.y..=hi.y).flat_map(move |y| {
            (lo.z..=hi.z).flat_map(move |z| (lo.x..=hi.x).map(move |x| IVec3::new(x, y, z)))
        })
    }

    /// The blocks of the section with key `key`.
    pub(crate) fn of_section(key: IVec3) -> IBox {
        let min = key * SIDE;
        IBox {
            min,
            max: min + IVec3::splat(SIDE - 1),
        }
    }
}

/// Key of the section holding `p` (floor division, also below zero).
pub(crate) fn section_key(p: IVec3) -> IVec3 {
    p >> 4
}

/// Index of `p` inside its section.
pub(crate) fn local(p: IVec3) -> usize {
    Section::index(p.x & 15, p.y & 15, p.z & 15)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_key_floors_negatives() {
        assert_eq!(
            section_key(IVec3::new(-1, -16, -17)),
            IVec3::new(-1, -1, -2)
        );
        assert_eq!(section_key(IVec3::new(15, 16, 0)), IVec3::new(0, 1, 0));
        assert_eq!(local(IVec3::new(-1, 0, 0)), 15);
        assert_eq!(local(IVec3::new(16, 17, -16)), 256);
    }

    #[test]
    fn ibox_sections_cover_negative_ranges() {
        let b = IBox::new(IVec3::new(16, 0, 0), IVec3::new(-17, 0, 0));
        assert_eq!(b.min, IVec3::new(-17, 0, 0));
        let xs: Vec<i32> = b.sections().map(|k| k.x).collect();
        assert_eq!(xs, [-2, -1, 0, 1]);
        assert!(b.sections().all(|k| k.y == 0 && k.z == 0));
    }

    #[test]
    fn ibox_basics() {
        let a = IBox::new(IVec3::ZERO, IVec3::new(9, 4, 2));
        assert_eq!(a.size(), UVec3::new(10, 5, 3));
        assert_eq!(a.volume(), 150);
        assert!(a.contains(IVec3::new(9, 4, 2)));
        assert!(!a.contains(IVec3::new(10, 0, 0)));
        let b = IBox::new(IVec3::new(5, -3, 1), IVec3::new(20, 2, 1));
        assert_eq!(
            a.intersect(&b),
            Some(IBox::new(IVec3::new(5, 0, 1), IVec3::new(9, 2, 1)))
        );
        assert_eq!(
            a.union(&b),
            IBox::new(IVec3::new(0, -3, 0), IVec3::new(20, 4, 2))
        );
        let far = IBox::new(IVec3::splat(100), IVec3::splat(101));
        assert_eq!(a.intersect(&far), None);
    }
}
