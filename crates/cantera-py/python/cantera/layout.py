"""Where to put things: grids of points, lots between streets.

Lists of points, not blocks: a city of 500 buildings is 500 entries, so plain
Python is fine here. The blocks themselves go through `World.paste_many`,
`World.fill` and friends.
"""

import random
from typing import NamedTuple

__all__ = ["grid", "lots", "Lot"]


def grid(min, max, spacing, jitter=0.0, seed=0):
    """Points `(x, z)` every `spacing` blocks over the rectangle from `min` to `max`
    (corners included when they fall on the grid). `jitter` (0 to 1) moves each
    point randomly by up to that fraction of `spacing`, the same way every run.

    >>> grid((0, 0), (100, 100), 50)
    [(0, 0), (0, 50), (0, 100), (50, 0), ...]
    """
    if spacing <= 0:
        raise ValueError(f"grid(spacing): must be above 0, got {spacing}")
    (x0, z0), (x1, z1) = min, max
    rng = random.Random(seed)
    reach = jitter * spacing
    points = []
    x = x0
    while x <= x1:
        z = z0
        while z <= z1:
            dx = round(rng.uniform(-reach, reach)) if jitter else 0
            dz = round(rng.uniform(-reach, reach)) if jitter else 0
            points.append((x + dx, z + dz))
            z += spacing
        x += spacing
    return points


class Lot(NamedTuple):
    """A rectangle of land: `min` and `max` corners `(x, z)` (both included)."""

    min: tuple
    max: tuple

    @property
    def center(self):
        return ((self.min[0] + self.max[0]) // 2, (self.min[1] + self.max[1]) // 2)

    @property
    def size(self):
        return (self.max[0] - self.min[0] + 1, self.max[1] - self.min[1] + 1)


def lots(min, max, lot=(30, 30), street=6):
    """Cuts the rectangle from `min` to `max` into lots of size `lot` separated by
    streets `street` blocks wide. Returns `(lots, streets)`: two lists of `Lot`
    (the streets are the strips between lots and around the edge).

    >>> parcels, roads = lots((0, 0), (400, 400), lot=(30, 40), street=8)
    """
    (x0, z0), (x1, z1) = min, max
    lx, lz = lot
    if lx < 1 or lz < 1 or street < 0:
        raise ValueError("lots(): lot sizes must be 1 or more and street 0 or more")
    columns, x = [], x0 + street
    while x + lx - 1 <= x1 - street:
        columns.append((x, x + lx - 1))
        x += lx + street
    rows, z = [], z0 + street
    while z + lz - 1 <= z1 - street:
        rows.append((z, z + lz - 1))
        z += lz + street
    parcels = [Lot((a, c), (b, d)) for a, b in columns for c, d in rows]
    streets = []
    if street > 0:
        # One strip before each column and row, and one closing the far edge.
        for a, _ in columns:
            streets.append(Lot((a - street, z0), (a - 1, z1)))
        for c, _ in rows:
            streets.append(Lot((x0, c - street), (x1, c - 1)))
        if columns:
            streets.append(Lot((columns[-1][1] + 1, z0), (x1, z1)))
        if rows:
            streets.append(Lot((x0, rows[-1][1] + 1), (x1, z1)))
    return parcels, streets
