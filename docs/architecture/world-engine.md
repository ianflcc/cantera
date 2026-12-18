# `cantera-world` and Python API: Architecture & Decision Log

Complements [roadmap.md](roadmap.md) (what each phase delivers) with *how it works* and *why*. Every architectural decision carries a `W` ID for easy cross-referencing.

## 1. Crate Map

| Crate | Responsibility | Depends On |
|---|---|---|
| `cantera-core` | 3D model conversion to `BlockGrid` (import, sampling, palettes, `.schem`/`.litematic` writers). No terminal output. | — |
| `cantera-world` | Sparse world engine for large builds: sections, patterns, shapes, templates, terrain, noise, `check`, `describe`, `fingerprint`, streaming export. No Python or GPU. | `cantera-core` (block table) |
| `cantera-render` | Headless renderer: greedy meshing, cameras, CPU rasterizer, offscreen `wgpu`. Used by Python (`World.render`). | `cantera-world` |
| `cantera-py` | `cantera-mc` package (`import cantera`): PyO3 `abi3-py39`, `rust-numpy`, built with `maturin`. Includes Python modules `noise`, `layout`, `mcp`, `_worker`, and `AGENTS.md`. | the three crates above |
| `cantera-cli` | `cantera` binary: `convert`, `blocks`, `run`. | `cantera-core`, `cantera-world` |
| `cantera-gui` | Desktop app (`egui` + `wgpu`): custom textured mesher with shapes, greedy merging, frustum culling, LOD, and live script reload. | `cantera-core`, `cantera-world` |

`cantera-py` is excluded from `default-members` so `cargo build` works without Python; `cargo test --workspace` and `clippy --workspace` include it.

## 2. How It Works Internally

- **Storage (`section.rs`, `world.rs`):** `World` is a sparse map of `16^3` sections. Each section is either uniform (single block, O(1)) or paletted (local palette + indices packed in 1, 2, 4, 8, or 16 bits). Untouched space does not exist. A `2000 x 2000` terrain with 259M blocks takes 29.5 MB and generates in 0.74 s.
- **Block registry (`block.rs`):** Every block name + state string is interned once to a `BlockId` (`u32`, `0` = air) and validated against `block_states.json` with closest-name suggestions. IDs are **process-local** and never persisted or compared across processes (see W6, W15).
- **Bulk editing (`ops.rs`):** Shape primitives (`box`, `sphere`, `cylinder`, `polygon`, …) run through `update_sections` in parallel via `rayon`. A `fill` covering a full section stores it as uniform without writing cells.
- **Templates (`template.rs`, `orient.rs`):** Sections are shared via `Arc` (copy-on-write). `paste` rotates and mirrors using `Orient`, transforming block state properties (`facing`, `axis`, `rotation`, stair `shape`, door `hinge`, …).
- **Terrain (`terrain.rs`, `noise.rs`):** Heightmaps and biome maps are row-major `[x][z]` arrays; dense volumes are `[x][y][z]` `uint32`. Rust noise (Perlin, simplex, Worley, FBM) runs in parallel and returns `float32`. `scatter` uses Poisson disk sampling; `erode`, `smooth`, `overlay`, and `road` operate by column.
- **Validation (`check.rs`):** Per-block rules derived from name and state (`rule_of`) run in parallel per section, followed by version (`TooNew`) and 26-connected floating-structure checks.
- **Inspection (`inspect.rs`):** `describe` summarizes region, top blocks, and height bands. `fingerprint` hashes canonical names and positions.
- **Rendering (`cantera-render`):** Greedy per-section meshing with section version tracking, `iso`/`top`/`side`/`slice`/free camera views, optional coordinate grid, offscreen `wgpu` with CPU fallback.
- **Python bridge (`cantera-py`):** Heavy methods release the GIL (`py.detach`) and validate arguments with call-and-argument context (`World.fill(pattern): ...`). Stubs (`.pyi`) must document every public name (`test_stub_covers_every_public_name_with_a_docstring`).

## 3. Decision Log (`W1`–`W39`)

### Phases 1–3
- **W1. `16^3` sections with local palette and bit-packed indices**, matching Minecraft's model so empty space is free and massive uniform fills are O(1).
- **W2. Streaming export** directly from sections to `.schem`/`.litematic` without materializing a dense grid.
- **W3. `cantera-world` is independent of Python and GPU** so it can be tested/benchmarked alone and reused by the GUI.
- **W4. `abi3` wheels** (one per platform for Python >= 3.9). Consequence: no buffer protocol (see W9).
- **W5. Headless renderer (`cantera-render`)** for Python with CPU fallback. *(Amended by W22: `cantera-gui` keeps its own textured mesher.)*

### Phase 4: Templates
- **W6. Block IDs are process-local.** Saved templates and cross-process formats store canonical names, never numeric IDs.
- **W7. Copy-on-write per section (`Arc`)**, not per template: 500 random pastes of a 50,653-block template take 0.29 s and ~28 MB.
- **W8. Rotation transforms block state properties**, verified cell-by-cell against a reference across all modes and orientations.

### Phase 5: Terrain and numpy
- **W9. `to_array`/`from_array` copy (no zero-copy views).** Sections are bit-packed and `abi3-py39` lacks the buffer protocol. Copies are parallel and GIL-free; `numpy` remains an optional lazy import.
- **W10. Row-major `[x][z]` maps and `[x][y][z]` volumes**, consistent across Rust and `numpy`.
- **W11. `scatter` enforces block-to-block spacing** using a `sqrt(2)` margin to account for integer rounding.
- **W12. Rust noise (`float32`, parallel)** avoids slow Python libraries and mandatory `numpy`.
- **W13. Measured acceptance:** `2000 x 2000` with 3 biomes, rivers, water, and 1,000 trees in ~0.7 s, well below 500 MB.

### Phase 6: Agent Tooling
- **W14. `check` returns structured issues** (`kind`, position, block, message) with `limit` truncating the list while totals count everything.
- **W15. `fingerprint` hashes canonical names and positions** (never process-local IDs or file timestamps). Independent of insertion order and internal section representation; empty world = `0`.
- **W16. Floating detection via 26-connected flood fill** from the ground layer, capped at `2^29` cells (skips with a note if exceeded).
- **W17. Rules derived from block name and state** (`floor`, `wall`, `hanging`, doors, beds, tall plants, fluids); unknown blocks do not trigger false positives.
- **W18. Single agent guide (`AGENTS.md`)** inside the Python package (`cantera.guide()`), verified by a test checking every cited `w.method(` exists on `World`.
- **W19. Hand-written MCP server** (JSON-RPC over stdio, zero extra dependencies). `build` executes code with `exec`; errors return `isError` with trimmed tracebacks and keep the session alive.
- **W20. Examples are tests** (`casa`, `torre`, `castillo`, `pueblo`, `ciudad`): built in CI, must pass `check()`, and must produce deterministic fingerprints.
- **W21. `Issue.block` and `World.get` include the `minecraft:` prefix**, matching `materials()`.

### Phase 7: GUI Integration
- **W22. The GUI keeps its own textured/shaped renderer.** It does not depend on `cantera-render`; Phase 7 changed only its backing world store.
- **W23. Full GUI migration to `World`** via `EditedWorld` (`Arc<World>` base + sparse edit layer) for both scripts and converted models.
- **W24. Out-of-process script execution.** *(Refined by W28/W29: warm worker + binary delta pipe.)* Avoids embedding Python in the GUI.
- **W25. Manual edits live in `script.edits.json`** beside the script. Shared by the GUI and `World.apply_edits(path)`.
- **W26. File watching via `mtime` polling.** *(Refined by W31: `notify` + `mtime` fallback.)*
- **W27. Live-reload latency target:** < 150 ms save-to-frame for `pueblo`, < 150 ms overhead for `ciudad` and `2000 x 2000` terrain.
- **W28. Warm single-use Python worker (`cantera._worker`).** Preloads `cantera`, `numpy`, and external modules, runs one script, and exits while a standby worker warms up (max 2 processes).
- **W29. Binary section-delta pipe.** Duplicates fd 1 for framed binary messages and sends script stdout to stderr so `print` cannot corrupt the protocol. Only new/changed sections and removed keys travel over the pipe.
- **W30. `xxh3` hash per section**, computed in parallel by the worker; the GUI stores received hashes and sends them on the next run.
- **W31. `notify` directory watching + ~1 s `mtime` fallback**, 20 ms debounce, skipping reloads when file bytes are unchanged.
- **W32. Incremental `check()`.** Re-checks changed sections and neighbors; caches issues per section. Global floating detection runs asynchronously after the frame and cancels on new reloads.
- **W33. GUI rendering optimizations:** greedy full-cube face merging (`fract` + `textureSampleGrad`), distant LOD using mean texture color, frustum culling, and reused GPU buffers.
- **W33b. `check_sections` depends on the 26 neighboring sections** (scaffolding extends up to 6 blocks horizontally < 16). `check_ring(keys)` returns all affected sections. `CheckOptions.gameplay` adds `blocked_access`.
- **W34. Edit layer stores each section in an `Arc`.** `plan_fill` marks cells even if they match the base so fills survive base script changes; `plan_set` omits no-op visible edits.
- **W35. Deterministic, bounded `slice_text`.** ASCII slice with border coordinates and canonical-name legend. `MAX_SLICE_SIDE = 128`.
- **W36. `World::connect` computes neighbor states from a snapshot.** Fences, walls, panes, bars, and stairs (`StairBlock.getStairsShape`) update deterministically and idempotently in parallel.
- **W37. Issue markers drawn as a post-process overlay** (`overlay::markers`) so walls do not occlude them and scene meshes/GPU buffers are not invalidated.
- **W38. `render(highlight_issues=)` accepts three forms:** `True` (runs `check()` with `limit=500`), a `CheckReport`, or an iterable of `Issue`.
- **W39. Translucency decided per material, not per state.** Faces between blocks of matching color/alpha are culled; faces between different materials are kept and depth-sorted.

## 4. Phase 7 Verification Snapshot

Measured in `--release` with real `cantera._worker` + `Pool` + `ScriptSession` + `mesh_keys` + `recheck` (add ~20 ms `notify` debounce):

| Example | Initial Load | Median Reload (total) | Script | Overhead | Target |
|---|---:|---:|---:|---:|---|
| `pueblo.py` (160x160, 1.06M blocks) | 68.3 ms | 21.2 ms | 17.7 ms | 3.5 ms | total < 150 ms |
| `ciudad.py` (320x320, 6.4M blocks) | 190.4 ms | 94.6 ms | 86.5 ms | 8.1 ms | overhead < 150 ms |
| `terreno.py` (2000x2000) | 2,770.9 ms | 608.8 ms | 509.8 ms | 98.4 ms | overhead < 150 ms |

*(For the latest post-UI-redesign numbers, see [../status.md](../status.md).)*

## 5. Known Limitations

- `check()` does not validate portal sizes, mob spawning geometry, or redstone circuits; support rules cover the common building blocks.
- In `cantera-render`, a few less common non-cubic blocks still fall back to simplified bounding shapes; use `check`, `describe`, and `slice_text` for exact state inspection.
