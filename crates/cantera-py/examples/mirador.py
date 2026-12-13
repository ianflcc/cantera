"""A small pavilion: arched gate, hip roof and a glass dome on a round
tower, built with `roof`, `arch`, `dome` and `torus`.

    cantera run examples/mirador.py -o mirador.litematic
    python examples/mirador.py mirador.litematic
"""

import sys

import cantera as c


def build(w=None, at=(0, 0, 0)):
    """Builds the pavilion into `w` (a new World if omitted) with its lowest
    corner at `at`, and returns the world."""
    w = w or c.World()
    x0, y0, z0 = at

    # Hall: a stone shell with a gate cut through the south wall.
    w.box((x0, y0, z0), (x0 + 12, y0, z0 + 8), "stone_bricks")
    w.box((x0, y0 + 1, z0), (x0 + 12, y0 + 5, z0 + 8), "stone_bricks", hollow=True)
    w.box((x0 + 5, y0 + 1, z0 + 8), (x0 + 7, y0 + 3, z0 + 8), "air")
    w.arch((x0 + 4, y0 + 1, z0 + 8), (x0 + 8, y0 + 1, z0 + 8), 4, 1, "chiseled_stone_bricks")

    # Roof: a hip roof of spruce stairs and slabs over the hall.
    w.roof(
        ((x0 - 1, y0 + 6, z0 - 1), (x0 + 13, y0 + 6, z0 + 9)),
        "hip",
        stairs="spruce_stairs",
        slab="spruce_slab",
    )

    # Tower: a round shaft, a ring at the top and a glass dome.
    tx, tz = x0 + 6, z0 + 4
    w.cylinder((tx, y0 + 7, tz), 3.5, 5, "stone_bricks")
    w.cylinder((tx, y0 + 8, tz), 2.5, 4, "air")
    w.torus((tx, y0 + 12, tz), 4, 1, "polished_andesite")
    w.dome((tx, y0 + 12, tz), 4, "glass", hollow=True)

    w.connect()
    return w


if __name__ == "__main__":
    world = build()
    print(world.check())
    if len(sys.argv) > 1:
        world.save(sys.argv[1])
