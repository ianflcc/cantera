//! Landscape tools for `World`: heightmaps to terrain, numpy arrays in and
//! out, column queries, brushes, scattering, roads and noise. numpy is
//! optional: only the calls that take or return arrays need it.

use crate::block::to_block;
use crate::errors::with_call;
use crate::geom::to_box;
use crate::pattern::to_pattern;
use cantera_world::{
    BlockId, Columns, Cuboid, IBox, IVec2, IVec3, Layer, NoiseKind, NoiseSpec, Pattern, RoadRules,
    WaterMode, World, NO_HEIGHT,
};
use numpy::{PyArray1, PyArrayMethods, PyReadonlyArray2, PyReadonlyArray3, PyUntypedArrayMethods};
use pyo3::exceptions::{PyImportError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyString;

/// Most cells of a dense array one call may build (an `[x][y][z]` array of
/// `u32` is 4 bytes a cell), so a typo in `region` cannot eat the machine.
const MAX_CELLS: u64 = 1 << 31;

fn numpy<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyModule>> {
    py.import("numpy").map_err(|_| {
        PyImportError::new_err(
            "this needs numpy (pip install numpy); everything else works without it",
        )
    })
}

fn contiguous<'py>(
    py: Python<'py>,
    obj: &Bound<'py, PyAny>,
    dtype: &str,
) -> PyResult<Bound<'py, PyAny>> {
    numpy(py)?.call_method1("ascontiguousarray", (obj, dtype))
}

fn bad(call: &str, arg: &str, msg: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(format!("{call}({arg}): {msg}"))
}

/// `obj` rounded to whole numbers as a 2D `i32` array, and its size.
fn heights_of<'py>(
    py: Python<'py>,
    obj: &Bound<'py, PyAny>,
    call: &str,
    arg: &str,
) -> PyResult<(PyReadonlyArray2<'py, i32>, usize, usize)> {
    let np = numpy(py)?;
    if !np
        .call_method1("isfinite", (obj,))?
        .call_method0("all")?
        .extract::<bool>()?
    {
        return Err(bad(call, arg, "the array has NaN or infinite values"));
    }
    let rounded = np.call_method1("rint", (obj,))?;
    let a = contiguous(py, &rounded, "int32")?;
    let arr: PyReadonlyArray2<i32> = a
        .extract()
        .map_err(|_| bad(call, arg, "expected a 2D array [x][z]"))?;
    let (nx, nz) = (arr.shape()[0], arr.shape()[1]);
    Ok((arr, nx, nz))
}

/// Block ids from a `uint32` array, each checked to be a block this process
/// knows (they come from `block_id`).
fn ids_of(raw: &[u32], call: &str, arg: &str) -> PyResult<Vec<BlockId>> {
    raw.iter()
        .map(|&i| {
            BlockId::from_index(i).ok_or_else(|| {
                bad(
                    call,
                    arg,
                    format!("{i} is not a block id; get ids with cantera.block_id(\"stone\")"),
                )
            })
        })
        .collect()
}

fn corner(v: i64, what: &str, call: &str) -> PyResult<i32> {
    i32::try_from(v).map_err(|_| bad(call, what, format!("{v} is out of range")))
}

fn layer(
    py: Python<'_>,
    obj: &Bound<'_, PyAny>,
    cols: Columns,
    call: &str,
    arg: &str,
) -> PyResult<Layer> {
    if obj.hasattr("shape")? && !obj.is_instance_of::<PyString>() {
        let a = contiguous(py, obj, "uint32")?;
        let arr: PyReadonlyArray2<u32> = a.extract().map_err(|_| {
            bad(
                call,
                arg,
                "a block map must be a 2D array of block ids [x][z]",
            )
        })?;
        if arr.shape() != [cols.nx, cols.nz] {
            return Err(bad(
                call,
                arg,
                format!(
                    "the block map is {:?} but the heightmap is [{}, {}]",
                    arr.shape(),
                    cols.nx,
                    cols.nz
                ),
            ));
        }
        return Ok(Layer::PerColumn(ids_of(arr.as_slice()?, call, arg)?));
    }
    Ok(Layer::Same(to_pattern(obj, &format!("{call}({arg})"))?))
}

/// Blocks a surface search should see through (leaves, water...).
pub fn ignore_list(obj: Option<&Bound<'_, PyAny>>, call: &str) -> PyResult<Vec<BlockId>> {
    let Some(obj) = obj.filter(|o| !o.is_none()) else {
        return Ok(Vec::new());
    };
    if obj.is_instance_of::<PyString>() || obj.is_instance_of::<crate::block::PyBlock>() {
        return Ok(vec![to_block(obj, call)?]);
    }
    obj.try_iter()?.map(|b| to_block(&b?, call)).collect()
}

fn positions<'py>(py: Python<'py>, points: Vec<IVec3>) -> PyResult<Bound<'py, PyAny>> {
    numpy(py)?;
    let n = points.len();
    let flat: Vec<i32> = points.iter().flat_map(|p| p.to_array()).collect();
    Ok(PyArray1::from_vec(py, flat).reshape([n, 3])?.into_any())
}

fn region_or_bounds(
    world: &World,
    region: Option<&Bound<'_, PyAny>>,
    call: &str,
) -> PyResult<Option<IBox>> {
    match region.filter(|r| !r.is_none()) {
        Some(r) => Ok(Some(
            to_box(r, "region").map_err(|e| with_call(r.py(), call, "region", e))?,
        )),
        None => Ok(world.bounds()),
    }
}

/// How many cells of `b`, or an error past the limit.
fn cells_of(b: &IBox, call: &str) -> PyResult<[usize; 3]> {
    let s = b.size();
    let n = s.x as u64 * s.y as u64 * s.z as u64;
    if n > MAX_CELLS {
        return Err(PyValueError::new_err(format!(
            "{call}(region): {n} cells ({} x {} x {}) is more than one array may hold ({MAX_CELLS}); ask for a smaller region",
            s.x, s.y, s.z
        )));
    }
    Ok([s.x as usize, s.y as usize, s.z as usize])
}

#[allow(clippy::too_many_arguments)]
pub fn terrain(
    py: Python<'_>,
    world: &mut World,
    heights: &Bound<'_, PyAny>,
    top: &Bound<'_, PyAny>,
    fill: &Bound<'_, PyAny>,
    depth: i64,
    deep: &Bound<'_, PyAny>,
    origin: (i64, i64),
    bottom: i64,
) -> PyResult<()> {
    const CALL: &str = "World.terrain";
    let (arr, nx, nz) = heights_of(py, heights, CALL, "heights")?;
    if nx == 0 || nz == 0 {
        return Ok(());
    }
    if !(0..=4096).contains(&depth) {
        return Err(bad(
            CALL,
            "depth",
            format!("must be between 0 and 4096, got {depth}"),
        ));
    }
    let x0 = corner(origin.0, "origin", CALL)?;
    let z0 = corner(origin.1, "origin", CALL)?;
    let bottom = corner(bottom, "bottom", CALL)?;
    if x0.checked_add(nx as i32).is_none() || z0.checked_add(nz as i32).is_none() {
        return Err(bad(
            CALL,
            "origin",
            "the heightmap would reach past the coordinate limit",
        ));
    }
    let cols = Columns { x0, z0, nx, nz };
    let heights = arr.as_slice()?;
    let top = layer(py, top, cols, CALL, "top")?;
    let fill = layer(py, fill, cols, CALL, "fill")?;
    let deep = layer(py, deep, cols, CALL, "deep")?;
    let max_h = heights.iter().copied().max().unwrap_or(bottom);
    crate::world::too_big(
        &Cuboid(IBox::new(
            IVec3::new(x0, bottom, z0),
            IVec3::new(x0 + nx as i32 - 1, max_h.max(bottom), z0 + nz as i32 - 1),
        )),
        CALL,
    )?;
    py.detach(|| world.terrain(cols, heights, bottom, &top, &fill, depth as i32, &deep));
    Ok(())
}

pub fn to_array<'py>(
    py: Python<'py>,
    world: &World,
    region: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    const CALL: &str = "World.to_array";
    numpy(py)?;
    let b = to_box(region, "region").map_err(|e| with_call(py, CALL, "region", e))?;
    let shape = cells_of(&b, CALL)?;
    let data = py.detach(|| world.to_array(b));
    Ok(PyArray1::from_vec(py, data).reshape(shape)?.into_any())
}

pub fn from_array(
    py: Python<'_>,
    world: &mut World,
    array: &Bound<'_, PyAny>,
    origin: IVec3,
    skip_air: bool,
) -> PyResult<()> {
    const CALL: &str = "World.from_array";
    let a = contiguous(py, array, "uint32")?;
    let arr: PyReadonlyArray3<u32> = a
        .extract()
        .map_err(|_| bad(CALL, "array", "expected a 3D array of block ids [x][y][z]"))?;
    let s = arr.shape();
    let dims = IVec3::new(s[0] as i32, s[1] as i32, s[2] as i32);
    if dims.min_element() <= 0 {
        return Ok(());
    }
    let end = origin.as_i64vec3() + dims.as_i64vec3() - glam::I64Vec3::ONE;
    if end.max_element() > i32::MAX as i64 {
        return Err(bad(
            CALL,
            "origin",
            "the array would reach past the coordinate limit",
        ));
    }
    let ids = ids_of(arr.as_slice()?, CALL, "array")?;
    py.detach(|| world.from_array(&ids, dims, origin, skip_air));
    Ok(())
}

pub fn heightmap<'py>(
    py: Python<'py>,
    world: &World,
    region: Option<&Bound<'py, PyAny>>,
    ignore: Option<&Bound<'py, PyAny>>,
    missing: i32,
) -> PyResult<Bound<'py, PyAny>> {
    const CALL: &str = "World.heightmap";
    numpy(py)?;
    let ignore = ignore_list(ignore, CALL)?;
    let Some(b) = region_or_bounds(world, region, CALL)? else {
        return Ok(PyArray1::from_vec(py, Vec::<i32>::new())
            .reshape([0usize, 0])?
            .into_any());
    };
    let s = b.size();
    let cols = Columns {
        x0: b.min.x,
        z0: b.min.z,
        nx: s.x as usize,
        nz: s.z as usize,
    };
    let skip = cantera_world::skip_set(&ignore);
    let mut tops = py.detach(|| world.column_tops(cols, b.min.y, b.max.y, &skip));
    for t in &mut tops {
        if *t == NO_HEIGHT {
            *t = missing;
        }
    }
    Ok(PyArray1::from_vec(py, tops)
        .reshape([cols.nx, cols.nz])?
        .into_any())
}

pub fn highest(world: &World, x: i64, z: i64, ignore: &[BlockId]) -> PyResult<Option<i32>> {
    const CALL: &str = "World.highest";
    let (x, z) = (corner(x, "x", CALL)?, corner(z, "z", CALL)?);
    let Some(b) = world.bounds() else {
        return Ok(None);
    };
    let t = world.top_of(x, z, b.min.y, b.max.y, &cantera_world::skip_set(ignore));
    Ok((t != NO_HEIGHT).then_some(t))
}

pub fn find<'py>(
    py: Python<'py>,
    world: &World,
    block: &Bound<'py, PyAny>,
    region: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    const CALL: &str = "World.where";
    let id = to_block(block, "World.where(block)")?;
    let hits = match region_or_bounds(world, region, CALL)? {
        Some(b) => py.detach(|| world.find(b, id)),
        None => Vec::new(),
    };
    positions(py, hits)
}

pub fn count_in(
    py: Python<'_>,
    world: &World,
    block: Option<&Bound<'_, PyAny>>,
    region: &Bound<'_, PyAny>,
) -> PyResult<u64> {
    let b = to_box(region, "region").map_err(|e| with_call(py, "World.count", "region", e))?;
    let id = block
        .map(|b| to_block(b, "World.count(block)"))
        .transpose()?;
    Ok(py.detach(|| world.count_in(b, id)))
}

pub fn exposed<'py>(
    py: Python<'py>,
    world: &World,
    region: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    const CALL: &str = "World.exposed";
    let hits = match region_or_bounds(world, region, CALL)? {
        Some(b) => {
            // The shell is found on a dense copy with a one-block margin.
            cells_of(&IBox::new(b.min - IVec3::ONE, b.max + IVec3::ONE), CALL)?;
            py.detach(|| world.exposed(b))
        }
        None => Vec::new(),
    };
    positions(py, hits)
}

pub fn smooth(
    py: Python<'_>,
    world: &mut World,
    region: Option<&Bound<'_, PyAny>>,
    iterations: u32,
    ignore: Option<&Bound<'_, PyAny>>,
) -> PyResult<()> {
    const CALL: &str = "World.smooth";
    let ignore = ignore_list(ignore, CALL)?;
    if let Some(b) = region_or_bounds(world, region, CALL)? {
        py.detach(|| world.smooth(b, iterations, &ignore));
    }
    Ok(())
}

pub fn erode(
    py: Python<'_>,
    world: &mut World,
    region: Option<&Bound<'_, PyAny>>,
    iterations: u32,
    talus: f64,
    ignore: Option<&Bound<'_, PyAny>>,
) -> PyResult<()> {
    const CALL: &str = "World.erode";
    if !talus.is_finite() || talus < 0.0 {
        return Err(bad(
            CALL,
            "talus",
            format!("must be 0 or more, got {talus}"),
        ));
    }
    let ignore = ignore_list(ignore, CALL)?;
    if let Some(b) = region_or_bounds(world, region, CALL)? {
        py.detach(|| world.erode(b, iterations, talus as f32, &ignore));
    }
    Ok(())
}

pub fn overlay(
    py: Python<'_>,
    world: &mut World,
    block: &Bound<'_, PyAny>,
    region: Option<&Bound<'_, PyAny>>,
    depth: i64,
    ignore: Option<&Bound<'_, PyAny>>,
) -> PyResult<()> {
    const CALL: &str = "World.overlay";
    let pat = to_pattern(block, "World.overlay(block)")?;
    if !(1..=4096).contains(&depth) {
        return Err(bad(
            CALL,
            "depth",
            format!("must be between 1 and 4096, got {depth}"),
        ));
    }
    let ignore = ignore_list(ignore, CALL)?;
    if let Some(b) = region_or_bounds(world, region, CALL)? {
        py.detach(|| world.overlay(b, &pat, depth as i32, &ignore));
    }
    Ok(())
}

pub fn scatter<'py>(
    py: Python<'py>,
    world: &World,
    spacing: f64,
    region: Option<&Bound<'py, PyAny>>,
    seed: u64,
    ignore: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    const CALL: &str = "World.scatter";
    if !spacing.is_finite() || spacing < 1.0 {
        return Err(bad(
            CALL,
            "spacing",
            format!("must be 1 or more blocks, got {spacing}"),
        ));
    }
    let ignore = ignore_list(ignore, CALL)?;
    let pts = match region_or_bounds(world, region, CALL)? {
        Some(b) => {
            let s = b.size();
            if (s.x as f64 / spacing) * (s.z as f64 / spacing) > 5.0e7 {
                return Err(bad(CALL, "spacing", "that would place over 50 million points; use a larger spacing or a smaller region"));
            }
            py.detach(|| world.scatter(b, spacing, seed, &ignore))
        }
        None => Vec::new(),
    };
    positions(py, pts)
}

/// `(x, z)` pairs (or `(x, y, z)` triples, whose `y` is dropped) from a
/// sequence or an `(N, 2)` / `(N, 3)` array.
pub fn columns_of(obj: &Bound<'_, PyAny>, call: &str, arg: &str) -> PyResult<Vec<IVec2>> {
    let list = if obj.hasattr("tolist")? {
        obj.call_method0("tolist")?
    } else {
        obj.clone()
    };
    let rows: Vec<Vec<i64>> = list
        .extract()
        .map_err(|_| bad(call, arg, "expected a list of (x, z) points"))?;
    rows.iter()
        .map(|r| match r.as_slice() {
            [x, z] | [x, _, z] => Ok(IVec2::new(corner(*x, arg, call)?, corner(*z, arg, call)?)),
            _ => Err(bad(
                call,
                arg,
                "every point needs 2 values (x, z) or 3 (x, y, z)",
            )),
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn road(
    py: Python<'_>,
    world: &mut World,
    points: &Bound<'_, PyAny>,
    width: i64,
    block: &Bound<'_, PyAny>,
    y: Option<i64>,
    ignore: Option<&Bound<'_, PyAny>>,
    smart: Option<SmartRoad<'_, '_>>,
) -> PyResult<()> {
    const CALL: &str = "World.road";
    let pts = columns_of(points, CALL, "points")?;
    let pat = to_pattern(block, "World.road(block)")?;
    if !(1..=1024).contains(&width) {
        return Err(bad(
            CALL,
            "width",
            format!("must be between 1 and 1024, got {width}"),
        ));
    }
    let y = y.map(|y| corner(y, "y", CALL)).transpose()?;
    let ignore = ignore_list(ignore, CALL)?;
    let Some(smart) = smart else {
        py.detach(|| world.road(&pts, width as i32, &pat, y, &ignore));
        return Ok(());
    };
    if y.is_some() {
        return Err(bad(
            CALL,
            "y",
            "a smart road (max_slope=) follows the ground; drop y= or max_slope=",
        ));
    }
    if pts.len() < 2 {
        return Err(bad(
            CALL,
            "points",
            "a smart road needs at least 2 points (from, to, and any waypoints)",
        ));
    }
    let slab = smart
        .slab
        .map(|s| to_pattern(s, "World.road(slab)"))
        .transpose()?;
    let rules = RoadRules {
        max_slope: smart.max_slope,
        water: if smart.bridge {
            WaterMode::Bridge
        } else {
            WaterMode::Avoid
        },
        max_cut: i32::try_from(smart.max_cut).unwrap_or(i32::MAX),
    };
    py.detach(|| -> cantera_world::Result<()> {
        for leg in pts.windows(2) {
            world.road_smart(
                leg[0],
                leg[1],
                width as i32,
                &pat,
                slab.as_ref(),
                &rules,
                &ignore,
            )?;
        }
        Ok(())
    })
    .map_err(|e| crate::errors::from_core(CALL, e))
}

/// The extra arguments that turn `road` into an A* road.
pub struct SmartRoad<'a, 'py> {
    pub max_slope: f64,
    pub bridge: bool,
    pub slab: Option<&'a Bound<'py, PyAny>>,
    pub max_cut: i64,
}

/// A grid of seeded 2D noise as a float32 `[x][z]` array.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (kind, nx, nz, seed, scale, octaves, lacunarity, gain, x0, z0))]
pub fn noise_grid<'py>(
    py: Python<'py>,
    kind: &str,
    nx: usize,
    nz: usize,
    seed: u64,
    scale: f64,
    octaves: u32,
    lacunarity: f64,
    gain: f64,
    x0: i64,
    z0: i64,
) -> PyResult<Bound<'py, PyAny>> {
    const CALL: &str = "noise";
    numpy(py)?;
    let kind = match kind {
        "perlin" => NoiseKind::Perlin,
        "simplex" => NoiseKind::Simplex,
        "worley" => NoiseKind::Worley,
        other => {
            return Err(bad(
                CALL,
                "kind",
                format!("unknown kind {other:?}; use perlin, simplex or worley"),
            ))
        }
    };
    if !(scale.is_finite() && scale > 0.0) {
        return Err(bad(CALL, "scale", format!("must be above 0, got {scale}")));
    }
    if !(1..=32).contains(&octaves) {
        return Err(bad(
            CALL,
            "octaves",
            format!("must be between 1 and 32, got {octaves}"),
        ));
    }
    if !(lacunarity.is_finite() && lacunarity > 0.0 && gain.is_finite()) {
        return Err(bad(
            CALL,
            "lacunarity",
            "lacunarity must be above 0 and gain a finite number",
        ));
    }
    if (nx as u64).saturating_mul(nz as u64) > MAX_CELLS {
        return Err(bad(
            CALL,
            "shape",
            format!("{nx} x {nz} cells is more than one array may hold"),
        ));
    }
    let spec = NoiseSpec {
        kind,
        seed,
        scale,
        octaves,
        lacunarity,
        gain,
    };
    let grid = py.detach(|| spec.grid(x0, z0, nx, nz));
    Ok(PyArray1::from_vec(py, grid).reshape([nx, nz])?.into_any())
}

/// The id of a block (any state), the number `to_array`, `from_array` and
/// block maps use for it. 0 is air.
#[pyfunction]
pub fn block_id(block: &Bound<'_, PyAny>) -> PyResult<u32> {
    Ok(to_block(block, "block_id")?.index())
}

/// The block (`Block`) with this id, the inverse of `block_id`.
#[pyfunction]
pub fn block_name(id: u32) -> PyResult<crate::block::PyBlock> {
    BlockId::from_index(id)
        .map(crate::block::PyBlock)
        .ok_or_else(|| {
            bad(
                "block_name",
                "id",
                format!("{id} is not a block id; get ids with cantera.block_id(\"stone\")"),
            )
        })
}

pub fn fill_air(py: Python<'_>, world: &mut World, shape: &crate::shapes::AnyShape, pat: &Pattern) {
    py.detach(|| world.fill_air(shape, pat));
}

/// `(x, y, z)` positions from a sequence or an `(N, 3)` array.
pub fn points3(obj: &Bound<'_, PyAny>, call: &str, arg: &str) -> PyResult<Vec<IVec3>> {
    let list = if obj.hasattr("tolist")? {
        obj.call_method0("tolist")?
    } else {
        obj.clone()
    };
    let rows: Vec<Vec<i64>> = list
        .extract()
        .map_err(|_| bad(call, arg, "expected a list of (x, y, z) positions"))?;
    rows.iter()
        .map(|r| match r.as_slice() {
            [x, y, z] => Ok(IVec3::new(
                corner(*x, arg, call)?,
                corner(*y, arg, call)?,
                corner(*z, arg, call)?,
            )),
            _ => Err(bad(call, arg, "every position needs 3 values (x, y, z)")),
        })
        .collect()
}

/// A small seeded generator for choices that must repeat run to run.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }

    pub fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((x ^ (x >> 31)) % n as u64) as usize
    }
}
