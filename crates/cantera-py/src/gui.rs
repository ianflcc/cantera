//! What the GUI worker (`cantera/_worker.py`) calls: the world a bare
//! `save()` handed over, and the section delta it sends back to the GUI.

use crate::errors::from_core;
use crate::world::PyWorld;
use cantera_world::{decode_known, encode_delta, encode_known};
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use std::cell::Cell;
use std::sync::Mutex;

/// The world the last bare `save()` showed, until the worker takes it.
static SHOWN: Mutex<Option<Py<PyWorld>>> = Mutex::new(None);

thread_local! {
    static SUPPRESS_SHOW: Cell<bool> = const { Cell::new(false) };
}

/// Lets a template use bare `save()` without selecting the displayed world.
/// Returns the previous setting so nested templates can restore it.
#[pyfunction]
pub fn _suppress_show(suppress: bool) -> bool {
    SUPPRESS_SHOW.replace(suppress)
}

/// Registers `w` as the world to show; the last call wins.
pub(crate) fn show(w: Py<PyWorld>) {
    if !SUPPRESS_SHOW.get() {
        *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(w);
    }
}

/// The world the last bare `save()` showed, or `None`; it is forgotten.
#[pyfunction]
pub fn _take_shown() -> Option<Py<PyWorld>> {
    SHOWN.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// The sections of `world` whose hash is not in `known` (the bytes of
/// `encode_known`), and the known ones it no longer has, as the bytes of
/// `encode_delta`. Hashing runs in parallel without the GIL.
#[pyfunction]
pub fn _delta<'py>(
    py: Python<'py>,
    world: PyRef<'_, PyWorld>,
    known: &[u8],
) -> PyResult<Bound<'py, PyBytes>> {
    let w = world.world();
    let out = py
        .detach(|| {
            let known = decode_known(known)?;
            let mut out = Vec::new();
            encode_delta(&w.delta_since(&known), &mut out)?;
            Ok(out)
        })
        .map_err(|e| from_core("_delta(known)", e))?;
    Ok(PyBytes::new(py, &out))
}

/// The hash of every section of `world`, as the bytes `_delta` takes for
/// `known`: what a side that was sent the whole world now holds.
#[pyfunction]
pub fn _hashes<'py>(py: Python<'py>, world: PyRef<'_, PyWorld>) -> Bound<'py, PyBytes> {
    let w = world.world();
    let out = py.detach(|| {
        let mut out = Vec::new();
        encode_known(&w.section_hashes(), &mut out);
        out
    });
    PyBytes::new(py, &out)
}
