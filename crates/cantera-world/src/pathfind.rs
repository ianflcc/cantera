//! Roads that choose their own way: A* over the ground heights, limited by
//! a slope, optionally cutting into hills and bridging water.

use crate::block::BlockId;
use crate::pattern::Pattern;
use crate::terrain::{skip_set, Columns, NO_HEIGHT};
use crate::world::World;
use cantera_core::{CanteraError, Result};
use glam::{IVec2, IVec3};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Most cut depth a road may ask for.
pub const MAX_CUT: i32 = 8;
/// Most columns a road search may cover.
const MAX_COLUMNS: usize = 100_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaterMode {
    /// Water columns cannot be crossed.
    Avoid,
    /// The road crosses water on a flat deck at the water level.
    Bridge,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadRules {
    /// Most blocks the road may rise or fall per block of distance: `1.0`
    /// allows a one-block step between neighbours, `2.0` two, below `1.0`
    /// only flat ground.
    pub max_slope: f64,
    pub water: WaterMode,
    /// Most blocks the road may dig below the ground (`0..=MAX_CUT`).
    pub max_cut: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathError {
    /// No way from one end to the other under the rules.
    NoRoute,
    /// An end lies outside the built area.
    OutOfBounds,
}

impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PathError::NoRoute => f.write_str("no route"),
            PathError::OutOfBounds => f.write_str("an end of the road is outside the built area"),
        }
    }
}

/// Fixed-point cost of one block of distance.
const UNIT: u64 = 1000;
const DIAGONAL: u64 = 1414;

/// The cheapest way from column `from` to column `to` as `(x, road y, z)`
/// per column. `heights` are the ground tops of `cols` (`NO_HEIGHT` for
/// none) and `water` marks the columns whose top is a fluid (empty: none).
/// The road surface of a column is its height minus a cut of
/// `0..=max_cut`, and neighbours may differ by at most `max_slope` per
/// block. Ties break on column order, so the same input gives the same road.
pub fn find_path(
    heights: &[i32],
    water: &[bool],
    cols: Columns,
    from: IVec2,
    to: IVec2,
    rules: &RoadRules,
) -> std::result::Result<Vec<IVec3>, PathError> {
    assert_eq!(heights.len(), cols.len());
    let (start, goal) = match (cols.index(from.x, from.y), cols.index(to.x, to.y)) {
        (Some(a), Some(b)) => (a, b),
        _ => return Err(PathError::OutOfBounds),
    };
    let cut_levels = rules.max_cut.clamp(0, MAX_CUT) as usize + 1;
    let is_water = |i: usize| water.get(i).copied().unwrap_or(false);
    let walkable =
        |i: usize| heights[i] != NO_HEIGHT && (rules.water == WaterMode::Bridge || !is_water(i));
    if !walkable(start) || !walkable(goal) {
        return Err(PathError::NoRoute);
    }
    let goal_pos = cols.pos(goal);
    let heuristic = |i: usize| -> u64 {
        let (x, z) = cols.pos(i);
        let (dx, dz) = (
            (x as i64 - goal_pos.0 as i64).unsigned_abs(),
            (z as i64 - goal_pos.1 as i64).unsigned_abs(),
        );
        let (lo, hi) = (dx.min(dz), dx.max(dz));
        DIAGONAL * lo + UNIT * (hi - lo)
    };
    let key = |col: usize, cut: usize| (col * cut_levels + cut) as u64;
    let split = |k: u64| {
        (
            (k / cut_levels as u64) as usize,
            (k % cut_levels as u64) as usize,
        )
    };

    // State -> (cost so far, previous state).
    let mut best: FxHashMap<u64, (u64, u64)> = FxHashMap::default();
    let mut open: BinaryHeap<Reverse<(u64, u64, u64)>> = BinaryHeap::new();
    let first = key(start, 0);
    best.insert(first, (0, first));
    open.push(Reverse((heuristic(start), 0, first)));
    let mut reached = None;
    while let Some(Reverse((_, g, k))) = open.pop() {
        if best.get(&k).is_some_and(|&(cost, _)| cost < g) {
            continue;
        }
        let (col, cut) = split(k);
        if col == goal {
            reached = Some(k);
            break;
        }
        let (x, z) = cols.pos(col);
        let here = heights[col] - cut as i32;
        for dz in -1i32..=1 {
            for dx in -1i32..=1 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                let Some(next) = cols.index(x + dx, z + dz) else {
                    continue;
                };
                if !walkable(next) {
                    continue;
                }
                let diagonal = dx != 0 && dz != 0;
                let run = if diagonal {
                    std::f64::consts::SQRT_2
                } else {
                    1.0
                };
                let allowed = (rules.max_slope * run + 1e-9).floor() as i32;
                let wet = is_water(next);
                let top = if wet { 1 } else { cut_levels };
                for next_cut in 0..top {
                    let there = heights[next] - next_cut as i32;
                    let step = (there - here).abs();
                    if step > allowed {
                        continue;
                    }
                    let slope = step as f64 / rules.max_slope.max(1.0);
                    let cost = if diagonal { DIAGONAL } else { UNIT }
                        + (2.0 * UNIT as f64 * slope * slope).round() as u64
                        + 600 * next_cut as u64
                        + if wet { 500 } else { 0 };
                    let (ng, nk) = (g + cost, key(next, next_cut));
                    if best.get(&nk).is_none_or(|&(old, _)| ng < old) {
                        best.insert(nk, (ng, k));
                        open.push(Reverse((ng + heuristic(next), ng, nk)));
                    }
                }
            }
        }
    }
    let Some(mut k) = reached else {
        return Err(PathError::NoRoute);
    };
    let mut path = Vec::new();
    loop {
        let (col, cut) = split(k);
        let (x, z) = cols.pos(col);
        path.push(IVec3::new(x, heights[col] - cut as i32, z));
        let prev = best[&k].1;
        if prev == k {
            break;
        }
        k = prev;
    }
    path.reverse();
    Ok(path)
}

/// A smart road's ordered centerline and all block writes, including cuts.
pub struct RoadPlan {
    pub path: Vec<IVec3>,
    pub blocks: Vec<(IVec3, BlockId)>,
}

impl World {
    /// A road from column `from` to column `to` (`x`, `z`) that follows the
    /// ground as `rules` allow: it picks the way with A*, lays `pat` on the
    /// surface, puts `slab` before every one-block rise, digs up to
    /// `rules.max_cut` blocks into hills and, with [`WaterMode::Bridge`],
    /// decks over water. Returns the centre line as `(x, y, z)`.
    #[allow(clippy::too_many_arguments)]
    pub fn road_smart(
        &mut self,
        from: IVec2,
        to: IVec2,
        width: i32,
        pat: &Pattern,
        slab: Option<&Pattern>,
        rules: &RoadRules,
        ignore: &[BlockId],
    ) -> Result<Vec<IVec3>> {
        let plan = self.plan_smart_road(from, to, width, pat, slab, rules, ignore)?;
        self.set_many(&plan.blocks);
        Ok(plan.path)
    }

    /// Compute the same route and block writes as `road_smart` without
    /// altering the world, including writes that reuse the existing block.
    #[allow(clippy::too_many_arguments)]
    pub fn plan_smart_road(
        &self,
        from: IVec2,
        to: IVec2,
        width: i32,
        pat: &Pattern,
        slab: Option<&Pattern>,
        rules: &RoadRules,
        ignore: &[BlockId],
    ) -> Result<RoadPlan> {
        let fail = |msg: String| CanteraError::InvalidArgument(format!("road: {msg}"));
        if !rules.max_slope.is_finite() || rules.max_slope <= 0.0 {
            return Err(fail("max_slope must be a number above 0".into()));
        }
        if !(0..=MAX_CUT).contains(&rules.max_cut) {
            return Err(fail(format!("max_cut must be between 0 and {MAX_CUT}")));
        }
        let Some(bounds) = self.bounds() else {
            return Err(fail(
                "the world is empty, there is no ground to follow".into(),
            ));
        };
        let size = bounds.size();
        let cols = Columns {
            x0: bounds.min.x,
            z0: bounds.min.z,
            nx: size.x as usize,
            nz: size.z as usize,
        };
        if cols.nx.saturating_mul(cols.nz) > MAX_COLUMNS {
            return Err(fail(format!(
                "the built area is {}x{} columns; smart roads cover at most {MAX_COLUMNS}",
                cols.nx, cols.nz
            )));
        }
        let skip = skip_set(ignore);
        let heights = self.column_tops(cols, bounds.min.y, bounds.max.y, &skip);
        let mut fluid: FxHashMap<BlockId, bool> = FxHashMap::default();
        let water: Vec<bool> = heights
            .iter()
            .enumerate()
            .map(|(k, &h)| {
                if h == NO_HEIGHT {
                    return false;
                }
                let (x, z) = cols.pos(k);
                let id = self.get(IVec3::new(x, h, z));
                *fluid.entry(id).or_insert_with(|| {
                    let name = id.name();
                    let name = name.strip_prefix("minecraft:").unwrap_or(&name);
                    name.starts_with("water") || name.starts_with("lava")
                })
            })
            .collect();
        let path = find_path(&heights, &water, cols, from, to, rules).map_err(|e| match e {
            PathError::NoRoute => fail(format!(
                "no route from ({}, {}) to ({}, {}) with max_slope={}, max_cut={} and {}; try a bigger max_slope or max_cut{}",
                from.x,
                from.y,
                to.x,
                to.y,
                rules.max_slope,
                rules.max_cut,
                if rules.water == WaterMode::Bridge { "bridges" } else { "no bridges" },
                if rules.water == WaterMode::Avoid { ", or bridge=True" } else { "" }
            )),
            PathError::OutOfBounds => fail(format!(
                "({}, {}) or ({}, {}) is outside the built area x {}..{}, z {}..{}",
                from.x, from.y, to.x, to.y, bounds.min.x, bounds.max.x, bounds.min.z, bounds.max.z
            )),
        })?;

        // Columns of the road: a disc around every centre column; a column
        // belongs to the first centre that reaches it.
        let r = (width.max(1) as f64 - 1.0) / 2.0;
        let reach = r.ceil() as i32;
        let mut owner: FxHashMap<(i32, i32), usize> = FxHashMap::default();
        for (i, c) in path.iter().enumerate() {
            for dz in -reach..=reach {
                for dx in -reach..=reach {
                    if ((dx * dx + dz * dz) as f64) <= r * r + 0.25 {
                        owner.entry((c.x + dx, c.z + dz)).or_insert(i);
                    }
                }
            }
        }
        let mut columns: Vec<((i32, i32), usize)> = owner.into_iter().collect();
        columns.sort_unstable();

        let mut surface: FxHashMap<(i32, i32), i32> = FxHashMap::default();
        let mut cells: Vec<(IVec3, BlockId)> = Vec::new();
        let mut cleared: Vec<IVec3> = Vec::new();
        for &((x, z), i) in &columns {
            let Some(k) = cols.index(x, z) else { continue };
            let h = heights[k];
            if h == NO_HEIGHT || (water[k] && rules.water == WaterMode::Avoid) {
                continue;
            }
            let centre = path[i];
            let y = if (x, z) == (centre.x, centre.z) {
                centre.y
            } else if water[k] {
                h
            } else {
                let y = h.clamp(centre.y - 1, centre.y + 1);
                y.max(h - rules.max_cut)
            };
            surface.insert((x, z), y);
            // Fill under a raised road so it does not float, dig above a
            // lowered one.
            for fy in (h + 1)..=y {
                let p = IVec3::new(x, fy, z);
                cells.push((p, pat.at(p)));
            }
            let p = IVec3::new(x, y, z);
            cells.push((p, pat.at(p)));
            for cy in (y + 1)..=h {
                cleared.push(IVec3::new(x, cy, z));
            }
        }
        let cleared_set: FxHashSet<IVec3> = cleared.iter().copied().collect();
        if let Some(slab) = slab {
            for (&(x, z), &y) in &surface {
                let rises = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .any(|(dx, dz)| surface.get(&(x + dx, z + dz)) == Some(&(y + 1)));
                if !rises {
                    continue;
                }
                let above = IVec3::new(x, y + 1, z);
                if cleared_set.contains(&above) || self.get(above).is_air() {
                    cells.push((above, slab.at(above)));
                }
            }
        }
        // Road and slabs go first so dedup_by_key keeps them over digging.
        let mut all = cells;
        all.extend(cleared.into_iter().map(|p| (p, BlockId::AIR)));
        all.sort_by_key(|(p, _)| (p.x, p.y, p.z));
        all.dedup_by_key(|(p, _)| *p);
        Ok(RoadPlan { path, blocks: all })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str) -> BlockId {
        BlockId::parse(name).unwrap()
    }

    fn rules() -> RoadRules {
        RoadRules {
            max_slope: 1.0,
            water: WaterMode::Avoid,
            max_cut: 0,
        }
    }

    fn grid(nx: usize, nz: usize) -> Columns {
        Columns {
            x0: 0,
            z0: 0,
            nx,
            nz,
        }
    }

    /// Heights from a closure of (x, z).
    fn heights(c: Columns, f: impl Fn(i32, i32) -> i32) -> Vec<i32> {
        (0..c.len())
            .map(|k| {
                let (x, z) = c.pos(k);
                f(x, z)
            })
            .collect()
    }

    #[test]
    fn flat_terrain_gives_straight_path() {
        let c = grid(20, 20);
        let h = heights(c, |_, _| 5);
        let p = find_path(&h, &[], c, IVec2::new(0, 3), IVec2::new(15, 3), &rules()).unwrap();
        assert_eq!(p.len(), 16);
        assert!(p.iter().all(|q| q.z == 3 && q.y == 5));
        assert_eq!(p[0].x, 0);
        assert_eq!(p[15].x, 15);
    }

    #[test]
    fn avoids_steep_hill_when_detour_exists() {
        let c = grid(30, 30);
        // A 3-high wall across x=10 with a gap at z=25.
        let h = heights(c, |x, z| if x == 10 && z != 25 { 8 } else { 5 });
        let p = find_path(&h, &[], c, IVec2::new(2, 5), IVec2::new(20, 5), &rules()).unwrap();
        assert!(
            p.iter().any(|q| q.x == 10 && q.z == 25),
            "goes through the gap"
        );
        assert!(p.iter().all(|q| !(q.x == 10 && q.z != 25)));
        for w in p.windows(2) {
            assert!((w[1].y - w[0].y).abs() <= 1);
        }
    }

    #[test]
    fn no_route_over_cliff_returns_error() {
        let c = grid(20, 20);
        // A full-width cliff of 6 blocks at x=10.
        let h = heights(c, |x, _| if x >= 10 { 11 } else { 5 });
        let e = find_path(&h, &[], c, IVec2::new(2, 5), IVec2::new(18, 5), &rules());
        assert_eq!(e, Err(PathError::NoRoute));
        // Cutting 8 into it does not help at a 6 block cliff with slope 1
        // and cut 4...
        let r = RoadRules {
            max_cut: 4,
            ..rules()
        };
        assert_eq!(
            find_path(&h, &[], c, IVec2::new(2, 5), IVec2::new(18, 5), &r),
            Err(PathError::NoRoute)
        );
        // ...but a 5 block cliff with a 4 block cut is a 1 block step.
        let h2 = heights(c, |x, _| if x >= 10 { 10 } else { 5 });
        assert!(find_path(&h2, &[], c, IVec2::new(2, 5), IVec2::new(18, 5), &r).is_ok());
    }

    #[test]
    fn no_ground_and_out_of_bounds_are_errors() {
        let c = grid(10, 10);
        let h = heights(c, |_, _| NO_HEIGHT);
        assert_eq!(
            find_path(&h, &[], c, IVec2::new(0, 0), IVec2::new(5, 5), &rules()),
            Err(PathError::NoRoute)
        );
        let h = heights(c, |_, _| 3);
        assert_eq!(
            find_path(&h, &[], c, IVec2::new(0, 0), IVec2::new(50, 5), &rules()),
            Err(PathError::OutOfBounds)
        );
    }

    #[test]
    fn same_inputs_same_path() {
        let c = grid(40, 40);
        let h = heights(c, |x, z| 5 + ((x * 7 + z * 13) % 3));
        let r = RoadRules {
            max_slope: 2.0,
            ..rules()
        };
        let a = find_path(&h, &[], c, IVec2::new(1, 1), IVec2::new(38, 37), &r).unwrap();
        let b = find_path(&h, &[], c, IVec2::new(1, 1), IVec2::new(38, 37), &r).unwrap();
        assert_eq!(a, b);
        // Symmetric terrain has many equal-cost ways; still the same one.
        let flat = heights(c, |_, _| 4);
        let p = find_path(&flat, &[], c, IVec2::new(0, 0), IVec2::new(9, 9), &rules()).unwrap();
        let q = find_path(&flat, &[], c, IVec2::new(0, 0), IVec2::new(9, 9), &rules()).unwrap();
        assert_eq!(p, q);
        assert_eq!(p.len(), 10);
    }

    #[test]
    fn water_is_avoided_or_bridged() {
        let c = grid(30, 10);
        let h = heights(c, |_, _| 5);
        let wet: Vec<bool> = (0..c.len()).map(|k| c.pos(k).0 == 15).collect();
        let avoid = find_path(&h, &wet, c, IVec2::new(2, 5), IVec2::new(25, 5), &rules());
        assert_eq!(avoid, Err(PathError::NoRoute));
        let bridge = RoadRules {
            water: WaterMode::Bridge,
            ..rules()
        };
        let p = find_path(&h, &wet, c, IVec2::new(2, 5), IVec2::new(25, 5), &bridge).unwrap();
        assert!(p.iter().any(|q| q.x == 15));
    }

    /// A 40x20 grass field with a stone block on top: ground at y=0 of
    /// `high` blocks.
    fn land(f: impl Fn(i32, i32) -> i32) -> World {
        let mut w = World::new();
        for x in 0..40 {
            for z in 0..20 {
                for y in 0..=f(x, z) {
                    w.set(IVec3::new(x, y, z), block("dirt"));
                }
                w.set(IVec3::new(x, f(x, z), z), block("grass_block"));
            }
        }
        w
    }

    fn road(
        w: &mut World,
        from: (i32, i32),
        to: (i32, i32),
        rules: &RoadRules,
    ) -> Result<Vec<IVec3>> {
        w.road_smart(
            IVec2::new(from.0, from.1),
            IVec2::new(to.0, to.1),
            1,
            &Pattern::Block(block("gravel")),
            Some(&Pattern::Block(block("stone_slab"))),
            rules,
            &[],
        )
    }

    #[test]
    fn road_smart_places_slab_on_one_block_rise() {
        // Flat at 3 up to x=19, then a plateau at 4.
        let mut w = land(|x, _| if x >= 20 { 4 } else { 3 });
        let p = road(&mut w, (2, 10), (35, 10), &rules()).unwrap();
        assert_eq!(p.first().unwrap().y, 3);
        assert_eq!(p.last().unwrap().y, 4);
        assert_eq!(w.get(IVec3::new(5, 3, 10)), block("gravel"));
        assert_eq!(w.get(IVec3::new(30, 4, 10)), block("gravel"));
        // The step is at x=19 -> 20: a slab on the low side.
        assert_eq!(w.get(IVec3::new(19, 4, 10)), block("stone_slab"));
        assert!(w.get(IVec3::new(5, 4, 10)).is_air());
    }

    #[test]
    fn road_smart_bridges_water_when_enabled() {
        let mut w = land(|_, _| 3);
        for x in 15..=17 {
            for z in 0..20 {
                w.set(IVec3::new(x, 3, z), block("water"));
            }
        }
        let e = road(&mut w, (2, 10), (35, 10), &rules());
        assert!(e.unwrap_err().to_string().contains("bridge=True"));
        let bridge = RoadRules {
            water: WaterMode::Bridge,
            ..rules()
        };
        road(&mut w, (2, 10), (35, 10), &bridge).unwrap();
        for x in 15..=17 {
            assert_eq!(w.get(IVec3::new(x, 3, 10)), block("gravel"), "{x}");
        }
    }

    #[test]
    fn road_smart_cuts_into_hill_up_to_max_cut() {
        // A ridge 3 blocks high across the field: slope 1 and cut 2 cross it.
        let mut w = land(|x, _| if (18..=22).contains(&x) { 6 } else { 3 });
        let none = road(&mut w, (2, 10), (35, 10), &rules());
        assert!(none.is_err());
        let cut = RoadRules {
            max_cut: 2,
            ..rules()
        };
        let p = road(&mut w, (2, 10), (35, 10), &cut).unwrap();
        // The road went over the ridge lower than its top, with air above.
        let top = p.iter().find(|q| q.x == 20).unwrap();
        assert!(top.y < 6 && top.y >= 4, "{top:?}");
        assert!(w.get(IVec3::new(20, top.y + 1, top.z)).is_air());
        assert!(w.get(IVec3::new(20, 6, top.z)).is_air());
    }

    #[test]
    fn road_smart_wide_road_is_one_piece_and_validates() {
        let mut w = land(|_, _| 3);
        let p = w
            .road_smart(
                IVec2::new(2, 10),
                IVec2::new(30, 10),
                5,
                &Pattern::Block(block("gravel")),
                None,
                &rules(),
                &[],
            )
            .unwrap();
        assert_eq!(p.len(), 29);
        for z in 8..=12 {
            assert_eq!(w.get(IVec3::new(15, 3, z)), block("gravel"));
        }
        assert!(w.get(IVec3::new(15, 3, 13)) != block("gravel"));
        let bad = RoadRules {
            max_slope: 0.0,
            ..rules()
        };
        assert!(road(&mut w, (2, 10), (30, 10), &bad).is_err());
        let out = road(&mut w, (2, 10), (300, 10), &rules());
        assert!(out
            .unwrap_err()
            .to_string()
            .contains("outside the built area"));
        let mut empty = World::new();
        assert!(road(&mut empty, (0, 0), (1, 1), &rules()).is_err());
    }
}
