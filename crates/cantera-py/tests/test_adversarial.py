"""Adversarial and fuzz-style tests: random shapes against brute-force
implementations, save/reload round trips, and inputs built to overflow."""

import math
import os
import random

import pytest
from conftest import litematic_cells, schem_cells

import cantera as c

LIMIT = 1 << 29


def cells_of(w, box):
    """Every non-air block of `w` inside `box` as {pos: name}."""
    out = {}
    lo, hi = box.min, box.max
    for x in range(lo.x, hi.x + 1):
        for y in range(lo.y, hi.y + 1):
            for z in range(lo.z, hi.z + 1):
                b = w.get((x, y, z))
                if not b.is_air:
                    out[(x, y, z)] = b.name
    return out


def rand_pos(rng, span):
    return tuple(rng.randint(-span, span) for _ in range(3))


# ---- reference implementations of the shape rules --------------------------


def in_ellipsoid(p, center, radii):
    d = [(p[i] + 0.5 - (center[i] + 0.5)) / radii[i] for i in range(3)]
    return d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= 1.0 + 1e-9


def in_cylinder(p, base, radius, length, axis):
    a = "xyz".index(axis)
    lo, hi = (0, length - 1) if length > 0 else (length + 1, 0)
    rel = [p[i] - base[i] for i in range(3)]
    across = [rel[i] for i in range(3) if i != a]
    return lo <= rel[a] <= hi and across[0] ** 2 + across[1] ** 2 <= radius * radius


def in_polygon(p, pts, y0, y1):
    if not min(y0, y1) <= p[1] <= max(y0, y1):
        return False
    x, z = p[0] + 0.5, p[2] + 0.5
    inside = False
    n = len(pts)
    for i in range(n):
        ax, az = pts[i]
        bx, bz = pts[(i + 1) % n]
        if (az > z) != (bz > z) and x < ax + (z - az) / (bz - az) * (bx - ax):
            inside = not inside
    return inside


def check_against(w, region, pred, name="minecraft:stone"):
    lo, hi = region
    for x in range(lo[0], hi[0] + 1):
        for y in range(lo[1], hi[1] + 1):
            for z in range(lo[2], hi[2] + 1):
                got = w.get((x, y, z)).name
                want = name if pred((x, y, z)) else "minecraft:air"
                assert got == want, f"{(x, y, z)}: {got} != {want}"


# ---- shapes vs brute force, negative coordinates and section borders --------


@pytest.mark.parametrize("seed", range(8))
def test_random_ellipsoids_match_reference(seed):
    rng = random.Random(seed)
    center = rand_pos(rng, 20)
    center = tuple(v + rng.choice([0, 0, 0.25, 0.5]) for v in center)
    radii = tuple(rng.uniform(0.3, 14) for _ in range(3))
    w = c.World()
    w.ellipsoid(center, radii, "stone")
    lo = tuple(int(center[i] - radii[i]) - 2 for i in range(3))
    hi = tuple(int(center[i] + radii[i]) + 2 for i in range(3))
    check_against(w, (lo, hi), lambda p: in_ellipsoid(p, center, radii))


@pytest.mark.parametrize("seed", range(8))
def test_random_cylinders_match_reference_including_negative_length(seed):
    rng = random.Random(100 + seed)
    base = rand_pos(rng, 25)
    radius = rng.choice([0.4, 1, 2.5, rng.uniform(0.5, 12)])
    length = rng.choice([-1, 1, -30, 30, rng.randint(-40, 40) or 7])
    axis = rng.choice("xyz")
    w = c.World()
    w.cylinder(base, radius, length, "stone", axis=axis)
    r = int(radius) + 2
    span = abs(length) + 2
    lo = tuple(base[i] - (span if "xyz"[i] == axis else r) for i in range(3))
    hi = tuple(base[i] + (span if "xyz"[i] == axis else r) for i in range(3))
    check_against(w, (lo, hi), lambda p: in_cylinder(p, base, radius, length, axis))
    # The shape object and the method agree.
    w2 = c.World()
    w2.fill(c.Cylinder(base, radius, length, axis), "stone")
    assert w2.materials() == w.materials()
    assert w2.bounds == w.bounds


def random_polygon(rng, convex):
    if convex:
        n = rng.randint(3, 9)
        cx, cz, r = rng.randint(-20, 20), rng.randint(-20, 20), rng.randint(3, 18)
        angles = sorted(rng.uniform(0, 2 * math.pi) for _ in range(n))
        pts = [(cx + round(r * math.cos(a)), cz + round(r * math.sin(a))) for a in angles]
        if rng.random() < 0.5:
            pts.reverse()
        return pts
    # A comb (concave), random size and offset, either winding.
    ox, oz = rng.randint(-25, 5), rng.randint(-25, 5)
    pts = [(ox, oz), (ox + 24, oz), (ox + 24, oz + 14), (ox + 18, oz + 14), (ox + 18, oz + 5),
           (ox + 12, oz + 5), (ox + 12, oz + 14), (ox + 6, oz + 14), (ox + 6, oz + 5),
           (ox, oz + 5)]
    return pts[::-1] if rng.random() < 0.5 else pts


@pytest.mark.parametrize("seed", range(10))
def test_random_polygons_match_even_odd_reference(seed):
    rng = random.Random(200 + seed)
    pts = random_polygon(rng, convex=seed % 2 == 0)
    y0, y1 = rng.randint(-20, 20), rng.randint(-20, 20)
    w = c.World()
    w.polygon(pts, y0, y1, "stone")
    xs, zs = [p[0] for p in pts], [p[1] for p in pts]
    lo = (min(xs) - 2, min(y0, y1) - 1, min(zs) - 2)
    hi = (max(xs) + 2, max(y0, y1) + 1, max(zs) + 2)
    check_against(w, (lo, hi), lambda p: in_polygon(p, pts, y0, y1))
    shape = c.Polygon(pts, y0, y1)
    w2 = c.World()
    w2.fill(shape, "stone")
    assert w2.materials() == w.materials()


def test_polygon_degenerate_inputs_do_not_panic():
    w = c.World()
    w.polygon([(0, 0), (5, 0), (10, 0)], 0, 0, "stone")  # collinear
    w.polygon([(3, 3), (3, 3), (3, 3)], 0, 0, "stone")  # one point
    w.polygon([(0, 0), (0, 0), (4, 4)], 0, 2, "stone")  # repeated vertex
    assert len(w) == 0 or w.bounds is not None
    with pytest.raises(ValueError, match="at least 3"):
        w.polygon([(0, 0), (5, 5)], 0, 0, "stone")


# ---- boxes: hollow, replace, clear on random boxes --------------------------


@pytest.mark.parametrize("seed", range(10))
def test_random_boxes_hollow_replace_clear(seed):
    rng = random.Random(300 + seed)
    a, b = rand_pos(rng, 40), rand_pos(rng, 40)
    box = c.Box(a, b)
    w = c.World()
    w.fill(box, "dirt")
    # Hollow on top of dirt: only the faces change, the inside stays dirt.
    w.fill(box, "stone", hollow=True)
    lo, hi = box.min, box.max
    inner = lambda p: all(lo[i] < p[i] < hi[i] for i in range(3))
    region = (tuple(v - 1 for v in lo), tuple(v + 1 for v in hi))
    for x in range(lo.x - 1, hi.x + 2):
        for y in range(lo.y - 1, hi.y + 2):
            for z in range(lo.z - 1, hi.z + 2):
                p = (x, y, z)
                got = w.get(p).name
                if not box.contains(p):
                    want = "minecraft:air"
                elif inner(p):
                    want = "minecraft:dirt"
                else:
                    want = "minecraft:stone"
                assert got == want, (p, got, want, box)
    # Replace with a mix inside a random sub-box only touches stone.
    sub = c.Box(rand_pos(rng, 40), rand_pos(rng, 40))
    pat = c.mix({"glass": 1, "dirt": 1, "oak_planks": 2}, seed=seed)
    before = {}
    for x in range(lo.x, hi.x + 1):
        for y in range(lo.y, hi.y + 1):
            for z in range(lo.z, hi.z + 1):
                before[(x, y, z)] = w.get((x, y, z)).name
    w.replace("stone", pat, sub)
    for p, old in before.items():
        new = w.get(p).name
        if old == "minecraft:stone" and sub.contains(p):
            assert new == pat.at(p).name, p
        else:
            assert new == old, p
    # Clear a sub-box.
    w.clear(sub)
    for p in before:
        assert (w.get(p).name == "minecraft:air") == (sub.contains(p) or before[p] == "minecraft:air")


def test_thin_hollow_boxes():
    for a, b in [((0, 0, 0), (0, 0, 0)), ((-2, 5, -2), (3, 5, 3)), ((-1, 0, -1), (-1, 9, 4))]:
        w = c.World()
        w.box(a, b, "stone", hollow=True)
        assert len(w) == c.Box(a, b).volume


def test_replace_everywhere_and_with_air_pattern():
    w = c.World()
    w.box((-20, -20, -20), (20, 20, 20), "stone")
    w.sphere((0, 0, 0), 9, "air")
    n = len(w)
    w.replace("stone", "glass")
    assert len(w) == n
    assert w.count("glass") == n
    w.replace("glass", "air")
    assert len(w) == 0 and w.bounds is None
    w.replace("glass", "stone")  # nothing to do on an empty world


def test_replace_with_mix_equals_per_block_reference():
    w = c.World()
    w.box((-17, -1, -17), (17, 2, 17), c.mix({"stone": 1, "dirt": 1}, seed=5))
    ref = {}
    for x in range(-17, 18):
        for y in range(-1, 3):
            for z in range(-17, 18):
                ref[(x, y, z)] = w.get((x, y, z)).name
    pat = c.mix({"glass": 3, "gold_block": 1}, seed=9)
    shape = c.Sphere((0, 0, 0), 12)
    w.replace("dirt", pat, shape)
    for p, old in ref.items():
        want = old
        if old == "minecraft:dirt" and in_ellipsoid(p, (0, 0, 0), (12, 12, 12)):
            want = pat.at(p).name
        assert w.get(p).name == want, p


# ---- copy-on-write, set_many, clear -----------------------------------------


def test_copy_is_independent_in_both_directions_after_every_kind_of_edit():
    ops = [
        lambda w: w.set((1, 1, 1), "gold_block"),
        lambda w: w.set_many([((i, 0, 0), "gold_block") for i in range(40)]),
        lambda w: w.fill(((0, 0, 0), (40, 3, 40)), "gold_block"),
        lambda w: w.sphere((10, 2, 10), 6, "gold_block"),
        lambda w: w.replace("stone", "gold_block"),
        lambda w: w.clear(((0, 0, 0), (20, 20, 20))),
        lambda w: w.clear(),
        lambda w: w.compact(),
        lambda w: w.line((0, 0, 0), (30, 9, 4), "gold_block"),
        lambda w: w.box((0, 0, 0), (9, 9, 9), "gold_block", hollow=True),
    ]
    for op in ops:
        for edit_copy in (True, False):
            w = c.World()
            w.box((-8, 0, -8), (30, 4, 30), "stone")
            snapshot = {k: v for k, v in w.materials()}
            bounds = w.bounds
            d = w.copy()
            op(d if edit_copy else w)
            untouched = w if edit_copy else d
            assert {k: v for k, v in untouched.materials()} == snapshot
            assert untouched.bounds == bounds
            assert untouched.get((0, 0, 0)).name == "minecraft:stone"


def test_set_many_duplicates_later_wins_across_sections_and_air():
    w = c.World()
    cells = [((-1, 0, 0), "stone"), ((16, 0, 0), "dirt"), ((-1, 0, 0), "glass"),
             ((16, 0, 0), "air"), ((-17, 5, 5), "stone"), ((-17, 5, 5), "stone")]
    w.set_many(cells)
    assert w.get((-1, 0, 0)).name == "minecraft:glass"
    assert w.get((16, 0, 0)).is_air
    assert w.get((-17, 5, 5)).name == "minecraft:stone"
    assert len(w) == 2
    # Many entries for the same cell, in order.
    names = ["stone", "dirt", "glass", "gold_block", "air", "oak_planks"]
    w.set_many([((3, 3, 3), n) for n in names * 50])
    assert w.get((3, 3, 3)).name == "minecraft:oak_planks"
    w.set_many([])
    w.set_many(iter(()))


def test_set_many_random_matches_set():
    rng = random.Random(7)
    names = ["stone", "dirt", "glass", "air", "oak_planks"]
    cells = [(rand_pos(rng, 40), rng.choice(names)) for _ in range(3000)]
    a, b = c.World(), c.World()
    a.set_many(cells)
    for p, n in cells:
        b.set(p, n)
    assert a.materials() == b.materials()
    for p, _ in cells[:500]:
        assert a.get(p) == b.get(p)


# ---- overflow / panic inputs -------------------------------------------------


def test_mix_with_huge_weights_does_not_overflow():
    big = 4294967295
    p = c.mix({"stone": big, "dirt": big, "glass": big}, seed=1)
    names = {p.at((i, 0, 0)).name for i in range(300)}
    assert names == {"minecraft:stone", "minecraft:dirt", "minecraft:glass"}
    w = c.World()
    w.box((0, 0, 0), (15, 15, 15), p)
    assert len(w) == 4096
    only = c.mix({"stone": big}, seed=3)
    assert only.at((1, 2, 3)).name == "minecraft:stone"


def test_ellipsoid_and_sphere_centers_are_range_checked():
    w = c.World()
    for bad in [(2147483650.0, 0, 0), (1e300, 0, 0), (0, -1e12, 0), (LIMIT + 1, 0, 0)]:
        with pytest.raises(ValueError, match="center"):
            w.ellipsoid(bad, (10, 10, 10), "stone")
        with pytest.raises(ValueError, match="center"):
            w.sphere(bad, 10, "stone")
        with pytest.raises(ValueError, match="center"):
            c.Sphere(bad, 10)
        with pytest.raises(ValueError, match="center"):
            c.Ellipsoid(bad, (1, 1, 1))
    assert len(w) == 0
    w.sphere((LIMIT, LIMIT, -LIMIT), 3, "stone")
    assert w.bounds.max.x <= LIMIT + 3


def test_extreme_but_accepted_coordinates_save_and_reload(tmp_path):
    w = c.World()
    for p in [(LIMIT, LIMIT, LIMIT), (-LIMIT, -LIMIT, -LIMIT), (LIMIT, -LIMIT, 0)]:
        w.set(p, "stone")
    assert len(w) == 3
    with pytest.raises(c.CanteraError, match="over the limit"):
        w.save(tmp_path / "far.schem")
    with pytest.raises(c.CanteraError, match="over the limit"):
        w.save(tmp_path / "far.litematic")
    assert not list(tmp_path.iterdir())
    w2 = c.World()
    w2.set((LIMIT, LIMIT, LIMIT), "stone")
    w2.set((LIMIT - 3, LIMIT - 1, LIMIT - 2), "dirt")
    w2.save(tmp_path / "edge.schem")
    cells, size = schem_cells(tmp_path / "edge.schem")
    assert size == (4, 2, 3) and len(cells) == 2


def test_save_regions_that_cannot_be_represented_fail_fast_and_touch_nothing(tmp_path):
    w = c.World()
    w.set((0, 0, 0), "stone")
    for ext in ("schem", "litematic"):
        path = tmp_path / f"keep.{ext}"
        path.write_bytes(b"precious")
        for region in [
            ((0, 0, 0), (65534, 65534, 65534)),  # every axis fits a .schem, the volume does not
            ((-LIMIT, -LIMIT, -LIMIT), (LIMIT, LIMIT, LIMIT)),
            ((0, 0, 0), (2**31 // 4, 4, 2)),
        ]:
            with pytest.raises(c.CanteraError):
                w.save(path, region=region)
            assert path.read_bytes() == b"precious"
    assert sorted(p.name for p in tmp_path.iterdir()) == ["keep.litematic", "keep.schem"]


def test_big_empty_region_with_a_sparse_world_is_cheap(tmp_path):
    w = c.World()
    w.set((0, 0, 0), "stone")
    w.set((900, 0, 0), "dirt")
    s = w.save(tmp_path / "wide.litematic", region=((-200, -3, -40), (1100, 4, 40)))
    assert s.blocks == 2
    cells, size, _ = litematic_cells(tmp_path / "wide.litematic")
    assert size == (1301, 8, 81)
    assert cells == {(200, 3, 40): "minecraft:stone", (1100, 3, 40): "minecraft:dirt"}


def test_line_extremes():
    w = c.World()
    w.line((0, 0, 0), (0, 0, 0), "stone")
    assert len(w) == 1
    w.line((5, 5, 5), (-5, -5, -5), "glass")
    assert w.count("glass") == 11
    with pytest.raises(ValueError, match="limit"):
        w.line((-LIMIT, 0, 0), (LIMIT, 0, 0), "stone")


# ---- save/reload round trips ------------------------------------------------


NAMES = ["stone", "dirt", "glass", "oak_planks", "gold_block", "cobblestone",
         "oak_stairs[facing=east,half=top]", "oak_stairs[facing=west,half=bottom]",
         "oak_door[facing=south,half=lower]", "water[level=0]"]


def random_world(rng, n_shapes):
    w = c.World("1.21.11")
    for _ in range(n_shapes):
        kind = rng.choice(["box", "sphere", "cyl", "set", "line", "hollow"])
        blk = rng.choice(NAMES)
        if kind == "box":
            w.box(rand_pos(rng, 30), rand_pos(rng, 30), blk)
        elif kind == "hollow":
            w.box(rand_pos(rng, 30), rand_pos(rng, 30), blk, hollow=True)
        elif kind == "sphere":
            w.sphere(rand_pos(rng, 30), rng.uniform(1, 9), blk)
        elif kind == "cyl":
            w.cylinder(rand_pos(rng, 30), rng.uniform(1, 6), rng.choice([-1, 1]) * rng.randint(1, 20),
                       blk, axis=rng.choice("xyz"))
        elif kind == "set":
            w.set(rand_pos(rng, 30), blk if rng.random() < 0.8 else "air")
        else:
            w.line(rand_pos(rng, 30), rand_pos(rng, 30), blk)
    return w


@pytest.mark.parametrize("seed", range(6))
@pytest.mark.parametrize("ext", ["litematic", "schem"])
def test_random_worlds_round_trip_through_files(tmp_path, seed, ext):
    rng = random.Random(1000 + seed)
    w = random_world(rng, rng.randint(1, 14))
    if w.bounds is None:
        w.set((0, 0, 0), "stone")
    reader = litematic_cells if ext == "litematic" else schem_cells
    # Whole world.
    path = tmp_path / f"w.{ext}"
    s = w.save(path)
    cells, size, *_ = reader(path)
    lo = w.bounds.min
    expected = {(x - lo.x, y - lo.y, z - lo.z): n
                for (x, y, z), n in cells_of(w, w.bounds).items()}
    assert cells == expected and size == tuple(w.bounds.size)
    assert s.blocks == len(w) == len(cells)
    # A random sub-region (may be partly outside the build).
    a, b = rand_pos(rng, 35), rand_pos(rng, 35)
    box = c.Box(a, b)
    sub = tmp_path / f"sub.{ext}"
    try:
        s2 = w.save(sub, region=box)
    except c.EmptyWorldError:
        assert not cells_of(w, box)
        return
    cells2, size2, *_ = reader(sub)
    expected2 = {(x - box.min.x, y - box.min.y, z - box.min.z): n
                 for (x, y, z), n in cells_of(w, box).items()}
    assert cells2 == expected2 and size2 == tuple(box.size)
    assert s2.blocks == len(expected2)


def test_save_after_edits_with_stale_palette_entries(tmp_path):
    w = c.World()
    w.box((0, 0, 0), (15, 15, 15), "stone")
    for i, n in enumerate(NAMES):
        w.set((i, 0, 0), n)
    w.sphere((8, 8, 8), 20, "air")  # most of it gone, palettes stale
    w.set((1, 1, 1), "stone")
    for ext, reader in [("litematic", litematic_cells), ("schem", schem_cells)]:
        s = w.save(tmp_path / f"s.{ext}")
        cells, *_ = reader(tmp_path / f"s.{ext}")
        lo = w.bounds.min
        assert cells == {(x - lo.x, y - lo.y, z - lo.z): n
                         for (x, y, z), n in cells_of(w, w.bounds).items()}
        assert s.blocks == len(w)
        assert [n for n, _ in s.counts] == [n for n, _ in w.materials()]
    w.compact()
    assert len(w) == len(cells)


def test_files_are_multi_member_gzip_and_reopen_with_stdlib_and_core(tmp_path):
    # Bigger than one 4 MiB gzip block, so the writer emits several members.
    w = c.World()
    w.box((0, 0, 0), (255, 63, 255), c.mix(NAMES[:6], seed=1))
    path = tmp_path / "big.schem"
    w.save(path)
    cells, size = schem_cells(path)
    assert size == (256, 64, 256) and len(cells) == 256 * 64 * 256
    raw = path.read_bytes()
    assert raw.count(b"\x1f\x8b\x08") >= 2  # more than one member


def test_save_failure_after_creating_the_temp_file_leaves_old_file(tmp_path):
    w = c.World()
    w.set((0, 0, 0), "stone")
    target = tmp_path / "dir.litematic"
    target.mkdir()  # the rename onto a directory fails after the file is written
    with pytest.raises(OSError):
        w.save(target)
    assert target.is_dir()
    assert sorted(p.name for p in tmp_path.iterdir()) == ["dir.litematic"]
    # Missing parent: no stray directories or files either.
    with pytest.raises(OSError):
        w.save(tmp_path / "nope" / "deeper" / "x.schem")
    assert sorted(p.name for p in tmp_path.iterdir()) == ["dir.litematic"]


def test_read_only_existing_file_is_kept_when_save_fails(tmp_path):
    w = c.World()
    w.set((0, 0, 0), "stone")
    target = tmp_path / "ro.schem"
    target.write_bytes(b"old")
    os.chmod(target, 0o444)
    try:
        try:
            w.save(target)
        except OSError:
            # Windows refuses to replace a read-only file: nothing may be left.
            assert target.read_bytes() == b"old"
        assert not (tmp_path / "ro.schem.tmp").exists()
    finally:
        os.chmod(target, 0o666)


# ---- ellipsoid fit and boxes --------------------------------------------------


@pytest.mark.parametrize("seed", range(5))
def test_ellipsoid_fit_stays_inside_region_and_touches_it(seed):
    rng = random.Random(400 + seed)
    a, b = rand_pos(rng, 30), rand_pos(rng, 30)
    box = c.Box(a, b)
    shape = c.Ellipsoid.fit(box)
    assert box.intersect(shape.bounds) == shape.bounds
    w = c.World()
    w.fill(shape, "stone")
    assert 0 < len(w) <= box.volume
    got = w.bounds
    # Every face of the region holds a block of the ellipsoid (it is the
    # largest one that fits).
    assert got == box or all(abs(got.size[i] - box.size[i]) <= 1 for i in range(3))


def test_box_edge_cases():
    b = c.Box((3, 3, 3), (3, 3, 3))
    assert b.volume == 1 and b.size.to_tuple() == (1, 1, 1)
    assert c.Box.from_size((-5, -5, -5), (10, 1, 1)).max.to_tuple() == (4, -5, -5)
    with pytest.raises(ValueError):
        c.Box.from_size((0, 0, 0), (0, 1, 1))
    with pytest.raises(ValueError, match="range"):
        c.World().fill((range(0, 0), range(0, 1), range(0, 1)), "stone")
    with pytest.raises(ValueError, match="step"):
        c.World().fill((range(0, 4, 2), range(0, 1), range(0, 1)), "stone")


def test_world_methods_never_panic_on_weird_arguments(tmp_path):
    w = c.World()
    out = str(tmp_path / "x.schem")
    weird = [None, 1.5, float("nan"), float("inf"), -1, 10**30, "x", [], (), (1, 2), (1, 2, 3, 4),
             [[1, 2, 3]], {}, b"stone", object()]
    calls = [
        lambda a: w.get(a), lambda a: w.set(a, "stone"), lambda a: w.set((0, 0, 0), a),
        lambda a: w.fill(a, "stone"), lambda a: w.fill(((0, 0, 0), (1, 1, 1)), a),
        lambda a: w.box(a, a, "stone"), lambda a: w.sphere(a, 3, "stone"),
        lambda a: w.sphere((0, 0, 0), a, "stone"), lambda a: w.ellipsoid(a, a, "stone"),
        lambda a: w.cylinder(a, 2, 3, "stone"), lambda a: w.cylinder((0, 0, 0), a, 3, "stone"),
        lambda a: w.cylinder((0, 0, 0), 2, a, "stone"), lambda a: w.cylinder((0, 0, 0), 2, 3, "stone", axis=a),
        lambda a: w.polygon(a, 0, 1, "stone"), lambda a: w.polygon([(0, 0), (1, 0), (0, 1)], a, 1, "stone"),
        lambda a: w.line(a, (1, 1, 1), "stone"), lambda a: w.replace(a, "stone"),
        lambda a: w.replace("stone", a), lambda a: w.replace("stone", "dirt", a),
        lambda a: w.clear(a), lambda a: w.count(a), lambda a: w.set_many(a),
        lambda a: w.set_many([a]), lambda a: w.set_many([(a, "stone")]),
        lambda a: w.save(a), lambda a: w.save(out, version=a), lambda a: w.save(out, region=a),
        lambda a: c.mix(a), lambda a: c.mix([(a, 1)]), lambda a: c.mix({"stone": a}),
        lambda a: c.Box(a, a), lambda a: c.Box((0, 0, 0), (1, 1, 1)).expand(a),
        lambda a: c.Box((0, 0, 0), (1, 1, 1)).shifted(a), lambda a: c.Box((0, 0, 0), (1, 1, 1)).contains(a),
        lambda a: c.Vec3(*(a,) * 3), lambda a: c.Block(a), lambda a: c.Block("stone", facing=a),
        lambda a: c.find_blocks(a), lambda a: c.block_info(a), lambda a: c.World(a),
        lambda a: c.Sphere(a, 1), lambda a: c.Polygon(a, 0), lambda a: c.Ellipsoid.fit(a),
    ]
    for call in calls:
        for arg in weird:
            try:
                call(arg)
            except (TypeError, ValueError, OverflowError, OSError, c.CanteraError):
                pass
            except Exception as e:  # PanicException derives from BaseException
                raise AssertionError(f"{type(e).__name__}: {e}") from e


# ---- error messages ------------------------------------------------------------


def test_numbers_out_of_range_are_value_errors_that_name_the_argument():
    w = c.World()
    with pytest.raises(ValueError, match=r"World\.cylinder\(length\).*too large"):
        w.cylinder((0, 0, 0), 3, 2**40, "stone")
    with pytest.raises(ValueError, match=r"Cylinder\(length\).*too large"):
        c.Cylinder((0, 0, 0), 3, -(2**62))
    with pytest.raises(ValueError, match=r"mix: a weight must be a whole number"):
        c.mix({"stone": -1})
    with pytest.raises(ValueError, match=r"mix: a weight must be a whole number"):
        c.mix({"stone": 2**40})
    with pytest.raises(TypeError, match=r"mix: a weight must be a whole number"):
        c.mix({"stone": 1.5})
    with pytest.raises(TypeError, match=r"mix\(seed\)"):
        c.mix(["stone"], seed="abc")
    with pytest.raises(TypeError, match=r"mix\(seed\)"):
        c.mix(["stone"], seed=2**70)


def test_seeds_accept_any_64_bit_integer_and_stay_deterministic():
    names = ["stone", "dirt", "glass"]
    for seed in (0, 1, -1, hash("x"), 2**64 - 1, -(2**63)):
        a = [c.mix(names, seed=seed).at((i, 0, 0)).name for i in range(20)]
        b = [c.mix(names, seed=seed).at((i, 0, 0)).name for i in range(20)]
        assert a == b
    # -1 and 2**64 - 1 are the same 64-bit seed.
    assert [c.mix(names, seed=-1).at((i, 0, 0)).name for i in range(30)] == [
        c.mix(names, seed=2**64 - 1).at((i, 0, 0)).name for i in range(30)
    ]
    assert c.mix(names).at((3, 4, 5)) == c.mix(names, seed=0).at((3, 4, 5))


def test_suggestions_are_not_driven_by_the_shared_namespace():
    for bad in ("nope", "zzz", "xyz"):
        with pytest.raises(c.BlockError) as e:
            c.Block(bad)
        assert "did you mean" not in str(e.value), str(e.value)
    with pytest.raises(c.BlockError, match="did you mean minecraft:stone_bricks"):
        c.Block("stone_brick")


def test_save_errors_say_what_to_do(tmp_path):
    w = c.World()
    w.set((0, 0, 0), "stone")
    with pytest.raises(c.CanteraError, match=r"unsupported format: \.png.*\.litematic or \*\.schem"):
        w.save(tmp_path / "x.png")
    with pytest.raises(c.EmptyWorldError, match=r"World\.save\(.*\).*no blocks.*region"):
        w.save(tmp_path / "x.schem", region=((50, 50, 50), (60, 60, 60)))
    assert list(tmp_path.iterdir()) == []


def test_replace_over_a_far_flung_build_does_not_hit_the_section_limit():
    w = c.World()
    for p in [(-LIMIT + 5, 0, 0), (LIMIT - 5, 7, -LIMIT + 5), (3, 3, 3)]:
        w.set(p, "stone")
    w.replace("stone", "glass")
    assert w.count("glass") == 3 and w.count("stone") == 0
    with pytest.raises(ValueError, match="limit"):
        w.replace("air", "glass")  # air really does span everything


def test_one_cell_rewritten_with_many_block_states_stays_correct():
    w = c.World()
    w.set((1, 0, 0), "dirt")
    for i in range(70000):
        w.set((0, 0, 0), c.Block("stone", tag=i))
    assert w.get((1, 0, 0)).name == "minecraft:dirt"
    assert w.get((0, 0, 0)).properties == {"tag": "69999"}
    assert len(w) == 2
