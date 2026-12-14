# Changelog

Unreleased work on the Python API and the world engine. Dates are the day each
phase was completed; the plan is in
`docs/superpowers/specs/2026-12-11-cantera-python-roadmap.md` and the reasons
behind each choice in
`docs/superpowers/specs/2026-12-11-cantera-world-arquitectura-y-decisiones.md`.

## Survival utilities (2026-12-13)

- `w.materials("md" | "csv" | "text", stacks=True)` and
  `cantera convert|run --materials list.csv`: the shopping list in items,
  stacks and shulker boxes (27 stacks each; signs and banners stack to 16,
  beds to 1).
- `w.save("x.mcstructure")` writes a Bedrock structure; blocks without a
  Bedrock twin become air and are named in a warning.
- `w.save_nbt_parts(folder, tile=48)` writes vanilla `.nbt` structures of at
  most 48 blocks per side. The desktop app's File menu has all three.

## 1.0.0 (2026-12-13)

First official release: the CLI, the desktop app and the Python API share
version 1.0.0.

- The logo in black and orange is the window icon and the icon of
  `cantera.exe`, `cantera-gui.exe` and the Windows installer.
- `cantera-gui`: the options pill stacks its brush and selection rows and
  never covers the tool rail; the Materials panel can be narrowed, long
  names wrap and the list scrolls.

## Desktop app redesign (2026-12-13)

- `cantera-gui`: new look built on the cantera brand: dark theme by default
  with a Light option in Settings (saved with the other settings; older
  settings files load as Dark), the orange accent on the one main action per
  screen, Inter for text and Phosphor icons.
- Top bar with the logo, menus and an **Export** button; a compact status bar
  with a warnings chip.
- The viewport has a gradient background, a floating tool rail (with the
  active block swatch) and an options pill that appears only for tools that
  use it; clicks on them never reach the model. With no model loaded it shows
  the logo, the accepted formats and an **Open** button.
- Conversion settings are grouped in collapsible sections (Model, Size &
  orientation, Fill, Blocks, Minecraft version); the Materials panel has a
  copy button, a search field with an icon, larger swatches and a card for
  the selected material. The first-run window shows the logo.
- `CANTERA_FPS=1` turns off vsync and prints the frame time to stderr, for
  performance checks. Frame time with the new UI: 3.6 ms against 4.06 ms
  before (DamagedHelmet, size 64, integrated GPU).

## Stage 2: tools for the agent loop (2026-12-12)

- `cantera-world`: `World::slice_text(SliceAxis, region)` (ASCII plans and
  elevations, deterministic symbols, legend, 128 x 128 limit);
  `World::connect(region)` (parallel copy-on-write pass that sets fence, wall,
  pane and stair-corner states from a snapshot); `check` gains `falling_block`
  (sand, gravel, concrete powder, anvils, scaffolding beyond 6 blocks) and the
  optional `gameplay` mode (`blocked_access`), with a 26-section incremental ring.
- `cantera-core::shape`: stair corners (`inner_*`, `outer_*`), connected arms
  for fences, walls, panes and iron bars, fence gates by `facing` / `open`, and
  boxes for beds, chests, anvils, buttons, pressure plates, ladders, chains,
  lanterns and bells, drawn by the GPU and CPU renderers and the GUI.
- `cantera-render`: translucency for leaves, tinted glass and blue ice besides
  glass, water, ice, slime and honey; faces between blocks of the same material
  (water of two levels, leaves with different states) are no longer drawn.
- `cantera-render`: `IssueMarker` and `Options.markers`; `overlay::markers`
  draws the edges of each reported block over the finished picture (GPU, CPU
  and `slice_image`), without touching the mesh cache.
- `cantera-py`: `World.slice_text(y=, x=, z=, region=)`, `World.connect(region=)`,
  `World.check(gameplay=)`, `World.render(highlight_issues=)` (`True`, a
  `CheckReport` or a list of `Issue`), MCP tool `slice_text`, the `render`
  option `highlight_issues`, stubs and `AGENTS.md`.

## Phase 8: direct Minecraft world export and split schematics (2026-12-12)

- `cantera-world`: direct Anvil `.mca` region writer (Minecraft Java 1.18+)
  in `anvil.rs` (`World::save_world`) with parallel encoding, `isLightOn = 0`
  so Minecraft computes lighting on load, `MOTION_BLOCKING` / `WORLD_SURFACE`
  heightmaps, arbitrary `y_offset`, untouched-chunk preservation, automatic
  `region.backup-<timestamp>` backups, and playable `level.dat` generation for
  new world folders; plus partitioned `.litematic` export (`World::save_parts`).
- `cantera-py`: `World.save_world(...)` (`WorldSummary`), `World.save_parts(...)`
  (`PartsSummary`, `PartInfo`), `.pyi` stubs, and `CANTERA_OUTPUT_FORMAT`
  support in `World.save()` / `cantera._run`.
- `cantera-cli`: `--world` (`--y-offset`, `--biome`, `--no-backup`,
  `--level-name`) and `--split <SIZE>` flags on `cantera convert` and
  `cantera run`.
- `cantera-gui`: `Export to Minecraft world…` and `Export split .litematic…`
  actions in the File menu backed by background export jobs.

## Phase 7: GUI scripts and live reload (2026-12-12)

- `cantera-world`: `EditedWorld` + `WorldEditStack` (sparse hand-edit layer
  with box-aware undo), xxh3 section deltas (`delta_since`, `apply_delta`,
  binary wire encoding), incremental `check_sections` / `check_too_new` /
  `check_floating`, and the `*.edits.json` sidecar format.
- `cantera-py`: `World.apply_edits`, GUI-mode `save()` registration, `_delta`
  and the hot single-use `cantera._worker` process.
- `cantera-core`: shared Python interpreter finder (`cantera_core::python`).
- `cantera-gui`: migrated to `EditedWorld` and signed `IVec3` coordinates
  (project format 2, backward-compatible with format 1); greedy face merging
  with repeating atlas UVs, frustum culling, GPU buffer reuse and far-chunk
  LOD; script mode with worker pool, debounced `notify` + `mtime` watcher,
  auto-saved `.edits.json`, incremental `check()` and collapsible Output /
  Errors / Checks panel.
- Added `terreno.py` (2000 x 2000 terrain example).

## Phase 6: tools for agents (2026-12-11)

- `World.check()`: unsupported torches, plants, carpets, rails, signs, ladders,
  buttons and lanterns; broken doors, beds and tall plants; loose water and
  lava; floating structures; blocks that do not exist in the world's version.
  Each issue has coordinates. Returns a `CheckReport` of `Issue`s.
- `World.describe()` (text summary) and `World.fingerprint()` (hash that does
  not depend on the process or the storage).
- `cantera.guide()`, `python -m cantera` and `AGENTS.md` shipped in the package.
- Stdio MCP server: `python -m cantera.mcp` / `cantera-mcp`.
- Claude Code skill `skills/cantera-build`.
- Examples `casa`, `torre`, `castillo`, `pueblo`, `ciudad`, all tested for a
  clean `check()` and a stable fingerprint.

## Phase 5: procedural generation and numpy (2026-12-11)

- `World.terrain` (height map or per-column biome map), `to_array`,
  `from_array`, `fill_air`, `heightmap`, `highest`, `surface`, `where`,
  `count(region=)`, `exposed`, `smooth`, `erode`, `overlay`, `scatter`
  (Poisson disk), `road`, `paste_many`.
- `cantera.noise` (Perlin, simplex, Worley, fractal, `heightmap`, `rivers`),
  computed in Rust; `cantera.layout` (`grid`, `lots`); `block_id`, `block_name`.
- 2000 x 2000 terrain with biomes, rivers, water and 1000 trees in about 0.7 s.

## Phase 4: templates (2026-12-11)

- `Template`, `World.copy`, `World.paste` with `rotate` and `mirror` that also
  turn block states, paste modes, copy-on-write sharing between pastes.
- `cantera.load` (`.schem`, `.litematic`, `.nbt`), `cantera.from_model`,
  `cantera.template` (script that returns a template, cached).
- 500 pastes of a 50 653-block template: 0.29 s, +28 MB.

## Phase 3: renderer without a window (2026-12-11)

- `cantera-render`: greedy meshing, incremental updates, wgpu offscreen with a
  CPU fallback.
- `World.render` with `iso`, `top`, `side`, `slice` and free-camera views,
  region zoom, grid and axes; `Image`.

## Phase 2: Python bindings (2026-12-11)

- `cantera-py` (`cantera-mc` on PyPI): `World`, `Block`, `mix`, shapes, `save`,
  `stats`, `materials`; GIL released on heavy calls; errors that name the call
  and suggest the closest block; `.pyi` stubs with docstrings.
- `cantera run script.py -o out.litematic`.

## Phase 1: world engine (2026-12-11)

- `cantera-world`: 16^3 sparse sections with paletted, bit-packed storage,
  global block registry validated against the Minecraft block states,
  parallel shapes and patterns, streaming export to `.schem` and `.litematic`.

## Before: model converter and desktop app (2026-12-10)

- `cantera convert` (glTF/GLB, OBJ, STL to `.schem` / `.litematic`), palettes,
  color table, and the `cantera-gui` desktop app.
