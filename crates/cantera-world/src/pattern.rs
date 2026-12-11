//! What a shape is filled with: one block, or a seeded weighted mix.

use crate::block::BlockId;
use cantera_core::{CanteraError, Result};
use glam::IVec3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pattern {
    Block(BlockId),
    /// Each block picks an entry with probability proportional to its
    /// weight, from a hash of its position and `seed`: the same seed always
    /// gives the same world, whatever order the cells are visited in.
    Mix {
        entries: Vec<(BlockId, u32)>,
        seed: u64,
    },
}

/// A weighted mix; entries with weight 0 are dropped.
pub fn mix(entries: &[(BlockId, u32)], seed: u64) -> Result<Pattern> {
    let entries: Vec<(BlockId, u32)> = entries.iter().copied().filter(|e| e.1 > 0).collect();
    if entries.is_empty() {
        return Err(CanteraError::InvalidPattern(
            "a mix needs at least one block with a weight above 0".into(),
        ));
    }
    Ok(Pattern::Mix { entries, seed })
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

impl Pattern {
    pub fn at(&self, p: IVec3) -> BlockId {
        match self {
            Pattern::Block(b) => *b,
            Pattern::Mix { entries, seed } => {
                let packed = (p.x as u32 as u64 & 0x1F_FFFF)
                    | ((p.y as u32 as u64 & 0x1F_FFFF) << 21)
                    | ((p.z as u32 as u64 & 0x1F_FFFF) << 42);
                let hash = splitmix64(packed ^ splitmix64(*seed));
                let total: u64 = entries.iter().map(|e| e.1 as u64).sum();
                // 128 bits: weights near `u32::MAX` add up past 2^32.
                let mut pick = (((hash >> 32) as u128 * total as u128) >> 32) as u64;
                for &(b, w) in entries {
                    if pick < w as u64 {
                        return b;
                    }
                    pick -= w as u64;
                }
                entries[entries.len() - 1].0
            }
        }
    }
}
