//! `Vec3` and `Box`, and the readers that turn what an agent passes (a
//! tuple, a list, a `Vec3`, a pair of corners, three ranges...) into them.

use crate::errors::{describe, with_call};
use cantera_world::{IBox, IVec3};
use pyo3::exceptions::{PyIndexError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyTuple;
use std::hash::{Hash, Hasher};

/// Largest coordinate magnitude accepted; beyond it `i32` arithmetic on
/// box corners and section keys could overflow.
const COORD_LIMIT: i64 = 1 << 29;

/// Largest radius or length accepted, in blocks: far past any real build,
/// and small enough that corner arithmetic cannot overflow `i32`.
pub const MAX_EXTENT: f64 = 1.0e8;

/// A radius or length: finite, above 0 and at most [`MAX_EXTENT`].
pub fn extent(v: f64, what: &str) -> PyResult<f64> {
    if !(v.is_finite() && v > 0.0) {
        return Err(PyValueError::new_err(format!(
            "{what} must be a number above 0, got {v}"
        )));
    }
    if v > MAX_EXTENT {
        return Err(PyValueError::new_err(format!(
            "{what} {v} is too large (limit {MAX_EXTENT})"
        )));
    }
    Ok(v)
}

/// A block position or offset: three integers.
///
/// Tuples and lists of three integers work anywhere a `Vec3` does; use
/// `Vec3` when you want arithmetic (`a + b`, `a - b`, `a * 2`).
#[pyclass(frozen, eq, hash, name = "Vec3", module = "cantera")]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PyVec3(pub IVec3);

#[pymethods]
impl PyVec3 {
    #[new]
    fn new(py: Python<'_>, x: i64, y: i64, z: i64) -> PyResult<Self> {
        let at = |v: i64| coord(v).map_err(|e| with_call(py, "Vec3", "", e));
        Ok(PyVec3(IVec3::new(at(x)?, at(y)?, at(z)?)))
    }

    /// East-west coordinate.
    #[getter]
    fn x(&self) -> i32 {
        self.0.x
    }

    /// Vertical coordinate (up is positive).
    #[getter]
    fn y(&self) -> i32 {
        self.0.y
    }

    /// North-south coordinate (south is positive).
    #[getter]
    fn z(&self) -> i32 {
        self.0.z
    }

    /// The position as a plain `(x, y, z)` tuple.
    #[allow(clippy::wrong_self_convention)]
    fn to_tuple(&self) -> (i32, i32, i32) {
        (self.0.x, self.0.y, self.0.z)
    }

    fn __len__(&self) -> usize {
        3
    }

    fn __getitem__(&self, i: isize) -> PyResult<i32> {
        match i {
            0 | -3 => Ok(self.0.x),
            1 | -2 => Ok(self.0.y),
            2 | -1 => Ok(self.0.z),
            _ => Err(PyIndexError::new_err("Vec3 index out of range (0, 1 or 2)")),
        }
    }

    fn __iter__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, pyo3::types::PyIterator>> {
        PyTuple::new(py, [self.0.x, self.0.y, self.0.z])?
            .into_any()
            .try_iter()
    }

    fn __add__(&self, other: &Bound<'_, PyAny>) -> PyResult<PyVec3> {
        checked(self.0.as_i64vec3() + ivec3(other, "other")?.as_i64vec3())
    }

    fn __radd__(&self, other: &Bound<'_, PyAny>) -> PyResult<PyVec3> {
        self.__add__(other)
    }

    fn __sub__(&self, other: &Bound<'_, PyAny>) -> PyResult<PyVec3> {
        checked(self.0.as_i64vec3() - ivec3(other, "other")?.as_i64vec3())
    }

    fn __rsub__(&self, other: &Bound<'_, PyAny>) -> PyResult<PyVec3> {
        checked(ivec3(other, "other")?.as_i64vec3() - self.0.as_i64vec3())
    }

    fn __mul__(&self, k: i64) -> PyResult<PyVec3> {
        checked(self.0.as_i64vec3() * k)
    }

    fn __rmul__(&self, k: i64) -> PyResult<PyVec3> {
        self.__mul__(k)
    }

    fn __neg__(&self) -> PyVec3 {
        PyVec3(-self.0)
    }

    fn __repr__(&self) -> String {
        format!("Vec3({}, {}, {})", self.0.x, self.0.y, self.0.z)
    }
}

pub fn checked(v: glam::I64Vec3) -> PyResult<PyVec3> {
    Ok(PyVec3(IVec3::new(coord(v.x)?, coord(v.y)?, coord(v.z)?)))
}

pub fn coord(v: i64) -> PyResult<i32> {
    if !(-COORD_LIMIT..=COORD_LIMIT).contains(&v) {
        return Err(PyValueError::new_err(format!(
            "coordinate {v} is out of range (limit ±{COORD_LIMIT})"
        )));
    }
    Ok(v as i32)
}

/// One integer: ints, numpy integers and floats with no fraction.
fn int_of(obj: &Bound<'_, PyAny>) -> PyResult<i64> {
    if let Ok(v) = obj.extract::<i64>() {
        return Ok(v);
    }
    if let Ok(f) = obj.extract::<f64>() {
        if f.fract() == 0.0 && f.is_finite() {
            return Ok(f as i64);
        }
        return Err(PyValueError::new_err(format!(
            "{f} is not a whole number; blocks sit on integer coordinates (use int(), round() or //)"
        )));
    }
    Err(PyTypeError::new_err(format!(
        "expected an integer, got {}",
        describe(obj)
    )))
}

/// The items of any list/tuple/Vec3/array, at most `limit + 1` of them.
fn items<'py>(obj: &Bound<'py, PyAny>, limit: usize) -> PyResult<Vec<Bound<'py, PyAny>>> {
    let mut out = Vec::new();
    for item in obj.try_iter()? {
        out.push(item?);
        if out.len() > limit {
            break;
        }
    }
    Ok(out)
}

/// A position: `Vec3` or any sequence of 3 integers. `what` names the
/// argument in the error.
pub fn ivec3(obj: &Bound<'_, PyAny>, what: &str) -> PyResult<IVec3> {
    if let Ok(v) = obj.cast::<PyVec3>() {
        return Ok(v.get().0);
    }
    let bad = |detail: String| {
        PyTypeError::new_err(format!(
            "{what} must be three integers (x, y, z) or a Vec3, {detail}"
        ))
    };
    if obj.is_instance_of::<pyo3::types::PyString>() || obj.try_iter().is_err() {
        return Err(bad(format!("got {}", describe(obj))));
    }
    let parts = items(obj, 3)?;
    if parts.len() != 3 {
        return Err(bad(format!(
            "got {} with {} values",
            describe(obj),
            if parts.len() > 3 {
                "more than 3".to_string()
            } else {
                parts.len().to_string()
            }
        )));
    }
    let mut v = [0i32; 3];
    for (i, (slot, part)) in v.iter_mut().zip(&parts).enumerate() {
        *slot = coord(int_of(part).map_err(|e| {
            // Keep the exception type, say which of the three values is wrong.
            PyErr::from_type(
                e.get_type(obj.py()),
                format!("item {i}: {}", e.value(obj.py())),
            )
        })?)?;
    }
    Ok(IVec3::from_array(v))
}

/// A position with fractional values allowed (centers, radii).
pub fn dvec3(obj: &Bound<'_, PyAny>, what: &str) -> PyResult<glam::DVec3> {
    let bad = |detail: String| {
        PyTypeError::new_err(format!("{what} must be three numbers (x, y, z), {detail}"))
    };
    if obj.is_instance_of::<pyo3::types::PyString>() || obj.try_iter().is_err() {
        return Err(bad(format!("got {}", describe(obj))));
    }
    let parts = items(obj, 3)?;
    if parts.len() != 3 {
        return Err(bad(format!("got {}", describe(obj))));
    }
    let mut v = [0f64; 3];
    for (slot, part) in v.iter_mut().zip(&parts) {
        *slot = part
            .extract::<f64>()
            .map_err(|_| bad(format!("got {}", describe(part))))?;
        if !slot.is_finite() {
            return Err(PyValueError::new_err(format!("{what} must be finite")));
        }
    }
    Ok(glam::DVec3::from_array(v))
}

/// A center: like [`dvec3`], but inside the coordinate range blocks can have.
pub fn center3(obj: &Bound<'_, PyAny>, what: &str) -> PyResult<glam::DVec3> {
    let v = dvec3(obj, what)?;
    if v.abs().max_element() > COORD_LIMIT as f64 {
        return Err(PyValueError::new_err(format!(
            "{what} ({}, {}, {}) is out of range (limit ±{COORD_LIMIT})",
            v.x, v.y, v.z
        )));
    }
    Ok(v)
}

/// An axis-aligned box of blocks, both corners included.
///
/// `Box(a, b)` takes two opposite corners in any order. Wherever a box is
/// expected you can also pass `(a, b)` corners or `(range, range, range)`
/// (the ranges follow Python: the end is excluded).
#[pyclass(frozen, eq, name = "Box", module = "cantera")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PyBox(pub IBox);

impl Hash for PyBox {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.0.min.hash(h);
        self.0.max.hash(h);
    }
}

#[pymethods]
impl PyBox {
    #[new]
    fn new(a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<Self> {
        let py = a.py();
        Ok(PyBox(IBox::new(
            ivec3(a, "a").map_err(|e| with_call(py, "Box", "a", e))?,
            ivec3(b, "b").map_err(|e| with_call(py, "Box", "b", e))?,
        )))
    }

    /// The box of `size` blocks whose lowest corner is `origin`.
    #[staticmethod]
    fn from_size(origin: &Bound<'_, PyAny>, size: &Bound<'_, PyAny>) -> PyResult<Self> {
        let py = origin.py();
        let (o, s) = (
            ivec3(origin, "origin").map_err(|e| with_call(py, "Box.from_size", "origin", e))?,
            ivec3(size, "size").map_err(|e| with_call(py, "Box.from_size", "size", e))?,
        );
        if s.min_element() < 1 {
            return Err(PyValueError::new_err(format!(
                "Box.from_size: every side of size must be at least 1, got ({}, {}, {})",
                s.x, s.y, s.z
            )));
        }
        let far = o.as_i64vec3() + s.as_i64vec3() - glam::I64Vec3::ONE;
        Ok(PyBox(IBox::new(
            o,
            IVec3::new(coord(far.x)?, coord(far.y)?, coord(far.z)?),
        )))
    }

    /// Lowest corner.
    #[getter]
    fn min(&self) -> PyVec3 {
        PyVec3(self.0.min)
    }

    /// Highest corner (included).
    #[getter]
    fn max(&self) -> PyVec3 {
        PyVec3(self.0.max)
    }

    /// Blocks along x, y and z.
    #[getter]
    fn size(&self) -> PyVec3 {
        PyVec3(self.0.size().as_ivec3())
    }

    /// Number of blocks inside.
    #[getter]
    fn volume(&self) -> u128 {
        volume(&self.0)
    }

    /// `True` when block `p` is inside (`p in box` works too).
    fn contains(&self, p: &Bound<'_, PyAny>) -> PyResult<bool> {
        Ok(self.0.contains(ivec3(p, "p")?))
    }

    /// The part both boxes share, or `None`.
    fn intersect(&self, other: &Bound<'_, PyAny>) -> PyResult<Option<PyBox>> {
        Ok(self.0.intersect(&to_box(other, "other")?).map(PyBox))
    }

    /// The smallest box holding both.
    fn union(&self, other: &Bound<'_, PyAny>) -> PyResult<PyBox> {
        Ok(PyBox(self.0.union(&to_box(other, "other")?)))
    }

    /// The box grown by `n` blocks on every side (shrunk when negative).
    fn expand(&self, n: i64) -> PyResult<PyBox> {
        let (lo, hi) = (
            self.0.min.as_i64vec3() - glam::I64Vec3::splat(n),
            self.0.max.as_i64vec3() + glam::I64Vec3::splat(n),
        );
        if lo.cmpgt(hi).any() {
            return Err(PyValueError::new_err(format!(
                "Box.expand({n}) would leave the box empty"
            )));
        }
        Ok(PyBox(IBox {
            min: IVec3::new(coord(lo.x)?, coord(lo.y)?, coord(lo.z)?),
            max: IVec3::new(coord(hi.x)?, coord(hi.y)?, coord(hi.z)?),
        }))
    }

    /// The box moved by `offset`.
    fn shifted(&self, offset: &Bound<'_, PyAny>) -> PyResult<PyBox> {
        let o = ivec3(offset, "offset")?.as_i64vec3();
        let (lo, hi) = (self.0.min.as_i64vec3() + o, self.0.max.as_i64vec3() + o);
        Ok(PyBox(IBox {
            min: IVec3::new(coord(lo.x)?, coord(lo.y)?, coord(lo.z)?),
            max: IVec3::new(coord(hi.x)?, coord(hi.y)?, coord(hi.z)?),
        }))
    }

    fn __contains__(&self, p: &Bound<'_, PyAny>) -> PyResult<bool> {
        self.contains(p)
    }

    fn __hash__(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut h);
        h.finish()
    }

    fn __repr__(&self) -> String {
        self.repr()
    }
}

/// Blocks in `b`, without the `u64` overflow `IBox::volume` has on huge boxes.
pub fn volume(b: &IBox) -> u128 {
    let s = b.size();
    u128::from(s.x) * u128::from(s.y) * u128::from(s.z)
}

impl PyBox {
    pub fn repr(&self) -> String {
        let (a, b) = (self.0.min, self.0.max);
        format!(
            "Box(({}, {}, {}), ({}, {}, {}))",
            a.x, a.y, a.z, b.x, b.y, b.z
        )
    }
}

/// A region: `Box`, a pair of corners or `(range, range, range)`.
pub fn to_box(obj: &Bound<'_, PyAny>, what: &str) -> PyResult<IBox> {
    if let Ok(b) = obj.cast::<PyBox>() {
        return Ok(b.get().0);
    }
    let bad = |detail: String| {
        PyTypeError::new_err(format!(
            "{what} must be a Box, two corners ((x1, y1, z1), (x2, y2, z2)) or three ranges (range, range, range), {detail}"
        ))
    };
    if obj.is_instance_of::<pyo3::types::PyString>() || obj.try_iter().is_err() {
        return Err(bad(format!("got {}", describe(obj))));
    }
    let parts = items(obj, 3)?;
    match parts.len() {
        2 => Ok(IBox::new(
            ivec3(&parts[0], &format!("{what}[0]"))?,
            ivec3(&parts[1], &format!("{what}[1]"))?,
        )),
        3 if parts.iter().all(|p| p.hasattr("start").unwrap_or(false)) => {
            let mut min = IVec3::ZERO;
            let mut max = IVec3::ZERO;
            for (axis, r) in parts.iter().enumerate() {
                let name = ["x", "y", "z"][axis];
                let get = |attr: &str| r.getattr(attr).and_then(|v| v.extract::<Option<i64>>());
                let (start, stop, step) = (get("start")?, get("stop")?, get("step")?);
                let (Some(start), Some(stop)) = (start, stop) else {
                    return Err(PyValueError::new_err(format!(
                        "{what}: the {name} range needs a start and a stop"
                    )));
                };
                if step.unwrap_or(1) != 1 {
                    return Err(PyValueError::new_err(format!(
                        "{what}: the {name} range must have step 1"
                    )));
                }
                if stop <= start {
                    return Err(PyValueError::new_err(format!(
                        "{what}: the {name} range {start}..{stop} is empty"
                    )));
                }
                min[axis] = coord(start)?;
                max[axis] = coord(stop - 1)?;
            }
            Ok(IBox { min, max })
        }
        n => Err(bad(format!(
            "got {} with {} items",
            describe(obj),
            if n > 3 {
                "more than 3".into()
            } else {
                n.to_string()
            }
        ))),
    }
}
