//! Block states interned to small ids. [`BlockId::parse`] validates names
//! against the bundled registry; ids read from existing files skip that.

use cantera_core::blockstate::{base_id, is_air, join, properties};
use cantera_core::registry::BlockRegistry;
use cantera_core::{CanteraError, Result};
use rustc_hash::FxHashMap;
use std::sync::{Arc, OnceLock, RwLock};

/// A block state, interned for the whole process. Equal states always get
/// the same id; `BlockId(0)` is `minecraft:air`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct BlockId(pub(crate) u32);

/// "No edit here" in an [`crate::EditedWorld`] layer. Never interned and
/// never handed out of the crate: `name` and `is_air` would panic on it.
pub(crate) const NO_EDIT: BlockId = BlockId(u32::MAX);

/// Lowest Jaro-Winkler similarity for a "did you mean" suggestion.
const SUGGEST_MIN: f64 = 0.85;

type Table = (Vec<Arc<str>>, FxHashMap<Arc<str>, u32>);

fn interner() -> &'static RwLock<Table> {
    static INTERNER: OnceLock<RwLock<Table>> = OnceLock::new();
    INTERNER.get_or_init(|| {
        let air: Arc<str> = Arc::from("minecraft:air");
        let mut map = FxHashMap::default();
        map.insert(air.clone(), 0);
        RwLock::new((vec![air], map))
    })
}

fn intern_canonical(name: &str) -> BlockId {
    if let Some(&i) = interner().read().unwrap().1.get(name) {
        return BlockId(i);
    }
    let mut table = interner().write().unwrap();
    if let Some(&i) = table.1.get(name) {
        return BlockId(i);
    }
    let i = u32::try_from(table.0.len()).expect("more than u32::MAX block states");
    let name: Arc<str> = Arc::from(name);
    table.0.push(name.clone());
    table.1.insert(name, i);
    BlockId(i)
}

/// Trimmed, lowercase, with a namespace and the state keys sorted.
fn canonical(id: &str) -> String {
    let id = id.trim().to_lowercase();
    let base = base_id(&id).trim();
    let base = if base.contains(':') {
        base.to_string()
    } else {
        format!("minecraft:{base}")
    };
    join(&base, &properties(&id))
}

/// Whether `index` was ever handed out by the interner.
pub(crate) fn known(index: u32) -> bool {
    (index as usize) < interner().read().unwrap().0.len()
}

/// Every interned name, indexed by id: one lock for many lookups.
pub(crate) fn names() -> Vec<Arc<str>> {
    interner().read().unwrap().0.clone()
}

/// Interns `id` after canonicalizing it, without checking the registry:
/// for ids read from existing files, which may come from mods.
pub(crate) fn intern_unchecked(id: &str) -> BlockId {
    intern_canonical(&canonical(id))
}

fn suggest(base: &str) -> Option<String> {
    // Without the namespace: every id shares `minecraft:`, which would make
    // any short unknown name "similar" to any short block.
    let bare = |id: &str| id.strip_prefix("minecraft:").unwrap_or(id).to_string();
    let base = bare(base);
    BlockRegistry::bundled()
        .blocks
        .iter()
        .map(|b| (strsim::jaro_winkler(&base, &bare(&b.id)), &b.id))
        .filter(|(score, _)| *score >= SUGGEST_MIN)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id.clone())
}

impl BlockId {
    pub const AIR: BlockId = BlockId(0);

    /// Interns a block name such as `stone` or
    /// `minecraft:oak_stairs[facing=east]`, checking the block and the
    /// values of its known properties against the bundled registry.
    pub fn parse(id: &str) -> Result<BlockId> {
        let invalid = |reason: String, suggestion: Option<String>| CanteraError::InvalidBlock {
            given: id.to_string(),
            reason,
            suggestion,
        };
        let name = canonical(id);
        let base = base_id(&name);
        if base.len() <= "minecraft:".len() && base.starts_with("minecraft:") {
            return Err(invalid("empty block name".into(), None));
        }
        let Some(info) = BlockRegistry::bundled().get(base) else {
            return Err(invalid("unknown block".into(), suggest(base)));
        };
        for (key, value) in properties(&name) {
            if let Some(allowed) = info.properties.get(&key) {
                if !allowed.contains(&value) {
                    return Err(invalid(
                        format!(
                            "{key}={value} is not valid; {key} is one of {}",
                            allowed.join(", ")
                        ),
                        None,
                    ));
                }
            }
        }
        Ok(intern_canonical(&name))
    }

    /// The interned index: small, dense and stable for the whole process,
    /// handy for per-block lookup tables.
    pub fn index(self) -> u32 {
        self.0
    }

    /// The canonical name, e.g. `minecraft:oak_stairs[facing=east]`.
    pub fn name(self) -> Arc<str> {
        interner().read().unwrap().0[self.0 as usize].clone()
    }

    /// `true` for air, cave air and void air.
    pub fn is_air(self) -> bool {
        self == BlockId::AIR || is_air(&self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invalid(id: &str) -> (String, Option<String>) {
        match BlockId::parse(id) {
            Err(CanteraError::InvalidBlock {
                reason, suggestion, ..
            }) => (reason, suggestion),
            other => panic!("{id}: expected InvalidBlock, got {other:?}"),
        }
    }

    #[test]
    fn loose_names_canonicalize() {
        let a = BlockId::parse("stone").unwrap();
        assert_eq!(a, BlockId::parse("minecraft:stone").unwrap());
        assert_eq!(a, BlockId::parse(" Minecraft:Stone ").unwrap());
        assert_eq!(&*a.name(), "minecraft:stone");
    }

    #[test]
    fn state_order_and_spaces_do_not_matter() {
        assert_eq!(
            BlockId::parse("oak_stairs[ half=bottom , facing=north ]").unwrap(),
            BlockId::parse("minecraft:oak_stairs[facing=north,half=bottom]").unwrap()
        );
        assert_eq!(
            &*BlockId::parse("oak_stairs[ half=bottom , facing=north ]")
                .unwrap()
                .name(),
            "minecraft:oak_stairs[facing=north,half=bottom]"
        );
    }

    #[test]
    fn air_is_zero() {
        assert_eq!(BlockId::parse("air").unwrap(), BlockId::AIR);
        assert_eq!(BlockId::AIR, BlockId(0));
        assert!(BlockId::AIR.is_air());
        assert!(BlockId::parse("cave_air").unwrap().is_air());
        assert!(!BlockId::parse("stone").unwrap().is_air());
    }

    #[test]
    fn typo_suggests() {
        let (_, suggestion) = invalid("stone_brick");
        assert_eq!(suggestion.as_deref(), Some("minecraft:stone_bricks"));
        let msg = BlockId::parse("stone_brick").unwrap_err().to_string();
        assert!(msg.starts_with("invalid block \"stone_brick\": "), "{msg}");
        assert!(
            msg.ends_with("; did you mean minecraft:stone_bricks?"),
            "{msg}"
        );
        let (_, none) = invalid("qqqqqqqqqqqq");
        assert_eq!(none, None);
        // The shared `minecraft:` prefix must not make short names similar.
        for name in ["nope", "zzz", "foo", "xyz"] {
            assert_eq!(invalid(name).1, None, "{name}");
        }
        assert_eq!(
            invalid("oak_planks_").1.as_deref(),
            Some("minecraft:oak_planks")
        );
    }

    #[test]
    fn bad_property_value_fails() {
        let (reason, _) = invalid("oak_stairs[facing=up]");
        assert!(reason.contains("east, north, south, west"), "{reason}");
    }

    #[test]
    fn unchecked_keeps_modded_ids() {
        assert_eq!(&*intern_unchecked(" Foo:Bar ").name(), "foo:bar");
        assert!(BlockId::parse("foo:bar").is_err());
    }

    #[test]
    fn unknown_property_key_is_allowed() {
        assert!(BlockId::parse("oak_stairs[waterlogged=true]").is_ok());
    }

    #[test]
    fn interning_is_shared_across_threads() {
        let names: Vec<String> = BlockRegistry::bundled()
            .blocks
            .iter()
            .take(50)
            .map(|b| b.id.clone())
            .collect();
        let results: Vec<Vec<BlockId>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8)
                .map(|_| s.spawn(|| names.iter().map(|n| BlockId::parse(n).unwrap()).collect()))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for r in &results {
            assert_eq!(r, &results[0]);
        }
        for (id, name) in results[0].iter().zip(&names) {
            assert_eq!(&*id.name(), name.as_str());
        }
    }
}
