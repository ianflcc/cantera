"""A small oak house: log frame, glass windows, a door with both halves, a
bed, a torch and a gabled roof of stairs. The smallest example, and the
house that `pueblo.py` copies onto every lot.

    cantera run examples/casa.py -o casa.litematic
    python examples/casa.py casa.litematic
"""

import sys

import cantera as c

WIDTH, DEPTH = 9, 7  # x 0..8, z 0..6; the door is in the south wall (z = 6)


def build(w=None, at=(0, 0, 0)):
    """Builds the house into `w` (a new World if omitted) with its lowest
    corner at `at`, and returns the world."""
    w = w or c.World()
    x0, y0, z0 = at
    x1, z1 = x0 + WIDTH - 1, z0 + DEPTH - 1

    # Foundation and floor.
    w.box((x0, y0, z0), (x1, y0, z1), c.mix({"cobblestone": 3, "mossy_cobblestone": 1}, seed=3))
    w.box((x0 + 1, y0 + 1, z0 + 1), (x1 - 1, y0 + 1, z1 - 1), "spruce_planks")

    # Walls: planks, with a log post on every corner.
    w.box((x0, y0 + 1, z0), (x1, y0 + 4, z1), "oak_planks", hollow=True)
    for x in (x0, x1):
        for z in (z0, z1):
            w.box((x, y0 + 1, z), (x, y0 + 4, z), "oak_log")

    # Windows: two on each long wall, one on each short wall.
    for x in (x0 + 2, x1 - 2):
        for z in (z0, z1):
            w.box((x, y0 + 3, z), (x, y0 + 3, z), "glass_pane")
    for z in (z0 + 3,):
        for x in (x0, x1):
            w.set((x, y0 + 3, z), "glass_pane")

    # The door: two halves, the lower one standing on the floor.
    dx = x0 + WIDTH // 2
    w.set((dx, y0 + 1, z1), "oak_door[facing=south,half=lower,hinge=left]")
    w.set((dx, y0 + 2, z1), "oak_door[facing=south,half=upper,hinge=left]")
    w.set((dx, y0, z1 + 1), "stone_brick_stairs[facing=north]")
    w.sign((dx + 2, y0 + 2, z1 + 1), ["Casa", "del pueblo"], block="oak_wall_sign[facing=south]")

    # Roof: a stair on each slope per step, the gable ends closed with planks.
    for k in range(4):
        w.box((x0 - 1, y0 + 5 + k, z0 - 1 + k), (x1 + 1, y0 + 5 + k, z0 - 1 + k),
              "oak_stairs[facing=south,half=bottom]")
        w.box((x0 - 1, y0 + 5 + k, z1 + 1 - k), (x1 + 1, y0 + 5 + k, z1 + 1 - k),
              "oak_stairs[facing=north,half=bottom]")
    w.box((x0 - 1, y0 + 9, z0 + 3), (x1 + 1, y0 + 9, z0 + 3), "oak_slab[type=bottom]")
    for k in range(4):
        for x in (x0, x1):
            w.box((x, y0 + 5 + k, z0 + k), (x, y0 + 5 + k, z1 - k), "oak_planks")

    # Inside: a bed in the corner and a torch on the back wall.
    w.set((x0 + 1, y0 + 2, z0 + 1), "red_bed[facing=south,part=foot]")
    w.set((x0 + 1, y0 + 2, z0 + 2), "red_bed[facing=south,part=head]")
    w.set((x0 + 4, y0 + 3, z0 + 1), "wall_torch[facing=south]")
    return w


if __name__ == "__main__":
    world = build()
    out = sys.argv[1] if len(sys.argv) > 1 else None
    summary = world.save(out) if out else world.save()
    print(f"{summary.blocks:,} blocks -> {summary.path}")
