//! Python bindings: `import cantera` builds Minecraft structures from a
//! script. Python gives the orders; every operation that does real work is a
//! single call into `cantera-world`, runs in parallel and releases the GIL.

mod block;
mod check;
mod errors;
mod geom;
mod gui;
mod pattern;
mod render;
mod shapes;
mod template;
mod terrain;
mod world;

use pyo3::prelude::*;
use std::path::PathBuf;

/// Load a Minecraft client jar and optional resource packs for blocks and rendering.
#[pyfunction]
#[pyo3(signature = (jar, packs = None))]
fn use_client(jar: &Bound<'_, PyAny>, packs: Option<Vec<PathBuf>>) -> PyResult<usize> {
    let jars = if let Ok(path) = jar.extract::<PathBuf>() {
        vec![path]
    } else {
        jar.extract::<Vec<PathBuf>>()?
    };
    if jars.is_empty() {
        return Err(pyo3::exceptions::PyValueError::new_err(
            "jar must not be empty",
        ));
    }
    let catalog = cantera_core::catalog::BlockCatalog::from_client(
        &jars,
        &packs.unwrap_or_default(),
        &cantera_core::NoReport,
    )
    .map_err(|e| errors::from_core("use_client", e))?;
    let count = catalog.blocks().len();
    cantera_core::catalog::install(catalog);
    Ok(count)
}

#[pymodule]
fn _cantera(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(use_client, m)?)?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_class::<geom::PyVec3>()?;
    m.add_class::<geom::PyBox>()?;
    m.add_class::<block::PyBlock>()?;
    m.add_class::<pattern::PyPattern>()?;
    m.add_class::<shapes::PySphere>()?;
    m.add_class::<shapes::PyEllipsoid>()?;
    m.add_class::<shapes::PyCylinder>()?;
    m.add_class::<shapes::PyPolygon>()?;
    m.add_class::<world::PyWorld>()?;
    m.add_class::<world::PyStats>()?;
    m.add_class::<check::PyIssue>()?;
    m.add_class::<check::PyCheckReport>()?;
    m.add_class::<render::PyImage>()?;
    m.add_class::<template::PyTemplate>()?;
    m.add_function(wrap_pyfunction!(template::load, m)?)?;
    m.add_function(wrap_pyfunction!(template::from_model, m)?)?;
    m.add_class::<world::PySaveSummary>()?;
    m.add_class::<world::PyWorldSummary>()?;
    m.add_class::<world::PyPartInfo>()?;
    m.add_class::<world::PyPartsSummary>()?;
    m.add_function(wrap_pyfunction!(gui::_take_shown, m)?)?;
    m.add_function(wrap_pyfunction!(gui::_suppress_show, m)?)?;
    m.add_function(wrap_pyfunction!(gui::_delta, m)?)?;
    m.add_function(wrap_pyfunction!(gui::_hashes, m)?)?;
    m.add_function(wrap_pyfunction!(pattern::mix, m)?)?;
    m.add_function(wrap_pyfunction!(terrain::block_id, m)?)?;
    m.add_function(wrap_pyfunction!(terrain::block_name, m)?)?;
    m.add_function(wrap_pyfunction!(terrain::noise_grid, m)?)?;
    m.add_function(wrap_pyfunction!(block::find_blocks, m)?)?;
    m.add_function(wrap_pyfunction!(block::block_info, m)?)?;
    m.add_function(wrap_pyfunction!(block::families, m)?)?;
    m.add_function(wrap_pyfunction!(block::versions, m)?)?;
    m.add("CanteraError", py.get_type::<errors::CanteraError>())?;
    m.add("BlockError", py.get_type::<errors::BlockError>())?;
    m.add("PatternError", py.get_type::<errors::PatternError>())?;
    m.add("VersionError", py.get_type::<errors::VersionError>())?;
    m.add("EmptyWorldError", py.get_type::<errors::EmptyWorldError>())?;
    m.add("CanteraWarning", py.get_type::<errors::CanteraWarning>())?;
    Ok(())
}
