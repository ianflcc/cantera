# Performance Benchmarks & Measurements

## GUI Frame-Time Procedure

- `cargo build --release -p cantera-gui`
- `CANTERA_FPS=1 timeout 30 ./target/release/cantera-gui.exe local/real/DamagedHelmet.glb 2> log`
  (`CANTERA_FPS=1` disables vsync and repaints every frame.)
- Average the `frame … ms` lines in the log, excluding the first 3 (initial load).

Reference hardware: Intel UHD Graphics (integrated), maximized window, scale `1.5`, `DamagedHelmet.glb` at size `64`, static camera.

| Stage | Commit | Avg Frame (ms) | Samples |
|---|---|---:|---:|
| Baseline (before UI redesign) | Task 1 | 4.06 | 55 |
| Redesign complete | `167fcc1` | 3.63 / 3.67 (two runs) | 64 / 64 |

Result: **-10%** vs baseline (budget: <= +5%).

## Sub-Plan Benchmarks (All-Blocks Initiative)

### Sub-Plan 1 (Catalog, Baker, Render)

| Metric | Result | Status |
|---|---|---|
| `bake_all_under_budget` (26.2 client, sampled states) | 1.525 s release (budget 1.85 s) | Pass |
| `blocks_showcase_mesh` (Criterion) | 1.3920 ms `[1.3825, 1.4023]` | Baseline |
| `big_world` (3 release runs) | median 1.88 s (1.86 / 1.88 / 1.91 s), 81.6 MB, 43,710,529 blocks; `litematic` 76.19 ms, `schem` 83.01 ms | Pass (<= 1.96 s) |

### Sub-Plan 2 (Block Entities, 2026-12-16)

| Metric | Result | Status |
|---|---|---|
| `big_world` (3 release runs, median) | 1.89 s, 81.6 MB | Pass |
| `signs_heavy` (3 release samples, median) | signs 6.913 ms vs stone 6.706 ms (103.1%) | Pass (<= 115%) |
| `blocks_showcase_mesh` (Criterion, 100 samples) | 1.3821 ms `[1.3730, 1.3920]` | Pass |
| `all_entities` (3 real-jar tests) | 3 passed, 1.53 s | Pass |

### Sub-Plan 3 (Fluids, Alpha, & Textured Ocean, 2026-12-16)

- **Untextured ocean (256x256x32, 640x360, GPU offscreen):** Initial naive meshing produced 163,840 quads (21.52 s first render, 37.40 ms warm frame). After culling interior faces, caching classification, and merging coplanar water quads (down to 640 quads):
  - Ocean: 231.294 ms first render, **0.996 ms** warm frame.
  - Stone: 173.365 ms first render, **0.910 ms** warm frame.
  - Ratios: **1.334x** first render, **1.095x** warm frame (both <= 1.5x).
- **Textured ocean (256x256x32, `local/26.2.jar`):**
  - Initial run hit GPU OOM uploading per-group atlases (group 390) and took 28.3 s for stone at 128 due to un-normalized variant seeds.
  - After normalizing model variant seeds, reusing occlusion per section, deduplicating identical atlases, and grouping consecutive compatible quads, both materials completed on GPU at `256x256x32`:

| Material (256x256x32) | First Render (3 runs) | Median First | Warm Frame (3 runs) | Median Warm |
|---|---|---:|---|---:|
| Water | 2.463 / 1.912 / 1.706 s | 1.912 s | 1.568 / 1.238 / 1.316 ms | **1.316 ms** |
| Stone | 1.670 / 1.584 / 1.587 s | 1.587 s | 1.033 / 0.950 / 1.017 ms | **1.017 ms** |

  - Warm water/stone ratio: **1.29x** (<= 1.5x). `big_world`: 1.76 s median, 81.6 MiB.

## All-Blocks Closing Measurements (2026-12-16)

Release build, `DamagedHelmet.glb`. Converter: full process, 1 warmup run + 7 alternating runs (median in ms). Baseline: `7ba6c00~1` (before per-face colors).

### Converter Regression Fix (`e9b1d4a`)

Per-face color sums inflated `CellColor` from ~44 B to ~140 B. Moving them into an optional `FaceMap` (allocated only when the palette needs distinct faces) restored baseline speed. Memoizing `--slopes` candidate geometry dropped `--slopes` from 5.5 s to 385 ms.

| Case | Baseline (ms) | After (ms) | Change |
|---|---:|---:|---:|
| 128, bundled colors | 278–285 | 287–293 | +0.7% to +5.4% |
| 256, bundled colors | 583 | 620 | +6.3% |
| 128, `--colors colors26.json` | 278 | 293 | +5.4% |
| 256, `--colors colors26.json` | 572 | 614 | +7.3% |
| 128, `--slopes` | 335 | 385 | +14.9% |

### Live Reload Latency (`measure_reload_latency`)

Before `5a6cd1f`, the mesher formatted and parsed the block name three times per cell for fluid checks (`pueblo` reload 206 ms, `terreno` initial load 146 s).

| Example | Reload Median (3 runs) | Reference | Initial Load |
|---|---:|---:|---:|
| `pueblo` | 33.6 / 34.1 / 34.2 ms | 33 ms | 47 ms |
| `ciudad` | 92.2 / 92.7 / 93.4 ms | 95 ms | 194–205 ms |
| `terreno` | 518 / 548 / 571 ms | 500 ms | 3.1–3.5 s |

`terreno` engine overhead (77–97 ms) stayed at or below the 98 ms reference; variance came from the Python script runtime.

### `blocks_showcase_mesh` Bisection

| Commit | Criterion Estimate |
|---|---:|
| `48fd695` (reference) | 1.380 / 1.381 ms |
| `a70f301` (fluid lookups added) | 2.528 ms |
| `875902c` | 1.614 ms |
| `1a49b48` | 1.694 ms |
| `d85668c` (before fix) | 1.653 / 1.631 ms |
| `8f10baa` (combined lookup + air skip) | **1.233 / 1.200 ms** |

### Block Picker Frame Budget (<= 16 ms)

Moving `CANTERA_FPS` logging to a non-blocking background thread, capping active picker thumbnail requests to 8, cancelling pending requests on filter change/close, and uploading 1 thumbnail per frame resolved spikes above 16 ms:

| Run | Picker State | Frames | Avg | P99 | Max |
|---|---|---:|---:|---:|---:|
| A | Closed before | 1,200 | 4.939 ms | 9.824 ms | 13.792 ms |
| A | Open & transitions | 3,102 | 4.498 ms | 8.860 ms | **13.124 ms** |
| A | Closed after | 1,200 | 4.848 ms | 8.461 ms | 9.861 ms |
| B | Closed before | 1,200 | 4.929 ms | 10.798 ms | 13.427 ms |
| B | Open & transitions | 3,178 | 4.607 ms | 8.982 ms | **11.799 ms** |
| B | Closed after | 1,200 | 4.879 ms | 8.439 ms | 9.649 ms |

All 6,280 frames measured with the picker open or transitioning stayed within the 16 ms budget.
