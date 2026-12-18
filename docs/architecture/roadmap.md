# `cantera` for Agents: Roadmap (Python + Rust Core)

## Status

| Phase | Status |
|---|---|
| 1. World core (`cantera-world`) | Completed (2026-12-11) |
| 2. Python bindings (`cantera-py`) | Completed (2026-12-11) |
| 3. Headless renderer (`cantera-render`) | Completed (2026-12-11) |
| 4. Templates and transforms | Completed (2026-12-11) |
| 5. Procedural generation and numpy | Completed (2026-12-11) |
| 6. Agent tooling (`check`, `describe`, MCP, skill) | Completed (2026-12-11) |
| 7. GUI integration (`EditedWorld`, live reload) | Completed (2026-12-12) |
| 8. Direct Anvil world export (`.mca`) | Completed (2026-12-12) |

Architecture and decisions: [world-engine.md](world-engine.md). Release notes: `CHANGELOG.md`. Python guide: `crates/cantera-py/README.md`.

## Goal

Enable AI agents (and Python users) to build massive Minecraft structures in Python — from a detailed house with properly oriented stairs and doors to an entire city with terrain, walls, and hundreds of buildings — then inspect, validate, fix, and export them to `.litematic`, `.schem`, or Anvil worlds with minimal memory and CPU.

```python
import cantera as c

w = c.World()
w.terrain(c.noise.heightmap(2000, 2000, seed=7), top="grass_block", fill="dirt")
house = c.template("houses/oak_house.py")
for lot in c.layout.grid((0, 0), (2000, 2000), spacing=40):
    w.paste(house, w.surface(lot), rotate=c.random.choice([0, 90, 180, 270]))
w.check()                                  # floating blocks, broken doors, etc.
w.render("view.png", angle="iso")          # inspect and fix
w.save("city.litematic")
```

## Guiding Principles

1. **Python gives orders; Rust does the work.** No API requires looping block-by-block in Python; every large operation is a single Rust call.
2. **Empty space costs nothing.** Memory scales with what is built, not with the bounding box.
3. **Parallel and GIL-free.** Heavy operations use `rayon` and release the GIL.
4. **Copying is cheap.** Repeated structures share memory via copy-on-write (`Arc`).
5. **Agents can always see their work.** Every phase exposes inspection tools (stats, slices, renders, issue reports).
6. **Measured, not assumed.** Each phase has benchmarks and measurable targets.

## Global Performance Targets

| Case | Target |
|---|---|
| `2000 x 384 x 2000` world with terrain + 500 buildings | < 500 MB RAM |
| `fill` of 100M blocks | < 1 s |
| `paste` of a 50k-block template, 500 times | < 2 s, near-constant memory |
| `import cantera` | < 100 ms |
| Isometric render of a full city | < 3 s with GPU |
| Export 100M blocks to `.litematic` | < 10 s |

## Phase Summary

### Phase 1: World Core (`cantera-world`)
Sparse map of `16^3` sections with local palettes and bit-packed indices (1, 2, 4, 8, or 16 bits), uniform O(1) sections, global block-state registry (`u32`), parallel primitives (`set`, `get`, `fill`, `replace`, `sphere`, `ellipsoid`, `cylinder`, `line`, `polygon`, `clear`), weighted patterns (`mix`), streaming `.schem`/`.litematic` export, and `World <-> BlockGrid` conversion.

### Phase 2: Python Bindings (`cantera-py`)
PyO3 + `maturin` `abi3` wheels (Python >= 3.9), `World`, `Block`, `mix`, GIL release on heavy calls, contextual error messages with block-name suggestions, fully documented `.pyi` stubs, `cantera run script.py`, and CI wheel publishing.

### Phase 3: Headless Renderer (`cantera-render`)
Offscreen `wgpu` rendering to PNG with greedy per-section meshing, incremental remeshing, LODs, `iso`/`top`/`side`/`slice`/free camera views, optional coordinate grid, and a pure CPU fallback when no GPU adapter is available.

### Phase 4: Templates and Transforms
`Template` with anchor point and per-section `Arc` copy-on-write, `paste` with `rotate` (90/180/270) and `mirror` (x/z) transforming block states, paste modes, `copy(region)`, loading `.schem`/`.litematic`/`.nbt`, `from_model(...)`, and cached `c.template("file.py")`.

**Measured:** 500 pastes of a 50,653-block mixed template with random rotation and mirror took **0.29 s** and **~28 MB** (target < 2 s).

### Phase 5: Procedural Generation and numpy
`World.terrain` (heightmap or biome map), parallel `to_array`/`from_array` (optional `numpy`), Rust noise (`c.noise`: Perlin, simplex, Worley, FBM, `heightmap`, `rivers`), queries (`heightmap`, `highest`, `surface`, `where`, `count`, `exposed`), brushes (`smooth`, `erode`, `overlay`, `scatter` via Poisson disk), `road`, `fill_air`, `paste_many`, and `c.layout` (`grid`, `lots`).

**Measured:** `2000 x 2000` terrain with 3 biomes, rivers, water, and 1,000 randomly rotated trees took **~0.7 s**, well under 500 MB.

### Phase 6: Agent Tooling
`World.check()` (supports, incomplete doors/beds/tall plants, loose fluids, 26-connected floating detection, version check, plus later `falling_block`, `blocked_access`, and `spawnable`), `World.describe`, process-independent `World.fingerprint`, `cantera.guide()` / `AGENTS.md`, `cantera-build` skill, example suite (`casa`, `torre`, `castillo`, `pueblo`, `ciudad`), and stdlib JSON-RPC MCP server (`cantera.mcp`).

Verified with a headless Claude Code session (`claude -p`, v2.1.314) that built a 6-house village (3,844 blocks, no Python block loops), inspected renders, fixed two issues, and finished with a clean `check()`.

### Phase 7: GUI Integration
Full migration of `cantera-gui` to `EditedWorld` (base `Arc<World>` + sparse edit layer), warm single-use Python worker (`cantera._worker`) with binary section-delta pipe and `xxh3` hashes, `notify` file watching with 1 s `mtime` fallback, persistent `script.edits.json` sidecar, and incremental `check()`.

**Measured (`--release`, live reload):** `pueblo` 21.2 ms (+20 ms debounce), `ciudad` 94.6 ms (8.1 ms overhead), `terreno` 608.8 ms (98.4 ms overhead).

### Phase 8: Direct Anvil World Export (`.mca`)
Parallel Anvil `.mca` region writer (Minecraft Java 1.18+) with `isLightOn = 0`, `MOTION_BLOCKING` / `WORLD_SURFACE` heightmaps, arbitrary `y_offset`, preservation of untouched chunks, automatic backups (`region.backup-<timestamp>`), `level.dat` generation for new worlds, and partitioned `.litematic` export (`World::save_parts`). Exposed across Python (`save_world`, `save_parts`), CLI (`--world`, `--split`), and GUI.

**Measured:** `2000 x 2000` world export (16 regions, 15,625 chunks, `level.dat`) completed in under 3 s.

## Dependency Graph

```text
Phase 1 ──> Phase 2 ──> Phase 3 ──> Phase 6
               │           │
               ├──> Phase 4┤
               └──> Phase 5┘──> Phase 7 ──> Phase 8
```
