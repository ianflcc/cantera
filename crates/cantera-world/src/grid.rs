//! Bridge to `cantera-core`'s dense [`BlockGrid`], so the converter and
//! the GUI can hand their results to a world and back.

use crate::block::{intern_unchecked, BlockId};
use crate::geom::IBox;
use crate::world::World;
use cantera_core::grid::check_size;
use cantera_core::{BlockGrid, CanteraError, Result};
use glam::IVec3;
use rayon::prelude::*;
use rustc_hash::FxHashMap;

impl World {
    /// A world holding `g` with its cell `(0, 0, 0)` at `origin`. Ids are
    /// taken as they are (mods included), only canonicalized.
    pub fn from_grid(g: &BlockGrid, origin: IVec3) -> World {
        let ids: Vec<BlockId> = g.palette.iter().map(|n| intern_unchecked(n)).collect();
        let (w, l) = (g.size.x as usize, g.size.z as usize);
        let cells: Vec<(IVec3, BlockId)> = g
            .cells
            .iter()
            .enumerate()
            .filter(|(_, &c)| ids[c as usize] != BlockId::AIR)
            .map(|(i, &c)| {
                let p = IVec3::new((i % w) as i32, (i / (w * l)) as i32, (i / w % l) as i32);
                (origin + p, ids[c as usize])
            })
            .collect();
        let mut world = World::new();
        world.set_many(&cells);
        world
    }

    /// The blocks of `region` as a dense grid; `palette[0]` is air and the
    /// rest follow their first appearance in cell order.
    pub fn to_grid(&self, region: &IBox) -> Result<BlockGrid> {
        let size = region.size();
        check_size(size)?;
        let (w, l) = (size.x as usize, size.z as usize);
        let mut index: FxHashMap<BlockId, u16> = FxHashMap::default();
        index.insert(BlockId::AIR, 0);
        let mut palette = vec!["minecraft:air".to_string()];
        let mut cells = Vec::with_capacity(region.volume() as usize);
        let mut layer = vec![BlockId::AIR; w * l];
        for y in region.min.y..=region.max.y {
            layer.par_chunks_mut(w).enumerate().for_each(|(z, row)| {
                let z = region.min.z + z as i32;
                for (x, cell) in row.iter_mut().enumerate() {
                    *cell = self.get(IVec3::new(region.min.x + x as i32, y, z));
                }
            });
            for &id in &layer {
                let next = palette.len();
                let i = match index.get(&id) {
                    Some(&i) => i,
                    None => {
                        let i = u16::try_from(next)
                            .map_err(|_| CanteraError::TooManyBlockStates { count: next + 1 })?;
                        index.insert(id, i);
                        palette.push(id.name().to_string());
                        i
                    }
                };
                cells.push(i);
            }
        }
        Ok(BlockGrid {
            size,
            palette,
            cells,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::UVec3;

    /// 2×3×4 grid with air and three blocks, every cell set.
    pub(crate) fn sample(palette: &[&str]) -> BlockGrid {
        let size = UVec3::new(2, 3, 4);
        let n = (size.x * size.y * size.z) as usize;
        BlockGrid {
            size,
            palette: palette.iter().map(|s| s.to_string()).collect(),
            cells: (0..n)
                .map(|i| ((i * 7 + i / 5) % palette.len()) as u16)
                .collect(),
        }
    }

    #[test]
    fn grid_roundtrip() {
        let origin = IVec3::new(-5, 0, 3);
        for palette in [
            &[
                "minecraft:air",
                "minecraft:stone",
                "minecraft:dirt",
                "minecraft:glass",
            ][..],
            &[
                "minecraft:air",
                "minecraft:oak_stairs[facing=east,half=bottom]",
                "minecraft:oak_stairs[facing=west,half=top]",
            ][..],
        ] {
            let g = sample(palette);
            let w = World::from_grid(&g, origin);
            let region = IBox::new(origin, origin + g.size.as_ivec3() - IVec3::ONE);
            let back = w.to_grid(&region).unwrap();
            assert_eq!(back.size, g.size);
            assert_eq!(back.palette[0], "minecraft:air");
            for i in 0..g.cells.len() {
                assert_eq!(
                    back.palette[back.cells[i] as usize], g.palette[g.cells[i] as usize],
                    "cell {i}"
                );
            }
            assert_eq!(back.counts(), g.counts());
            // Palette in order of first appearance.
            let mut seen = vec![0u16];
            for &c in &back.cells {
                if !seen.contains(&c) {
                    assert_eq!(c as usize, seen.len());
                    seen.push(c);
                }
            }
        }
    }

    #[test]
    fn to_grid_rejects_huge_regions() {
        let w = World::new();
        let region = IBox::new(IVec3::ZERO, IVec3::new(9999, 383, 9999));
        assert!(matches!(
            w.to_grid(&region),
            Err(CanteraError::TooLarge { .. })
        ));
    }

    #[test]
    fn from_grid_keeps_unknown_ids() {
        let g = sample(&["minecraft:air", "foo:bar", "minecraft:stone"]);
        let w = World::from_grid(&g, IVec3::ZERO);
        let back = w
            .to_grid(&IBox::new(IVec3::ZERO, g.size.as_ivec3() - IVec3::ONE))
            .unwrap();
        assert!(back.palette.contains(&"foo:bar".to_string()));
        assert_eq!(back.counts(), g.counts());
    }
}
