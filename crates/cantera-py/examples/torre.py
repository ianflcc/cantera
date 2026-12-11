"""A round watchtower: stone walls with arrow slits, floors, a ladder inside,
a battlemented top and a cone roof. Every step is one call except the
notches, which go through one `set_many`.

    cantera run examples/torre.py -o torre.litematic
    python examples/torre.py torre.litematic
"""

import sys

import cantera as c

RADIUS = 5
FLOORS = 4  # rooms stacked above the ground floor
FLOOR_HEIGHT = 5


def build(w=None, at=(0, 0, 0)):
    """Builds the tower into `w` (a new World if omitted), centred on `at`
    at ground level, and returns the world."""
    w = w or c.World()
    cx, y0, cz = at
    stone = c.mix({"stone_bricks": 6, "mossy_stone_bricks": 2, "cracked_stone_bricks": 2}, seed=21)
    top = y0 + (FLOORS + 1) * FLOOR_HEIGHT

    # Shell and hollow inside.
    w.cylinder((cx, y0, cz), RADIUS + 0.5, top - y0, stone)
    w.cylinder((cx, y0 + 1, cz), RADIUS - 0.5, top - y0 - 1, "air")

    # Wooden floors, one every FLOOR_HEIGHT blocks, with a hole for the ladder.
    for f in range(1, FLOORS + 1):
        y = y0 + f * FLOOR_HEIGHT
        w.cylinder((cx, y, cz), RADIUS - 0.5, 1, "oak_planks")
        w.set((cx - RADIUS + 1, y, cz), "air")

    # A ladder from the ground to the roof level, against the west wall.
    for y in range(y0 + 1, top):
        w.set((cx - RADIUS + 1, y, cz), "ladder[facing=east]")

    # Entrance: a 1x2 opening on the south side, with steps up to it.
    w.box((cx, y0 + 1, cz + RADIUS - 1), (cx, y0 + 2, cz + RADIUS + 1), "air")
    w.set((cx, y0, cz + RADIUS + 1), "stone_brick_stairs[facing=north]")

    # Arrow slits on every floor, east and north (the west wall holds the ladder).
    for f in range(FLOORS + 1):
        y = y0 + f * FLOOR_HEIGHT + 3
        for dx, dz in ((RADIUS, 0), (0, -RADIUS)):
            w.set((cx + dx, y, cz + dz), "air")

    # Battlements: a notch every other block around the rim.
    rim = RADIUS + 0.5
    notches = [
        (x, top - 1, z)
        for x in range(cx - RADIUS - 1, cx + RADIUS + 2)
        for z in range(cz - RADIUS - 1, cz + RADIUS + 2)
        if RADIUS - 0.5 <= ((x - cx) ** 2 + (z - cz) ** 2) ** 0.5 <= rim and (x + z) % 2 == 0
    ]
    w.set_many((p, "air") for p in notches)

    # A cone roof: rings that shrink as they climb, standing on the rim.
    for k in range(RADIUS):
        w.cylinder((cx, top + k, cz), RADIUS + 1 - k, 1, "dark_oak_planks")
    w.set((cx, top + RADIUS, cz), "lightning_rod")

    # A torch inside, on the ground floor, on a post.
    w.set((cx + 2, y0 + 1, cz - 2), "oak_fence")
    w.set((cx + 2, y0 + 2, cz - 2), "torch")
    return w


if __name__ == "__main__":
    world = build()
    out = sys.argv[1] if len(sys.argv) > 1 else None
    summary = world.save(out) if out else world.save()
    print(f"{summary.blocks:,} blocks -> {summary.path}")
