//! `Template`: a piece of build that is pasted again and again.

use crate::errors::{from_core, with_call, CanteraWarning, EmptyWorldError};
use crate::geom::{ivec3, PyBox, PyVec3};
use cantera_core::{
    CollectReport, FillMode, GridParams, ModelParams, PaletteSource, Pipeline, SizeSpec, Up,
    PRESETS,
};
use cantera_world::{IVec3, Orient, PasteMode, Template};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use std::path::PathBuf;

/// A region of blocks with an anchor point; `World.paste` puts it anywhere.
///
/// Get one from `World.copy(region)`, `load("house.schem")`,
/// `from_model("statue.glb", height=40)` or `template("tower.py")`.
/// Pasting the same template many times at multiples of 16 blocks into empty
/// space shares memory: a city of identical houses costs about one house.
#[pyclass(frozen, name = "Template", module = "cantera")]
#[derive(Clone)]
pub struct PyTemplate(pub Template);

#[pymethods]
impl PyTemplate {
    /// The box the template covers, in its own coordinates (air inside it
    /// counts: a `replace` paste clears it).
    #[getter]
    fn bounds(&self) -> PyBox {
        PyBox(self.0.bounds())
    }

    /// The point that lands on the paste position.
    #[getter]
    fn anchor(&self) -> PyVec3 {
        PyVec3(self.0.anchor())
    }

    /// Width, height and depth of the box.
    #[getter]
    fn size(&self) -> PyVec3 {
        PyVec3(self.0.bounds().size().as_ivec3())
    }

    /// The same blocks with another anchor (a position inside or outside the
    /// box, in the template's own coordinates).
    fn with_anchor(&self, py: Python<'_>, anchor: &Bound<'_, PyAny>) -> PyResult<PyTemplate> {
        let a = ivec3(anchor, "anchor")
            .map_err(|e| with_call(py, "Template.with_anchor", "anchor", e))?;
        Ok(PyTemplate(self.0.with_anchor(a)))
    }

    /// Number of non-air blocks.
    fn __len__(&self, py: Python<'_>) -> usize {
        py.detach(|| self.0.block_count()) as usize
    }

    fn __repr__(&self, py: Python<'_>) -> String {
        let b = self.0.bounds();
        let n = py.detach(|| self.0.block_count());
        format!(
            "Template({} blocks, {} x {} x {}, anchor={:?})",
            n,
            b.size().x,
            b.size().y,
            b.size().z,
            self.0.anchor().to_array()
        )
    }
}

/// `rotate` (0/90/180/270, also negative) and `mirror` as an [`Orient`].
pub fn orient(rotate: i64, mirror: Option<&str>) -> PyResult<Orient> {
    if rotate % 90 != 0 {
        return Err(PyValueError::new_err(format!(
            "World.paste(rotate): expected a multiple of 90 degrees (0, 90, 180, 270), got {rotate}"
        )));
    }
    let (mirror_x, mirror_z) = match mirror {
        None | Some("") | Some("none") => (false, false),
        Some("x") => (true, false),
        Some("z") => (false, true),
        Some("xz") | Some("zx") => (true, true),
        Some(other) => {
            return Err(PyValueError::new_err(format!(
                "World.paste(mirror): expected \"x\", \"z\", \"xz\" or None, got {other:?}"
            )))
        }
    };
    Ok(Orient {
        quarter_turns: (rotate / 90).rem_euclid(4) as u8,
        mirror_x,
        mirror_z,
    })
}

pub fn mode(name: &str) -> PyResult<PasteMode> {
    Ok(match name {
        "replace" => PasteMode::Replace,
        "ignore_air" => PasteMode::IgnoreAir,
        "only_air" => PasteMode::OnlyAir,
        other => {
            return Err(PyValueError::new_err(format!(
                "World.paste(mode): expected \"replace\", \"ignore_air\" or \"only_air\", got {other:?}"
            )))
        }
    })
}

/// Reads a `.schem`, `.litematic` or vanilla `.nbt` structure file.
///
/// The template's box is the file's size with its corner at (0, 0, 0);
/// `anchor` picks the point that lands on the paste position (default: that
/// corner).
#[pyfunction]
#[pyo3(signature = (path, anchor=None))]
pub fn load(
    py: Python<'_>,
    path: PathBuf,
    anchor: Option<&Bound<'_, PyAny>>,
) -> PyResult<PyTemplate> {
    let anchor = match anchor {
        Some(a) if !a.is_none() => {
            ivec3(a, "anchor").map_err(|e| with_call(py, "load", "anchor", e))?
        }
        _ => IVec3::ZERO,
    };
    let t = py
        .detach(|| Template::load(&path, anchor))
        .map_err(|e| from_core(&format!("load({})", path.display()), e))?;
    Ok(PyTemplate(t))
}

/// Converts a 3D model (`.obj`, `.glb`, `.gltf`, `.stl`) into a template.
///
/// Give at most one of `size` (longest side in blocks), `height` or `scale`
/// (blocks per model unit); the default is `size=64`. `palette` is a preset
/// (`"all"`, `"survival"`, `"wool"`, `"concrete"`, `"terracotta"`) or the
/// path of a block list. `solid=True` fills the inside, `block` forces one
/// block for everything, `exclude` removes blocks from the palette and `up`
/// is `"y"` or `"z"` (STL files default to z). `slopes=True` uses slabs and
/// stairs where the surface slopes; `glass=True` makes stained glass of
/// translucent texture pixels instead of dropping them.
#[pyfunction]
#[pyo3(signature = (path, *, size=None, height=None, scale=None, up=None, palette="all", solid=false, block=None, interior=None, exclude=None, anchor=None, slopes=false, glass=false))]
#[allow(clippy::too_many_arguments)]
pub fn from_model(
    py: Python<'_>,
    path: PathBuf,
    size: Option<u32>,
    height: Option<u32>,
    scale: Option<f32>,
    up: Option<&str>,
    palette: &str,
    solid: bool,
    block: Option<String>,
    interior: Option<String>,
    exclude: Option<Vec<String>>,
    anchor: Option<&Bound<'_, PyAny>>,
    slopes: bool,
    glass: bool,
) -> PyResult<PyTemplate> {
    const CALL: &str = "from_model";
    let given = [size.is_some(), height.is_some(), scale.is_some()]
        .iter()
        .filter(|g| **g)
        .count();
    if given > 1 {
        return Err(PyValueError::new_err(format!(
            "{CALL}(size, height, scale): give only one of them"
        )));
    }
    let spec = match (size, height, scale) {
        (Some(n), _, _) if n >= 1 => SizeSpec::Size(n),
        (_, Some(n), _) if n >= 1 => SizeSpec::Height(n),
        (_, _, Some(s)) if s.is_finite() && s > 0.0 => SizeSpec::Scale(s),
        (None, None, None) => SizeSpec::Size(64),
        _ => {
            return Err(PyValueError::new_err(format!(
                "{CALL}(size, height, scale): must be positive"
            )))
        }
    };
    let up = match up {
        None => None,
        Some("y") | Some("Y") => Some(Up::Y),
        Some("z") | Some("Z") => Some(Up::Z),
        Some(o) => {
            return Err(PyValueError::new_err(format!(
                "{CALL}(up): expected \"y\" or \"z\", got {o:?}"
            )))
        }
    };
    let source = if PRESETS.contains(&palette) {
        PaletteSource::Preset(palette.to_string())
    } else if std::path::Path::new(palette).is_file() {
        PaletteSource::File(PathBuf::from(palette))
    } else {
        return Err(PyValueError::new_err(format!(
            "{CALL}(palette): expected one of {} or the path of a block list, got {palette:?}",
            PRESETS.join(", ")
        )));
    };
    let anchor = match anchor {
        Some(a) if !a.is_none() => {
            ivec3(a, "anchor").map_err(|e| with_call(py, CALL, "anchor", e))?
        }
        _ => IVec3::ZERO,
    };
    let grid_params = GridParams {
        fill: if solid {
            FillMode::Solid
        } else {
            FillMode::Hollow
        },
        interior,
        palette: source,
        exclude: exclude.unwrap_or_default().into_iter().collect(),
        block,
        slopes,
        glass,
        ..GridParams::default()
    };
    let report = CollectReport::default();
    let name = path.display().to_string();
    let grid = py
        .detach(|| -> cantera_core::Result<_> {
            let mut pipeline = Pipeline::open(&path, &report)?;
            let sampled = pipeline.sample(&ModelParams { size: spec, up }, &report)?;
            pipeline.grid(&sampled, &grid_params, &report)
        })
        .map_err(|e| from_core(&format!("{CALL}({name})"), e))?;
    for w in report.warnings() {
        let msg = std::ffi::CString::new(w.to_string()).unwrap_or_default();
        PyErr::warn(py, &py.get_type::<CanteraWarning>(), &msg, 1)?;
    }
    if grid.total_blocks() == 0 {
        return Err(EmptyWorldError::new_err(format!(
            "{CALL}({name}): the model produced no blocks; try a bigger size"
        )));
    }
    Ok(PyTemplate(Template::from_grid(&grid, anchor)))
}

/// Anything `paste` accepts as the thing to paste.
pub fn to_template(obj: &Bound<'_, PyAny>) -> PyResult<Template> {
    if let Ok(t) = obj.cast::<PyTemplate>() {
        return Ok(t.get().0.clone());
    }
    if let Ok(w) = obj.cast::<crate::world::PyWorld>() {
        let w = w.try_borrow()?;
        return Template::from_world(w.world(), IVec3::ZERO).ok_or_else(|| {
            EmptyWorldError::new_err("World.paste(template): the world to paste has no blocks")
        });
    }
    Err(PyTypeError::new_err(format!(
        "World.paste(template): expected a Template (from World.copy(region), load(...), from_model(...) or template(...)) or a World, got {}",
        crate::errors::describe(obj)
    )))
}
