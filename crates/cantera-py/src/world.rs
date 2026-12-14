//! `World`: the sparse build, and everything you do to it.

use crate::block::{to_block, PyBlock};
use crate::check::{PyCheckReport, PyIssue};
use crate::errors::{describe, from_core, with_call, CanteraWarning};
use crate::geom::{extent, ivec3, to_box, volume, PyBox};
use crate::pattern::to_pattern;
use crate::render::{self, PyImage, RenderCache};
use crate::shapes::{check_length, parse_axis, to_shape, AnyShape};
use crate::template::{to_template, PyTemplate};
use crate::terrain;
use cantera_core::version::McVersion;
use cantera_core::version::{find, latest};
use cantera_core::{CanteraError as CoreError, CollectReport};
use cantera_world::{
    BlockId, CheckOptions, CheckReport, Cuboid, Cylinder, DVec3, EditsFile, Ellipsoid, IBox, IVec3,
    Shape, SliceAxis, UVec3, World, WorldOptions,
};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use std::path::PathBuf;

/// Most 16³ sections one operation may touch (4 million blocks each 4096:
/// a 2500³ cube). Past this a typo like `Sphere(c, 1e9)` would eat the
/// machine instead of failing.
const MAX_SECTIONS: u64 = 4_000_000;

/// Environment variables set by `cantera run`.
const ENV_OUTPUT: &str = "CANTERA_OUTPUT";
const ENV_MATERIALS: &str = "CANTERA_MATERIALS";
const ENV_OUTPUT_FORMAT: &str = "CANTERA_OUTPUT_FORMAT";
const ENV_SPLIT_SIZE: &str = "CANTERA_SPLIT_SIZE";
const ENV_Y_OFFSET: &str = "CANTERA_Y_OFFSET";
const ENV_BIOME: &str = "CANTERA_BIOME";
const ENV_NO_BACKUP: &str = "CANTERA_NO_BACKUP";
const ENV_LEVEL_NAME: &str = "CANTERA_LEVEL_NAME";
const ENV_VERSION: &str = "CANTERA_MC_VERSION";
/// Set to `1` by the GUI worker: a `save()` without a path shows the world.
const ENV_GUI: &str = "CANTERA_GUI";
/// `SaveSummary.path` of a world handed to the GUI instead of written.
const GUI_PATH: &str = "<gui>";

fn version_named(name: &str, call: &str) -> PyResult<&'static McVersion> {
    find(name).map_err(|e| from_core(call, e))
}

/// A Minecraft build of any size.
///
/// Only the parts you touch use memory: an empty sky costs nothing, and a
/// filled box of one block costs a few bytes per 16×16×16 section. Every
/// operation that does real work runs in parallel and releases the GIL.
///
/// A container item: `(item, count)` or `(item, count, slot)`.
#[derive(FromPyObject)]
enum Item {
    Slotted(String, u8, u8),
    Next(String, u8),
}

/// Items with their slots: unslotted ones take the first free slot in order.
fn slotted(items: &[Item]) -> Vec<(String, u8, u8)> {
    let taken: Vec<u8> = items
        .iter()
        .filter_map(|i| match i {
            Item::Slotted(_, _, s) => Some(*s),
            Item::Next(..) => None,
        })
        .collect();
    let mut free = (0..=u8::MAX).filter(|s| !taken.contains(s));
    items
        .iter()
        .map(|i| match i {
            Item::Slotted(n, c, s) => (n.clone(), *c, *s),
            Item::Next(n, c) => (n.clone(), *c, free.next().unwrap_or(u8::MAX)),
        })
        .collect()
}

/// Coordinates are blocks: x east, y up, z south, any integer, negatives
/// included. `World()` targets the newest Minecraft version unless you give
/// one (or `cantera run --mc-version` did).
#[pyclass(name = "World", module = "cantera")]
pub struct PyWorld {
    inner: World,
    version: &'static McVersion,
    renders: RenderCache,
}

impl PyWorld {
    pub fn world(&self) -> &World {
        &self.inner
    }
}

pub(crate) fn too_big(shape: &impl Shape, call: &str) -> PyResult<()> {
    let b = shape.bounds();
    let (lo, hi): (IVec3, IVec3) = (b.min >> 4, b.max >> 4);
    let sections = (hi - lo + IVec3::ONE).as_dvec3().element_product();
    if sections > MAX_SECTIONS as f64 {
        let s = b.size();
        return Err(PyValueError::new_err(format!(
            "{call}: the shape spans {} x {} x {} blocks ({sections} sections); the limit is {MAX_SECTIONS} sections per call. Check the radius and the corners",
            s.x, s.y, s.z
        )));
    }
    Ok(())
}

#[pymethods]
impl PyWorld {
    #[new]
    #[pyo3(signature = (version=None))]
    fn new(version: Option<&str>) -> PyResult<Self> {
        let version = match version {
            Some(v) => version_named(v, "World")?,
            None => match std::env::var(ENV_VERSION) {
                Ok(v) if !v.is_empty() => version_named(&v, "World (from CANTERA_MC_VERSION)")?,
                _ => latest(),
            },
        };
        Ok(PyWorld {
            inner: World::new(),
            version,
            renders: RenderCache::default(),
        })
    }

    /// The Minecraft version `save` writes for by default, like `"1.21.11"`.
    #[getter]
    fn version(&self) -> &'static str {
        self.version.name
    }

    /// The block at `pos` (air where nothing was built).
    fn get(&self, pos: &Bound<'_, PyAny>) -> PyResult<PyBlock> {
        let p = ivec3(pos, "pos").map_err(|e| with_call(pos.py(), "World.get", "pos", e))?;
        Ok(PyBlock(self.inner.get(p)))
    }

    /// Puts one block at `pos`. For more than a handful of blocks use
    /// `fill`, the shape methods or `set_many`: they do the work in Rust.
    fn set(&mut self, pos: &Bound<'_, PyAny>, block: &Bound<'_, PyAny>) -> PyResult<()> {
        let py = pos.py();
        let p = ivec3(pos, "pos").map_err(|e| with_call(py, "World.set", "pos", e))?;
        let b = to_block(block, "World.set(block)")?;
        self.inner.set(p, b);
        Ok(())
    }

    /// Puts many blocks at once: `cells` is an iterable of `(pos, block)`.
    /// When a position appears twice the later one wins.
    fn set_many(&mut self, py: Python<'_>, cells: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut parsed: Vec<(IVec3, BlockId)> = Vec::new();
        let mut cache: Vec<(Py<PyAny>, BlockId)> = Vec::new();
        for (i, cell) in cells
            .try_iter()
            .map_err(|_| {
                PyTypeError::new_err(format!(
                    "World.set_many(cells): expected an iterable of (pos, block) pairs, got {}",
                    describe(cells)
                ))
            })?
            .enumerate()
        {
            let cell = cell?;
            let pair: Vec<Bound<'_, PyAny>> = cell
                .try_iter()
                .and_then(|it| it.collect::<PyResult<Vec<_>>>())
                .unwrap_or_default();
            let [pos, block] = &pair[..] else {
                return Err(PyTypeError::new_err(format!(
                    "World.set_many(cells[{i}]): expected a (pos, block) pair, got {}",
                    describe(&cell)
                )));
            };
            let p = ivec3(pos, "pos")
                .map_err(|e| with_call(py, "World.set_many", &format!("cells[{i}]"), e))?;
            // Strings repeat a lot; identical objects are parsed once.
            let b = match cache.iter().find(|(o, _)| o.bind(py).is(block)) {
                Some((_, b)) => *b,
                None => {
                    let b = to_block(block, &format!("World.set_many(cells[{i}])"))?;
                    if cache.len() < 16 {
                        cache.push((block.clone().unbind(), b));
                    }
                    b
                }
            };
            parsed.push((p, b));
        }
        py.detach(|| self.inner.set_many(&parsed));
        Ok(())
    }

    /// Fills `shape` with `pattern`. The shape is a `Box`, `Sphere`,
    /// `Ellipsoid`, `Cylinder` or `Polygon`, or just two corners
    /// `((x1, y1, z1), (x2, y2, z2))`, both included. With `hollow=True` a
    /// box gets only its six faces and keeps what is inside.
    #[pyo3(signature = (shape, pattern, hollow=false))]
    fn fill(
        &mut self,
        py: Python<'_>,
        shape: &Bound<'_, PyAny>,
        pattern: &Bound<'_, PyAny>,
        hollow: bool,
    ) -> PyResult<()> {
        const CALL: &str = "World.fill";
        let shape = to_shape(shape, "shape").map_err(|e| with_call(py, CALL, "shape", e))?;
        let pattern = to_pattern(pattern, "World.fill(pattern)")?;
        too_big(&shape, CALL)?;
        if hollow {
            let AnyShape::Box(Cuboid(b)) = shape else {
                return Err(PyValueError::new_err(format!(
                    "{CALL}: hollow=True works on boxes; for a hollow sphere or cylinder fill the shape and clear a smaller one inside"
                )));
            };
            py.detach(|| self.inner.fill_hollow(b, &pattern));
        } else {
            py.detach(|| self.inner.fill(&shape, &pattern));
        }
        Ok(())
    }

    /// A box between two corners, solid or `hollow`.
    #[pyo3(signature = (a, b, pattern, hollow=false))]
    #[pyo3(name = "box")]
    fn box_(
        &mut self,
        py: Python<'_>,
        a: &Bound<'_, PyAny>,
        b: &Bound<'_, PyAny>,
        pattern: &Bound<'_, PyAny>,
        hollow: bool,
    ) -> PyResult<()> {
        const CALL: &str = "World.box";
        let region = IBox::new(
            ivec3(a, "a").map_err(|e| with_call(py, CALL, "a", e))?,
            ivec3(b, "b").map_err(|e| with_call(py, CALL, "b", e))?,
        );
        let pattern = to_pattern(pattern, "World.box(pattern)")?;
        too_big(&Cuboid(region), CALL)?;
        py.detach(|| {
            if hollow {
                self.inner.fill_hollow(region, &pattern)
            } else {
                self.inner.fill(&Cuboid(region), &pattern)
            }
        });
        Ok(())
    }

    /// A ball of `radius` blocks around the block at `center`.
    fn sphere(
        &mut self,
        py: Python<'_>,
        center: &Bound<'_, PyAny>,
        radius: f64,
        pattern: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        const CALL: &str = "World.sphere";
        let c = ivec3(center, "center").map_err(|e| with_call(py, CALL, "center", e))?;
        extent(radius, "radius").map_err(|e| with_call(py, CALL, "radius", e))?;
        let shape = Ellipsoid::sphere(c, radius);
        let pattern = to_pattern(pattern, "World.sphere(pattern)")?;
        too_big(&shape, CALL)?;
        py.detach(|| self.inner.fill(&shape, &pattern));
        Ok(())
    }

    /// A stretched ball: `radii` is `(rx, ry, rz)`; `center` is a block
    /// position (fractions allowed).
    fn ellipsoid(
        &mut self,
        py: Python<'_>,
        center: &Bound<'_, PyAny>,
        radii: &Bound<'_, PyAny>,
        pattern: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        const CALL: &str = "World.ellipsoid";
        let c =
            crate::geom::center3(center, "center").map_err(|e| with_call(py, CALL, "center", e))?;
        let r: DVec3 =
            crate::geom::dvec3(radii, "radii").map_err(|e| with_call(py, CALL, "radii", e))?;
        for v in r.to_array() {
            extent(v, "every radius").map_err(|e| with_call(py, CALL, "radii", e))?;
        }
        let shape = Ellipsoid {
            center: c + 0.5,
            radii: r,
        };
        let pattern = to_pattern(pattern, "World.ellipsoid(pattern)")?;
        too_big(&shape, CALL)?;
        py.detach(|| self.inner.fill(&shape, &pattern));
        Ok(())
    }

    /// A round column from block `base`, `length` blocks long along `axis`
    /// (`"x"`, `"y"` or `"z"`; negative `length` goes the other way).
    #[pyo3(signature = (base, radius, length, pattern, axis="y"))]
    fn cylinder(
        &mut self,
        py: Python<'_>,
        base: &Bound<'_, PyAny>,
        radius: f64,
        length: i64,
        pattern: &Bound<'_, PyAny>,
        axis: &str,
    ) -> PyResult<()> {
        const CALL: &str = "World.cylinder";
        let base = ivec3(base, "base").map_err(|e| with_call(py, CALL, "base", e))?;
        let axis = parse_axis(axis).map_err(|e| with_call(py, CALL, "axis", e))?;
        extent(radius, "radius").map_err(|e| with_call(py, CALL, "radius", e))?;
        let length = check_length(length).map_err(|e| with_call(py, CALL, "length", e))?;
        let shape = Cylinder {
            base,
            axis,
            radius,
            length,
        };
        let pattern = to_pattern(pattern, "World.cylinder(pattern)")?;
        too_big(&shape, CALL)?;
        py.detach(|| self.inner.fill(&shape, &pattern));
        Ok(())
    }

    /// A flat polygon extruded between `y0` and `y1` (both included);
    /// `points` are `(x, z)` corners, see `Polygon`.
    #[pyo3(signature = (points, y0, y1, pattern))]
    fn polygon(
        &mut self,
        py: Python<'_>,
        points: &Bound<'_, PyAny>,
        y0: i64,
        y1: i64,
        pattern: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let shape = crate::shapes::prism(points, y0, y1)
            .map_err(|e| with_call(py, "World.polygon", "points", e))?;
        let pattern = to_pattern(pattern, "World.polygon(pattern)")?;
        too_big(&shape, "World.polygon")?;
        py.detach(|| self.inner.fill(&shape, &pattern));
        Ok(())
    }

    /// A straight line of blocks from `a` to `b`, both included.
    fn line(
        &mut self,
        py: Python<'_>,
        a: &Bound<'_, PyAny>,
        b: &Bound<'_, PyAny>,
        pattern: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        const CALL: &str = "World.line";
        let (a, b) = (
            ivec3(a, "a").map_err(|e| with_call(py, CALL, "a", e))?,
            ivec3(b, "b").map_err(|e| with_call(py, CALL, "b", e))?,
        );
        let pattern = to_pattern(pattern, "World.line(pattern)")?;
        let span = (b - a).abs().max_element() as u64;
        if span > 50_000_000 {
            return Err(PyValueError::new_err(format!(
                "{CALL}: the line is {span} blocks long; the limit is 50000000"
            )));
        }
        py.detach(|| self.inner.line(a, b, &pattern));
        Ok(())
    }

    /// Weathers `region` (default: the whole build) by exposure and returns
    /// how many blocks it changed or added. `snow_above=y` lays snow on the
    /// tops the sky sees at `y` or higher; `moss_near_water=n` turns stone
    /// bricks and cobblestone within `n` blocks (at most 32) of water mossy;
    /// `wear` (0 to 1) is the chance that an exposed edge of stone, deepslate,
    /// nether or blackstone bricks cracks. The same `seed` gives the same
    /// result.
    #[pyo3(signature = (region=None, snow_above=None, moss_near_water=None, wear=0.0, seed=0))]
    fn weather(
        &mut self,
        py: Python<'_>,
        region: Option<&Bound<'_, PyAny>>,
        snow_above: Option<i32>,
        moss_near_water: Option<i64>,
        wear: f64,
        seed: u64,
    ) -> PyResult<u64> {
        const CALL: &str = "World.weather";
        if !(0.0..=1.0).contains(&wear) {
            return Err(PyValueError::new_err(format!(
                "{CALL}: wear must be between 0 and 1, got {wear}"
            )));
        }
        let moss = match moss_near_water {
            Some(n) if !(0..=i64::from(cantera_world::MAX_MOSS_RADIUS)).contains(&n) => {
                return Err(PyValueError::new_err(format!(
                    "{CALL}: moss_near_water must be between 0 and {}, got {n}",
                    cantera_world::MAX_MOSS_RADIUS
                )))
            }
            other => other.map(|n| n as u32),
        };
        let region = match region.filter(|r| !r.is_none()) {
            Some(r) => to_box(r, "region").map_err(|e| with_call(py, CALL, "region", e))?,
            None => match self.inner.bounds() {
                Some(b) => b,
                None => return Ok(0),
            },
        };
        too_big(&Cuboid(region), CALL)?;
        let opts = cantera_world::WeatherOpts {
            snow_above,
            moss_near_water: moss,
            wear,
            seed,
        };
        let inner = &mut self.inner;
        Ok(py.detach(|| inner.weather(region, &opts)))
    }

    /// A half ball: the upper half (`y >= center.y`) of a ball of `radius`
    /// blocks. `hollow=True` keeps a shell one block thick, open below.
    #[pyo3(signature = (center, radius, pattern, hollow=false))]
    fn dome(
        &mut self,
        py: Python<'_>,
        center: &Bound<'_, PyAny>,
        radius: f64,
        pattern: &Bound<'_, PyAny>,
        hollow: bool,
    ) -> PyResult<()> {
        const CALL: &str = "World.dome";
        let c = ivec3(center, "center").map_err(|e| with_call(py, CALL, "center", e))?;
        extent(radius, "radius").map_err(|e| with_call(py, CALL, "radius", e))?;
        let shape = cantera_world::dome(c, radius, hollow);
        let pattern = to_pattern(pattern, "World.dome(pattern)")?;
        too_big(&shape, CALL)?;
        py.detach(|| self.inner.fill(&shape, &pattern));
        Ok(())
    }

    /// A ring: the blocks within `minor` of the circle of radius `major`
    /// around `center`, lying flat when `axis="y"` (the default).
    #[pyo3(signature = (center, major, minor, pattern, axis="y"))]
    fn torus(
        &mut self,
        py: Python<'_>,
        center: &Bound<'_, PyAny>,
        major: f64,
        minor: f64,
        pattern: &Bound<'_, PyAny>,
        axis: &str,
    ) -> PyResult<()> {
        const CALL: &str = "World.torus";
        let c = ivec3(center, "center").map_err(|e| with_call(py, CALL, "center", e))?;
        extent(major, "major").map_err(|e| with_call(py, CALL, "major", e))?;
        extent(minor, "minor").map_err(|e| with_call(py, CALL, "minor", e))?;
        let axis = parse_axis(axis).map_err(|e| with_call(py, CALL, "axis", e))?;
        let shape = cantera_world::Torus {
            center: c,
            major,
            minor,
            axis,
        };
        let pattern = to_pattern(pattern, "World.torus(pattern)")?;
        too_big(&shape, CALL)?;
        py.detach(|| self.inner.fill(&shape, &pattern));
        Ok(())
    }

    /// A roof over `footprint` (a box; its lowest `y` is the eave level) made
    /// of oriented `stairs` and `slab`, rising one block per step. `kind` is
    /// `"gable"` (ridge along the longer side), `"hip"` or `"cone"`. With
    /// `full` (a block), gable ends are closed. Returns the box it occupies.
    #[pyo3(signature = (footprint, kind="gable", *, stairs, slab, full=None))]
    fn roof(
        &mut self,
        py: Python<'_>,
        footprint: &Bound<'_, PyAny>,
        kind: &str,
        stairs: &str,
        slab: &str,
        full: Option<&str>,
    ) -> PyResult<PyBox> {
        const CALL: &str = "World.roof";
        let region =
            to_box(footprint, "footprint").map_err(|e| with_call(py, CALL, "footprint", e))?;
        let kind = match kind {
            "gable" => cantera_world::RoofKind::Gable,
            "hip" => cantera_world::RoofKind::Hip,
            "cone" => cantera_world::RoofKind::Cone,
            other => {
                return Err(PyValueError::new_err(format!(
                    "{CALL}: kind must be \"gable\", \"hip\" or \"cone\", got {other:?}"
                )))
            }
        };
        too_big(&Cuboid(region), CALL)?;
        let inner = &mut self.inner;
        let b = py
            .detach(|| inner.roof(region, kind, stairs, slab, full))
            .map_err(|e| from_core(CALL, e))?;
        Ok(PyBox(b))
    }

    /// An arch between the pillar blocks `a` and `b` (same height): a half
    /// ellipse `rise` blocks tall and `thickness` thick. `rise=0` is a flat
    /// lintel.
    fn arch(
        &mut self,
        py: Python<'_>,
        a: &Bound<'_, PyAny>,
        b: &Bound<'_, PyAny>,
        rise: i32,
        thickness: i32,
        pattern: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        const CALL: &str = "World.arch";
        let (a, b) = (
            ivec3(a, "a").map_err(|e| with_call(py, CALL, "a", e))?,
            ivec3(b, "b").map_err(|e| with_call(py, CALL, "b", e))?,
        );
        let span = (b - a).abs().max_element() as u64;
        if span > 100_000 || rise > 100_000 || thickness > 100_000 {
            return Err(PyValueError::new_err(format!(
                "{CALL}: the arch is too big (span {span}, rise {rise}, thickness {thickness}); the limit is 100000"
            )));
        }
        let pattern = to_pattern(pattern, "World.arch(pattern)")?;
        let inner = &mut self.inner;
        py.detach(|| inner.arch(a, b, rise, thickness, &pattern))
            .map_err(|e| from_core(CALL, e))
    }

    /// A sign with up to 4 `lines` of at most 15 characters. `block` is any
    /// sign block (`"oak_sign[rotation=4]"`, `"birch_wall_sign[facing=north]"`,
    /// `"oak_hanging_sign"`).
    #[pyo3(signature = (pos, lines, block="oak_sign[rotation=0]", glow=false, color="black"))]
    fn sign(
        &mut self,
        py: Python<'_>,
        pos: &Bound<'_, PyAny>,
        lines: Vec<String>,
        block: &str,
        glow: bool,
        color: &str,
    ) -> PyResult<()> {
        const CALL: &str = "World.sign";
        let p = ivec3(pos, "pos").map_err(|e| with_call(py, CALL, "pos", e))?;
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let dv = self.version.data_version;
        self.inner
            .place_sign(p, block, &lines, glow, color, dv)
            .map_err(|e| from_core(CALL, e))
    }

    /// A chest holding `items`: `(item, count)` pairs fill the slots in
    /// order, `(item, count, slot)` triples choose them.
    #[pyo3(signature = (pos, items=Vec::new(), facing="north"))]
    fn chest(
        &mut self,
        py: Python<'_>,
        pos: &Bound<'_, PyAny>,
        items: Vec<Item>,
        facing: &str,
    ) -> PyResult<()> {
        const CALL: &str = "World.chest";
        let p = ivec3(pos, "pos").map_err(|e| with_call(py, CALL, "pos", e))?;
        let items = slotted(&items);
        let items: Vec<(&str, u8, u8)> =
            items.iter().map(|(i, c, s)| (i.as_str(), *c, *s)).collect();
        let dv = self.version.data_version;
        self.inner
            .place_chest(p, facing, &items, dv)
            .map_err(|e| from_core(CALL, e))
    }

    /// A barrel holding `items` (same forms as `chest`).
    #[pyo3(signature = (pos, items=Vec::new()))]
    fn barrel(&mut self, py: Python<'_>, pos: &Bound<'_, PyAny>, items: Vec<Item>) -> PyResult<()> {
        const CALL: &str = "World.barrel";
        let p = ivec3(pos, "pos").map_err(|e| with_call(py, CALL, "pos", e))?;
        let items = slotted(&items);
        let items: Vec<(&str, u8, u8)> =
            items.iter().map(|(i, c, s)| (i.as_str(), *c, *s)).collect();
        let dv = self.version.data_version;
        self.inner
            .place_barrel(p, &items, dv)
            .map_err(|e| from_core(CALL, e))
    }

    /// A standing banner of `color` with `patterns` as `(pattern, color)`
    /// pairs, bottom layer first. `rotation` is 0 to 15.
    #[pyo3(signature = (pos, color, patterns=Vec::new(), rotation=0))]
    fn banner(
        &mut self,
        py: Python<'_>,
        pos: &Bound<'_, PyAny>,
        color: &str,
        patterns: Vec<(String, String)>,
        rotation: u8,
    ) -> PyResult<()> {
        const CALL: &str = "World.banner";
        let p = ivec3(pos, "pos").map_err(|e| with_call(py, CALL, "pos", e))?;
        let patterns: Vec<(&str, &str)> = patterns
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let dv = self.version.data_version;
        self.inner
            .place_banner(p, color, &patterns, rotation, dv)
            .map_err(|e| from_core(CALL, e))
    }

    /// How many blocks carry a block entity (sign text, chest contents...).
    fn entity_count(&self) -> usize {
        self.inner.entity_count()
    }

    /// A tube of `radius` blocks along a curve through `points`. `curve` is
    /// `"catmull_rom"` (through every point), `"bezier"` (3n+1 points) or
    /// `"polyline"`; `spacing` is the arc length between samples.
    #[pyo3(signature = (points, radius, pattern, curve="catmull_rom", spacing=1.0))]
    fn sweep(
        &mut self,
        py: Python<'_>,
        points: &Bound<'_, PyAny>,
        radius: f64,
        pattern: &Bound<'_, PyAny>,
        curve: &str,
        spacing: f64,
    ) -> PyResult<()> {
        const CALL: &str = "World.sweep";
        let mut pts = Vec::new();
        for (i, item) in points
            .try_iter()
            .map_err(|_| {
                PyTypeError::new_err(format!(
                    "{CALL}: points must be a list of (x, y, z), got {}",
                    describe(points)
                ))
            })?
            .enumerate()
        {
            let item = item?;
            pts.push(
                crate::geom::dvec3(&item, &format!("points[{i}]"))
                    .map_err(|e| with_call(py, CALL, "points", e))?,
            );
        }
        let kind = match curve {
            "catmull_rom" => cantera_world::CurveKind::CatmullRom,
            "bezier" => cantera_world::CurveKind::Bezier,
            "polyline" => cantera_world::CurveKind::Polyline,
            other => {
                return Err(PyValueError::new_err(format!(
                "{CALL}: curve must be \"catmull_rom\", \"bezier\" or \"polyline\", got {other:?}"
            )))
            }
        };
        let pattern = to_pattern(pattern, "World.sweep(pattern)")?;
        let path = cantera_world::spline(&pts, kind, spacing).map_err(|e| from_core(CALL, e))?;
        if path.len() > 5_000_000 {
            return Err(PyValueError::new_err(format!(
                "{CALL}: the curve has {} samples; raise spacing (the limit is 5000000)",
                path.len()
            )));
        }
        let inner = &mut self.inner;
        py.detach(|| inner.sweep(&path, radius, &pattern))
            .map_err(|e| from_core(CALL, e))
    }

    /// Inside `shape` (every block built so far when it is `None`), every
    /// `old` block becomes `new`, which can be a mix.
    #[pyo3(signature = (old, new, shape=None))]
    fn replace(
        &mut self,
        py: Python<'_>,
        old: &Bound<'_, PyAny>,
        new: &Bound<'_, PyAny>,
        shape: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        const CALL: &str = "World.replace";
        let old = to_block(old, "World.replace(old)")?;
        let new = to_pattern(new, "World.replace(new)")?;
        let shape = match shape.filter(|s| !s.is_none()) {
            Some(s) => {
                let shape = to_shape(s, "shape").map_err(|e| with_call(py, CALL, "shape", e))?;
                too_big(&shape, CALL)?;
                shape
            }
            // The whole build: replacing a block that is not air only visits
            // the sections that exist, however far apart they are.
            None => match self.inner.bounds() {
                Some(b) => {
                    let shape = AnyShape::Box(Cuboid(b));
                    if old.is_air() {
                        too_big(&shape, CALL)?;
                    }
                    shape
                }
                None => return Ok(()),
            },
        };
        py.detach(|| self.inner.replace(&shape, old, &new));
        Ok(())
    }

    /// Turns the blocks of `shape` into air; with no shape, empties the
    /// whole world.
    #[pyo3(signature = (shape=None))]
    fn clear(&mut self, py: Python<'_>, shape: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        match shape.filter(|s| !s.is_none()) {
            None => self.inner.clear_all(),
            Some(s) => {
                let shape =
                    to_shape(s, "shape").map_err(|e| with_call(py, "World.clear", "shape", e))?;
                too_big(&shape, "World.clear")?;
                py.detach(|| self.inner.clear(&shape));
            }
        }
        Ok(())
    }

    /// With no argument, a copy of the whole world that shares memory with
    /// it until either is edited. With `region` (a `Box` or two corners), a
    /// `Template` of those blocks, air included, whose `anchor` (a world
    /// position, default the region's lowest corner) lands on the paste
    /// position.
    #[pyo3(signature = (region=None, anchor=None))]
    fn copy(
        &self,
        py: Python<'_>,
        region: Option<&Bound<'_, PyAny>>,
        anchor: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        const CALL: &str = "World.copy";
        let Some(region) = region.filter(|r| !r.is_none()) else {
            if anchor.is_some_and(|a| !a.is_none()) {
                return Err(PyValueError::new_err(format!(
                    "{CALL}(anchor): an anchor only makes sense with a region"
                )));
            }
            let copy = PyWorld {
                inner: self.inner.clone(),
                version: self.version,
                renders: RenderCache::default(),
            };
            return Ok(Py::new(py, copy)?.into_any());
        };
        let b = to_box(region, "region").map_err(|e| with_call(py, CALL, "region", e))?;
        if volume(&b) > u128::from(u64::MAX / 2) {
            return Err(PyValueError::new_err(format!(
                "{CALL}(region): the region is too large ({} blocks)",
                volume(&b)
            )));
        }
        let anchor = match anchor.filter(|a| !a.is_none()) {
            Some(a) => ivec3(a, "anchor").map_err(|e| with_call(py, CALL, "anchor", e))?,
            None => b.min,
        };
        let t = py.detach(|| self.inner.copy_region(b, anchor));
        Ok(Py::new(py, PyTemplate(t))?.into_any())
    }

    /// Puts a `Template` (or another `World`) into this world so that its
    /// anchor lands on `at` (default `(0, 0, 0)`), and returns the `Box`
    /// it covers.
    ///
    /// `rotate` turns it 0, 90, 180 or 270 degrees clockwise seen from above
    /// and `mirror` flips it (`"x"`, `"z"` or `"xz"`); mirror happens first.
    /// Block states turn too: stairs, doors, logs, fences, signs, rails,
    /// chests and the like keep facing the right way. `mode` is `"replace"`
    /// (everything in the template's box overwrites, air included),
    /// `"ignore_air"` (only its solid blocks are written) or `"only_air"`
    /// (its blocks fill only empty places).
    ///
    /// Pasting the same template at multiples of 16 blocks into empty space
    /// shares memory instead of copying it.
    #[pyo3(signature = (template, at=None, rotate=0, mirror=None, mode="replace"))]
    fn paste(
        slf: &Bound<'_, Self>,
        template: &Bound<'_, PyAny>,
        at: Option<&Bound<'_, PyAny>>,
        rotate: i64,
        mirror: Option<&str>,
        mode: &str,
    ) -> PyResult<PyBox> {
        const CALL: &str = "World.paste";
        let py = slf.py();
        // The template is read before this world is borrowed for writing, so
        // `w.paste(w, ...)` works: it pastes a snapshot of itself.
        let t = to_template(template)?;
        let at = match at.filter(|a| !a.is_none()) {
            Some(a) => ivec3(a, "at").map_err(|e| with_call(py, CALL, "at", e))?,
            None => IVec3::ZERO,
        };
        let o = crate::template::orient(rotate, mirror)?;
        let m = crate::template::mode(mode)?;
        let placed = t.placed_bounds(at, o);
        if volume(&placed) > u128::from(u64::MAX / 2) {
            return Err(PyValueError::new_err(format!(
                "{CALL}(at): the pasted box would be too large"
            )));
        }
        let mut this = slf.try_borrow_mut()?;
        let world = &mut this.inner;
        let b = py.detach(|| world.paste(&t, at, o, m));
        Ok(PyBox(b))
    }

    /// Turns a heightmap into ground.
    ///
    /// `heights` is a 2D array `[x][z]` (numpy, rounded to whole blocks): the
    /// `y` of the surface block of every column. That block is `top`, the
    /// `depth` blocks under it are `fill` and everything below down to
    /// `bottom` is `deep`. Each can be a block, a `mix(...)` or a 2D array
    /// of block ids shaped like `heights` (a biome map: `sand` here, `grass`
    /// there). `origin` is the `(x, z)` of `heights[0][0]`. Only cells from
    /// `bottom` up to the surface are written; what is above stays.
    #[pyo3(signature = (heights, top=None, fill=None, depth=3, deep=None, origin=(0, 0), bottom=0))]
    #[allow(clippy::too_many_arguments)]
    fn terrain<'py>(
        &mut self,
        py: Python<'py>,
        heights: &Bound<'py, PyAny>,
        top: Option<&Bound<'py, PyAny>>,
        fill: Option<&Bound<'py, PyAny>>,
        depth: i64,
        deep: Option<&Bound<'py, PyAny>>,
        origin: (i64, i64),
        bottom: i64,
    ) -> PyResult<()> {
        let name = |given: Option<&Bound<'py, PyAny>>, default: &str| match given {
            Some(g) if !g.is_none() => g.clone(),
            _ => pyo3::types::PyString::new(py, default).into_any(),
        };
        terrain::terrain(
            py,
            &mut self.inner,
            heights,
            &name(top, "grass_block"),
            &name(fill, "dirt"),
            depth,
            &name(deep, "stone"),
            origin,
            bottom,
        )
    }

    /// Like `fill`, but only air cells change: water into a valley, snow
    /// into the gaps.
    fn fill_air(
        &mut self,
        py: Python<'_>,
        shape: &Bound<'_, PyAny>,
        pattern: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        const CALL: &str = "World.fill_air";
        let shape = to_shape(shape, "shape").map_err(|e| with_call(py, CALL, "shape", e))?;
        let pattern = to_pattern(pattern, "World.fill_air(pattern)")?;
        too_big(&shape, CALL)?;
        terrain::fill_air(py, &mut self.inner, &shape, &pattern);
        Ok(())
    }

    /// The ids of a region as a numpy `uint32` array `[x][y][z]` (0 is air;
    /// see `block_id`). It is a copy: editing it does not change the world;
    /// write it back with `from_array`.
    fn to_array<'py>(
        &self,
        py: Python<'py>,
        region: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        terrain::to_array(py, &self.inner, region)
    }

    /// Writes a 3D array of block ids `[x][y][z]` with its first cell at
    /// `origin`. With `skip_air=True` the zeros leave the world as it is.
    #[pyo3(signature = (array, origin=None, skip_air=false))]
    #[allow(clippy::wrong_self_convention)]
    fn from_array(
        &mut self,
        py: Python<'_>,
        array: &Bound<'_, PyAny>,
        origin: Option<&Bound<'_, PyAny>>,
        skip_air: bool,
    ) -> PyResult<()> {
        let origin = match origin.filter(|o| !o.is_none()) {
            Some(o) => {
                ivec3(o, "origin").map_err(|e| with_call(py, "World.from_array", "origin", e))?
            }
            None => IVec3::ZERO,
        };
        terrain::from_array(py, &mut self.inner, array, origin, skip_air)
    }

    /// The `y` of the highest block of every column of `region` (default:
    /// the whole build), as an `[x][z]` numpy `int32` array. Columns with
    /// nothing are `missing`. `ignore` lists blocks to see through
    /// (`["oak_leaves", "oak_log"]`); air always is.
    #[pyo3(signature = (region=None, ignore=None, missing=i32::MIN))]
    fn heightmap<'py>(
        &self,
        py: Python<'py>,
        region: Option<&Bound<'py, PyAny>>,
        ignore: Option<&Bound<'py, PyAny>>,
        missing: i32,
    ) -> PyResult<Bound<'py, PyAny>> {
        terrain::heightmap(py, &self.inner, region, ignore, missing)
    }

    /// The `y` of the highest block at `(x, z)`, or `None` for an empty
    /// column. `ignore` as in `heightmap`.
    #[pyo3(signature = (x, z, ignore=None))]
    fn highest(&self, x: i64, z: i64, ignore: Option<&Bound<'_, PyAny>>) -> PyResult<Option<i32>> {
        let ignore = terrain::ignore_list(ignore, "World.highest")?;
        terrain::highest(&self.inner, x, z, &ignore)
    }

    /// The position just above the ground at `(x, z)`: `(x, highest + 1, z)`,
    /// where something can stand. `None` for an empty column. Both
    /// `surface(x, z)` and `surface((x, z))` work.
    #[pyo3(signature = (x, z=None, ignore=None))]
    fn surface(
        &self,
        x: &Bound<'_, PyAny>,
        z: Option<i64>,
        ignore: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Option<(i64, i64, i64)>> {
        let (x, z): (i64, i64) = match z {
            Some(z) => (x.extract()?, z),
            None => x.extract().map_err(|_| {
                PyValueError::new_err("World.surface: give x and z, or one (x, z) pair")
            })?,
        };
        let ignore = terrain::ignore_list(ignore, "World.surface")?;
        let top = terrain::highest(&self.inner, x, z, &ignore)?;
        Ok(top.map(|y| (x, y as i64 + 1, z)))
    }

    /// Where a block is: an `(N, 3)` numpy array of positions, sorted. Looks
    /// in `region` (default: the whole build).
    #[pyo3(name = "where", signature = (block, region=None))]
    fn where_<'py>(
        &self,
        py: Python<'py>,
        block: &Bound<'py, PyAny>,
        region: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        terrain::find(py, &self.inner, block, region)
    }

    /// The visible shell of the build: an `(N, 3)` numpy array with every
    /// block of `region` (default: all) that touches air.
    #[pyo3(signature = (region=None))]
    fn exposed<'py>(
        &self,
        py: Python<'py>,
        region: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        terrain::exposed(py, &self.inner, region)
    }

    /// Blurs the ground of `region` (default: all) `iterations` times, so
    /// hills lose their jagged steps. The surface block stays on top.
    #[pyo3(signature = (region=None, iterations=1, ignore=None))]
    fn smooth(
        &mut self,
        py: Python<'_>,
        region: Option<&Bound<'_, PyAny>>,
        iterations: u32,
        ignore: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        terrain::smooth(py, &mut self.inner, region, iterations, ignore)
    }

    /// Thermal erosion: ground steeper than `talus` blocks per step slides
    /// down into its lower neighbours, `iterations` times.
    #[pyo3(signature = (region=None, iterations=10, talus=1.0, ignore=None))]
    fn erode(
        &mut self,
        py: Python<'_>,
        region: Option<&Bound<'_, PyAny>>,
        iterations: u32,
        talus: f64,
        ignore: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        terrain::erode(py, &mut self.inner, region, iterations, talus, ignore)
    }

    /// Replaces the top `depth` blocks of the ground of `region` (default:
    /// all) with `block`: grass over dirt, snow over stone.
    #[pyo3(signature = (block, region=None, depth=1, ignore=None))]
    fn overlay(
        &mut self,
        py: Python<'_>,
        block: &Bound<'_, PyAny>,
        region: Option<&Bound<'_, PyAny>>,
        depth: i64,
        ignore: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        terrain::overlay(py, &mut self.inner, block, region, depth, ignore)
    }

    /// Evenly spread random points on the ground (Poisson disk): no two
    /// closer than `spacing` blocks. An `(N, 3)` numpy array of positions
    /// just above the surface, ready for `paste_many`. The same `seed` gives
    /// the same points.
    #[pyo3(signature = (spacing, region=None, seed=0, ignore=None))]
    fn scatter<'py>(
        &self,
        py: Python<'py>,
        spacing: f64,
        region: Option<&Bound<'py, PyAny>>,
        seed: u64,
        ignore: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        terrain::scatter(py, &self.inner, spacing, region, seed, ignore)
    }

    /// Lays a road along `points` (`(x, z)` pairs), `width` blocks wide. It
    /// follows the ground and replaces its top block, or is flat at `y`.
    ///
    /// With `max_slope` the road finds its own way (A*) between consecutive
    /// points: it rises at most `max_slope` blocks per block, puts `slab`
    /// before one-block rises, digs up to `max_cut` blocks into hills and,
    /// with `bridge=True`, decks over water; without a way it raises an error.
    #[pyo3(signature = (points, width=3, block=None, y=None, ignore=None, *, max_slope=None, bridge=false, slab=None, max_cut=2))]
    #[allow(clippy::too_many_arguments)]
    fn road(
        &mut self,
        py: Python<'_>,
        points: &Bound<'_, PyAny>,
        width: i64,
        block: Option<&Bound<'_, PyAny>>,
        y: Option<i64>,
        ignore: Option<&Bound<'_, PyAny>>,
        max_slope: Option<f64>,
        bridge: bool,
        slab: Option<&Bound<'_, PyAny>>,
        max_cut: i64,
    ) -> PyResult<()> {
        let default = pyo3::types::PyString::new(py, "stone_bricks").into_any();
        let smart = max_slope.map(|max_slope| terrain::SmartRoad {
            max_slope,
            bridge,
            slab: slab.filter(|s| !s.is_none()),
            max_cut,
        });
        if smart.is_none() && (bridge || slab.is_some_and(|s| !s.is_none())) {
            return Err(PyValueError::new_err(
                "World.road: bridge= and slab= need max_slope= (they belong to the smart road)",
            ));
        }
        terrain::road(
            py,
            &mut self.inner,
            points,
            width,
            block.unwrap_or(&default),
            y,
            ignore,
            smart,
        )
    }

    /// `paste` at many places in one call: `points` is an `(N, 3)` array or
    /// list of positions (what `scatter` returns). `rotate` is 0/90/180/270,
    /// `"random"` (each copy turns by a quarter chosen from `seed`) or one
    /// angle per point; `mirror` is `None`, `"x"`, `"z"`, `"xz"` or
    /// `"random"`. The same `seed` always builds the same thing. Returns how
    /// many copies were pasted.
    #[pyo3(signature = (template, points, rotate=None, mirror=None, seed=0, mode="replace"))]
    fn paste_many(
        slf: &Bound<'_, Self>,
        template: &Bound<'_, PyAny>,
        points: &Bound<'_, PyAny>,
        rotate: Option<&Bound<'_, PyAny>>,
        mirror: Option<&Bound<'_, PyAny>>,
        seed: u64,
        mode: &str,
    ) -> PyResult<usize> {
        const CALL: &str = "World.paste_many";
        let py = slf.py();
        let t = to_template(template)?;
        let at = terrain::points3(points, CALL, "points")?;
        let m = crate::template::mode(mode)?;
        let turns: Vec<i64> = match rotate.filter(|r| !r.is_none()) {
            None => vec![0; at.len()],
            Some(r) if r.is_instance_of::<pyo3::types::PyString>() => {
                if r.extract::<String>()? != "random" {
                    return Err(PyValueError::new_err(format!(
                        "{CALL}(rotate): use 0, 90, 180, 270, \"random\" or one angle per point"
                    )));
                }
                let mut rng = terrain::Rng::new(seed);
                (0..at.len()).map(|_| 90 * rng.below(4) as i64).collect()
            }
            Some(r) => match r.extract::<i64>() {
                Ok(angle) => vec![angle; at.len()],
                Err(_) => {
                    let list = if r.hasattr("tolist")? {
                        r.call_method0("tolist")?
                    } else {
                        r.clone()
                    };
                    let angles: Vec<i64> = list.extract().map_err(|_| {
                        PyValueError::new_err(format!(
                            "{CALL}(rotate): expected an angle or one angle per point"
                        ))
                    })?;
                    if angles.len() != at.len() {
                        return Err(PyValueError::new_err(format!(
                            "{CALL}(rotate): {} angles for {} points",
                            angles.len(),
                            at.len()
                        )));
                    }
                    angles
                }
            },
        };
        let mirrors: Vec<Option<&'static str>> = match mirror.filter(|m| !m.is_none()) {
            None => vec![None; at.len()],
            Some(m) => match m.extract::<String>()?.as_str() {
                "random" => {
                    let mut rng = terrain::Rng::new(seed ^ 0xA5A5_5A5A);
                    (0..at.len())
                        .map(|_| [None, Some("x"), Some("z"), Some("xz")][rng.below(4)])
                        .collect()
                }
                "x" => vec![Some("x"); at.len()],
                "z" => vec![Some("z"); at.len()],
                "xz" => vec![Some("xz"); at.len()],
                _ => {
                    return Err(PyValueError::new_err(format!(
                        "{CALL}(mirror): use None, \"x\", \"z\", \"xz\" or \"random\""
                    )))
                }
            },
        };
        let orients = turns
            .iter()
            .zip(&mirrors)
            .map(|(&r, &mi)| crate::template::orient(r, mi))
            .collect::<PyResult<Vec<_>>>()?;
        let mut this = slf.try_borrow_mut()?;
        let world = &mut this.inner;
        py.detach(|| {
            for (p, o) in at.iter().zip(&orients) {
                world.paste(&t, *p, *o, m);
            }
        });
        Ok(at.len())
    }

    /// Looks for the mistakes that look fine in a render but break in the
    /// game, with exact coordinates: torches, plants, carpets, rails, signs
    /// and ladders with nothing to hold them, door halves and beds that are
    /// incomplete, tall plants missing a half, water or lava that can flow
    /// out, groups of blocks that do not touch the ground layer (`floating`;
    /// `ground` is that layer's `y`, default the lowest block) and blocks
    /// that do not exist in the world's Minecraft version. Sand, gravel,
    /// concrete powder, anvils and dragon eggs over nothing, and scaffolding
    /// more than 6 blocks from a supported column, are `falling_block`.
    /// With `gameplay=True` it also reports `blocked_access`: doors with a
    /// solid block in front or behind and stairs with less than 2 blocks of
    /// headroom.
    ///
    /// Looks in `region` (default: the whole build); `limit` caps how many of
    /// each kind are listed (the totals still count all). Returns a
    /// `CheckReport`: `report.ok`, `report.issues`, `print(report)`.
    #[pyo3(signature = (region=None, *, floating=true, ground=None, gameplay=false, limit=50))]
    fn check(
        &self,
        py: Python<'_>,
        region: Option<&Bound<'_, PyAny>>,
        floating: bool,
        ground: Option<i64>,
        gameplay: bool,
        limit: usize,
    ) -> PyResult<PyCheckReport> {
        const CALL: &str = "World.check";
        let Some(b) = (match region.filter(|r| !r.is_none()) {
            Some(r) => Some(to_box(r, "region").map_err(|e| with_call(py, CALL, "region", e))?),
            None => self.inner.bounds(),
        }) else {
            return Ok(CheckReport::default().into());
        };
        let ground = ground
            .map(|g| {
                i32::try_from(g).map_err(|_| {
                    PyValueError::new_err(format!("{CALL}(ground): {g} is out of range"))
                })
            })
            .transpose()?;
        let opts = CheckOptions {
            floating,
            ground,
            gameplay,
            limit,
            data_version: self.version.data_version,
        };
        Ok(py.detach(|| self.inner.check(b, &opts)).into())
    }

    /// A plain-text summary of `region` (default: the whole build) for
    /// reasoning without a picture: size, how full the box is, the `top`
    /// main blocks, and what each band of heights is made of.
    #[pyo3(signature = (region=None, top=8))]
    fn describe(
        &self,
        py: Python<'_>,
        region: Option<&Bound<'_, PyAny>>,
        top: usize,
    ) -> PyResult<String> {
        const CALL: &str = "World.describe";
        let Some(b) = (match region.filter(|r| !r.is_none()) {
            Some(r) => Some(to_box(r, "region").map_err(|e| with_call(py, CALL, "region", e))?),
            None => self.inner.bounds(),
        }) else {
            return Ok("empty: nothing built yet".into());
        };
        Ok(py.detach(|| self.inner.describe(b, top.max(1))))
    }

    /// One plane of the build as text, to check walls, doors and stairs to
    /// the block without a picture. `y=` is a floor plan (north up, east
    /// right), `z=` and `x=` are elevations (sky up). Give exactly one.
    /// Each block is one character (`.` is air) with exact coordinates on
    /// the edges and a `Legend:` at the bottom; the same build always prints
    /// the same text. `region` limits it; a side may be at most 128 blocks.
    #[pyo3(signature = (y=None, *, x=None, z=None, region=None))]
    fn slice_text(
        &self,
        py: Python<'_>,
        y: Option<i64>,
        x: Option<i64>,
        z: Option<i64>,
        region: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<String> {
        const CALL: &str = "World.slice_text";
        let coord = |name: &str, v: i64| {
            i32::try_from(v)
                .map_err(|_| PyValueError::new_err(format!("{CALL}({name}): {v} is out of range")))
        };
        let axis = match (y, x, z) {
            (Some(y), None, None) => SliceAxis::Y(coord("y", y)?),
            (None, Some(x), None) => SliceAxis::X(coord("x", x)?),
            (None, None, Some(z)) => SliceAxis::Z(coord("z", z)?),
            _ => {
                return Err(PyValueError::new_err(format!(
                    "{CALL}: give exactly one plane coordinate: y=, x= or z="
                )))
            }
        };
        let region = match region.filter(|r| !r.is_none()) {
            Some(r) => Some(to_box(r, "region").map_err(|e| with_call(py, CALL, "region", e))?),
            None => None,
        };
        py.detach(|| self.inner.slice_text(axis, region))
            .map_err(|msg| PyValueError::new_err(format!("{CALL}: {msg}")))
    }

    /// Rewrites the connection state of every fence, wall, glass pane, iron
    /// bar and stair from its neighbours: fence arms (`north=true`), wall
    /// arms and posts (`east=low`, `up=false`), pane arms and stair corners
    /// (`shape=inner_left`...). Call it after placing roofs, enclosures or
    /// windows. Looks in `region` (default: the whole build) and returns how
    /// many blocks changed; a second call returns 0.
    #[pyo3(signature = (region=None))]
    fn connect(&mut self, py: Python<'_>, region: Option<&Bound<'_, PyAny>>) -> PyResult<u64> {
        const CALL: &str = "World.connect";
        let region = match region.filter(|r| !r.is_none()) {
            Some(r) => Some(to_box(r, "region").map_err(|e| with_call(py, CALL, "region", e))?),
            None => None,
        };
        let inner = &mut self.inner;
        Ok(py.detach(|| inner.connect(region)))
    }

    /// A 16-digit hex hash of every block and where it is. The same build
    /// always has the same fingerprint, in any process, however it was made:
    /// compare two to know if a change altered anything.
    fn fingerprint(&self, py: Python<'_>) -> String {
        format!("{:016x}", py.detach(|| self.inner.fingerprint()))
    }

    /// Lays the hand edits the GUI saved next to a script (a
    /// `*.edits.json`) over this world, so `cantera run` builds what the GUI
    /// shows. Later entries win. Returns the block names the file uses that
    /// are not blocks; those entries are skipped.
    fn apply_edits(&mut self, py: Python<'_>, path: PathBuf) -> PyResult<Vec<String>> {
        let inner = &mut self.inner;
        py.detach(|| EditsFile::read(&path).and_then(|f| f.apply_to_world(inner)))
            .map_err(|e| from_core(&format!("World.apply_edits({})", path.display()), e))
    }

    /// A picture of the build, to see what you made.
    ///
    /// `view` is `"iso"` (from a corner: `angle` 0-3 or `"ne"`, `"se"`,
    /// `"sw"`, `"nw"`), `"top"` (north up), `"side"` (looking from `side`:
    /// `"north"`, `"south"`, `"east"` or `"west"`), `"slice"` (the layer at
    /// height `y`, seen from above) or `"free"` (a camera at `eye` looking at
    /// `target`, with `fov` degrees of view). `region` frames and keeps only
    /// that part. With `path` (a `.png`) the file is written as well; the
    /// returned `Image` holds the pixels either way. `grid=True` draws block
    /// coordinates, `axes=True` the x (red), y (green) and z (blue) axes.
    /// `highlight_issues` circles the blocks `check()` complains about: `True`
    /// runs `check()` first, or pass its `CheckReport` or a list of `Issue`s.
    /// The GPU is used when there is one, else the CPU draws it, slower.
    #[pyo3(signature = (
        path=None, view="iso", *, angle=None, side="south", y=None, size=None,
        region=None, eye=None, target=None, fov=60.0, grid=false, axes=false,
        backend="auto", background=None, supersample=2, highlight_issues=None
    ))]
    #[allow(clippy::too_many_arguments)]
    fn render(
        &mut self,
        py: Python<'_>,
        path: Option<PathBuf>,
        view: &str,
        angle: Option<&Bound<'_, PyAny>>,
        side: &str,
        y: Option<i32>,
        size: Option<&Bound<'_, PyAny>>,
        region: Option<&Bound<'_, PyAny>>,
        eye: Option<&Bound<'_, PyAny>>,
        target: Option<&Bound<'_, PyAny>>,
        fov: f32,
        grid: bool,
        axes: bool,
        backend: &str,
        background: Option<(u8, u8, u8)>,
        supersample: u32,
        highlight_issues: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<PyImage> {
        let markers = highlight_markers(self, py, highlight_issues, region)?;
        render::render(
            py,
            &mut self.inner,
            &mut self.renders,
            render::Args {
                path,
                view,
                angle,
                side,
                y,
                size,
                region,
                eye,
                target,
                fov,
                grid,
                axes,
                backend,
                background,
                supersample,
                markers,
            },
        )
    }

    /// Frees memory held by sections that are all air or keep stale palettes.
    fn compact(&mut self, py: Python<'_>) {
        py.detach(|| self.inner.compact());
    }

    /// The box around everything built, or `None` for an empty world.
    #[getter]
    fn bounds(&self, py: Python<'_>) -> Option<PyBox> {
        py.detach(|| self.inner.bounds()).map(PyBox)
    }

    /// Number of non-air blocks.
    fn __len__(&self, py: Python<'_>) -> usize {
        py.detach(|| self.inner.total_blocks()) as usize
    }

    /// How many blocks of `block` there are (all non-air blocks if omitted).
    ///
    /// With `region` (a `Box` or two corners) only that part is counted.
    #[pyo3(signature = (block=None, region=None))]
    fn count(
        &self,
        py: Python<'_>,
        block: Option<&Bound<'_, PyAny>>,
        region: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<u64> {
        if let Some(region) = region.filter(|r| !r.is_none()) {
            return terrain::count_in(py, &self.inner, block.filter(|b| !b.is_none()), region);
        }
        let Some(block) = block.filter(|b| !b.is_none()) else {
            return Ok(py.detach(|| self.inner.total_blocks()));
        };
        let id = to_block(block, "World.count(block)")?;
        let counts = py.detach(|| self.inner.counts());
        Ok(counts.iter().find(|(b, _)| *b == id).map_or(0, |(_, n)| *n))
    }

    /// The bill of materials: `[(name, count), ...]`, most used first. With
    /// `format` (`"text"`, `"md"` or `"csv"`) it is a string instead, with
    /// stacks and shulker boxes when `stacks` is true (the default); blocks
    /// fold into the items they cost, states dropped.
    #[pyo3(signature = (format=None, stacks=true))]
    fn materials(&self, py: Python<'_>, format: Option<&str>, stacks: bool) -> PyResult<Py<PyAny>> {
        let counts: Vec<(String, u64)> = py
            .detach(|| self.inner.counts())
            .into_iter()
            .map(|(b, n)| (b.name().to_string(), n))
            .collect();
        match format {
            None => Ok(counts.into_pyobject(py)?.into_any().unbind()),
            Some(f) => {
                let fmt = cantera_core::materials::MaterialsFormat::parse(f).ok_or_else(|| {
                    PyValueError::new_err(format!(
                        "World.materials(format): expected \"text\", \"md\" or \"csv\", got {f:?}"
                    ))
                })?;
                let lines = cantera_core::materials::shulker_summary(&counts);
                let text = cantera_core::materials::render(&lines, fmt, stacks);
                Ok(text.into_pyobject(py)?.into_any().unbind())
            }
        }
    }

    /// Size and memory of the build.
    fn stats(&self, py: Python<'_>) -> PyStats {
        let (bounds, blocks, counts) = py.detach(|| {
            (
                self.inner.bounds(),
                self.inner.total_blocks(),
                self.inner.counts(),
            )
        });
        PyStats {
            bounds: bounds.map(PyBox),
            blocks,
            kinds: counts.len(),
            sections: self.inner.section_count(),
            memory_bytes: self.inner.memory_bytes(),
        }
    }

    /// Writes the build to a `.litematic` or `.schem` file (the extension
    /// picks the format) and returns a `SaveSummary`.
    ///
    /// `path` may be left out when the script runs under
    /// `cantera run script.py -o out.litematic`. `version` overrides the
    /// world's Minecraft version; `region` saves only that part (a `Box` or
    /// two corners) instead of everything. An existing file is replaced, and
    /// only once the new one is complete.
    #[pyo3(signature = (path=None, version=None, region=None))]
    fn save(
        slf: &Bound<'_, Self>,
        py: Python<'_>,
        path: Option<PathBuf>,
        version: Option<&str>,
        region: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<PySaveSummary> {
        const CALL: &str = "World.save";
        let this = slf.borrow();
        let inner = &this.inner;
        let gui = path.is_none() && std::env::var_os(ENV_GUI).is_some_and(|v| v == "1");
        let implicit_env = path.is_none() && !gui;
        let path = match path {
            Some(p) => p,
            None if gui => PathBuf::new(),
            None => std::env::var_os(ENV_OUTPUT)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .ok_or_else(|| {
                    PyValueError::new_err(format!(
                        "{CALL}(path): no file given; pass one, e.g. w.save(\"build.litematic\"), or run the script with `cantera run script.py -o build.litematic`"
                    ))
                })?,
        };
        let mc = match version {
            Some(v) => version_named(v, "World.save(version)")?,
            None => this.version,
        };
        let region = match region.filter(|r| !r.is_none()) {
            Some(r) => Some(to_box(r, "region").map_err(|e| with_call(py, CALL, "region", e))?),
            None => None,
        };
        if gui {
            // The GUI shows the whole world, so `region` only gets checked.
            let (bounds, counts) = py.detach(|| (inner.bounds(), inner.counts()));
            let bounds = bounds.ok_or_else(|| from_core(CALL, CoreError::EmptyWorld))?;
            let counts: Vec<(String, u64)> = counts
                .into_iter()
                .map(|(b, n)| (b.name().to_string(), n))
                .collect();
            crate::gui::show(slf.clone().unbind());
            return with_materials(
                implicit_env,
                PySaveSummary {
                    path: GUI_PATH.into(),
                    region: PyBox(bounds),
                    blocks: counts.iter().map(|(_, n)| n).sum(),
                    counts,
                    warnings: Vec::new(),
                    version: mc.name,
                },
            );
        }
        if implicit_env {
            let fmt = std::env::var(ENV_OUTPUT_FORMAT).unwrap_or_default();
            if fmt == "world" {
                let mut opts = WorldOptions::default();
                if let Ok(v) = std::env::var(ENV_Y_OFFSET) {
                    if let Ok(y) = v.parse::<i32>() {
                        opts.y_offset = y;
                    }
                }
                if let Ok(b) = std::env::var(ENV_BIOME) {
                    if !b.is_empty() {
                        opts.biome = b;
                    }
                }
                if std::env::var_os(ENV_NO_BACKUP).is_some_and(|v| v == "1") {
                    opts.backup = false;
                }
                if let Ok(n) = std::env::var(ENV_LEVEL_NAME) {
                    if !n.is_empty() {
                        opts.level_name = n;
                    }
                } else if let Some(n) = path.file_name().and_then(|s| s.to_str()) {
                    opts.level_name = n.to_string();
                }
                let report = CollectReport::default();
                let (summary, bounds, counts) = py
                    .detach(|| -> cantera_core::Result<_> {
                        let s = inner.save_world(&path, mc, &opts, &report)?;
                        let b = inner
                            .bounds()
                            .unwrap_or(IBox::new(IVec3::ZERO, IVec3::ZERO));
                        let c: Vec<(String, u64)> = inner
                            .counts()
                            .into_iter()
                            .map(|(blk, n)| (blk.name().to_string(), n))
                            .collect();
                        Ok((s, b, c))
                    })
                    .map_err(|e| from_core(&format!("{CALL}({})", path.display()), e))?;
                let warnings: Vec<String> =
                    report.warnings().iter().map(|w| w.to_string()).collect();
                for w in &warnings {
                    PyErr::warn(
                        py,
                        &py.get_type::<CanteraWarning>(),
                        &std::ffi::CString::new(w.as_str()).unwrap_or_default(),
                        1,
                    )?;
                }
                return with_materials(
                    implicit_env,
                    PySaveSummary {
                        path: summary.folder.display().to_string(),
                        region: PyBox(bounds),
                        blocks: summary.blocks,
                        counts,
                        warnings,
                        version: mc.name,
                    },
                );
            } else if fmt == "parts" {
                let side: u32 = std::env::var(ENV_SPLIT_SIZE)
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(256);
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("cantera")
                    .to_string();
                let report = CollectReport::default();
                let (summary, bounds, counts) = py
                    .detach(|| -> cantera_core::Result<_> {
                        let s = inner.save_parts(
                            &path,
                            &name,
                            mc,
                            UVec3::new(side, 384, side),
                            region,
                            &report,
                        )?;
                        let b = region
                            .or_else(|| inner.bounds())
                            .unwrap_or(IBox::new(IVec3::ZERO, IVec3::ZERO));
                        let c: Vec<(String, u64)> = inner
                            .counts()
                            .into_iter()
                            .map(|(blk, n)| (blk.name().to_string(), n))
                            .collect();
                        Ok((s, b, c))
                    })
                    .map_err(|e| from_core(&format!("{CALL}({})", path.display()), e))?;
                let warnings: Vec<String> =
                    report.warnings().iter().map(|w| w.to_string()).collect();
                return with_materials(
                    implicit_env,
                    PySaveSummary {
                        path: summary.dir.display().to_string(),
                        region: PyBox(bounds),
                        blocks: summary.total_blocks,
                        counts,
                        warnings,
                        version: mc.name,
                    },
                );
            }
        }
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("mcstructure"))
        {
            let report = CollectReport::default();
            let (summary, counts) = py
                .detach(|| -> cantera_core::Result<_> {
                    let s = inner.save_mcstructure(&path, region, &report)?;
                    let counts: Vec<(String, u64)> = inner
                        .counts()
                        .into_iter()
                        .map(|(b, n)| (b.name().to_string(), n))
                        .collect();
                    Ok((s, counts))
                })
                .map_err(|e| from_core(&format!("{CALL}({})", path.display()), e))?;
            let warnings: Vec<String> = report.warnings().iter().map(|w| w.to_string()).collect();
            for w in &warnings {
                PyErr::warn(
                    py,
                    &py.get_type::<CanteraWarning>(),
                    &std::ffi::CString::new(w.as_str()).unwrap_or_default(),
                    1,
                )?;
            }
            return with_materials(
                implicit_env,
                PySaveSummary {
                    path: path.display().to_string(),
                    region: PyBox(summary.region),
                    blocks: summary.blocks,
                    counts,
                    warnings,
                    version: mc.name,
                },
            );
        }
        let report = CollectReport::default();
        let summary = py
            .detach(|| inner.save(&path, mc, region, &report))
            .map_err(|e| from_core(&format!("{CALL}({})", path.display()), e))?;
        let warnings: Vec<String> = report.warnings().iter().map(|w| w.to_string()).collect();
        for w in &warnings {
            PyErr::warn(
                py,
                &py.get_type::<CanteraWarning>(),
                &std::ffi::CString::new(w.as_str()).unwrap_or_default(),
                1,
            )?;
        }
        with_materials(
            implicit_env,
            PySaveSummary {
                path: path.display().to_string(),
                region: PyBox(summary.region),
                blocks: summary.total_blocks,
                counts: summary.counts,
                warnings,
                version: mc.name,
            },
        )
    }

    /// Writes the build directly into a Minecraft Java 1.18+ world folder
    /// (`region/r.<x>.<z>.mca`). Creates `level.dat` if the folder is new,
    /// and backs up modified region files by default when updating an existing
    /// world.
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (folder=None, *, version=None, y_offset=0, biome="minecraft:plains", backup=true, level_name=None))]
    fn save_world(
        &self,
        py: Python<'_>,
        folder: Option<PathBuf>,
        version: Option<&str>,
        y_offset: i32,
        biome: &str,
        backup: bool,
        level_name: Option<String>,
    ) -> PyResult<PyWorldSummary> {
        const CALL: &str = "World.save_world";
        let folder = match folder {
            Some(p) => p,
            None => std::env::var_os(ENV_OUTPUT)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .ok_or_else(|| {
                    PyValueError::new_err(format!(
                        "{CALL}(folder): no folder given; pass one, e.g. w.save_world(\"my_world\")"
                    ))
                })?,
        };
        let mc = match version {
            Some(v) => version_named(v, "World.save_world(version)")?,
            None => self.version,
        };
        let level_name = level_name.unwrap_or_else(|| {
            folder
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("cantera")
                .to_string()
        });
        let opts = WorldOptions {
            y_offset,
            biome: biome.to_string(),
            backup,
            level_name,
        };
        let report = CollectReport::default();
        let summary = py
            .detach(|| self.inner.save_world(&folder, mc, &opts, &report))
            .map_err(|e| from_core(&format!("{CALL}({})", folder.display()), e))?;
        let warnings: Vec<String> = report.warnings().iter().map(|w| w.to_string()).collect();
        for w in &warnings {
            PyErr::warn(
                py,
                &py.get_type::<CanteraWarning>(),
                &std::ffi::CString::new(w.as_str()).unwrap_or_default(),
                1,
            )?;
        }
        Ok(PyWorldSummary {
            folder: summary.folder.display().to_string(),
            regions: summary.regions,
            chunks: summary.chunks,
            blocks: summary.blocks,
            created: summary.created,
            backup: summary.backup.map(|p| p.display().to_string()),
            warnings,
            version: mc.name,
        })
    }

    /// Splits the build into tiles of at most `max_size` blocks and writes
    /// each non-empty tile as a `.litematic` file inside `folder`.
    #[pyo3(signature = (folder, *, name=None, max_size=None, version=None, region=None))]
    fn save_parts(
        &self,
        py: Python<'_>,
        folder: PathBuf,
        name: Option<String>,
        max_size: Option<&Bound<'_, PyAny>>,
        version: Option<&str>,
        region: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<PyPartsSummary> {
        const CALL: &str = "World.save_parts";
        let mc = match version {
            Some(v) => version_named(v, "World.save_parts(version)")?,
            None => self.version,
        };
        let max_size = match max_size.filter(|m| !m.is_none()) {
            None => UVec3::new(256, 384, 256),
            Some(obj) => {
                if let Ok(side) = obj.extract::<i64>() {
                    if side <= 0 || side > u32::MAX as i64 {
                        return Err(PyValueError::new_err(format!(
                            "{CALL}(max_size): must be positive, got {side}"
                        )));
                    }
                    UVec3::new(side as u32, 384, side as u32)
                } else {
                    let v =
                        ivec3(obj, "max_size").map_err(|e| with_call(py, CALL, "max_size", e))?;
                    if v.x <= 0 || v.y <= 0 || v.z <= 0 {
                        return Err(PyValueError::new_err(format!(
                            "{CALL}(max_size): every axis must be positive, got ({}, {}, {})",
                            v.x, v.y, v.z
                        )));
                    }
                    UVec3::new(v.x as u32, v.y as u32, v.z as u32)
                }
            }
        };
        let region = match region.filter(|r| !r.is_none()) {
            Some(r) => Some(to_box(r, "region").map_err(|e| with_call(py, CALL, "region", e))?),
            None => None,
        };
        let name = name.unwrap_or_else(|| {
            folder
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("cantera")
                .to_string()
        });
        let report = CollectReport::default();
        let summary = py
            .detach(|| {
                self.inner
                    .save_parts(&folder, &name, mc, max_size, region, &report)
            })
            .map_err(|e| from_core(&format!("{CALL}({})", folder.display()), e))?;
        let parts: Vec<PyPartInfo> = summary
            .parts
            .iter()
            .map(|p| PyPartInfo {
                path: p.path.display().to_string(),
                region: PyBox(p.region),
                blocks: p.blocks,
            })
            .collect();
        let files: Vec<String> = parts.iter().map(|p| p.path.clone()).collect();
        Ok(PyPartsSummary {
            folder: summary.dir.display().to_string(),
            parts,
            files,
            blocks: summary.total_blocks,
            version: mc.name,
        })
    }

    /// Splits the build into vanilla structure files (`.nbt`, for structure
    /// blocks and datapacks) of at most `tile` blocks per side (48 at most)
    /// inside `folder`; empty tiles are skipped. Files are named
    /// `<name>_<x>_<y>_<z>.nbt`.
    #[pyo3(signature = (folder, *, name=None, tile=48, version=None, region=None))]
    fn save_nbt_parts(
        &self,
        py: Python<'_>,
        folder: PathBuf,
        name: Option<String>,
        tile: u32,
        version: Option<&str>,
        region: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<PyPartsSummary> {
        const CALL: &str = "World.save_nbt_parts";
        let mc = match version {
            Some(v) => version_named(v, "World.save_nbt_parts(version)")?,
            None => self.version,
        };
        let region = match region.filter(|r| !r.is_none()) {
            Some(r) => Some(to_box(r, "region").map_err(|e| with_call(py, CALL, "region", e))?),
            None => None,
        };
        let name = name.unwrap_or_else(|| {
            folder
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("cantera")
                .to_string()
        });
        let report = CollectReport::default();
        let summary = py
            .detach(|| {
                self.inner
                    .save_nbt_parts(&folder, &name, mc, tile, region, &report)
            })
            .map_err(|e| from_core(&format!("{CALL}({})", folder.display()), e))?;
        let parts: Vec<PyPartInfo> = summary
            .parts
            .iter()
            .map(|p| PyPartInfo {
                path: p.path.display().to_string(),
                region: PyBox(p.region),
                blocks: p.blocks,
            })
            .collect();
        let files: Vec<String> = parts.iter().map(|p| p.path.clone()).collect();
        Ok(PyPartsSummary {
            folder: summary.dir.display().to_string(),
            parts,
            files,
            blocks: summary.total_blocks,
            version: mc.name,
        })
    }

    fn __repr__(&self, py: Python<'_>) -> String {
        match py.detach(|| (self.inner.bounds(), self.inner.total_blocks())) {
            (Some(b), n) => format!(
                "World(version='{}', blocks={n}, bounds=Box(({}, {}, {}), ({}, {}, {})))",
                self.version.name, b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z
            ),
            (None, _) => format!("World(version='{}', empty)", self.version.name),
        }
    }
}

/// What `World.stats()` reports.
#[pyclass(frozen, name = "Stats", module = "cantera", get_all)]
pub struct PyStats {
    /// Box around every block, or `None` when the world is empty.
    bounds: Option<PyBox>,
    /// Non-air blocks.
    blocks: u64,
    /// Different block states in use.
    kinds: usize,
    /// 16³ sections that exist in memory.
    sections: usize,
    /// Heap memory used, in bytes (an estimate).
    memory_bytes: usize,
}

#[pymethods]
impl PyStats {
    fn __repr__(&self) -> String {
        format!(
            "Stats(blocks={}, kinds={}, sections={}, memory_bytes={}, bounds={})",
            self.blocks,
            self.kinds,
            self.sections,
            self.memory_bytes,
            self.bounds
                .as_ref()
                .map_or("None".to_string(), |b| b.repr())
        )
    }
}

/// What `World.save()` wrote.
#[pyclass(frozen, name = "SaveSummary", module = "cantera", get_all)]
pub struct PySaveSummary {
    /// The file written.
    path: String,
    /// The region saved.
    region: PyBox,
    /// Non-air blocks in the file.
    blocks: u64,
    /// `[(block name, count), ...]`, most used first.
    counts: Vec<(String, u64)>,
    /// Problems that did not stop the save (also issued as `CanteraWarning`).
    warnings: Vec<String>,
    /// Minecraft version the file was written for.
    version: &'static str,
}

#[pymethods]
impl PySaveSummary {
    fn __repr__(&self) -> String {
        format!(
            "SaveSummary(path={:?}, blocks={}, region={}, version='{}', warnings={})",
            self.path,
            self.blocks,
            self.region.repr(),
            self.version,
            self.warnings.len()
        )
    }
}

/// What `World.save_world()` wrote.
#[pyclass(frozen, name = "WorldSummary", module = "cantera", get_all)]
pub struct PyWorldSummary {
    /// Target world folder.
    folder: String,
    /// Number of `.mca` region files written.
    regions: usize,
    /// Number of chunks written.
    chunks: usize,
    /// Non-air blocks written inside Minecraft's build height (-64..=319).
    blocks: u64,
    /// `True` when `level.dat` was created (new world).
    created: bool,
    /// Folder containing backups of modified `.mca` files, if any.
    backup: Option<String>,
    /// Problems that did not stop the save (also issued as `CanteraWarning`).
    warnings: Vec<String>,
    /// Minecraft version the world was written for.
    version: &'static str,
}

#[pymethods]
impl PyWorldSummary {
    fn __repr__(&self) -> String {
        format!(
            "WorldSummary(folder={:?}, regions={}, chunks={}, blocks={}, created={}, version='{}')",
            self.folder, self.regions, self.chunks, self.blocks, self.created, self.version
        )
    }
}

/// One `.litematic` tile written by `World.save_parts()`.
#[pyclass(frozen, name = "PartInfo", module = "cantera", get_all)]
#[derive(Clone)]
pub struct PyPartInfo {
    /// File path of this part.
    path: String,
    /// World coordinates covered by this part.
    region: PyBox,
    /// Non-air blocks in this part.
    blocks: u64,
}

#[pymethods]
impl PyPartInfo {
    fn __repr__(&self) -> String {
        format!(
            "PartInfo(path={:?}, region={}, blocks={})",
            self.path,
            self.region.repr(),
            self.blocks
        )
    }
}

/// What `World.save_parts()` wrote.
#[pyclass(frozen, name = "PartsSummary", module = "cantera", get_all)]
pub struct PyPartsSummary {
    /// Output folder.
    folder: String,
    /// Metadata for each non-empty `.litematic` part written.
    parts: Vec<PyPartInfo>,
    /// File paths of all parts written.
    files: Vec<String>,
    /// Total non-air blocks across all parts.
    blocks: u64,
    /// Minecraft version the files were written for.
    version: &'static str,
}

#[pymethods]
impl PyPartsSummary {
    fn __repr__(&self) -> String {
        format!(
            "PartsSummary(folder={:?}, parts={}, blocks={}, version='{}')",
            self.folder,
            self.parts.len(),
            self.blocks,
            self.version
        )
    }
}

/// The markers for `render(highlight_issues=...)`; see `World.render`.
fn highlight_markers(
    world: &PyWorld,
    py: Python<'_>,
    value: Option<&Bound<'_, PyAny>>,
    region: Option<&Bound<'_, PyAny>>,
) -> PyResult<Vec<cantera_render::IssueMarker>> {
    const CALL: &str = "World.render";
    let Some(value) = value.filter(|v| !v.is_none()) else {
        return Ok(Vec::new());
    };
    if let Ok(on) = value.extract::<bool>() {
        if !on {
            return Ok(Vec::new());
        }
        let area = match region.filter(|r| !r.is_none()) {
            Some(r) => Some(to_box(r, "region").map_err(|e| with_call(py, CALL, "region", e))?),
            None => world.inner.bounds(),
        };
        let Some(area) = area else {
            return Ok(Vec::new());
        };
        let opts = CheckOptions {
            floating: true,
            ground: None,
            gameplay: false,
            limit: 500,
            data_version: world.version.data_version,
        };
        let report = PyCheckReport::from(py.detach(|| world.inner.check(area, &opts)));
        return Ok(report.markers());
    }
    if let Ok(report) = value.extract::<PyRef<'_, PyCheckReport>>() {
        return Ok(report.markers());
    }
    let bad = || {
        PyTypeError::new_err(format!(
            "{CALL}(highlight_issues): expected a bool, CheckReport or iterable of Issue, got {}",
            describe(value)
        ))
    };
    let mut markers = Vec::new();
    for item in value.try_iter().map_err(|_| bad())? {
        let item = item.map_err(|_| bad())?;
        let issue = item.extract::<PyRef<'_, PyIssue>>().map_err(|_| bad())?;
        markers.extend(issue.marker());
    }
    Ok(markers)
}

/// A bare `save()` under `cantera run --materials FILE` also writes the
/// materials list of what it saved.
fn with_materials(implicit: bool, summary: PySaveSummary) -> PyResult<PySaveSummary> {
    if implicit {
        if let Some(path) = std::env::var_os(ENV_MATERIALS).filter(|v| !v.is_empty()) {
            cantera_core::materials::write_file(&summary.counts, std::path::Path::new(&path))
                .map_err(|e| from_core("World.save(materials)", e))?;
        }
    }
    Ok(summary)
}
