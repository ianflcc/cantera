//! Patterns: what a shape is filled with.

use crate::block::{to_block, PyBlock};
use crate::errors::{describe, from_core};
use cantera_world::{BlockId, Pattern};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString, PyTuple};

/// A seeded, weighted mix of blocks, made with `mix()`.
///
/// Each block position picks its block from a hash of the position and the
/// seed: the same seed always builds the same thing, in any order and on any
/// number of threads.
#[pyclass(frozen, name = "Pattern", module = "cantera")]
#[derive(Clone)]
pub struct PyPattern(pub Pattern);

#[pymethods]
impl PyPattern {
    /// The block this pattern puts at `pos` (a `Block`).
    fn at(&self, pos: &Bound<'_, PyAny>) -> PyResult<PyBlock> {
        Ok(PyBlock(self.0.at(crate::geom::ivec3(pos, "pos")?)))
    }

    fn __repr__(&self) -> String {
        match &self.0 {
            Pattern::Block(b) => format!("Pattern({})", b.name()),
            Pattern::Mix { entries, seed } => {
                let parts: Vec<String> = entries
                    .iter()
                    .map(|(b, w)| format!("{} x{w}", b.name()))
                    .collect();
                format!("Pattern(mix of {}, seed={seed})", parts.join(", "))
            }
        }
    }
}

/// A weighted random mix of blocks.
///
/// `blocks` is a list of names (equal weights), a list of `(block, weight)`
/// pairs, or a dict `{block: weight}`. Weights are whole numbers; the seed
/// makes the result repeatable.
///
/// >>> mix({"stone_bricks": 6, "mossy_stone_bricks": 2}, seed=7)
/// >>> mix(["stone", "cobblestone", "andesite"])
#[pyfunction]
#[pyo3(signature = (blocks, seed=None), text_signature = "(blocks, seed=0)")]
pub fn mix(blocks: &Bound<'_, PyAny>, seed: Option<&Bound<'_, PyAny>>) -> PyResult<PyPattern> {
    const CALL: &str = "mix";
    // Any 64-bit integer, negative ones too (`hash(...)` is often negative).
    let seed = match seed {
        None => 0,
        Some(seed) => seed
            .extract::<u64>()
            .or_else(|_| seed.extract::<i64>().map(|s| s as u64))
            .map_err(|_| {
                PyTypeError::new_err(format!(
                    "{CALL}(seed): the seed must be a whole number of at most 64 bits, got {}",
                    describe(seed)
                ))
            })?,
    };
    let mut entries: Vec<(BlockId, u32)> = Vec::new();
    let weight = |w: &Bound<'_, PyAny>| -> PyResult<u32> {
        w.extract::<u32>().map_err(|_| {
            let message = format!(
                "{CALL}: a weight must be a whole number from 0 to 4294967295, got {}",
                describe(w)
            );
            // An integer out of range is a wrong value; anything else a wrong type.
            if w.extract::<i128>().is_ok() {
                PyValueError::new_err(message)
            } else {
                PyTypeError::new_err(message)
            }
        })
    };
    if let Ok(dict) = blocks.cast::<PyDict>() {
        for (b, w) in dict {
            entries.push((to_block(&b, CALL)?, weight(&w)?));
        }
    } else if blocks.cast::<PyString>().is_ok() {
        return Err(PyTypeError::new_err(format!(
            "{CALL}: expected a list of blocks, a list of (block, weight) pairs or a dict, got {}; for a single block pass it directly",
            describe(blocks)
        )));
    } else if blocks.try_iter().is_ok() {
        for item in blocks.try_iter()? {
            let item = item?;
            if let Ok(pair) = item.cast::<PyTuple>() {
                if pair.len() == 2 {
                    entries.push((
                        to_block(&pair.get_item(0)?, CALL)?,
                        weight(&pair.get_item(1)?)?,
                    ));
                    continue;
                }
            }
            if let Ok(pair) = item.cast::<PyList>() {
                if pair.len() == 2 {
                    entries.push((
                        to_block(&pair.get_item(0)?, CALL)?,
                        weight(&pair.get_item(1)?)?,
                    ));
                    continue;
                }
            }
            entries.push((to_block(&item, CALL)?, 1));
        }
    } else {
        return Err(PyTypeError::new_err(format!(
            "{CALL}: expected a list of blocks, a list of (block, weight) pairs or a dict, got {}",
            describe(blocks)
        )));
    }
    cantera_world::mix(&entries, seed)
        .map(PyPattern)
        .map_err(|e| from_core(CALL, e))
}

/// A pattern from a block name, a `Block` or a `Pattern`.
pub fn to_pattern(obj: &Bound<'_, PyAny>, call: &str) -> PyResult<Pattern> {
    if let Ok(p) = obj.cast::<PyPattern>() {
        return Ok(p.get().0.clone());
    }
    if obj.cast::<PyString>().is_ok() || obj.cast::<PyBlock>().is_ok() {
        return Ok(Pattern::Block(to_block(obj, call)?));
    }
    Err(PyTypeError::new_err(format!(
        "{call}: expected a block name (str), a Block or a mix(...) pattern, got {}",
        describe(obj)
    )))
}
