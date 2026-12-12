# cantera (Python)

Build Minecraft structures from a script, as big as you like, and save them
as `.litematic` or `.schem`.

```python
import cantera as c

w = c.World()
w.box((0, 0, 0), (40, 0, 40), "grass_block")
w.sphere((20, 12, 20), 10, c.mix({"stone_bricks": 6, "mossy_stone_bricks": 2}, seed=1))
print(w.check())                 # what would break in the game
w.render("look.png")             # look at it
w.save("castle.litematic")
```

Python gives the orders; Rust does the work. Every call is one trip into Rust
that runs in parallel and releases the GIL. The space you never touch costs no
memory: a 2000 x 2000 terrain of 259 million blocks takes 29.5 MB and is
generated in under a second.

The import name is `cantera`; the distribution is `cantera-mc` (`cantera` on
PyPI is a chemistry package). Python 3.9 or newer, one abi3 wheel per
platform. numpy is optional and only needed by the calls that take or return
arrays.

## Install and build from source

```sh
pip install cantera-mc numpy          # numpy is optional
```

From a checkout (`Scripts\` instead of `bin/` on Windows):

```sh
python -m venv .venv && .venv/bin/pip install maturin pytest numpy
VIRTUAL_ENV=$PWD/.venv PATH=$PWD/.venv/bin:$PATH maturin develop --release -m crates/cantera-py/Cargo.toml
.venv/bin/python -m pytest crates/cantera-py/tests
```

## What is in the box

| Area | Calls |
|---|---|
| **Shapes** | `box` (solid or `hollow=True`), `sphere`, `ellipsoid`, `cylinder` (any axis), `polygon` (extruded), `line`, `fill(shape, pattern)`, `replace`, `clear`, `set`, `set_many` |
| **Patterns** | a block name or `Block`, or `c.mix({"a": 6, "b": 2}, seed=1)` (deterministic weighted random) |
| **Block states** | `"oak_stairs[facing=south,half=bottom]"`, `c.Block("oak_stairs", facing="south")`, `c.find_blocks("stair")`, `c.block_info(name)` |
| **Reuse** | `w.copy(region, anchor=)` gives a `Template`; `w.paste(t, at, rotate=, mirror=, mode=)` rotates block states too; `w.paste_many(t, points, rotate="random", seed=)`; `c.load(path)` reads `.schem`, `.litematic` and `.nbt`; `c.from_model("statue.glb", height=60)`; `c.template("house.py")` runs a script that returns a template (cached) |
| **Terrain** (numpy) | `w.terrain(heightmap, top=, fill=, deep=)`, `w.fill_air`, `w.smooth`, `w.erode`, `w.overlay`, `w.scatter`, `w.road`; `c.noise.perlin / simplex / worley / fbm / heightmap / rivers`; `c.layout.grid / lots` |
| **Queries** (numpy) | `w.heightmap()`, `w.highest`, `w.surface`, `w.where`, `w.exposed`, `w.count`, `w.to_array`, `w.from_array`, `c.block_id`, `c.block_name` |
| **Look** | `w.render(path, view="iso" / "top" / "side" / "slice", region=, grid=True)`, or a free camera with `eye=` and `target=`; returns an `Image` |
| **Check** | `w.check()`, `w.describe()`, `w.fingerprint()` |
| **Save** | `w.save("x.litematic" / "x.schem", version=)`, `w.stats()`, `w.materials()` |

Read `help(cantera)` or the `.pyi` stubs for every argument, with examples.

## Landscapes (needs numpy)

```python
import numpy as np
import cantera as c

h = c.noise.heightmap(2000, seed=7)                 # int32 [x][z] heights
river = c.noise.rivers(2000, seed=7)                # bool mask
w = c.World()
w.terrain(np.where(river, 60, h), top="grass_block", fill="dirt", deep="stone")
w.fill_air(((0, 61, 0), (1999, 62, 1999)), "water")  # fills the valleys
w.paste_many(tree, w.scatter(12, seed=1), rotate="random")
```

Height maps and biome maps are `[x][z]` arrays; dense volumes are `[x][y][z]`
`uint32` block ids. Ids are only valid inside one process: use
`c.block_id("stone")` instead of hard-coding numbers. `to_array` and
`from_array` copy (the storage is paletted, so there is no contiguous buffer to
share); they run in parallel without the GIL.

## For agents: build, look, check, correct

```python
print(w.check())      # unsupported torches, broken doors/beds, loose water, floating blocks...
print(w.describe())   # size, main blocks and layers as text
w.fingerprint()       # same build, same hash, in any process
print(c.guide())      # AGENTS.md: the loop, the rules and the cheat sheet
```

`check()` reports what a render hides, each issue with its `(x, y, z)`:

| `issue.kind` | Meaning |
|---|---|
| `unsupported` | torch, plant, carpet, rail, sign, ladder, button or lantern with nothing to hold it |
| `broken_door`, `broken_bed`, `broken_plant` | a half is missing, or it hangs in the air |
| `loose_fluid` | water or lava with air under or beside it |
| `floating` | a group of blocks that does not touch the ground layer (`ground=` moves that layer) |
| `too_new` | a block that does not exist in the world's Minecraft version |

The report has `ok`, `issues`, `totals` (all of them, even past `limit`),
`notes` and a readable `print(report)`. `limit=` caps how many of each kind are
listed; `floating=False` skips the connectivity check on huge worlds (it is
skipped, with a note, above 2^29 cells). `check()` does not know every rule of
the game: it does not look at portals, redstone or falling blocks.

`fingerprint()` hashes block names and positions, so it does not depend on the
process, the order the blocks were placed or how they are stored. Saved files
differ only by their timestamps.

**Without a shell:** `python -m cantera.mcp` (or the `cantera-mcp` script) is a
stdio [MCP](https://modelcontextprotocol.io) server that keeps one `World` and
offers the tools `build`, `render`, `check`, `describe`, `save` and `guide`.
`build` runs the code it receives with `exec`, like a Python prompt: connect it
only to agents you would let run Python.

**Claude Code:** `skills/cantera-build` in the repository is a skill with the
same flow. Copy it to `.claude/skills/cantera-build/`.

## Examples

`examples/` has a house, a tower, a castle, a village and a city. Each has a
`build()` that returns a `World`, passes `check()` and gives the same
fingerprint every time. See `examples/README.md`.

## Command line

```sh
cantera run examples/castle.py -o castle.litematic
```

`cantera run` starts your Python with the script and tells it where to write:
the script calls `w.save()` with no path and the file goes to `-o`.

## Performance (release build, measured on the development machine)

| Case | Result |
|---|---|
| 500 pastes of a 50 653-block template with random rotation and mirror | 0.29 s, +28 MB |
| 2000 x 2000 terrain with 3 biomes, rivers, water and 1000 trees | about 0.7 s |
| Terrain of 259 million blocks | 29.5 MB |
| `examples/ciudad.py` at `size=2000` (252 million blocks) | 2.1 s and 69 MB to build; `check()` about 19 s |
| Cost of one Python to Rust call, and `import cantera` | run `python crates/cantera-py/bench/overhead.py` |

## Errors

Errors name the call and the argument (`World.fill(pattern): ...`) and suggest
the closest valid block. `BlockError`, `PatternError`, `VersionError` and
`EmptyWorldError` derive from `CanteraError` (a `ValueError`); wrong argument
types raise `TypeError`.
