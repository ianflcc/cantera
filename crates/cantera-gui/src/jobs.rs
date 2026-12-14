//! Background work for the GUI. Conversions, textures and color tables each
//! run on their own thread (a lane), so the window never blocks. Every submitted
//! job gets a generation number; only events of the newest generation of
//! each lane are delivered, and older jobs are told to stop through
//! `Report::is_cancelled`.

use crate::project_file::{self, ProjectFile};
use cantera_core::colorgen::build_table;
use cantera_core::import;
use cantera_core::version::{self, McVersion};
use cantera_core::{
    match_grid, BlockFaces, BlockGrid, BlockTable, CanteraError, GridParams, ModelParams, Pipeline,
    Report, Stage, TextureLibrary, Warning,
};
use cantera_world::{Template, UVec3, World, WorldOptions};
use glam::Vec3;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub enum Job {
    Convert {
        path: PathBuf,
        model: ModelParams,
        grid: GridParams,
    },
    /// Opens a `.schem` or `.litematic` as the grid to edit.
    OpenSchematic {
        path: PathBuf,
        /// Carried along so the shown grid keeps the same geometry key.
        model: ModelParams,
        /// The version the user picked, if any.
        chosen: Option<String>,
        /// The version of the game, used when the file does not say.
        game: Option<String>,
    },
    Textures {
        jars: Vec<PathBuf>,
        packs: Vec<PathBuf>,
        ids: Vec<String>,
    },
    BuildColors {
        jars: Vec<PathBuf>,
        packs: Vec<PathBuf>,
        output: PathBuf,
    },
    /// Writes a snapshot of the edited world; `revision` says which state.
    Export {
        world: World,
        mc: &'static McVersion,
        path: PathBuf,
        revision: u64,
    },
    /// Writes a snapshot of the edited world directly into a Minecraft Java
    /// 1.18+ world folder (`region/r.<x>.<z>.mca` + `level.dat`).
    ExportWorld {
        world: World,
        mc: &'static McVersion,
        folder: PathBuf,
        opts: WorldOptions,
        revision: u64,
    },
    /// Splits a snapshot of the edited world into `.litematic` tiles inside `dir`.
    ExportParts {
        world: World,
        mc: &'static McVersion,
        dir: PathBuf,
        name: String,
        max_size: UVec3,
        revision: u64,
    },
    /// Splits a snapshot of the edited world into vanilla structure `.nbt`
    /// tiles (at most 48 per side) inside `dir`.
    ExportNbtParts {
        world: World,
        mc: &'static McVersion,
        dir: PathBuf,
        name: String,
        revision: u64,
    },
    /// Writes the shopping list (stacks and shulker boxes) of a snapshot to a
    /// `.csv`, `.md` or `.txt` file.
    ExportMaterials {
        world: World,
        path: PathBuf,
        revision: u64,
    },
    /// Writes a selection cut out of the edited world as a reusable
    /// `.litematic` or `.schem` (the format comes from the extension).
    SaveTemplate {
        template: Template,
        mc: &'static McVersion,
        path: PathBuf,
    },
    /// Writes a `.cantera` project.
    SaveProject {
        file: Box<ProjectFile>,
        path: PathBuf,
        revision: u64,
    },
}

impl Job {
    fn lane(&self) -> usize {
        match self {
            Job::Convert { .. } | Job::OpenSchematic { .. } => 0,
            Job::Textures { .. } => 1,
            Job::BuildColors { .. } => 2,
            Job::Export { .. }
            | Job::ExportWorld { .. }
            | Job::ExportParts { .. }
            | Job::ExportNbtParts { .. }
            | Job::ExportMaterials { .. }
            | Job::SaveTemplate { .. } => 3,
            Job::SaveProject { .. } => 4,
        }
    }
}

pub struct Converted {
    pub path: PathBuf,
    pub model: ModelParams,
    pub grid: GridParams,
    pub base: Arc<BlockGrid>,
    pub mc: &'static McVersion,
    pub table: Arc<BlockTable>,
    /// Blocks the conversion was allowed to use (palette, forced, interior).
    pub palette_ids: Vec<String>,
    /// Load + sample + grid warnings, without duplicates, in order.
    pub warnings: Vec<Warning>,
    /// The model's triangles in grid coordinates; `None` for a schematic.
    pub original: Option<Arc<Vec<[Vec3; 3]>>>,
}

pub enum Output {
    Converted(Box<Converted>),
    Textures(Vec<(String, Option<BlockFaces>)>),
    ColorsBuilt(PathBuf),
    Exported {
        path: PathBuf,
        revision: u64,
    },
    Saved {
        path: PathBuf,
        revision: u64,
    },
    /// A selection was saved as a template; the project is untouched.
    TemplateSaved(PathBuf),
}

pub enum Event {
    Progress {
        gen: u64,
        stage: Stage,
        done: u64,
        total: u64,
    },
    Done {
        gen: u64,
        result: Result<Output, CanteraError>,
    },
}

impl Event {
    fn gen(&self) -> u64 {
        match self {
            Event::Progress { gen, .. } | Event::Done { gen, .. } => *gen,
        }
    }
}

const LANES: usize = 5;

type Repaint = Arc<dyn Fn() + Send + Sync>;

struct JobReport {
    gen: u64,
    latest: Arc<AtomicU64>,
    events: Sender<Event>,
    repaint: Repaint,
    warnings: Mutex<Vec<Warning>>,
}

impl Report for JobReport {
    fn progress(&self, stage: Stage, done: u64, total: u64) {
        let _ = self.events.send(Event::Progress {
            gen: self.gen,
            stage,
            done,
            total,
        });
        (self.repaint)();
    }
    fn warn(&self, w: Warning) {
        self.warnings.lock().unwrap().push(w);
    }
    fn is_cancelled(&self) -> bool {
        self.latest.load(Ordering::Relaxed) != self.gen
    }
}

/// What a lane's thread keeps between jobs.
#[derive(Default)]
struct LaneState {
    pipeline: Option<Pipeline>,
    library: Option<(Vec<PathBuf>, Vec<PathBuf>, TextureLibrary)>,
}

fn dedup(all: impl IntoIterator<Item = Warning>) -> Vec<Warning> {
    let mut out: Vec<Warning> = Vec::new();
    for w in all {
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

fn run(state: &mut LaneState, job: Job, report: &JobReport) -> Result<Output, CanteraError> {
    match job {
        Job::Convert { path, model, grid } => {
            if state.pipeline.as_ref().map(|p| p.path()) != Some(path.as_path()) {
                state.pipeline = None;
                state.pipeline = Some(Pipeline::open(&path, report)?);
            }
            let pipeline = state.pipeline.as_mut().expect("opened above");
            let resolved = grid.resolve(report)?;
            let sampled = pipeline.sample(&model, report)?;
            let base = match_grid(&sampled, &resolved, report)?;
            let collected = std::mem::take(&mut *report.warnings.lock().unwrap());
            let warnings = dedup(
                pipeline
                    .load_warnings()
                    .iter()
                    .chain(&sampled.warnings)
                    .cloned()
                    .chain(collected),
            );
            let mut palette_ids: Vec<String> = resolved
                .palette
                .blocks
                .iter()
                .map(|b| b.id.clone())
                .collect();
            palette_ids.extend(resolved.force.iter().chain(&resolved.interior).map(|id| {
                if id.contains(':') {
                    id.clone()
                } else {
                    format!("minecraft:{id}")
                }
            }));
            Ok(Output::Converted(Box::new(Converted {
                palette_ids,
                path,
                model,
                grid,
                base: Arc::new(base),
                mc: resolved.mc,
                table: Arc::new(resolved.table),
                warnings,
                original: Some(sampled.triangles.clone()),
            })))
        }
        Job::OpenSchematic {
            path,
            model,
            chosen,
            game,
        } => {
            let imported = import::read_file(&path)?;
            let mc = match (chosen, imported.data_version, game) {
                (Some(name), _, _) => version::find(&name)?,
                (None, Some(dv), _) => {
                    version::for_data_version(i64::from(dv)).unwrap_or_else(version::latest)
                }
                (None, None, Some(name)) => version::find(&name)?,
                (None, None, None) => version::latest(),
            };
            let table = BlockTable::bundled()?;
            let palette_ids = imported.grid.palette.clone();
            let warnings = match imported.block_entities {
                0 => Vec::new(),
                count => vec![Warning::BlockEntitiesDropped { count }],
            };
            Ok(Output::Converted(Box::new(Converted {
                path,
                model,
                grid: GridParams::default(),
                base: Arc::new(imported.grid),
                mc,
                table: Arc::new(table),
                palette_ids,
                warnings,
                original: None,
            })))
        }
        Job::Textures { jars, packs, ids } => {
            let same = matches!(&state.library, Some((j, p, _)) if *j == jars && *p == packs);
            if !same {
                state.library = None;
                let lib = TextureLibrary::open(&jars, &packs)?;
                state.library = Some((jars, packs, lib));
            }
            let (_, _, lib) = state.library.as_mut().expect("opened above");
            let total = ids.len() as u64;
            let mut out = Vec::with_capacity(ids.len());
            for (i, id) in ids.into_iter().enumerate() {
                if i % 64 == 0 {
                    if report.is_cancelled() {
                        return Err(CanteraError::Cancelled);
                    }
                    report.progress(Stage::Load, i as u64, total);
                }
                let faces = lib.preview_faces(&id);
                out.push((id, faces));
            }
            report.progress(Stage::Load, total, total);
            Ok(Output::Textures(out))
        }
        Job::BuildColors {
            jars,
            packs,
            output,
        } => {
            let table = build_table(&jars, &packs, report)?;
            std::fs::write(&output, table.to_json()?)?;
            Ok(Output::ColorsBuilt(output))
        }
        Job::Export {
            world,
            mc,
            path,
            revision,
        } => {
            report.progress(Stage::Export, 0, 1);
            if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("mcstructure"))
            {
                world.save_mcstructure(&path, None, report)?;
            } else {
                world.save(&path, mc, None, report)?;
            }
            report.progress(Stage::Export, 1, 1);
            Ok(Output::Exported { path, revision })
        }
        Job::ExportWorld {
            world,
            mc,
            folder,
            opts,
            revision,
        } => {
            world.save_world(&folder, mc, &opts, report)?;
            Ok(Output::Exported {
                path: folder,
                revision,
            })
        }
        Job::ExportParts {
            world,
            mc,
            dir,
            name,
            max_size,
            revision,
        } => {
            world.save_parts(&dir, &name, mc, max_size, None, report)?;
            Ok(Output::Exported {
                path: dir,
                revision,
            })
        }
        Job::ExportNbtParts {
            world,
            mc,
            dir,
            name,
            revision,
        } => {
            world.save_nbt_parts(&dir, &name, mc, cantera_world::NBT_TILE_MAX, None, report)?;
            Ok(Output::Exported {
                path: dir,
                revision,
            })
        }
        Job::ExportMaterials {
            world,
            path,
            revision,
        } => {
            let counts: Vec<(String, u64)> = world
                .counts()
                .into_iter()
                .map(|(b, n)| (b.name().to_string(), n))
                .collect();
            cantera_core::materials::write_file(&counts, &path)?;
            Ok(Output::Exported { path, revision })
        }
        Job::SaveTemplate { template, mc, path } => {
            report.progress(Stage::Export, 0, 1);
            template
                .cells()
                .save(&path, mc, Some(template.bounds()), report)?;
            report.progress(Stage::Export, 1, 1);
            Ok(Output::TemplateSaved(path))
        }
        Job::SaveProject {
            file,
            path,
            revision,
        } => {
            project_file::write(&file, &path)?;
            Ok(Output::Saved { path, revision })
        }
    }
}

fn spawn_lane(
    jobs: Receiver<(u64, Job)>,
    events: Sender<Event>,
    latest: Arc<AtomicU64>,
    repaint: Repaint,
) {
    std::thread::spawn(move || {
        let mut state = LaneState::default();
        while let Ok(mut next) = jobs.recv() {
            // Only the newest queued job matters.
            while let Ok(newer) = jobs.try_recv() {
                next = newer;
            }
            let (gen, job) = next;
            if latest.load(Ordering::Relaxed) != gen {
                continue;
            }
            let report = JobReport {
                gen,
                latest: latest.clone(),
                events: events.clone(),
                repaint: repaint.clone(),
                warnings: Mutex::new(Vec::new()),
            };
            let result = run(&mut state, job, &report);
            if events.send(Event::Done { gen, result }).is_err() {
                return;
            }
            repaint();
        }
    });
}

pub struct Worker {
    lanes: [Sender<(u64, Job)>; LANES],
    latest: [Arc<AtomicU64>; LANES],
    events: Receiver<Event>,
    next_gen: u64,
}

impl Worker {
    /// Starts the worker threads; `repaint` is called after every event so
    /// the UI wakes up to read it.
    pub fn spawn(repaint: Box<dyn Fn() + Send + Sync>) -> Self {
        let repaint: Repaint = Arc::from(repaint);
        let (event_tx, events) = channel();
        let latest = std::array::from_fn(|_| Arc::new(AtomicU64::new(0)));
        let lanes = std::array::from_fn(|i| {
            let (tx, rx) = channel();
            spawn_lane(rx, event_tx.clone(), latest[i].clone(), repaint.clone());
            tx
        });
        Worker {
            lanes,
            latest,
            events,
            next_gen: 0,
        }
    }

    /// Queues `job`, superseding (and cancelling) the previous job of its
    /// lane. Returns its generation.
    pub fn submit(&mut self, job: Job) -> u64 {
        self.next_gen += 1;
        let gen = self.next_gen;
        let lane = job.lane();
        self.latest[lane].store(gen, Ordering::Relaxed);
        self.lanes[lane]
            .send((gen, job))
            .expect("worker thread is alive");
        gen
    }

    fn fresh(&self, e: &Event) -> bool {
        let gen = e.gen();
        self.latest.iter().any(|l| l.load(Ordering::Relaxed) == gen)
    }

    /// Events of current generations received so far; never blocks.
    pub fn poll(&mut self) -> Vec<Event> {
        let events: Vec<Event> = self.events.try_iter().collect();
        events.into_iter().filter(|e| self.fresh(e)).collect()
    }

    /// Blocks until a current event arrives (tests only).
    #[cfg(test)]
    pub fn wait(&mut self, timeout: Duration) -> Option<Event> {
        let until = Instant::now() + timeout;
        loop {
            let left = until.checked_duration_since(Instant::now())?;
            let e = self.events.recv_timeout(left).ok()?;
            if self.fresh(&e) {
                return Some(e);
            }
        }
    }
}

/// Which block textures have been asked for. A new request supersedes the
/// previous one (same lane), so it carries everything still outstanding.
#[derive(Default)]
pub struct TextureRequests {
    received: HashSet<String>,
    pending: HashSet<String>,
}

impl TextureRequests {
    /// Forgets everything (the jars or packs changed).
    pub fn reset(&mut self) {
        self.received.clear();
        self.pending.clear();
    }

    /// The ids to load when `ids` holds some not yet received or asked
    /// for: those plus every pending one. `None` when nothing is new.
    pub fn wanted<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) -> Option<Vec<String>> {
        let mut new = false;
        for id in ids {
            if !self.received.contains(id) && !self.pending.contains(id) {
                self.pending.insert(id.to_string());
                new = true;
            }
        }
        new.then(|| {
            let mut all: Vec<String> = self.pending.iter().cloned().collect();
            all.sort();
            all
        })
    }

    pub fn received<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        for id in ids {
            self.pending.remove(id);
            self.received.insert(id.to_string());
        }
    }
}

/// Holds a value until it has stopped changing for `delay`.
pub struct Debouncer<T> {
    delay: Duration,
    pending: Option<(Instant, T)>,
}

impl<T> Debouncer<T> {
    pub fn new(delay: Duration) -> Self {
        Debouncer {
            delay,
            pending: None,
        }
    }

    pub fn push(&mut self, now: Instant, value: T) {
        self.pending = Some((now, value));
    }

    pub fn poll(&mut self, now: Instant) -> Option<T> {
        match &self.pending {
            Some((at, _)) if now.duration_since(*at) >= self.delay => {
                self.pending.take().map(|(_, v)| v)
            }
            _ => None,
        }
    }

    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{fake_jar, write_cube_stl, write_wool_table};
    use cantera_core::{PaletteSource, SizeSpec};

    const WAIT: Duration = Duration::from_secs(30);

    fn convert(dir: &std::path::Path, size: u32) -> Job {
        Job::Convert {
            path: write_cube_stl(dir),
            model: ModelParams {
                size: SizeSpec::Size(size),
                up: None,
            },
            grid: GridParams {
                palette: PaletteSource::Preset("wool".into()),
                colors: Some(write_wool_table(dir)),
                ..GridParams::default()
            },
        }
    }

    /// Next `Done` event, skipping progress.
    fn done(w: &mut Worker) -> (u64, Result<Output, CanteraError>) {
        loop {
            match w.wait(WAIT).expect("worker answered") {
                Event::Done { gen, result } => return (gen, result),
                Event::Progress { .. } => {}
            }
        }
    }

    #[test]
    fn convert_job_produces_a_grid() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Worker::spawn(Box::new(|| {}));
        let gen = w.submit(convert(dir.path(), 16));
        let (got, result) = done(&mut w);
        assert_eq!(got, gen);
        match result.unwrap() {
            Output::Converted(c) => {
                assert_eq!(c.base.size, glam::UVec3::splat(16));
                assert_eq!(c.mc.name, cantera_core::version::latest().name);
                assert!(c.table.get("minecraft:red_wool").is_some());
                assert_eq!(c.palette_ids.len(), 16);
                let tris = c.original.as_ref().expect("a model keeps its triangles");
                assert_eq!(tris.len(), 12, "the cube of the fixture");
                assert!(c.palette_ids.contains(&"minecraft:red_wool".to_string()));
            }
            _ => panic!("expected a conversion"),
        }
    }

    #[test]
    fn stale_generation_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Worker::spawn(Box::new(|| {}));
        let first = w.submit(convert(dir.path(), 200));
        let second = w.submit(convert(dir.path(), 8));
        let (gen, result) = done(&mut w);
        assert_eq!(gen, second);
        match result.unwrap() {
            Output::Converted(c) => assert_eq!(c.base.size, glam::UVec3::splat(8)),
            _ => panic!("expected a conversion"),
        }
        // Whatever the first job sends later must never surface.
        std::thread::sleep(Duration::from_millis(300));
        assert!(w
            .poll()
            .iter()
            .all(|e| !matches!(e, Event::Done { gen, .. } if *gen == first)));
    }

    #[test]
    fn failure_is_reported_not_panicked() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Worker::spawn(Box::new(|| {}));
        let mut job = convert(dir.path(), 8);
        if let Job::Convert { grid, .. } = &mut job {
            grid.block = Some("minecraft:nope".into());
        }
        w.submit(job);
        let (_, result) = done(&mut w);
        assert!(matches!(result, Err(CanteraError::UnknownBlock(_))));
        // The worker survives and takes the next job.
        w.submit(convert(dir.path(), 8));
        assert!(done(&mut w).1.is_ok());
    }

    #[test]
    fn textures_job_returns_faces() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Worker::spawn(Box::new(|| {}));
        w.submit(Job::Textures {
            jars: vec![fake_jar(dir.path())],
            packs: vec![],
            ids: vec!["minecraft:stone".into(), "minecraft:nope".into()],
        });
        match done(&mut w).1.unwrap() {
            Output::Textures(t) => {
                assert_eq!(t.len(), 2);
                assert_eq!(t[0].0, "minecraft:stone");
                assert!(t[0].1.is_some());
                assert!(t[1].1.is_none());
            }
            _ => panic!("expected textures"),
        }
    }

    #[test]
    fn textures_do_not_cancel_a_conversion() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Worker::spawn(Box::new(|| {}));
        let conv = w.submit(convert(dir.path(), 8));
        let tex = w.submit(Job::Textures {
            jars: vec![fake_jar(dir.path())],
            packs: vec![],
            ids: vec!["minecraft:stone".into()],
        });
        let mut seen = vec![done(&mut w).0, done(&mut w).0];
        seen.sort();
        assert_eq!(seen, [conv, tex]);
    }

    #[test]
    fn build_colors_writes_a_table() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Worker::spawn(Box::new(|| {}));
        let output = dir.path().join("colors.json");
        w.submit(Job::BuildColors {
            jars: vec![fake_jar(dir.path())],
            packs: vec![],
            output: output.clone(),
        });
        match done(&mut w).1.unwrap() {
            Output::ColorsBuilt(p) => assert_eq!(p, output),
            _ => panic!("expected a table"),
        }
        let table = cantera_core::BlockTable::load(&output).unwrap();
        assert!(table.get("minecraft:stone").is_some());
    }

    #[test]
    fn export_job_writes_a_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Worker::spawn(Box::new(|| {}));
        w.submit(convert(dir.path(), 8));
        let Output::Converted(c) = done(&mut w).1.unwrap() else {
            panic!("expected a conversion");
        };
        let mut world = World::from_grid(&c.base, cantera_world::IVec3::ZERO);
        world.set(
            cantera_world::IVec3::ZERO,
            cantera_world::BlockId::parse("minecraft:gold_block").unwrap(),
        );
        let path = dir.path().join("out.schem");
        w.submit(Job::Export {
            world,
            mc: c.mc,
            path: path.clone(),
            revision: 7,
        });
        match done(&mut w).1.unwrap() {
            Output::Exported { path: p, revision } => {
                assert_eq!((p, revision), (path.clone(), 7));
            }
            _ => panic!("expected an export"),
        }
        assert!(std::fs::metadata(&path).unwrap().len() > 0);
    }

    #[test]
    fn export_jobs_write_mcstructure_nbt_tiles_and_materials() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Worker::spawn(Box::new(|| {}));
        let mut world = World::new();
        for x in 0..3 {
            world.set(
                cantera_world::IVec3::new(x, 0, 0),
                cantera_world::BlockId::parse("minecraft:stone").unwrap(),
            );
        }
        let mc = cantera_core::version::find("1.21.4").unwrap();
        let bedrock = dir.path().join("a.mcstructure");
        w.submit(Job::Export {
            world: world.clone(),
            mc,
            path: bedrock.clone(),
            revision: 1,
        });
        assert!(matches!(done(&mut w).1.unwrap(), Output::Exported { .. }));
        assert_eq!(std::fs::read(&bedrock).unwrap()[..3], [10, 0, 0]);
        let tiles = dir.path().join("tiles");
        w.submit(Job::ExportNbtParts {
            world: world.clone(),
            mc,
            dir: tiles.clone(),
            name: "t".into(),
            revision: 2,
        });
        assert!(matches!(done(&mut w).1.unwrap(), Output::Exported { .. }));
        assert!(tiles.join("t_0_0_0.nbt").exists());
        let list = dir.path().join("list.csv");
        w.submit(Job::ExportMaterials {
            world,
            path: list.clone(),
            revision: 3,
        });
        assert!(matches!(done(&mut w).1.unwrap(), Output::Exported { .. }));
        assert!(std::fs::read_to_string(list)
            .unwrap()
            .contains("stone,3,64,1,"));
    }

    #[test]
    fn save_template_job_writes_a_loadable_piece() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Worker::spawn(Box::new(|| {}));
        let mut world = World::new();
        for x in 0..4 {
            world.set(
                cantera_world::IVec3::new(x, 0, 0),
                cantera_world::BlockId::parse("minecraft:stone").unwrap(),
            );
        }
        let template = Template::from_world(&world, cantera_world::IVec3::ZERO).unwrap();
        for ext in ["litematic", "schem"] {
            let path = dir.path().join(format!("piece.{ext}"));
            w.submit(Job::SaveTemplate {
                template: template.clone(),
                mc: version::latest(),
                path: path.clone(),
            });
            match done(&mut w).1.unwrap() {
                Output::TemplateSaved(p) => assert_eq!(p, path),
                _ => panic!("expected a template"),
            }
            let back = Template::load(&path, cantera_world::IVec3::ZERO).unwrap();
            assert_eq!(back.block_count(), 4, "{ext}");
        }
    }

    #[test]
    fn save_project_job_writes_a_readable_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Worker::spawn(Box::new(|| {}));
        let file = ProjectFile {
            format: 2,
            source: project_file::Source::Model {
                path: "a.stl".into(),
                model: ModelParams::default(),
                grid: GridParams::default(),
            },
            active: None,
            edits: vec![(0, -3, 0, "minecraft:stone".into())],
        };
        let path = dir.path().join("p.cantera");
        w.submit(Job::SaveProject {
            file: Box::new(file.clone()),
            path: path.clone(),
            revision: 3,
        });
        match done(&mut w).1.unwrap() {
            Output::Saved { path: p, revision } => assert_eq!((p, revision), (path.clone(), 3)),
            _ => panic!("expected a save"),
        }
        assert_eq!(project_file::read(&path).unwrap(), file);
    }

    #[test]
    fn open_schematic_job_returns_the_grid_with_the_file_version() {
        let dir = tempfile::tempdir().unwrap();
        let grid = BlockGrid {
            size: glam::UVec3::new(2, 1, 1),
            palette: vec![
                "minecraft:air".into(),
                "minecraft:oak_stairs[facing=east,half=bottom]".into(),
            ],
            cells: vec![1, 0],
        };
        let path = dir.path().join("s.litematic");
        cantera_core::export::write_file(&grid, version::find("1.21.11").unwrap(), &path).unwrap();
        let mut w = Worker::spawn(Box::new(|| {}));
        let open = |chosen: Option<&str>, game: Option<&str>| Job::OpenSchematic {
            path: path.clone(),
            model: ModelParams::default(),
            chosen: chosen.map(String::from),
            game: game.map(String::from),
        };
        w.submit(open(None, Some("1.20")));
        let Output::Converted(c) = done(&mut w).1.unwrap() else {
            panic!("expected a grid");
        };
        assert_eq!(*c.base, grid);
        assert_eq!(
            c.mc.name, "1.21.11",
            "the file's own version beats the game's"
        );
        assert!(c.warnings.is_empty());

        w.submit(open(Some("1.20.4"), None));
        let Output::Converted(c) = done(&mut w).1.unwrap() else {
            panic!("expected a grid");
        };
        assert_eq!(c.mc.name, "1.20.4", "an explicit choice wins");
    }

    #[test]
    fn export_failure_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Worker::spawn(Box::new(|| {}));
        w.submit(convert(dir.path(), 8));
        let Output::Converted(c) = done(&mut w).1.unwrap() else {
            panic!("expected a conversion");
        };
        w.submit(Job::Export {
            world: World::from_grid(&c.base, cantera_world::IVec3::ZERO),
            mc: c.mc,
            path: dir.path().join("out.txt"),
            revision: 1,
        });
        assert!(matches!(
            done(&mut w).1,
            Err(CanteraError::UnsupportedFormat(_))
        ));
    }

    #[test]
    fn texture_requests_carry_what_is_outstanding() {
        let mut r = TextureRequests::default();
        assert_eq!(r.wanted(["a", "b"]), Some(vec!["a".into(), "b".into()]));
        assert_eq!(r.wanted(["a"]), None, "already pending");
        // A newer request (it supersedes the first) keeps the pending ones.
        assert_eq!(
            r.wanted(["c"]),
            Some(vec!["a".into(), "b".into(), "c".into()])
        );
        r.received(["a", "b", "c"]);
        assert_eq!(r.wanted(["a", "c"]), None);
        assert_eq!(r.wanted(["a", "d"]), Some(vec!["d".into()]));
        r.reset();
        assert_eq!(r.wanted(["a"]), Some(vec!["a".into()]));
    }

    #[test]
    fn debounce_groups_changes() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut d = Debouncer::new(ms(200));
        d.push(t0, 1);
        d.push(t0 + ms(100), 2);
        assert_eq!(d.poll(t0 + ms(250)), None);
        assert_eq!(d.poll(t0 + ms(300)), Some(2));
        assert_eq!(d.poll(t0 + ms(400)), None);
    }
}
