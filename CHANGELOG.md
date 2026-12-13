# Changelog

Unreleased work on the Python API and the world engine. Dates are the day each
phase was completed; the plan is in
`docs/superpowers/specs/2026-12-11-cantera-python-roadmap.md` and the reasons
behind each choice in
`docs/superpowers/specs/2026-12-11-cantera-world-arquitectura-y-decisiones.md`.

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
