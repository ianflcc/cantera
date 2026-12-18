<div align="center">

# cantera

**Turn 3D models or Python scripts into Minecraft Java builds.**

<img src="docs/media/before-after.gif" alt="A 3D helmet model next to the same helmet converted to Minecraft blocks by cantera" width="640">

<sub>Model: <a href="https://github.com/KhronosGroup/glTF-Sample-Assets/tree/main/Models/DamagedHelmet">Battle Damaged Sci-fi Helmet</a> by theblueturtle_, CC BY 4.0.</sub>

[![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-blue)](#license)
[![Minecraft](https://img.shields.io/badge/Minecraft%20Java-1.20%2B-green)](#limitations)

Convert **glTF/GLB**, **OBJ** (with `.mtl` & textures), and **STL** meshes — or build huge procedural structures from **Python / AI agents** — and export to **`.schem`** (WorldEdit), **`.litematic`** (Litematica), or **Anvil** worlds.

</div>

---

## What is cantera?

`cantera` gives you three ways to create Minecraft Java (1.20+) builds:

1. **CLI (`cantera`)** — Fast command-line converter from 3D models to `.schem` / `.litematic`.
2. **Desktop 3D App (`cantera-gui`)** — Interactive 3D preview & voxel editor with live palette/size controls, brush/mirror/selection tools, and real Minecraft texture rendering from your local client jar.
3. **Python & AI-Agent SDK (`cantera-py`)** — High-performance Rust-backed Python API (`import cantera`) for generating massive worlds, terrain, templates, and letting AI agents **build → render → check → fix** structures autonomously via `cantera.guide()`, an MCP server (`python -m cantera.mcp`), and the `cantera-build` skill.

The desktop app can check builds and mark issues, inspect summaries and text
slices, and save PNG views. Its tools also include shapes and mixed block
patterns and sweeps, connecting and weathering blocks, terrain generation and editing,
roads, template paste and scatter, and signs, containers and banners. Terrain
generation accepts weighted block mixes for its top, fill and deep layers.
The Agent panel shows the live link,
the agent guide and pending hand edits, and offers a Python console. World
edits made with these tools can be undone and redone.

```sh
cantera convert house.glb -o house.litematic --height 120
```

## Install

**Prebuilt:** download the latest release from the repository's *Releases*
page: a `.zip` (Windows) or `.tar.gz` (Linux, macOS) with the `cantera`
command-line tool and the `cantera-gui` desktop app, or on Windows the
`-setup.exe` installer (it can also add `cantera` to your `PATH`). On macOS
the first start of a downloaded binary needs *right-click → Open*, because it
is not signed.

**From source:** you need a recent [Rust toolchain](https://rustup.rs/). From a
checkout of this repository:

```sh
cargo install --path crates/cantera-cli
```

This puts a `cantera` binary on your `PATH`.

## Quick start

```sh
# A house, 120 blocks tall, as a Litematica file
cantera convert casa.glb -o casa.litematic --height 120

# A statue, 200 blocks on its longest side, filled in, concrete only
cantera convert estatua.stl -o estatua.schem --size 200 --fill solid --palette concrete

# See the built-in palettes and what is in one
cantera palettes
cantera palette show survival

# Use your own colors (see "Regenerating the color table")
cantera convert x.obj -o x.schem --colors my-colors.json
```

When it finishes, cantera prints the size and a material list, with stacks of 64
so you know what to gather for a survival build:

```
✔ house.litematic — 87x120x64, 41203 blocks
  Materials: white_concrete 12840 (200 stacks + 40)
             oak_planks     8211 (128 stacks + 19)
```

cantera never overwrites an existing output file unless you pass `--force`.

## `convert` options

| Option | What it does | Default |
|---|---|---|
| `-o <file-or-folder>` | Output file (`.schem` or `.litematic`), or export folder for `--world` / `--split` | required |
| `--world` | Write directly into a Minecraft Java 1.18+ world folder | off |
| `--y-offset N` | Vertical offset for `--world` | `0` |
| `--biome <id>` | Biome ID for chunks written with `--world` | `minecraft:plains` |
| `--no-backup` | Do not back up modified region files for `--world` | off |
| `--level-name <name>` | Level name when `--world` creates a world | output folder name |
| `--split N` | Split the build into `.litematic` parts at most N×384×N blocks | |
| `--materials <file>` | Also write the shopping list (items, stacks, shulker boxes) to a `.csv`, `.md` or `.txt` file | |
| `--size N` | Length of the longest side, in blocks | `--size 64` |
| `--height N` | Height of the model, in blocks | |
| `--scale F` | Blocks per model unit | |
| `--up y\|z` | Which model axis points up | `y` (STL: `z`) |
| `--fill hollow\|solid` | Only the outer shell, or fill the inside too | `hollow` |
| `--interior <block>` | Block for the inside with `--fill solid` | most used surface block |
| `--palette <preset\|file.txt>` | Which blocks may be used | `all` |
| `--block <id>` | Use one single block everywhere, ignoring color | |
| `--mc-version 1.21.4` | Target Minecraft version | newest known |
| `--colors <file.json>` | Use another color table | the bundled one |
| `--dither` | Apply 3D ordered dithering in OKLab space | off |
| `--slopes` | Slabs and stairs of the matched block where the surface is thin or sloped (never more blocks) | off |
| `--alpha cutout\|glass` | Translucent texture pixels: drop them, or make stained glass | `cutout` |
| `--force` | Overwrite the output file if it exists | off |

`--size`, `--height` and `--scale` are mutually exclusive.
`--world` and `--split` require an output folder; they cannot use an existing
file as `-o`.

`--fill solid` needs a closed model. If the mesh has holes, cantera warns and
exports the shell only. `--interior` has no effect without `--fill solid`.

### Palettes

Built-in presets: `all` (every block in the color table), `survival` (`all`
without blocks you cannot get in survival, such as bedrock), `wool`, `concrete`
and `terracotta`. Blocks that do not exist in the target `--mc-version` are
skipped.

A custom palette is a plain text file with one block id per line. Lines that
start with `#` are comments, and `minecraft:` is optional:

```
# my_palette.txt
stone
minecraft:oak_planks
white_concrete
```

```sh
cantera convert tower.obj -o tower.schem --palette my_palette.txt
```

Unknown ids are reported and ignored.

## Using the result

- **WorldEdit** (`.schem`): copy the file into `config/worldedit/schematics/`,
  then in game `//schem load house` and `//paste`.
- **Litematica** (`.litematic`): copy the file into `schematics/` in your
  Minecraft folder, open the Litematica load menu (default `M`, then *Load
  Schematics*) and place it.

## Desktop app

`cantera-gui` previews the result in 3D before you export it:

```sh
cargo install --path crates/cantera-gui
cantera-gui            # or: cantera-gui house.glb
```

- Open a model (File → Open…, `Ctrl+O`, or drop it on the window) and the
  preview appears in a few seconds. You can also open an existing `.schem` or
  `.litematic` to edit it (its block states, such as stairs' direction, are
  kept) and a saved project (below). Size, palette, fill and the other `convert`
  options are in the left panel; the preview updates as you change them.
- The **Materials** panel lists every block with its count. Select one to
  **Replace…** it everywhere, **Exclude** it from the palette, or
  **Highlight** it in the preview. **Copy list** puts the list on the clipboard.
- Edit blocks with the toolbar: **Place** (`1`), **Remove** (`2`),
  **Paint** (`3`), **Eyedropper** (`4`) and **Select** (`5`); `Esc` goes back
  to orbiting. Place, Remove and Paint take a **Brush** (up to 17×17×17, cube
  or sphere) and **Mirror** across X, Y or Z.
  `Ctrl+Z` / `Ctrl+Y` undo and redo. Drag to orbit, right-drag to pan, scroll
  to zoom, `F` to frame the model.
- **Select** marks a box with two clicks (or type its corners); then **Fill**
  it with the active block, **Clear** it, **Hollow** it, or **Replace** the
  block selected in Materials by the active one inside the box.
- **View → Show original model** draws the 3D model over the blocks, to see
  where the build differs from it.
- **Export…** (`Ctrl+E`) writes exactly what the preview shows, edits
  included, as `.schem` or `.litematic`, in the background. It targets the
  version of your game by default.
- **Save project** (`Ctrl+S`) writes a `.cantera` file with the model, the
  settings and your edits, so you can pick the work up another day (File →
  Open…). It stores the model's path, not the model.
- With a client jar configured (it is detected on first start, or set in
  File → Settings…), blocks show their real game textures, read from your own
  files; nothing from Mojang is bundled. Without one the preview uses flat
  colors. Settings also has **Generate from my jars…**, the same as
  `cantera colors build`.

The preview draws slabs, stairs, plants, fences, panes, carpets and snow
with their shape, and grass and leaves in the default biome's green. It
shows stairs (with inner and outer corners), slabs and the arms of fences,
walls and panes as the block state says; run `w.connect()` in a script to set
those states from the neighbours.

In the desktop preview, water is drawn as an opaque cube with the first frame
of the client's `water_still` texture and the default blue tint. It stays still
to keep the preview lightweight; a configured resource pack can override that
texture. If the texture is unavailable, the preview falls back to a flat color.
This describes the interactive preview; exported blocks and saved PNG renders
use their own existing behavior.

The app needs a GPU supported by wgpu (Vulkan, Metal, DirectX 12 or OpenGL).

## Regenerating the color table

The colors cantera knows (`crates/cantera-core/data/blocks.json`) were measured from the textures of
the Minecraft client. Only block ids and numbers are stored; no Mojang files are
included in this repository. To rebuild the table, or to include a resource pack,
point cantera at your own game files:

```sh
cantera colors build \
  --jar ~/.minecraft/versions/1.21.4/1.21.4.jar \
  --resource-pack mypack.zip \
  -o my-colors.json
```

Repeat `--jar` to cover several versions: every block records the oldest version
that has it, so `--mc-version` can filter correctly. Later `--resource-pack`s
override earlier ones, and all override the jar. Only full opaque cubes are
kept; glass, leaves, stairs, gravity blocks and similar are left out.

To regenerate both bundled block data files (`block_states.json` and
`blocks.json`) in one step, use `blocks refresh`. It refuses to overwrite either
file unless `--force` is supplied:

```sh
cantera blocks refresh \
  --jar ~/.minecraft/versions/1.21.4/1.21.4.jar \
  --data-dir crates/cantera-core/data --force
```

Repeat `--jar` for additional client versions. Resource packs can be layered
with repeatable `--resource-pack` options; they affect the color table.

## Limitations

- Java Edition 1.20 and newer only. Converting a model places blocks with
  their default state; stairs, slabs and rotated blocks only come from opening
  a schematic. Chests' contents and other block entities are not kept.
- Very large builds are refused above 2^28 blocks; lower `--size`. Models taller
  than 384 blocks convert with a warning.

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The library (`cantera-core`) has no terminal output and can be reused by other
front ends; the `cantera` binary lives in `cantera-cli` and the desktop app in
`cantera-gui`.

### cantera-world

`cantera-world` is the engine for huge builds made from code, and the base of
the Python API (`cantera-py`, below). A `World` stores blocks sparsely in 16³ sections, so
empty space costs nothing and a solid section costs a few bytes. Shapes
(`Cuboid`, `Ellipsoid`, `Cylinder`, `Prism`) are filled, replaced or cleared in
parallel with a block or a seeded weighted `mix`, and `World::save` streams
the result to `.schem` or `.litematic` without building the dense array.
Block names are checked against `crates/cantera-core/data/block_states.json`, regenerated with:

```sh
cantera blocks build --jar 1.20.jar --jar 1.21.11.jar --jar 26.2.jar -o crates/cantera-core/data/block_states.json
```

```sh
cargo bench -p cantera-world --bench world                    # performance targets
cargo test -p cantera-world --release -- --ignored big_world # 2000×384×2000 acceptance test
cargo run -p cantera-world --example sample_build            # writes local/world-sample.*
```

### cantera-py (Python)

`crates/cantera-py` is the `cantera-mc` Python package (`import cantera`), built
with [maturin](https://www.maturin.rs), not with plain cargo: `cargo build` and
`cargo run` at the repository root skip it (it is not in `default-members`), so
they work on a machine with no Python. `cargo test --workspace` and `cargo
clippy --workspace` include it but only type-check it. To build and test it:

```sh
python -m venv .venv && .venv/bin/pip install maturin pytest   # Scripts\ on Windows
VIRTUAL_ENV=$PWD/.venv PATH=$PWD/.venv/bin:$PATH maturin develop -m crates/cantera-py/Cargo.toml
.venv/bin/python -m pytest crates/cantera-py/tests
CANTERA_TEST_PYTHON=$PWD/.venv/bin/python cargo test -p cantera-cli --test run   # cantera run
```

What the Python package does, in short (the user guide is
[`crates/cantera-py/README.md`](crates/cantera-py/README.md)):

- build with whole-shape calls (`box`, `sphere`, `polygon`, `fill`, `mix`...),
  with no loop over blocks, and save `.litematic` / `.schem`;
- reuse parts with templates (`copy`, `paste` with rotation and mirror that turn
  block states, `paste_many`);
- generate terrain, noise, roads and scattered trees with numpy;
- look at the result (`render`, with the real shape of stairs, fences, beds and
  chests, translucent glass, water and leaves, and `highlight_issues=True` to
  circle the blocks `check()` reports) and find what would break in the game
  (`check`, `describe`, `slice_text` for exact text plans, `fingerprint`);
- set fence arms, wall posts and stair corners from the neighbours with
  `connect()`;
- `cantera.guide()`, a stdio MCP server (`python -m cantera.mcp`) and a Claude
  Code skill (`skills/cantera-build`) so an agent can run that loop alone.

Documentation map:

| Where | What |
|---|---|
| `crates/cantera-py/README.md` | Python user guide, API overview, measured performance |
| `crates/cantera-py/python/cantera/AGENTS.md` | the guide an agent reads (`cantera.guide()`) |
| `crates/cantera-py/examples/README.md` | the examples and how they are tested |
| `docs/README.md` | documentation index |
| `docs/status.md` | current status, verification numbers, and remaining notes |
| `docs/architecture/roadmap.md` | the phases (1-8), their status and numbers |
| `docs/architecture/world-engine.md` | how the engine works and why (decisions W1-W39) |
| `docs/architecture/design.md` | the converter design and decision log |
| `CHANGELOG.md` | what each phase added |

Rust API docs: `cargo doc --workspace --no-deps --open`.

## Support cantera

cantera is free and open source and will stay that way: there is no pro version and no locked features. If it saves you time:

- Star the repo and share what you built in [Discussions](../../discussions).
- [Sponsor the project on GitHub](https://github.com/sponsors/ianflcc).
- Need a build, a conversion or a feature for your server or project? Open a [Discussion](../../discussions) or reach out through the Sponsor page. Sponsored features land in the open-source code for everyone.

## Trademark and Minecraft

The code is free under MIT or Apache-2.0. The name "cantera" and its logo identify the official project: forks are welcome, but please give them a different name and logo.

cantera is not an official Minecraft product. It is not approved by or associated with Mojang or Microsoft. It does not ship any Minecraft assets: the color table stores only block ids and numbers, and the textured preview reads your own game files.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
