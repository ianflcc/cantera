# cantera (Python)

Build Minecraft structures from a script, as big as you like, and save them
as `.litematic` or `.schem`.

```python
import cantera as c

w = c.World()
w.box((0, 0, 0), (40, 0, 40), "grass_block")
w.sphere((20, 12, 20), 10, c.mix({"stone_bricks": 6, "mossy_stone_bricks": 2}, seed=1))
w.save("castle.litematic")
```

Python gives the orders; Rust does the work. Every call below is one trip
into Rust that runs in parallel and releases the GIL: `box`, `fill`,
`sphere`, `ellipsoid`, `cylinder`, `polygon`, `line`, `replace`, `clear`,
`set_many`, `save`. The space you never touch costs no memory.

Read `help(cantera)` or the `.pyi` stubs for the whole API, with examples.

## Landscapes (needs numpy)

```python
import cantera as c

h = c.noise.heightmap(2000, seed=7)                 # int32 [x][z] heights
river = c.noise.rivers(2000, seed=7)                # bool mask
w = c.World()
w.terrain(np.where(river, 60, h), top="grass_block", fill="dirt", deep="stone")
w.fill_air(((0, 61, 0), (1999, 62, 1999)), "water")  # fills the valleys
w.paste_many(tree, w.scatter(12, seed=1), rotate="random")
```

`terrain` (heightmap or biome map to ground), `to_array` / `from_array` (a
region as a `uint32` array of block ids, see `block_id`), `heightmap`,
`highest`, `surface`, `where`, `exposed`, `smooth`, `erode`, `overlay`,
`scatter`, `road`, `paste_many`, and `c.noise` (Perlin, simplex, Worley,
fractal) and `c.layout` (grids and lots) are one call each: no loop over
blocks. numpy is only needed by the calls that take or return arrays.
