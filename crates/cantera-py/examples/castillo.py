"""A castle: a curtain wall with a gate, a watchtower (`torre.py`) on every
corner, a keep with a real door, and a courtyard path.

    cantera run examples/castillo.py -o castillo.litematic
    python examples/castillo.py castillo.litematic
"""

import sys

import cantera as c
import torre

HALF = 34  # the walls run from -HALF to +HALF on x and z


def build():
    w = c.World()
    bricks = c.mix({"stone_bricks": 6, "mossy_stone_bricks": 2, "cracked_stone_bricks": 2}, seed=11)
    roof = c.mix({"dark_oak_planks": 3, "spruce_planks": 1}, seed=5)

    # Ground: stone from the bottom up to a grass top, so nothing floats.
    w.box((-HALF - 8, -3, -HALF - 8), (HALF + 8, -2, HALF + 8), "dirt")
    w.box((-HALF - 8, -1, -HALF - 8), (HALF + 8, -1, HALF + 8), "grass_block")

    # Curtain wall: a hollow box 10 high with a walkway and a notch pattern.
    w.box((-HALF, 0, -HALF), (HALF, 9, HALF), bricks, hollow=True)
    w.box((-HALF + 1, 7, -HALF + 1), (HALF - 1, 7, HALF - 1), "stone_bricks", hollow=True)
    w.set_many(
        ((x, 9, z), "air")
        for x in range(-HALF, HALF + 1, 2)
        for z in (-HALF, HALF)
    )
    w.set_many(
        ((x, 9, z), "air")
        for z in range(-HALF, HALF + 1, 2)
        for x in (-HALF, HALF)
    )

    # Gate in the south wall: a 5x6 opening, a portcullis of iron bars.
    w.box((-2, 0, HALF), (2, 5, HALF), "air")
    w.box((-2, 5, HALF), (2, 5, HALF), "iron_bars")

    # Towers on the four corners.
    for sx in (-1, 1):
        for sz in (-1, 1):
            torre.build(w, at=(sx * HALF, 0, sz * HALF))

    # The keep: a tall hall with a roof, a door facing the gate and windows.
    kw, kd, kh = 9, 7, 13
    w.box((-kw, 0, -kd - 8), (kw, kh, kd - 8), bricks, hollow=True)
    w.box((-kw, kh + 1, -kd - 8), (kw, kh + 1, kd - 8), roof)
    w.box((-kw + 2, kh + 2, -kd - 6), (kw - 2, kh + 2, kd - 10), roof)
    w.replace("stone_bricks", c.mix({"stone_bricks": 9, "glass": 1}, seed=2),
              c.Box((-kw, 4, -kd - 8), (kw, kh - 2, kd - 8)))
    w.box((0, 1, kd - 8), (0, 2, kd - 8), "air")
    w.set((0, 1, kd - 8), "dark_oak_door[facing=south,half=lower,hinge=left]")
    w.set((0, 2, kd - 8), "dark_oak_door[facing=south,half=upper,hinge=left]")
    w.set((0, 0, kd - 7), "stone_brick_stairs[facing=north]")

    # A gravel path from the gate to the keep's door.
    w.box((-1, -1, kd - 6), (1, -1, HALF + 6), "gravel")
    return w


if __name__ == "__main__":
    world = build()
    out = sys.argv[1] if len(sys.argv) > 1 else None
    summary = world.save(out) if out else world.save()
    print(f"{summary.blocks:,} blocks in {tuple(summary.region.size)} -> {summary.path}")
