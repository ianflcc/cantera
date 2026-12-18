# Project Status (`cantera`)

Last updated: 2026-12-17.

All 98 steps of the full block catalog initiative ("all blocks") and Phases 0–4 (`T0.1`–`T4.5`) of the `cantera-gui` UI redesign are closed on `main`. The `cantera-render` mesher is back within baseline, and the visual review and block-picker measurements are complete.

## Full Block Catalog Summary

| Workstream | Steps Completed | Status |
|---|---:|---|
| Sub-plan 1 — catalog, model baker, render | 40 / 40 | **Closed** |
| Sub-plan 2 — block entities | 23 / 23 | **Closed** |
| Sub-plan 3 — fluids and alpha | 9 / 9 | **Closed** |
| Sub-plan 4 — GUI and MCP | 9 / 9 | **Closed** |
| Sub-plan 5 — 3D converter | 17 / 17 | **Closed** |
| **Total** | **98 / 98** | **Closed** |

## Closing Measurements

Details and procedures are documented in [reference/benchmarks.md](reference/benchmarks.md) (see "All-Blocks Closing Measurements").

| Metric | Result | Limit |
|---|---:|---:|
| GUI frame, `DamagedHelmet.glb` size 64 (prior run) | 2.00 ms | <= 3.81 ms |
| Block picker open, `DamagedHelmet.glb` 64 | 13.12 / 11.80 ms max | <= 16 ms |
| After closing block picker, `DamagedHelmet.glb` 64 | 4.85 / 4.88 ms avg | 4.94 / 4.93 ms prior baseline |
| `big_world` | 1.66 s, 81.6 MB | <= 1.96 s, <= 86 MB |
| Reload latency: `pueblo` / `ciudad` | 34 / 93 ms | 33 / 95 ms + 5% |
| Reload latency: `terreno` | 518–571 ms (overhead 77–97 ms vs 98 ms) | 500 ms + 5% (variance is in the Python script) |
| `convert` `DamagedHelmet.glb` 128 | +0.7% to +5.4% | <= +10% |
| `convert` `DamagedHelmet.glb` 256 | +6% to +7% | — |
| `convert --slopes` 128 | +15% (new partial-shape work) | — |
| `blocks_showcase_mesh` | **1.20–1.23 ms** at `8f10baa` | 1.39 ms baseline |
| Textured ocean 256, warm frame | 1.32 ms (below `DamagedHelmet` frame) | <= 1.5x |

## Key Fixes from All-Blocks Closing

- The block picker cancels pending requests when changing filters or closing, processes up to 8 active requests, and uploads one thumbnail per frame. `CANTERA_FPS` writes off the UI thread.
- At `8f10baa`, the `cantera-render` mesher merges appearance and fluid classification into a single lookup per block state and skips air before touching the cache. Bisection traced the initial regression to `a70f301`.
- At `fbd08ba`, the baker fills omitted default properties for stairs, grass blocks, and hanging signs. A test against the 26.2 client compares baked models with fully specified states.
- `67246af` fixed winding orientation on baked viewer faces. `bdab4f1` preserved object opacity on transparent backgrounds in the CPU renderer (e.g. picker thumbnails).
- `e9b1d4a` moved per-face colors out of `CellColor` into a `FaceMap` populated only when the palette uses them, restoring converter speed to baseline, and memoized `--slopes` candidate geometry (previously 5.5 s).
- `5a6cd1f` updated the GUI mesher to query fluids and occlusion per block rather than per cell (previously `pueblo` reload jumped to 206 ms and initial `terreno` load to 146 s).
- `e3dbf97` updated the `cantera-render` mesher to format each block name only once when classifying fluids.
- `7731228` recovered the `tinted_leaves_use_default_foliage` test and the `convert_helmet` benchmark from `../cantera-s2`.

## UI Redesign Closing (2026-12-17)

Phases 0–4 (`T0.1`–`T4.5`) completed on `main`:

- **Rust tests (debug & release):** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --offline -j 2 -- -D warnings`, and `cargo test --workspace --offline -j 2` all passing.
- **JAR tests (`CANTERA_TEST_JAR=local/26.2.jar`, `--include-ignored`):** 357/357 unit tests in `cantera-core`, `cantera-world` (`big_world` 2.32 s, 81.6 MB), `cantera-render`, and `cantera-gui` (335/335 unit + 4/4 `worker`) passing in `--release`.
- **Python/MCP extension:** `maturin develop --release` and `pytest crates/cantera-py/tests` -> **362 passed**.
- **Live reload (`measure_reload_latency`, `--release`):**
  - `pueblo.py`: 43.7 ms total median (script 20.6 ms, overhead 23.2 ms).
  - `ciudad.py`: 103.8 ms total median (script 92.5 ms, overhead 10.1 ms).
  - `terreno.py`: 574.7 ms total median (script 478.1 ms, overhead 96.9 ms vs 98 ms baseline).

## Remaining Notes & Local Cleanup

- **Bedrock mapping coverage:** 70.8% (841/1,188 eligible block ids from the 26.2 registry, `69cf387`). Unmapped blocks export as air with a warning.
- **CI / cross-platform:** Windows installer was verified manually; Linux and macOS release binaries were built by CI but not run manually. See [guides/ci-validation.md](guides/ci-validation.md).
- **Local worktrees / artifacts (not touched):**
  - `../cantera-bis` (detached) and `../cantera-base` — measurement worktrees; safe to remove with `git worktree remove --force`.
  - `../cantera-s1` (`s1-t8`) and `../cantera-s2` (`s2-p5`) — superseded uncommitted copies of work already in `main`.
  - `target/bisect`, `target/bisect2`, `target/base`, `target/bench-out` — measurement artifacts (`target/bench-out/cantera_7ba6c00_1.exe` is the baseline converter binary).
  - `../cantera-wt` (`wip-phase5`) — commits already merged in `f283ad8`; removable via `git worktree remove ../cantera-wt && git branch -D wip-phase5`.

## Useful Commands

- **Full Rust check:**
  ```sh
  cargo fmt --all --check
  cargo clippy --workspace --all-targets --offline -j 2 -- -D warnings
  cargo test --workspace --offline -j 2
  ```
- **Python extension:**
  ```sh
  VIRTUAL_ENV=.venv .venv/Scripts/maturin develop --release -m crates/cantera-py/Cargo.toml
  pytest crates/cantera-py/tests
  ```
- **Live reload latency:**
  ```sh
  CANTERA_TEST_PYTHON=.venv/Scripts/python.exe cargo test --release -p cantera-gui --test worker -- --include-ignored --nocapture measure_reload_latency
  ```
- **Converter benchmark:**
  ```sh
  CANTERA_HELMET_GLB=local/real/DamagedHelmet.glb cargo bench -p cantera-core --bench convert_helmet
  ```
  (`CANTERA_TEST_JAR` is optional. `convert` does not overwrite without `--force`. `.schem` files may differ in bytes only due to palette ordering — decode blocks when comparing.)
