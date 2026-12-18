//! Staged conversion with a cache, so a GUI can redo only what a changed
//! setting affects: sampling depends on [`ModelParams`], matching on
//! [`GridParams`].

use crate::blocks::{build_palette, BlockTable, Palette, PaletteSource};
use crate::error::{CanteraError, Result};
use crate::grid::{self, BlockGrid, FillMode, GridOptions};
use crate::load;
use crate::mesh::Mesh;
use crate::report::{CollectReport, Report, Stage, Warning};
use crate::sample::{sample_with_faces, FaceMap, SurfaceMap};
use crate::transform::{self, SizeSpec, Up};
use crate::version::{self, McVersion};
use crate::WORLD_HEIGHT;
use glam::{UVec3, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Settings that change the geometry (sampling key).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelParams {
    pub size: SizeSpec,
    /// `None` picks the format's usual axis (STL is Z-up).
    pub up: Option<Up>,
}

impl Default for ModelParams {
    fn default() -> Self {
        ModelParams {
            size: SizeSpec::Size(64),
            up: None,
        }
    }
}

/// Settings that only change which block goes in each cell (matching key).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridParams {
    pub fill: FillMode,
    pub interior: Option<String>,
    pub palette: PaletteSource,
    /// Full block ids removed from the palette.
    pub exclude: BTreeSet<String>,
    /// Force a single block for the whole model.
    pub block: Option<String>,
    /// `None` targets the newest known version.
    pub mc_version: Option<String>,
    /// Alternative color table; `None` uses the bundled one.
    pub colors: Option<PathBuf>,
    /// Apply 3D ordered dithering in OKLab space when matching colors.
    #[serde(default)]
    pub dither: bool,
    /// Slabs and stairs from the model's slopes.
    #[serde(default)]
    pub slopes: bool,
    /// Stained glass for translucent parts of the model.
    #[serde(default)]
    pub glass: bool,
}

impl Default for GridParams {
    fn default() -> Self {
        GridParams {
            fill: FillMode::Hollow,
            interior: None,
            palette: PaletteSource::Preset("all".into()),
            exclude: BTreeSet::new(),
            block: None,
            mc_version: None,
            colors: None,
            dither: false,
            slopes: false,
            glass: false,
        }
    }
}

/// [`GridParams`] checked and loaded: version, table and palette.
pub struct Resolved {
    pub mc: &'static McVersion,
    pub table: BlockTable,
    pub palette: Palette,
    pub fill: FillMode,
    pub force: Option<String>,
    pub interior: Option<String>,
    pub dither: bool,
    pub slopes: bool,
    pub glass: bool,
    pub partial_allowed: Box<dyn Fn(&str) -> bool + Send + Sync>,
}

impl Resolved {
    /// Whether matching reads per-face colors, so sampling must keep them
    /// ([`Pipeline::sample_with`]).
    pub fn needs_faces(&self) -> bool {
        self.force.is_none() && !self.dither && self.palette.has_face_colors()
    }
}

impl GridParams {
    pub fn resolve(&self, report: &dyn Report) -> Result<Resolved> {
        let mc = match &self.mc_version {
            Some(name) => version::find(name)?,
            None => version::latest(),
        };
        let table = match &self.colors {
            Some(path) => BlockTable::load(path)?,
            None => {
                let catalog = crate::catalog::active();
                if catalog.jars().is_empty() {
                    BlockTable::bundled()?
                } else {
                    crate::colorgen::table_from_catalog(&catalog)
                }
            }
        };
        let palette = match self.block {
            Some(_) => Palette { blocks: Vec::new() },
            None => {
                let mut p = build_palette(&table, &self.palette, mc, report)?;
                p.blocks.retain(|b| !self.exclude.contains(&b.id));
                if p.blocks.is_empty() {
                    return Err(CanteraError::EmptyPalette);
                }
                p
            }
        };
        Ok(Resolved {
            mc,
            table,
            palette,
            fill: self.fill,
            force: self.block.clone(),
            interior: self.interior.clone(),
            dither: self.dither,
            slopes: self.slopes,
            glass: self.glass,
            partial_allowed: if self.slopes {
                crate::blocks::palette_filter(&self.palette, &self.exclude)?
            } else {
                Box::new(|_| true)
            },
        })
    }
}

/// A normalized, sampled model.
pub struct Sampled {
    pub dims: UVec3,
    pub surface: SurfaceMap,
    /// Cells reached only by translucent samples.
    pub glass: SurfaceMap,
    /// Per-face colors of the surface; empty unless sampled with `faces`.
    pub faces: FaceMap,
    /// The model's triangles in grid coordinates (`0..dims` on each axis),
    /// to draw it over the blocks.
    pub triangles: Arc<Vec<[Vec3; 3]>>,
    /// Original model in the same coordinates, including its materials.
    pub mesh: Arc<Mesh>,
    /// Warnings found while sampling; kept so a cache hit can show them again.
    pub warnings: Vec<Warning>,
}

/// Fill + match: turns a sampled surface into blocks.
pub fn match_grid(s: &Sampled, r: &Resolved, report: &dyn Report) -> Result<BlockGrid> {
    grid::build_grid(
        s.dims,
        &s.surface,
        &r.palette,
        &r.table,
        &GridOptions {
            fill: r.fill,
            force_block: r.force.as_deref(),
            interior: r.interior.as_deref(),
            dither: r.dither,
            slopes: r.slopes,
            glass: r.glass.then_some(&s.glass),
            faces: Some(&s.faces),
            glass_table: Some(&r.table),
            measured_glass: !crate::catalog::active().jars().is_empty(),
            data_version: r.mc.data_version,
            partial_allowed: Some(&*r.partial_allowed),
        },
        report,
    )
}

/// A loaded model plus the last sampling result.
pub struct Pipeline {
    path: PathBuf,
    mesh: Mesh,
    load_warnings: Vec<Warning>,
    /// The last sampling, its key and whether it kept per-face colors.
    cache: Option<(ModelParams, bool, Arc<Sampled>)>,
}

/// Forwards to another report while keeping a copy of the warnings.
struct Tee<'a> {
    inner: &'a dyn Report,
    seen: CollectReport,
}

impl Report for Tee<'_> {
    fn progress(&self, stage: Stage, done: u64, total: u64) {
        self.inner.progress(stage, done, total);
    }
    fn warn(&self, w: Warning) {
        self.seen.warn(w.clone());
        self.inner.warn(w);
    }
    fn is_cancelled(&self) -> bool {
        self.inner.is_cancelled()
    }
}

impl Pipeline {
    pub fn open(path: &Path, report: &dyn Report) -> Result<Self> {
        let tee = Tee {
            inner: report,
            seen: CollectReport::default(),
        };
        report.progress(Stage::Load, 0, 1);
        let mesh = load::load(path, &tee)?;
        report.progress(Stage::Load, 1, 1);
        Ok(Pipeline {
            path: path.to_path_buf(),
            mesh,
            load_warnings: tee.seen.warnings(),
            cache: None,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load_warnings(&self) -> &[Warning] {
        &self.load_warnings
    }

    /// Normalize + sample, reusing the previous result for equal `p`.
    pub fn sample(&mut self, p: &ModelParams, report: &dyn Report) -> Result<Arc<Sampled>> {
        self.sample_with(p, false, report)
    }

    /// [`Pipeline::sample`] that also keeps per-face colors when `faces`
    /// (see [`Resolved::needs_faces`]); a cached result with them serves
    /// either way.
    pub fn sample_with(
        &mut self,
        p: &ModelParams,
        faces: bool,
        report: &dyn Report,
    ) -> Result<Arc<Sampled>> {
        if let Some((key, has_faces, sampled)) = &self.cache {
            if key == p && (*has_faces || !faces) {
                return Ok(sampled.clone());
            }
        }
        let mut mesh = self.mesh.clone();
        let up = p.up.unwrap_or_else(|| transform::default_up(&self.path));
        let dims = transform::normalize(&mut mesh, up, p.size)?;
        grid::check_size(dims)?;
        let mut warnings = Vec::new();
        if dims.y > WORLD_HEIGHT {
            let w = Warning::ExceedsWorldHeight { height: dims.y };
            report.warn(w.clone());
            warnings.push(w);
        }
        report.progress(Stage::Sample, 0, 1);
        let crate::sample::Sampling {
            surface,
            glass,
            faces: face_map,
        } = sample_with_faces(&mesh, dims, faces, report)?;
        report.progress(Stage::Sample, 1, 1);
        let triangles = mesh
            .triangles
            .iter()
            .filter_map(|&t| {
                Some([
                    *mesh.positions.get(t[0] as usize)?,
                    *mesh.positions.get(t[1] as usize)?,
                    *mesh.positions.get(t[2] as usize)?,
                ])
            })
            .collect();
        let sampled = Arc::new(Sampled {
            dims,
            surface,
            glass,
            faces: face_map,
            triangles: Arc::new(triangles),
            mesh: Arc::new(mesh),
            warnings,
        });
        self.cache = Some((p.clone(), faces, sampled.clone()));
        Ok(sampled)
    }

    /// Resolve + sample + fill + match.
    pub fn grid(
        &mut self,
        p: &ModelParams,
        g: &GridParams,
        report: &dyn Report,
    ) -> Result<BlockGrid> {
        let r = g.resolve(report)?;
        let s = self.sample_with(p, r.needs_faces(), report)?;
        match_grid(&s, &r, report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::test_support::{sample_grid, ungzip};
    use crate::export::write_file;
    use crate::report::{NoReport, Stage};
    use std::sync::Mutex;

    use crate::test_common as common;

    const WOOL: [&str; 16] = [
        "white",
        "orange",
        "magenta",
        "light_blue",
        "yellow",
        "lime",
        "pink",
        "gray",
        "light_gray",
        "cyan",
        "purple",
        "blue",
        "brown",
        "green",
        "red",
        "black",
    ];

    /// Color table with the 16 wool blocks (colors don't matter here).
    fn write_wool_table(dir: &Path) -> PathBuf {
        let blocks: Vec<_> = WOOL
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let v = (i * 16) as u8;
                serde_json::json!({ "id": format!("minecraft:{name}_wool"), "rgb": [v, v, v], "added": "1.20" })
            })
            .collect();
        let json = serde_json::json!({ "format": 1, "generated_from": ["1.20"], "blocks": blocks });
        let path = dir.join("table.json");
        std::fs::write(&path, json.to_string()).unwrap();
        path
    }

    fn wool_params(dir: &Path) -> GridParams {
        GridParams {
            palette: PaletteSource::Preset("wool".into()),
            colors: Some(write_wool_table(dir)),
            ..GridParams::default()
        }
    }

    #[derive(Default)]
    struct StageLog(Mutex<Vec<Stage>>);

    impl Report for StageLog {
        fn progress(&self, stage: Stage, _done: u64, _total: u64) {
            self.0.lock().unwrap().push(stage);
        }
        fn warn(&self, _w: Warning) {}
    }

    #[test]
    fn same_model_params_reuse_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let cube = common::write_cube_obj(dir.path(), false);
        let mut p = Pipeline::open(&cube, &NoReport).unwrap();
        let a = p.sample(&ModelParams::default(), &NoReport).unwrap();
        let b = p.sample(&ModelParams::default(), &NoReport).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        let small = ModelParams {
            size: SizeSpec::Size(8),
            up: None,
        };
        let c = p.sample(&small, &NoReport).unwrap();
        assert!(!Arc::ptr_eq(&a, &c));
        assert_eq!(c.dims, UVec3::splat(8));
    }

    #[test]
    fn sampled_keeps_the_triangles_in_grid_coordinates() {
        let dir = tempfile::tempdir().unwrap();
        let cube = common::write_cube_obj(dir.path(), false);
        let mut p = Pipeline::open(&cube, &NoReport).unwrap();
        let model = ModelParams {
            size: SizeSpec::Size(10),
            up: None,
        };
        let s = p.sample(&model, &NoReport).unwrap();
        assert_eq!(s.dims, UVec3::splat(10));
        assert_eq!(s.triangles.len(), 12);
        let max = Vec3::splat(10.0 + 1e-3);
        for t in s.triangles.iter().flatten() {
            assert!(
                t.cmpge(Vec3::splat(-1e-3)).all() && t.cmple(max).all(),
                "{t}"
            );
        }
    }

    #[test]
    fn changing_grid_params_does_not_resample() {
        let dir = tempfile::tempdir().unwrap();
        let cube = common::write_cube_obj(dir.path(), false);
        let mut p = Pipeline::open(&cube, &NoReport).unwrap();
        let mut g = wool_params(dir.path());
        p.grid(&ModelParams::default(), &g, &NoReport).unwrap();

        let log = StageLog::default();
        g.fill = FillMode::Solid;
        let grid = p.grid(&ModelParams::default(), &g, &log).unwrap();
        assert_eq!(grid.total_blocks(), 64 * 64 * 64);
        assert!(!log.0.lock().unwrap().contains(&Stage::Sample));
    }

    #[test]
    fn face_colors_sampled_only_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let cube = common::write_cube_obj(dir.path(), false);
        let mut p = Pipeline::open(&cube, &NoReport).unwrap();
        let model = ModelParams {
            size: SizeSpec::Size(8),
            up: None,
        };
        let plain = p.sample(&model, &NoReport).unwrap();
        assert!(plain.faces.is_empty());

        let log = StageLog::default();
        let with = p.sample_with(&model, true, &log).unwrap();
        assert!(log.0.lock().unwrap().contains(&Stage::Sample));
        assert_eq!(with.surface, plain.surface);
        assert_eq!(with.faces.len(), with.surface.len());

        let log = StageLog::default();
        let again = p.sample(&model, &log).unwrap();
        assert!(Arc::ptr_eq(&again, &with));
        assert!(!log.0.lock().unwrap().contains(&Stage::Sample));
    }

    #[test]
    fn needs_faces_follows_palette_and_options() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = wool_params(dir.path()).resolve(&NoReport).unwrap();
        assert!(!r.needs_faces());
        r.palette.blocks[0].faces = Some([[0; 3], [255; 3], [0; 3], [0; 3], [0; 3], [0; 3]]);
        assert!(r.needs_faces());
        r.dither = true;
        assert!(!r.needs_faces());
        r.dither = false;
        r.force = Some("minecraft:stone".into());
        assert!(!r.needs_faces());
    }

    #[test]
    fn cache_hit_keeps_sample_warnings() {
        let dir = tempfile::tempdir().unwrap();
        let stl = dir.path().join("tall.stl");
        std::fs::write(
            &stl,
            "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 4 0\nendloop\nendfacet\nendsolid t\n",
        )
        .unwrap();
        let mut p = Pipeline::open(&stl, &NoReport).unwrap();
        let tall = ModelParams {
            size: SizeSpec::Height(400),
            up: Some(Up::Y),
        };
        let report = CollectReport::default();
        let a = p.sample(&tall, &report).unwrap();
        let expected = Warning::ExceedsWorldHeight { height: 400 };
        assert!(a.warnings.contains(&expected));
        assert!(report.warnings().contains(&expected));
        let b = p.sample(&tall, &NoReport).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert!(b.warnings.contains(&expected));
    }

    #[test]
    fn exclude_removes_blocks_from_the_palette() {
        let dir = tempfile::tempdir().unwrap();
        let mut g = wool_params(dir.path());
        g.exclude.insert("minecraft:red_wool".into());
        let r = g.resolve(&NoReport).unwrap();
        assert_eq!(r.palette.blocks.len(), 15);
        assert!(r
            .palette
            .blocks
            .iter()
            .all(|b| b.id != "minecraft:red_wool"));
    }

    #[test]
    fn excluding_everything_is_empty_palette() {
        let dir = tempfile::tempdir().unwrap();
        let mut g = wool_params(dir.path());
        g.exclude = WOOL.iter().map(|n| format!("minecraft:{n}_wool")).collect();
        assert!(matches!(
            g.resolve(&NoReport),
            Err(CanteraError::EmptyPalette)
        ));
    }

    #[test]
    fn write_file_picks_format_from_extension() {
        let dir = tempfile::tempdir().unwrap();
        let grid = sample_grid();
        let mc = version::latest();
        let schem = dir.path().join("a.schem");
        write_file(&grid, mc, &schem).unwrap();
        let nbt: fastnbt::Value =
            fastnbt::from_bytes(&ungzip(&std::fs::read(&schem).unwrap())).unwrap();
        match nbt {
            fastnbt::Value::Compound(root) => assert_eq!(root["Width"], fastnbt::Value::Short(2)),
            other => panic!("unexpected {other:?}"),
        }
        let lite = dir.path().join("a.litematic");
        write_file(&grid, mc, &lite).unwrap();
        assert!(lite.metadata().unwrap().len() > 0);
        let bad = dir.path().join("a.nbt");
        assert!(matches!(
            write_file(&grid, mc, &bad),
            Err(CanteraError::UnsupportedFormat(e)) if e == "nbt"
        ));
        assert!(!bad.exists());
    }

    #[test]
    fn grid_params_roundtrip_json() {
        let mut g = GridParams {
            interior: Some("minecraft:stone".into()),
            palette: PaletteSource::File("p.txt".into()),
            ..GridParams::default()
        };
        g.exclude.insert("minecraft:dirt".into());
        let back: GridParams = serde_json::from_str(&serde_json::to_string(&g).unwrap()).unwrap();
        assert_eq!(back, g);
        let m = ModelParams {
            size: SizeSpec::Scale(2.5),
            up: Some(Up::Z),
        };
        let back: ModelParams = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back, m);
    }
}
