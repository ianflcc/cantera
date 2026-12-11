//! `World.render`: a picture of the build, so a script (or an agent) can see
//! what it made.

use crate::errors::{with_call, EmptyWorldError};
use crate::geom::{dvec3, to_box};
use cantera_render::{Backend, Image, Options, RenderError, Renderer, Side, View};
use cantera_world::{IBox, World};
use pyo3::exceptions::{PyOSError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use std::path::{Path, PathBuf};

/// A rendered picture.
///
/// `w.render("shot.png")` writes the file and returns this; `.png()` gives
/// the PNG bytes and `.pixel(x, y)` one RGBA pixel (row 0 is the top).
#[pyclass(frozen, name = "Image", module = "cantera")]
pub struct PyImage {
    image: Image,
    backend: &'static str,
    path: Option<String>,
    quads: usize,
}

#[pymethods]
impl PyImage {
    /// Width in pixels.
    #[getter]
    fn width(&self) -> u32 {
        self.image.width
    }

    /// Height in pixels.
    #[getter]
    fn height(&self) -> u32 {
        self.image.height
    }

    /// `"gpu"` or `"cpu"`: which engine drew it.
    #[getter]
    fn backend(&self) -> &'static str {
        self.backend
    }

    /// The file it was saved to, or `None`.
    #[getter]
    fn path(&self) -> Option<String> {
        self.path.clone()
    }

    /// Number of rectangles that were drawn (after merging faces).
    #[getter]
    fn quads(&self) -> usize {
        self.quads
    }

    /// The `(r, g, b, a)` of pixel `(x, y)`, row 0 at the top.
    fn pixel(&self, x: u32, y: u32) -> PyResult<(u8, u8, u8, u8)> {
        if x >= self.image.width || y >= self.image.height {
            return Err(PyValueError::new_err(format!(
                "Image.pixel(x, y): ({x}, {y}) is outside the {}x{} picture",
                self.image.width, self.image.height
            )));
        }
        let p = self.image.pixel(x, y);
        Ok((p[0], p[1], p[2], p[3]))
    }

    /// The picture as PNG bytes.
    fn png<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = self
            .image
            .to_png()
            .map_err(|e| PyOSError::new_err(format!("Image.png(): {e}")))?;
        Ok(PyBytes::new(py, &bytes))
    }

    /// Raw pixels: `width * height * 4` bytes, RGBA, row 0 first.
    fn rgba<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.image.rgba)
    }

    /// Writes the picture as a PNG file.
    fn save(&self, py: Python<'_>, path: PathBuf) -> PyResult<()> {
        py.detach(|| cantera_render::save_png(&self.image, &path))
            .map_err(|e| to_py("Image.save", e))
    }

    fn __repr__(&self) -> String {
        format!(
            "Image({}x{}, {}{})",
            self.image.width,
            self.image.height,
            self.backend,
            self.path
                .as_ref()
                .map(|p| format!(", saved to {p}"))
                .unwrap_or_default()
        )
    }
}

fn to_py(call: &str, e: RenderError) -> PyErr {
    match e {
        RenderError::Empty => EmptyWorldError::new_err(format!("{call}: {e}")),
        RenderError::BadSize(_) => PyValueError::new_err(format!("{call}: {e}")),
        RenderError::NoGpu(_) => PyRuntimeError::new_err(format!("{call}: {e}")),
        RenderError::Png(_) => PyOSError::new_err(format!("{call}: {e}")),
    }
}

/// Keeps meshes between renders of one world.
#[derive(Default)]
pub struct RenderCache(pub Renderer);

const VIEWS: &str = "\"iso\", \"top\", \"side\", \"slice\" or \"free\"";

fn side(name: &str) -> PyResult<Side> {
    Ok(match name {
        "north" | "n" => Side::North,
        "south" | "s" => Side::South,
        "east" | "e" => Side::East,
        "west" | "w" => Side::West,
        _ => {
            return Err(PyValueError::new_err(format!(
            "World.render(side): expected \"north\", \"south\", \"east\" or \"west\", got {name:?}"
        )))
        }
    })
}

fn corner(angle: &Bound<'_, PyAny>) -> PyResult<u8> {
    if let Ok(n) = angle.extract::<i64>() {
        return Ok(n.rem_euclid(4) as u8);
    }
    if let Ok(s) = angle.extract::<String>() {
        return match s.as_str() {
            "ne" => Ok(0),
            "se" => Ok(1),
            "sw" => Ok(2),
            "nw" => Ok(3),
            _ => Err(PyValueError::new_err(format!(
                "World.render(angle): expected 0-3 or \"ne\", \"se\", \"sw\", \"nw\", got {s:?}"
            ))),
        };
    }
    Err(PyTypeError::new_err(
        "World.render(angle): expected 0-3 or \"ne\", \"se\", \"sw\", \"nw\"",
    ))
}

fn size_pair(size: &Bound<'_, PyAny>) -> PyResult<(u32, u32)> {
    let err = || {
        PyTypeError::new_err(
            "World.render(size): expected (width, height) in pixels, e.g. (1024, 768)",
        )
    };
    let (w, h): (i64, i64) = size.extract().map_err(|_| err())?;
    if w < 1 || h < 1 || w > i64::from(u32::MAX) || h > i64::from(u32::MAX) {
        return Err(PyValueError::new_err(format!(
            "World.render(size): width and height must be at least 1, got ({w}, {h})"
        )));
    }
    Ok((w as u32, h as u32))
}

pub struct Args<'a, 'py> {
    pub path: Option<PathBuf>,
    pub view: &'a str,
    pub angle: Option<&'a Bound<'py, PyAny>>,
    pub side: &'a str,
    pub y: Option<i32>,
    pub size: Option<&'a Bound<'py, PyAny>>,
    pub region: Option<&'a Bound<'py, PyAny>>,
    pub eye: Option<&'a Bound<'py, PyAny>>,
    pub target: Option<&'a Bound<'py, PyAny>>,
    pub fov: f32,
    pub grid: bool,
    pub axes: bool,
    pub backend: &'a str,
    pub background: Option<(u8, u8, u8)>,
    pub supersample: u32,
}

pub fn render(
    py: Python<'_>,
    world: &mut World,
    cache: &mut RenderCache,
    a: Args<'_, '_>,
) -> PyResult<PyImage> {
    const CALL: &str = "World.render";
    let (width, height) = match a.size {
        Some(s) => size_pair(s)?,
        None => (1024, 768),
    };
    let region: Option<IBox> = match a.region {
        Some(r) if !r.is_none() => {
            Some(to_box(r, "region").map_err(|e| with_call(py, CALL, "region", e))?)
        }
        _ => None,
    };
    let backend = match a.backend {
        "auto" => Backend::Auto,
        "gpu" => Backend::Gpu,
        "cpu" => Backend::Cpu,
        other => {
            return Err(PyValueError::new_err(format!(
                "{CALL}(backend): expected \"auto\", \"gpu\" or \"cpu\", got {other:?}"
            )))
        }
    };
    if !(1..=4).contains(&a.supersample) {
        return Err(PyValueError::new_err(format!(
            "{CALL}(supersample): expected 1 to 4, got {}",
            a.supersample
        )));
    }
    let background = a
        .background
        .map_or([24, 28, 38, 255], |(r, g, b)| [r, g, b, 255]);
    let vec = |v: Option<&Bound<'_, PyAny>>, what: &str| -> PyResult<glam::Vec3> {
        let v = v.ok_or_else(|| {
            PyValueError::new_err(format!(
                "{CALL}({what}): view=\"free\" needs eye=(x, y, z) and target=(x, y, z)"
            ))
        })?;
        let d = dvec3(v, what).map_err(|e| with_call(py, CALL, what, e))?;
        Ok(glam::Vec3::new(d.x as f32, d.y as f32, d.z as f32))
    };
    let view = match a.view {
        "iso" => View::Iso {
            corner: match a.angle {
                Some(x) => corner(x)?,
                None => 0,
            },
        },
        "top" => View::Top,
        "side" => View::Side(side(a.side)?),
        "free" => View::Free {
            eye: vec(a.eye, "eye")?,
            target: vec(a.target, "target")?,
            fov_deg: a.fov,
        },
        "slice" => {
            let y = a.y.ok_or_else(|| {
                PyValueError::new_err(format!("{CALL}(y): view=\"slice\" needs y=<height>"))
            })?;
            let img = py
                .detach(|| {
                    cantera_render::slice_image(world, y, region, width, height, background, a.grid)
                })
                .map_err(|e| to_py(CALL, e))?;
            return finish(py, img, "cpu", 0, a.path);
        }
        other => {
            return Err(PyValueError::new_err(format!(
                "{CALL}(view): expected {VIEWS}, got {other:?}"
            )))
        }
    };
    let opts = Options {
        width,
        height,
        view,
        region,
        background,
        grid: a.grid,
        axes: a.axes,
        backend,
        ssaa: a.supersample,
        lod: true,
    };
    let rendered = py
        .detach(|| cache.0.render(world, &opts))
        .map_err(|e| to_py(CALL, e))?;
    finish(py, rendered.image, rendered.backend, rendered.quads, a.path)
}

fn finish(
    py: Python<'_>,
    image: Image,
    backend: &'static str,
    quads: usize,
    path: Option<PathBuf>,
) -> PyResult<PyImage> {
    let saved = match path {
        Some(p) => {
            check_png_name(&p)?;
            py.detach(|| cantera_render::save_png(&image, &p))
                .map_err(|e| to_py(&format!("World.render({})", p.display()), e))?;
            Some(p.display().to_string())
        }
        None => None,
    };
    Ok(PyImage {
        image,
        backend,
        path: saved,
        quads,
    })
}

fn check_png_name(p: &Path) -> PyResult<()> {
    match p.extension().and_then(|e| e.to_str()) {
        Some(e) if e.eq_ignore_ascii_case("png") => Ok(()),
        _ => Err(PyValueError::new_err(format!(
            "World.render(path): only PNG files are written; name it like \"shot.png\", got {}",
            p.display()
        ))),
    }
}
