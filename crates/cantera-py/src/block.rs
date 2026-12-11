//! `Block`, and the discovery helpers an agent uses to find valid names.

use crate::errors::{describe, from_core, BlockError};
use cantera_core::blockstate::{base_id, join, properties};
use cantera_core::registry::BlockRegistry;
use cantera_world::BlockId;
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyString};
use std::collections::BTreeMap;

/// A Minecraft block state such as `oak_stairs[facing=north,half=bottom]`.
///
/// Anywhere a block is expected you can pass a plain string
/// (`"stone"`, `"minecraft:oak_stairs[facing=east]"`) and it is checked the
/// same way. A name that does not exist raises `BlockError` with the
/// closest valid name.
#[pyclass(frozen, eq, hash, name = "Block", module = "cantera")]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PyBlock(pub BlockId);

#[pymethods]
impl PyBlock {
    /// `Block("oak_stairs", facing="north", half="bottom")`. Booleans and
    /// numbers are turned into the text Minecraft uses (`waterlogged=True`
    /// becomes `waterlogged=true`).
    #[new]
    #[pyo3(signature = (name, **props))]
    fn new(name: &str, props: Option<&Bound<'_, PyDict>>) -> PyResult<Self> {
        let mut full = name.trim().to_string();
        if let Some(props) = props.filter(|p| !p.is_empty()) {
            let mut merged = properties(&full.to_lowercase());
            for (key, value) in props {
                merged.insert(key.extract::<String>()?, state_value(&value)?);
            }
            full = join(base_id(&full.to_lowercase()), &merged);
        }
        parse(&full, "Block").map(PyBlock)
    }

    /// The full name: `minecraft:oak_stairs[facing=north,half=bottom]`.
    #[getter]
    fn name(&self) -> String {
        self.0.name().to_string()
    }

    /// The block without its state: `minecraft:oak_stairs`.
    #[getter]
    fn id(&self) -> String {
        let name = self.0.name();
        base_id(&name).to_string()
    }

    /// The state values this block has, as a dict.
    #[getter]
    fn properties(&self) -> BTreeMap<String, String> {
        properties(&self.0.name())
    }

    /// `True` for air, cave air and void air.
    #[getter]
    fn is_air(&self) -> bool {
        self.0.is_air()
    }

    /// The same block with some state values changed:
    /// `stairs.with_state(facing="south")`.
    #[pyo3(signature = (**props))]
    fn with_state(&self, props: Option<&Bound<'_, PyDict>>) -> PyResult<PyBlock> {
        let name = self.0.name();
        let mut merged = properties(&name);
        for (key, value) in props.into_iter().flatten() {
            merged.insert(key.extract::<String>()?, state_value(&value)?);
        }
        parse(&join(base_id(&name), &merged), "Block.with_state").map(PyBlock)
    }

    fn __str__(&self) -> String {
        self.0.name().to_string()
    }

    fn __repr__(&self) -> String {
        format!("Block('{}')", self.0.name())
    }
}

fn state_value(v: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(b) = v.cast::<PyBool>() {
        return Ok(b.is_true().to_string());
    }
    if let Ok(s) = v.cast::<PyString>() {
        return Ok(s.to_string());
    }
    if let Ok(n) = v.extract::<i64>() {
        return Ok(n.to_string());
    }
    Err(PyTypeError::new_err(format!(
        "block state values must be str, bool or int, got {}",
        describe(v)
    )))
}

fn parse(name: &str, call: &str) -> PyResult<BlockId> {
    BlockId::parse(name).map_err(|e| from_core(call, e))
}

/// A block from a `Block` or a string; `what` names the argument.
pub fn to_block(obj: &Bound<'_, PyAny>, call: &str) -> PyResult<BlockId> {
    if let Ok(b) = obj.cast::<PyBlock>() {
        return Ok(b.get().0);
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return parse(&s.to_string(), call);
    }
    Err(PyTypeError::new_err(format!(
        "{call}: expected a block name (str) or a Block, got {}",
        describe(obj)
    )))
}

/// Block names containing `query`, best matches first.
///
/// Searching `"stair"` finds `minecraft:oak_stairs`, `minecraft:stone_stairs`
/// and so on; use it to find the exact name of a block.
#[pyfunction]
#[pyo3(signature = (query, limit=40))]
pub fn find_blocks(query: &str, limit: usize) -> Vec<String> {
    let q = query.trim().to_lowercase().replace(' ', "_");
    let q = q.strip_prefix("minecraft:").unwrap_or(&q).to_string();
    let mut hits: Vec<(u8, &str)> = BlockRegistry::bundled()
        .blocks
        .iter()
        .filter_map(|b| {
            let short = b.id.strip_prefix("minecraft:").unwrap_or(&b.id);
            let rank = if short == q {
                0
            } else if short.starts_with(&q) {
                1
            } else if short.ends_with(&q) {
                2
            } else if short.contains(&q) {
                3
            } else {
                return None;
            };
            Some((rank, b.id.as_str()))
        })
        .collect();
    hits.sort();
    hits.into_iter()
        .take(limit)
        .map(|(_, id)| id.to_string())
        .collect()
}

/// What a block is: when it was added and the values of each state
/// property, e.g. `{"facing": ["east", "north", ...], "half": [...]}`.
#[pyfunction]
pub fn block_info(py: Python<'_>, name: &str) -> PyResult<Py<PyDict>> {
    let id = parse(base_id(name.trim()), "block_info")?;
    let full = id.name();
    let info = BlockRegistry::bundled()
        .get(base_id(&full))
        .ok_or_else(|| {
            BlockError::new_err(format!("block_info: {full} is not in the block registry"))
        })?;
    let out = PyDict::new(py);
    out.set_item("id", &info.id)?;
    out.set_item("added", &info.added)?;
    out.set_item("properties", &info.properties)?;
    Ok(out.unbind())
}

/// The Minecraft versions cantera can write for, oldest first.
#[pyfunction]
pub fn versions() -> Vec<String> {
    cantera_core::version::VERSIONS
        .iter()
        .map(|v| v.name.to_string())
        .collect()
}
