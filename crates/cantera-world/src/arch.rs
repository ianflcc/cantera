//! Roofs and arches: composite pieces that place stairs and slabs with the
//! right orientation. Every block is chosen from its own position, so the
//! result does not depend on any order.

use crate::block::BlockId;
use crate::geom::IBox;
use crate::ops::line_points;
use crate::pattern::Pattern;
use crate::world::World;
use cantera_core::blockstate::base_id;
use cantera_core::{CanteraError, Result};
use glam::IVec3;

/// North, east, south, west: the direction a stair's tall side points to.
const NAMES: [&str; 4] = ["north", "east", "south", "west"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoofKind {
    /// Two slopes meeting in a ridge along the longer side of the plan.
    Gable,
    /// Four slopes.
    Hip,
    /// Round slopes closing in on the middle of the plan.
    Cone,
}

/// What a roof cell is made of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Piece {
    /// A stair climbing towards direction `0..4` (see [`NAMES`]).
    Stair(usize),
    /// The top of the roof, one half block thick.
    Slab,
}

fn invalid(what: &str, id: &str, reason: &str) -> CanteraError {
    CanteraError::InvalidBlock {
        given: id.to_string(),
        reason: format!("{what}: {reason}"),
        suggestion: None,
    }
}

/// Gable: ridge along the longer side, climbing across the shorter one.
fn gable_piece(sx: i32, sz: i32, x: i32, z: i32) -> (i32, Piece) {
    let ridge_x = sx >= sz;
    let (c, w) = if ridge_x { (z, sz) } else { (x, sx) };
    let (lo, hi) = (c, w - 1 - c);
    let layer = lo.min(hi);
    let piece = if lo == hi {
        Piece::Slab
    } else if lo < hi {
        // Low edge on the minus side: climbs towards plus.
        Piece::Stair(if ridge_x { 2 } else { 1 })
    } else {
        Piece::Stair(if ridge_x { 0 } else { 3 })
    };
    (layer, piece)
}

/// Hip: four slopes; each block climbs away from its nearest edge.
fn hip_piece(sx: i32, sz: i32, x: i32, z: i32) -> (i32, Piece) {
    let (xl, xh, zl, zh) = (x, sx - 1 - x, z, sz - 1 - z);
    let layer = xl.min(xh).min(zl).min(zh);
    let x_tie = xl == xh && xl == layer;
    let z_tie = zl == zh && zl == layer;
    if x_tie || z_tie {
        return (layer, Piece::Slab);
    }
    // Corners (an x edge and a z edge at the same distance) climb along z.
    let facing = if zl == layer {
        2
    } else if zh == layer {
        0
    } else if xl == layer {
        1
    } else {
        3
    };
    (layer, Piece::Stair(facing))
}

/// Cone: rings of stairs closing in on the middle, flat in the centre.
fn cone_piece(sx: i32, sz: i32, x: i32, z: i32) -> Option<(i32, Piece)> {
    let (rx, rz) = (sx as f64 / 2.0, sz as f64 / 2.0);
    let (dx, dz) = (x as f64 + 0.5 - rx, z as f64 + 0.5 - rz);
    let d = ((dx / rx).powi(2) + (dz / rz).powi(2)).sqrt();
    if d > 1.0 + 1e-9 {
        return None;
    }
    let reach = rx.min(rz);
    let layer = ((1.0 - d) * reach).floor() as i32;
    // The innermost ring is the flat top.
    let top = (reach - 0.5).floor().max(0.0) as i32;
    if layer >= top {
        return Some((top, Piece::Slab));
    }
    let facing = if dz.abs() >= dx.abs() {
        if dz > 0.0 {
            0
        } else {
            2
        }
    } else if dx > 0.0 {
        3
    } else {
        1
    };
    Some((layer, Piece::Stair(facing)))
}

impl World {
    /// Covers `footprint` (its `min.y` is the eave level) with a roof of
    /// stairs and slabs rising one block per step, then fixes the corners of
    /// the stairs. A gable roof gets its ridge along the longer side and,
    /// when `full` is given, closed gable ends; an odd width ends in a slab
    /// ridge. Returns the box the roof occupies.
    pub fn roof(
        &mut self,
        footprint: IBox,
        kind: RoofKind,
        stairs: &str,
        slab: &str,
        full: Option<&str>,
    ) -> Result<IBox> {
        let stairs_base = base_id(stairs);
        let name = stairs_base
            .strip_prefix("minecraft:")
            .unwrap_or(stairs_base);
        if !name.ends_with("_stairs") {
            return Err(invalid("roof stairs", stairs, "not a stairs block"));
        }
        let slab_base = base_id(slab);
        let slab_name = slab_base.strip_prefix("minecraft:").unwrap_or(slab_base);
        if !slab_name.ends_with("_slab") {
            return Err(invalid("roof slab", slab, "not a slab block"));
        }
        let stair_ids = NAMES
            .iter()
            .map(|f| BlockId::parse(&format!("{stairs_base}[facing={f},half=bottom]")))
            .collect::<Result<Vec<_>>>()?;
        let slab_id = BlockId::parse(&format!("{slab_base}[type=bottom]"))?;
        let full_id = full.map(BlockId::parse).transpose()?;

        let size = footprint.size();
        let (sx, sz) = (size.x as i32, size.z as i32);
        let base = footprint.min;
        let mut cells: Vec<(IVec3, BlockId)> = Vec::new();
        for dz in 0..sz {
            for dx in 0..sx {
                let (layer, piece) = match kind {
                    RoofKind::Gable => gable_piece(sx, sz, dx, dz),
                    RoofKind::Hip => hip_piece(sx, sz, dx, dz),
                    RoofKind::Cone => match cone_piece(sx, sz, dx, dz) {
                        Some(c) => c,
                        None => continue,
                    },
                };
                let p = IVec3::new(base.x + dx, base.y + layer, base.z + dz);
                let id = match piece {
                    Piece::Stair(f) => stair_ids[f],
                    Piece::Slab => slab_id,
                };
                cells.push((p, id));
                // Gable ends: close the triangle under the slope.
                if let (RoofKind::Gable, Some(full)) = (kind, full_id) {
                    let along = if sx >= sz { (dx, sx) } else { (dz, sz) };
                    if along.0 == 0 || along.0 == along.1 - 1 {
                        for y in 0..layer {
                            cells.push((IVec3::new(p.x, base.y + y, p.z), full));
                        }
                    }
                }
            }
        }
        let bounds = cells
            .iter()
            .map(|c| IBox::new(c.0, c.0))
            .reduce(|a, b| a.union(&b))
            .unwrap_or(footprint);
        self.set_many(&cells);
        self.connect(Some(bounds));
        Ok(bounds)
    }

    /// An arch between the blocks `a` and `b`, which stand at the same
    /// height (the springline is `a.y`): a half ellipse `rise` blocks tall
    /// and `thickness` blocks thick, one block deep. `rise == 0` gives a
    /// flat lintel `thickness` blocks tall. The arch fills the columns from
    /// `a` to `b`, both included.
    pub fn arch(
        &mut self,
        a: IVec3,
        b: IVec3,
        rise: i32,
        thickness: i32,
        pat: &Pattern,
    ) -> Result<()> {
        if a.y != b.y {
            return Err(CanteraError::InvalidArgument(format!(
                "arch: both pillars must be at the same height, got y={} and y={}",
                a.y, b.y
            )));
        }
        if rise < 0 || thickness < 1 {
            return Err(CanteraError::InvalidArgument(
                "arch: rise must be 0 or more and thickness 1 or more".into(),
            ));
        }
        let columns = line_points(IVec3::new(a.x, 0, a.z), IVec3::new(b.x, 0, b.z));
        let n = columns.len() as f64;
        let (hw, t) = (n / 2.0, thickness as f64);
        let mut cells = Vec::new();
        for (i, col) in columns.iter().enumerate() {
            let u = i as f64 + 0.5 - hw;
            if rise == 0 {
                for y in 0..thickness {
                    let p = IVec3::new(col.x, a.y + y, col.z);
                    cells.push((p, pat.at(p)));
                }
                continue;
            }
            for y in 0..=rise {
                let v = y as f64 + 0.5;
                let outer = (u / hw).powi(2) + (v / rise as f64).powi(2) <= 1.0 + 1e-9;
                if !outer {
                    continue;
                }
                let (ihw, irise) = (hw - t, rise as f64 - t);
                let inner = ihw > 0.0
                    && irise > 0.0
                    && (u / ihw).powi(2) + (v / irise).powi(2) < 1.0 - 1e-9;
                if !inner {
                    let p = IVec3::new(col.x, a.y + y, col.z);
                    cells.push((p, pat.at(p)));
                }
            }
        }
        self.set_many(&cells);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{CheckOptions, IssueKind};

    fn block(name: &str) -> BlockId {
        BlockId::parse(name).unwrap()
    }

    fn at(w: &World, x: i32, y: i32, z: i32) -> String {
        w.get(IVec3::new(x, y, z)).name().to_string()
    }

    fn roof(w: &mut World, fp: IBox, kind: RoofKind) -> IBox {
        w.roof(fp, kind, "oak_stairs", "oak_slab", None).unwrap()
    }

    #[test]
    fn gable_roof_stairs_climb_towards_the_ridge() {
        let mut w = World::new();
        // 6 wide (z), 9 long (x): ridge along x, slopes climb across z.
        let b = roof(
            &mut w,
            IBox::new(IVec3::new(0, 10, 0), IVec3::new(8, 10, 5)),
            RoofKind::Gable,
        );
        assert!(at(&w, 4, 10, 0).contains("facing=south"));
        assert!(at(&w, 4, 10, 0).contains("half=bottom"));
        assert!(at(&w, 4, 10, 5).contains("facing=north"));
        assert!(at(&w, 4, 11, 1).contains("facing=south"));
        assert!(at(&w, 4, 12, 2).contains("facing=south"));
        assert!(at(&w, 4, 12, 3).contains("facing=north"));
        assert_eq!(b.max.y, 12);
        assert_eq!(b.min.y, 10);
    }

    #[test]
    fn gable_roof_ridge_along_z_when_z_is_longer() {
        let mut w = World::new();
        roof(
            &mut w,
            IBox::new(IVec3::new(0, 0, 0), IVec3::new(4, 0, 8)),
            RoofKind::Gable,
        );
        assert!(at(&w, 0, 0, 4).contains("facing=east"));
        assert!(at(&w, 4, 0, 4).contains("facing=west"));
    }

    #[test]
    fn roof_odd_width_has_ridge_slab() {
        let mut w = World::new();
        roof(
            &mut w,
            IBox::new(IVec3::new(0, 0, 0), IVec3::new(6, 0, 4)),
            RoofKind::Gable,
        );
        // Width 5: layers 0 and 1 are stairs, the ridge is a slab at layer 2.
        assert!(at(&w, 3, 2, 2).contains("oak_slab"));
        assert!(at(&w, 3, 2, 2).contains("type=bottom"));
        assert!(at(&w, 3, 1, 1).contains("oak_stairs"));
        assert!(w.get(IVec3::new(3, 3, 2)).is_air());
    }

    #[test]
    fn roof_even_width_closes_with_two_stairs() {
        let mut w = World::new();
        let b = roof(
            &mut w,
            IBox::new(IVec3::new(0, 0, 0), IVec3::new(6, 0, 3)),
            RoofKind::Gable,
        );
        assert_eq!(b.max.y, 1);
        assert!(at(&w, 3, 1, 1).contains("facing=south"));
        assert!(at(&w, 3, 1, 2).contains("facing=north"));
    }

    #[test]
    fn roof_one_wide_footprint_uses_slabs() {
        let mut w = World::new();
        let b = roof(
            &mut w,
            IBox::new(IVec3::new(0, 5, 0), IVec3::new(6, 5, 0)),
            RoofKind::Gable,
        );
        assert_eq!(b, IBox::new(IVec3::new(0, 5, 0), IVec3::new(6, 5, 0)));
        for x in 0..=6 {
            assert!(at(&w, x, 5, 0).contains("oak_slab"));
        }
        // The other kinds do not loop or panic on a single block.
        roof(
            &mut w,
            IBox::new(IVec3::new(20, 0, 20), IVec3::new(20, 0, 20)),
            RoofKind::Hip,
        );
        roof(
            &mut w,
            IBox::new(IVec3::new(30, 0, 30), IVec3::new(30, 0, 30)),
            RoofKind::Cone,
        );
        assert!(at(&w, 20, 0, 20).contains("oak_slab"));
        assert!(at(&w, 30, 0, 30).contains("oak_slab"));
    }

    #[test]
    fn hip_roof_four_slopes() {
        let mut w = World::new();
        roof(
            &mut w,
            IBox::new(IVec3::new(0, 0, 0), IVec3::new(8, 0, 6)),
            RoofKind::Hip,
        );
        assert!(at(&w, 4, 0, 0).contains("facing=south"));
        assert!(at(&w, 4, 0, 6).contains("facing=north"));
        assert!(at(&w, 0, 0, 3).contains("facing=east"));
        assert!(at(&w, 8, 0, 3).contains("facing=west"));
        assert!(
            at(&w, 0, 0, 0).contains("shape=outer"),
            "{}",
            at(&w, 0, 0, 0)
        );
        // Odd short side: a slab ridge along x.
        assert!(at(&w, 4, 3, 3).contains("oak_slab"));
    }

    #[test]
    fn cone_roof_rises_to_the_middle() {
        let mut w = World::new();
        let b = roof(
            &mut w,
            IBox::new(IVec3::new(0, 0, 0), IVec3::new(8, 0, 8)),
            RoofKind::Cone,
        );
        assert!(b.max.y >= 3);
        assert!(at(&w, 4, b.max.y, 4).contains("oak_slab"));
        assert!(at(&w, 4, 0, 0).contains("facing=south"));
        assert!(at(&w, 0, 0, 4).contains("facing=east"));
        // The square's corners are outside the circle.
        assert!(w.get(IVec3::new(0, 0, 0)).is_air());
    }

    #[test]
    fn gable_ends_are_closed_with_full_blocks() {
        let mut w = World::new();
        w.roof(
            IBox::new(IVec3::new(0, 0, 0), IVec3::new(6, 0, 4)),
            RoofKind::Gable,
            "oak_stairs",
            "oak_slab",
            Some("oak_planks"),
        )
        .unwrap();
        assert!(at(&w, 0, 0, 2).contains("oak_planks"));
        assert!(at(&w, 0, 1, 2).contains("oak_planks"));
        assert!(w.get(IVec3::new(3, 0, 2)).is_air(), "attic stays hollow");
    }

    #[test]
    fn roof_rejects_wrong_blocks_clearly() {
        let mut w = World::new();
        let fp = IBox::new(IVec3::ZERO, IVec3::new(4, 0, 4));
        let e = w.roof(fp, RoofKind::Gable, "oak_planks", "oak_slab", None);
        assert!(e.unwrap_err().to_string().contains("not a stairs block"));
        let e = w.roof(fp, RoofKind::Gable, "oak_stairs", "stone", None);
        assert!(e.unwrap_err().to_string().contains("not a slab block"));
        assert_eq!(w.total_blocks(), 0);
    }

    #[test]
    fn roof_has_no_floating_pieces_on_walls() {
        for kind in [RoofKind::Gable, RoofKind::Hip, RoofKind::Cone] {
            let mut w = World::new();
            w.fill_hollow(
                IBox::new(IVec3::new(0, 0, 0), IVec3::new(8, 4, 6)),
                &Pattern::Block(block("stone")),
            );
            w.roof(
                IBox::new(IVec3::new(0, 5, 0), IVec3::new(8, 5, 6)),
                kind,
                "oak_stairs",
                "oak_slab",
                None,
            )
            .unwrap();
            let opts = CheckOptions {
                floating: true,
                ground: None,
                gameplay: false,
                limit: 50,
                data_version: i32::MAX,
            };
            let r = w.check(w.bounds().unwrap(), &opts);
            assert!(
                r.issues.iter().all(|i| i.kind != IssueKind::Floating),
                "{kind:?}: {:?}",
                r.issues
            );
        }
    }

    #[test]
    fn arch_spans_both_pillars() {
        let mut w = World::new();
        let (a, b) = (IVec3::new(0, 5, 0), IVec3::new(8, 5, 0));
        w.arch(a, b, 4, 1, &Pattern::Block(block("stone_bricks")))
            .unwrap();
        assert!(!w.get(a).is_air());
        assert!(!w.get(b).is_air());
        assert!(!w.get(IVec3::new(4, 5 + 3, 0)).is_air());
        assert!(w.get(IVec3::new(4, 5, 0)).is_air());
        assert!(w.get(IVec3::new(4, 5 + 5, 0)).is_air());
        for y in 5..10 {
            for x in 0..=3 {
                assert_eq!(
                    w.get(IVec3::new(x, y, 0)),
                    w.get(IVec3::new(8 - x, y, 0)),
                    "{x},{y}"
                );
            }
        }
    }

    #[test]
    fn arch_rise_zero_is_lintel() {
        let mut w = World::new();
        w.arch(
            IVec3::new(0, 3, 0),
            IVec3::new(0, 3, 6),
            0,
            2,
            &Pattern::Block(block("stone")),
        )
        .unwrap();
        assert_eq!(w.total_blocks(), 7 * 2);
        for z in 0..=6 {
            assert!(!w.get(IVec3::new(0, 3, z)).is_air());
            assert!(!w.get(IVec3::new(0, 4, z)).is_air());
        }
    }

    #[test]
    fn arch_validates_input() {
        let mut w = World::new();
        let p = Pattern::Block(block("stone"));
        let (a, b) = (IVec3::new(0, 1, 0), IVec3::new(5, 1, 0));
        assert!(w.arch(a, IVec3::new(5, 2, 0), 3, 1, &p).is_err());
        assert!(w.arch(a, b, 3, 0, &p).is_err());
        assert!(w.arch(a, b, -1, 1, &p).is_err());
    }

    #[test]
    fn arch_is_deterministic() {
        let p = Pattern::Block(block("stone"));
        let build = || {
            let mut w = World::new();
            w.arch(IVec3::new(0, 0, 0), IVec3::new(0, 0, 11), 5, 2, &p)
                .unwrap();
            w.fingerprint()
        };
        assert_eq!(build(), build());
    }
}
