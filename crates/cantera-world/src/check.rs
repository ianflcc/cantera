//! Build validation: the mistakes that look fine in a picture but break in
//! the game. Every issue has exact coordinates, so an agent can go and fix it.

use crate::block::BlockId;
use crate::geom::{local, IBox};
use crate::section::Section;
use crate::terrain::skip_set;
use crate::world::World;
use cantera_core::blockstate::{base_id, properties};
use cantera_core::registry::BlockRegistry;
use cantera_core::version::find;
use glam::IVec3;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IssueKind {
    /// A torch, plant, carpet, rail... with nothing to hold it.
    Unsupported,
    /// A door half with no other half, or hanging in the air.
    BrokenDoor,
    /// A bed with a missing head or foot.
    BrokenBed,
    /// A tall plant with a missing half.
    BrokenPlant,
    /// Water or lava with air under it or beside it.
    LooseFluid,
    /// Gravity-affected block (sand, gravel, concrete powder, anvil, scaffolding) with nothing to hold it.
    FallingBlock,
    /// A group of blocks that does not touch the ground layer.
    Floating,
    /// A block that does not exist in the target Minecraft version.
    TooNew,
}

impl IssueKind {
    pub fn name(self) -> &'static str {
        match self {
            IssueKind::Unsupported => "unsupported",
            IssueKind::BrokenDoor => "broken_door",
            IssueKind::BrokenBed => "broken_bed",
            IssueKind::BrokenPlant => "broken_plant",
            IssueKind::LooseFluid => "loose_fluid",
            IssueKind::FallingBlock => "falling_block",
            IssueKind::Floating => "floating",
            IssueKind::TooNew => "too_new",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Issue {
    pub kind: IssueKind,
    pub pos: Option<IVec3>,
    pub block: Option<BlockId>,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct CheckOptions {
    /// Look for structures that do not touch the ground layer.
    pub floating: bool,
    /// `y` of the ground layer; default the lowest block of the region.
    pub ground: Option<i32>,
    /// Most issues listed per kind (the totals still count them all).
    pub limit: usize,
    /// Data version of the target Minecraft, for blocks too new for it.
    pub data_version: i32,
}

#[derive(Clone, Debug, Default)]
pub struct CheckReport {
    /// Sorted by kind, then position, at most `limit` of each kind.
    pub issues: Vec<Issue>,
    /// How many there are of each kind (all of them, not only the listed).
    pub totals: Vec<(IssueKind, usize)>,
    /// Checks that were skipped and why.
    pub notes: Vec<String>,
}

/// Most cells the floating check will flood (two bit sets of this many bits).
const FLOAT_LIMIT: u64 = 1 << 29;

enum Rule {
    /// Needs a supporting block below.
    Floor,
    /// Needs a supporting block at this offset.
    Attached(IVec3),
    /// Needs a supporting block above.
    Hanging,
    Door {
        upper: bool,
    },
    Bed {
        head: bool,
        /// From this half to the other one.
        to_other: IVec3,
    },
    Tall {
        upper: bool,
    },
    Fluid,
    /// Gravity-affected block (sand, gravel, concrete powder, anvil, dragon egg).
    Falling,
    /// Scaffolding: needs solid support below or adjacent scaffolding.
    Scaffolding,
}

fn dir(name: &str) -> Option<IVec3> {
    Some(match name {
        "north" => IVec3::new(0, 0, -1),
        "south" => IVec3::new(0, 0, 1),
        "east" => IVec3::new(1, 0, 0),
        "west" => IVec3::new(-1, 0, 0),
        _ => return None,
    })
}

const FLOOR_PLANTS: &[&str] = &[
    "short_grass",
    "grass",
    "fern",
    "dead_bush",
    "dandelion",
    "poppy",
    "blue_orchid",
    "allium",
    "azure_bluet",
    "red_tulip",
    "orange_tulip",
    "white_tulip",
    "pink_tulip",
    "oxeye_daisy",
    "cornflower",
    "lily_of_the_valley",
    "wither_rose",
    "red_mushroom",
    "brown_mushroom",
    "sweet_berry_bush",
];

const TALL_PLANTS: &[&str] = &[
    "tall_grass",
    "large_fern",
    "sunflower",
    "lilac",
    "rose_bush",
    "peony",
    "pitcher_plant",
];

/// What a block needs, from its name and state.
fn rule_of(full: &str) -> Option<Rule> {
    let base = base_id(full)
        .strip_prefix("minecraft:")
        .unwrap_or(base_id(full));
    let props = properties(full);
    let prop = |k: &str| props.get(k).map(String::as_str);
    let facing = prop("facing").and_then(dir);
    if base == "water" || base == "lava" {
        return Some(Rule::Fluid);
    }
    if base.ends_with("_door") {
        return Some(Rule::Door {
            upper: prop("half") == Some("upper"),
        });
    }
    if base.ends_with("_bed") {
        let to_other = facing?;
        let head = prop("part") == Some("head");
        return Some(Rule::Bed {
            head,
            to_other: if head { -to_other } else { to_other },
        });
    }
    if TALL_PLANTS.contains(&base) {
        return Some(Rule::Tall {
            upper: prop("half") == Some("upper"),
        });
    }
    if matches!(
        base,
        "wall_torch" | "soul_wall_torch" | "redstone_wall_torch"
    ) || base.ends_with("_wall_sign")
        || base.ends_with("_wall_banner")
        || base == "ladder"
    {
        return facing.map(|f| Rule::Attached(-f));
    }
    if base.ends_with("_button") || base == "lever" {
        return match prop("face") {
            Some("floor") => Some(Rule::Floor),
            Some("ceiling") => Some(Rule::Hanging),
            _ => facing.map(|f| Rule::Attached(-f)),
        };
    }
    if matches!(base, "lantern" | "soul_lantern") {
        return Some(if prop("hanging") == Some("true") {
            Rule::Hanging
        } else {
            Rule::Floor
        });
    }
    if matches!(
        base,
        "sand"
            | "red_sand"
            | "gravel"
            | "suspicious_sand"
            | "suspicious_gravel"
            | "anvil"
            | "chipped_anvil"
            | "damaged_anvil"
            | "dragon_egg"
    ) || base.ends_with("_concrete_powder")
    {
        return Some(Rule::Falling);
    }
    if base == "scaffolding" {
        return Some(Rule::Scaffolding);
    }
    let floor = matches!(
        base,
        "torch"
            | "soul_torch"
            | "redstone_torch"
            | "redstone_wire"
            | "repeater"
            | "comparator"
            | "flower_pot"
            | "candle"
            | "rail"
            | "powered_rail"
            | "detector_rail"
            | "activator_rail"
    ) || base.ends_with("_carpet")
        || base.ends_with("_pressure_plate")
        || base.ends_with("_candle")
        || base.ends_with("_sapling")
        || (base.ends_with("_sign")
            && !base.ends_with("_wall_sign")
            && !base.ends_with("_hanging_sign"))
        || (base.ends_with("_banner") && !base.ends_with("_wall_banner"))
        || FLOOR_PLANTS.contains(&base);
    floor.then_some(Rule::Floor)
}

struct Ctx<'a> {
    world: &'a World,
    rules: FxHashMap<BlockId, Rule>,
    air: FxHashSet<BlockId>,
}

impl Ctx<'_> {
    fn name(&self, p: IVec3) -> std::sync::Arc<str> {
        self.world.get(p).name()
    }

    /// Something to stand on, hang from or lean against: a block that is not
    /// air, fluid or one of the blocks that need support themselves.
    fn holds(&self, p: IVec3) -> bool {
        let b = self.world.get(p);
        !self.air.contains(&b)
            && !matches!(
                self.rules.get(&b),
                Some(
                    Rule::Floor
                        | Rule::Attached(_)
                        | Rule::Hanging
                        | Rule::Tall { .. }
                        | Rule::Fluid
                )
            )
    }

    fn is_air(&self, p: IVec3) -> bool {
        self.air.contains(&self.world.get(p))
    }

    /// `p` holds a block of the same kind as `like` and `key=value` in its state.
    fn same_with(&self, p: IVec3, like: &str, key: &str, value: &str) -> bool {
        let there = self.name(p);
        base_id(&there) == base_id(like)
            && properties(&there).get(key).map(String::as_str) == Some(value)
    }

    fn check(&self, p: IVec3, id: BlockId) -> Option<Issue> {
        let rule = self.rules.get(&id)?;
        let name = id.name();
        let short = name.strip_prefix("minecraft:").unwrap_or(&name).to_string();
        let issue = |kind, why: String| {
            Some(Issue {
                kind,
                pos: Some(p),
                block: Some(id),
                message: format!("{short} at ({}, {}, {}) {why}", p.x, p.y, p.z),
            })
        };
        let below = p - IVec3::Y;
        let above = p + IVec3::Y;
        match rule {
            Rule::Floor if !self.holds(below) => {
                issue(IssueKind::Unsupported, "has nothing solid under it".into())
            }
            Rule::Hanging if !self.holds(above) => issue(
                IssueKind::Unsupported,
                "has nothing solid above it to hang from".into(),
            ),
            Rule::Attached(off) if !self.holds(p + *off) => issue(
                IssueKind::Unsupported,
                format!(
                    "is attached to ({}, {}, {}), which is empty",
                    (p + *off).x,
                    (p + *off).y,
                    (p + *off).z
                ),
            ),
            Rule::Door { upper: false } => {
                if !self.holds(below) {
                    issue(IssueKind::BrokenDoor, "has nothing solid under it".into())
                } else if !self.same_with(above, &name, "half", "upper") {
                    issue(IssueKind::BrokenDoor, "has no upper half above it".into())
                } else {
                    None
                }
            }
            Rule::Door { upper: true } if !self.same_with(below, &name, "half", "lower") => {
                issue(IssueKind::BrokenDoor, "has no lower half under it".into())
            }
            Rule::Bed { head, to_other } => {
                let other = p + *to_other;
                let wanted = if *head { "foot" } else { "head" };
                if self.same_with(other, &name, "part", wanted) {
                    None
                } else {
                    issue(
                        IssueKind::BrokenBed,
                        format!("has no {wanted} at ({}, {}, {})", other.x, other.y, other.z),
                    )
                }
            }
            Rule::Tall { upper: false } => {
                if !self.holds(below) {
                    issue(IssueKind::BrokenPlant, "has nothing solid under it".into())
                } else if !self.same_with(above, &name, "half", "upper") {
                    issue(IssueKind::BrokenPlant, "has no upper half above it".into())
                } else {
                    None
                }
            }
            Rule::Tall { upper: true } if !self.same_with(below, &name, "half", "lower") => {
                issue(IssueKind::BrokenPlant, "has no lower half under it".into())
            }
            Rule::Fluid => {
                let open = [
                    below,
                    p + IVec3::X,
                    p - IVec3::X,
                    p + IVec3::Z,
                    p - IVec3::Z,
                ]
                .into_iter()
                .find(|&n| self.is_air(n));
                open.and_then(|n| {
                    issue(
                        IssueKind::LooseFluid,
                        format!("can flow out: there is air at ({}, {}, {})", n.x, n.y, n.z),
                    )
                })
            }
            Rule::Falling if !self.holds(below) => issue(
                IssueKind::FallingBlock,
                "will fall: nothing solid under it".into(),
            ),
            Rule::Scaffolding if !self.holds(below) => {
                let bridged = [
                    p + IVec3::X,
                    p - IVec3::X,
                    p + IVec3::Z,
                    p - IVec3::Z,
                ]
                .into_iter()
                .any(|n| base_id(&self.name(n)) == "minecraft:scaffolding");
                if bridged {
                    None
                } else {
                    issue(
                        IssueKind::FallingBlock,
                        "will fall: nothing solid under it or adjacent scaffolding".into(),
                    )
                }
            }
            _ => None,
        }
    }
}

impl Ctx<'_> {
    /// The issues of the cells of section `key`, inside `clip` if given.
    fn section(&self, key: IVec3, clip: Option<IBox>) -> Vec<Issue> {
        let mut found = Vec::new();
        let Some(s) = self.world.sections.get(&key) else {
            return found;
        };
        let relevant = match &**s {
            Section::Uniform(b) => self.rules.contains_key(b),
            Section::Paletted { palette, .. } => palette.iter().any(|b| self.rules.contains_key(b)),
        };
        if !relevant {
            return found;
        }
        let whole = IBox::of_section(key);
        let Some(r) = clip.map_or(Some(whole), |c| whole.intersect(&c)) else {
            return found;
        };
        for y in r.min.y..=r.max.y {
            for z in r.min.z..=r.max.z {
                for x in r.min.x..=r.max.x {
                    let p = IVec3::new(x, y, z);
                    if let Some(issue) = self.check(p, s.get(local(p))) {
                        found.push(issue);
                    }
                }
            }
        }
        found
    }
}

fn rules(ids: impl IntoIterator<Item = BlockId>) -> FxHashMap<BlockId, Rule> {
    ids.into_iter()
        .filter_map(|b| rule_of(&b.name()).map(|r| (b, r)))
        .collect()
}

impl World {
    /// Looks for the mistakes listed in [`IssueKind`] inside `region`:
    /// [`World::check_sections`], [`World::check_too_new`] and
    /// [`World::check_floating`] over that region, sorted and capped.
    pub fn check(&self, region: IBox, opts: &CheckOptions) -> CheckReport {
        let mut report = CheckReport::default();
        let counts = self.counts();
        if counts.is_empty() {
            report.notes.push("the world is empty".into());
            return report;
        }
        let ctx = Ctx {
            world: self,
            rules: rules(counts.iter().map(|(b, _)| *b)),
            air: skip_set(&[]),
        };
        let mut issues: Vec<Issue> = Vec::new();
        if !ctx.rules.is_empty() {
            issues.extend(
                self.keys_in(region)
                    .par_iter()
                    .flat_map_iter(|&key| ctx.section(key, Some(region)))
                    .collect::<Vec<_>>(),
            );
        }
        issues.extend(self.too_new(region, opts, &counts));
        if opts.floating {
            match self.check_floating(region, opts, &AtomicBool::new(false)) {
                Some(Ok(found)) => issues.extend(found),
                Some(Err(note)) => report.notes.push(note),
                None => unreachable!("nothing cancels it"),
            }
        }

        issues.sort_by_key(|i| {
            let p = i.pos.map_or((0, 0, 0), |p| (p.x, p.y, p.z));
            (i.kind, p)
        });
        let mut totals: FxHashMap<IssueKind, usize> = FxHashMap::default();
        let mut listed: FxHashMap<IssueKind, usize> = FxHashMap::default();
        for i in issues {
            *totals.entry(i.kind).or_default() += 1;
            let n = listed.entry(i.kind).or_default();
            if *n < opts.limit {
                *n += 1;
                report.issues.push(i);
            }
        }
        report.totals = totals.into_iter().collect();
        report.totals.sort();
        report
    }

    /// The per-block issues (support, doors, beds, plants, fluids) of each
    /// section in `keys`, one entry per key in the same order; a key with
    /// no section gets none. A block's issue depends only on its section
    /// and the 6 next to it, so after an edit re-checking the touched
    /// sections and their neighbours brings a cache up to date.
    pub fn check_sections(&self, keys: &[IVec3], _opts: &CheckOptions) -> Vec<(IVec3, Vec<Issue>)> {
        let mut ids: FxHashSet<BlockId> = FxHashSet::default();
        for &k in keys {
            for d in [
                IVec3::ZERO,
                IVec3::X,
                -IVec3::X,
                IVec3::Y,
                -IVec3::Y,
                IVec3::Z,
                -IVec3::Z,
            ] {
                match self.sections.get(&(k + d)).map(|s| &**s) {
                    Some(Section::Uniform(b)) => {
                        ids.insert(*b);
                    }
                    Some(Section::Paletted { palette, .. }) => ids.extend(palette),
                    None => {}
                }
            }
        }
        let ctx = Ctx {
            world: self,
            rules: rules(ids),
            air: skip_set(&[]),
        };
        keys.par_iter()
            .map(|&k| (k, ctx.section(k, None)))
            .collect()
    }

    /// The blocks that do not exist in the target version, each at the
    /// first place it appears.
    pub fn check_too_new(&self, opts: &CheckOptions) -> Vec<Issue> {
        match self.bounds() {
            Some(b) => self.too_new(b, opts, &self.counts()),
            None => Vec::new(),
        }
    }

    fn too_new(&self, region: IBox, opts: &CheckOptions, counts: &[(BlockId, u64)]) -> Vec<Issue> {
        let mut issues = Vec::new();
        for (id, _) in counts {
            let name = id.name();
            let Some(info) = BlockRegistry::bundled().get(&name) else {
                continue;
            };
            if find(&info.added).is_ok_and(|v| v.data_version > opts.data_version) {
                let first = self.find(region, *id).first().copied();
                if first.is_some() {
                    issues.push(Issue {
                        kind: IssueKind::TooNew,
                        pos: first,
                        block: Some(*id),
                        message: format!(
                            "{} was added in Minecraft {}, after the target version",
                            base_id(&name),
                            info.added
                        ),
                    });
                }
            }
        }
        issues
    }

    /// Groups of solid blocks in `region` that do not touch the ground
    /// layer (`opts.ground`), even diagonally. `None` once `cancel` is
    /// set; `Err` with a note when the region is too big to flood.
    pub fn check_floating(
        &self,
        region: IBox,
        opts: &CheckOptions,
        cancel: &AtomicBool,
    ) -> Option<Result<Vec<Issue>, String>> {
        let stop = || cancel.load(Ordering::Relaxed);
        if stop() {
            return None;
        }
        let size = region.size();
        let (nx, ny, nz) = (size.x as usize, size.y as usize, size.z as usize);
        let cells = nx as u64 * ny as u64 * nz as u64;
        if cells > FLOAT_LIMIT {
            return Some(Err(format!(
                "floating: skipped, the region has {cells} cells (the limit is {FLOAT_LIMIT}); pass region= to check a part, or floating=False"
            )));
        }
        let at = |x: usize, y: usize, z: usize| (x * ny + y) * nz + z;
        let words = (cells as usize).div_ceil(64);
        let mut solid = vec![0u64; words];
        let set = |bits: &mut [u64], i: usize| bits[i / 64] |= 1 << (i % 64);
        let get = |bits: &[u64], i: usize| bits[i / 64] >> (i % 64) & 1 == 1;
        let is_solid: FxHashMap<BlockId, bool> = self
            .counts()
            .iter()
            .map(|(b, _)| (*b, !matches!(rule_of(&b.name()), Some(Rule::Fluid))))
            .collect();
        let mut cell_ids = [BlockId::AIR; 4096];
        for key in self.keys_in(region) {
            if stop() {
                return None;
            }
            let kind = self.read_section(key, &mut cell_ids);
            let Some(r) = IBox::of_section(key).intersect(&region) else {
                continue;
            };
            for x in r.min.x..=r.max.x {
                for y in r.min.y..=r.max.y {
                    for z in r.min.z..=r.max.z {
                        let p = IVec3::new(x, y, z);
                        let id = match kind {
                            crate::world::SectionKind::Missing => continue,
                            crate::world::SectionKind::Uniform(b) => b,
                            crate::world::SectionKind::Cells => cell_ids[local(p)],
                        };
                        if is_solid.get(&id).copied().unwrap_or(false) {
                            let d = p - region.min;
                            set(&mut solid, at(d.x as usize, d.y as usize, d.z as usize));
                        }
                    }
                }
            }
        }

        let ground_y = opts.ground.unwrap_or_else(|| {
            // The lowest solid layer of the region.
            (0..ny)
                .find(|&y| (0..nx).any(|x| (0..nz).any(|z| get(&solid, at(x, y, z)))))
                .map_or(region.min.y, |y| region.min.y + y as i32)
        });
        let mut reached = vec![0u64; words];
        let mut stack: Vec<u32> = Vec::new();
        if (region.min.y..=region.max.y).contains(&ground_y) {
            let gy = (ground_y - region.min.y) as usize;
            for x in 0..nx {
                for z in 0..nz {
                    let i = at(x, gy, z);
                    if get(&solid, i) {
                        set(&mut reached, i);
                        stack.push(i as u32);
                    }
                }
            }
        }
        let neighbours = |i: usize, f: &mut dyn FnMut(usize)| {
            let (z, rest) = (i % nz, i / nz);
            let (y, x) = (rest % ny, rest / ny);
            for dx in -1i64..=1 {
                for dy in -1i64..=1 {
                    for dz in -1i64..=1 {
                        if dx == 0 && dy == 0 && dz == 0 {
                            continue;
                        }
                        let (a, b, c) = (x as i64 + dx, y as i64 + dy, z as i64 + dz);
                        if a < 0
                            || b < 0
                            || c < 0
                            || a >= nx as i64
                            || b >= ny as i64
                            || c >= nz as i64
                        {
                            continue;
                        }
                        f(at(a as usize, b as usize, c as usize));
                    }
                }
            }
        };
        let mut popped = 0u32;
        while let Some(i) = stack.pop() {
            popped = popped.wrapping_add(1);
            if popped.is_multiple_of(1 << 16) && stop() {
                return None;
            }
            neighbours(i as usize, &mut |n| {
                if get(&solid, n) && !get(&reached, n) {
                    set(&mut reached, n);
                    stack.push(n as u32);
                }
            });
        }

        // What is solid but was never reached is floating; group it.
        let mut out = Vec::new();
        let mut seen = vec![0u64; words];
        for w in 0..words {
            if w.is_multiple_of(1 << 12) && stop() {
                return None;
            }
            let mut loose = solid[w] & !reached[w] & !seen[w];
            while loose != 0 {
                let start = w * 64 + loose.trailing_zeros() as usize;
                loose &= loose - 1;
                if get(&seen, start) {
                    continue;
                }
                set(&mut seen, start);
                let mut stack = vec![start as u32];
                let (mut lo, mut hi) = (IVec3::splat(i32::MAX), IVec3::splat(i32::MIN));
                let mut n = 0usize;
                let mut first = start;
                while let Some(i) = stack.pop() {
                    let i = i as usize;
                    n += 1;
                    let (z, rest) = (i % nz, i / nz);
                    let p =
                        region.min + IVec3::new((rest / ny) as i32, (rest % ny) as i32, z as i32);
                    lo = lo.min(p);
                    hi = hi.max(p);
                    first = first.min(i);
                    neighbours(i, &mut |m| {
                        if get(&solid, m) && !get(&reached, m) && !get(&seen, m) {
                            set(&mut seen, m);
                            stack.push(m as u32);
                        }
                    });
                }
                let (z, rest) = (first % nz, first / nz);
                let pos = region.min + IVec3::new((rest / ny) as i32, (rest % ny) as i32, z as i32);
                out.push(Issue {
                    kind: IssueKind::Floating,
                    pos: Some(pos),
                    block: Some(self.get(pos)),
                    message: format!(
                        "{n} block{} from ({}, {}, {}) to ({}, {}, {}) do not touch the ground layer (y={ground_y})",
                        if n == 1 { "" } else { "s" }, lo.x, lo.y, lo.z, hi.x, hi.y, hi.z
                    ),
                });
            }
        }
        Some(Ok(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pattern::Pattern;
    use crate::shape::Cuboid;

    fn block(name: &str) -> BlockId {
        BlockId::parse(name).unwrap()
    }

    fn opts() -> CheckOptions {
        CheckOptions {
            floating: true,
            ground: None,
            limit: 50,
            data_version: i32::MAX,
        }
    }

    fn floor() -> World {
        let mut w = World::new();
        w.fill(
            &Cuboid(IBox::new(IVec3::ZERO, IVec3::new(9, 0, 9))),
            &Pattern::Block(block("stone")),
        );
        w
    }

    fn area() -> IBox {
        IBox::new(IVec3::splat(-5), IVec3::splat(40))
    }

    fn kinds(w: &World) -> Vec<(IssueKind, Option<IVec3>)> {
        let local_only = CheckOptions {
            floating: false,
            ..opts()
        };
        w.check(area(), &local_only)
            .issues
            .iter()
            .map(|i| (i.kind, i.pos))
            .collect()
    }

    #[test]
    fn a_clean_build_has_no_issues() {
        let mut w = floor();
        w.set(IVec3::new(2, 1, 2), block("torch"));
        w.set(
            IVec3::new(4, 1, 4),
            block("oak_door[half=lower,facing=south]"),
        );
        w.set(
            IVec3::new(4, 2, 4),
            block("oak_door[half=upper,facing=south]"),
        );
        w.set(IVec3::new(6, 1, 6), block("red_bed[part=foot,facing=east]"));
        w.set(IVec3::new(7, 1, 6), block("red_bed[part=head,facing=east]"));
        w.set(IVec3::new(8, 1, 1), block("tall_grass[half=lower]"));
        w.set(IVec3::new(8, 2, 1), block("tall_grass[half=upper]"));
        let r = w.check(area(), &opts());
        assert!(r.issues.is_empty(), "{:?}", r.issues);
        assert!(r.totals.is_empty());
    }

    #[test]
    fn torches_plants_and_carpets_need_something_under_them() {
        let mut w = floor();
        for (x, b) in [
            (1, "torch"),
            (2, "poppy"),
            (3, "white_carpet"),
            (4, "oak_sapling"),
            (5, "rail"),
        ] {
            w.set(IVec3::new(x, 5, 1), block(b));
        }
        w.set(IVec3::new(7, 1, 1), block("torch"));
        let found = kinds(&w);
        assert_eq!(found.len(), 5);
        assert!(found.iter().all(|(k, _)| *k == IssueKind::Unsupported));
        assert!(!found.iter().any(|(_, p)| *p == Some(IVec3::new(7, 1, 1))));
    }

    #[test]
    fn wall_attachments_look_at_the_block_behind() {
        let mut w = floor();
        w.set(IVec3::new(2, 1, 2), block("stone"));
        // facing=east means it leans on the block to its west.
        w.set(IVec3::new(3, 1, 2), block("wall_torch[facing=east]"));
        w.set(IVec3::new(6, 1, 6), block("wall_torch[facing=east]"));
        w.set(IVec3::new(2, 2, 2), block("ladder[facing=north]"));
        let found = kinds(&w);
        assert!(found.contains(&(IssueKind::Unsupported, Some(IVec3::new(6, 1, 6)))));
        assert!(found.contains(&(IssueKind::Unsupported, Some(IVec3::new(2, 2, 2)))));
        assert!(!found.contains(&(IssueKind::Unsupported, Some(IVec3::new(3, 1, 2)))));
    }

    #[test]
    fn hanging_lanterns_need_a_block_above() {
        let mut w = floor();
        w.set(IVec3::new(2, 5, 2), block("lantern[hanging=true]"));
        w.set(IVec3::new(4, 5, 4), block("stone"));
        w.set(IVec3::new(4, 4, 4), block("lantern[hanging=true]"));
        w.set(IVec3::new(6, 1, 6), block("lantern"));
        let found = kinds(&w);
        assert!(found.contains(&(IssueKind::Unsupported, Some(IVec3::new(2, 5, 2)))));
        assert!(!found
            .iter()
            .any(|(_, p)| *p == Some(IVec3::new(4, 4, 4)) || *p == Some(IVec3::new(6, 1, 6))));
    }

    #[test]
    fn incomplete_doors_beds_and_tall_plants_are_found() {
        let mut w = floor();
        w.set(IVec3::new(1, 1, 1), block("oak_door[half=lower]"));
        w.set(IVec3::new(3, 2, 3), block("oak_door[half=upper]"));
        w.set(IVec3::new(5, 1, 5), block("red_bed[part=foot,facing=east]"));
        w.set(IVec3::new(8, 1, 8), block("lilac[half=lower]"));
        w.set(IVec3::new(8, 5, 8), block("lilac[half=upper]"));
        let found = kinds(&w);
        assert!(found.contains(&(IssueKind::BrokenDoor, Some(IVec3::new(1, 1, 1)))));
        assert!(found.contains(&(IssueKind::BrokenDoor, Some(IVec3::new(3, 2, 3)))));
        assert!(found.contains(&(IssueKind::BrokenBed, Some(IVec3::new(5, 1, 5)))));
        assert!(found.contains(&(IssueKind::BrokenPlant, Some(IVec3::new(8, 1, 8)))));
        assert!(found.contains(&(IssueKind::BrokenPlant, Some(IVec3::new(8, 5, 8)))));
    }

    #[test]
    fn a_door_in_the_air_is_reported_even_with_both_halves() {
        let mut w = floor();
        w.set(IVec3::new(4, 6, 4), block("oak_door[half=lower]"));
        w.set(IVec3::new(4, 7, 4), block("oak_door[half=upper]"));
        let found = kinds(&w);
        assert!(found.contains(&(IssueKind::BrokenDoor, Some(IVec3::new(4, 6, 4)))));
    }

    #[test]
    fn water_and_lava_need_walls_and_a_floor() {
        let mut w = floor();
        // A basin: stone rim around a water block.
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            w.set(IVec3::new(4 + dx, 1, 4 + dz), block("stone"));
        }
        w.set(IVec3::new(4, 1, 4), block("water"));
        assert!(kinds(&w).is_empty(), "{:?}", kinds(&w));
        w.set(IVec3::new(8, 1, 8), block("lava"));
        let found = kinds(&w);
        assert_eq!(
            found,
            vec![(IssueKind::LooseFluid, Some(IVec3::new(8, 1, 8)))]
        );
    }

    #[test]
    fn floating_blocks_are_grouped_and_ground_ones_are_not() {
        let mut w = floor();
        w.set(IVec3::new(2, 1, 2), block("stone"));
        w.set(IVec3::new(2, 2, 3), block("stone")); // touches diagonally: part of the ground group
        for y in 10..13 {
            w.set(IVec3::new(5, y, 5), block("stone"));
        }
        w.set(IVec3::new(9, 20, 9), block("glass"));
        let r = w.check(area(), &opts());
        let floating: Vec<_> = r
            .issues
            .iter()
            .filter(|i| i.kind == IssueKind::Floating)
            .collect();
        assert_eq!(floating.len(), 2);
        assert_eq!(floating[0].pos, Some(IVec3::new(5, 10, 5)));
        assert!(
            floating[0].message.starts_with("3 blocks"),
            "{}",
            floating[0].message
        );
        assert_eq!(floating[1].pos, Some(IVec3::new(9, 20, 9)));
        let off = w.check(
            area(),
            &CheckOptions {
                floating: false,
                ..opts()
            },
        );
        assert!(off.issues.is_empty());
    }

    #[test]
    fn a_huge_region_skips_the_floating_check_with_a_note() {
        let mut w = floor();
        w.set(IVec3::new(5, 10, 5), block("stone"));
        let r = w.check(IBox::new(IVec3::splat(-3000), IVec3::splat(3000)), &opts());
        assert!(
            r.notes.iter().any(|n| n.contains("floating: skipped")),
            "{:?}",
            r.notes
        );
    }

    #[test]
    fn blocks_newer_than_the_target_version_are_flagged_once_per_kind() {
        let mut w = floor();
        w.set(IVec3::new(1, 1, 1), block("tuff_bricks"));
        w.set(IVec3::new(2, 1, 1), block("tuff_bricks"));
        let old = find("1.20").unwrap().data_version;
        let r = w.check(
            area(),
            &CheckOptions {
                data_version: old,
                ..opts()
            },
        );
        let new: Vec<_> = r
            .issues
            .iter()
            .filter(|i| i.kind == IssueKind::TooNew)
            .collect();
        assert_eq!(new.len(), 1, "{:?}", r.issues);
        assert_eq!(new[0].pos, Some(IVec3::new(1, 1, 1)));
    }

    #[test]
    fn the_limit_caps_the_list_but_not_the_totals() {
        let mut w = floor();
        for x in 0..10 {
            w.set(IVec3::new(x, 5, 0), block("torch"));
        }
        let r = w.check(area(), &CheckOptions { limit: 3, ..opts() });
        assert_eq!(
            r.issues
                .iter()
                .filter(|i| i.kind == IssueKind::Unsupported)
                .count(),
            3
        );
        assert!(r.totals.contains(&(IssueKind::Unsupported, 10)));
    }

    #[test]
    fn only_the_region_is_checked() {
        let mut w = floor();
        w.set(IVec3::new(2, 5, 2), block("torch"));
        w.set(IVec3::new(30, 5, 30), block("torch"));
        let part = IBox::new(IVec3::new(25, 0, 25), IVec3::new(40, 10, 40));
        let r = w.check(
            part,
            &CheckOptions {
                floating: false,
                ..opts()
            },
        );
        assert_eq!(r.issues.len(), 1);
        assert_eq!(r.issues[0].pos, Some(IVec3::new(30, 5, 30)));
    }
}
