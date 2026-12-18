# `cantera` — Converter Design (v1)

> Status: **implemented** (v1 design, started 2026-12-10). Later features (slopes, dithering, alpha glass, block entities, GUI, Python/MCP) are tracked in [../status.md](../status.md) and [world-engine.md](world-engine.md).

## Goal

Open-source Rust tool that converts any downloaded 3D model (Sketchfab, etc.) into a Minecraft Java build ready to paste with WorldEdit or build with Litematica. Target audience: Minecraft builders, not programmers.

**v1 success criterion:** a typical `.glb`/`.obj`/`.stl` downloaded from the web converts with a single command into a `.schem` or `.litematic` that loads cleanly in WorldEdit and Litematica with recognizable colors.

## Decision Log (`D1`–`D28`)

| # | Decision | Chosen | Rejected Alternatives | Rationale |
|---|---|---|---|---|
| D1 | Language / shape | Rust library + CLI; GUI later | Blender addon (Python), web app | Single cross-platform binary, fast, no Blender dependency; core is reused in GUI/WASM |
| D2 | Edition & output formats | Java: `.schem` (Sponge) + `.litematic` | Bedrock `.mcstructure`, vanilla `.nbt` | Standard for Java builders; vanilla `.nbt` is limited to 48³ |
| D3 | Minecraft versions | 1.20+, selectable via `--mc-version` | 1.13+, latest only | One modern table; newer blocks are filtered by version |
| D4 | Block color source | Bundled table (numbers only) + regenerable from `.jar`/resource packs | User `.jar` only; static table only | Works without Minecraft installed and supports resource packs; no Mojang textures redistributed |
| D5 | v1 scope | Basic + hollow/solid + palettes | Dithering, stairs/slabs | Deferred to v2 (subsequently added) |
| D6 | Name | `cantera` | `cubar`, `blockify` | Short, distinctive, rarely used |
| D7 | License | `MIT OR Apache-2.0` | GPL-3.0, MIT | Standard Rust ecosystem dual license |
| D8 | CLI, code, README language | English | Spanish, bilingual | Global reach |
| D9 | Voxelization algorithm | Dense surface sampling + exterior flood fill | Triangle-box SAT + parity; column raycasting | Robust on dirty/open meshes, noise-free averaged color, parallelizable; foundation for stairs/slabs |
| D10 | Color matching | Brute force in OKLab + sRGB8 cache | KD-tree (`kiddo`) | Palettes <= ~400 blocks; fewer dependencies |
| D11 | Custom palette format | `.txt`, one block id per line, `#` comments | JSON, TOML | Editable by anyone |
| D12 | Output grid | Dense `Vec<u16>`, limit `2^28` cells | Sparse `HashMap` | Simple; `300^3` is ~54 MB |
| D13 | `.schem` version | Sponge v2 | Sponge v3 | Maximum compatibility (older WE/FAWE, Amulet, Litematica) |
| D14 | Block states in v1 | ID only, default state | Export properties | Not needed until stairs/slabs (v2) |
| D15 | Material summary | Counts in core, stack formatting in CLI | None; CSV only | Very useful for survival, nearly free |
| D16 | Output overwrite | Error if file exists unless `--force` | Always overwrite | Prevents accidentally clobbering schematics |
| D17 | Core-to-UI reporting | `Report` trait (`progress`, `warn`); `thiserror` in core, `anyhow` in CLI | `println!`/`log` in core | Keeps core reusable across CLI/GUI/WASM |
| D18 | Methodology | TDD; CI with fmt + clippy `-D warnings` + tests on Windows/macOS/Linux | Tests at the end | Binary formats break silently |
| D19 | Windows dev toolchain | `stable-x86_64-pc-windows-gnu` (MinGW) | MSVC Build Tools | Build Tools required UAC; CI still tests `windows-latest` with MSVC |
| D20 | glTF `alphaMode` OPAQUE | Ignore alpha (base factor and texture) | Always apply texture alpha | Per glTF spec; avoids discarding surfaces with garbage alpha |
| D21 | Degenerate inputs in `normalize` | Ignore non-finite vertices in bbox; `Parse` error for zero `Size/Height`, `Scale <= 0`/NaN/inf, zero-size model, and `--height` on flat model | Let NaN propagate | Dirty meshes must not crash or hang conversion |
| D22 | Palette names & IDs | Unknown preset -> `Parse` error listing presets; presets and `.txt` share lookup (unknown id warns, duplicates collapse) | Silent ignore | Typos should surface; single code path |
| D23 | `VERSIONS` & `litematic_version` | Provisional values until verified against real `.jar`s | Leave unmarked | Must match real `world_version` and Litematica source |
| D24 | Verification of D23 | `litematic_version` confirmed (Version 6 through 1.20.4, 7 from 1.20.5+, SubVersion 1); `world_version` verified for 1.20 (3463), 1.21.11 (4671), 26.2 (4903) | Keep `VERSIONS` at 1.21.8 | Litematica rejects files with `Version` higher than its own |
| D25 | `added` field across versions | **Resolved (2026-12-13):** tables regenerated with `.jar`s from 1.20, 1.21 … 1.21.11, and 26.2 so `added` reflects actual introduction versions | — | For a new MC version: add one line in `version.rs` and regenerate with all `.jar`s in chronological order |
| D26 | `zip` dependency | `deflate` only (`default-features = false`) | Default features | `.jar` and resource packs use deflate; avoids C deps (bzip2/zstd) |
| D27 | `convert` output write | Write complete file from memory at the end | Streaming write | Mid-conversion errors never leave truncated files or clobber existing output |
| D28 | Expanded denylist | Added `test_instance_block` (1.21.11 technical block) | Keep it | Not a building block |

## 1. Conversion Pipeline

```text
file ──load──> Mesh ──transform──> Mesh (units = blocks)
     ──sample──> surface cells with averaged linear color
     ──fill──> (optional) interior cells
     ──match──> BlockGrid (cell -> palette block)
     ──export──> .schem / .litematic
```

1. **Load (`load/`):** produces a common `Mesh` (positions, optional UVs, optional vertex colors, per-triangle material index). Supports glTF/GLB (node transforms, `baseColorFactor * baseColorTexture * COLOR_0`), OBJ (`.mtl` with `Kd` + `map_Kd`), and STL (gray material, meant for `--block`/`--palette`).
2. **Transform:** optional Z-up -> Y-up rotation, scale via `--size`/`--height`/`--scale`, translate min corner to `(0, 0, 0)`. After this, 1 unit = 1 block.
3. **Sample (`sample.rs`):** parallel per triangle (`rayon`). `n = ceil(longest_edge / 0.5)` barycentric samples `(i/n, j/n)` with `i + j <= n`. Bilinear texture wrap sampling multiplied by base and vertex color. Discards `alpha < 0.5`. Accumulates in linear color space into `floor(point)` cells.
4. **Fill (`fill.rs`, `--fill solid` only):** dense bitset over bbox + 1-block margin; 6-neighbor BFS from an exterior corner; unreached non-surface cells are interior. Emits `MeshLeaks` warning and exports hollow if no interior is found.
5. **Match:** linear average -> OKLab -> closest block in palette (brute force with sRGB8 cache). Interior uses `--interior` or the most common surface block. `--block` bypasses matching for the entire surface.
6. **`BlockGrid`:** `size: UVec3`, `palette: Vec<BlockId>` (index 0 = air), dense `cells: Vec<u16>` indexed by `x + z*W + y*W*L`. Limit `2^28` cells (~512 MB); height > 384 only warns.

## 2. Block Data & Colors

- **`cantera colors build`:** reads client `.jar`s and overlaid resource packs (`version.json` for `id`/`world_version`). Inspects single-variant or `axis=y` cube models (`cube_all`, `cube_column`, `cube_bottom_top`, `cube`, `cube_mirrored_all`). Computes 6-face linear average (first frame for animations), rejects any block with non-opaque pixels, and filters against `data/denylist.txt`.
- **`data/blocks.json`:** embedded via `include_str!` — ids, RGB numbers, and `added` version only. Never includes Mojang `.jar`s or textures.
- **Palettes:** built-in `.txt` presets (`all`, `survival`, `wool`, `concrete`, `terracotta`). Filtered by `--mc-version`.
- **Versions (`version.rs`):** static `name -> DataVersion` table from 1.20 onward.

## 3. Export Formats

Both formats are gzip-compressed NBT (`fastnbt` + `flate2`) sharing `BlockGrid` cell ordering (`x + z*W + y*W*L`):

- **`.schem` (Sponge Schematic v2):** `Version: 2`, `DataVersion`, `Width`/`Height`/`Length`, `Offset: [0,0,0]`, `PaletteMax`, `Palette`, `BlockData` (varint indices), `BlockEntities`.
- **`.litematic`:** `MinecraftDataVersion`, `Version`/`SubVersion`, `Metadata`, `Regions` with `BlockStatePalette` and tightly bit-packed `BlockStates` (`max(2, ceil(log2(len(palette))))` bits per entry, allowed to cross 64-bit `long` boundaries).

## 4. Errors, Warnings, and Reporting

- **`cantera-core` (`thiserror`):** `UnsupportedFormat`, `Parse`, `EmptyMesh`, `TooLarge`, `UnknownVersion`, `EmptyPalette`, `UnknownBlock`, `ColorTable`, `Io`.
- **Warnings (non-fatal):** `MissingTexture`, `NoUvs`, `MeshLeaks`, `UnknownPaletteBlock`, `ExceedsWorldHeight`, `BlockFilteredByVersion`, `InteriorIgnored`.
- **Core never prints to stdout/stderr.** It takes `&dyn Report` (`progress`, `warn`). The CLI uses `indicatif` and `anyhow`; exit codes are `0` (ok), `1` (error), `2` (usage error).

## 5. Verification

- Automated checks on `color`, `sample`, `fill`, matching, `schem` varint round-trip, `litematic` bit-packing round-trip, `blocks`, synthetic-jar `colors build`, integration fixtures, and CLI flags (`assert_cmd`).
- Manual in-game verification with Litematica and WorldEdit was completed on 2026-12-13; see [../guides/minecraft-verification.md](../guides/minecraft-verification.md).
