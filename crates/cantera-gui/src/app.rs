//! The window: menus, panels, viewport and dialogs. Domain logic lives in
//! `state`, `jobs` and `view`; this file only wires them to egui.

use crate::frame_stats::FrameStats;
use crate::i18n::Locale;
use crate::jobs::{Debouncer, Event, Job, Output, TextureRequests, Worker};
use crate::project_file::{self, Source};
use crate::script::{
    pool::{Pool, PythonSpawner},
    watch::{WatchEvent, Watcher, DEBOUNCE as WATCH_DEBOUNCE, MTIME_POLL as WATCH_POLL},
    ScriptApplied, ScriptSession,
};
use crate::settings::{
    default_minecraft_dirs, find_jars_last_played_first, game_version, Autosave, JarCandidate,
    Settings, STORAGE_KEY,
};
use crate::state::{error_message, filter_counts, materials_text, search_blocks, Applied, Project};
use crate::theme::{self, Palette, ThemeMode};
use crate::tools::{
    apply_tool, fill_selection, hollow_selection, outline_cells, replace_in_selection,
    viewport_accepts_pointer, Anchor, BrushShape, Selection, Tool, ToolAction, ToolOptions,
    MAX_RADIUS,
};
use crate::ui_kit;
use crate::view::atlas::{block_keys, block_tiles, flat_tile, Atlas};
use crate::view::camera::OrbitCamera;
use crate::view::mesher::{
    dirty_chunks, lod_level, mesh_all, mesh_chunk_lod, mesh_keys, remesh_is_big, Quad, Shaped, SIDE,
};
use crate::view::pick::{pick, Hit};
use crate::view::render::{SceneCallback, SceneResources, NO_HIGHLIGHT};
use crate::view::shape::texture_sources;
use cantera_core::{
    format_count, python::find_python, version, BlockFaces, BlockTable, FillMode, ModelParams,
    PaletteSource, SizeSpec, Stage, Up, PRESETS,
};
use cantera_world::{BlockId, EditedWorld, World, WorldEdit};
use eframe::egui::{self, Color32, Rect, Sense};
use eframe::egui_wgpu;
use glam::{IVec3, Mat4, UVec3, Vec2, Vec3};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

const DEBOUNCE: Duration = Duration::from_millis(200);
const GRAY: [u8; 3] = [128, 128, 128];
const MODEL_EXTENSIONS: [&str; 4] = ["glb", "gltf", "obj", "stl"];
const SCHEMATIC_EXTENSIONS: [&str; 2] = ["schem", "litematic"];
const OPEN_EXTENSIONS: [&str; 8] = [
    "glb",
    "gltf",
    "obj",
    "stl",
    "schem",
    "litematic",
    "py",
    project_file::EXTENSION,
];

fn is_script(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("py"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptTab {
    Output,
    Errors,
    Checks,
}

fn is_schematic(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        SCHEMATIC_EXTENSIONS
            .iter()
            .any(|s| e.eq_ignore_ascii_case(s))
    })
}

fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(project_file::EXTENSION))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SizeMode {
    Size,
    Height,
    Scale,
}

/// A conversion (or a project to open) waiting for the user to accept
/// losing edits.
struct Confirm {
    edits: usize,
    /// The project file to open once accepted; `None` for a conversion.
    then: Option<PathBuf>,
}

struct Meshed {
    gen: u64,
    chunks: HashMap<IVec3, Vec<Quad>>,
}

struct LodMeshed {
    gen: u64,
    items: Vec<(IVec3, u32, Vec<Quad>)>,
}

pub struct CanteraApp {
    ctx: egui::Context,
    project: Project,
    worker: Worker,
    convert_gen: u64,
    assets_gen: u64,
    colors_gen: u64,
    export_gen: u64,
    exporting: bool,
    template_anchor: Anchor,
    save_gen: u64,
    saving: bool,
    /// Where the project was last saved or opened from.
    project_path: Option<PathBuf>,
    /// A full re-mesh is running; edits wait for it instead of racing it.
    meshing: bool,
    debounce: Debouncer<()>,
    /// Path and model of the last submitted conversion (to undo a refused change).
    committed: (Option<PathBuf>, ModelParams),
    confirm: Option<Confirm>,
    camera: OrbitCamera,
    render: Option<egui_wgpu::RenderState>,
    faces: HashMap<String, Option<BlockFaces>>,
    texture_requests: TextureRequests,
    atlas: Option<Atlas>,
    atlas_texture: Option<egui::TextureHandle>,
    /// Atlas UVs of each face, per block ref of the edited grid.
    uvs: Vec<[[f32; 4]; 6]>,
    chunks: HashMap<IVec3, Vec<Quad>>,
    chunk_lod: HashMap<IVec3, u32>,
    lod_cache: HashMap<(IVec3, u32), Vec<Quad>>,
    lod_pending: HashSet<(IVec3, u32)>,
    lod_tx: Sender<LodMeshed>,
    lod_rx: Receiver<LodMeshed>,
    mesh_gen: u64,
    mesh_tx: Sender<Meshed>,
    mesh_rx: Receiver<Meshed>,
    progress: Option<(Stage, u64, u64)>,
    busy: bool,
    preview_limited: bool,
    show_warnings: bool,
    highlight: u32,
    selected: Option<String>,
    /// Draw the original model over the blocks.
    show_original: bool,
    tool: Tool,
    tool_options: ToolOptions,
    selection: Option<Selection>,
    /// The first corner is set; the next Select click sets the second.
    selecting: bool,
    active: Option<String>,
    picking_active: bool,
    active_query: String,
    replace_from: Option<String>,
    replace_query: String,
    materials_query: String,
    jars: Vec<PathBuf>,
    packs: Vec<PathBuf>,
    /// Version of the first jar: the default export version.
    game: Option<&'static version::McVersion>,
    last_dir: Option<PathBuf>,
    first_run_done: bool,
    locale: Locale,
    theme: ThemeMode,
    /// The mode whose style is installed; `apply` runs only when it differs.
    applied_theme: Option<ThemeMode>,
    /// Frame-time overlay, on when `CANTERA_FPS` is set.
    fps: Option<FrameStats>,
    autosave: Autosave,
    first_run: Option<Vec<(JarCandidate, bool)>>,
    show_settings: bool,
    settings_error: Option<String>,
    building_colors: bool,
    asking_to_quit: bool,
    quit_confirmed: bool,
    size_mode: SizeMode,
    size_value: u32,
    scale_value: f32,
    interior_text: String,
    block_text: String,
    /// Optional explicit Python interpreter for scripts.
    python: Option<PathBuf>,
    script_session: Option<ScriptSession>,
    script_pool: Option<Pool>,
    script_watcher: Option<Watcher>,
    script_panel_open: bool,
    script_tab: ScriptTab,
    script_first_frame: bool,
    /// The local server `cantera.mcp` connects to; `None` when it could
    /// not start.
    live: Option<crate::live::Live>,
    /// The project revision whose hand edits `live` was last told about.
    live_edits_rev: Option<u64>,
    /// Pending `(reload_at, script_ms)` for `CANTERA_GUI_TIMING=1` logging on
    /// the frame right after GPU upload completes.
    pending_timing: Option<(SystemTime, f64)>,
}

fn stage_label(stage: Stage) -> &'static str {
    match stage {
        Stage::Load => "Loading model",
        Stage::Sample => "Sampling surface",
        Stage::Fill => "Filling interior",
        Stage::Match => "Matching colors",
        Stage::Export => "Writing file",
    }
}

/// The textures of a block, from itself or the full block it is made of,
/// and the flat color to fall back to.
fn resolve<'a>(
    faces: &'a HashMap<String, Option<BlockFaces>>,
    id: &str,
    table: &cantera_core::BlockTable,
) -> (Option<&'a BlockFaces>, [u8; 3]) {
    let mut rgb = None;
    for source in texture_sources(id) {
        if let Some(Some(f)) = faces.get(&source) {
            let color = rgb.or_else(|| table.get(&source).map(|b| b.rgb));
            return (Some(f), color.unwrap_or(GRAY));
        }
        rgb = rgb.or_else(|| table.get(&source).map(|b| b.rgb));
    }
    (None, rgb.unwrap_or(GRAY))
}

fn short_id(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Starts the live link unless `CANTERA_NO_LIVE` is set; a failure is
/// only a missing feature, so it is not an error.
fn start_live(ctx: &egui::Context) -> Option<crate::live::Live> {
    if std::env::var_os("CANTERA_NO_LIVE").is_some() {
        return None;
    }
    let ctx = ctx.clone();
    crate::live::Live::start(
        Arc::new(move || ctx.request_repaint()),
        crate::live::info_path(),
    )
    .ok()
}

impl CanteraApp {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let render = cc.wgpu_render_state.clone();
        if let Some(rs) = &render {
            let scene = SceneResources::new(rs);
            rs.renderer.write().callback_resources.insert(scene);
        }
        let ctx = cc.egui_ctx.clone();
        let worker = Worker::spawn(Box::new(move || ctx.request_repaint()));
        let (mesh_tx, mesh_rx) = channel();
        let (lod_tx, lod_rx) = channel();
        let settings: Settings = cc
            .storage
            .and_then(|s| eframe::get_value(s, STORAGE_KEY))
            .unwrap_or_default();
        let model = settings.model.clone();
        let mut app = CanteraApp {
            ctx: cc.egui_ctx.clone(),
            export_gen: 0,
            exporting: false,
            template_anchor: Anchor::BottomCenter,
            save_gen: 0,
            saving: false,
            project_path: None,
            meshing: false,
            project: Project::new(model.clone(), settings.grid.clone()),
            worker,
            convert_gen: 0,
            assets_gen: 0,
            colors_gen: 0,
            debounce: Debouncer::new(DEBOUNCE),
            committed: (None, model),
            confirm: None,
            camera: OrbitCamera::framing(UVec3::splat(16)),
            render,
            faces: HashMap::new(),
            texture_requests: TextureRequests::default(),
            atlas: None,
            atlas_texture: None,
            uvs: Vec::new(),
            chunks: HashMap::new(),
            chunk_lod: HashMap::new(),
            lod_cache: HashMap::new(),
            lod_pending: HashSet::new(),
            lod_tx,
            lod_rx,
            mesh_gen: 0,
            mesh_tx,
            mesh_rx,
            progress: None,
            busy: false,
            preview_limited: false,
            show_warnings: false,
            highlight: NO_HIGHLIGHT,
            selected: None,
            show_original: false,
            tool: Tool::Orbit,
            tool_options: ToolOptions::default(),
            selection: None,
            selecting: false,
            active: None,
            picking_active: false,
            active_query: String::new(),
            replace_from: None,
            replace_query: String::new(),
            materials_query: String::new(),
            jars: settings.jars.clone(),
            packs: settings.packs.clone(),
            game: game_version(&settings.jars),
            last_dir: settings.last_dir.clone(),
            first_run_done: settings.first_run_done,
            locale: settings.locale,
            theme: settings.theme,
            applied_theme: None,
            fps: std::env::var_os("CANTERA_FPS").map(|_| FrameStats::new(120)),
            autosave: Autosave::default(),
            first_run: None,
            show_settings: false,
            settings_error: None,
            building_colors: false,
            asking_to_quit: false,
            quit_confirmed: false,
            size_mode: SizeMode::Size,
            size_value: 64,
            scale_value: 1.0,
            interior_text: String::new(),
            block_text: String::new(),
            python: settings.python.clone(),
            script_session: None,
            script_pool: None,
            script_watcher: None,
            script_panel_open: true,
            script_tab: ScriptTab::Output,
            script_first_frame: false,
            live: start_live(&cc.egui_ctx),
            live_edits_rev: None,
            pending_timing: None,
        };
        app.sync_size_widgets();
        app.interior_text = app.project.grid.interior.clone().unwrap_or_default();
        app.block_text = app.project.grid.block.clone().unwrap_or_default();
        if !app.first_run_done {
            app.first_run = Some(Self::detected_jars());
        }
        app.load_textures();
        if let Some(path) = std::env::args_os().nth(1) {
            app.open(PathBuf::from(path));
        }
        app
    }

    // ---- jobs ---------------------------------------------------------

    fn load_textures(&mut self) {
        let game = game_version(&self.jars);
        if game != self.game {
            self.game = game;
            if self.project.grid.mc_version.is_none() {
                self.request_convert(false);
            }
        }
        self.faces.clear();
        self.texture_requests.reset();
        self.request_textures();
    }

    /// Loads the textures of every block of the table and of the grid that
    /// were not loaded yet (a custom table or an edit can bring new ones).
    fn request_textures(&mut self) {
        if self.jars.is_empty() {
            return;
        }
        let table = match &self.project.table {
            Some(t) => t.clone(),
            None => match cantera_core::BlockTable::bundled() {
                Ok(t) => std::sync::Arc::new(t),
                Err(_) => return,
            },
        };
        let names = interned_names();
        let wanted: Vec<String> = table
            .blocks
            .iter()
            .map(|b| b.id.clone())
            .chain(names.iter().flat_map(|n| texture_sources(n)))
            .collect();
        if let Some(ids) = self
            .texture_requests
            .wanted(wanted.iter().map(String::as_str))
        {
            self.assets_gen = self.worker.submit(Job::Textures {
                jars: self.jars.clone(),
                packs: self.packs.clone(),
                ids,
            });
        }
    }

    /// Submits a conversion of the current settings, asking first when it
    /// would throw away edits.
    fn request_convert(&mut self, confirmed: bool) {
        self.debounce = Debouncer::new(DEBOUNCE);
        let Some(path) = self.project.path.clone() else {
            return;
        };
        if !confirmed {
            if let Some(edits) = self.project.discards_edits(&path, &self.project.model) {
                self.confirm = Some(Confirm { edits, then: None });
                return;
            }
        }
        self.committed = (Some(path.clone()), self.project.model.clone());
        let mut grid = self.project.grid.clone();
        if grid.mc_version.is_none() {
            grid.mc_version = self.game.map(|v| v.name.to_string());
        }
        self.convert_gen = self.worker.submit(if is_schematic(&path) {
            Job::OpenSchematic {
                path,
                model: self.project.model.clone(),
                chosen: self.project.grid.mc_version.clone(),
                game: self.game.map(|v| v.name.to_string()),
            }
        } else {
            Job::Convert {
                path,
                model: self.project.model.clone(),
                grid,
            }
        });
        self.busy = true;
        self.progress = None;
    }

    fn open(&mut self, path: PathBuf) {
        if is_script(&path) {
            self.open_script(path);
            return;
        }
        if is_project(&path) {
            self.open_project(path, false);
            return;
        }
        self.close_script();
        self.project.path = Some(path);
        self.request_convert(false);
    }

    fn close_script(&mut self) {
        if let (Some(sess), Some(pool)) = (&mut self.script_session, &mut self.script_pool) {
            sess.cancel_run(pool);
        }
        self.script_session = None;
        self.script_pool = None;
        self.script_watcher = None;
        self.pending_timing = None;
    }

    fn open_script(&mut self, path: PathBuf) {
        self.close_script();
        self.remember_dir(&path);
        self.project.path = Some(path.clone());
        self.project.error = None;
        self.project.original = None;
        self.project.warnings.clear();
        self.project.notices.clear();
        self.project.history.clear();
        self.chunks.clear();
        self.chunk_lod.clear();
        self.lod_cache.clear();
        self.lod_pending.clear();
        self.upload_all();

        let mut sess = ScriptSession::new(path.clone());
        let mut world = EditedWorld::new(Arc::new(World::new()));
        if let Err(e) = sess.load_edits(&mut world) {
            sess.push_log(format!("could not read edits file: {e}"), true);
        }
        self.project.world = Some(world);
        if self.project.table.is_none() {
            if let Ok(t) = BlockTable::bundled() {
                self.project.table = Some(Arc::new(t));
            }
        }
        self.project.revision += 1;
        self.script_first_frame = true;
        self.script_panel_open = true;

        let ctx_wake = self.ctx.clone();
        let wakeup: Arc<dyn Fn() + Send + Sync> = Arc::new(move || ctx_wake.request_repaint());
        match Watcher::with_wakeup(Arc::clone(&wakeup)) {
            Ok(mut w) => {
                w.set_files(vec![path.clone()]);
                self.script_watcher = Some(w);
            }
            Err(e) => {
                sess.push_log(format!("file watcher unavailable: {e}"), true);
            }
        }

        match find_python(self.python.clone()) {
            Ok(interp) => {
                let mut pool = Pool::with_wakeup(
                    Box::new(PythonSpawner {
                        interpreter: interp,
                    }),
                    wakeup,
                );
                sess.start_run(&mut pool, None, Some(SystemTime::now()));
                self.script_pool = Some(pool);
                self.script_tab = ScriptTab::Output;
            }
            Err(msg) => {
                sess.status_error = Some(msg.clone());
                sess.push_log(msg, true);
                self.script_tab = ScriptTab::Errors;
            }
        }
        self.script_session = Some(sess);
    }

    /// Replaces everything with a saved project, asking first when there
    /// are edits that were not saved.
    fn open_project(&mut self, path: PathBuf, confirmed: bool) {
        if !confirmed && self.project.unsaved {
            let edits = self.project.edit_count();
            self.confirm = Some(Confirm {
                edits,
                then: Some(path),
            });
            return;
        }
        match project_file::read(&path) {
            Ok(file) => {
                if let Source::Script { path: script_path } = &file.source {
                    self.active = file.active;
                    self.selected = None;
                    self.project_path = Some(path);
                    self.open_script(script_path.clone());
                    return;
                }
                if !self.project.load_project(&file) {
                    self.project.error = Some("unsupported project source".into());
                    return;
                }
                self.project.error = None;
                self.active = file.active;
                self.selected = None;
                self.sync_size_widgets();
                self.interior_text = self.project.grid.interior.clone().unwrap_or_default();
                self.block_text = self.project.grid.block.clone().unwrap_or_default();
                self.remember_dir(&path);
                self.project_path = Some(path);
                self.request_convert(true);
            }
            Err(e) => self.project.error = error_message(&e),
        }
    }

    /// Saves to the project's file, or asks for one (always when `ask`).
    fn save_project(&mut self, ask: bool) {
        if self.project.world.is_none() || self.saving {
            return;
        }
        let path = match (&self.project_path, ask) {
            (Some(p), false) => p.clone(),
            _ => {
                let stem = self
                    .project
                    .path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "cantera".into());
                let mut dialog = rfd::FileDialog::new()
                    .add_filter("cantera project", &[project_file::EXTENSION])
                    .set_file_name(format!("{stem}.{}", project_file::EXTENSION));
                if let Some(dir) = &self.last_dir {
                    dialog = dialog.set_directory(dir);
                }
                let Some(path) = dialog.save_file() else {
                    return;
                };
                self.remember_dir(&path);
                path
            }
        };
        match self.project.save_job(path, self.active.clone()) {
            Ok(job) => {
                self.save_gen = self.worker.submit(job);
                self.saving = true;
            }
            Err(e) => self.project.error = error_message(&e),
        }
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        for event in self.worker.poll() {
            match event {
                Event::Progress {
                    gen,
                    stage,
                    done,
                    total,
                } => {
                    if gen == self.convert_gen || gen == self.export_gen {
                        self.progress = Some((stage, done, total));
                    }
                }
                Event::Done { gen, result } => match result {
                    Ok(Output::Converted(c)) => {
                        self.busy = false;
                        match self.project.apply(gen, *c) {
                            Applied::Fresh => {
                                self.camera = framing(self.project.world.as_ref());
                                self.upload_original();
                                self.request_textures();
                                self.rebuild_atlas(ctx);
                                self.remesh_all();
                            }
                            Applied::Rebased => {
                                self.request_textures();
                                self.rebuild_atlas(ctx);
                                self.remesh_all();
                            }
                            Applied::Ignored => {}
                        }
                    }
                    Ok(Output::Textures(faces)) => {
                        self.texture_requests
                            .received(faces.iter().map(|(id, _)| id.as_str()));
                        self.faces.extend(faces);
                        self.rebuild_atlas(ctx);
                        self.upload_all();
                    }
                    Ok(Output::ColorsBuilt(path)) => self.colors_built(path),
                    Ok(Output::Exported { revision, .. }) => {
                        self.exporting = false;
                        self.project.exported(revision);
                    }
                    Ok(Output::TemplateSaved(_)) => {
                        self.exporting = false;
                    }
                    Ok(Output::Saved { path, revision }) => {
                        self.saving = false;
                        self.project.exported(revision);
                        self.project_path = Some(path);
                    }
                    Err(e) => {
                        if gen == self.save_gen {
                            self.saving = false;
                            self.project.error = error_message(&e);
                        } else if gen == self.export_gen {
                            self.exporting = false;
                            self.project.error = error_message(&e);
                        } else if gen == self.convert_gen {
                            self.busy = false;
                            self.project.fail(&e);
                        } else if gen == self.assets_gen {
                            self.assets_failed(ctx, &e);
                        } else if gen == self.colors_gen {
                            self.building_colors = false;
                            self.settings_error = error_message(&e);
                        }
                    }
                },
            }
        }
        while let Ok(m) = self.mesh_rx.try_recv() {
            if m.gen == self.mesh_gen {
                self.meshing = false;
                self.chunks = m.chunks;
                self.chunk_lod.clear();
                self.lod_cache.clear();
                self.lod_pending.clear();
                self.upload_all();
            }
        }
        while let Ok(m) = self.lod_rx.try_recv() {
            if m.gen == self.mesh_gen {
                let mut changed = Vec::new();
                for (chunk, step, quads) in m.items {
                    self.lod_pending.remove(&(chunk, step));
                    self.lod_cache.insert((chunk, step), quads);
                    let current = *self.chunk_lod.get(&chunk).unwrap_or(&1);
                    let center = (chunk * SIDE).as_vec3() + Vec3::splat(SIDE as f32 * 0.5);
                    if lod_level(current, self.camera.eye().distance(center)) == step {
                        self.chunk_lod.insert(chunk, step);
                        changed.push(chunk);
                    }
                }
                if !changed.is_empty() {
                    self.upload_chunks(changed);
                }
            }
        }
        self.update_lod();
        self.poll_script(ctx);
        self.poll_live(ctx);
        if self.debounce.poll(Instant::now()).is_some() {
            self.request_convert(false);
        }
        if self.debounce.is_pending() {
            ctx.request_repaint_after(DEBOUNCE);
        }
    }

    /// Re-meshes the chunks around `dirty` sections and uploads them.
    fn remesh_sections(&mut self, dirty: &HashSet<IVec3>) {
        if dirty.is_empty() {
            return;
        }
        let Some(world) = &self.project.world else {
            return;
        };
        let shaped = Shaped::new(world);
        for (chunk, quads) in mesh_keys(&shaped, dirty) {
            self.lod_cache.remove(&(chunk, 2));
            self.lod_cache.remove(&(chunk, 4));
            self.lod_pending.remove(&(chunk, 2));
            self.lod_pending.remove(&(chunk, 4));
            self.chunk_lod.remove(&chunk);
            if quads.is_empty() {
                self.chunks.remove(&chunk);
            } else {
                self.chunks.insert(chunk, quads);
            }
        }
        self.upload_chunks(dirty.iter().copied());
    }

    /// What an agent builds through the live link lands in the window, and
    /// the hand edits are published for it to ask about.
    fn poll_live(&mut self, ctx: &egui::Context) {
        let Some(live) = &self.live else {
            return;
        };
        let deltas = live.take_deltas();
        if !deltas.is_empty() {
            let world = self.project.world.get_or_insert_with(|| {
                cantera_world::EditedWorld::new(Arc::new(cantera_world::World::new()))
            });
            let mut dirty: HashSet<IVec3> = HashSet::new();
            let mut applied = false;
            for d in &deltas {
                match world.apply_base_delta(d) {
                    Ok(touched) => {
                        dirty.extend(crate::view::mesher::with_neighbors(touched));
                        applied = true;
                    }
                    Err(e) => self.project.error = Some(format!("live link: bad delta: {e}")),
                }
            }
            if applied {
                if self.project.mc.is_none() {
                    self.project.mc = Some(cantera_core::version::latest());
                }
                if self.project.table.is_none() {
                    if let Ok(t) = BlockTable::bundled() {
                        self.project.table = Some(Arc::new(t));
                    }
                }
                self.project.revision += 1;
                if let Some(world) = &self.project.world {
                    self.project.mirror_center = crate::tools::mirror_center(world.bounds());
                }
                self.request_textures();
                self.rebuild_atlas(ctx);
                let first = self.chunks.is_empty();
                self.remesh_sections(&dirty);
                if first {
                    self.camera = framing(self.project.world.as_ref());
                }
            }
        }
        if self.live_edits_rev != Some(self.project.revision) {
            self.live_edits_rev = Some(self.project.revision);
            if let (Some(live), Some(world)) = (&self.live, &self.project.world) {
                live.publish_edits(world.edits());
            }
        }
    }

    fn poll_script(&mut self, ctx: &egui::Context) {
        if let Some((at, script_ms)) = self.pending_timing.take() {
            if std::env::var_os("CANTERA_GUI_TIMING").is_some() {
                let total = SystemTime::now()
                    .duration_since(at)
                    .unwrap_or_default()
                    .as_secs_f64()
                    * 1000.0;
                eprintln!(
                    "reload: {total:.1} ms (script {script_ms:.1} ms, overhead {:.1} ms)",
                    total - script_ms
                );
            }
        }
        if self.script_session.is_none() {
            return;
        }

        // 1. File watcher.
        if let Some(watcher) = &mut self.script_watcher {
            match watcher.poll(Instant::now()) {
                WatchEvent::Changed { at } => {
                    if let (Some(sess), Some(pool)) =
                        (&mut self.script_session, &mut self.script_pool)
                    {
                        sess.start_run(pool, None, Some(at));
                    }
                }
                WatchEvent::Missing(p) => {
                    if let Some(sess) = &mut self.script_session {
                        sess.status_error = Some(format!("script not found: {}", p.display()));
                    }
                }
                WatchEvent::None => {}
            }
            if watcher.is_pending() {
                ctx.request_repaint_after(WATCH_DEBOUNCE);
            } else {
                ctx.request_repaint_after(WATCH_POLL);
            }
        }

        // 2. Worker pool events.
        let events = self
            .script_pool
            .as_mut()
            .map(Pool::poll)
            .unwrap_or_default();
        let mut dirty_sections: HashSet<IVec3> = HashSet::new();
        let mut got_result = false;
        let mut got_error = false;
        let mut new_watch_files: Option<Vec<PathBuf>> = None;
        let mut new_preload: Option<Vec<String>> = None;

        if let (Some(sess), Some(world)) = (&mut self.script_session, &mut self.project.world) {
            for ev in events {
                match sess.on_event(ev, world) {
                    ScriptApplied::None => {}
                    ScriptApplied::Imports { local, modules } => {
                        let mut files = vec![sess.script.clone()];
                        files.extend(local);
                        new_watch_files = Some(files);
                        new_preload = Some(modules);
                    }
                    ScriptApplied::Sections(keys) => {
                        dirty_sections.extend(keys);
                        got_result = true;
                    }
                    ScriptApplied::Error => {
                        got_error = true;
                    }
                }
            }
            sess.poll_floating();
            if sess.current_run.is_some() {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }

        if let (Some(w), Some(files)) = (&mut self.script_watcher, new_watch_files) {
            w.set_files(files);
        }
        if let (Some(p), Some(mods)) = (&mut self.script_pool, new_preload) {
            p.set_preload(mods);
        }
        if got_error {
            self.script_panel_open = true;
            self.script_tab = ScriptTab::Errors;
        }
        if got_result {
            self.project.revision += 1;
            if let Some(world) = &self.project.world {
                self.project.mirror_center = crate::tools::mirror_center(world.bounds());
            }
            self.request_textures();
            self.rebuild_atlas(ctx);
            self.remesh_sections(&dirty_sections);
            if self.script_first_frame {
                self.camera = framing(self.project.world.as_ref());
                self.script_first_frame = false;
            }
            if let (Some(sess), Some(world)) = (&mut self.script_session, &self.project.world) {
                if let Some(at) = sess.reload_at.take() {
                    self.pending_timing = Some((at, sess.last_script_ms.unwrap_or(0.0)));
                    ctx.request_repaint();
                }
                let mat = world.materialize();
                sess.recheck(&mat, &dirty_sections);
                let c = self.ctx.clone();
                sess.start_floating_check(mat, Arc::new(move || c.request_repaint()));
            }
        }
    }

    fn colors_built(&mut self, path: PathBuf) {
        self.building_colors = false;
        self.project.grid.colors = Some(path);
        self.request_convert(false);
    }

    fn assets_failed(&mut self, ctx: &egui::Context, e: &cantera_core::CanteraError) {
        self.faces.clear();
        self.texture_requests.reset();
        self.settings_error = error_message(e);
        self.rebuild_atlas(ctx);
        self.upload_all();
    }

    // ---- settings -------------------------------------------------------

    fn pal(&self) -> Palette {
        self.theme.palette()
    }

    fn settings(&self) -> Settings {
        Settings {
            jars: self.jars.clone(),
            packs: self.packs.clone(),
            colors: self.project.grid.colors.clone(),
            last_dir: self.last_dir.clone(),
            model: self.project.model.clone(),
            grid: self.project.grid.clone(),
            first_run_done: self.first_run_done,
            python: self.python.clone(),
            locale: self.locale,
            theme: self.theme,
        }
    }

    fn detected_jars() -> Vec<(JarCandidate, bool)> {
        let mut picked_one = false;
        default_minecraft_dirs()
            .iter()
            .flat_map(|d| find_jars_last_played_first(d))
            .map(|c| {
                let pick = c.usable && !picked_one;
                picked_one |= pick;
                (c, pick)
            })
            .collect()
    }

    fn remember_dir(&mut self, path: &Path) {
        self.last_dir = path.parent().map(Path::to_path_buf);
    }

    fn first_run_window(&mut self, ctx: &egui::Context) {
        let Some(candidates) = self.first_run.as_mut() else {
            return;
        };
        let mut done = None;
        let pal = self.theme.palette();
        egui::Window::new("Game textures")
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(64.0, 64.0), Sense::hover());
                    ui_kit::paint_logo(ui.painter(), rect, pal.text, pal.accent);
                });
                ui.label(
                    "cantera can show the real block textures, read from your own Minecraft \
                     files (nothing is bundled).",
                );
                if candidates.is_empty() {
                    ui.weak(
                        "No Minecraft installation was found. You can choose a client jar \
                         later in File → Settings…, or keep flat colors.",
                    );
                } else {
                    ui.label("Use these client jars:");
                    for (c, on) in candidates.iter_mut() {
                        ui.add_enabled_ui(c.usable, |ui| {
                            ui.checkbox(on, c.path.display().to_string())
                                .on_disabled_hover_text("no textures inside; choose another jar");
                        });
                    }
                }
                ui.horizontal(|ui| {
                    if ui_kit::primary_button(ui, &pal, None, "Use selected").clicked() {
                        done = Some(true);
                    }
                    if ui.button("Keep flat colors").clicked() {
                        done = Some(false);
                    }
                });
            });
        if let Some(use_them) = done {
            if use_them {
                let chosen: Vec<PathBuf> = candidates
                    .iter()
                    .filter(|(_, on)| *on)
                    .map(|(c, _)| c.path.clone())
                    .collect();
                for jar in chosen {
                    if !self.jars.contains(&jar) {
                        self.jars.push(jar);
                    }
                }
                self.load_textures();
            }
            self.first_run = None;
            self.first_run_done = true;
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let mut open = true;
        let mut textures_changed = false;
        let mut generate = false;
        let s = self.locale.strings();
        egui::Window::new(s.settings.trim_end_matches('…'))
            .open(&mut open)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(s.language);
                    for loc in Locale::ALL {
                        ui.selectable_value(&mut self.locale, loc, loc.label());
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(s.appearance);
                    for mode in ThemeMode::ALL {
                        let label = match mode {
                            ThemeMode::Dark => s.theme_dark,
                            ThemeMode::Light => s.theme_light,
                        };
                        ui.selectable_value(&mut self.theme, mode, label);
                    }
                });
                ui.separator();
                ui.heading("Textures");
                ui.weak("Read from your own Minecraft client jars; nothing is bundled.");
                let mut remove = None;
                for (i, jar) in self.jars.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button("Remove").clicked() {
                            remove = Some(i);
                        }
                        ui.label(jar.display().to_string());
                    });
                }
                if let Some(i) = remove {
                    self.jars.remove(i);
                    textures_changed = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("Add jar…").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("Minecraft client jar", &["jar"])
                            .pick_file()
                        {
                            if !self.jars.contains(&p) {
                                self.jars.push(p);
                                textures_changed = true;
                            }
                        }
                    }
                    if ui.button("Find Minecraft…").clicked() {
                        self.first_run = Some(Self::detected_jars());
                    }
                });

                ui.separator();
                ui.heading("Resource packs");
                ui.weak("Later packs win over earlier ones and over the jars.");
                let mut action = None;
                let count = self.packs.len();
                for (i, pack) in self.packs.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button("Remove").clicked() {
                            action = Some((i, 0));
                        }
                        if ui
                            .add_enabled(i > 0, egui::Button::new("Up").small())
                            .clicked()
                        {
                            action = Some((i, 1));
                        }
                        if ui
                            .add_enabled(i + 1 < count, egui::Button::new("Down").small())
                            .clicked()
                        {
                            action = Some((i, 2));
                        }
                        ui.label(pack.display().to_string());
                    });
                }
                match action {
                    Some((i, 0)) => {
                        self.packs.remove(i);
                        textures_changed = true;
                    }
                    Some((i, 1)) => {
                        self.packs.swap(i, i - 1);
                        textures_changed = true;
                    }
                    Some((i, _)) => {
                        self.packs.swap(i, i + 1);
                        textures_changed = true;
                    }
                    None => {}
                }
                if ui.button("Add resource pack…").clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("Resource pack", &["zip"])
                        .pick_file()
                    {
                        self.packs.push(p);
                        textures_changed = true;
                    }
                }
                if let Some(e) = &self.settings_error {
                    ui.colored_label(self.theme.palette().danger, e);
                }

                ui.separator();
                ui.heading("Color table");
                let current = self
                    .project
                    .grid
                    .colors
                    .as_deref()
                    .map_or("Bundled".to_string(), file_name);
                ui.label(format!("In use: {current}"));
                ui.horizontal(|ui| {
                    let can = !self.jars.is_empty() && !self.building_colors;
                    if ui
                        .add_enabled(can, egui::Button::new("Generate from my jars…"))
                        .on_hover_text("Builds a color table from the jars and packs above")
                        .clicked()
                    {
                        generate = true;
                    }
                    if self.building_colors {
                        ui.spinner();
                    }
                });

                ui.separator();
                ui.heading("Python interpreter");
                let py_label = self
                    .python
                    .as_deref()
                    .map_or_else(|| "Auto-detect".to_string(), |p| p.display().to_string());
                ui.label(format!("In use: {py_label}"));
                ui.horizontal(|ui| {
                    if ui.button("Browse…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().pick_file() {
                            self.python = Some(p);
                        }
                    }
                    if self.python.is_some() && ui.button("Auto-detect").clicked() {
                        self.python = None;
                    }
                });
            });
        if textures_changed {
            self.settings_error = None;
            self.load_textures();
        }
        if generate {
            if let Some(output) = rfd::FileDialog::new()
                .add_filter("Color table", &["json"])
                .set_file_name("colors.json")
                .save_file()
            {
                self.building_colors = true;
                self.colors_gen = self.worker.submit(Job::BuildColors {
                    jars: self.jars.clone(),
                    packs: self.packs.clone(),
                    output,
                });
            }
        }
        self.show_settings = open;
    }

    // ---- preview --------------------------------------------------------

    fn rebuild_atlas(&mut self, ctx: &egui::Context) {
        let Some(table) = self.project.table.clone() else {
            return;
        };
        let mut tiles = vec![flat_tile(GRAY)];
        let names = interned_names();
        let ids = table
            .blocks
            .iter()
            .map(|b| b.id.as_str())
            .chain(names.iter().map(|n| &**n));
        for id in ids {
            match resolve(&self.faces, id, &table) {
                (Some(f), _) => tiles.extend(block_tiles(id, f)),
                (None, rgb) => tiles.push(flat_tile(rgb)),
            }
        }
        let atlas = Atlas::build(tiles);
        if let Some(rs) = &self.render {
            let mut renderer = rs.renderer.write();
            if let Some(scene) = renderer.callback_resources.get_mut::<SceneResources>() {
                scene.set_atlas(&rs.device, &rs.queue, &atlas);
            }
        }
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [atlas.side as usize, atlas.side as usize],
            &atlas.rgba,
        );
        self.atlas_texture = Some(ctx.load_texture("atlas", image, egui::TextureOptions::NEAREST));
        self.atlas = Some(atlas);
        self.refresh_uvs();
    }

    fn refresh_uvs(&mut self) {
        let (Some(atlas), Some(table)) = (&self.atlas, &self.project.table) else {
            return;
        };
        let gray = atlas.uv(&flat_tile(GRAY).0).unwrap_or([0.0; 4]);
        self.uvs = interned_names()
            .iter()
            .map(|name| {
                let (faces, rgb) = resolve(&self.faces, name, table);
                block_keys(name, faces, rgb).map(|k| atlas.uv(&k).unwrap_or(gray))
            })
            .collect();
    }

    /// Gives the GPU the model's triangles (none for a schematic).
    fn upload_original(&mut self) {
        let Some(rs) = &self.render else {
            return;
        };
        let mut renderer = rs.renderer.write();
        if let Some(scene) = renderer.callback_resources.get_mut::<SceneResources>() {
            let triangles = self.project.original.as_deref().map(Vec::as_slice);
            scene.set_overlay(&rs.device, triangles);
        }
    }

    /// Meshes the whole grid on a thread; the result replaces every chunk.
    fn remesh_all(&mut self) {
        let Some(grid) = self.project.world.clone() else {
            return;
        };
        self.mesh_gen += 1;
        self.meshing = true;
        self.chunk_lod.clear();
        self.lod_cache.clear();
        self.lod_pending.clear();
        let gen = self.mesh_gen;
        let tx = self.mesh_tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let chunks = mesh_all(&Shaped::new(&grid));
            let _ = tx.send(Meshed { gen, chunks });
            ctx.request_repaint();
        });
    }

    fn uv_of(&self, q: &Quad) -> [f32; 4] {
        // The planes of a plant show the side texture.
        let face = if q.face >= 6 { 4 } else { q.face as usize };
        self.uvs.get(q.block as usize).map_or([0.0; 4], |f| f[face])
    }

    fn active_quads(&self, chunk: IVec3) -> &[Quad] {
        let step = *self.chunk_lod.get(&chunk).unwrap_or(&1);
        if step > 1 {
            if let Some(q) = self.lod_cache.get(&(chunk, step)) {
                return q.as_slice();
            }
        }
        self.chunks.get(&chunk).map(Vec::as_slice).unwrap_or(&[])
    }

    fn update_lod(&mut self) {
        if self.meshing || self.chunks.is_empty() {
            return;
        }
        let eye = self.camera.eye();
        let half = Vec3::splat(SIDE as f32 * 0.5);
        let mut to_upload = Vec::new();
        let mut to_mesh = Vec::new();
        for &chunk in self.chunks.keys() {
            let current = *self.chunk_lod.get(&chunk).unwrap_or(&1);
            let center = (chunk * SIDE).as_vec3() + half;
            let target = lod_level(current, eye.distance(center));
            if target == current {
                continue;
            }
            if target == 1 || self.lod_cache.contains_key(&(chunk, target)) {
                self.chunk_lod.insert(chunk, target);
                to_upload.push(chunk);
            } else if self.lod_pending.insert((chunk, target)) {
                to_mesh.push((chunk, target));
            }
        }
        if !to_upload.is_empty() {
            self.upload_chunks(to_upload);
        }
        if !to_mesh.is_empty() {
            let Some(world) = self.project.world.clone() else {
                return;
            };
            let gen = self.mesh_gen;
            let tx = self.lod_tx.clone();
            let ctx = self.ctx.clone();
            std::thread::spawn(move || {
                use rayon::prelude::*;
                let shaped = Shaped::new(&world);
                let items: Vec<(IVec3, u32, Vec<Quad>)> = to_mesh
                    .into_par_iter()
                    .map(|(k, step)| (k, step, mesh_chunk_lod(&shaped, k, step)))
                    .collect();
                let _ = tx.send(LodMeshed { gen, items });
                ctx.request_repaint();
            });
        }
    }

    fn upload_all(&mut self) {
        // A block interned since the last refresh has no UVs yet.
        if BlockId::from_index(self.uvs.len() as u32).is_some() {
            self.refresh_uvs();
        }
        let Some(rs) = &self.render else {
            return;
        };
        let mut renderer = rs.renderer.write();
        let Some(scene) = renderer.callback_resources.get_mut::<SceneResources>() else {
            return;
        };
        scene.clear_chunks();
        let mut limited = false;
        for &chunk in self.chunks.keys() {
            let quads = self.active_quads(chunk);
            limited |= !scene.set_chunk(&rs.device, &rs.queue, chunk, quads, |q| self.uv_of(q));
        }
        self.preview_limited = limited;
    }

    fn upload_chunks(&mut self, keys: impl IntoIterator<Item = IVec3>) {
        if BlockId::from_index(self.uvs.len() as u32).is_some() {
            self.refresh_uvs();
        }
        let Some(rs) = &self.render else {
            return;
        };
        let mut renderer = rs.renderer.write();
        let Some(scene) = renderer.callback_resources.get_mut::<SceneResources>() else {
            return;
        };
        let mut limited = self.preview_limited;
        for chunk in keys {
            let quads = self.active_quads(chunk);
            if !scene.set_chunk(&rs.device, &rs.queue, chunk, quads, |q| self.uv_of(q)) {
                limited = true;
            }
        }
        self.preview_limited = limited;
    }

    // ---- panels ---------------------------------------------------------

    fn sync_size_widgets(&mut self) {
        match self.project.model.size {
            SizeSpec::Size(n) => (self.size_mode, self.size_value) = (SizeMode::Size, n),
            SizeSpec::Height(n) => (self.size_mode, self.size_value) = (SizeMode::Height, n),
            SizeSpec::Scale(s) => (self.size_mode, self.scale_value) = (SizeMode::Scale, s),
        }
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        use egui_phosphor::regular as icon;
        let s = self.locale.strings();
        let pal = self.pal();
        let ic = |glyph: &str, text: &str| (ui_kit::icon(glyph), text.to_owned());
        egui::MenuBar::new().ui(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
            ui_kit::paint_logo(ui.painter(), rect, pal.text, pal.accent);
            ui.label(
                egui::RichText::new("cantera")
                    .family(egui::FontFamily::Name(theme::SEMIBOLD.into())),
            );
            ui.add_space(8.0);
            ui.menu_button(s.menu_file, |ui| {
                if ui.button(ic(icon::FOLDER_OPEN, s.open)).clicked() {
                    self.pick_model();
                }
                let can_save = self.project.world.is_some() && !self.saving;
                if ui
                    .add_enabled(
                        can_save,
                        egui::Button::new(ic(icon::FLOPPY_DISK, s.save_project)),
                    )
                    .clicked()
                {
                    self.save_project(false);
                }
                if ui
                    .add_enabled(
                        can_save,
                        egui::Button::new(ic(icon::FLOPPY_DISK, s.save_project_as)),
                    )
                    .clicked()
                {
                    self.save_project(true);
                }
                let can_export = self.project.world.is_some() && !self.exporting;
                if ui
                    .add_enabled(can_export, egui::Button::new(ic(icon::EXPORT, s.export)))
                    .clicked()
                {
                    self.export_dialog();
                }
                if ui
                    .add_enabled(
                        can_export,
                        egui::Button::new(ic(icon::GLOBE, s.export_world)),
                    )
                    .clicked()
                {
                    self.export_world_dialog();
                }
                if ui
                    .add_enabled(
                        can_export,
                        egui::Button::new(ic(icon::SQUARES_FOUR, s.export_parts)),
                    )
                    .clicked()
                {
                    self.export_parts_dialog();
                }
                if ui
                    .add_enabled(
                        can_export,
                        egui::Button::new(ic(icon::CUBE, s.export_nbt_parts)),
                    )
                    .clicked()
                {
                    self.export_nbt_parts_dialog();
                }
                if ui
                    .add_enabled(
                        can_export,
                        egui::Button::new(ic(icon::FLOPPY_DISK, s.export_materials)),
                    )
                    .clicked()
                {
                    self.export_materials_dialog();
                }
                ui.separator();
                if ui.button(ic(icon::GEAR, s.settings)).clicked() {
                    self.show_settings = true;
                }
            });
            ui.menu_button(s.menu_edit, |ui| {
                if ui
                    .add_enabled(
                        !self.project.history.is_empty(),
                        egui::Button::new(ic(icon::ARROW_COUNTER_CLOCKWISE, s.undo)),
                    )
                    .clicked()
                {
                    self.undo();
                }
                if ui.button(ic(icon::ARROW_CLOCKWISE, s.redo)).clicked() {
                    self.redo();
                }
            });
            ui.menu_button(s.menu_view, |ui| {
                if ui.button(ic(icon::CORNERS_OUT, s.frame_model)).clicked() {
                    self.frame();
                }
                ui.add_enabled(
                    self.project.original.is_some(),
                    egui::Checkbox::new(&mut self.show_original, ic(icon::EYE, s.show_original)),
                )
                .on_disabled_hover_text(s.no_original_hint);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // The menu entry carries the shortcut; the button stays short.
                let label = s.export.split(" (").next().unwrap_or(s.export);
                let can_export = self.project.world.is_some() && !self.exporting;
                let clicked = ui
                    .add_enabled_ui(can_export, |ui| {
                        ui_kit::primary_button(ui, &pal, Some(icon::EXPORT), label)
                    })
                    .inner
                    .clicked();
                if clicked {
                    self.export_dialog();
                }
            });
        });
    }

    fn pick_model(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .add_filter("Model, schematic, script or project", &OPEN_EXTENSIONS)
            .add_filter("Python script", &["py"])
            .add_filter("3D model", &MODEL_EXTENSIONS)
            .add_filter("Schematic", &SCHEMATIC_EXTENSIONS)
            .add_filter("cantera project", &[project_file::EXTENSION]);
        if let Some(dir) = &self.last_dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.remember_dir(&path);
            self.open(path);
        }
    }

    fn export_dialog(&mut self) {
        let stem = self
            .project
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "cantera".into());
        let mut dialog = rfd::FileDialog::new()
            .add_filter("Sponge schematic (WorldEdit)", &["schem"])
            .add_filter("Litematica", &["litematic"])
            .add_filter("Minecraft Bedrock structure", &["mcstructure"])
            .set_file_name(format!("{stem}.schem"));
        if let Some(dir) = &self.last_dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.save_file() {
            self.remember_dir(&path);
            match self.project.export_job(path) {
                Ok(job) => {
                    self.export_gen = self.worker.submit(job);
                    self.exporting = true;
                    self.progress = None;
                }
                Err(e) => self.project.error = error_message(&e),
            }
        }
    }

    fn save_template_dialog(&mut self, sel: Selection) {
        let mut dialog = rfd::FileDialog::new()
            .add_filter("Litematica", &["litematic"])
            .add_filter("Sponge schematic (WorldEdit)", &["schem"])
            .set_file_name("piece.litematic");
        if let Some(dir) = &self.last_dir {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else {
            return;
        };
        self.remember_dir(&path);
        match self.project.template_job(sel, self.template_anchor, path) {
            Some(job) => {
                self.export_gen = self.worker.submit(job);
                self.exporting = true;
                self.progress = None;
            }
            None => self.project.error = Some(self.locale.strings().template_empty.into()),
        }
    }

    fn export_world_dialog(&mut self) {
        let mut dialog = rfd::FileDialog::new();
        if let Some(dir) = &self.last_dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(folder) = dialog.pick_folder() {
            self.last_dir = Some(folder.clone());
            let level_name = folder
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("cantera")
                .to_string();
            let opts = cantera_world::WorldOptions {
                level_name,
                ..Default::default()
            };
            match self.project.export_world_job(folder, opts) {
                Ok(job) => {
                    self.export_gen = self.worker.submit(job);
                    self.exporting = true;
                    self.progress = None;
                }
                Err(e) => self.project.error = error_message(&e),
            }
        }
    }

    fn export_parts_dialog(&mut self) {
        let stem = self
            .project
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "cantera".into());
        let mut dialog = rfd::FileDialog::new();
        if let Some(dir) = &self.last_dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(folder) = dialog.pick_folder() {
            self.last_dir = Some(folder.clone());
            match self.project.export_parts_job(
                folder,
                stem,
                cantera_world::UVec3::new(256, 384, 256),
            ) {
                Ok(job) => {
                    self.export_gen = self.worker.submit(job);
                    self.exporting = true;
                    self.progress = None;
                }
                Err(e) => self.project.error = error_message(&e),
            }
        }
    }

    fn export_nbt_parts_dialog(&mut self) {
        let stem = self.project_stem();
        let mut dialog = rfd::FileDialog::new();
        if let Some(dir) = &self.last_dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(folder) = dialog.pick_folder() {
            self.last_dir = Some(folder.clone());
            match self.project.export_nbt_parts_job(folder, stem) {
                Ok(job) => {
                    self.export_gen = self.worker.submit(job);
                    self.exporting = true;
                    self.progress = None;
                }
                Err(e) => self.project.error = error_message(&e),
            }
        }
    }

    fn export_materials_dialog(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .add_filter("CSV", &["csv"])
            .add_filter("Markdown", &["md"])
            .add_filter("Text", &["txt"])
            .set_file_name(format!("{}-materials.csv", self.project_stem()));
        if let Some(dir) = &self.last_dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.save_file() {
            self.remember_dir(&path);
            match self.project.export_materials_job(path) {
                Ok(job) => {
                    self.export_gen = self.worker.submit(job);
                    self.exporting = true;
                    self.progress = None;
                }
                Err(e) => self.project.error = error_message(&e),
            }
        }
    }

    fn project_stem(&self) -> String {
        self.project
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "cantera".into())
    }

    fn undo(&mut self) {
        let cells = self.project.undo();
        self.remesh_cells(&cells);
    }

    fn redo(&mut self) {
        let cells = self.project.redo();
        self.remesh_cells(&cells);
    }

    fn frame(&mut self) {
        if self.project.world.is_some() {
            self.camera = framing(self.project.world.as_ref());
        }
    }

    fn conversion_panel(&mut self, ui: &mut egui::Ui) {
        let s = self.locale.strings();
        ui.heading(s.conversion);
        let schematic = self.project.path.as_deref().is_some_and(is_schematic);
        ui_kit::section(ui, "model", s.section_model, true, |ui| {
            match &self.project.path {
                Some(p) => ui.label(file_name(p)),
                None => ui.weak("No model yet: File → Open… or drop a file here"),
            };
            if schematic {
                ui.label("A schematic: its size and blocks are fixed; edit them in the view.");
            }
        });
        if schematic {
            let mut changed = false;
            ui_kit::section(ui, "version", s.section_version, false, |ui| {
                changed = self.version_combo(ui);
            });
            if changed {
                self.request_convert(false);
            }
            return;
        }

        let mut model_changed = false;
        let mut grid_changed = false;
        let mut debounced = false;

        ui_kit::section(ui, "size", s.section_size, true, |ui| {
            ui.horizontal(|ui| {
                for (mode, label) in [
                    (SizeMode::Size, "Longest side"),
                    (SizeMode::Height, "Height"),
                    (SizeMode::Scale, "Scale"),
                ] {
                    model_changed |= ui.radio_value(&mut self.size_mode, mode, label).changed();
                }
            });
            let value = match self.size_mode {
                SizeMode::Scale => ui.add(
                    egui::DragValue::new(&mut self.scale_value)
                        .range(0.001..=1000.0)
                        .speed(0.01)
                        .suffix(" blocks per unit"),
                ),
                _ => ui.add(
                    egui::DragValue::new(&mut self.size_value)
                        .range(1..=4096)
                        .suffix(" blocks"),
                ),
            };
            debounced |= value.changed();
            self.project.model.size = match self.size_mode {
                SizeMode::Size => SizeSpec::Size(self.size_value),
                SizeMode::Height => SizeSpec::Height(self.size_value),
                SizeMode::Scale => SizeSpec::Scale(self.scale_value),
            };

            let up_text = |u: Option<Up>| match u {
                None => "Auto",
                Some(Up::Y) => "Y",
                Some(Up::Z) => "Z",
            };
            egui::ComboBox::from_label("Up axis")
                .selected_text(up_text(self.project.model.up))
                .show_ui(ui, |ui| {
                    for u in [None, Some(Up::Y), Some(Up::Z)] {
                        model_changed |= ui
                            .selectable_value(&mut self.project.model.up, u, up_text(u))
                            .changed();
                    }
                });
        });

        ui_kit::section(ui, "fill", s.section_fill, true, |ui| {
            let grid = &mut self.project.grid;
            egui::ComboBox::from_label("Fill")
                .selected_text(match grid.fill {
                    FillMode::Hollow => "Hollow",
                    FillMode::Solid => "Solid",
                })
                .show_ui(ui, |ui| {
                    grid_changed |= ui
                        .selectable_value(&mut grid.fill, FillMode::Hollow, "Hollow")
                        .changed();
                    grid_changed |= ui
                        .selectable_value(&mut grid.fill, FillMode::Solid, "Solid")
                        .changed();
                });
            ui.add_enabled_ui(grid.fill == FillMode::Solid, |ui| {
                ui.label("Interior block (empty = most used)");
                let r = ui.text_edit_singleline(&mut self.interior_text);
                if r.lost_focus() {
                    let value =
                        Some(self.interior_text.trim().to_string()).filter(|s| !s.is_empty());
                    if value != grid.interior {
                        grid.interior = value;
                        grid_changed = true;
                    }
                }
            });
        });

        ui_kit::section(ui, "blocks", s.section_blocks, true, |ui| {
            let grid = &mut self.project.grid;
            let palette_text = match &grid.palette {
                PaletteSource::Preset(name) => name.clone(),
                PaletteSource::File(p) => file_name(p),
            };
            let mut pick_palette = false;
            egui::ComboBox::from_label("Palette")
                .selected_text(palette_text)
                .show_ui(ui, |ui| {
                    for preset in PRESETS {
                        let selected =
                            matches!(&grid.palette, PaletteSource::Preset(p) if p == preset);
                        if ui.selectable_label(selected, *preset).clicked() && !selected {
                            grid.palette = PaletteSource::Preset(preset.to_string());
                            grid_changed = true;
                        }
                    }
                    pick_palette = ui.selectable_label(false, "File…").clicked();
                });
            if pick_palette {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Palette", &["txt"])
                    .pick_file()
                {
                    grid.palette = PaletteSource::File(path);
                    grid_changed = true;
                }
            }

            ui.label("Force one block (empty = match colors)");
            let r = ui.text_edit_singleline(&mut self.block_text);
            if r.lost_focus() {
                let value = Some(self.block_text.trim().to_string()).filter(|s| !s.is_empty());
                if value != grid.block {
                    grid.block = value;
                    grid_changed = true;
                }
            }

            let colors_text = grid
                .colors
                .as_deref()
                .map_or("Bundled".to_string(), file_name);
            let mut pick_colors = false;
            egui::ComboBox::from_label("Color table")
                .selected_text(colors_text)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(grid.colors.is_none(), "Bundled")
                        .clicked()
                        && grid.colors.is_some()
                    {
                        grid.colors = None;
                        grid_changed = true;
                    }
                    pick_colors = ui.selectable_label(false, "File…").clicked();
                });
            if pick_colors {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Color table", &["json"])
                    .pick_file()
                {
                    grid.colors = Some(path);
                    grid_changed = true;
                }
            }
        });

        ui_kit::section(ui, "version", s.section_version, false, |ui| {
            grid_changed |= self.version_combo(ui);
        });

        if debounced {
            self.debounce.push(Instant::now(), ());
        }
        if model_changed || grid_changed {
            self.request_convert(false);
        }
    }

    /// The version to export for; `true` when it changed.
    fn version_combo(&mut self, ui: &mut egui::Ui) -> bool {
        let grid = &mut self.project.grid;
        let auto = match self.game {
            Some(v) => format!("Auto: {} (your game)", v.name),
            None => format!("Auto: {} (newest)", version::latest().name),
        };
        let mut changed = false;
        egui::ComboBox::from_label("Minecraft version")
            .selected_text(grid.mc_version.clone().unwrap_or_else(|| auto.clone()))
            .show_ui(ui, |ui| {
                changed |= ui
                    .selectable_value(&mut grid.mc_version, None, auto)
                    .on_hover_text("The version of your first client jar, else the newest")
                    .changed();
                for v in version::VERSIONS.iter().rev() {
                    changed |= ui
                        .selectable_value(&mut grid.mc_version, Some(v.name.to_string()), v.name)
                        .changed();
                }
            });
        changed
    }

    fn materials_panel(&mut self, ui: &mut egui::Ui) {
        let s = self.locale.strings();
        let pal = self.pal();
        let counts = self.project.counts.clone();
        let has_world = self.project.world.is_some();
        ui.horizontal(|ui| {
            ui.heading(s.materials);
            if has_world {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui_kit::icon_button(
                        ui,
                        &pal,
                        egui_phosphor::regular::COPY,
                        false,
                        "Copy list",
                    )
                    .clicked()
                    {
                        ui.ctx().copy_text(materials_text(&counts));
                    }
                });
            }
        });
        if !has_world {
            ui.weak("Nothing converted yet");
            return;
        }
        let excluded = self.project.grid.exclude.len();
        if excluded > 0 {
            ui.horizontal(|ui| {
                ui.weak(format!("Excluded from the palette: {excluded}"));
                if ui.small_button("Restore").clicked() && self.project.include_all() {
                    self.request_convert(false);
                }
            });
        }
        ui.separator();
        if let Some(id) = self.selected.clone() {
            egui::Frame::new()
                .fill(pal.widget)
                .corner_radius(6)
                .inner_margin(8.0)
                .show(ui, |ui| {
                    ui.label(format!("Selected: {}", short_id(&id)));
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Replace…").clicked() {
                            self.replace_from = Some(id.clone());
                            self.replace_query.clear();
                        }
                        let converted = !self.project.path.as_deref().is_some_and(is_schematic);
                        if ui
                            .add_enabled(converted, egui::Button::new("Exclude"))
                            .on_hover_text("Remove from the palette and match again")
                            .clicked()
                            && self.project.exclude(&id)
                        {
                            self.selected = None;
                            self.request_convert(false);
                        }
                        let r = self.block_ref(&id);
                        let on = r.is_some() && r == Some(self.highlight);
                        if ui.selectable_label(on, "Highlight").clicked() {
                            self.highlight = if on {
                                NO_HIGHLIGHT
                            } else {
                                r.unwrap_or(NO_HIGHLIGHT)
                            };
                        }
                    });
                });
            ui.add_space(4.0);
        }
        ui.horizontal(|ui| {
            ui.label(ui_kit::icon(egui_phosphor::regular::MAGNIFYING_GLASS).weak());
            ui.add(
                egui::TextEdit::singleline(&mut self.materials_query)
                    .hint_text("Search")
                    .desired_width(f32::INFINITY),
            );
        });
        let rows = filter_counts(&counts, &self.materials_query);
        if rows.len() < counts.len() {
            ui.weak(format!("{} of {} blocks", rows.len(), counts.len()));
        }
        let mut clicked = None;
        // Fill the panel instead of sizing it, so the panel's edge sets the width.
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (id, n) in rows {
                    let selected = self.selected.as_deref() == Some(id.as_str());
                    let name = material_row(ui, id, *n, selected, |ui, rect| {
                        self.paint_swatch(ui, rect, id)
                    });
                    if name.clicked() {
                        clicked = Some(id.clone());
                    }
                }
            });
        if let Some(id) = clicked {
            self.select_material(id);
        }
    }

    fn select_material(&mut self, id: String) {
        self.active = Some(id.clone());
        self.selected = Some(id);
    }

    fn block_ref(&self, id: &str) -> Option<u32> {
        self.project.world.as_ref()?;
        Some(BlockId::intern(id).index())
    }

    /// Re-meshes only the chunks around `cells` (after an edit).
    fn remesh_cells(&mut self, cells: &[IVec3]) {
        if cells.is_empty() {
            return;
        }
        // A block interned since the last refresh has no UVs yet.
        if BlockId::from_index(self.uvs.len() as u32).is_some() {
            self.refresh_uvs();
        }
        if self.meshing || remesh_is_big(cells.len()) {
            self.remesh_all();
            return;
        }
        let Some(grid) = &self.project.world else {
            return;
        };
        let shaped = Shaped::new(grid);
        let dirty = dirty_chunks(cells.iter().copied());
        for (chunk, quads) in mesh_keys(&shaped, &dirty) {
            self.lod_cache.remove(&(chunk, 2));
            self.lod_cache.remove(&(chunk, 4));
            self.lod_pending.remove(&(chunk, 2));
            self.lod_pending.remove(&(chunk, 4));
            self.chunk_lod.remove(&chunk);
            if quads.is_empty() {
                self.chunks.remove(&chunk);
            } else {
                self.chunks.insert(chunk, quads);
            }
        }
        self.upload_chunks(dirty.iter().copied());
        if let (Some(sess), Some(world)) = (&mut self.script_session, &self.project.world) {
            if let Err(e) = sess.save_edits(world) {
                sess.push_log(format!("failed to save edits: {e}"), true);
            }
            let mat = world.materialize();
            sess.recheck(&mat, &dirty);
        }
    }

    fn replace_window(&mut self, ctx: &egui::Context) {
        let Some(from) = self.replace_from.clone() else {
            return;
        };
        let Some(table) = self.project.table.clone() else {
            return;
        };
        let mut open = true;
        let mut chosen = None;
        egui::Window::new(format!("Replace {}", short_id(&from)))
            .open(&mut open)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label("Replace with:");
                ui.text_edit_singleline(&mut self.replace_query)
                    .request_focus();
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for id in search_blocks(&table, &self.replace_query) {
                            if ui.selectable_label(false, short_id(id)).clicked() {
                                chosen = Some(id.to_string());
                            }
                        }
                    });
            });
        if let Some(to) = chosen {
            let cells = self.project.replace(&from, &to);
            self.remesh_cells(&cells);
            self.selected = Some(to);
            open = false;
        }
        if !open {
            self.replace_from = None;
        }
    }

    /// Top face of a block, from the atlas.
    fn paint_swatch(&self, ui: &egui::Ui, rect: Rect, id: &str) {
        let Some(tex) = &self.atlas_texture else {
            return;
        };
        let r = BlockId::intern(id).index() as usize;
        let Some(uv) = self.uvs.get(r).map(|f| f[2]) else {
            return;
        };
        let uv = Rect::from_min_max(egui::pos2(uv[0], uv[1]), egui::pos2(uv[2], uv[3]));
        ui.painter().image(tex.id(), rect, uv, Color32::WHITE);
    }

    fn script_panel(&mut self, ui: &mut egui::Ui) {
        let mut cancel_clicked = false;
        let mut reload_clicked = false;
        let mut focus_pos: Option<IVec3> = None;

        egui::Panel::bottom("script_panel")
            .resizable(self.script_panel_open)
            .default_size(if self.script_panel_open { 180.0 } else { 28.0 })
            .show(ui, |ui| {
                let Some(sess) = &self.script_session else {
                    return;
                };
                let issues = sess.all_issues();
                ui.horizontal(|ui| {
                    let toggle = if self.script_panel_open { "▾" } else { "▸" };
                    if ui.small_button(toggle).clicked() {
                        self.script_panel_open = !self.script_panel_open;
                    }
                    ui.strong(file_name(&sess.script));
                    ui.separator();
                    if ui
                        .selectable_label(self.script_tab == ScriptTab::Output, "Output")
                        .clicked()
                    {
                        self.script_tab = ScriptTab::Output;
                        self.script_panel_open = true;
                    }
                    let has_err = sess.last_error.is_some() || sess.status_error.is_some();
                    let err_label = if has_err { "Errors (!)" } else { "Errors" };
                    if ui
                        .selectable_label(self.script_tab == ScriptTab::Errors, err_label)
                        .clicked()
                    {
                        self.script_tab = ScriptTab::Errors;
                        self.script_panel_open = true;
                    }
                    let chk_label = format!("Checks ({})", issues.len());
                    if ui
                        .selectable_label(self.script_tab == ScriptTab::Checks, chk_label)
                        .clicked()
                    {
                        self.script_tab = ScriptTab::Checks;
                        self.script_panel_open = true;
                    }
                    ui.separator();
                    if let Some(started) = sess.run_started {
                        let secs = started.elapsed().as_secs();
                        ui.label(format!("Running… {secs} s"));
                        if ui.small_button("Cancel").clicked() {
                            cancel_clicked = true;
                        }
                    } else if ui.small_button("Reload").clicked() {
                        reload_clicked = true;
                    }
                    if sess.stale {
                        ui.colored_label(self.theme.palette().warning, "Stale (last good shown)");
                    }
                    if let Some(notice) = &sess.air_edits_notice {
                        ui.colored_label(self.theme.palette().warning, notice);
                    }
                });

                if !self.script_panel_open {
                    return;
                }
                ui.separator();
                egui::ScrollArea::vertical()
                    .auto_shrink([false; 2])
                    .stick_to_bottom(self.script_tab == ScriptTab::Output)
                    .show(ui, |ui| match self.script_tab {
                        ScriptTab::Output => {
                            if sess.log.is_empty() {
                                ui.weak("No output yet.");
                            }
                            for line in &sess.log {
                                if line.is_error {
                                    ui.colored_label(
                                        self.theme.palette().danger,
                                        egui::RichText::new(&line.text).monospace(),
                                    );
                                } else {
                                    ui.label(egui::RichText::new(&line.text).monospace());
                                }
                            }
                        }
                        ScriptTab::Errors => {
                            if let Some(err) = &sess.status_error {
                                ui.colored_label(
                                    self.theme.palette().danger,
                                    egui::RichText::new(err).monospace(),
                                );
                            }
                            if let Some(err) = &sess.last_error {
                                if let Some(file) = &err.file {
                                    let loc = match err.line {
                                        Some(l) => format!("{}:{l}", file.display()),
                                        None => file.display().to_string(),
                                    };
                                    ui.strong(loc);
                                }
                                ui.colored_label(
                                    self.theme.palette().danger,
                                    egui::RichText::new(&err.message).monospace(),
                                );
                                if !err.traceback.is_empty() {
                                    ui.label(egui::RichText::new(&err.traceback).monospace());
                                }
                            }
                            if sess.status_error.is_none() && sess.last_error.is_none() {
                                ui.weak("No errors.");
                            }
                        }
                        ScriptTab::Checks => {
                            if let Some(note) = &sess.floating_note {
                                ui.weak(note);
                            }
                            if issues.is_empty() {
                                ui.weak("No check issues.");
                            }
                            for issue in &issues {
                                let pos_txt = match issue.pos {
                                    Some(p) => format!("({}, {}, {})", p.x, p.y, p.z),
                                    None => "—".to_string(),
                                };
                                let label = format!(
                                    "[{}] {} — {}",
                                    issue.kind.name(),
                                    pos_txt,
                                    issue.message
                                );
                                if ui.selectable_label(false, label).clicked() {
                                    focus_pos = issue.pos;
                                }
                            }
                        }
                    });
            });

        if cancel_clicked {
            if let (Some(sess), Some(pool)) = (&mut self.script_session, &mut self.script_pool) {
                sess.cancel_run(pool);
            }
        }
        if reload_clicked {
            if let (Some(sess), Some(pool)) = (&mut self.script_session, &mut self.script_pool) {
                sess.start_run(pool, None, Some(SystemTime::now()));
            }
        }
        if let Some(pos) = focus_pos {
            self.camera.target = pos.as_vec3() + Vec3::splat(0.5);
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let pal = self.pal();
        ui.horizontal(|ui| {
            if let Some(b) = self.project.world.as_ref().and_then(EditedWorld::bounds) {
                let s = b.max - b.min + IVec3::ONE;
                ui.label(
                    egui::RichText::new(format!(
                        "{}×{}×{} · {} blocks",
                        s.x, s.y, s.z, self.project.total
                    ))
                    .small()
                    .color(pal.text_weak),
                );
            }
            if self.busy || self.exporting {
                let (text, fraction) = match self.progress {
                    Some((stage, done, total)) if total > 0 => {
                        (stage_label(stage), done as f32 / total as f32)
                    }
                    Some((stage, _, _)) => (stage_label(stage), 0.0),
                    None => ("Starting", 0.0),
                };
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(220.0)
                        .fill(pal.accent)
                        .text(text),
                );
            }
            if self.jars.is_empty() && ui.link("Flat colors · Configure textures…").clicked() {
                self.show_settings = true;
            }
            let n = self.project.warnings.len() + self.project.notices.len();
            if n > 0 {
                let chip = ui_kit::chip(
                    ui,
                    Some(egui_phosphor::regular::WARNING),
                    &format!("{n} warnings"),
                    pal.warning,
                    pal.accent_text,
                );
                if chip.interact(egui::Sense::click()).clicked() {
                    self.show_warnings = !self.show_warnings;
                }
            }
        });
    }

    fn banners(&mut self, ctx: &egui::Context, rect: Rect, pal: &Palette) {
        if self.project.error.is_none() && !self.preview_limited {
            return;
        }
        let mut dismiss = false;
        let pos = rect.center_bottom() - egui::vec2(0.0, 12.0);
        ui_kit::floating(
            ctx,
            "banners",
            pos,
            egui::Align2::CENTER_BOTTOM,
            rect,
            pal,
            |ui| {
                ui.set_max_width((rect.width() - 48.0).max(200.0));
                if let Some(msg) = &self.project.error {
                    egui::Frame::new()
                        .fill(pal.danger)
                        .corner_radius(6)
                        .inner_margin(6.0)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(pal.accent_text, msg);
                                dismiss = ui.small_button("Dismiss").clicked();
                            });
                        });
                }
                if self.preview_limited {
                    ui.colored_label(
                    pal.warning,
                    "Preview limited to 12 million faces; lower the size to see everything. Export is unaffected.",
                );
                }
            },
        );
        if dismiss {
            self.project.error = None;
        }
    }

    /// Logo, drop hint and Open button shown while no model is loaded.
    fn empty_state(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Palette) {
        let s = self.locale.strings();
        let logo = Rect::from_center_size(
            rect.center() - egui::vec2(0.0, 40.0),
            egui::vec2(120.0, 120.0),
        );
        ui_kit::paint_logo(ui.painter(), logo, pal.text, pal.accent);
        let below = Rect::from_min_max(egui::pos2(rect.min.x, logo.max.y + 16.0), rect.max);
        let builder = egui::UiBuilder::new()
            .max_rect(below)
            .layout(egui::Layout::top_down(egui::Align::Center));
        let open = ui
            .scope_builder(builder, |ui| {
                ui.heading(s.drop_here);
                ui.weak(s.formats_hint);
                ui.add_space(8.0);
                ui_kit::primary_button(
                    ui,
                    pal,
                    Some(egui_phosphor::regular::FOLDER_OPEN),
                    s.open_button,
                )
                .clicked()
            })
            .inner;
        if open {
            self.pick_model();
        }
    }

    /// Vertical tool buttons floating at the top left of the viewport.
    fn tool_rail(&mut self, ctx: &egui::Context, rect: Rect, pal: &Palette) {
        let pos = rect.left_top() + egui::vec2(12.0, 12.0);
        ui_kit::floating(ctx, "tools", pos, egui::Align2::LEFT_TOP, rect, pal, |ui| {
            for (i, (tool, label)) in Tool::ALL.iter().enumerate() {
                let hint = if i == 0 {
                    "Esc".to_string()
                } else {
                    i.to_string()
                };
                let tip = format!("{label} · Shortcut: {hint}");
                if ui_kit::icon_button(ui, pal, tool_icon(*tool), self.tool == *tool, &tip)
                    .clicked()
                {
                    self.tool = *tool;
                }
            }
            ui.separator();
            let (r, response) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), Sense::click());
            let swatch = Rect::from_center_size(r.center(), egui::vec2(20.0, 20.0));
            if let Some(id) = self.active.as_deref() {
                self.paint_swatch(ui, swatch, id);
            }
            let border = if response.hovered() {
                pal.accent
            } else {
                pal.border
            };
            ui.painter()
                .rect_stroke(swatch, 3, (1.0, border), egui::StrokeKind::Outside);
            let active = self.active.as_deref().map_or("none", short_id);
            if response.on_hover_text(format!("Block: {active}")).clicked() {
                self.picking_active = true;
                self.active_query.clear();
            }
        });
    }

    /// Brush and selection options floating at the top center of the viewport.
    fn options_pill(&mut self, ctx: &egui::Context, rect: Rect, pal: &Palette) {
        let brush = self.tool.uses_brush();
        let select = self.tool == Tool::Select || self.selection.is_some();
        if !brush && !select {
            return;
        }
        let span = pill_span(rect);
        ui_kit::floating(
            ctx,
            "tool_options",
            span.center_top(),
            egui::Align2::CENTER_TOP,
            span,
            pal,
            |ui| {
                // Frame margin and stroke take 14 px of the span.
                ui.set_max_width((span.width() - 14.0).max(0.0));
                // Break the row between widgets, never inside a label.
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                // One block under the other: brush, then the selection rows.
                if brush {
                    ui.horizontal_wrapped(|ui| self.brush_row(ui));
                }
                if select {
                    self.selection_row(ui);
                }
            },
        );
    }

    fn brush_row(&mut self, ui: &mut egui::Ui) {
        let opts = &mut self.tool_options;
        egui::ComboBox::from_label("Brush")
            .selected_text(brush_label(opts.brush.radius))
            .show_ui(ui, |ui| {
                for r in 0..=MAX_RADIUS {
                    ui.selectable_value(&mut opts.brush.radius, r, brush_label(r));
                }
            });
        ui.add_enabled_ui(opts.brush.radius > 0, |ui| {
            ui.selectable_value(&mut opts.brush.shape, BrushShape::Cube, "Cube");
            ui.selectable_value(&mut opts.brush.shape, BrushShape::Sphere, "Sphere");
        });
        ui.separator();
        ui.label("Mirror")
            .on_hover_text("Also edit the mirror image across the middle of the model");
        ui.checkbox(&mut opts.symmetry.x, "X");
        ui.checkbox(&mut opts.symmetry.y, "Y");
        ui.checkbox(&mut opts.symmetry.z, "Z");
    }

    fn selection_row(&mut self, ui: &mut egui::Ui) {
        if self.project.world.is_none() {
            return;
        }
        let Some(mut sel) = self.selection else {
            ui.weak(if self.selecting {
                "Click the opposite corner"
            } else {
                "Click a block for the first corner of the region"
            });
            return;
        };
        let mut edit = None;
        let mut clear = false;
        let mut save_template = false;
        ui.horizontal_wrapped(|ui| {
            for (label, corner) in [("From", &mut sel.a), ("To", &mut sel.b)] {
                ui.label(label);
                for (axis, name) in [(0, "x"), (1, "y"), (2, "z")] {
                    let mut v = corner[axis];
                    if ui.add(egui::DragValue::new(&mut v).prefix(name)).changed() {
                        corner[axis] = v;
                    }
                }
            }
            ui.weak(format!("{} cells", sel.len()));
        });
        ui.horizontal_wrapped(|ui| {
            let (active, grid) = (self.active.clone(), self.project.world.as_ref());
            let Some(grid) = grid else {
                return;
            };
            let block = active.as_deref().map(BlockId::intern);
            if ui
                .add_enabled(block.is_some(), egui::Button::new("Fill"))
                .on_hover_text("Every cell of the region becomes the active block")
                .clicked()
            {
                edit = block.map(|b| fill_selection(sel, b, grid));
            }
            if ui
                .button("Clear")
                .on_hover_text("Every cell of the region becomes air")
                .clicked()
            {
                edit = Some(fill_selection(sel, BlockId::AIR, grid));
            }
            if ui
                .button("Hollow")
                .on_hover_text("Clear the inside, keep the outer shell")
                .clicked()
            {
                edit = Some(hollow_selection(sel, grid));
            }
            let from = self.selected.as_deref().map(BlockId::intern);
            if ui
                .add_enabled(
                    from.is_some() && block.is_some(),
                    egui::Button::new("Replace"),
                )
                .on_hover_text(
                    "In the region, the block selected in Materials becomes the active block",
                )
                .clicked()
            {
                if let (Some(from), Some(to)) = (from, block) {
                    edit = Some(replace_in_selection(sel, from, to, grid));
                }
            }
            if ui.button("Deselect").clicked() {
                clear = true;
            }
        });
        let strings = self.locale.strings();
        ui.horizontal_wrapped(|ui| {
            ui.label(strings.anchor);
            let name = |a: Anchor| match a {
                Anchor::MinCorner => strings.anchor_min,
                _ => strings.anchor_bottom_center,
            };
            egui::ComboBox::from_id_salt("template_anchor")
                .selected_text(name(self.template_anchor))
                .show_ui(ui, |ui| {
                    for a in [Anchor::BottomCenter, Anchor::MinCorner] {
                        ui.selectable_value(&mut self.template_anchor, a, name(a));
                    }
                });
            if ui
                .add_enabled(!self.exporting, egui::Button::new(strings.save_template))
                .on_hover_text(".litematic / .schem")
                .clicked()
            {
                save_template = true;
            }
        });
        self.selection = Some(sel);
        if save_template {
            self.save_template_dialog(sel);
        }
        if clear {
            self.selection = None;
            self.selecting = false;
        }
        if let Some(e) = edit {
            self.apply_edit(e);
        }
    }

    fn apply_edit(&mut self, e: WorldEdit) {
        let cells = self.project.edit(e);
        self.remesh_cells(&cells);
    }

    fn viewport(&mut self, ui: &mut egui::Ui) {
        let pal = self.pal();
        let ctx = ui.ctx().clone();
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        ui.painter().add(ui_kit::gradient_mesh(
            rect,
            pal.viewport_top,
            pal.viewport_bottom,
        ));
        self.banners(&ctx, rect, &pal);
        if self.project.world.is_none() {
            self.empty_state(ui, rect, &pal);
            return;
        }
        // Floating cards and windows sit on layers above the background one.
        let over_ui = ctx
            .pointer_hover_pos()
            .and_then(|p| ctx.layer_id_at(p))
            .is_some_and(|l| l.order != egui::Order::Background);
        let accepts = viewport_accepts_pointer(over_ui);
        if response.dragged_by(egui::PointerButton::Primary) {
            let d = response.drag_delta();
            self.camera.orbit(Vec2::new(d.x, d.y));
        }
        if response.dragged_by(egui::PointerButton::Secondary)
            || response.dragged_by(egui::PointerButton::Middle)
        {
            let d = response.drag_delta();
            self.camera.pan(Vec2::new(d.x, d.y));
        }
        if accepts && response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.camera.zoom(scroll / 50.0);
            }
        }
        let aspect = (rect.width() / rect.height().max(1.0)).max(0.01);
        let view_proj = self.camera.view_proj(aspect);

        let hover = response.hover_pos().filter(|_| accepts).and_then(|pos| {
            let ndc = Vec2::new(
                (pos.x - rect.min.x) / rect.width() * 2.0 - 1.0,
                1.0 - (pos.y - rect.min.y) / rect.height() * 2.0,
            );
            let (origin, dir) = self.camera.ray(ndc, aspect);
            let world = self.project.world.as_ref()?;
            pick(world, world.bounds()?, origin, dir)
        });
        if response.clicked() && self.tool != Tool::Orbit {
            if let Some(hit) = hover {
                self.use_tool(hit);
            }
        }

        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            SceneCallback {
                view_proj,
                highlight: self.highlight,
                show_overlay: self.show_original,
            },
        ));
        if let Some(hit) = hover {
            let (center, symmetry) = (self.project.mirror_center, self.tool_options.symmetry);
            for cell in outline_cells(self.tool, hit, center, symmetry) {
                paint_box_outline(
                    ui.painter(),
                    rect,
                    view_proj,
                    cell,
                    cell,
                    self.pal().hover_outline,
                );
            }
        }
        if let Some(sel) = self.selection {
            paint_box_outline(
                ui.painter(),
                rect,
                view_proj,
                sel.min(),
                sel.max(),
                self.pal().selection,
            );
        }
        self.tool_rail(&ctx, rect, &pal);
        self.options_pill(&ctx, rect, &pal);
    }

    fn use_tool(&mut self, hit: Hit) {
        if self.tool == Tool::Select {
            if self.selecting {
                if let Some(sel) = self.selection.as_mut() {
                    sel.b = hit.cell;
                }
            } else {
                self.selection = Some(Selection {
                    a: hit.cell,
                    b: hit.cell,
                });
            }
            self.selecting = !self.selecting;
            return;
        }
        let Some(world) = self.project.world.as_ref() else {
            return;
        };
        let active = self.active.as_deref().map_or(BlockId::AIR, BlockId::intern);
        let center = self.project.mirror_center;
        match apply_tool(self.tool, hit, active, world, &self.tool_options, center) {
            ToolAction::Nothing => {}
            ToolAction::Edit(e) => {
                let cells = self.project.edit(e);
                self.remesh_cells(&cells);
            }
            ToolAction::SetActive(b) => {
                if !b.is_air() {
                    self.active = Some(b.name().to_string());
                }
            }
        }
    }

    fn active_picker(&mut self, ctx: &egui::Context) {
        if !self.picking_active {
            return;
        }
        let Some(table) = self.project.table.clone() else {
            return;
        };
        let mut open = true;
        let mut chosen = None;
        egui::Window::new("Choose a block")
            .open(&mut open)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.text_edit_singleline(&mut self.active_query)
                    .request_focus();
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for id in search_blocks(&table, &self.active_query) {
                            if ui.selectable_label(false, short_id(id)).clicked() {
                                chosen = Some(id.to_string());
                            }
                        }
                    });
            });
        if let Some(id) = chosen {
            self.active = Some(id);
            open = false;
        }
        self.picking_active = open;
    }

    fn warnings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_warnings;
        egui::Window::new("Warnings")
            .open(&mut open)
            .collapsible(false)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for w in &self.project.warnings {
                        ui.label(w.to_string());
                    }
                    for n in &self.project.notices {
                        ui.label(n);
                    }
                });
            });
        self.show_warnings = open;
    }

    /// Asks before closing the window while edits are not exported.
    fn guard_close(&mut self, ctx: &egui::Context) {
        let requested = ctx.input(|i| i.viewport().close_requested());
        if requested && self.project.unsaved && !self.quit_confirmed {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.asking_to_quit = true;
        }
        if !self.asking_to_quit {
            return;
        }
        let s = self.locale.strings();
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("confirm-quit")).show(ctx, |ui| {
            ui.heading(s.quit_title);
            ui.label(s.quit_prompt);
            ui.horizontal(|ui| {
                if ui.button(s.quit).clicked() {
                    choice = Some(true);
                }
                if ui.button(s.cancel).clicked() {
                    choice = Some(false);
                }
            });
        });
        match choice {
            Some(true) => {
                self.asking_to_quit = false;
                self.quit_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(false) => self.asking_to_quit = false,
            None => {}
        }
    }

    fn confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(confirm) = &self.confirm else {
            return;
        };
        let edits = confirm.edits;
        let opening = confirm.then.is_some();
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("confirm-discard")).show(ctx, |ui| {
            ui.heading("Discard edits?");
            let noun = if edits == 1 { "edit" } else { "edits" };
            let what = if opening {
                "Opening another project"
            } else {
                "Changing the size"
            };
            ui.label(format!("{what} discards {edits} {noun}."));
            ui.horizontal(|ui| {
                if ui.button("Discard").clicked() {
                    choice = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(false);
                }
            });
        });
        match choice {
            Some(true) => match self.confirm.take().and_then(|c| c.then) {
                Some(path) => self.open_project(path, true),
                None => self.request_convert(true),
            },
            Some(false) => {
                let was_opening = self.confirm.take().is_some_and(|c| c.then.is_some());
                if !was_opening {
                    (self.project.path, self.project.model) = self.committed.clone();
                    self.sync_size_widgets();
                }
            }
            None => {}
        }
    }

    fn dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if let Some(path) = dropped.into_iter().next().map(|f| f.path().to_path_buf()) {
            self.open(path);
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let open = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::O);
        let export = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::E);
        if ctx.input_mut(|i| i.consume_shortcut(&open)) {
            self.pick_model();
        }
        let save = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::S);
        if ctx.input_mut(|i| i.consume_shortcut(&save)) {
            self.save_project(false);
        }
        if ctx.input_mut(|i| i.consume_shortcut(&export))
            && self.project.world.is_some()
            && !self.exporting
        {
            self.export_dialog();
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F)) {
            self.frame();
        }
        let keys = [
            (egui::Key::Escape, Tool::Orbit),
            (egui::Key::Num1, Tool::Place),
            (egui::Key::Num2, Tool::Remove),
            (egui::Key::Num3, Tool::Paint),
            (egui::Key::Num4, Tool::Eyedropper),
            (egui::Key::Num5, Tool::Select),
        ];
        for (key, tool) in keys {
            if ctx.input(|i| i.key_pressed(key)) {
                self.tool = tool;
            }
        }
        let undo = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Z);
        let redo = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Y);
        let redo_shift = egui::KeyboardShortcut::new(
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            egui::Key::Z,
        );
        // Most specific first: Ctrl+Shift+Z must not be read as Ctrl+Z.
        if ctx.input_mut(|i| i.consume_shortcut(&redo_shift) || i.consume_shortcut(&redo)) {
            self.redo();
        } else if ctx.input_mut(|i| i.consume_shortcut(&undo)) {
            self.undo();
        }
    }
}

impl eframe::App for CanteraApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, STORAGE_KEY, &self.settings());
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.applied_theme != Some(self.theme) {
            theme::apply(&ctx, self.theme);
            self.applied_theme = Some(self.theme);
        }
        self.frame_overlay(&ctx);
        let settings = self.settings();
        if self.autosave.changed(&settings) {
            if let Some(storage) = frame.storage_mut() {
                eframe::set_value(storage, STORAGE_KEY, &settings);
                // Writes on eframe's own thread; a crash right after keeps it.
                storage.flush();
            }
        }
        self.handle_events(&ctx);
        self.project.refresh_counts();
        self.dropped_files(&ctx);
        self.shortcuts(&ctx);

        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        if self.script_session.is_some() {
            self.script_panel(ui);
        }
        egui::Panel::left("conversion")
            .resizable(true)
            .default_size(260.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.conversion_panel(ui))
            });
        egui::Panel::right("materials")
            .resizable(true)
            .default_size(260.0)
            .show(ui, |ui| self.materials_panel(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.viewport(ui));

        self.warnings_window(&ctx);
        self.replace_window(&ctx);
        self.active_picker(&ctx);
        self.settings_window(&ctx);
        self.first_run_window(&ctx);
        self.confirm_modal(&ctx);
        self.guard_close(&ctx);
    }
}

impl CanteraApp {
    fn frame_overlay(&mut self, ctx: &egui::Context) {
        let Some(stats) = &mut self.fps else { return };
        stats.push(ctx.input(|i| i.unstable_dt));
        // Continuous repaint so the mean reflects rendering cost, not idle time.
        ctx.request_repaint();
        if let Some(ms) = stats.mean_ms() {
            // Also to stderr, so a measurement run can be logged to a file.
            if ctx.cumulative_frame_nr().is_multiple_of(120) {
                eprintln!("frame {ms:.3} ms");
            }
            let pos = ctx.content_rect().right_top() + egui::vec2(-8.0, 32.0);
            ctx.debug_painter().text(
                pos,
                egui::Align2::RIGHT_TOP,
                format!("{ms:.2} ms"),
                egui::FontId::monospace(12.0),
                Color32::WHITE,
            );
        }
    }
}

/// Phosphor glyph for a tool in the floating rail.
/// Where the options pill may sit: the viewport right of the tool rail,
/// minus a margin on each side.
fn pill_span(rect: Rect) -> Rect {
    let min = egui::pos2(rect.left() + 68.0, rect.top() + 12.0);
    let max = egui::pos2(rect.right() - 12.0, rect.bottom() - 12.0);
    Rect::from_min_max(min, max.max(min))
}

/// One Materials row: swatch, then the name (wrapping down, never widening
/// the panel) with the count under it. Returns the name's response.
fn material_row(
    ui: &mut egui::Ui,
    id: &str,
    count: u64,
    selected: bool,
    swatch: impl FnOnce(&mut egui::Ui, Rect),
) -> egui::Response {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::hover());
        swatch(ui, rect);
        ui.vertical(|ui| {
            let name = ui
                .add(egui::Button::selectable(selected, short_id(id)).wrap())
                .on_hover_text(id);
            ui.weak(format_count(count));
            name
        })
        .inner
    })
    .inner
}

fn tool_icon(tool: Tool) -> &'static str {
    use egui_phosphor::regular as icon;
    match tool {
        Tool::Orbit => icon::ARROWS_CLOCKWISE,
        Tool::Place => icon::CUBE,
        Tool::Remove => icon::ERASER,
        Tool::Paint => icon::PAINT_BRUSH,
        Tool::Eyedropper => icon::EYEDROPPER,
        Tool::Select => icon::SELECTION,
    }
}

/// Every block name interned so far, indexed by `BlockId::index`.
fn interned_names() -> Vec<std::sync::Arc<str>> {
    (0..)
        .map_while(BlockId::from_index)
        .map(BlockId::name)
        .collect()
}

/// Looks at the whole world, or at a small empty space when there is none.
fn framing(world: Option<&EditedWorld>) -> OrbitCamera {
    let Some(b) = world.and_then(EditedWorld::bounds) else {
        return OrbitCamera::framing(UVec3::ONE);
    };
    let mut camera = OrbitCamera::framing((b.max - b.min + IVec3::ONE).as_uvec3());
    camera.target += b.min.as_vec3();
    camera
}

fn brush_label(radius: u32) -> String {
    let n = radius * 2 + 1;
    format!("{n}×{n}×{n}")
}

/// Draws the 12 edges of the box of cells from `lo` to `hi` (both
/// included) over the viewport.
fn paint_box_outline(
    painter: &egui::Painter,
    rect: Rect,
    view_proj: Mat4,
    lo: IVec3,
    hi: IVec3,
    color: Color32,
) {
    let to_screen = |p: Vec3| {
        let clip = view_proj * p.extend(1.0);
        (clip.w > 0.0).then(|| {
            let ndc = clip.truncate() / clip.w;
            egui::pos2(
                rect.min.x + (ndc.x + 1.0) / 2.0 * rect.width(),
                rect.min.y + (1.0 - ndc.y) / 2.0 * rect.height(),
            )
        })
    };
    let (base, span) = (lo.as_vec3(), (hi - lo + IVec3::ONE).as_vec3());
    let corner = |i: u32| {
        base + span * Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32)
    };
    let stroke = egui::Stroke::new(2.0, color);
    for a in 0..8u32 {
        for bit in [1u32, 2, 4] {
            let b = a | bit;
            if b == a {
                continue;
            }
            if let (Some(p), Some(q)) = (to_screen(corner(a)), to_screen(corner(b))) {
                painter.line_segment([p, q], stroke);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn material_row_fits_a_narrow_panel() {
        // Long names wrap down instead of widening the Materials panel.
        let ctx = egui::Context::default();
        let id = "minecraft:polished_blackstone_brick_stairs[facing=north,half=top]";
        let mut width = 0.0;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(150.0, 400.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                super::material_row(ui, id, 123_456, false, |_, _| {});
                width = ui.min_rect().width();
            });
        });
        out.textures_delta.clear();
        assert!(width <= 150.0, "{width}");
    }

    #[test]
    fn pill_span_stays_in_viewport_right_of_rail() {
        for width in [160.0, 240.0, 900.0] {
            let rect = Rect::from_min_size(egui::pos2(270.0, 40.0), egui::vec2(width, 500.0));
            let span = super::pill_span(rect);
            assert!(span.left() >= rect.left() + 68.0, "{width}: overlaps rail");
            assert!(
                span.right() <= rect.right() - 12.0,
                "{width}: past right edge"
            );
            assert_eq!(span.top(), rect.top() + 12.0);
        }
    }

    use super::*;

    #[test]
    fn every_tool_has_a_distinct_icon() {
        let icons: Vec<_> = Tool::ALL.iter().map(|(t, _)| tool_icon(*t)).collect();
        assert!(icons.iter().all(|i| !i.is_empty()));
        let unique: std::collections::HashSet<_> = icons.iter().collect();
        assert_eq!(unique.len(), Tool::ALL.len());
    }
}
