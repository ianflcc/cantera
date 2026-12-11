# cantera GUI — Pendientes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (inline). Steps use checkbox syntax.

**Goal:** Close `docs/superpowers/specs/2026-12-10-cantera-gui-pendientes.md`, except the web version and the translation.

**Architecture:** Core gets a schematic importer and block-state helpers; the GUI gets background export, a cached materials list, a `.cantera` project file, region tools and extra preview shapes. Every task is TDD on the domain code (`cantera-core`, `state`, `tools`, `view`); egui wiring is verified by compiling, clippy and running the app.

**Tech Stack:** Rust, eframe/egui 0.38 + wgpu, fastnbt, flate2, serde_json.

**Spec:** `docs/superpowers/specs/2026-12-10-cantera-gui-pendientes.md`

## Global Constraints

- Work on `main`, one commit per task; no push.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` stay green.
- Exports keep working for plain ids; ids may now carry a state suffix `minecraft:oak_stairs[facing=east,half=bottom]`.
- Not in scope: web/WASM, translation.

## Review Focus

- Opening a schematic then exporting must not lose block states (stairs keep their orientation).
- A background export must not clear "unsaved" if the user edited after starting it.
- Loading a project whose model changed size must not panic (out-of-bounds edits are skipped, with a notice).
- A huge Fill/Replace must not freeze the window (remesh goes to a thread).
- Mirror with symmetry must not leave the grid or double-count cells on the axis.

---

### Task 1: Background export, cached counts, async big remesh
- Files: `state.rs`, `jobs.rs`, `app.rs`
- Interfaces: `Project::refresh_counts(&mut self)`, `Project::counts: Vec<(String,u64)>`, `Project::total: u64`, `Project::revision: u64`; `Job::Export { grid: EditedGrid, mc: &'static McVersion, path: PathBuf, revision: u64 }` (lane 3) → `Output::Exported { path, revision }`; `fn remesh_is_big(cells: usize) -> bool` (threshold 20 000).
- [ ] Test `counts_follow_edits_through_refresh`, `revision_changes_on_edit_undo_redo_apply`, `export_job_writes_file`, `remesh_threshold`.
- [ ] Implement; app uses `remesh_all` when the edit is big.
- [ ] Commit.

### Task 2: GPU error text + CI check
- Files: `lib.rs`/`main.rs`
- Interfaces: `pub fn startup_error_text(e: &dyn Display) -> String`.
- [ ] Test the text, run the binary with an impossible adapter to see the real message path, review `ci.yml`.

### Task 3: Project file (`.cantera`)
- Files: new `project_file.rs`; `state.rs`, `app.rs`
- Interfaces: `ProjectFile { format, path, model, grid, palette: Vec<String>, cells: Vec<[u32;4]> }`, `save(path, &Project)`, `load(path) -> Result<ProjectFile>`; `Project::pending_overlay`.
- [ ] Tests: roundtrip, skips out-of-bounds with count, rejects unknown format.
- [ ] File ▸ Save project… / Open project… (Ctrl+S).

### Task 4: Open `.schem` / `.litematic`
- Files: new `cantera-core/src/import.rs`; `jobs.rs`, `state.rs`, `app.rs`
- Interfaces: `import::read_file(path) -> Result<BlockGrid>`; `blocks::base_id(&str) -> &str`; exporters write state ids (`name[k=v]`) as Sponge palette keys and litematic `Name`+`Properties`.
- [ ] Roundtrip tests schem + litematic, with states; air variants collapse to air.
- [ ] GUI: `Job::OpenSchematic`; conversion panel shows a fixed-size notice for schematics.

### Task 5: Region editing
- Files: `tools.rs`, `app.rs`
- Interfaces: `Brush { radius: u32, sphere: bool }`, `Symmetry { x: bool, y: bool, z: bool }`, `brush_cells`, `mirror_cells`, `Selection`, `fill_selection`, `replace_in_selection`.
- [ ] Tests for each; UI: Select tool, brush size, symmetry toggles, Fill/Clear/Replace buttons.

### Task 6: Non-cubic shapes and tinted textures
- Files: `view/mesher.rs`, `view/atlas.rs`, `view/render.rs`
- Interfaces: `Shape::{Cube, Slab, Stairs, Cross, Post}` from a block id; per-biome tint multiply for grass/leaves.

### Task 7: Original model overlay
- Files: `jobs.rs`, `view/render.rs`, `app.rs`
- Overlay of the normalized triangles as a translucent mesh, toggled in View.

### Task 8: Releases
- Files: `.github/workflows/release.yml`, `README.md`
- Tag-triggered build of `cantera` and `cantera-gui` archives for Windows, Linux, macOS.
