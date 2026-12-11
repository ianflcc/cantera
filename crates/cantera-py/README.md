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
