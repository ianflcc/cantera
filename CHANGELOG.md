# Changelog

Changes to the Python API, the world engine and the desktop app. Dates are the day each
phase was completed; the plan is in
`docs/architecture/roadmap.md` and the reasons
behind each choice in
`docs/architecture/world-engine.md`.

## 1.1.0 (2026-12-18)

The CLI, the desktop app and the Python package share version 1.1.0. Update
the desktop app and the Python package together: block entities and the
script/live-link delta protocol changed, and projects are now saved as
format 3 (formats 1 and 2 still open).

### Block catalog, models and fluids (2026-12-14 to 2026-12-17)

- Runtime block catalog built from the client jars; `cantera blocks refresh`
  regenerates both block tables. Client block models are parsed, baked into
  quads and reused across variants.
- Block families, ranked search and name suggestions, available from the
  Python API and the MCP `blocks` tool.
- Bedrock block table extended with doors, trapdoors, torches, lanterns,
  walls, fluids, containers and redstone (about 70.8% coverage).
- Converter: per-face color sampling, partial shapes (walls, panes, carpets,
  trapdoors, snow, fences and plates), translucency from measured opacity, and
  water with waterlogging.
- Block entities: signs with font-rendered text, banners, skulls, decorated
  pots, and chest, bed, shulker, bell and conduit models.
- Renderer: faster textured meshing with bounded GPU memory, real fluids in a
  sorted translucent pass, biome tints, and block entities with dynamic
  textures.

### Desktop app (2026-12-17 to 2026-12-18)

- Ctrl+K command palette, Q pie menu, toasts, undo strip and smart drop.
- Volumetric brush, single-undo drag strokes, 3D line and flood-fill tools,
  and a cursor HUD.
- 3D ghosts, curve nodes, selection handles and quick editing; GPU X-ray, a
  live terrain map, 3D Y-cutaway, and a 2D blueprint.
- Photo studio, transparent PNG export and copy to clipboard; depth-tested 3D
  outlines and an infinite chunk grid.
- Family block picker with thumbnails and a state editor.
- Layout fixes: side panels shrink with the window, the Materials panel keeps
  its width, floating controls stay inside the viewport, and the export hub
  opens at a compact size.
- Per-block fluid and occlusion lookups instead of per-cell ones; the first
  load of `terreno.py` took 146 s before this change.

### Fixes (2026-12-17 to 2026-12-18)

- 14 bugs fixed across the core, world, GUI and Python code.
- Sign text is no longer mirrored; Materials list actions no longer overlap.
- Sponge axis limits and GUI template saves are preserved; seed period
  calculation no longer overflows.

### Documentation (2026-12-18)

- Documentation is in English under `docs/architecture`, `docs/guides` and
  `docs/reference`; obsolete specs and plans were removed.

### Desktop preview

- The desktop preview now loads the first frame of `water_still` from the
  configured Minecraft client or resource pack and draws it as a blue, opaque
  static block. Missing textures still use a flat-color fallback.

### GUI agent tools (2026-12-13)

- Added build checks with issue markers, inspection and text slices, and PNG
  rendering from preset views or the current camera.
- Added connect, weather, statistics, shapes and mixed patterns, terrain
  tools, roads, and template paste and scatter to the desktop app.
- Added an Agent panel with live-link status, guide, pending hand edits and a
  Python console. World-changing tools use the undo/redo history.
- Added sign, chest, barrel and banner editors, with undo/redo and block-entity
  persistence in projects and script edit sidecars. Projects in formats 1 and 2
  remain readable.
- Block entities now survive schematic import and script/live-link updates;
  update the GUI and Python package together for the extended delta protocol.
- Reopening an existing sign, container or banner loads its fields and keeps
  compatible extra data and block orientation; unsupported data is refused.
- Added curve sweeps, memory compaction, and paste at explicit positions with
  per-position or seeded random turns and seeded random mirrors.
- Terrain generation accepts weighted block mixes for each of its three layers.
- Discard check results produced for a world that changed while the check ran;
  stale issue markers are excluded from the viewer and saved images.

### Pending items and improvements (2026-12-13)

- **Compound shapes:** `w.roof(footprint, kind, stairs=, slab=)`, `w.arch`,
  `w.dome`, `w.torus` and `w.sweep` along a Catmull-Rom curve.
- **Smart roads:** `w.road(..., max_slope=, slab=, max_cut=, bridge=)` finds
  its way with A* over the terrain and raises `ValueError` when no way exists.
- **Weathering:** `w.weather(snow_above=, moss_near_water=, wear=, seed=)`
  by exposure, deterministic for a given seed.
- **Block entities:** `w.sign`, `w.chest`, `w.barrel` and `w.banner`, kept by
  `Template` copy/paste and written to `.schem`, `.litematic` and world
  folders.
- **Desktop app:** "Save as template" for the current selection; the live
  link with `cantera.mcp` (`live_status`, `user_edits`).
- **`cantera convert --slopes` / `--alpha glass`:** stairs and slabs where the
  surface is thin or sloped, and stained glass for translucent pixels.
- **Data tables:** 1.21 to 1.21.11 regenerated from the game's jars
  (`1.21.9` and `1.21.10` added).
- **CI validated on GitHub:** `ci.yml` on three systems, `wheels.yml`, a test
  release with the installer, and a fix so uninstalling also removes the
  PATH entry. See `docs/guides/ci-validation.md`.
- **In-game check:** `crates/cantera-py/examples/_generar_todos.py` writes the
  five examples as `.litematic` and `.schem`; a round trip of the 10 files
  matches block for block and `w.check()` gives 0. Checked inside Minecraft 1.21.11
  with Litematica and WorldEdit; two defects in `casa` (unconnected panes, door
  against the floor) were found and fixed (`docs/guides/minecraft-verification.md`).

### Survival utilities (2026-12-13)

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
