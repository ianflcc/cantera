# Building Minecraft with cantera: a guide for agents

You write Python; Rust does the work. This guide is enough to build anything
from a house to a city. Read `help(cantera.World)` for every method, and
`cantera.guide()` prints this file.

```python
import cantera as c

w = c.World()
w.box((0, 0, 0), (19, 0, 19), "grass_block")
w.box((2, 1, 2), (17, 6, 17), "stone_bricks", hollow=True)
print(w.check())                 # nothing found?
w.render("look.png")             # then look at it
w.save("build.litematic")
```

## The loop: build, look, check, correct

1. **Build** with whole-shape calls (below).
2. **Look**: `w.render("a.png")` (isometric), `w.render("top.png", view="top", grid=True)`
   (a map with coordinates), `w.render("cut.png", view="slice", y=12)` (one floor).
   Open the PNG and judge it. The renderer draws the real silhouettes of stairs
   (including inner and outer corners), slabs, doors, trapdoors, plants, beds, chests,
   anvils, buttons, ladders, lanterns and connected fences, walls and panes, so stair
   direction and arms are visible. Glass, water, ice, leaves, honey and slime are drawn
   translucent, so what is behind or inside them shows.
   `w.render("debug.png", highlight_issues=True)` circles in the picture the exact blocks
   `check()` reports (red: structure and physics, cyan: loose fluid, amber: floating, too
   new, blocked access), even behind a wall; pass `report = w.check(gameplay=True)` or a list
   of its issues to mark only those. It works in every view, `view="slice"` included.
3. **Read**: `print(w.describe())` lists size, the main blocks and what each band of
   heights is made of, so you can reason without a picture.
   `print(w.slice_text(y=2))` (or `x=`, `z=`, plus `region=`) prints one plane as text,
   one character per block (`.` is air, arrows `^ v < >` for stairs, doors and ladders),
   with exact coordinates on the edges and a `Legend:`. Use it to verify the alignment of
   walls, doors and corridors to the block in few tokens. Planes are at most 128 x 128.
   The text is the same for the same build in any process.
4. **Check**: `print(w.check())` finds what pictures hide, each with `(x, y, z)`:
   - `unsupported`: torch, plant, carpet, rail, sign, ladder, button, lantern with
     nothing to hold it;
   - `broken_door`, `broken_bed`, `broken_plant`: a half is missing, or it hangs in the air;
   - `loose_fluid`: water or lava with air under or beside it (it would flow);
   - `falling_block`: sand, gravel, concrete powder, anvil or dragon egg over nothing, or
     scaffolding with no supported column within 6 blocks (a column without a base reports
     only its lowest block);
   - `blocked_access` (only with `w.check(gameplay=True)`): a door with a solid block in front
     or behind, or stairs with less than 2 blocks of headroom;
   - `floating`: a group of blocks that does not touch the ground layer;
   - `too_new`: a block that does not exist in the world's Minecraft version.
5. **Correct** the cause, not the symptom, and run again until `w.check().ok`.
   `w.check(region=...)` looks at a part; `gameplay=True` adds `blocked_access`; `floating=False` skips the slow check on
   huge worlds; `limit=` lists more than 50 per kind.

Done means: `check()` is clean, the render looks right, `save()` wrote the file.

## Connecting fences, walls, panes and stairs

Fences, walls, glass panes, iron bars and stairs keep their neighbours in their
state (`north=true`, `east=low`, `shape=inner_left`). After placing a roof with
corners, an enclosure or a window, call `w.connect()` (or `w.connect(region=...)`): it
rewrites those states in parallel from what is next to each block, and returns how many
blocks changed (a second call returns 0). The result is the same before or after
`paste(..., rotate=, mirror=)`. Place plain blocks (`"oak_fence"`,
`"oak_stairs[facing=south]"`) and let `connect()` set the arms and corners; never loop
over blocks to set them.

## Roofs, arches, domes and curves

`w.roof(footprint, "gable"|"hip"|"cone", stairs=..., slab=..., full=None)` covers a box
with correctly oriented stairs and slabs (corners already joined; `full=` closes the
gable ends). `w.arch(a, b, rise, thickness, pattern)` spans two pillars at the same
height (`rise=0` is a lintel). `w.dome(center, radius, pattern, hollow=False)`,
`w.torus(center, major, minor, pattern, axis="y")` and
`w.sweep(points, radius, pattern, curve="catmull_rom")` (a tube along a curve: curved
bridges, walls, roots) do the work in Rust; never loop over blocks to build them.
See `examples/mirador.py`.

## Weathering

`w.sign(pos, lines, block="oak_sign[rotation=0]", glow=False, color="black")` (at most 4 lines of 15 chars; `block` must be a sign), `w.chest(pos, items, facing="north")`, `w.barrel(pos, items)` (`items` = `(item, count)` or `(item, count, slot)`), `w.banner(pos, color, patterns, rotation=0)`: block entities; they follow `copy`/`paste`, are saved in `.schem`/`.litematic`/world folders, and vanish when another block replaces theirs. `w.entity_count()`.
`w.materials()` lists blocks and counts; `w.materials("md" | "csv" | "text")` is the Survival shopping list with stacks and shulker boxes (`cantera run script.py --materials list.csv` writes it for you).
`w.save("x.mcstructure")` writes a Bedrock structure: blocks with no Bedrock twin come out as air and a `CanteraWarning` names them (stairs, slabs and logs of wood, plus plain blocks, are mapped). `w.save_nbt_parts(folder, tile=48)` writes vanilla `.nbt` structure tiles (at most 48 per side) for structure blocks and datapacks.
`w.weather(region=None, snow_above=None, moss_near_water=None, wear=0.0, seed=0)`
ages a finished build in one parallel pass: snow on sky-facing tops from a height up,
mossy bricks near water, cracked bricks on exposed edges. It returns how many blocks it
changed; the same seed gives the same result. Do it last (after `connect()`), never with
a loop over blocks.

## Rules that make builds good the first time

- **No loops over blocks.** One `box`, `sphere`, `cylinder`, `polygon`, `fill`,
  `replace` places millions of blocks in milliseconds. A Python `for` over single
  blocks is hundreds of times slower. Loops over *buildings*, *floors* or *lots*
  are fine (tens to thousands of iterations).
- **Order matters, later calls win.** Big solids first, then carve with `"air"`,
  then details. `hollow=True` on a box keeps what was inside.
- **Coordinates are blocks:** x east, y up, z south. Two corners include both
  corners: `box((0,0,0),(9,0,9))` is 10 x 1 x 10.
- **Block states:** `"oak_stairs[facing=south,half=bottom]"`. For stairs `facing`
  points to the high (back) side: a roof slope that rises to the north uses
  `facing=north`. A bed's `facing` points from its foot to its head. A wall torch,
  ladder or wall sign has `facing` pointing *away* from the block it leans on. A
  door needs both halves (`half=lower` on the floor, `half=upper` above it).
  Use `c.find_blocks("stair")` and `c.block_info("oak_stairs")` for names and states.
- **Support everything:** torches, plants and carpets stand on a block; wall
  attachments lean on one; lanterns hang from one (`hanging=true`) or stand on one.
  Water and lava need walls and a floor.
- **Ground:** build on a terrain or a floor; `check()` flags anything not
  connected to the lowest layer (`ground=` moves that layer).
- **Variety is cheap:** `c.mix({"stone_bricks": 6, "mossy_stone_bricks": 2}, seed=1)`
  is a deterministic random pattern for any shape.
- **Reuse:** build a thing once in its own `World`, take a `Template`
  (`t = house.copy(region, anchor=...)`), then `w.paste(t, at, rotate=90, mirror="x")`
  (states rotate with it) or `w.paste_many(t, points, rotate="random", seed=1)`.
  Pasting the same template many times shares memory. Use `mode="ignore_air"` to
  keep the ground around a pasted house.

## Landscapes and cities (needs numpy)

```python
h = c.noise.heightmap(2000, seed=7)                    # int32 [x][z]
w.terrain(h, top="grass_block", fill="dirt", deep="stone")
w.fill_air(((0, 61, 0), (1999, 62, 1999)), "water")    # sea level fills the valleys
w.smooth(iterations=2); w.erode(iterations=10)         # soften and weather
spots = w.scatter(12, seed=1)                          # Poisson-disk points on the ground
w.paste_many(tree, spots, rotate="random", seed=1)
lots, streets = c.layout.lots((0, 0), (399, 399), lot=(24, 24), street=10)
w.road([(0, 5), (300, 40)], width=3, block="gravel")
```

- A road that must avoid steep ground: `w.road(points, 3, "gravel", max_slope=1, slab="stone_slab", max_cut=2, bridge=True)`
  finds its own way (A*) between consecutive points, puts slabs before one-block rises,
  digs into hills and decks over water; with no way it raises `ValueError` (never a
  straight line). Without `max_slope` the old straight road is unchanged.
- A biome map is a 2D array of block ids shaped like the heightmap:
  `top = np.where(h < 62, c.block_id("sand"), c.block_id("grass_block"))`.
- `w.heightmap()`, `w.surface(x, z)`, `w.highest(x, z)`, `w.where(block)`,
  `w.exposed()`, `w.count(block, region=...)` answer "what is there?" without loops.
- `w.to_array(region)` / `w.from_array(a, origin)` move a region to numpy and back
  (uint32 block ids; 0 is air; ids differ between runs, so use `c.block_id`).
- Make a lamp or a tree once, `scatter` or `layout.grid` the positions, `paste_many`.
- Put things on the real ground: `w.heightmap()[x, z] + 1`, not a guessed height.

## Determinism

The same script gives the same world: `mix`, `noise`, `scatter` and
`paste_many(rotate="random")` all take a `seed`. `w.fingerprint()` is a hash of
the whole build: compare two to know if a change altered anything. Saved files
differ only by their timestamps.

## Big builds

Memory grows with what you build, not with the box around it. A 2000 x 2000
terrain is ~30 MB. `w.stats()` shows size and memory. Call `w.compact()` after
heavy editing. Operations over more than 4 million sections raise a clear error
(a typo such as a radius of 1e9).

## Saving

`w.save("name.litematic")` (Litematica) or `w.save("name.schem")` (WorldEdit);
the extension picks the format and `version=` the Minecraft version. Blocks that
do not exist in that version are reported by `check()` and warned on save.
`cantera run script.py -o out.litematic` runs a script and saves where you say.

## Hand edits from the GUI

Blocks placed or removed by hand in `cantera-gui` are kept next to the script
as `<script>.edits.json` and laid over every run. To build the same thing
without the GUI, apply them after building:

```python
w = build()
w.apply_edits("casa.edits.json")  # returns block names it did not know
w.save("casa.litematic")
```

Under the GUI a bare `w.save()` writes nothing: it shows `w` in the viewer.

### Live with the GUI, over MCP

With `cantera-gui` open, `python -m cantera.mcp` links to it by itself (the GUI
listens on 127.0.0.1 only and writes its port and a token to `~/.cantera/live.json`;
set `CANTERA_LIVE_FILE` to move that file). The loop is the same, with a window:

1. **Build** (`build` tool): each successful call ends with `GUI: synced` and the
   changed sections appear in the window as they happen.
2. **Look**: the person sees it too; `render` gives you the picture.
3. **Check** with `check`; **correct** and build again.
4. Before rebuilding something the person may have touched, call `user_edits`: it lists
   the blocks painted by hand since you last asked (`x y z block`, `removed` for one they
   undid). A rebuild of those cells overwrites them, so keep or re-apply what they chose.

`live_status` says whether the link is up. If the window closes mid-session, the
next `build` says so and keeps working locally; nothing fails.

## Examples to copy from

`examples/casa.py` (house), `torre.py` (tower), `castillo.py` (castle),
`pueblo.py` (village), `ciudad.py` (city), `mirador.py` (pavilion with roof, arch and dome). Each has `build()` returning a
`World` and passes `check()`.

## When something goes wrong

Errors name the call and the argument (`World.fill(pattern): ...`) and suggest
the closest valid block. A `BlockError` lists near names; `c.find_blocks("x")`
searches. If `render` is slow or has no GPU it falls back to the CPU.
