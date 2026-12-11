//! Shapes you can fill, replace and clear: `Box`, `Sphere`, `Ellipsoid`,
//! `Cylinder` and `Polygon`.

use crate::errors::{describe, with_call};
use crate::geom::{center3, coord, extent, ivec3, to_box, PyBox, MAX_EXTENT};
use cantera_world::{
    Axis, Coverage, Cuboid, Cylinder, DVec3, Ellipsoid, IBox, IVec2, IVec3, Prism, Shape,
};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;

/// Any shape, ready to hand to the world.
#[derive(Clone)]
pub enum AnyShape {
    Box(Cuboid),
    Ellipsoid(Ellipsoid),
    Cylinder(Cylinder),
    Prism(Prism),
}

impl Shape for AnyShape {
    fn bounds(&self) -> IBox {
        match self {
            AnyShape::Box(s) => s.bounds(),
            AnyShape::Ellipsoid(s) => s.bounds(),
            AnyShape::Cylinder(s) => s.bounds(),
            AnyShape::Prism(s) => s.bounds(),
        }
    }

    fn contains(&self, p: IVec3) -> bool {
        match self {
            AnyShape::Box(s) => s.contains(p),
            AnyShape::Ellipsoid(s) => s.contains(p),
            AnyShape::Cylinder(s) => s.contains(p),
            AnyShape::Prism(s) => s.contains(p),
        }
    }

    fn coverage(&self, b: &IBox) -> Coverage {
        match self {
            AnyShape::Box(s) => s.coverage(b),
            AnyShape::Ellipsoid(s) => s.coverage(b),
            AnyShape::Cylinder(s) => s.coverage(b),
            AnyShape::Prism(s) => s.coverage(b),
        }
    }
}

/// A ball: every block whose center is within `radius` of the center of
/// block `center`.
#[pyclass(frozen, name = "Sphere", module = "cantera")]
#[derive(Clone)]
pub struct PySphere(pub Ellipsoid);

#[pymethods]
impl PySphere {
    #[new]
    fn new(center: &Bound<'_, PyAny>, radius: f64) -> PyResult<Self> {
        let py = center.py();
        let c = center3(center, "center").map_err(|e| with_call(py, "Sphere", "center", e))?;
        extent(radius, "radius").map_err(|e| with_call(py, "Sphere", "radius", e))?;
        Ok(PySphere(Ellipsoid {
            center: c + 0.5,
            radii: DVec3::splat(radius),
        }))
    }

    /// The box that contains the shape.
    #[getter]
    fn bounds(&self) -> PyBox {
        PyBox(self.0.bounds())
    }

    fn __repr__(&self) -> String {
        let c = self.0.center - 0.5;
        format!("Sphere(({}, {}, {}), {})", c.x, c.y, c.z, self.0.radii.x)
    }
}

/// A stretched ball with a radius per axis.
///
/// `center` is a block position (fractions allowed, so a dome over an even
/// width can sit between two blocks); `radii` are in blocks.
#[pyclass(frozen, name = "Ellipsoid", module = "cantera")]
#[derive(Clone)]
pub struct PyEllipsoid(pub Ellipsoid);

#[pymethods]
impl PyEllipsoid {
    #[new]
    fn new(center: &Bound<'_, PyAny>, radii: &Bound<'_, PyAny>) -> PyResult<Self> {
        let py = center.py();
        let c = center3(center, "center").map_err(|e| with_call(py, "Ellipsoid", "center", e))?;
        let r = crate::geom::dvec3(radii, "radii")
            .map_err(|e| with_call(py, "Ellipsoid", "radii", e))?;
        for (v, axis) in [(r.x, "x"), (r.y, "y"), (r.z, "z")] {
            extent(v, &format!("the {axis} radius"))
                .map_err(|e| with_call(py, "Ellipsoid", "radii", e))?;
        }
        Ok(PyEllipsoid(Ellipsoid {
            center: c + 0.5,
            radii: r,
        }))
    }

    /// The largest ellipsoid that fits inside `region`.
    #[staticmethod]
    fn fit(region: &Bound<'_, PyAny>) -> PyResult<Self> {
        let b = to_box(region, "region")
            .map_err(|e| with_call(region.py(), "Ellipsoid.fit", "region", e))?;
        Ok(PyEllipsoid(Ellipsoid {
            center: (b.min.as_dvec3() + b.max.as_dvec3() + 1.0) / 2.0,
            radii: b.size().as_dvec3() / 2.0,
        }))
    }

    /// The box that contains the shape.
    #[getter]
    fn bounds(&self) -> PyBox {
        PyBox(self.0.bounds())
    }

    fn __repr__(&self) -> String {
        let (c, r) = (self.0.center - 0.5, self.0.radii);
        format!(
            "Ellipsoid(({}, {}, {}), ({}, {}, {}))",
            c.x, c.y, c.z, r.x, r.y, r.z
        )
    }
}

pub fn parse_axis(text: &str) -> PyResult<Axis> {
    match text.to_lowercase().as_str() {
        "x" => Ok(Axis::X),
        "y" => Ok(Axis::Y),
        "z" => Ok(Axis::Z),
        _ => Err(PyValueError::new_err(format!(
            "axis must be \"x\", \"y\" or \"z\", got {text:?}"
        ))),
    }
}

/// A cylinder length: not 0 and at most [`MAX_EXTENT`] either way.
pub fn check_length(length: i64) -> PyResult<i32> {
    if length == 0 {
        return Err(PyValueError::new_err("length must not be 0"));
    }
    if length.unsigned_abs() as f64 > MAX_EXTENT {
        return Err(PyValueError::new_err(format!(
            "length {length} is too large (limit {MAX_EXTENT})"
        )));
    }
    Ok(length as i32)
}

/// A round column along an axis.
///
/// It starts at block `base` and is `length` blocks long along `axis`
/// (towards the negative side when `length` is negative).
#[pyclass(frozen, name = "Cylinder", module = "cantera")]
#[derive(Clone)]
pub struct PyCylinder(pub Cylinder);

#[pymethods]
impl PyCylinder {
    #[new]
    #[pyo3(signature = (base, radius, length, axis="y"))]
    fn new(base: &Bound<'_, PyAny>, radius: f64, length: i64, axis: &str) -> PyResult<Self> {
        let py = base.py();
        extent(radius, "radius").map_err(|e| with_call(py, "Cylinder", "radius", e))?;
        let length = check_length(length).map_err(|e| with_call(py, "Cylinder", "length", e))?;
        Ok(PyCylinder(Cylinder {
            base: ivec3(base, "base").map_err(|e| with_call(py, "Cylinder", "base", e))?,
            axis: parse_axis(axis).map_err(|e| with_call(py, "Cylinder", "axis", e))?,
            radius,
            length,
        }))
    }

    /// The box that contains the shape.
    #[getter]
    fn bounds(&self) -> PyBox {
        PyBox(self.0.bounds())
    }

    fn __repr__(&self) -> String {
        let (b, axis) = (self.0.base, ["x", "y", "z"][self.0.axis as usize]);
        format!(
            "Cylinder(({}, {}, {}), {}, {}, axis={axis:?})",
            b.x, b.y, b.z, self.0.radius, self.0.length
        )
    }
}

/// A flat polygon extruded up: the `(x, z)` corners in `points` (any
/// winding, concave is fine) from `y0` to `y1`, both included.
///
/// Corners are block-corner coordinates, so `[(0, 0), (4, 0), (4, 4), (0, 4)]`
/// covers blocks 0..3 on both axes.
#[pyclass(frozen, name = "Polygon", module = "cantera")]
#[derive(Clone)]
pub struct PyPolygon(pub Prism);

#[pymethods]
impl PyPolygon {
    #[new]
    #[pyo3(signature = (points, y0, y1=None))]
    fn new(points: &Bound<'_, PyAny>, y0: i64, y1: Option<i64>) -> PyResult<Self> {
        prism(points, y0, y1.unwrap_or(y0))
            .map(PyPolygon)
            .map_err(|e| with_call(points.py(), "Polygon", "points", e))
    }

    /// The box that contains the shape.
    #[getter]
    fn bounds(&self) -> PyBox {
        PyBox(self.0.bounds())
    }

    fn __repr__(&self) -> String {
        format!(
            "Polygon({} points, y={}..{})",
            self.0.points.len(),
            self.0.y.start(),
            self.0.y.end()
        )
    }
}

/// The prism for `Polygon(points, y0, y1)`.
pub fn prism(points: &Bound<'_, PyAny>, y0: i64, y1: i64) -> PyResult<Prism> {
    let (y0, y1) = (coord(y0)?, coord(y1)?);
    let mut corners = Vec::new();
    let items = points.try_iter().map_err(|_| {
        PyTypeError::new_err(format!(
            "points must be a list of (x, z) pairs, got {}",
            describe(points)
        ))
    })?;
    for (i, p) in items.enumerate() {
        let p = p?;
        let xz: Vec<i64> = p
            .try_iter()
            .and_then(|it| it.map(|v| v?.extract::<i64>()).collect())
            .map_err(|_| {
                PyTypeError::new_err(format!(
                    "points[{i}] must be an (x, z) pair of integers, got {}",
                    describe(&p)
                ))
            })?;
        let [x, z] = xz[..] else {
            return Err(PyTypeError::new_err(format!(
                "points[{i}] must be an (x, z) pair of integers, got {}",
                describe(&p)
            )));
        };
        corners.push(IVec2::new(coord(x)?, coord(z)?));
    }
    if corners.len() < 3 {
        return Err(PyValueError::new_err(format!(
            "a polygon needs at least 3 points, got {}",
            corners.len()
        )));
    }
    Ok(Prism {
        points: corners,
        y: y0.min(y1)..=y0.max(y1),
    })
}

/// A shape from any of the shape classes, a `Box` or something that reads as a box.
pub fn to_shape(obj: &Bound<'_, PyAny>, what: &str) -> PyResult<AnyShape> {
    if let Ok(s) = obj.cast::<PySphere>() {
        return Ok(AnyShape::Ellipsoid(s.get().0));
    }
    if let Ok(s) = obj.cast::<PyEllipsoid>() {
        return Ok(AnyShape::Ellipsoid(s.get().0));
    }
    if let Ok(s) = obj.cast::<PyCylinder>() {
        return Ok(AnyShape::Cylinder(s.get().0));
    }
    if let Ok(s) = obj.cast::<PyPolygon>() {
        return Ok(AnyShape::Prism(s.get().0.clone()));
    }
    to_box(obj, what)
        .map(|b| AnyShape::Box(Cuboid(b)))
        .map_err(|e| {
            if e.is_instance_of::<PyTypeError>(obj.py()) {
                PyTypeError::new_err(format!(
                    "{what} must be a Box, Sphere, Ellipsoid, Cylinder or Polygon (or corners ((x1, y1, z1), (x2, y2, z2)) / three ranges), got {}",
                    describe(obj)
                ))
            } else {
                e
            }
        })
}
