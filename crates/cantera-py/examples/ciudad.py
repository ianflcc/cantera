"""A city: a grid of blocks, office towers of three heights with glass bands
and a rooftop mast, a park every few lots, avenues with lamp posts. The whole
map is a handful of calls; `size` can be 320 for a quick look or 2000.

    cantera run examples/ciudad.py -o ciudad.litematic
    python examples/ciudad.py ciudad.litematic
"""

import sys

import cantera as c
import numpy as np

SIZE = 320
LOT = (24, 24)
STREET = 10


def tower(floors, width=18, depth=18):
    """A hollow office tower as a Template whose anchor is its centre."""
    w = c.World()
    height = floors * 4
    w.box((0, 0, 0), (width - 1, height, depth - 1), "light_gray_concrete", hollow=True)
    # A band of glass on every floor, one block in from the corners.
    for f in range(floors):
        y = 2 + f * 4
        w.box((1, y, 0), (width - 2, y + 1, 0), "glass")
        w.box((1, y, depth - 1), (width - 2, y + 1, depth - 1), "glass")
        w.box((0, y, 1), (0, y + 1, depth - 2), "glass")
        w.box((width - 1, y, 1), (width - 1, y + 1, depth - 2), "glass")
    # Entrance on the south face, then a flat roof edge and a mast.
    mid = width // 2
    w.box((mid, 1, depth - 1), (mid, 2, depth - 1), "air")
    w.set((mid, 1, depth - 1), "iron_door[facing=south,half=lower]")
    w.set((mid, 2, depth - 1), "iron_door[facing=south,half=upper]")
    w.box((0, height + 1, 0), (width - 1, height + 1, depth - 1), "gray_concrete", hollow=True)
    w.box((mid, height + 1, depth // 2), (mid, height + 6, depth // 2), "iron_bars")
    return w.copy(((0, 0, 0), (width - 1, height + 6, depth - 1)), anchor=(mid, 0, depth // 2))


def build(size=SIZE, seed=7):
    w = c.World()
    parcels, streets = c.layout.lots((0, 0), (size - 1, size - 1), lot=LOT, street=STREET)

    # A flat plain with a little noise, level under every lot.
    h = c.noise.heightmap(size, seed=seed, base=60, amplitude=2, scale=60, octaves=2)
    for p in parcels:
        (x0, z0), (x1, z1) = p.min, p.max
        h[x0 : x1 + 1, z0 : z1 + 1] = 60
    top = np.full(h.shape, c.block_id("grass_block"), dtype=np.uint32)
    for s in streets:
        (x0, z0), (x1, z1) = s.min, s.max
        top[max(x0, 0) : x1 + 1, max(z0, 0) : z1 + 1] = c.block_id("gray_concrete")
    w.terrain(h, top=top, fill="dirt", deep="stone", depth=3)

    # Every 5th lot is a park; the rest get a tower of 4, 7 or 11 floors.
    rng = np.random.default_rng(seed)
    kinds = rng.choice([4, 7, 11], size=len(parcels))
    towers = {f: tower(f) for f in (4, 7, 11)}
    park = [i % 5 == 4 for i in range(len(parcels))]
    for f, template in towers.items():
        picks = [p for p, k, is_park in zip(parcels, kinds, park) if k == f and not is_park]
        if picks:
            at = np.array([[p.center[0], 61, p.center[1]] for p in picks])
            w.paste_many(template, at, mode="ignore_air")

    # Parks: grass is already there; plant trees on the park lots.
    tree = c.World()
    tree.box((1, 0, 1), (1, 4, 1), "oak_log")
    tree.sphere((1, 6, 1), 2.5, "oak_leaves")
    tree_template = tree.copy(((-2, 0, -2), (4, 9, 4)), anchor=(1, 0, 1))
    for p, is_park in zip(parcels, park):
        if is_park:
            spots = w.scatter(7, ((p.min[0], 0, p.min[1]), (p.max[0], 255, p.max[1])), seed=seed)
            w.paste_many(tree_template, spots, rotate="random", seed=seed)

    # Lamp posts along the avenues, one per lot corner.
    ground = w.heightmap()
    lamp = c.World()
    lamp.box((0, 0, 0), (0, 3, 0), "iron_bars")
    lamp.set((0, 4, 0), "lantern")
    lamps = np.array([[p.min[0] - 1, ground[p.min[0] - 1, p.min[1] - 1] + 1, p.min[1] - 1] for p in parcels])
    w.paste_many(lamp.copy(((0, 0, 0), (0, 4, 0))), lamps)
    return w


if __name__ == "__main__":
    world = build(int(sys.argv[2]) if len(sys.argv) > 2 else SIZE)
    out = sys.argv[1] if len(sys.argv) > 1 else None
    summary = world.save(out) if out else world.save()
    print(f"{summary.blocks:,} blocks in {tuple(summary.region.size)} -> {summary.path}")
