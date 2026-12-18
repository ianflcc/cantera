//! The window: menus, panels, viewport and dialogs. Domain logic lives in
//! `state`, `jobs` and `view`; this file only wires them to egui.

use crate::frame_stats::FrameStats;
use crate::i18n::Locale;
use crate::jobs::{Debouncer, Event, Job, Output, TextureRequests, Worker};
use crate::panels::agent::{console_path, console_source, AgentPanel};
use crate::panels::check::CheckPanel;
use crate::panels::entity::EntityDialog;
use crate::panels::inspect::InspectPanel;
use crate::panels::paste::{PasteDialog, PasteTarget};
use crate::panels::render_dialog::RenderDialog;
use crate::panels::road::RoadParams;
use crate::panels::shapes::ShapeDialog;
use crate::panels::terrain::{TerrainDialog, TerrainOp};
use crate::panels::world_tools::{connect_edit, Stats, WeatherDialog};
use crate::project_file::{self, Source};
use crate::script::{
    pool::{Pool, PythonSpawner},
    watch::{WatchEvent, Watcher, DEBOUNCE as WATCH_DEBOUNCE, MTIME_POLL as WATCH_POLL},
    ScriptApplied, ScriptSession,
};
use crate::settings::{
    default_minecraft_dirs, find_jars_last_played_first, game_version, push_recent_project,
    Autosave, JarCandidate, MaterialViewMode, QuantityUnit, RecentProject, Settings, ToolbarConfig,
    STORAGE_KEY,
};
use crate::state::{error_message, Applied, Project};
use crate::theme::{self, AccentPreset, AppearanceConfig, Density, Palette, ThemeMode};
use crate::tools::{
    apply_tool, bresenham_3d, brush_footprint, brush_targets, flood_fill_edit, Anchor, Selection,
    StrokeSession, Tool, ToolAction, ToolOptions, MAX_RADIUS,
};
use crate::ui::catalog::CatalogState;
use crate::ui::hud::CursorHud;
use crate::ui::photo_studio::PhotoStudio;
use crate::ui_kit;
use crate::view::atlas::{
    block_keys, block_tiles, flat_tile, model_keys, model_tiles, Atlas, Sprites,
};
use crate::view::camera::{CameraRig, NavMode, OrbitCamera};
use crate::view::mesher::Voxels;
use crate::view::mesher::{
    block_models, dirty_chunks, lod_level, mesh_all, mesh_chunk_lod, mesh_keys, remesh_is_big,
    Quad, Shaped, SIDE,
};
use crate::view::pick::{neighbor, Hit};
use crate::view::render::{
    cube_model_vertices_lit, model_vertices_lit, quad_vertices_lit, AtmosphereParams,
    AtmospherePreset, BrushPreview, SceneResources, Vertex, NO_HIGHLIGHT,
};
use crate::view::shape::texture_sources;
use crate::workspaces::{self, PanelLayout, WorkspacePreset, ZenState};
use crate::world_ops;
use cantera_core::model::BakedModel;
use cantera_core::{
    python::find_python, version, BlockFaces, BlockTable, ModelParams, SizeSpec, Stage,
};
use cantera_world::{BlockId, EditedWorld, IBox, World, WorldEdit};
use eframe::egui::{self};
use eframe::egui_wgpu;
use glam::{IVec3, UVec3, Vec3};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

pub(crate) const DEBOUNCE: Duration = Duration::from_millis(200);
pub(crate) const GRAY: [u8; 3] = [128, 128, 128];
pub(crate) const MODEL_EXTENSIONS: [&str; 4] = ["glb", "gltf", "obj", "stl"];
pub(crate) const SCHEMATIC_EXTENSIONS: [&str; 2] = ["schem", "litematic"];
pub(crate) const OPEN_EXTENSIONS: [&str; 8] = [
    "glb",
    "gltf",
    "obj",
    "stl",
    "schem",
    "litematic",
    "py",
    project_file::EXTENSION,
];

pub(crate) fn is_script(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("py"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BottomTab {
    Output,
    Errors,
    Review,
    Inspect,
    Console,
}

impl BottomTab {
    pub(crate) fn needs_script(self) -> bool {
        matches!(self, BottomTab::Output | BottomTab::Errors)
    }
}

pub(crate) fn is_schematic(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        SCHEMATIC_EXTENSIONS
            .iter()
            .any(|s| e.eq_ignore_ascii_case(s))
    })
}

pub(crate) fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(project_file::EXTENSION))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SizeMode {
    Size,
    Height,
    Scale,
}

/// A conversion (or a project to open) waiting for the user to accept
/// losing edits.
pub(crate) struct Confirm {
    pub(crate) edits: usize,
    /// The project file to open once accepted; `None` for a conversion.
    pub(crate) then: Option<PathBuf>,
}

pub(crate) struct Meshed {
    gen: u64,
    chunks: HashMap<IVec3, Vec<Quad>>,
}

pub(crate) struct LodMeshed {
    gen: u64,
    items: Vec<(IVec3, u32, Vec<Quad>)>,
}

pub struct CanteraApp {
    pub(crate) ctx: egui::Context,
    pub(crate) project: Project,
    pub(crate) worker: Worker,
    pub(crate) convert_gen: u64,
    pub(crate) assets_gen: u64,
    pub(crate) colors_gen: u64,
    pub(crate) export_gen: u64,
    pub(crate) exporting: bool,
    pub(crate) export_hub_open: bool,
    pub(crate) recent_projects: Vec<RecentProject>,
    pub(crate) template_anchor: Anchor,
    pub(crate) save_gen: u64,
    pub(crate) saving: bool,
    /// Where the project was last saved or opened from.
    pub(crate) project_path: Option<PathBuf>,
    /// A full re-mesh is running; edits wait for it instead of racing it.
    pub(crate) meshing: bool,
    pub(crate) debounce: Debouncer<()>,
    /// Path and model of the last submitted conversion (to undo a refused change).
    pub(crate) committed: (Option<PathBuf>, ModelParams),
    pub(crate) confirm: Option<Confirm>,
    pub(crate) camera: OrbitCamera,
    pub(crate) camera_rig: CameraRig,
    pub(crate) render: Option<egui_wgpu::RenderState>,
    pub(crate) faces: HashMap<String, Option<BlockFaces>>,
    pub(crate) texture_requests: TextureRequests,
    pub(crate) atlas: Option<Atlas>,
    pub(crate) atlas_texture: Option<egui::TextureHandle>,
    /// Atlas UVs of each face, per block ref of the edited grid.
    pub(crate) uvs: Vec<[[f32; 4]; 6]>,
    /// Textures of client models, by model texture name.
    pub(crate) sprites: Sprites,
    /// Client model per block ref; what [`Quad::Free`] indexes.
    pub(crate) models: Vec<Option<Arc<BakedModel>>>,
    /// Atlas UVs of each client-model quad, per block ref.
    pub(crate) free_uvs: Vec<Vec<[f32; 4]>>,
    pub(crate) chunks: HashMap<IVec3, Vec<Quad>>,
    pub(crate) chunk_lod: HashMap<IVec3, u32>,
    pub(crate) lod_cache: HashMap<(IVec3, u32), Vec<Quad>>,
    pub(crate) lod_pending: HashSet<(IVec3, u32)>,
    pub(crate) lod_tx: Sender<LodMeshed>,
    pub(crate) lod_rx: Receiver<LodMeshed>,
    pub(crate) mesh_gen: u64,
    pub(crate) mesh_tx: Sender<Meshed>,
    pub(crate) mesh_rx: Receiver<Meshed>,
    pub(crate) progress: Option<(Stage, u64, u64)>,
    pub(crate) busy: bool,
    pub(crate) preview_limited: bool,
    pub(crate) show_warnings: bool,
    pub(crate) highlight: u32,
    pub(crate) hover_highlight_block: Option<u32>,
    pub(crate) xray_solo_block: Option<u32>,
    pub(crate) held_xray_block: Option<u32>,
    pub(crate) diagnostic_hover: Option<IVec3>,
    pub(crate) blueprint: crate::ui::blueprint::Blueprint,
    pub(crate) cutaway: crate::ui::overlays::Cutaway,
    pub(crate) weather_map: crate::ui::terrain_map::TerrainMap,
    pub(crate) terrain_preview_visible: bool,
    pub(crate) ao_enabled: bool,
    pub(crate) atmosphere: AtmospherePreset,
    pub(crate) atmosphere_from: AtmosphereParams,
    pub(crate) atmosphere_to: AtmosphereParams,
    pub(crate) atmosphere_t: f32,
    pub(crate) bloom_enabled: bool,
    pub(crate) selected: Option<String>,
    /// Draw the original model over the blocks.
    pub(crate) comparison_mode: ComparisonMode,
    pub(crate) original_opacity: f32,
    pub(crate) split_x: f32,
    pub(crate) show_dimensions: bool,
    pub(crate) viewport_bounds: Option<(u64, Option<IBox>)>,
    pub(crate) tool: Tool,
    pub(crate) tool_options: ToolOptions,
    pub(crate) selection: Option<Selection>,
    /// The first corner is set; the next Select click sets the second.
    pub(crate) selecting: bool,
    pub(crate) transform_selection: bool,
    pub(crate) viewport_edit: crate::ui::overlays::ViewportEdit,
    pub(crate) active: Option<String>,
    pub(crate) catalog: CatalogState,
    pub(crate) favorite_blocks: Vec<String>,
    pub(crate) recent_blocks: Vec<String>,
    pub(crate) eyedropper_field: Option<String>,
    pub(crate) thumbs: crate::thumbs::Thumbs,
    pub(crate) materials_query: String,
    pub(crate) material_view_mode: MaterialViewMode,
    pub(crate) swatch_size: f32,
    pub(crate) quantity_unit: QuantityUnit,
    pub(crate) group_by_family: bool,
    pub(crate) checklist_mode: bool,
    pub(crate) toolbar: ToolbarConfig,
    pub(crate) console_font_size: f32,
    pub(crate) docked_console: bool,
    pub(crate) palette_open: bool,
    pub(crate) palette_query: String,
    pub(crate) palette_selected: usize,
    pub(crate) palette_index: Option<(Locale, crate::command_palette::CommandPalette)>,
    pub(crate) toasts: crate::toasts::ToastQueue,
    pub(crate) pie_menu: crate::ui::pie_menu::PieMenu,
    pub(crate) live_flash: Option<(f64, Vec<IVec3>)>,
    pub(crate) cursor_hud: CursorHud,
    pub(crate) brush_preview: BrushPreview,
    pub(crate) brush_guide: Option<BrushGuide>,
    pub(crate) brush_size_until: f64,
    pub(crate) stroke: Option<ActiveStroke>,
    pub(crate) line_anchor: Option<(Tool, IVec3)>,
    pub(crate) fill_flash: Option<FillFlash>,
    pub(crate) jars: Vec<PathBuf>,
    pub(crate) packs: Vec<PathBuf>,
    /// Version of the first jar: the default export version.
    pub(crate) game: Option<&'static version::McVersion>,
    pub(crate) last_dir: Option<PathBuf>,
    pub(crate) first_run_done: bool,
    pub(crate) locale: Locale,
    pub(crate) theme: ThemeMode,
    pub(crate) accent: AccentPreset,
    pub(crate) card_opacity: f32,
    pub(crate) ui_scale: f32,
    pub(crate) density: Density,
    /// The appearance config currently installed; `apply_appearance` runs only when it differs.
    pub(crate) applied_appearance: Option<AppearanceConfig>,
    /// Frame-time overlay, on when `CANTERA_FPS` is set.
    pub(crate) fps: Option<FrameStats>,
    pub(crate) autosave: Autosave,
    pub(crate) first_run: Option<Vec<(JarCandidate, bool)>>,
    pub(crate) show_settings: bool,
    pub(crate) settings_error: Option<String>,
    pub(crate) building_colors: bool,
    pub(crate) asking_to_quit: bool,
    pub(crate) quit_confirmed: bool,
    pub(crate) size_mode: SizeMode,
    pub(crate) size_value: u32,
    pub(crate) scale_value: f32,
    pub(crate) interior_text: String,
    pub(crate) block_text: String,
    /// Optional explicit Python interpreter for scripts.
    pub(crate) python: Option<PathBuf>,
    pub(crate) script_session: Option<ScriptSession>,
    pub(crate) script_pool: Option<Pool>,
    pub(crate) script_watcher: Option<Watcher>,
    pub(crate) workspace: WorkspacePreset,
    pub(crate) layout: PanelLayout,
    pub(crate) zen: ZenState,
    pub(crate) bottom_tab: BottomTab,
    pub(crate) check: CheckPanel,
    pub(crate) check_gen: u64,
    pub(crate) checking: bool,
    pub(crate) picture: RenderDialog,
    pub(crate) photo_studio: PhotoStudio,
    pub(crate) render_gen: u64,
    pub(crate) rendering: bool,
    /// One line in the status bar about the last finished action.
    pub(crate) status_note: Option<String>,
    pub(crate) weather: WeatherDialog,
    pub(crate) entity_dialog: Option<EntityDialog>,
    pub(crate) banner_preview: crate::panels::banner_preview::BannerPreviewCache,
    pub(crate) stats: Option<Stats>,
    pub(crate) shape: Option<ShapeDialog>,
    pub(crate) agent: AgentPanel,
    pub(crate) terrain: Option<TerrainDialog>,
    pub(crate) terrain_gen: u64,
    /// A terrain, road or paste job is running.
    pub(crate) shaping: bool,
    pub(crate) road: RoadParams,
    /// Cells the *Path* tool clicked, in order.
    pub(crate) path_points: Vec<IVec3>,
    pub(crate) road_error: Option<String>,
    pub(crate) road_gen: u64,
    pub(crate) paste: PasteDialog,
    pub(crate) paste_gen: u64,
    pub(crate) inspect: InspectPanel,
    /// Cell under the cursor the last time the pointer was on the build.
    pub(crate) last_hover: Option<IVec3>,
    pub(crate) script_first_frame: bool,
    /// The local server `cantera.mcp` connects to; `None` when it could
    /// not start.
    pub(crate) live: Option<crate::live::Live>,
    /// The project revision whose hand edits `live` was last told about.
    pub(crate) live_edits_rev: Option<u64>,
    /// Pending `(reload_at, script_ms)` for `CANTERA_GUI_TIMING=1` logging on
    /// the frame right after GPU upload completes.
    pub(crate) pending_timing: Option<(SystemTime, f64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComparisonMode {
    Off,
    Opacity,
    Split,
}

pub(crate) struct ActiveStroke {
    pub(crate) edit: StrokeSession,
    pub(crate) first: Hit,
    /// Stable picking surface while the stroke adds or removes blocks.
    pub(crate) surface: EditedWorld,
    pub(crate) previous: Option<IVec3>,
    pub(crate) planar: bool,
}

pub(crate) struct FillFlash {
    pub(crate) start: f64,
    pub(crate) cells: Vec<(IVec3, f32)>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct BrushGuide {
    pub(crate) from: Option<IVec3>,
    pub(crate) at: IVec3,
    pub(crate) wall: bool,
    pub(crate) options: ToolOptions,
    pub(crate) mirror_center: Vec3,
}

impl BrushGuide {
    pub(crate) fn length(self) -> Option<i64> {
        let delta = (self.at.as_i64vec3() - self.from?.as_i64vec3()).abs();
        Some(
            1 + if self.wall {
                delta.x.max(delta.z)
            } else {
                delta.max_element()
            },
        )
    }

    pub(crate) fn cells(self) -> Vec<IVec3> {
        let from = self.from.unwrap_or(self.at);
        if self.wall {
            let bottom = from.y.min(self.at.y);
            let top = from.y.max(self.at.y);
            let base = bresenham_3d(from.with_y(bottom), self.at.with_y(bottom));
            let cells = base.flat_map(|p| (bottom..=top).map(move |y| p.with_y(y)));
            brush_footprint(cells, self.options, self.mirror_center)
        } else {
            brush_footprint(
                bresenham_3d(from, self.at),
                self.options,
                self.mirror_center,
            )
        }
    }
}

pub(crate) fn stage_label(stage: Stage, s: &crate::i18n::Strings) -> &'static str {
    match stage {
        Stage::Load => s.stage_load,
        Stage::Sample => s.stage_sample,
        Stage::Fill => s.stage_fill,
        Stage::Match => s.stage_match,
        Stage::Export => s.stage_export,
    }
}

/// The textures of a block, from itself or the full block it is made of,
/// and the flat color to fall back to.
pub(crate) fn resolve<'a>(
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

pub(crate) fn short_id(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Starts the live link unless `CANTERA_NO_LIVE` is set; a failure is
/// only a missing feature, so it is not an error.
pub(crate) fn start_live(ctx: &egui::Context) -> Option<crate::live::Live> {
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
            export_hub_open: false,
            recent_projects: settings.recent_projects.clone(),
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
            camera_rig: CameraRig::from_camera(OrbitCamera::framing(UVec3::splat(16))),
            render,
            faces: HashMap::new(),
            texture_requests: TextureRequests::default(),
            atlas: None,
            atlas_texture: None,
            uvs: Vec::new(),
            sprites: Sprites::new(),
            models: Vec::new(),
            free_uvs: Vec::new(),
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
            hover_highlight_block: None,
            xray_solo_block: None,
            held_xray_block: None,
            diagnostic_hover: None,
            blueprint: Default::default(),
            cutaway: Default::default(),
            weather_map: Default::default(),
            terrain_preview_visible: false,
            ao_enabled: true,
            atmosphere: AtmospherePreset::default(),
            atmosphere_from: AtmosphereParams::from_preset(AtmospherePreset::default()),
            atmosphere_to: AtmosphereParams::from_preset(AtmospherePreset::default()),
            atmosphere_t: 1.0,
            bloom_enabled: true,
            selected: None,
            comparison_mode: ComparisonMode::Off,
            original_opacity: 40.0,
            split_x: 0.5,
            show_dimensions: false,
            viewport_bounds: None,
            tool: Tool::Orbit,
            tool_options: ToolOptions::default(),
            selection: None,
            selecting: false,
            transform_selection: false,
            viewport_edit: Default::default(),
            active: None,
            catalog: CatalogState::default(),
            favorite_blocks: settings.favorite_blocks.clone(),
            recent_blocks: settings.recent_blocks.clone(),
            eyedropper_field: None,
            thumbs: crate::thumbs::Thumbs::default(),
            materials_query: String::new(),
            material_view_mode: settings.material_view_mode,
            swatch_size: settings.swatch_size.clamp(20.0, 72.0),
            quantity_unit: settings.quantity_unit,
            group_by_family: false,
            checklist_mode: false,
            toolbar: settings.toolbar,
            console_font_size: crate::ui::toolbar::clamp_console_font_size(
                settings.console_font_size,
            ),
            docked_console: settings.docked_console,
            palette_open: false,
            palette_query: String::new(),
            palette_selected: 0,
            palette_index: None,
            toasts: crate::toasts::ToastQueue::default(),
            pie_menu: crate::ui::pie_menu::PieMenu::default(),
            live_flash: None,
            cursor_hud: CursorHud::default(),
            brush_preview: BrushPreview::default(),
            brush_guide: None,
            brush_size_until: 0.0,
            stroke: None,
            line_anchor: None,
            fill_flash: None,
            jars: settings.jars.clone(),
            packs: settings.packs.clone(),
            game: game_version(&settings.jars),
            last_dir: settings.last_dir.clone(),
            first_run_done: settings.first_run_done,
            locale: settings.locale,
            theme: settings.theme,
            accent: settings.accent,
            card_opacity: settings.card_opacity.clamp(0.88, 0.96),
            ui_scale: theme::clamp_scale(settings.ui_scale),
            density: settings.density,
            applied_appearance: None,
            fps: std::env::var_os("CANTERA_FPS").map(|_| FrameStats::with_logging(120)),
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
            workspace: settings.workspace,
            layout: settings.layout,
            zen: ZenState::default(),
            bottom_tab: BottomTab::Output,
            check: CheckPanel::default(),
            check_gen: 0,
            checking: false,
            picture: RenderDialog::default(),
            photo_studio: PhotoStudio::default(),
            render_gen: 0,
            rendering: false,
            status_note: None,
            weather: WeatherDialog::default(),
            entity_dialog: None,
            banner_preview: Default::default(),
            stats: None,
            shape: None,
            agent: AgentPanel::default(),
            terrain: None,
            terrain_gen: 0,
            shaping: false,
            road: RoadParams::default(),
            path_points: Vec::new(),
            road_error: None,
            road_gen: 0,
            paste: PasteDialog::default(),
            paste_gen: 0,
            inspect: InspectPanel::default(),
            last_hover: None,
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

    pub(crate) fn load_textures(&mut self) {
        let game = game_version(&self.jars);
        if game != self.game {
            self.game = game;
            if self.project.grid.mc_version.is_none() {
                self.request_convert(false);
            }
        }
        self.faces.clear();
        self.sprites.clear();
        if self.jars.is_empty() {
            cantera_core::catalog::install(cantera_core::catalog::BlockCatalog::bundled());
        }
        self.texture_requests.reset();
        self.request_textures();
    }

    /// Loads the textures of every block of the table and of the grid that
    /// were not loaded yet (a custom table or an edit can bring new ones).
    pub(crate) fn request_textures(&mut self) {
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
            .chain(names.iter().map(|n| n.to_string()))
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
    pub(crate) fn request_convert(&mut self, confirmed: bool) {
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

    pub(crate) fn record_recent(&mut self, path: &Path) {
        let dims = self
            .project
            .world
            .as_ref()
            .and_then(EditedWorld::bounds)
            .map(|b| {
                let s = b.max - b.min + IVec3::ONE;
                [s.x as u32, s.y as u32, s.z as u32]
            })
            .unwrap_or([0, 0, 0]);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("3D")
            .to_ascii_uppercase();
        let secs = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        push_recent_project(
            &mut self.recent_projects,
            RecentProject {
                path: path.to_path_buf(),
                kind_badge: ext,
                dims,
                blocks: self.project.total,
                saved_epoch_secs: secs,
                thumb_png: None,
            },
        );
    }

    pub(crate) fn open(&mut self, path: PathBuf) {
        self.record_recent(&path);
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

    pub(crate) fn close_script(&mut self) {
        if let (Some(sess), Some(pool)) = (&mut self.script_session, &mut self.script_pool) {
            sess.cancel_run(pool);
        }
        self.script_session = None;
        self.script_pool = None;
        self.script_watcher = None;
        self.pending_timing = None;
    }

    pub(crate) fn open_script(&mut self, path: PathBuf) {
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
        self.layout.bottom_open = true;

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
                self.bottom_tab = BottomTab::Output;
            }
            Err(msg) => {
                sess.status_error = Some(msg.clone());
                sess.push_log(msg, true);
                self.bottom_tab = BottomTab::Errors;
            }
        }
        self.script_session = Some(sess);
    }

    /// Replaces everything with a saved project, asking first when there
    /// are edits that were not saved.
    pub(crate) fn open_project(&mut self, path: PathBuf, confirmed: bool) {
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
                    self.active = file.active.clone();
                    self.selected = None;
                    self.project_path = Some(path);
                    self.open_script(script_path.clone());
                    self.project.restore_script_project(&file);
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
    pub(crate) fn save_project(&mut self, ask: bool) {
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

    pub(crate) fn handle_events(&mut self, ctx: &egui::Context) {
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
                    Ok(Output::Textures(faces, sprites, catalog)) => {
                        if gen != self.assets_gen || self.jars.is_empty() {
                            continue;
                        }
                        cantera_core::catalog::install(catalog);
                        self.texture_requests
                            .received(faces.iter().map(|(id, _)| id.as_str()));
                        self.faces.extend(faces);
                        self.sprites.extend(sprites);
                        let before = self.models.clone();
                        self.rebuild_atlas(ctx);
                        let changed = before.len() != self.models.len()
                            || before.iter().zip(&self.models).any(|(a, b)| match (a, b) {
                                (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                                (None, None) => false,
                                _ => true,
                            });
                        if changed {
                            // The jar's client models just arrived.
                            self.remesh_all();
                        } else {
                            self.upload_all();
                        }
                    }
                    Ok(Output::ColorsBuilt(path)) => self.colors_built(path),
                    Ok(Output::Exported { revision, path }) => {
                        self.exporting = false;
                        self.project.exported(revision);
                        let s = self.locale.strings();
                        self.toasts.push(
                            crate::toasts::Severity::Success,
                            format!("{} {}", s.export, path.display()),
                            Some(crate::toasts::ToastAction::RevealInFolder(path)),
                        );
                    }
                    Ok(Output::TemplateSaved(path)) => {
                        self.exporting = false;
                        let s = self.locale.strings();
                        self.toasts.push(
                            crate::toasts::Severity::Success,
                            format!("{} {}", s.save_template, path.display()),
                            Some(crate::toasts::ToastAction::RevealInFolder(path)),
                        );
                    }
                    Ok(Output::Rendered(path)) => {
                        self.rendering = false;
                        let s = self.locale.strings();
                        self.status_note = Some(format!("{} {}", s.picture_saved, path.display()));
                        self.toasts.push(
                            crate::toasts::Severity::Success,
                            format!("{} {}", s.picture_saved, path.display()),
                            Some(crate::toasts::ToastAction::OpenFile(path)),
                        );
                    }
                    Ok(Output::PicturePreview(image)) => {
                        if self.photo_studio.is_preview(gen) {
                            self.photo_studio.accept_preview(ctx, Ok(image));
                        }
                    }
                    Ok(Output::PictureCopied) => self.finish_photo_copy(Ok(())),
                    Ok(Output::RoadPreview(mesh)) => {
                        self.viewport_edit.complete_road_preview(gen, mesh);
                    }
                    Ok(Output::Terrain { edit, revision }) => {
                        self.shaping = false;
                        if gen == self.road_gen {
                            self.path_points.clear();
                        }
                        self.terrain_done(ctx, edit, revision);
                    }
                    Ok(Output::Checked(report)) => {
                        self.checking = false;
                        self.check.complete(report, self.project.revision);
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
                        } else if self.photo_studio.is_preview(gen) {
                            self.photo_studio.accept_preview(ctx, Err(e.to_string()));
                        } else if self.photo_studio.is_copy(gen) {
                            self.finish_photo_copy(Err(e.to_string()));
                        } else if gen == self.render_gen {
                            self.rendering = false;
                            self.project.error = error_message(&e);
                        } else if gen == self.check_gen {
                            self.checking = false;
                            self.project.error = error_message(&e);
                        } else if gen == self.terrain_gen {
                            self.shaping = false;
                            if let Some(d) = self.terrain.as_mut() {
                                d.error = error_message(&e);
                            }
                        } else if gen == self.road_gen {
                            self.shaping = false;
                            self.road_error = error_message(&e);
                        } else if gen == self.paste_gen {
                            self.shaping = false;
                            self.paste.error = error_message(&e);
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
                self.rebuild_atlas(ctx);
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
                    if !self.cutaway.active()
                        && self.active_xray().is_none()
                        && lod_level(current, self.camera.eye().distance(center)) == step
                    {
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
    pub(crate) fn remesh_sections(&mut self, dirty: &HashSet<IVec3>) {
        if dirty.is_empty() {
            return;
        }
        let Some(world) = &self.project.world else {
            return;
        };
        let shaped = Shaped::with_version(
            world,
            self.project
                .mc
                .map_or(cantera_core::version::latest().data_version, |v| {
                    v.data_version
                }),
        );
        for (chunk, quads) in mesh_keys(&shaped.with_inspection_faces(), dirty) {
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
        let ctx = self.ctx.clone();
        self.rebuild_atlas(&ctx);
        self.upload_all();
    }

    /// What an agent builds through the live link lands in the window, and
    /// the hand edits are published for it to ask about.
    pub(crate) fn poll_live(&mut self, ctx: &egui::Context) {
        let Some(live) = &self.live else {
            return;
        };
        let deltas = live.take_deltas();
        if !deltas.is_empty() {
            let world = self.project.world.get_or_insert_with(|| {
                cantera_world::EditedWorld::new(Arc::new(cantera_world::World::new()))
            });
            let mut dirty: HashSet<IVec3> = HashSet::new();
            let mut flash_cells: Vec<IVec3> = Vec::new();
            let mut applied = false;
            for d in &deltas {
                match world.apply_base_delta(d) {
                    Ok(touched) => {
                        flash_cells.extend(touched.iter().copied().take(64));
                        dirty.extend(crate::view::mesher::with_neighbors(touched));
                        applied = true;
                    }
                    Err(e) => self.project.error = Some(format!("live link: bad delta: {e}")),
                }
            }
            if applied {
                if !flash_cells.is_empty() {
                    self.live_flash = Some((ctx.input(|i| i.time), flash_cells));
                }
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
                live.publish_edits(world.reported_edits());
            }
        }
    }

    pub(crate) fn poll_script(&mut self, ctx: &egui::Context) {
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
            self.layout.bottom_open = true;
            self.bottom_tab = BottomTab::Errors;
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

    pub(crate) fn colors_built(&mut self, path: PathBuf) {
        self.building_colors = false;
        self.project.grid.colors = Some(path);
        self.request_convert(false);
    }

    pub(crate) fn assets_failed(&mut self, ctx: &egui::Context, e: &cantera_core::CanteraError) {
        self.faces.clear();
        self.texture_requests.reset();
        self.settings_error = error_message(e);
        self.rebuild_atlas(ctx);
        self.upload_all();
    }

    // ---- settings -------------------------------------------------------

    pub(crate) fn pal(&self) -> Palette {
        self.theme.palette_with(self.accent, self.card_opacity)
    }

    pub(crate) fn settings(&self) -> Settings {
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
            accent: self.accent,
            card_opacity: self.card_opacity,
            ui_scale: self.ui_scale,
            density: self.density,
            workspace: self.workspace,
            layout: self.layout,
            favorite_blocks: self.favorite_blocks.clone(),
            recent_blocks: self.recent_blocks.clone(),
            material_view_mode: self.material_view_mode,
            swatch_size: self.swatch_size,
            quantity_unit: self.quantity_unit,
            toolbar: self.toolbar,
            console_font_size: self.console_font_size,
            docked_console: self.docked_console,
            recent_projects: self.recent_projects.clone(),
        }
    }

    pub(crate) fn detected_jars() -> Vec<(JarCandidate, bool)> {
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

    pub(crate) fn remember_dir(&mut self, path: &Path) {
        self.last_dir = path.parent().map(Path::to_path_buf);
    }

    // ---- preview --------------------------------------------------------

    pub(crate) fn rebuild_atlas(&mut self, ctx: &egui::Context) {
        let Some(table) = self.project.table.clone() else {
            return;
        };
        let mut tiles = vec![flat_tile(GRAY)];
        // Entity textures are generated while meshing; add those models before
        // rebuilding the atlas so every position has its own texture slot.
        if let Some(world) = &self.project.world {
            let dv = self
                .project
                .mc
                .map_or(cantera_core::version::latest().data_version, |v| {
                    v.data_version
                });
            let shaped = Shaped::with_version(world, dv);
            let catalog = cantera_core::catalog::active();
            let mut visited = std::collections::HashSet::new();
            let mut library = cantera_core::TextureLibrary::open(&self.jars, &self.packs).ok();
            for quad in self.chunks.values().flatten() {
                if let Quad::Free { cell, block, .. } = *quad {
                    if !visited.insert(cell) {
                        continue;
                    }
                    if let Some(model) = shaped.model_at(block, cell) {
                        if let Some(cache) = catalog.baked() {
                            for q in &model.quads {
                                if let Some(image) = cache.dynamic().get(&q.texture) {
                                    let tex = cantera_core::mesh::Texture {
                                        width: image.width(),
                                        height: image.height(),
                                        rgba: image.pixels().map(|p| p.0).collect(),
                                    };
                                    self.sprites.insert(
                                        q.texture.clone(),
                                        Arc::new(cantera_core::FaceTexture {
                                            key: q.texture.to_string(),
                                            image: tex,
                                        }),
                                    );
                                } else if !self.sprites.contains_key(&q.texture) {
                                    if let Some(sprite) = crate::jobs::entity_texture(
                                        &self.jars,
                                        &self.packs,
                                        &q.texture,
                                    )
                                    .or_else(|| {
                                        library.as_mut().and_then(|lib| lib.texture(&q.texture))
                                    }) {
                                        self.sprites.insert(q.texture.clone(), sprite);
                                    }
                                }
                            }
                        }
                        if let Some(id) = cantera_world::BlockId::from_index(block) {
                            tiles.extend(model_tiles(&id.name(), &model, &self.sprites));
                        }
                    }
                }
            }
        }
        if let Ok(mut library) = cantera_core::TextureLibrary::open(&self.jars, &self.packs) {
            for fluid in [
                cantera_core::model::Fluid::Water,
                cantera_core::model::Fluid::Lava,
            ] {
                let quads = cantera_core::model::mesh_fluid(fluid, 0, |_| None);
                for q in &quads {
                    if !self.sprites.contains_key(&q.texture) {
                        if let Some(sprite) = library.texture(&q.texture) {
                            self.sprites.insert(q.texture.clone(), sprite);
                        }
                    }
                }
                let model = cantera_core::model::BakedModel {
                    quads,
                    boxes: Vec::new(),
                    occludes: [false; 6],
                    full_cube: false,
                    translucent_hint: false,
                };
                let name = if fluid == cantera_core::model::Fluid::Water {
                    "minecraft:water"
                } else {
                    "minecraft:lava"
                };
                tiles.extend(model_tiles(name, &model, &self.sprites));
            }
        }
        let names = interned_names();
        for (name, model) in names.iter().zip(block_models()) {
            if let Some(m) = model {
                tiles.extend(model_tiles(name, &m, &self.sprites));
            }
        }
        let ids = table
            .blocks
            .iter()
            .map(|b| b.id.as_str())
            .chain(names.iter().map(|n| &**n));
        for id in ids {
            match resolve(&self.faces, id, &table) {
                (Some(f), rgb) => {
                    tiles.extend(block_tiles(id, f));
                    tiles.push(flat_tile(rgb));
                }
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

    pub(crate) fn refresh_uvs(&mut self) {
        let (Some(atlas), Some(table)) = (&self.atlas, &self.project.table) else {
            return;
        };
        let gray = atlas.uv(&flat_tile(GRAY).0).unwrap_or([0.0; 4]);
        let names = interned_names();
        let models = block_models();
        self.uvs = names
            .iter()
            .map(|name| {
                let (faces, rgb) = resolve(&self.faces, name, table);
                block_keys(name, faces, rgb).map(|k| atlas.uv(&k).unwrap_or(gray))
            })
            .collect();
        self.free_uvs = names
            .iter()
            .zip(&models)
            .map(|(name, model)| match model {
                Some(m) => {
                    let (_, rgb) = resolve(&self.faces, name, table);
                    model_keys(name, m, &self.sprites, rgb)
                        .iter()
                        .map(|k| atlas.uv(k).unwrap_or(gray))
                        .collect()
                }
                None => Vec::new(),
            })
            .collect();
        self.models = models;
    }

    /// Gives the GPU the model's triangles (none for a schematic).
    pub(crate) fn upload_original(&mut self) {
        let Some(rs) = &self.render else {
            return;
        };
        let mut renderer = rs.renderer.write();
        if let Some(scene) = renderer.callback_resources.get_mut::<SceneResources>() {
            scene.set_overlay(&rs.device, &rs.queue, self.project.original.as_deref());
        }
    }

    pub(crate) fn has_original(&self) -> bool {
        self.project
            .original
            .as_ref()
            .is_some_and(|mesh| !mesh.triangles.is_empty())
    }

    pub(crate) fn viewport_bounds(&mut self) -> Option<IBox> {
        let revision = self.project.revision;
        if let Some((cached, bounds)) = self.viewport_bounds {
            if cached == revision {
                return bounds;
            }
        }
        let bounds = self.project.world.as_ref().and_then(EditedWorld::bounds);
        self.viewport_bounds = Some((revision, bounds));
        bounds
    }

    /// Meshes the whole grid on a thread; the result replaces every chunk.
    pub(crate) fn remesh_all(&mut self) {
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
        let dv = self
            .project
            .mc
            .map_or(cantera_core::version::latest().data_version, |v| {
                v.data_version
            });
        std::thread::spawn(move || {
            let chunks = mesh_all(&Shaped::with_version(&grid, dv).with_inspection_faces());
            let _ = tx.send(Meshed { gen, chunks });
            ctx.request_repaint();
        });
    }

    pub(crate) fn set_atmosphere(&mut self, preset: AtmospherePreset) {
        if self.atmosphere == preset {
            return;
        }
        self.atmosphere_from = self.current_atmosphere(0.0);
        self.atmosphere = preset;
        self.atmosphere_to = AtmosphereParams::from_preset(preset);
        self.atmosphere_t = 0.0;
    }

    pub(crate) fn current_atmosphere(&mut self, dt: f32) -> AtmosphereParams {
        if self.atmosphere_t < 1.0 && dt > 0.0 {
            self.atmosphere_t = (self.atmosphere_t + dt / 0.22).min(1.0);
        }
        let t = self.atmosphere_t;
        self.atmosphere_from.lerp(self.atmosphere_to, t)
    }

    pub(crate) fn vertices_of(&self, q: &Quad, shaped: Option<&Shaped<'_>>) -> [Vertex; 4] {
        match *q {
            Quad::Box(ref b) => {
                let (emission, is_water) = block_light_flags(b.block);
                // The planes of a plant show the side texture.
                let face = if b.face >= 6 { 4 } else { b.face as usize };
                let uv = self.uvs.get(b.block as usize).map_or([0.0; 4], |f| f[face]);
                if b.face < 6 {
                    if let Some(model) = self.models.get(b.block as usize).and_then(Option::as_ref)
                    {
                        if model.full_cube {
                            if let Some((i, baked)) = model
                                .quads
                                .iter()
                                .enumerate()
                                .find(|(_, q)| q.cull.is_some_and(|f| f.index() == face))
                            {
                                if let Some(&slot) =
                                    self.free_uvs.get(b.block as usize).and_then(|u| u.get(i))
                                {
                                    let mut vertices =
                                        cube_model_vertices_lit(b, baked, slot, emission, is_water);
                                    crate::view::render::mark_hidden(b, &mut vertices);
                                    return vertices;
                                }
                            }
                        }
                    }
                }
                quad_vertices_lit(b, uv, emission, is_water)
            }
            Quad::Fluid { cell, block, quad } => {
                let Some(shaped) = shaped else {
                    return [bytemuck::Zeroable::zeroed(); 4];
                };
                let quads = crate::view::mesher::fluid_quads(shaped, cell);
                let Some(baked) = quads.get(quad as usize) else {
                    return [bytemuck::Zeroable::zeroed(); 4];
                };
                let (emission, is_water) = block_light_flags(block);
                let name = if is_water {
                    "minecraft:water"
                } else {
                    "minecraft:lava"
                };
                let model = cantera_core::model::BakedModel {
                    quads: vec![baked.clone()],
                    boxes: Vec::new(),
                    occludes: [false; 6],
                    full_cube: false,
                    translucent_hint: false,
                };
                let key = model_keys(name, &model, &self.sprites, GRAY);
                let uv = self
                    .atlas
                    .as_ref()
                    .and_then(|a| a.uv(&key[0]))
                    .unwrap_or([0.0; 4]);
                model_vertices_lit(cell, block, baked, uv, emission, is_water)
            }
            Quad::Free { cell, block, quad } => {
                let (emission, is_water) = block_light_flags(block);
                let (b, k) = (block as usize, quad as usize);
                let dv = self
                    .project
                    .mc
                    .map_or(cantera_core::version::latest().data_version, |v| {
                        v.data_version
                    });
                let model = self
                    .project
                    .world
                    .as_ref()
                    .and_then(|world| world.entity(cell))
                    .and_then(|nbt| {
                        let id = cantera_world::BlockId::from_index(block)?;
                        let name = id.name();
                        cantera_core::entity_model::entity_kind(&name)?;
                        let catalog = cantera_core::catalog::active();
                        catalog.baked().map(|cache| {
                            cache.get_entity(
                                &name,
                                &cantera_core::entity_model::EntityData::from_nbt(nbt, dv),
                            )
                        })
                    })
                    .or_else(|| self.models.get(b).cloned().flatten());
                match model.as_ref().and_then(|m| m.quads.get(k)) {
                    Some(baked) => {
                        let default_texture = self
                            .models
                            .get(b)
                            .and_then(Option::as_ref)
                            .and_then(|m| m.quads.get(k))
                            .map(|q| &q.texture);
                        let default_uv = || self.free_uvs.get(b).and_then(|u| u.get(k)).copied();
                        let sprite_uv = || {
                            self.sprites.get(&baked.texture).and_then(|sprite| {
                                self.atlas.as_ref().and_then(|a| a.uv(&sprite.key))
                            })
                        };
                        let uv = if default_texture == Some(&baked.texture) {
                            default_uv().or_else(sprite_uv)
                        } else {
                            sprite_uv().or_else(default_uv)
                        }
                        .unwrap_or([0.0; 4]);
                        model_vertices_lit(cell, block, baked, uv, emission, is_water)
                    }
                    // Meshed against models that changed since: a remesh
                    // is on its way, draw nothing meanwhile.
                    None => [bytemuck::Zeroable::zeroed(); 4],
                }
            }
        }
    }

    pub(crate) fn active_quads(&self, chunk: IVec3) -> &[Quad] {
        let step = *self.chunk_lod.get(&chunk).unwrap_or(&1);
        if step > 1 {
            if let Some(q) = self.lod_cache.get(&(chunk, step)) {
                return q.as_slice();
            }
        }
        self.chunks.get(&chunk).map(Vec::as_slice).unwrap_or(&[])
    }

    pub(crate) fn active_xray(&self) -> Option<u32> {
        self.held_xray_block.or(self.xray_solo_block)
    }

    pub(crate) fn update_lod(&mut self) {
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
            let target = if self.cutaway.active() || self.active_xray().is_some() {
                1
            } else {
                lod_level(current, eye.distance(center))
            };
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

    pub(crate) fn upload_all(&mut self) {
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
        let shaped = self.project.world.as_ref().map(Shaped::new);
        for &chunk in self.chunks.keys() {
            let quads = self.active_quads(chunk);
            let (opaque, transparent) = shaped.as_ref().map_or_else(
                || (quads.to_vec(), Vec::new()),
                |v| crate::view::mesher::split_layers(v, quads),
            );
            for (translucent, selected) in [(false, opaque), (true, transparent)] {
                limited |=
                    !scene.set_chunk(&rs.device, &rs.queue, chunk, translucent, &selected, |q| {
                        self.vertices_of(q, shaped.as_ref())
                    });
            }
        }
        self.preview_limited = limited;
    }

    pub(crate) fn upload_chunks(&mut self, keys: impl IntoIterator<Item = IVec3>) {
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
        let shaped = self.project.world.as_ref().map(Shaped::new);
        for chunk in keys {
            let quads = self.active_quads(chunk);
            let (opaque, transparent) = shaped.as_ref().map_or_else(
                || (quads.to_vec(), Vec::new()),
                |v| crate::view::mesher::split_layers(v, quads),
            );
            for (translucent, selected) in [(false, opaque), (true, transparent)] {
                if !scene.set_chunk(&rs.device, &rs.queue, chunk, translucent, &selected, |q| {
                    self.vertices_of(q, shaped.as_ref())
                }) {
                    limited = true;
                }
            }
        }
        self.preview_limited = limited;
    }

    // ---- panels ---------------------------------------------------------

    pub(crate) fn sync_size_widgets(&mut self) {
        match self.project.model.size {
            SizeSpec::Size(n) => (self.size_mode, self.size_value) = (SizeMode::Size, n),
            SizeSpec::Height(n) => (self.size_mode, self.size_value) = (SizeMode::Height, n),
            SizeSpec::Scale(s) => (self.size_mode, self.scale_value) = (SizeMode::Scale, s),
        }
    }

    pub(crate) fn pick_model(&mut self) {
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

    pub(crate) fn export_dialog(&mut self) {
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

    pub(crate) fn save_template_dialog(&mut self, sel: Selection) {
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

    pub(crate) fn export_world_dialog(&mut self) {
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

    pub(crate) fn export_parts_dialog(&mut self) {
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

    pub(crate) fn export_nbt_parts_dialog(&mut self) {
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

    pub(crate) fn export_materials_dialog(&mut self) {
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

    pub(crate) fn project_stem(&self) -> String {
        self.project
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "cantera".into())
    }

    pub(crate) fn undo(&mut self) {
        self.finish_stroke();
        let cells = self.project.undo();
        self.remesh_cells(&cells);
    }

    pub(crate) fn redo(&mut self) {
        self.finish_stroke();
        let cells = self.project.redo();
        self.remesh_cells(&cells);
    }

    pub(crate) fn adjust_brush_radius(&mut self, ctx: &egui::Context, step: i32) {
        let radius = (self.tool_options.brush.radius as i32 + step).clamp(0, MAX_RADIUS as i32);
        if radius as u32 != self.tool_options.brush.radius {
            self.tool_options.brush.radius = radius as u32;
            self.brush_size_until = ctx.input(|i| i.time + 0.9);
            ctx.request_repaint_after(Duration::from_millis(900));
            if let Some(stroke) = &mut self.stroke {
                stroke.previous = None;
            }
        }
    }

    pub(crate) fn finish_stroke(&mut self) {
        if let Some(stroke) = self.stroke.take() {
            let edit = stroke.edit.finish();
            self.project.record_applied_edit(edit);
        }
    }

    pub(crate) fn guide(&self, hit: Hit, mods: egui::Modifiers) -> BrushGuide {
        let from = self
            .line_anchor
            .filter(|(tool, _)| *tool == self.tool && mods.shift && self.stroke.is_none())
            .map(|(_, from)| from);
        BrushGuide {
            from,
            at: self.tool.brush_center(hit),
            wall: from.is_some() && mods.ctrl,
            options: self.tool_options,
            mirror_center: self.project.mirror_center,
        }
    }

    pub(crate) fn update_stroke(&mut self, hit: Option<Hit>, active: BlockId, planar: bool) {
        let Some(stroke) = &mut self.stroke else {
            return;
        };
        let Some(hit) = hit else {
            stroke.previous = None;
            return;
        };
        let at = self.tool.brush_center(hit);
        if stroke.planar != planar {
            stroke.previous = None;
            stroke.planar = planar;
        }
        let previous = stroke.previous.replace(at);
        if previous == Some(at) {
            return;
        }
        let Some(world) = self.project.world.as_mut() else {
            return;
        };
        let cells = brush_footprint(
            bresenham_3d(previous.unwrap_or(at), at),
            self.tool_options,
            self.project.mirror_center,
        );
        let targets = brush_targets(self.tool, active, world, cells);
        let changed = stroke.edit.apply(world, &targets);
        if !changed.is_empty() {
            self.project.revision += 1;
            self.project.unsaved = true;
            self.remesh_cells(&changed);
        }
        self.line_anchor = Some((self.tool, at));
    }

    pub(crate) fn frame(&mut self) {
        if self.project.world.is_some() {
            let cam = framing(self.project.world.as_ref());
            self.camera = cam;
            self.camera_rig.set_goal(cam);
        }
    }

    pub(crate) fn select_material(&mut self, id: String) {
        self.active = Some(id.clone());
        self.selected = Some(id);
    }

    pub(crate) fn block_ref(&self, id: &str) -> Option<u32> {
        self.project.world.as_ref()?;
        Some(BlockId::intern(id).index())
    }

    /// Re-meshes only the chunks around `cells` (after an edit).
    pub(crate) fn remesh_cells(&mut self, cells: &[IVec3]) {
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
        let shaped = Shaped::with_version(
            grid,
            self.project
                .mc
                .map_or(cantera_core::version::latest().data_version, |v| {
                    v.data_version
                }),
        );
        let dirty = dirty_chunks(cells.iter().copied());
        for (chunk, quads) in mesh_keys(&shaped.with_inspection_faces(), &dirty) {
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
        let ctx = self.ctx.clone();
        self.rebuild_atlas(&ctx);
        self.upload_all();
        if let (Some(sess), Some(world)) = (&mut self.script_session, &self.project.world) {
            if let Err(e) = sess.save_edits(world) {
                sess.push_log(format!("failed to save edits: {e}"), true);
            }
            let mat = world.materialize();
            sess.recheck(&mat, &dirty);
        }
    }

    /// Runs `World::check` in the background over the selection (when asked)
    /// or the whole build.
    pub(crate) fn start_check(&mut self) {
        let Some(world) = self.project.world.clone() else {
            return;
        };
        let sel = self.selection.filter(|_| self.check.only_selection);
        let Some(region) = world_ops::tool_region(sel, &world) else {
            self.check.report = Some(Default::default());
            self.check.revision = self.project.revision;
            return;
        };
        let dv = self.project.mc.map_or(i32::MAX, |m| m.data_version);
        let opts = self.check.options(dv);
        self.check.begin(self.project.revision);
        self.check_gen = self.worker.submit(Job::Check {
            world,
            region,
            opts,
        });
        self.checking = true;
    }

    /// Tools → Connect: over the selection, or the whole build.
    pub(crate) fn connect(&mut self) {
        let Some(world) = &self.project.world else {
            return;
        };
        let Some(region) = world_ops::tool_region(self.selection, world) else {
            return;
        };
        match connect_edit(world, region) {
            Ok((edit, n)) => {
                self.apply_edit(edit);
                self.status_note = Some(format!("{n} {}", self.locale.strings().blocks_changed));
            }
            Err(e) => self.project.error = error_message(&e),
        }
    }

    pub(crate) fn start_terrain(&mut self) {
        let Some(d) = self.terrain.as_mut() else {
            return;
        };
        let op = d.op();
        let world = self
            .project
            .world
            .clone()
            .unwrap_or_else(|| EditedWorld::new(Arc::new(World::new())));
        let region = match &op {
            TerrainOp::Generate(_) => Some(IBox::new(IVec3::ZERO, IVec3::ZERO)),
            _ => world_ops::tool_region(self.selection, &world),
        };
        let Some(region) = region else {
            d.error = Some(self.locale.strings().terrain_empty.into());
            return;
        };
        d.error = None;
        self.terrain_gen = self.worker.submit(Job::Terrain {
            world,
            region,
            op,
            revision: self.project.revision,
        });
        self.shaping = true;
    }

    /// Applies a finished terrain edit unless the build changed meanwhile;
    /// generating into an empty window starts a world like the live link.
    pub(crate) fn terrain_done(&mut self, ctx: &egui::Context, edit: WorldEdit, revision: u64) {
        if revision != self.project.revision {
            self.status_note = Some(self.locale.strings().terrain_stale.into());
            return;
        }
        let first = self.project.world.is_none();
        if first {
            self.project.world = Some(EditedWorld::new(Arc::new(World::new())));
            if self.project.mc.is_none() {
                self.project.mc = Some(cantera_core::version::latest());
            }
            if self.project.table.is_none() {
                if let Ok(t) = BlockTable::bundled() {
                    self.project.table = Some(Arc::new(t));
                }
            }
        }
        self.apply_edit(edit);
        self.request_textures();
        self.rebuild_atlas(ctx);
        if first {
            self.camera = framing(self.project.world.as_ref());
        }
    }

    pub(crate) fn start_road(&mut self) {
        if self.shaping || self.path_points.len() < 2 {
            return;
        }
        let Some(world) = self.project.world.clone() else {
            return;
        };
        self.road_error = None;
        self.road_gen = self.worker.submit(Job::Road {
            world,
            points: self.path_points.clone(),
            params: self.road.clone(),
            revision: self.project.revision,
        });
        self.shaping = true;
    }

    pub(crate) fn road_node(&self, mut cell: IVec3) -> IVec3 {
        if let Some(world) = &self.project.world {
            if let Some(y) = world
                .bounds()
                .and_then(|b| crate::panels::road::ground_y(world, b, cell))
            {
                cell.y = y;
            }
        }
        cell
    }

    pub(crate) fn start_paste(&mut self, target: PasteTarget) {
        if self.shaping {
            return;
        }
        let Some(params) = self.paste.params() else {
            self.paste.error = Some(self.locale.strings().paste_none.into());
            return;
        };
        let Some(world) = self.project.world.clone() else {
            return;
        };
        self.paste.error = None;
        self.paste_gen = self.worker.submit(Job::Paste {
            world,
            target,
            params,
            revision: self.project.revision,
        });
        self.shaping = true;
    }

    /// Writes the console's code as a script and runs it like an open one.
    pub(crate) fn run_console(&mut self) {
        let Some(path) = console_path() else {
            self.project.error = Some("no home folder for the console script".into());
            return;
        };
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&path, console_source(&self.agent.code)));
        if let Err(e) = written {
            self.project.error = Some(format!("could not write {}: {e}", path.display()));
            return;
        }
        let open = self
            .script_session
            .as_ref()
            .is_some_and(|sess| sess.script == path);
        if open && !self.agent.reset {
            if let (Some(sess), Some(pool)) = (&mut self.script_session, &mut self.script_pool) {
                sess.start_run(pool, None, Some(SystemTime::now()));
                self.bottom_tab = BottomTab::Output;
                self.layout.bottom_open = true;
                return;
            }
        }
        if self.agent.reset {
            let _ = std::fs::remove_file(ScriptSession::edits_path_for(&path));
        }
        self.open_script(path);
    }

    pub(crate) fn apply_edit(&mut self, e: WorldEdit) {
        let cells = self.project.edit(e);
        self.remesh_cells(&cells);
    }

    pub(crate) fn use_tool(&mut self, hit: Hit, ctrl: bool) {
        if let Some(field_id) = self.eyedropper_field.take() {
            if let Some(world) = self.project.world.as_ref() {
                let b = world.get(hit.cell);
                if !b.is_air() {
                    self.catalog.pending_field_result = Some((field_id, b.name().to_string()));
                }
            }
            return;
        }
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
        if self.tool == Tool::Path {
            self.path_points.push(self.road_node(hit.cell));
            self.road_error = None;
            return;
        }
        if self.tool == Tool::Paste {
            self.start_paste(PasteTarget::At(neighbor(hit.cell, hit.face)));
            return;
        }
        let Some(world) = self.project.world.as_ref() else {
            return;
        };
        let active = self.active.as_deref().map_or(BlockId::AIR, BlockId::intern);
        if self.tool == Tool::FloodFill && !active.is_air() && active != world.get(hit.cell) {
            let edit = flood_fill_edit(world, hit, active, ctrl);
            let step = edit.changes.len().div_ceil(2048).max(1);
            let mut cells: Vec<_> = edit
                .changes
                .iter()
                .filter_map(|change| match change {
                    cantera_world::WorldChange::Cell { pos, .. } => {
                        Some((*pos, pos.as_vec3().distance(hit.cell.as_vec3())))
                    }
                    _ => None,
                })
                .step_by(step)
                .collect();
            let radius = cells.iter().map(|(_, d)| *d).fold(1.0, f32::max);
            for (_, distance) in &mut cells {
                *distance /= radius;
            }
            self.fill_flash = Some(FillFlash {
                start: self.ctx.input(|i| i.time),
                cells,
            });
            self.ctx.request_repaint();
            self.apply_edit(edit);
            return;
        }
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

    /// Asks before closing the window while edits are not exported.
    pub(crate) fn guard_close(&mut self, ctx: &egui::Context) {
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

    pub(crate) fn dropped_files(&mut self, ctx: &egui::Context) {
        let (dropped, pointer) =
            ctx.input(|i| (i.raw.dropped_files.clone(), i.pointer.interact_pos()));
        if let Some(path) = dropped.into_iter().next().map(|f| f.path().to_path_buf()) {
            let is_schem = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                SCHEMATIC_EXTENSIONS
                    .iter()
                    .any(|s| e.eq_ignore_ascii_case(s))
            });
            let load_template = self.project.world.is_some()
                && is_schem
                && pointer.is_some_and(|p| p.x >= ctx.content_rect().center().x);
            if load_template {
                let name = path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                match cantera_world::Template::load(&path, IVec3::ZERO) {
                    Ok(t) => {
                        self.paste.template = Some((name, Arc::new(t)));
                        self.paste.error = None;
                        self.tool = Tool::Paste;
                    }
                    Err(e) => self.paste.error = error_message(&e),
                }
            } else {
                self.open(path);
            }
        }
    }

    pub(crate) fn shortcuts(&mut self, ctx: &egui::Context) {
        let palette = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::K);
        if ctx.input_mut(|i| i.consume_shortcut(&palette)) {
            self.palette_open = !self.palette_open;
            self.palette_query.clear();
            self.palette_selected = 0;
        }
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
            self.export_hub_open = true;
        }
        let zoom_in = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Plus);
        let zoom_eq = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Equals);
        let zoom_out = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Minus);
        let zoom_reset = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Num0);
        if ctx.input_mut(|i| i.consume_shortcut(&zoom_in) || i.consume_shortcut(&zoom_eq)) {
            self.ui_scale =
                theme::clamp_scale(((self.ui_scale + theme::SCALE_STEP) * 10.0).round() / 10.0);
        } else if ctx.input_mut(|i| i.consume_shortcut(&zoom_out)) {
            self.ui_scale =
                theme::clamp_scale(((self.ui_scale - theme::SCALE_STEP) * 10.0).round() / 10.0);
        } else if ctx.input_mut(|i| i.consume_shortcut(&zoom_reset)) {
            self.ui_scale = 1.0;
        }
        let p1 = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Num1);
        let p2 = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Num2);
        let p3 = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Num3);
        if ctx.input_mut(|i| i.consume_shortcut(&p1)) {
            self.layout.left_open = !self.layout.left_open;
        } else if ctx.input_mut(|i| i.consume_shortcut(&p2)) {
            self.layout.right_open = !self.layout.right_open;
        } else if ctx.input_mut(|i| i.consume_shortcut(&p3)) {
            self.layout.bottom_open = !self.layout.bottom_open;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F11)) {
            self.zen.toggle(&mut self.layout);
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Tab)) {
            self.zen.toggle(&mut self.layout);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F)) {
            self.frame();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::V)) {
            self.camera_rig.nav_mode = match self.camera_rig.nav_mode {
                NavMode::Orbit => NavMode::Fly,
                NavMode::Fly => NavMode::Orbit,
            };
        }
        if ctx.input(|i| i.key_pressed(egui::Key::T)) {
            self.camera_rig.turntable = !self.camera_rig.turntable;
        }
        if self.viewport_edit.entity_popover
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.entity_dialog = None;
            self.viewport_edit.entity_popover = false;
            return;
        }
        if self.tool == Tool::Path && !self.path_points.is_empty() {
            if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.start_road();
            }
            // Esc drops the points first; a second Esc leaves the tool.
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                self.path_points.clear();
            }
        }
        let keys = [
            (egui::Key::Escape, Tool::Orbit),
            (egui::Key::Num1, Tool::Place),
            (egui::Key::Num2, Tool::Remove),
            (egui::Key::Num3, Tool::Paint),
            (egui::Key::Num4, Tool::Eyedropper),
            (egui::Key::Num5, Tool::Select),
            (egui::Key::Num6, Tool::Path),
            (egui::Key::Num7, Tool::Paste),
            (egui::Key::Num8, Tool::FloodFill),
        ];
        for (key, tool) in keys {
            if ctx.input(|i| i.key_pressed(key)) && self.tool != tool {
                self.finish_stroke();
                self.selecting = false;
                self.tool = tool;
            }
        }
        if self.tool.uses_brush() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::OpenBracket)) {
                self.adjust_brush_radius(ctx, -1);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::CloseBracket)) {
                self.adjust_brush_radius(ctx, 1);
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
        self.hover_highlight_block = None;
        self.held_xray_block = None;
        self.diagnostic_hover = None;
        let appearance = AppearanceConfig {
            mode: self.theme,
            accent: self.accent,
            ui_scale: self.ui_scale,
            density: self.density,
            card_opacity: self.card_opacity,
        };
        if self.applied_appearance != Some(appearance) {
            theme::apply_appearance(&ctx, appearance);
            ui.reset_style();
            self.applied_appearance = Some(appearance);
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
        if !self.zen.active
            && (self.docked_console
                || self.script_session.is_some()
                || self.project.world.is_some())
        {
            self.bottom_panel(ui);
        }
        let max_side = workspaces::max_side_panel_width(ctx.content_rect().width());
        let min_side = 160.0_f32.min(max_side);
        let left_anim = ctx.animate_bool_with_time(
            egui::Id::unique("panel_left_anim"),
            self.layout.left_open,
            0.16,
        );
        let right_anim = ctx.animate_bool_with_time(
            egui::Id::unique("panel_right_anim"),
            self.layout.right_open,
            0.16,
        );
        // Side panels get more air than egui's 8×2 default.
        let side =
            egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(12, 10));
        let strip = side.inner_margin(egui::Margin::symmetric(5, 10));
        let intro_top = ui.available_rect_before_wrap().top()
            + f32::from(side.inner_margin.top)
            + ui_kit::panel_header_height(ui)
            + ui.spacing().item_spacing.y
            + 12.0;
        if self.layout.left_open || left_anim > 0.0 {
            let w = self.layout.left_width.clamp(min_side, max_side) * left_anim;
            let resp = egui::Panel::left("conversion")
                .frame(side)
                .resizable(self.layout.left_open)
                .min_size(if self.layout.left_open { min_side } else { 0.0 })
                .max_size(max_side)
                .default_size(w)
                .show(ui, |ui| {
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.conversion_panel(ui))
                });
            if self.layout.left_open && (left_anim - 1.0).abs() < 0.01 {
                self.layout.left_width = resp.response.rect.width().clamp(min_side, max_side);
            }
        } else if !self.zen.active {
            egui::Panel::left("conversion_collapsed")
                .frame(strip)
                .resizable(false)
                .exact_size(38.0)
                .show(ui, |ui| {
                    self.layout.left_open = ui
                        .small_button(ui_kit::icon(egui_phosphor::regular::CARET_RIGHT))
                        .on_hover_text(self.locale.strings().expand_panel)
                        .clicked();
                });
        }
        if self.layout.right_open || right_anim > 0.0 {
            let w = self.layout.right_width.clamp(min_side, max_side) * right_anim;
            let resp = egui::Panel::right("materials")
                .frame(side)
                .resizable(self.layout.right_open)
                .min_size(if self.layout.right_open {
                    min_side
                } else {
                    0.0
                })
                .max_size(max_side)
                .default_size(w)
                .show(ui, |ui| {
                    let bounds = ui.available_rect_before_wrap();
                    ui.set_min_width(bounds.width());
                    // Rows and controls can overflow internally without growing the dock.
                    let mut content = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
                    content.shrink_clip_rect(bounds);
                    self.materials_panel(&mut content, intro_top);
                });
            if self.layout.right_open && (right_anim - 1.0).abs() < 0.01 {
                self.layout.right_width = resp.response.rect.width().clamp(min_side, max_side);
            }
        } else if !self.zen.active {
            egui::Panel::right("materials_collapsed")
                .frame(strip)
                .resizable(false)
                .exact_size(38.0)
                .show(ui, |ui| {
                    self.layout.right_open = ui
                        .small_button(ui_kit::icon(egui_phosphor::regular::CARET_LEFT))
                        .on_hover_text(self.locale.strings().expand_panel)
                        .clicked();
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.viewport(ui, intro_top));

        self.thumbs.begin_frame(&ctx);
        self.export_hub_window(&ctx);
        self.warnings_window(&ctx);
        self.catalog_window(&ctx);
        self.settings_window(&ctx);
        self.render_window(&ctx);
        self.weather_window(&ctx);
        self.entity_window(&ctx);
        self.stats_window(&ctx);
        self.shape_window(&ctx);
        self.agent_window(&ctx);
        self.terrain_window(&ctx);
        self.road_window(&ctx);
        self.paste_window(&ctx);
        self.guide_window(&ctx);
        self.command_palette_window(&ctx);
        self.first_run_window(&ctx);
        self.confirm_modal(&ctx);
        self.guard_close(&ctx);
        let pal = self.pal();
        let s = self.locale.strings();
        if let Some(action) = self.toasts.show(&ctx, s, &pal) {
            self.handle_toast_action(action);
        }
    }
}

impl CanteraApp {
    fn command_palette_window(&mut self, ctx: &egui::Context) {
        if !self.palette_open {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.palette_open = false;
            return;
        }
        if self
            .palette_index
            .as_ref()
            .is_none_or(|(loc, _)| *loc != self.locale)
        {
            self.palette_index = Some((
                self.locale,
                crate::command_palette::CommandPalette::new(self.locale),
            ));
        }
        let pal = self.pal();
        let s = self.locale.strings();
        let mut chosen: Option<crate::command_palette::PaletteAction> = None;
        let mut open = self.palette_open;
        egui::Window::new(s.palette_title)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, [0.0, 68.0])
            .fixed_size([440.0, 320.0])
            .show(ctx, |ui| {
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.palette_query)
                        .hint_text(s.palette_placeholder)
                        .desired_width(f32::INFINITY),
                );
                edit.request_focus();
                let (_, index) = self.palette_index.as_ref().unwrap();
                let matches = index.rank_commands(&self.palette_query, 12);
                if !matches.is_empty() {
                    if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                        self.palette_selected = (self.palette_selected + 1) % matches.len();
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                        self.palette_selected = self
                            .palette_selected
                            .checked_sub(1)
                            .unwrap_or(matches.len() - 1);
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let idx = self.palette_selected.min(matches.len() - 1);
                        chosen = Some(matches[idx].action);
                    }
                }
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if matches.is_empty() {
                        ui.weak(s.palette_no_results);
                    }
                    for (idx, m) in matches.iter().enumerate() {
                        let selected =
                            idx == self.palette_selected.min(matches.len().saturating_sub(1));
                        if ui.selectable_label(selected, m.label.as_ref()).clicked() {
                            chosen = Some(m.action);
                        }
                    }
                });
                let _ = &pal;
            });
        self.palette_open = open;
        if let Some(action) = chosen {
            self.palette_open = false;
            self.execute_palette_action(action);
        }
    }

    fn execute_palette_action(&mut self, action: crate::command_palette::PaletteAction) {
        use crate::command_palette::{PaletteAction, PaletteDialog};
        match action {
            PaletteAction::Tool(t) => self.tool = t,
            PaletteAction::Theme(t) => self.theme = t,
            PaletteAction::Accent(a) => self.accent = a,
            PaletteAction::Scale(sc) => self.ui_scale = crate::theme::clamp_scale(sc),
            PaletteAction::Workspace(w) => {
                self.workspace = w;
                self.layout = w.default_layout();
                self.zen.active = false;
            }
            PaletteAction::Block(b) => {
                self.active = Some(b.name().to_string());
            }
            PaletteAction::Goto(pos) => {
                let mut goal = self.camera_rig.goal;
                goal.target = pos.as_vec3() + Vec3::splat(0.5);
                goal.distance = goal.distance.min(24.0);
                self.camera_rig.set_goal(goal);
            }
            PaletteAction::Export(_) => self.export_hub_open = true,
            PaletteAction::Dialog(d) => match d {
                PaletteDialog::Open => self.pick_model(),
                PaletteDialog::SaveProjectAs => self.save_project(true),
                PaletteDialog::Settings => self.show_settings = true,
                PaletteDialog::ExportHub => self.export_hub_open = true,
                PaletteDialog::SavePicture => self.picture.open = true,
                PaletteDialog::Catalog => {
                    self.catalog.open(
                        crate::ui::catalog::CatalogTarget::ActiveBrush,
                        self.active.as_deref(),
                    );
                }
                PaletteDialog::Shape => {
                    self.shape = Some(ShapeDialog::new(self.active.as_deref()));
                }
                PaletteDialog::Weather => self.weather.open = true,
                PaletteDialog::Terrain => {
                    self.terrain.get_or_insert_with(TerrainDialog::default);
                }
                PaletteDialog::Road => self.tool = Tool::Path,
                PaletteDialog::Paste => {
                    self.tool = Tool::Paste;
                }
                PaletteDialog::Agent => self.agent.open = true,
                PaletteDialog::AgentGuide => self.agent.guide_open = true,
                PaletteDialog::Stats => {
                    self.stats = self
                        .project
                        .world
                        .as_ref()
                        .map(crate::panels::world_tools::stats)
                }
                PaletteDialog::Warnings => self.show_warnings = true,
                PaletteDialog::SaveTemplate
                | PaletteDialog::GameTextures
                | PaletteDialog::Sign
                | PaletteDialog::Chest
                | PaletteDialog::Barrel
                | PaletteDialog::Banner => {}
            },
        }
    }

    fn handle_toast_action(&mut self, action: crate::toasts::ToastAction) {
        match action {
            crate::toasts::ToastAction::UndoLastEdit => self.undo(),
            crate::toasts::ToastAction::OpenFile(path) => {
                let _ = open_in_os(&path);
            }
            crate::toasts::ToastAction::RevealInFolder(path) => {
                let dir = path.parent().unwrap_or(&path);
                let _ = open_in_os(dir);
            }
        }
    }
}

fn open_in_os(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer").arg(path).spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(path).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(path).spawn()?;
    }
    Ok(())
}

/// Height of a Materials row, fixed so the list can skip off-screen rows.
pub(crate) const MATERIAL_ROW: f32 = 30.0;

/// Every block name interned so far, indexed by `BlockId::index`.
fn interned_names() -> Vec<std::sync::Arc<str>> {
    (0..)
        .map_while(BlockId::from_index)
        .map(BlockId::name)
        .collect()
}

pub(crate) fn block_light_flags(block: u32) -> (u8, bool) {
    let Some(id) = BlockId::from_index(block) else {
        return (0, false);
    };
    let name = id.name();
    let emission = cantera_core::blocks::block_emission(&name);
    let is_water = cantera_core::model::fluid_of(&name)
        .is_some_and(|(f, _)| f == cantera_core::model::Fluid::Water);
    (emission, is_water)
}

/// Looks at the whole world, or at a small empty space when there is none.
pub(crate) fn framing(world: Option<&EditedWorld>) -> OrbitCamera {
    let Some(b) = world.and_then(EditedWorld::bounds) else {
        return OrbitCamera::framing(UVec3::ONE);
    };
    let mut camera = OrbitCamera::framing((b.max - b.min + IVec3::ONE).as_uvec3());
    camera.target += b.min.as_vec3();
    camera
}

#[cfg(test)]
mod tests {
    #[test]
    fn material_row_fits_a_narrow_panel() {
        // Long names are cut short instead of widening the Materials panel.
        let ctx = egui::Context::default();
        let id = "minecraft:polished_blackstone_brick_stairs[facing=north,half=top]";
        let mut width = 0.0;
        let pal = crate::theme::ThemeMode::Dark.palette();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(150.0, 400.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                crate::ui::materials::material_row(ui, &pal, id, 123_456, 0.5, false, |_, _| {});
                width = ui.min_rect().width();
            });
        });
        out.textures_delta.clear();
        assert!(width <= 150.0, "{width}");
    }

    #[test]
    fn pill_span_stays_in_viewport_right_of_rail() {
        for width in [160.0, 240.0, 900.0] {
            let rect = egui::Rect::from_min_size(egui::pos2(270.0, 40.0), egui::vec2(width, 500.0));
            let span = crate::ui::viewport_hud::pill_span(rect);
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
        let icons: Vec<_> = Tool::ALL
            .iter()
            .map(|t| crate::ui::overlays::tool_icon(*t))
            .collect();
        assert!(icons.iter().all(|i| !i.is_empty()));
        let unique: std::collections::HashSet<_> = icons.iter().collect();
        assert_eq!(unique.len(), Tool::ALL.len());
    }
}
