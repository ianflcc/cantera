//! Reusable pieces: a region of blocks with an anchor point, pasted any
//! number of times, turned or mirrored. Pasting at a section-aligned
//! offset into empty space shares memory with the template (copy-on-write),
//! so a city of identical houses costs one house.

use crate::block::{intern_unchecked, BlockId};
use crate::geom::{local, IBox};
use crate::orient::Orient;
use crate::section::Section;
use crate::shape::Cuboid;
use crate::world::World;
use cantera_core::BlockGrid;
use glam::IVec3;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::Path;
use std::sync::Arc;

/// What a paste does with the cells it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PasteMode {
    /// Everything in the template's box overwrites the world, air included.
    #[default]
    Replace,
    /// Only the template's solid blocks are written; its air leaves the
    /// world as it was.
    IgnoreAir,
    /// Template blocks are written only where the world has air.
    OnlyAir,
}

/// A box of blocks and the point that lands on the paste position.
#[derive(Clone)]
pub struct Template {
    cells: World,
    bounds: IBox,
    anchor: IVec3,
}

impl Template {
    /// `cells` holds the blocks (in its own coordinates); `bounds` is the
    /// box that counts as the template, air included.
    pub fn new(cells: World, bounds: IBox, anchor: IVec3) -> Self {
        Template {
            cells,
            bounds,
            anchor,
        }
    }

    /// Everything in `world`; `None` when it has no blocks.
    pub fn from_world(world: &World, anchor: IVec3) -> Option<Template> {
        let bounds = world.bounds()?;
        Some(Template::new(world.clone(), bounds, anchor))
    }

    pub fn bounds(&self) -> IBox {
        self.bounds
    }

    pub fn anchor(&self) -> IVec3 {
        self.anchor
    }

    pub fn cells(&self) -> &World {
        &self.cells
    }

    pub fn block_count(&self) -> u64 {
        self.cells.total_blocks()
    }

    pub fn with_anchor(&self, anchor: IVec3) -> Template {
        Template {
            anchor,
            ..self.clone()
        }
    }

    /// The box a paste at `at` with `orient` covers.
    pub fn placed_bounds(&self, at: IVec3, orient: Orient) -> IBox {
        self.placed(self.bounds, at, orient)
    }

    /// Where `part` (a box in the template's coordinates) lands in a paste.
    fn placed(&self, part: IBox, at: IVec3, orient: Orient) -> IBox {
        let map = |p: IVec3| {
            let d = p - self.anchor;
            let (x, z) = orient.offset(d.x, d.z);
            at + IVec3::new(x, d.y, z)
        };
        IBox::new(map(part.min), map(part.max))
    }
}

impl Template {
    /// A dense grid (a loaded schematic, a converted model) as a template
    /// whose box is the whole grid, air included. Block ids from files may
    /// come from mods, so they are not checked against the registry.
    pub fn from_grid(grid: &BlockGrid, anchor: IVec3) -> Template {
        let ids: Vec<BlockId> = grid.palette.iter().map(|n| intern_unchecked(n)).collect();
        let size = grid.size.as_ivec3();
        let bounds = IBox::new(IVec3::ZERO, size - IVec3::ONE);
        let mut cells = World::new();
        cells.update_sections(bounds.sections(), |key, section| {
            let Some(r) = bounds.intersect(&IBox::of_section(key)) else {
                return;
            };
            for y in r.min.y..=r.max.y {
                for z in r.min.z..=r.max.z {
                    for x in r.min.x..=r.max.x {
                        let i = grid.index(glam::UVec3::new(x as u32, y as u32, z as u32));
                        let b = ids[usize::from(grid.cells[i])];
                        if !b.is_air() {
                            section.set(local(IVec3::new(x, y, z)), b);
                        }
                    }
                }
            }
        });
        Template::new(cells, bounds, anchor)
    }

    /// Loads a `.schem`, `.litematic` or vanilla `.nbt` structure file.
    pub fn load(path: &Path, anchor: IVec3) -> cantera_core::Result<Template> {
        let imported = cantera_core::import::read_file(path)?;
        Ok(Template::from_imported(&imported, anchor))
    }

    /// An imported file as a template, block entities included.
    pub fn from_imported(imported: &cantera_core::import::Imported, anchor: IVec3) -> Template {
        let mut t = Template::from_grid(&imported.grid, anchor);
        for raw in &imported.block_entities_data {
            if let Some((p, nbt)) = crate::entities::from_file(raw) {
                t.cells.set_entity(p, nbt);
            }
        }
        t
    }
}

impl World {
    /// The blocks of `region` as a template whose `anchor` (a world
    /// position) lands where it is pasted. Sections entirely inside the
    /// region are shared with this world, not copied.
    pub fn copy_region(&self, region: IBox, anchor: IVec3) -> Template {
        let mut cells = World::new();
        // A region far bigger than the build is walked through the build's
        // sections, not its own.
        let keys: Vec<IVec3> = if region.section_span() <= self.sections.len() as u64 {
            region.sections().collect()
        } else {
            self.sections.keys().copied().collect()
        };
        for key in keys {
            let Some(src) = self.sections.get(&key) else {
                continue;
            };
            let sb = IBox::of_section(key);
            if region.intersect(&sb) == Some(sb) {
                cells.sections.insert(key, Arc::clone(src));
                continue;
            }
            let mut section = (**src).clone();
            let Some(inside) = region.intersect(&sb) else {
                continue;
            };
            for y in sb.min.y..=sb.max.y {
                for z in sb.min.z..=sb.max.z {
                    for x in sb.min.x..=sb.max.x {
                        let p = IVec3::new(x, y, z);
                        if !inside.contains(p) {
                            section.set(local(p), BlockId::AIR);
                        }
                    }
                }
            }
            if !section.is_air() {
                cells.sections.insert(key, Arc::new(section));
            }
        }
        for (p, (block, nbt)) in &self.entities {
            if region.contains(*p) && *block == self.get(*p) {
                cells.entities.insert(*p, (*block, nbt.clone()));
            }
        }
        Template::new(cells, region, anchor)
    }

    /// Pastes `t` so its anchor lands on `at`, mirrored then turned by
    /// `orient` (block states turn too). Returns the box covered.
    pub fn paste(&mut self, t: &Template, at: IVec3, orient: Orient, mode: PasteMode) -> IBox {
        let dest = t.placed_bounds(at, orient);
        let delta = at - t.anchor;
        let mut shared: FxHashSet<IVec3> = FxHashSet::default();
        if orient.is_identity() && (delta & 15) == IVec3::ZERO {
            // Aligned: empty destination sections become the template's.
            let shift = delta >> 4;
            for (key, arc) in &t.cells.sections {
                let to = *key + shift;
                if !self.sections.contains_key(&to)
                    && dest.intersect(&IBox::of_section(to)).is_some()
                {
                    self.sections.insert(to, Arc::clone(arc));
                    self.mark_dirty(to);
                    shared.insert(to);
                }
            }
        }
        let states: FxHashMap<BlockId, BlockId> = if orient.is_identity() {
            FxHashMap::default()
        } else {
            t.cells
                .counts()
                .into_iter()
                .map(|(b, _)| (b, intern_unchecked(&orient.state(&b.name()))))
                .collect()
        };
        let keys: Vec<IVec3> = self
            .paste_keys(t, dest, at, orient, mode)
            .into_iter()
            .filter(|k| !shared.contains(k))
            .collect();
        let cells = &t.cells;
        self.update_sections(keys, |key, section| {
            let Some(r) = dest.intersect(&IBox::of_section(key)) else {
                return;
            };
            let mut last: Option<(IVec3, Option<&Arc<Section>>)> = None;
            for y in r.min.y..=r.max.y {
                for z in r.min.z..=r.max.z {
                    for x in r.min.x..=r.max.x {
                        let p = IVec3::new(x, y, z);
                        let (ox, oz) = orient.unoffset(x - at.x, z - at.z);
                        let s = t.anchor + IVec3::new(ox, y - at.y, oz);
                        let sk = s >> 4;
                        let src = match last {
                            Some((k, v)) if k == sk => v,
                            _ => {
                                let v = cells.sections.get(&sk);
                                last = Some((sk, v));
                                v
                            }
                        };
                        let mut b = src.map_or(BlockId::AIR, |sec| sec.get(local(s)));
                        if !orient.is_identity() {
                            b = states.get(&b).copied().unwrap_or(b);
                        }
                        let i = local(p);
                        match mode {
                            PasteMode::Replace => section.set(i, b),
                            PasteMode::IgnoreAir => {
                                if !b.is_air() {
                                    section.set(i, b);
                                }
                            }
                            PasteMode::OnlyAir => {
                                if !b.is_air() && section.get(i).is_air() {
                                    section.set(i, b);
                                }
                            }
                        }
                    }
                }
            }
        });
        // Block entities travel with their blocks.
        for (s, nbt) in t.cells.entities(Some(&t.bounds)) {
            let d = s - t.anchor;
            let (x, z) = orient.offset(d.x, d.z);
            let p = at + IVec3::new(x, d.y, z);
            let block = t.cells.get(s);
            let block = states.get(&block).copied().unwrap_or(block);
            if self.get(p) == block {
                self.entities.insert(p, (block, nbt.clone()));
            }
        }
        dest
    }

    /// The sections of `dest` a paste can change: where a block of the
    /// template lands and, for `Replace`, where the world has blocks to clear.
    /// Everything else stays empty, however big the template's box is.
    fn paste_keys(
        &self,
        t: &Template,
        dest: IBox,
        at: IVec3,
        orient: Orient,
        mode: PasteMode,
    ) -> FxHashSet<IVec3> {
        let mut keys: FxHashSet<IVec3> = FxHashSet::default();
        for key in t.cells.sections.keys() {
            if let Some(part) = t.bounds.intersect(&IBox::of_section(*key)) {
                keys.extend(t.placed(part, at, orient).sections());
            }
        }
        if mode == PasteMode::Replace {
            if dest.section_span() <= self.sections.len() as u64 {
                keys.extend(dest.sections().filter(|k| self.sections.contains_key(k)));
            } else {
                keys.extend(
                    self.sections
                        .keys()
                        .filter(|k| dest.intersect(&IBox::of_section(**k)).is_some())
                        .copied(),
                );
            }
        }
        keys
    }

    /// Clears the blocks of `bounds`.
    pub fn clear_box(&mut self, bounds: IBox) {
        self.clear(&Cuboid(bounds));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pattern::Pattern;

    fn block(n: &str) -> BlockId {
        BlockId::parse(n).unwrap()
    }

    fn fill(w: &mut World, a: IVec3, b: IVec3, n: &str) {
        w.fill(&Cuboid(IBox::new(a, b)), &Pattern::Block(block(n)));
    }

    /// A little house with a door on its north side and a stair inside.
    fn house() -> World {
        let mut w = World::new();
        fill(
            &mut w,
            IVec3::new(0, 0, 0),
            IVec3::new(6, 4, 8),
            "stone_bricks",
        );
        fill(&mut w, IVec3::new(1, 1, 1), IVec3::new(5, 3, 7), "air");
        w.set(
            IVec3::new(3, 1, 0),
            block("oak_door[facing=north,half=lower,hinge=left]"),
        );
        w.set(
            IVec3::new(2, 1, 2),
            block("oak_stairs[facing=east,half=bottom]"),
        );
        w
    }

    fn cells(w: &World, b: IBox) -> Vec<(IVec3, BlockId)> {
        let mut v = Vec::new();
        for y in b.min.y..=b.max.y {
            for z in b.min.z..=b.max.z {
                for x in b.min.x..=b.max.x {
                    let p = IVec3::new(x, y, z);
                    v.push((p, w.get(p)));
                }
            }
        }
        v
    }

    #[test]
    fn loads_every_file_format_and_pastes_it_like_the_original() {
        let src = house();
        let b = src.bounds().unwrap();
        let dir = tempfile::tempdir().unwrap();
        for ext in ["schem", "litematic"] {
            let path = dir.path().join(format!("h.{ext}"));
            src.save(
                &path,
                cantera_core::version::latest(),
                None,
                &cantera_core::NoReport,
            )
            .unwrap();
            let t = Template::load(&path, IVec3::ZERO).unwrap();
            assert_eq!(t.block_count(), src.total_blocks(), "{ext}");
            assert_eq!(t.bounds(), IBox::new(IVec3::ZERO, b.max - b.min), "{ext}");
            for (p, blk) in cells(&src, b) {
                assert_eq!(t.cells().get(p - b.min), blk, "{ext} {p}");
            }
        }
        assert!(Template::load(&dir.path().join("missing.schem"), IVec3::ZERO).is_err());
    }

    #[test]
    fn identity_paste_is_a_translated_copy() {
        let src = house();
        let t = src.copy_region(src.bounds().unwrap(), IVec3::ZERO);
        let mut w = World::new();
        let at = IVec3::new(100, 7, -33);
        let dest = w.paste(&t, at, Orient::IDENTITY, PasteMode::Replace);
        assert_eq!(dest, IBox::new(at, at + IVec3::new(6, 4, 8)));
        for (p, b) in cells(&src, src.bounds().unwrap()) {
            assert_eq!(w.get(p + at), b, "{p}");
        }
        assert_eq!(w.total_blocks(), src.total_blocks());
    }

    #[test]
    fn four_quarter_turns_bring_the_house_back() {
        let src = house();
        let t = src.copy_region(src.bounds().unwrap(), IVec3::ZERO);
        let mut w = World::new();
        w.paste(
            &t,
            IVec3::new(50, 0, 50),
            Orient {
                quarter_turns: 1,
                ..Orient::IDENTITY
            },
            PasteMode::Replace,
        );
        let mut cur = Template::from_world(&w, IVec3::new(50, 0, 50)).unwrap();
        // Three more quarter turns around the same anchor.
        for _ in 0..3 {
            let mut next = World::new();
            next.paste(
                &cur,
                IVec3::new(50, 0, 50),
                Orient {
                    quarter_turns: 1,
                    ..Orient::IDENTITY
                },
                PasteMode::Replace,
            );
            cur = Template::from_world(&next, IVec3::new(50, 0, 50)).unwrap();
        }
        // Compare with the original after undoing the 50,50 offset.
        for (p, b) in cells(&src, src.bounds().unwrap()) {
            assert_eq!(cur.cells().get(p + IVec3::new(50, 0, 50)), b, "{p}");
        }
    }

    #[test]
    fn a_quarter_turn_moves_blocks_and_turns_their_states() {
        let mut w = World::new();
        w.set(
            IVec3::new(0, 0, -3),
            block("oak_stairs[facing=north,half=bottom]"),
        );
        let t = w.copy_region(w.bounds().unwrap(), IVec3::ZERO);
        let mut out = World::new();
        out.paste(
            &t,
            IVec3::ZERO,
            Orient {
                quarter_turns: 1,
                ..Orient::IDENTITY
            },
            PasteMode::Replace,
        );
        // North (z-3) goes east (x+3), and the stair faces east.
        assert_eq!(
            &*out.get(IVec3::new(3, 0, 0)).name(),
            "minecraft:oak_stairs[facing=east,half=bottom]"
        );
        assert_eq!(out.total_blocks(), 1);
    }

    #[test]
    fn mirror_flips_the_build_and_the_door_hinge() {
        let src = house();
        let t = src.copy_region(src.bounds().unwrap(), IVec3::ZERO);
        let mut w = World::new();
        let o = Orient {
            mirror_x: true,
            ..Orient::IDENTITY
        };
        w.paste(&t, IVec3::new(10, 0, 0), o, PasteMode::Replace);
        // The door at x=3 lands at x=10-3=7; hinge left becomes right.
        assert_eq!(
            &*w.get(IVec3::new(7, 1, 0)).name(),
            "minecraft:oak_door[facing=north,half=lower,hinge=right]"
        );
        // The stair at x=2 facing east lands at x=8 facing west.
        assert_eq!(
            &*w.get(IVec3::new(8, 1, 2)).name(),
            "minecraft:oak_stairs[facing=west,half=bottom]"
        );
        assert_eq!(w.total_blocks(), src.total_blocks());
    }

    #[test]
    fn modes_decide_what_air_and_existing_blocks_do() {
        let mut t_src = World::new();
        fill(&mut t_src, IVec3::ZERO, IVec3::new(3, 0, 0), "stone");
        t_src.set(IVec3::new(1, 0, 0), BlockId::AIR);
        let t = t_src.copy_region(IBox::new(IVec3::ZERO, IVec3::new(3, 0, 0)), IVec3::ZERO);
        let base = || {
            let mut w = World::new();
            fill(&mut w, IVec3::ZERO, IVec3::new(3, 0, 0), "dirt");
            w
        };
        let name = |w: &World, x| w.get(IVec3::new(x, 0, 0)).name().to_string();
        let mut w = base();
        w.paste(&t, IVec3::ZERO, Orient::IDENTITY, PasteMode::Replace);
        assert_eq!(name(&w, 1), "minecraft:air");
        assert_eq!(name(&w, 0), "minecraft:stone");
        let mut w = base();
        w.paste(&t, IVec3::ZERO, Orient::IDENTITY, PasteMode::IgnoreAir);
        assert_eq!(name(&w, 1), "minecraft:dirt");
        assert_eq!(name(&w, 0), "minecraft:stone");
        let mut w = base();
        w.paste(&t, IVec3::ZERO, Orient::IDENTITY, PasteMode::OnlyAir);
        assert_eq!(name(&w, 0), "minecraft:dirt");
        w.set(IVec3::new(0, 0, 0), BlockId::AIR);
        w.paste(&t, IVec3::ZERO, Orient::IDENTITY, PasteMode::OnlyAir);
        assert_eq!(name(&w, 0), "minecraft:stone");
        assert_eq!(name(&w, 1), "minecraft:dirt");
    }

    #[test]
    fn aligned_pastes_share_memory_and_stay_independent() {
        let mut src = World::new();
        fill(&mut src, IVec3::ZERO, IVec3::new(31, 15, 31), "stone");
        src.set(IVec3::new(3, 3, 3), block("gold_block"));
        let t = src.copy_region(src.bounds().unwrap(), IVec3::ZERO);
        let mut w = World::new();
        for i in 0..50 {
            w.paste(
                &t,
                IVec3::new(i * 32, 0, 0),
                Orient::IDENTITY,
                PasteMode::Replace,
            );
        }
        assert_eq!(w.total_blocks(), 50 * src.total_blocks());
        // Fifty houses, one set of sections: the Arcs are the template's.
        for (key, arc) in &t.cells().sections {
            for i in 0..50 {
                let copy = &w.sections[&(*key + IVec3::new(i * 2, 0, 0))];
                assert!(Arc::ptr_eq(copy, arc), "copy {i} of {key}");
            }
        }
        // Editing one copy leaves the others and the template alone.
        w.set(IVec3::new(32 * 7 + 3, 3, 3), block("diamond_block"));
        assert_eq!(
            &*w.get(IVec3::new(32 * 8 + 3, 3, 3)).name(),
            "minecraft:gold_block"
        );
        assert_eq!(
            &*t.cells().get(IVec3::new(3, 3, 3)).name(),
            "minecraft:gold_block"
        );
        assert_eq!(
            &*src.get(IVec3::new(3, 3, 3)).name(),
            "minecraft:gold_block"
        );
    }

    #[test]
    fn shared_and_copied_paths_give_the_same_world() {
        let src = house();
        let t = src.copy_region(src.bounds().unwrap(), IVec3::ZERO);
        // Aligned (shares) vs one block off then moved back by comparison.
        let mut a = World::new();
        a.paste(
            &t,
            IVec3::new(32, 16, -16),
            Orient::IDENTITY,
            PasteMode::Replace,
        );
        let mut b = World::new();
        b.paste(
            &t,
            IVec3::new(33, 16, -16),
            Orient::IDENTITY,
            PasteMode::Replace,
        );
        let bounds = src.bounds().unwrap();
        for (p, blk) in cells(&src, bounds) {
            assert_eq!(a.get(p + IVec3::new(32, 16, -16)), blk);
            assert_eq!(b.get(p + IVec3::new(33, 16, -16)), blk);
        }
        assert_eq!(a.total_blocks(), b.total_blocks());
    }

    #[test]
    fn copy_region_takes_only_the_region_and_keeps_air() {
        let src = house();
        let region = IBox::new(IVec3::new(2, 0, 0), IVec3::new(4, 2, 2));
        let t = src.copy_region(region, IVec3::new(2, 0, 0));
        assert_eq!(t.bounds(), region);
        let mut w = World::new();
        fill(
            &mut w,
            IVec3::new(-5, -5, -5),
            IVec3::new(20, 20, 20),
            "dirt",
        );
        w.paste(
            &t,
            IVec3::new(10, 10, 10),
            Orient::IDENTITY,
            PasteMode::Replace,
        );
        for y in 0..=2 {
            for z in 0..=2 {
                for x in 2..=4 {
                    let p = IVec3::new(x, y, z);
                    assert_eq!(
                        w.get(p - IVec3::new(2, 0, 0) + IVec3::splat(10) - IVec3::new(0, 0, 0)),
                        src.get(p)
                    );
                }
            }
        }
        // Nothing outside the region came along.
        assert_eq!(&*w.get(IVec3::new(9, 10, 10)).name(), "minecraft:dirt");
        assert_eq!(&*w.get(IVec3::new(13, 10, 10)).name(), "minecraft:dirt");
    }

    #[test]
    fn a_template_box_far_bigger_than_its_blocks_is_cheap() {
        const FAR: i32 = 1 << 28;
        let mut w = World::new();
        w.set(IVec3::new(5, 5, 5), block("stone"));
        let region = IBox::new(IVec3::new(-FAR, 0, -FAR), IVec3::new(FAR, 20, FAR));
        let t = w.copy_region(region, IVec3::new(5, 5, 5));
        assert_eq!(t.block_count(), 1);
        for orient in [
            Orient::IDENTITY,
            Orient {
                quarter_turns: 1,
                mirror_x: true,
                mirror_z: false,
            },
        ] {
            let mut dest = World::new();
            dest.set(IVec3::new(100, 7, -60), block("dirt"));
            dest.set(IVec3::new(-3000, 7, 40), block("dirt"));
            dest.paste(&t, IVec3::new(1000, 5, 1000), orient, PasteMode::Replace);
            // Replace cleared the old blocks inside the box and put the stone
            // where the anchor landed.
            assert_eq!(dest.total_blocks(), 1, "{orient:?}");
            assert_eq!(
                &*dest.get(IVec3::new(1000, 5, 1000)).name(),
                "minecraft:stone"
            );
        }
    }

    #[test]
    fn paste_matches_a_cell_by_cell_reference_in_every_mode() {
        // Random contents on both sides, every orientation, aligned and
        // unaligned offsets, blocks with states: the fast paths (shared
        // sections, skipped empty sections) must equal the obvious loop.
        let names = [
            "stone",
            "dirt",
            "oak_stairs[facing=east,half=bottom,shape=inner_left]",
            "oak_door[facing=south,half=lower,hinge=left]",
        ];
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for case in 0..24 {
            let mut src = World::new();
            for _ in 0..200 {
                let p = IVec3::new(rnd(40) as i32 - 5, rnd(20) as i32, rnd(40) as i32 - 5);
                let b = if rnd(4) == 0 {
                    "air"
                } else {
                    names[rnd(4) as usize]
                };
                src.set(p, block(b));
            }
            let far = 20 + rnd(15) as i32;
            let region = IBox::new(IVec3::new(-3, 0, -2), IVec3::new(far, 15, 25));
            let anchor = IVec3::new(rnd(10) as i32, rnd(5) as i32, rnd(10) as i32);
            let t = src.copy_region(region, anchor);
            let orient = Orient {
                quarter_turns: rnd(4) as u8,
                mirror_x: rnd(2) == 0,
                mirror_z: rnd(2) == 0,
            };
            let at = if case % 2 == 0 {
                IVec3::new(32, 16, -48) + anchor
            } else {
                IVec3::new(rnd(60) as i32 - 30, rnd(30) as i32, rnd(60) as i32 - 30)
            };
            for mode in [PasteMode::Replace, PasteMode::IgnoreAir, PasteMode::OnlyAir] {
                let mut dest = World::new();
                if case % 3 != 0 {
                    for _ in 0..300 {
                        let p =
                            IVec3::new(rnd(90) as i32 - 40, rnd(40) as i32, rnd(90) as i32 - 40);
                        dest.set(p, block(names[rnd(2) as usize]));
                    }
                }
                let before = dest.clone();
                let placed = dest.paste(&t, at, orient, mode);
                assert_eq!(placed, t.placed_bounds(at, orient));
                let area = IBox::new(IVec3::splat(-90), IVec3::splat(90));
                for (p, got) in cells(&dest, area) {
                    let old = before.get(p);
                    let want = if placed.contains(p) {
                        let (ox, oz) = orient.unoffset(p.x - at.x, p.z - at.z);
                        let s = anchor + IVec3::new(ox, p.y - at.y, oz);
                        let b = t.cells().get(s);
                        let b = intern_unchecked(&orient.state(&b.name()));
                        match mode {
                            PasteMode::Replace => b,
                            PasteMode::IgnoreAir if b.is_air() => old,
                            PasteMode::IgnoreAir => b,
                            PasteMode::OnlyAir if !b.is_air() && old.is_air() => b,
                            PasteMode::OnlyAir => old,
                        }
                    } else {
                        old
                    };
                    assert_eq!(got, want, "case {case} {mode:?} {orient:?} at {p}");
                }
            }
        }
    }

    #[test]
    fn rotated_bounds_match_the_pasted_blocks() {
        let src = house();
        let t = src.copy_region(src.bounds().unwrap(), IVec3::new(3, 0, 4));
        for k in 0..4 {
            for (mx, mz) in [(false, false), (true, false), (false, true)] {
                let o = Orient {
                    quarter_turns: k,
                    mirror_x: mx,
                    mirror_z: mz,
                };
                let mut w = World::new();
                let at = IVec3::new(-20, 5, 9);
                let dest = w.paste(&t, at, o, PasteMode::Replace);
                assert_eq!(w.bounds().unwrap(), IBox::new(dest.min, dest.max), "{o:?}");
                assert_eq!(w.total_blocks(), src.total_blocks());
                // The anchor cell of the template is at `at`.
                assert_eq!(w.get(at).is_air(), src.get(IVec3::new(3, 0, 4)).is_air());
            }
        }
    }
}
