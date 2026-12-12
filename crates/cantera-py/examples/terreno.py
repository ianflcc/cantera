"""A large terrain (2000 x 2000 by default): heightmap noise with grass, dirt
and stone layers, and water up to sea level. Pass an optional side length as
the first argument to build a smaller area.

    cantera run examples/terreno.py -o terreno.litematic
    python examples/terreno.py 256
"""

import sys

import cantera as c
import numpy as np


def build(size=2000, seed=7, sea=40):
    w = c.World()
    h = c.noise.heightmap(size, seed=seed, base=40, amplitude=18, scale=80, octaves=4)
    # Keep the outer rim at or above sea level so water stays contained.
    h[0, :] = np.maximum(h[0, :], sea)
    h[-1, :] = np.maximum(h[-1, :], sea)
    h[:, 0] = np.maximum(h[:, 0], sea)
    h[:, -1] = np.maximum(h[:, -1], sea)

    sand = c.block_id("sand")
    grass = c.block_id("grass_block")
    top = np.where(h <= sea + 1, sand, grass).astype(np.uint32)
    w.terrain(h, top=top, fill="dirt", deep="stone", depth=3)
    w.fill_air(((0, 0, 0), (size - 1, sea, size - 1)), "water")
    return w


if __name__ == "__main__":
    size = int(sys.argv[1]) if len(sys.argv) > 1 and sys.argv[1].isdigit() else 2000
    out = sys.argv[2] if len(sys.argv) > 2 else None
    w = build(size=size)
    if out:
        w.save(out)
    else:
        w.save()
