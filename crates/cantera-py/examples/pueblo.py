"""A village: rolling grass with gravel streets, a house (`casa.py`) on every
lot, lamp posts and trees. No step loops over blocks: terrain, streets and
trees are single calls, and the houses are one `paste_many`.

    cantera run examples/pueblo.py -o pueblo.litematic
    python examples/pueblo.py pueblo.litematic
"""

import sys

import casa
import cantera as c
import numpy as np


def build(size=160, seed=3):
    w = c.World()
    lot, street = (20, 16), 8
    parcels, streets = c.layout.lots((0, 0), (size - 1, size - 1), lot=lot, street=street)

    # Gentle hills, flattened under every house so each one sits level.
    h = c.noise.heightmap(size, seed=seed, base=40, amplitude=3, scale=80, octaves=3)
    for p in parcels:
        (x0, z0), (x1, z1) = p.min, p.max
        h[x0 : x1 + 1, z0 : z1 + 1] = int(round(h[x0 : x1 + 1, z0 : z1 + 1].mean()))

    # Gravel on the streets, grass everywhere else.
    top = np.full(h.shape, c.block_id("grass_block"), dtype=np.uint32)
    for s in streets:
        (x0, z0), (x1, z1) = s.min, s.max
        top[max(x0, 0) : x1 + 1, max(z0, 0) : z1 + 1] = c.block_id("gravel")
    w.terrain(h, top=top, fill="dirt", deep="stone", depth=3)

    # One house per lot, centred; the template's anchor is the house's centre.
    house = casa.build().copy(((-1, 0, -1), (casa.WIDTH, 9, casa.DEPTH)), anchor=(casa.WIDTH // 2, 0, casa.DEPTH // 2))
    centres = np.array([[p.center[0], h[p.center], p.center[1]] for p in parcels])
    w.paste_many(house, centres, mode="ignore_air")

    # A lamp post (fence + lantern) at the front corner of every lot.
    lamp = c.World()
    lamp.box((0, 0, 0), (0, 2, 0), "oak_fence")
    lamp.set((0, 3, 0), "lantern")
    ground = w.heightmap()
    lamps = np.array([[p.min[0] - 2, ground[p.min[0] - 2, p.max[1] + 2] + 1, p.max[1] + 2] for p in parcels])
    w.paste_many(lamp.copy(((0, 0, 0), (0, 3, 0))), lamps)

    # Trees: Poisson-disk spots, kept to the yards (inside a lot, off the house).
    free = np.zeros(h.shape, dtype=bool)
    for p in parcels:
        free[p.min[0] : p.max[0] + 1, p.min[1] : p.max[1] + 1] = True
        cx, cz = p.center
        free[cx - 7 : cx + 8, cz - 6 : cz + 7] = False
    tree = c.World()
    tree.box((2, 0, 2), (2, 5, 2), "oak_log")
    tree.sphere((2, 6, 2), 2.5, "oak_leaves")
    spots = w.scatter(6, ((0, 0, 0), (size - 1, 255, size - 1)), seed=seed)
    spots = spots[free[spots[:, 0], spots[:, 2]]]
    w.paste_many(tree.copy(((-1, 0, -1), (5, 9, 5)), anchor=(2, 0, 2)), spots, rotate="random", seed=seed)
    return w


if __name__ == "__main__":
    world = build()
    out = sys.argv[1] if len(sys.argv) > 1 else None
    summary = world.save(out) if out else world.save()
    print(f"{summary.blocks:,} blocks in {tuple(summary.region.size)} -> {summary.path}")
