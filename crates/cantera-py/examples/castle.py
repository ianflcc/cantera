"""A simple castle: curtain walls with battlements, a gate, four round towers
with domes and a stepped keep. Every step is one call; no loop touches a
single block except the battlement notches, which go through `set_many`.

    cantera run examples/castle.py -o castle.litematic
    python examples/castle.py castle.litematic
"""

import sys

import cantera as c

w = c.World()

bricks = c.mix({"stone_bricks": 6, "mossy_stone_bricks": 2, "cracked_stone_bricks": 2}, seed=11)
roof = c.mix({"dark_oak_planks": 3, "spruce_planks": 1}, seed=5)
half = 30  # the walls run from -half to +half on x and z

# Ground: grass over a dirt layer.
w.box((-half - 6, -3, -half - 6), (half + 6, -2, half + 6), "dirt")
w.box((-half - 6, -1, -half - 6), (half + 6, -1, half + 6), "grass_block")

# Curtain walls: a hollow box 12 high, open on top.
w.box((-half, 0, -half), (half, 11, half), bricks, hollow=True)
# Battlements: notch every other block along the top edge of every wall.
notches = [(x, 11, z) for x in range(-half, half + 1, 2) for z in (-half, half)]
notches += [(x, 11, z) for z in range(-half, half + 1, 2) for x in (-half, half)]
w.set_many((p, "air") for p in notches)

# Gate: a 5-wide, 5-high opening in the south wall with a round arch on top.
w.box((-2, 0, half), (2, 4, half), "air")
w.cylinder((0, 5, half), 2.5, 1, "air", axis="z")

# Four round towers, each with a hollow inside, a floor and a dome.
for sx in (-1, 1):
    for sz in (-1, 1):
        cx, cz = sx * half, sz * half
        w.fill(c.Ellipsoid((cx, 22, cz), (6.5, 7, 6.5)), roof)  # dome, lower half overlaps the tower
        w.cylinder((cx, 0, cz), 6.5, 22, bricks)
        w.cylinder((cx, 1, cz), 5.5, 20, "air")
        w.ellipsoid((cx, 22, cz), (5.5, 6, 5.5), "air")
        w.cylinder((cx, 10, cz), 5.5, 1, "oak_planks")
        w.set((cx, 30, cz), "lightning_rod")

# The keep: two stacked hollow boxes, a gabled roof and windows.
w.box((-10, 0, -10), (10, 18, 10), bricks, hollow=True)
w.box((-6, 19, -6), (6, 26, 6), bricks, hollow=True)
w.polygon([(-7, -7), (8, -7), (8, 8), (-7, 8)], 27, 27, roof)
w.polygon([(-5, -7), (6, -7), (6, 8), (-5, 8)], 28, 28, roof)
w.polygon([(-3, -7), (4, -7), (4, 8), (-3, 8)], 29, 29, roof)
w.replace("stone_bricks", c.mix({"stone_bricks": 9, "glass": 1}, seed=2), c.Box((-10, 4, -10), (10, 16, 10)))

# A gravel path from the gate to the keep.
w.box((-1, -1, 11), (1, -1, half), "gravel")

out = sys.argv[1] if len(sys.argv) > 1 else None
summary = w.save(out) if out else w.save()
print(f"{summary.blocks:,} blocks in {tuple(summary.region.size)} -> {summary.path}")
for name, n in w.materials()[:5]:
    print(f"  {n:>7,}  {name}")
