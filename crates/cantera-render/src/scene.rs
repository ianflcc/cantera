//! The meshes of a world, kept up to date by re-meshing only the sections
//! that changed (and their neighbours, whose hidden faces may have opened).

use crate::mesh::{mesh_section, Mesh, Quad};
use cantera_world::{IBox, World};
use glam::IVec3;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

const NEIGHBOURS: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// What [`Scene::update`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Update {
    pub meshed: usize,
    pub removed: usize,
}

#[derive(Default)]
pub struct Scene {
    sections: FxHashMap<IVec3, Arc<Mesh>>,
    /// Sections whose mesh must be rebuilt at the next update.
    stale: FxHashSet<IVec3>,
    started: bool,
    /// Bumped on every change, so a GPU cache can tell it is out of date.
    version: u64,
}

impl Scene {
    pub fn new() -> Self {
        Scene::default()
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn section_count(&self) -> usize {
        self.sections.len()
    }

    pub fn meshes(&self) -> impl Iterator<Item = (IVec3, &Arc<Mesh>)> {
        self.sections.iter().map(|(k, m)| (*k, m))
    }

    pub fn mesh(&self, key: IVec3) -> Option<&Arc<Mesh>> {
        self.sections.get(&key)
    }

    pub fn quad_count(&self) -> usize {
        self.sections.values().map(|m| m.quad_count()).sum()
    }

    /// Marks a section for re-meshing, e.g. when its wanted detail changed.
    pub fn invalidate(&mut self, key: IVec3) {
        self.stale.insert(key);
    }

    /// Brings the meshes up to date with `world`. `lod_of` says how coarse
    /// each section may be; a section whose wanted detail differs from the
    /// one it has is re-meshed too.
    pub fn update(&mut self, world: &mut World, lod_of: &(dyn Fn(IVec3) -> u8 + Sync)) -> Update {
        if !self.started {
            self.started = true;
            // A fresh scene has nothing yet: everything is new.
            world.take_dirty();
            self.stale.extend(world.section_keys());
        } else {
            for key in world.take_dirty() {
                self.stale.insert(key);
                self.stale.extend(NEIGHBOURS.iter().map(|d| key + *d));
            }
        }
        let mut todo: FxHashSet<IVec3> = std::mem::take(&mut self.stale);
        for (key, mesh) in &self.sections {
            if mesh.lod != lod_of(*key).min(crate::mesh::MAX_LOD) {
                todo.insert(*key);
            }
        }
        if todo.is_empty() {
            return Update::default();
        }
        let world: &World = world;
        let built: Vec<(IVec3, Mesh)> = todo
            .into_par_iter()
            .map(|key| (key, mesh_section(world, key, lod_of(key))))
            .collect();
        let mut update = Update::default();
        for (key, mesh) in built {
            if mesh.quad_count() == 0 {
                if self.sections.remove(&key).is_some() {
                    update.removed += 1;
                }
            } else {
                self.sections.insert(key, Arc::new(mesh));
                update.meshed += 1;
            }
        }
        // A section that was only air before and is still air is not a change.
        if update.meshed + update.removed > 0 {
            self.version += 1;
        }
        update
    }

    /// Quads that touch `region` (all of them when `None`).
    pub fn quads<'a>(&'a self, region: Option<IBox>) -> impl Iterator<Item = &'a Quad> + 'a {
        self.sections
            .values()
            .flat_map(|m| m.opaque.iter().chain(m.clear.iter()))
            .filter(move |q| region.is_none_or(|r| touches(q, &r)))
    }
}

/// Whether the quad lies inside the block box `r`. Faces lying on the
/// border of `r` count, so the outer skin of a region is drawn.
pub fn touches(q: &Quad, r: &IBox) -> bool {
    let (lo, hi) = (q.min, q.max());
    (0..3).all(|i| {
        let (rl, rh) = (r.min[i] as f32, (r.max[i] + 1) as f32);
        if lo[i] == hi[i] {
            lo[i] >= rl && lo[i] <= rh
        } else {
            hi[i] > rl && lo[i] < rh
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cantera_world::{BlockId, Cuboid, Pattern};

    fn stone() -> BlockId {
        BlockId::parse("stone").unwrap()
    }

    fn fill(w: &mut World, lo: IVec3, hi: IVec3) {
        w.fill(&Cuboid(IBox::new(lo, hi)), &Pattern::Block(stone()));
    }

    fn full(_: IVec3) -> u8 {
        0
    }

    #[test]
    fn first_update_meshes_everything_then_nothing() {
        let mut w = World::new();
        fill(&mut w, IVec3::ZERO, IVec3::new(40, 10, 10));
        let mut s = Scene::new();
        let u = s.update(&mut w, &full);
        assert_eq!(u.meshed, 3);
        assert_eq!(s.section_count(), 3);
        let v = s.version();
        assert_eq!(s.update(&mut w, &full), Update::default());
        assert_eq!(s.version(), v);
    }

    #[test]
    fn only_the_touched_section_and_its_neighbours_are_remeshed() {
        let mut w = World::new();
        fill(&mut w, IVec3::new(-64, 0, 0), IVec3::new(63, 15, 15));
        let mut s = Scene::new();
        s.update(&mut w, &full);
        assert_eq!(s.section_count(), 8);
        w.set(IVec3::new(5, 5, 5), BlockId::AIR);
        let u = s.update(&mut w, &full);
        // The edited section; its x neighbours already exist, others are empty.
        assert_eq!(u.meshed, 3);
        assert_eq!(u.removed, 0);
        // Far-away sections kept their very mesh.
        let far = Arc::as_ptr(s.mesh(IVec3::new(-4, 0, 0)).unwrap());
        w.set(IVec3::new(5, 5, 5), stone());
        s.update(&mut w, &full);
        assert_eq!(far, Arc::as_ptr(s.mesh(IVec3::new(-4, 0, 0)).unwrap()));
    }

    #[test]
    fn incremental_equals_a_fresh_scene_after_random_edits() {
        let mut w = World::new();
        fill(&mut w, IVec3::ZERO, IVec3::new(47, 20, 47));
        let mut s = Scene::new();
        s.update(&mut w, &full);
        let mut x = 12345u64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for round in 0..20 {
            for _ in 0..30 {
                let p = IVec3::new(
                    (next() % 60) as i32 - 6,
                    (next() % 30) as i32 - 4,
                    (next() % 60) as i32 - 6,
                );
                let b = if next() % 2 == 0 {
                    BlockId::AIR
                } else {
                    stone()
                };
                w.set(p, b);
            }
            s.update(&mut w, &full);
            let mut fresh = Scene::new();
            let mut copy = w.clone();
            fresh.update(&mut copy, &full);
            let sorted = |sc: &Scene| {
                let mut v: Vec<_> = sc
                    .meshes()
                    .map(|(k, m)| (k.to_array(), (**m).clone()))
                    .collect();
                v.sort_by_key(|(k, _)| *k);
                v
            };
            assert_eq!(sorted(&s), sorted(&fresh), "round {round}");
        }
    }

    #[test]
    fn emptied_sections_disappear() {
        let mut w = World::new();
        w.set(IVec3::ZERO, stone());
        let mut s = Scene::new();
        s.update(&mut w, &full);
        assert_eq!(s.section_count(), 1);
        w.set(IVec3::ZERO, BlockId::AIR);
        let u = s.update(&mut w, &full);
        assert_eq!(u.removed, 1);
        assert_eq!(s.section_count(), 0);
    }

    #[test]
    fn clearing_the_whole_world_drops_every_mesh() {
        let mut w = World::new();
        fill(&mut w, IVec3::ZERO, IVec3::new(40, 10, 10));
        let mut s = Scene::new();
        s.update(&mut w, &full);
        assert_eq!(s.section_count(), 3);
        w.clear_all();
        fill(&mut w, IVec3::new(200, 0, 0), IVec3::new(201, 1, 1));
        let u = s.update(&mut w, &full);
        assert_eq!(u.removed, 3);
        assert_eq!(s.section_count(), 1);
    }

    #[test]
    fn a_new_wanted_detail_remeshes_that_section() {
        let mut w = World::new();
        fill(&mut w, IVec3::ZERO, IVec3::splat(15));
        let mut s = Scene::new();
        s.update(&mut w, &full);
        assert_eq!(s.mesh(IVec3::ZERO).unwrap().lod, 0);
        let u = s.update(&mut w, &|_| 2);
        assert_eq!(u.meshed, 1);
        assert_eq!(s.mesh(IVec3::ZERO).unwrap().lod, 2);
        assert_eq!(s.update(&mut w, &|_| 2), Update::default());
    }

    #[test]
    fn region_filter_keeps_only_quads_inside() {
        let mut w = World::new();
        fill(&mut w, IVec3::ZERO, IVec3::new(31, 15, 15));
        let mut s = Scene::new();
        s.update(&mut w, &full);
        let all = s.quads(None).count();
        let half = s
            .quads(Some(IBox::new(IVec3::ZERO, IVec3::new(15, 15, 15))))
            .count();
        assert!(half > 0 && half < all);
        assert_eq!(
            s.quads(Some(IBox::new(IVec3::splat(100), IVec3::splat(101))))
                .count(),
            0
        );
    }
}
