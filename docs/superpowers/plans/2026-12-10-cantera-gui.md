# cantera GUI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A native desktop app `cantera-gui` that previews a model's block conversion in 3D with real game textures, re-runs it live as parameters change, lets the user replace and edit blocks with undo/redo, and exports exactly what is shown as `.schem` / `.litematic`.

**Architecture:** `cantera-core` gains a staged, cached, cancellable `Pipeline` (which `convert()` is rebuilt on), a `TextureLibrary` sharing the jar/model resolver with `colors build`, and a pure edit layer (`EditedGrid` + `EditStack`). The new crate `cantera-gui` (eframe/egui, wgpu backend) keeps every non-drawing concern in pure, unit-tested modules (`state`, `jobs`, `settings`, `tools`, `view/{camera,mesher,atlas,pick}`); only `app.rs` and `view/render.rs` touch egui/wgpu.

**Tech Stack:** Rust stable (1.100 on this machine, toolchain `stable-x86_64-pc-windows-gnu`, D19). New deps in `cantera-gui`: `eframe` (features `wgpu`, `persistence`; no `glow`), `egui_wgpu` (same version as eframe), `bytemuck` (`derive`), `rfd`, `serde`, `glam` 0.29, `rayon`, `image` 0.25 (`default-features = false`, `png`); dev: `tempfile`, `zip` 2 (`deflate`). Use the latest eframe release that compiles in Task 1 and pin that exact minor in `Cargo.toml`.

**Spec:** `docs/superpowers/specs/2026-12-10-cantera-gui-design.md` (decisions G1–G18). The v1 spec `2026-12-10-cantera-design.md` (D1–D28) still applies.

## Global Constraints

- License `MIT OR Apache-2.0` via `license.workspace = true` in the new `Cargo.toml`.
- UI text, code, identifiers in **English** (G8); design docs stay in Spanish.
- `cantera-core` never prints and never depends on egui/eframe/wgpu/rfd.
- `cantera convert` output (files, stdout, stderr text) must not change: every existing test in `crates/cantera-core/tests/pipeline.rs` and `crates/cantera-cli/tests/cli.rs` stays green unmodified.
- Air is palette/name index 0, id `"minecraft:air"`; cell index order `x + z·W + y·W·L`.
- Face order everywhere: `+X, -X, +Y, -Y, +Z, -Z` (east, west, up, down, south, north).
- Chunk size `16³`; slider debounce `200 ms`; preview face cap `12_000_000`; undo memory limit `256 * 1024 * 1024` bytes; atlas tile padding 1 px per side; atlas side ≤ `8192`.
- No Mojang data in the repo or in test fixtures; fake jars are generated in tests.
- CI (`fmt --check`, `clippy --workspace --all-targets -D warnings`, `test --workspace`) on Windows, macOS, Linux.
- Decisions G9–G18 were fixed while writing this plan and are already in the spec. Any further decision goes into the spec's decision log (next free `G`, starting at G19) in the same commit as the code that makes it (Ian's rule).
- On `main`: commit after every task. No push unless asked. Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **A stale job overwriting a newer one** — the user drags a slider, an old slow conversion finishes last and its grid replaces the newer one. Expected: only the latest generation is ever applied. Tests in Task 9 (`stale_generation_is_dropped`) and Task 10 (`older_generation_does_not_replace_newer`).
2. **Edits silently lost or corrupted on a palette-only change** — base recomputed with a different palette (different `u16` indices) must keep every edit at its position with its block id. Test in Task 5 (`rebase_keeps_overlay_with_new_palette_indices`) and Task 10.
3. **Cached sample hides warnings** — after a grid-only change the cached sample must still surface load/height warnings in the status bar. Test in Task 3 (`cache_hit_keeps_sample_warnings`).
4. **High-resolution resource packs blowing the atlas past GPU limits** (512 px textures × ~1000 blocks). Expected: tile size halves until the atlas fits 8192, never a wgpu panic. Test in Task 7 (`huge_tiles_shrink_to_fit`).
5. **Export not matching the preview** — exported file must equal `materialize()` of the edited grid, including removed blocks (air) and blocks placed outside the original palette. Test in Task 10 (`export_matches_materialize`).

---

## File map

```
crates/cantera-core/src/
  report.rs     + Report::is_cancelled, impl Display for Warning, format_count   (Task 2)
  error.rs      + CanteraError::Cancelled                                         (Task 2)
  sample.rs     + sample_surface_with (cancellable)                               (Task 2)
  grid.rs       build_grid polls cancellation                                     (Task 2)
  pipeline.rs   ModelParams, GridParams, Resolved, Sampled, Pipeline, match_grid  (Task 3)
  export/mod.rs + write_file                                                      (Task 3)
  lib.rs        convert() rebuilt on pipeline                                     (Task 3)
  assets.rs     jar/pack layers + blockstate/model/texture resolver (from colorgen) (Task 4)
  textures.rs   TextureLibrary, BlockFaces, FaceTexture                           (Task 4)
  colorgen.rs   uses assets.rs                                                    (Task 4)
  edit.rs       CellChange, EditKind, Edit, EditedGrid, EditStack                 (Task 5)
crates/cantera-cli/src/{report.rs,summary.rs}  use core Display / format_count     (Task 2)
crates/cantera-gui/
  Cargo.toml
  src/main.rs          eframe::run_native, NativeOptions, GPU error screen
  src/app.rs           CanteraApp: panels, menus, dialogs (no domain logic)
  src/jobs.rs          Worker thread, generations, Debouncer
  src/state.rs         Project: params, EditedGrid, EditStack, warnings, export
  src/settings.rs      Settings (persisted), .minecraft detection
  src/tools.rs         Tool, apply_tool
  src/test_support.rs  #[cfg(test)] fixtures: cube STL, wool table, fake jar
  src/view/{mod.rs,camera.rs,mesher.rs,atlas.rs,pick.rs,render.rs}
.github/workflows/ci.yml   Linux system packages for winit/wgpu/rfd
```

---

## Milestone 0 — Build feasibility

### Task 1: `cantera-gui` crate opens a window (GNU toolchain + CI)

**Files:**
- Create: `crates/cantera-gui/Cargo.toml`, `crates/cantera-gui/src/main.rs`
- Modify: `.github/workflows/ci.yml`, `docs/superpowers/specs/2026-12-10-cantera-gui-design.md`

**Interfaces:**
- Produces: binary `cantera-gui`; `main.rs` calls `eframe::run_native("cantera", NativeOptions { renderer: eframe::Renderer::Wgpu, depth_buffer: 24, viewport: ViewportBuilder::default().with_inner_size([1280.0, 800.0]).with_drag_and_drop(true), .. }, ...)` with a placeholder `App` that shows `"cantera"` in a `CentralPanel`.

- [x] **Step 1:** Create the crate (`[[bin]] name = "cantera-gui"`, deps from the header; `cantera-core = { path = "../cantera-core" }`). Run (Bash, PATH per memory: `~/.cargo/bin` and `/c/msys64/ucrt64/bin`): `cargo build -p cantera-gui`. Expected: builds.
- [x] **Step 2:** Run `cargo run -p cantera-gui`. Expected: a 1280×800 window titled "cantera" shows the placeholder text; closing it exits with code 0.
- [x] **Step 3: If Step 1 or 2 fails on GNU**, stop and ask Ian (spec risk 1): either install MSVC Build Tools (UAC) or build the GUI only with MSVC. Record the outcome as a decision.
- [x] **Step 4:** In `ci.yml`, before the Clippy step add, for `ubuntu-latest` only: `sudo apt-get update && sudo apt-get install -y libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libgtk-3-dev libssl-dev`.
- [x] **Step 5:** Run `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`. Expected: all green.
- [x] **Step 6:** Append G19 to the spec's decision log: eframe/egui_wgpu/rfd versions pinned and "GNU toolchain builds and runs the GUI" (or the Step 3 outcome). Change spec status line to "plan escrito; en implementación".
- [x] **Step 7: Commit** `feat(gui): add cantera-gui crate with an empty window`

---

## Milestone 1 — Core

### Task 2: Cancellation and shared report text

**Files:**
- Modify: `crates/cantera-core/src/{report.rs,error.rs,sample.rs,grid.rs,lib.rs}`, `crates/cantera-cli/src/{report.rs,summary.rs}`

**Interfaces:**
- Produces:
  - `trait Report { ...; fn is_cancelled(&self) -> bool { false } }`
  - `CanteraError::Cancelled` with message `"cancelled"`
  - `pub fn sample_surface_with(mesh: &Mesh, dims: UVec3, report: &dyn Report) -> Result<SurfaceMap>`; existing `sample_surface(mesh, dims)` becomes `sample_surface_with(mesh, dims, &NoReport).expect(..)` (no other call sites change)
  - `build_grid` returns `Err(Cancelled)` when cancelled
  - `impl std::fmt::Display for Warning` (the exact strings now in the CLI's `describe`)
  - `pub fn format_count(n: u64) -> String` in `report.rs`, re-exported from `lib.rs`

- [x] **Step 1: Write failing tests** in `sample.rs` and `grid.rs`:

```rust
struct CancelNow(AtomicUsize);
impl Report for CancelNow {
    fn progress(&self, _: Stage, _: u64, _: u64) {}
    fn warn(&self, _: Warning) {}
    fn is_cancelled(&self) -> bool { self.0.fetch_add(1, Ordering::Relaxed); true }
}

#[test] fn sampling_stops_when_cancelled() {
    let mut mesh = unit_cube_mesh(false);
    let dims = normalize(&mut mesh, Up::Y, SizeSpec::Size(200)).unwrap();
    let r = CancelNow(AtomicUsize::new(0));
    assert!(matches!(sample_surface_with(&mesh, dims, &r), Err(CanteraError::Cancelled)));
    assert!(r.0.load(Ordering::Relaxed) >= 1);
}
#[test] fn matching_stops_when_cancelled() { /* red_cube(false) at Size(10), build_grid with CancelNow → Err(Cancelled) */ }
#[test] fn not_cancelled_sampling_matches_old_function() { /* sample_surface_with(.., &NoReport).unwrap() == sample_surface(..) */ }
```

Move the two `format_count` tests from `cantera-cli/src/summary.rs` into `report.rs` unchanged, and add `warning_text_is_unchanged`: `Warning::InteriorIgnored.to_string() == "--interior has no effect without --fill solid"` and `Warning::ExceedsWorldHeight { height: 400 }.to_string() == "the model is 400 blocks tall, above Minecraft's build height of 384"`.

- [x] **Step 2:** `cargo test -p cantera-core` → FAIL (missing items).
- [x] **Step 3: Implement.** `sample_surface_with` uses rayon `try_fold`/`try_reduce`, checking `report.is_cancelled()` every 4096 triangles (`t % 4096 == 0`). `build_grid` checks at the existing `done % 65_536 == 0` point and once before and after `interior_cells`. CLI: `describe(&w)` → `w.to_string()`; `summary.rs` imports `cantera_core::format_count`.
- [x] **Step 4:** `cargo test --workspace` → all PASS (CLI tests prove the text is unchanged).
- [x] **Step 5: Commit** `feat(core): cancellable sampling and matching; share warning text`

### Task 3: Staged `Pipeline`; `convert()` rebuilt on it

**Files:**
- Create: `crates/cantera-core/src/pipeline.rs`
- Modify: `crates/cantera-core/src/{lib.rs,export/mod.rs,mesh.rs,blocks.rs,transform.rs,grid.rs}`
- Test: `crates/cantera-core/src/pipeline.rs` (unit), `crates/cantera-core/tests/pipeline.rs` (existing, unchanged)

**Interfaces:**
- Consumes: `sample_surface_with`, `build_grid`, `build_palette`, `version::{find,latest}`, `load::load`, `transform::{normalize,default_up}`, `grid::check_size`.
- Produces (all re-exported from `lib.rs`):

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelParams { pub size: SizeSpec, pub up: Option<Up> }          // Default: Size(64), None
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridParams {
    pub fill: FillMode, pub interior: Option<String>, pub palette: PaletteSource,
    pub exclude: BTreeSet<String>,                                          // G9: full ids removed by "Exclude"
    pub block: Option<String>, pub mc_version: Option<String>, pub colors: Option<PathBuf>,
}                                                                           // Default: Hollow, None, Preset("all"), {}, None, None, None
pub struct Resolved { pub mc: &'static McVersion, pub table: BlockTable, pub palette: Palette,
                      pub fill: FillMode, pub force: Option<String>, pub interior: Option<String> }
pub struct Sampled { pub dims: UVec3, pub surface: SurfaceMap, pub warnings: Vec<Warning> }
impl GridParams { pub fn resolve(&self, report: &dyn Report) -> Result<Resolved>; }
pub fn match_grid(s: &Sampled, r: &Resolved, report: &dyn Report) -> Result<BlockGrid>;
pub struct Pipeline { /* path, mesh, load_warnings, cache: Option<(ModelParams, Arc<Sampled>)> */ }
impl Pipeline {
    pub fn open(path: &Path, report: &dyn Report) -> Result<Self>;          // emits Stage::Load 0/1 and 1/1
    pub fn path(&self) -> &Path;
    pub fn load_warnings(&self) -> &[Warning];
    pub fn sample(&mut self, p: &ModelParams, report: &dyn Report) -> Result<Arc<Sampled>>;
    pub fn grid(&self, s: &Sampled, g: &GridParams, report: &dyn Report) -> Result<BlockGrid>; // resolve + match_grid
}
// export/mod.rs
pub fn write_file(grid: &BlockGrid, mc: &McVersion, path: &Path) -> Result<()>; // format from extension, litematic name = file stem or "cantera", written from memory (D27)
```

- Derives added: `Clone` on `Mesh`, `Material`, `Texture`; `Debug, Clone, PartialEq, Serialize, Deserialize` on `PaletteSource`, `SizeSpec`, `Up`, `FillMode`.
- `resolve` drops `exclude` ids from the built palette; an empty result → `EmptyPalette`.
- `sample`: on a cache miss clones the mesh, `normalize`, `check_size`, pushes `ExceedsWorldHeight` into `Sampled.warnings` **and** emits it, emits `Stage::Sample` 0/1 and 1/1. On a hit returns the same `Arc` and emits nothing.

- [x] **Step 1: Write failing tests** in `pipeline.rs` (fixture: `write_cube_obj` via `#[path = "../tests/common/mod.rs"] mod common;` the way existing unit tests share it, plus the wool table from `tests/pipeline.rs` copied as a helper):

```rust
#[test] fn same_model_params_reuse_the_cache() {
    let mut p = Pipeline::open(&cube, &NoReport).unwrap();
    let a = p.sample(&ModelParams::default(), &NoReport).unwrap();
    let b = p.sample(&ModelParams::default(), &NoReport).unwrap();
    assert!(Arc::ptr_eq(&a, &b));
    let c = p.sample(&ModelParams { size: SizeSpec::Size(8), up: None }, &NoReport).unwrap();
    assert!(!Arc::ptr_eq(&a, &c)); assert_eq!(c.dims, UVec3::splat(8));
}
#[test] fn changing_grid_params_does_not_resample() { /* StageLog report: second sample()+grid() with different fill logs no Stage::Sample */ }
#[test] fn cache_hit_keeps_sample_warnings() { /* Height(400) → s.warnings contains ExceedsWorldHeight{height:400}; second sample() returns same Arc, warnings still there */ }
#[test] fn exclude_removes_blocks_from_the_palette() { /* wool preset, exclude {"minecraft:red_wool"} → resolved palette has 15 blocks, none red */ }
#[test] fn excluding_everything_is_empty_palette() { /* all 16 wools excluded → Err(EmptyPalette) */ }
#[test] fn write_file_picks_format_from_extension() { /* sample_grid → a.schem gunzips with Width=2; a.litematic too; a.nbt → Err(UnsupportedFormat) and no file */ }
#[test] fn grid_params_roundtrip_json() { /* serde_json to_string/from_str == original */ }
```

- [x] **Step 2:** `cargo test -p cantera-core pipeline` → FAIL.
- [x] **Step 3: Implement** `pipeline.rs` and `write_file`; rewrite `convert()` as: `OutputFormat::from_path` → `GridParams::resolve` (validates version/table/palette before loading, as today) → `Pipeline::open` → `sample` → `match_grid` → `Stage::Export` 0/1 → `write_file` → 1/1 → `ConvertSummary`.
- [x] **Step 4:** `cargo test --workspace` → all PASS, including the untouched integration and CLI tests (G6).
- [x] **Step 5: Commit** `feat(core): staged cached pipeline; convert built on it`

### Task 4: Shared asset resolver and `TextureLibrary`

**Files:**
- Create: `crates/cantera-core/src/assets.rs`, `crates/cantera-core/src/textures.rs`
- Modify: `crates/cantera-core/src/{colorgen.rs,lib.rs}`

**Interfaces:**
- Produces:
  - `assets.rs` (`pub(crate)`): `Layers` (moved), `open_zip(path) -> Result<ZipArchive<File>>`, `read_version(zip) -> Result<(String, i64), String>` (moved), `face_textures(layers: &mut Layers, block: &str) -> Option<[String; 6]>` returning texture **paths** in the global face order (`All`: all ×6; `Column`: side, side, end, end, side, side; `BottomTop`: side, side, top, bottom, side, side; `Full`: east, west, up, down, south, north), built from the moved `blockstate_model`/`resolve_model`/`resolve_texture`/`texture_path`.
  - `textures.rs` (public, re-exported):

```rust
pub struct FaceTexture { pub key: String /* texture path, dedup key */, pub image: Texture /* first frame */ }
pub struct BlockFaces { pub faces: [Arc<FaceTexture>; 6] }
pub struct TextureLibrary { /* Layers + HashMap<String, Option<Arc<FaceTexture>>> */ }
impl TextureLibrary {
    pub fn open(jars: &[PathBuf], packs: &[PathBuf]) -> Result<Self>; // layers: packs last-first, then jars newest world_version first (G13); no jars → Err(ColorTable)
    pub fn faces(&mut self, block_id: &str) -> Option<BlockFaces>;     // accepts "stone" or "minecraft:stone"
}
```

  - `colorgen::block_color` now = `face_textures` + `mean_linear` per path (cache unchanged). Output identical.

- [x] **Step 1: Write failing tests** in `textures.rs`. Move colorgen's `png`/`solid`/`Zip` test helpers into `#[cfg(test)] pub(crate) mod test_jar` inside `assets.rs` so both modules use **the same fixtures**; add `Zip::cube_bottom_top(name, top, bottom, side)`.

```rust
#[test] fn cube_all_has_six_equal_faces()        // stone: 6 faces, same Arc key, pixel == [100,100,100,255]
#[test] fn column_puts_ends_on_y()                // oak_log: faces[2],[3] red (top), faces[0],[1],[4],[5] blue
#[test] fn bottom_top_faces()                     // +Y top, -Y bottom, sides side
#[test] fn animated_texture_uses_first_frame()    // 2×4 strip → image 2×2 with the first frame's color
#[test] fn resource_pack_overrides_jar()          // pack stone.png green → faces green
#[test] fn newest_jar_wins()                      // two jars (world 3000 / 4000) with different stone → the 4000 one
#[test] fn unknown_block_is_none()                // "minecraft:nope" → None; "oak_stairs" (non-cube) → None
#[test] fn mean_of_faces_equals_colors_build()    // for each block in fake_jar: srgb(mean linear of 6 faces) == build_table(..).get(id).rgb
#[test] fn no_jars_is_an_error()                  // open(&[], &[]) → Err(ColorTable)
```

- [x] **Step 2:** `cargo test -p cantera-core textures` → FAIL.
- [x] **Step 3: Implement** the move and `TextureLibrary`. First frame = top `width × width` rows, same as `mean_linear`.
- [x] **Step 4:** `cargo test -p cantera-core` → all PASS, including every existing `colorgen` test unchanged in its assertions.
- [x] **Step 5: Commit** `feat(core): texture library sharing the colors-build resolver`

### Task 5: Edit layer (`edit.rs`)

**Files:**
- Create: `crates/cantera-core/src/edit.rs`; Modify: `lib.rs` (re-export)

**Interfaces:**
- Produces:

```rust
pub type BlockRef = u32;                                   // index into EditedGrid::names(); 0 = air
#[derive(Debug, Clone, PartialEq)]
pub struct CellChange { pub pos: UVec3, pub before: Option<BlockRef> /* None = base shows through */, pub after: BlockRef }
#[derive(Debug, Clone, PartialEq)]
pub enum EditKind { Place, Remove, Paint, Replace { from: String, to: String } }
#[derive(Debug, Clone, PartialEq)]
pub struct Edit { pub kind: EditKind, pub changes: Vec<CellChange> }
#[derive(Clone)]
pub struct EditedGrid { /* base: Arc<BlockGrid>, names: Vec<String>, index: HashMap<String,u32>, base_map: Vec<u32>, overlay: HashMap<UVec3, u32> */ }
impl EditedGrid {
    pub fn new(base: Arc<BlockGrid>) -> Self;
    pub fn size(&self) -> UVec3;
    pub fn base(&self) -> &Arc<BlockGrid>;
    pub fn cell(&self, p: UVec3) -> BlockRef;              // overlay, else base via base_map
    pub fn names(&self) -> &[String];                      // append-only: refs stay valid across rebase
    pub fn intern(&mut self, id: &str) -> BlockRef;
    pub fn plan_set(&self, kind: EditKind, cells: &[(UVec3, BlockRef)]) -> Edit; // skips no-op cells and out-of-bounds
    pub fn plan_replace(&mut self, from: &str, to: &str) -> Edit;               // every cell whose cell() is `from`
    pub fn apply(&mut self, e: &Edit);                     // overlay[pos] = after
    pub fn revert(&mut self, e: &Edit);                    // reverse order; before None → remove overlay entry
    pub fn rebase(&mut self, base: Arc<BlockGrid>) -> bool; // false (nothing changed) if size differs
    pub fn overlay_len(&self) -> usize;
    pub fn overlay_blocks(&self) -> BTreeSet<&str>;
    pub fn counts(&self) -> Vec<(String, u64)>;            // base counts adjusted by overlay, same order as BlockGrid::counts
    pub fn materialize(&self) -> BlockGrid;                // air at 0, only used ids
}
pub struct EditStack { /* done: VecDeque<Edit>, undone: Vec<Edit>, bytes: usize, limit: usize */ }
impl EditStack {
    pub const DEFAULT_LIMIT: usize = 256 * 1024 * 1024;
    pub fn new(limit_bytes: usize) -> Self;
    pub fn push(&mut self, grid: &mut EditedGrid, e: Edit) -> bool; // applies, clears redo; true if oldest history was trimmed; empty edits ignored
    pub fn undo(&mut self, grid: &mut EditedGrid) -> bool;
    pub fn redo(&mut self, grid: &mut EditedGrid) -> bool;
    pub fn len(&self) -> usize; pub fn is_empty(&self) -> bool; pub fn clear(&mut self);
}
```

  Edit size for the limit: `changes.len() * size_of::<CellChange>()` plus `from`/`to` lengths.

- [x] **Step 1: Write failing tests** (base = `export::test_support::sample_grid()` and a 3×3×3 all-stone grid):

```rust
#[test] fn place_remove_paint_change_cells()
#[test] fn undo_then_redo_restores_exact_grids()   // materialize() after undo == before push; after redo == after push
#[test] fn replace_touches_only_source_cells()     // plan_replace("minecraft:stone","minecraft:dirt"): changes.len()== stone count; others untouched
#[test] fn materialize_equals_applying_in_order()  // 3 edits pushed; compare with a manual BlockGrid built cell by cell
#[test] fn counts_match_materialize()              // after edits: counts() == materialize().counts()
#[test] fn rebase_keeps_overlay_with_new_palette_indices() // new base: same size, palette reordered/other ids; edited cells unchanged by id; unedited follow new base
#[test] fn undone_edit_reveals_new_base()           // push, rebase, undo → cell == new base value
#[test] fn rebase_rejects_other_size()              // returns false, grid unchanged
#[test] fn memory_limit_trims_oldest_history_not_result() // limit fits ~2 edits; push 3 → true; len()==2; materialize still has all 3
#[test] fn noop_and_out_of_bounds_cells_are_skipped()
```

- [x] **Step 2:** `cargo test -p cantera-core edit` → FAIL.
- [x] **Step 3: Implement.**
- [x] **Step 4:** `cargo test -p cantera-core` → PASS.
- [x] **Step 5: Commit** `feat(core): edit layer with undo/redo over an immutable base grid`

---

## Milestone 2 — Viewer, parameters, export

### Task 6: Chunk mesher

**Files:** Create: `crates/cantera-gui/src/view/{mod.rs,mesher.rs}`, `crates/cantera-gui/src/test_support.rs`

**Interfaces:**
- Produces:

```rust
pub const CHUNK: u32 = 16;
pub trait Voxels { fn size(&self) -> UVec3; fn block(&self, p: UVec3) -> u32; } // 0 = air
impl Voxels for cantera_core::EditedGrid { /* cell() */ }
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct Quad { pub cell: UVec3, pub face: u8 /* 0..6, global order */, pub block: u32 }
pub fn chunk_count(size: UVec3) -> UVec3;                        // ceil(size / 16)
pub fn mesh_chunk(v: &impl Voxels, chunk: UVec3) -> Vec<Quad>;   // face visible iff neighbor out of bounds or air
pub fn mesh_all(v: &(impl Voxels + Sync)) -> HashMap<UVec3, Vec<Quad>>; // rayon over chunks; empty chunks omitted
pub fn dirty_chunks(size: UVec3, cells: impl IntoIterator<Item = UVec3>) -> BTreeSet<UVec3>; // + neighbor chunk when the cell is on a chunk boundary
```

- [x] **Step 1: Write failing tests** with a `struct Dense { size, cells: Vec<u32> }` test `Voxels`:

```rust
#[test] fn solid_cube_has_only_outer_faces()   // 10³ all 1 → total quads == 6 * 100
#[test] fn no_faces_between_adjacent_blocks()  // two cells side by side → 10 quads
#[test] fn chunk_corner_and_edge()             // 17×17×17 solid: chunk (1,1,1) holds the single corner cell → 3 quads (+X,+Y,+Z)
#[test] fn single_cell_has_six_faces_in_order() // faces 0..6 present once each
#[test] fn edit_marks_only_touched_chunks()    // size 48³: cell (20,20,20) → {(1,1,1)}; cell (16,5,31) → {(1,0,1),(0,0,1),(1,0,2)}
```

- [x] **Step 2:** `cargo test -p cantera-gui mesher` → FAIL.
- [x] **Step 3: Implement.**
- [x] **Step 4:** → PASS. **Step 5: Commit** `feat(gui): chunked visible-face mesher`

### Task 7: Texture atlas

**Files:** Create: `crates/cantera-gui/src/view/atlas.rs`

**Interfaces:**
- Consumes: `cantera_core::{BlockFaces, BlockTable, Texture}`.
- Produces:

```rust
pub const MAX_SIDE: u32 = 8192;
pub struct Atlas { pub side: u32, pub tile: u32, pub rgba: Vec<u8>, slots: HashMap<String, [f32; 4]> /* u0,v0,u1,v1 */ }
impl Atlas {
    /// One slot per distinct key. Tile = most common texture width; scaled (nearest) to fit; halved until the atlas fits MAX_SIDE.
    pub fn build(tiles: Vec<(String, Texture)>) -> Atlas;
    pub fn uv(&self, key: &str) -> Option<[f32; 4]>;
}
/// Six atlas keys for a block: texture keys when `faces` is Some, else `"#rrggbb"` from the table color (G3).
pub fn block_keys(id: &str, faces: Option<&BlockFaces>, table: &BlockTable) -> [String; 6];
pub fn flat_tile(rgb: [u8; 3]) -> (String, Texture);       // 16×16 solid, key "#rrggbb"
```

  Slot layout: `(tile + 2)` px cells in a square grid of `ceil(sqrt(n))` columns, power-of-two side; the 1 px border repeats the edge pixels; UVs point at the inner tile; alpha forced to 255.

- [x] **Step 1: Write failing tests:**

```rust
#[test] fn identical_keys_share_one_slot()     // 3 tiles, two with key "a" → 2 slots; uv("a") same for both
#[test] fn border_repeats_edge_pixels()        // 2×2 checker tile: pixel left of slot == tile's left column; corners too
#[test] fn mixed_sizes_scale_to_most_common()  // three 16² + one 32² → tile == 16; 32² slot sampled == its downscale
#[test] fn huge_tiles_shrink_to_fit()          // 1200 tiles of 512² → side <= MAX_SIDE and tile < 512
#[test] fn missing_faces_use_table_color()     // block_keys(id, None, table) == ["#a02722"; 6] for red_wool
```

- [x] **Step 2–4:** FAIL → implement → PASS (`cargo test -p cantera-gui atlas`).
- [x] **Step 5: Commit** `feat(gui): texture atlas with bleed padding and flat-color fallback`

### Task 8: Orbit camera

**Files:** Create: `crates/cantera-gui/src/view/camera.rs`

**Interfaces:**
- Produces:

```rust
pub struct OrbitCamera { pub target: Vec3, pub yaw: f32, pub pitch: f32, pub distance: f32 }
impl OrbitCamera {
    pub fn framing(size: UVec3) -> Self;                 // target = size/2; distance fits the bounding sphere at 45° vfov; yaw 45°, pitch 30°
    pub fn orbit(&mut self, delta: Vec2);                // 0.01 rad per px; pitch clamped to ±89°
    pub fn pan(&mut self, delta: Vec2);                  // moves target in the view plane, scaled by distance
    pub fn zoom(&mut self, scroll: f32);                 // distance *= 0.9^scroll, clamped to [1, 10_000]
    pub fn eye(&self) -> Vec3;
    pub fn view_proj(&self, aspect: f32) -> Mat4;        // perspective_rh 45°, near 0.1, far distance*4+1000 (wgpu depth 0..1)
    pub fn ray(&self, ndc: Vec2, aspect: f32) -> (Vec3, Vec3); // origin, unit dir
}
```

- [x] **Step 1: Write failing tests:** `framing_centers_the_model` (target == (5,10,15) for size (10,20,30); every corner projects inside NDC ±1), `center_ray_hits_target` (ray(Vec2::ZERO) passes within 1e-3 of target), `pitch_is_clamped` (orbit by huge y → |pitch| ≤ 89°), `zoom_is_clamped`.
- [x] **Step 2–4:** FAIL → implement → PASS.
- [x] **Step 5: Commit** `feat(gui): orbit camera`

### Task 9: Background jobs

**Files:** Create: `crates/cantera-gui/src/jobs.rs`; Modify: `test_support.rs` (`write_cube_stl(dir) -> PathBuf`, `write_wool_table(dir) -> PathBuf`, `fake_jar(dir) -> PathBuf` with `stone` and `red_wool` cube_all)

**Interfaces:**
- Consumes: `Pipeline`, `GridParams::resolve`, `match_grid`, `TextureLibrary`, `colorgen::build_table`, `Report`.
- Produces:

```rust
pub enum Job {
    Convert { path: PathBuf, model: ModelParams, grid: GridParams },
    Textures { jars: Vec<PathBuf>, packs: Vec<PathBuf>, ids: Vec<String> },
    BuildColors { jars: Vec<PathBuf>, packs: Vec<PathBuf>, output: PathBuf },
}
pub struct Converted {
    pub path: PathBuf, pub model: ModelParams, pub grid: GridParams,
    pub base: Arc<BlockGrid>, pub mc: &'static McVersion, pub table: Arc<BlockTable>,
    pub warnings: Vec<Warning>,                        // load + sample + grid, de-duplicated, in order
}
pub enum Output { Converted(Converted), Textures(Vec<(String, Option<BlockFaces>)>), ColorsBuilt(PathBuf) }
pub enum Event {
    Progress { gen: u64, stage: Stage, done: u64, total: u64 },
    Done { gen: u64, result: Result<Output, CanteraError> },
}
pub struct Worker { /* thread, Sender<(u64, Job)>, Receiver<Event>, Arc<AtomicU64> latest per lane */ }
impl Worker {
    pub fn spawn(ctx_repaint: Box<dyn Fn() + Send + Sync>) -> Self;   // repaint callback after every event
    pub fn submit(&mut self, job: Job) -> u64;                        // new generation for that job's lane; cancels the older one
    pub fn poll(&mut self) -> Vec<Event>;                              // non-blocking; drops events of non-latest generations
    pub fn wait(&mut self, timeout: Duration) -> Option<Event>;        // tests only (#[cfg(test)])
}
pub struct Debouncer<T> { /* delay, pending: Option<(Instant, T)> */ }
impl<T> Debouncer<T> {
    pub fn new(delay: Duration) -> Self;                     // app uses 200 ms
    pub fn push(&mut self, now: Instant, value: T);          // replaces pending, restarts timer
    pub fn poll(&mut self, now: Instant) -> Option<T>;       // Some once `delay` passed since the last push
}
```

  Lanes: `Convert` and `Textures`/`BuildColors` have independent generation counters (a texture load does not cancel a conversion). The worker thread keeps one `Pipeline` (re-opened only when `path` changes) and one `TextureLibrary` (re-opened when jars/packs change). `Report` impl: forwards progress as events, collects warnings, `is_cancelled = latest[lane] != gen`.

- [x] **Step 1: Write failing tests:**

```rust
#[test] fn convert_job_produces_a_grid()           // cube STL, wool table → Done Ok(Converted) with base.size == (16,16,16) for Size(16)
#[test] fn stale_generation_is_dropped()           // submit Size(200) then Size(8) at once; collect until Done for gen 2; no Done{gen:1} ever returned by poll
#[test] fn failure_is_reported_not_panicked()      // grid.block = Some("minecraft:nope") → Done Err(UnknownBlock)
#[test] fn textures_job_returns_faces()            // fake_jar, ids ["minecraft:stone","minecraft:nope"] → [Some, None]
#[test] fn debounce_groups_changes()               // push at t0, t0+100ms, poll at t0+250ms → None, poll at t0+300ms → Some(last value), then None
```

- [x] **Step 2–4:** FAIL → implement → PASS (`cargo test -p cantera-gui jobs`).
- [x] **Step 5: Commit** `feat(gui): background worker with generations, cancellation and debounce`

### Task 10: Project state

**Files:** Create: `crates/cantera-gui/src/state.rs`

**Interfaces:**
- Consumes: `Converted`, `EditedGrid`, `EditStack`, `export::write_file`.
- Produces:

```rust
pub struct Project {
    pub path: Option<PathBuf>, pub model: ModelParams, pub grid: GridParams,
    pub edited: Option<EditedGrid>, pub history: EditStack,
    pub mc: Option<&'static McVersion>, pub table: Option<Arc<BlockTable>>,
    pub warnings: Vec<Warning>, pub notices: Vec<String>, pub error: Option<String>,
    pub applied_gen: u64, pub unsaved: bool,
}
pub enum Applied { Fresh /* new base, remesh all */, Rebased /* same geometry, remesh all, edits kept */, Ignored }
impl Project {
    pub fn new(model: ModelParams, grid: GridParams) -> Self;
    /// Some(n) when moving to `path`/`model` changes geometry and n > 0 edits would be lost.
    pub fn discards_edits(&self, path: &Path, model: &ModelParams) -> Option<usize>;
    pub fn apply(&mut self, gen: u64, c: Converted) -> Applied;     // gen < applied_gen → Ignored; same path+model and same size → rebase; else reset edits+history
    pub fn fail(&mut self, e: &CanteraError);                       // sets error (Cancelled → nothing); keeps edited grid
    pub fn edit(&mut self, e: Edit) -> Vec<UVec3>;                  // pushes, sets unsaved, returns changed cells (for dirty_chunks); trim → notice
    pub fn undo(&mut self) -> Vec<UVec3>; pub fn redo(&mut self) -> Vec<UVec3>;
    pub fn export(&mut self, path: &Path) -> cantera_core::Result<()>; // materialize + write_file with self.mc; clears unsaved
}
pub fn error_message(e: &CanteraError) -> Option<String>;   // None for Cancelled; "--size, --height or --scale" → "the size, height or scale"
pub fn materials_text(counts: &[(String, u64)]) -> String;  // one "id count" line per block, count via format_count, ids without "minecraft:"
```

  After `Rebased`, every overlay block id not in the resolved palette (and not air) adds a notice `"edited block {id} is not in the current palette; kept as is"`.

- [x] **Step 1: Write failing tests** (build `Converted` by hand from small `BlockGrid`s):

```rust
#[test] fn palette_change_keeps_edits()
#[test] fn size_change_needs_confirmation_and_resets() // discards_edits == Some(1); apply with new size → Fresh, overlay_len()==0, history empty
#[test] fn older_generation_does_not_replace_newer()   // apply(5,..) then apply(4,..) → Ignored, base still gen 5's
#[test] fn failure_keeps_last_grid()                    // fail(TooLarge) → error Some, edited unchanged; fail(Cancelled) → error None
#[test] fn error_message_drops_cli_flags()
#[test] fn export_matches_materialize()                 // edits incl. a remove and a block not in base palette; export .schem and .litematic; re-read with fastnbt (dev-dep) → dims, palette and block data equal materialize()
#[test] fn materials_text_format()                      // [("minecraft:stone",130)] → "stone 130 (2 stacks + 2)\n"
#[test] fn edited_block_outside_palette_gets_notice()
```

- [x] **Step 2–4:** FAIL → implement → PASS. Add `fastnbt`, `flate2`, `serde` to dev-deps if needed for the re-read.
- [x] **Step 5: Commit** `feat(gui): project state with edit rebase rules and export`

### Task 11: wgpu renderer

**Files:** Create: `crates/cantera-gui/src/view/render.rs`

**Interfaces:**
- Consumes: `Quad`, `Atlas`, `OrbitCamera::view_proj`.
- Produces:

```rust
#[repr(C)] #[derive(Pod, Zeroable, Clone, Copy)]
pub struct Vertex { pub pos: [f32; 3], pub uv: [f32; 2], pub shade: f32, pub block: u32 }
pub fn quad_vertices(q: &Quad, uv: [f32; 4]) -> [Vertex; 4];   // CCW from outside; shade +Y 1.0, -Y 0.5, ±X 0.8, ±Z 0.6 (G17)
pub struct SceneResources { /* pipeline, bind groups, atlas texture, per-chunk (vbuf, ibuf, count), uniforms */ }
impl SceneResources {
    pub fn new(rs: &egui_wgpu::RenderState) -> Self;            // inserted into rs.renderer.write().callback_resources
    pub fn set_atlas(&mut self, device, queue, atlas: &Atlas);
    pub fn set_chunk(&mut self, device, chunk: UVec3, quads: &[Quad], uv: impl Fn(&Quad) -> [f32; 4]);
    pub fn clear_chunks(&mut self);
    pub fn face_count(&self) -> u64;
}
pub struct SceneCallback { pub view_proj: Mat4, pub highlight: u32 /* u32::MAX = none */ }
impl egui_wgpu::CallbackTrait for SceneCallback { /* prepare: write uniforms; paint: draw every chunk */ }
```

  WGSL: nearest sampler, depth test `Less` with the format eframe uses for `depth_buffer: 24`, back-face culling, fragment = `texel.rgb * shade`, highlighted block (`block == highlight`) mixed 50 % with yellow. Chunk uploads stop once `face_count` reaches `12_000_000` (G14); `set_chunk` returns `false` then.

- [x] **Step 1: Write failing test** `quad_vertices_face_outward`: for each face, `(v1-v0).cross(v2-v0)` points along the face normal and the 4 positions lie on the correct cube side; shade values as listed.
- [x] **Step 2–4:** FAIL → implement → PASS. Renderer itself is checked manually in Task 12.
- [x] **Step 5: Commit** `feat(gui): wgpu chunk renderer`

### Task 12: App shell — open, conversion panel, viewport, materials (read-only), status bar, export

**Files:** Create: `crates/cantera-gui/src/app.rs`; Modify: `main.rs`

**Interfaces:**
- Consumes: everything above.
- Produces: `pub struct CanteraApp` implementing `eframe::App`; `CanteraApp::new(cc: &eframe::CreationContext) -> Self` (creates `SceneResources`, `Worker`, `Project::new(Default, Default)`, flat-color atlas from the bundled table).

  Behavior to build (no domain logic here — call `Project`/`Worker`/`mesher`):
  - Menu File → Open… (`rfd` filter `glb gltf obj stl`), Export… (`rfd` save with filters `schem`, `litematic`; native dialog confirms overwrite, G15); drag-and-drop of one file.
  - Left panel "Conversion": Size/Height/Scale radio + DragValue (debounced), Up axis combo (Auto/Y/Z), Fill combo, Interior text (only enabled for Solid), Palette combo of `PRESETS` + "File…" , Block text, MC version combo of `version::VERSIONS` (newest default), Colors: "Bundled" or chosen file. Combos submit immediately. Defaults equal the CLI's.
  - Before submitting a geometry change, if `project.discards_edits(..)` is `Some(n)`, show modal "Changing the size discards {n} edits" with Discard / Cancel.
  - Central viewport: `egui::PaintCallback` with `SceneCallback`; drag = orbit, middle/right drag = pan, scroll = zoom, `F` = frame. On `Applied::Fresh` → `OrbitCamera::framing`, remesh all in a background thread (`mesh_all` on a cloned `EditedGrid`), swap when done; on `Rebased` remesh all without reframing.
  - Right panel "Materials": rows from `EditedGrid::counts()` with a 16 px swatch (atlas top face as `egui::Image` of an egui texture made from the tile), id, `format_count`.
  - Bottom bar: `W×H×L · N blocks`, progress bar from the last `Event::Progress`, `⚠ N warnings` (click → popup listing `Warning` `Display` texts and `notices`), error strip from `error_message` (non-modal, dismissible), Export… button.
  - On startup submit `Job::Textures` when settings have jars (Task 16 fills settings; until then, none → flat colors).

- [x] **Step 1:** `cargo clippy -p cantera-gui --all-targets -- -D warnings` and `cargo test --workspace` → PASS.
- [x] **Step 2: Manual check** (`cargo run -p cantera-gui --release`): open `local/demo` model (or a generated cube OBJ) → preview within seconds in flat colors; drag Size slider → window stays responsive, preview updates ~200 ms after release; change Palette to `wool` → instant job; force block `minecraft:nope` → red strip, previous preview stays; Export… `.schem` and `.litematic` → both load in WorldEdit/Litematica (or at least re-convert with the CLI and compare sizes).
- [x] **Step 3: Commit** `feat(gui): viewer with conversion panel, materials, status bar and export`

---

## Milestone 3 — Materials and replacement

### Task 13: Replace, Exclude, Highlight, Copy list

**Files:** Modify: `crates/cantera-gui/src/{state.rs,app.rs}`

**Interfaces:**
- Produces in `state.rs`:

```rust
impl Project {
    pub fn replace(&mut self, from: &str, to: &str) -> Vec<UVec3>;   // plan_replace + edit(); undoable
    pub fn exclude(&mut self, id: &str) -> bool;                    // inserts into grid.exclude; true → caller submits a Convert job (not an edit)
    pub fn include_all(&mut self) -> bool;                          // clears exclude
}
pub fn search_blocks<'a>(table: &'a BlockTable, query: &str) -> Vec<&'a str>; // case-insensitive substring on id without namespace, table order, max 50
```

- [x] **Step 1: Write failing tests:** `replace_is_one_undoable_edit` (stone→dirt on 3³ stone: counts dirt 27; undo → stone 27; `history.len()==1`), `replace_with_same_block_is_noop`, `exclude_updates_grid_params_once` (second exclude of the same id → false), `search_blocks_matches_substring` (`"wool"` in the wool table → 16, `"RED"` → `red_wool` first).
- [x] **Step 2–4:** FAIL → implement → PASS.
- [x] **Step 5:** UI: per-row buttons **Replace…** (popup with `search_blocks` box), **Exclude**, **Highlight** (toggles `SceneCallback.highlight` to that block's ref), header **Copy list** (`ctx.copy_text(materials_text(..))`), "Excluded: N · Restore" line when `exclude` non-empty. Manual check: replace then `Ctrl+Z` returns the previous blocks; exclude red wool reconverts without red.
- [x] **Step 6: Commit** `feat(gui): material replace, exclude, highlight and copy list`

---

## Milestone 4 — Block editing

### Task 14: Ray picking

**Files:** Create: `crates/cantera-gui/src/view/pick.rs`

**Interfaces:**
- Consumes: `Voxels`.
- Produces:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit { pub cell: UVec3, pub face: u8 /* face of `cell` the ray entered through, global order */ }
pub fn pick(v: &impl Voxels, origin: Vec3, dir: Vec3) -> Option<Hit>; // slab-clip to the grid AABB, then Amanatides–Woo DDA
pub fn neighbor(size: UVec3, cell: UVec3, face: u8) -> Option<UVec3>; // None outside the grid
```

  Origin inside a solid cell → that cell, with the face opposite the dominant axis of `dir`.

- [x] **Step 1: Write failing tests:** `hits_first_solid_cell` (ray from (-5,0.5,0.5) +X into 4³ grid with only (2,0,0) solid → cell (2,0,0), face 1 (-X)), `misses_return_none` (ray parallel outside), `grazing_an_edge_is_deterministic` (ray along y=1.0 exactly hits a defined cell, not a panic/NaN), `axis_aligned_dir_with_zero_components`, `origin_inside_grid`, `neighbor_out_of_bounds_is_none`.
- [x] **Step 2–4:** FAIL → implement → PASS.
- [x] **Step 5: Commit** `feat(gui): DDA voxel picking`

### Task 15: Editing tools, incremental remesh, hover outline

**Files:** Create: `crates/cantera-gui/src/tools.rs`; Modify: `app.rs`

**Interfaces:**
- Consumes: `Hit`, `neighbor`, `EditedGrid::plan_set`, `dirty_chunks`, `mesh_chunk`, `SceneResources::set_chunk`.
- Produces:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool { Orbit, Place, Remove, Paint, Eyedropper }          // keys 1–4 = Place, Remove, Paint, Eyedropper; Esc = Orbit
pub enum ToolAction { Nothing, Edit(Edit), SetActive(BlockRef) }
pub fn apply_tool(tool: Tool, hit: Hit, active: BlockRef, grid: &EditedGrid) -> ToolAction;
```

- [x] **Step 1: Write failing tests:** `place_goes_on_the_hit_face` (hit (1,1,1) face +Y → change at (1,2,1)), `place_outside_grid_is_nothing` (face points out of bounds), `remove_sets_air`, `paint_changes_hit_cell`, `paint_with_same_block_is_nothing`, `eyedropper_sets_active`, `orbit_does_nothing`.
- [x] **Step 2–4:** FAIL → implement → PASS.
- [x] **Step 5:** Wire into `app.rs`: viewport toolbar (Orbit/Place/Remove/Paint/Eyedropper + active block button opening the `search_blocks` picker; clicking a Materials row also sets active); primary click with a non-Orbit tool → `apply_tool` → `Project::edit` → `dirty_chunks` → `mesh_chunk` + `set_chunk` synchronously; Ctrl+Z / Ctrl+Y → `undo`/`redo` + same remesh; hover cell outline: project the 12 cube edges with `view_proj` and draw with `ui.painter()`.
- [x] **Step 6: Manual check:** place/remove/paint on a model; undo/redo returns exactly; edits survive a palette change; size change asks "Changing the size discards N edits"; export after editing and load in Litematica.
- [x] **Step 7: Commit** `feat(gui): place, remove, paint and eyedropper tools with undo`

---

## Milestone 5 — Settings and polish

### Task 16: Settings, `.minecraft` detection, textures, "Generate from my jars…"

**Files:** Create: `crates/cantera-gui/src/settings.rs`; Modify: `app.rs`

**Interfaces:**
- Produces:

```rust
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings { pub jars: Vec<PathBuf>, pub packs: Vec<PathBuf>, pub colors: Option<PathBuf>,
                      pub last_dir: Option<PathBuf>, pub model: ModelParams, pub grid: GridParams, pub first_run_done: bool }
pub const STORAGE_KEY: &str = "cantera-settings";
pub fn minecraft_dirs(appdata: Option<&Path>, home: Option<&Path>) -> Vec<PathBuf>; // existing of: appdata/.minecraft, home/Library/Application Support/minecraft, home/.minecraft
pub fn find_jars(mc_dir: &Path) -> Vec<JarCandidate>;   // versions/<v>/<v>.jar, sorted by name descending
pub struct JarCandidate { pub path: PathBuf, pub usable: bool } // usable = zip with assets/minecraft/blockstates/stone.json
```

- [x] **Step 1: Write failing tests** (temp dirs, `fake_jar` from `test_support`): `detects_existing_minecraft_dirs_only`, `finds_version_jars` (two versions + a stray file → 2 candidates), `marks_jars_without_assets_unusable` (a zip without blockstates → `usable == false`), `settings_roundtrip_json`.
- [x] **Step 2–4:** FAIL → implement → PASS.
- [x] **Step 5:** `app.rs`: load with `eframe::get_value(storage, STORAGE_KEY)`, save in `App::save`. First run: detection dialog listing candidates with checkboxes (unusable ones greyed with "no textures inside; choose another jar"). Settings window (File → Settings…): jars list (add/remove), packs list (add/remove/move up/down = priority), colors table (Bundled / file), button **Generate from my jars…** → `Job::BuildColors` (output chosen with `rfd` save), on success sets `colors` and resubmits the conversion. Invalid jar/pack → `ColorTable` error text shown in Settings, preview falls back to flat colors. When jars change → `Job::Textures` with every table id → rebuild atlas (`block_keys` + `Atlas::build`) and remesh-free re-upload (`set_atlas`; UVs change, so re-upload all chunks).
- [x] **Step 6: Manual check** with `local/1.21.11.jar`: real textures appear; a resource pack changes them; removing jars falls back to flat colors with the discreet "Configure textures" notice.
- [x] **Step 7: Commit** `feat(gui): settings, .minecraft detection and game textures`

### Task 17: Shortcuts, close confirmation, GPU error, docs, acceptance

**Files:** Modify: `app.rs`, `main.rs`, `README.md`, `docs/superpowers/specs/2026-12-10-cantera-gui-design.md`

- [x] **Step 1:** Shortcuts via `ctx.input_mut(|i| i.consume_shortcut(..))`: Ctrl+O, Ctrl+E, Ctrl+Z, Ctrl+Y (and Ctrl+Shift+Z), F, 1–4, Esc. Skip them while a text field has focus (`ctx.wants_keyboard_input()`).
- [x] **Step 2:** Close with `project.unsaved` → intercept `ViewportCommand::Close` (`ctx.input(|i| i.viewport().close_requested())` + `CancelClose`) and show "You have edits that were not exported. Quit anyway?".
- [x] **Step 3:** `main.rs`: if `run_native` returns an error (no compatible wgpu adapter), print and show a native message box via `rfd::MessageDialog` with the reason and "You can still use the cantera command-line tool."; exit code 1.
- [x] **Step 4:** `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` → PASS; push nothing, but verify CI config by reading the workflow once more.
- [x] **Step 5:** README: "Desktop app" section (run `cantera-gui`, textures from your own jars, nothing from Mojang is bundled). Spec: status "implementado; falta aceptación manual".
- [x] **Step 6: Commit** `feat(gui): shortcuts, unsaved-edits guard, GPU error screen; docs`
- [x] **Step 7a: Acceptance that needs no game (done, see "Aceptación GUI" in the spec):** edit in the app, export both formats through the native dialog, verify with an independent NBT reader against `cantera convert`; stress model at 256.
- [x] **Step 7b: In-game acceptance (done 2026-12-10 with Ian's permission, see "Aceptación GUI" in the spec):** open Ian's real models; preview resembles the in-game result; edit blocks by hand; export both formats; load in WorldEdit and Litematica after editing. Record the results in the spec like the v1 acceptance (`docs: record GUI acceptance results`).
