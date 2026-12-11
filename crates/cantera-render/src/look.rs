//! How a block looks from far away: a flat color, translucent or not.

use cantera_core::blockstate::base_id;
use cantera_core::BlockTable;
use cantera_world::BlockId;
use rustc_hash::FxHashMap;
use std::sync::{OnceLock, RwLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub rgb: [u8; 3],
    /// 255 is opaque; lower values let what is behind show through.
    pub alpha: u8,
    /// Nothing to draw (air, light, barrier...).
    pub invisible: bool,
}

fn table() -> &'static FxHashMap<String, [u8; 3]> {
    static TABLE: OnceLock<FxHashMap<String, [u8; 3]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        BlockTable::bundled()
            .map(|t| t.blocks.into_iter().map(|b| (b.id, b.rgb)).collect())
            .unwrap_or_default()
    })
}

fn cache() -> &'static RwLock<Vec<Option<Look>>> {
    static CACHE: OnceLock<RwLock<Vec<Option<Look>>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(Vec::new()))
}

/// A stable color for a name the table does not know.
fn hashed(name: &str) -> [u8; 3] {
    let mut h: u32 = 2166136261;
    for b in name.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(16777619);
    }
    [
        96 + (h & 0x7f) as u8,
        96 + ((h >> 8) & 0x7f) as u8,
        96 + ((h >> 16) & 0x7f) as u8,
    ]
}

fn compute(id: BlockId) -> Look {
    let name = id.name();
    let base = base_id(&name);
    let short = base.strip_prefix("minecraft:").unwrap_or(base);
    let invisible = id.is_air()
        || matches!(
            short,
            "light" | "barrier" | "structure_void" | "structure_block" | "jigsaw"
        );
    let rgb = table().get(base).copied().unwrap_or_else(|| hashed(base));
    let alpha = if short.ends_with("glass") || short.ends_with("glass_pane") {
        110
    } else if short == "water" {
        150
    } else if short == "ice" || short == "frosted_ice" {
        160
    } else if short == "slime_block" || short == "honey_block" {
        170
    } else {
        255
    };
    Look {
        rgb,
        alpha,
        invisible,
    }
}

/// The look of `id`, computed once per block state.
pub fn look(id: BlockId) -> Look {
    let i = id.index() as usize;
    if let Some(Some(l)) = cache().read().unwrap().get(i) {
        return *l;
    }
    let l = compute(id);
    let mut c = cache().write().unwrap();
    if c.len() <= i {
        c.resize(i + 1, None);
    }
    c[i] = Some(l);
    l
}
