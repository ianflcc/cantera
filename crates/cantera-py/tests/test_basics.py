import random

import pytest

import cantera as c


def world_cells(w, region):
    """Every non-air cell of `w` inside `region`, by brute force `get`."""
    lo, hi = region.min, region.max
    return {
        (x, y, z)
        for x in range(lo.x, hi.x + 1)
        for y in range(lo.y, hi.y + 1)
        for z in range(lo.z, hi.z + 1)
        if not w.get((x, y, z)).is_air
    }


# --- Vec3 / Box ------------------------------------------------------------


def test_vec3_arithmetic_and_tuple_interop():
    v = c.Vec3(1, 2, 3)
    assert v + (1, 1, 1) == c.Vec3(2, 3, 4)
    assert (1, 1, 1) + v == c.Vec3(2, 3, 4)
    assert v - c.Vec3(1, 2, 3) == c.Vec3(0, 0, 0)
    assert (10, 10, 10) - v == c.Vec3(9, 8, 7)
    assert v * 2 == 2 * v == c.Vec3(2, 4, 6)
    assert -v == c.Vec3(-1, -2, -3)
    assert tuple(v) == v.to_tuple() == (1, 2, 3)
    assert (v.x, v.y, v.z) == (1, 2, 3) and v[-1] == 3 and len(v) == 3
    assert hash(v) == hash(c.Vec3(1, 2, 3))
    with pytest.raises(IndexError):
        v[3]
    assert repr(v) == "Vec3(1, 2, 3)"


def test_vec3_rejects_huge_coordinates():
    with pytest.raises(ValueError, match="out of range"):
        c.Vec3(1 << 40, 0, 0)
    with pytest.raises(ValueError, match="out of range"):
        c.Vec3(1 << 29, 0, 0) * 4


def test_box_basics():
    b = c.Box((5, 0, 0), (0, 4, 9))
    assert b.min == c.Vec3(0, 0, 0) and b.max == c.Vec3(5, 4, 9)
    assert b.size == c.Vec3(6, 5, 10) and b.volume == 300
    assert (5, 4, 9) in b and (6, 0, 0) not in b
    assert b.intersect(c.Box((3, 3, 3), (20, 20, 20))) == c.Box((3, 3, 3), (5, 4, 9))
    assert b.intersect(c.Box((50, 0, 0), (60, 1, 1))) is None
    assert b.union(c.Box((-1, -1, -1), (0, 0, 0))) == c.Box((-1, -1, -1), (5, 4, 9))
    assert b.expand(1) == c.Box((-1, -1, -1), (6, 5, 10))
    assert b.shifted((10, 0, -1)).min == c.Vec3(10, 0, -1)
    assert c.Box.from_size((2, 2, 2), (3, 1, 1)) == c.Box((2, 2, 2), (4, 2, 2))
    assert len({b, c.Box((0, 0, 0), (5, 4, 9))}) == 1
    with pytest.raises(ValueError, match="at least 1"):
        c.Box.from_size((0, 0, 0), (0, 1, 1))
    with pytest.raises(ValueError, match="empty"):
        c.Box((0, 0, 0), (3, 3, 3)).expand(-3)


@pytest.mark.parametrize(
    "region",
    [
        c.Box((0, 0, 0), (9, 4, 9)),
        ((0, 0, 0), (9, 4, 9)),
        [[0, 0, 0], [9, 4, 9]],
        (range(0, 10), range(0, 5), range(0, 10)),
        (c.Vec3(9, 4, 9), c.Vec3(0, 0, 0)),
    ],
)
def test_every_region_spelling_fills_the_same_box(region):
    w = c.World()
    w.fill(region, "stone")
    assert len(w) == 500
    assert w.bounds == c.Box((0, 0, 0), (9, 4, 9))


def test_coordinates_accept_whole_floats():
    w = c.World()
    w.set((1.0, 2.0, 3), "stone")
    assert w.get((1, 2, 3)).name == "minecraft:stone"


@pytest.mark.parametrize(
    "bad, exc, text",
    [
        ((0, 0), TypeError, "three integers"),
        ((0, 0, 0, 0), TypeError, "more than 3"),
        ("abc", TypeError, "three integers"),
        (5, TypeError, "three integers"),
        ((0, 0, 1.5), ValueError, "not a whole number"),
        ((0, "a", 0), TypeError, "expected an integer"),
        ((0, 0, 1 << 40), ValueError, "out of range"),
    ],
)
def test_bad_positions_explain_themselves(bad, exc, text):
    with pytest.raises(exc, match=text) as e:
        c.World().set(bad, "stone")
    assert "World.set(pos)" in str(e.value)


def test_bad_regions_explain_themselves():
    w = c.World()
    with pytest.raises(ValueError, match="empty"):
        w.fill((range(5, 5), range(0, 1), range(0, 1)), "stone")
    with pytest.raises(ValueError, match="step 1"):
        w.fill((range(0, 10, 2), range(0, 1), range(0, 1)), "stone")
    with pytest.raises(TypeError, match="Box, Sphere"):
        w.fill("abc", "stone")
    with pytest.raises(TypeError, match="Box, Sphere"):
        w.fill(42, "stone")


# --- Block -----------------------------------------------------------------


def test_block_names_and_state():
    stairs = c.Block("oak_stairs", facing="north", half="bottom")
    assert stairs.name == "minecraft:oak_stairs[facing=north,half=bottom]"
    assert stairs.id == "minecraft:oak_stairs"
    assert stairs.properties == {"facing": "north", "half": "bottom"}
    assert str(stairs) == stairs.name
    assert stairs == c.Block("minecraft:oak_stairs[half=bottom,facing=north]")
    assert hash(stairs) == hash(c.Block("OAK_STAIRS[ half=bottom , facing=north ]"))
    south = stairs.with_state(facing="south")
    assert south.properties == {"facing": "south", "half": "bottom"}
    assert stairs.properties["facing"] == "north"  # blocks are immutable
    assert c.Block("lantern", hanging=True).name == "minecraft:lantern[hanging=true]"
    assert c.Block("redstone_wire", power=3).properties == {"power": "3"}
    assert c.Block("air").is_air and c.Block("cave_air").is_air
    assert not c.Block("stone").is_air
    assert c.Block("stone") != c.Block("dirt")
    assert c.Block("stone") != "stone"
    assert repr(c.Block("stone")) == "Block('minecraft:stone')"


def test_block_errors_suggest_and_name_the_call():
    with pytest.raises(c.BlockError, match=r"did you mean minecraft:stone_bricks\?"):
        c.Block("stone_brick")
    with pytest.raises(c.BlockError, match="facing=up is not valid; facing is one of"):
        c.Block("oak_stairs", facing="up")
    w = c.World()
    with pytest.raises(c.BlockError, match=r"World\.set\(block\): invalid block"):
        w.set((0, 0, 0), "stonee")
    with pytest.raises(c.BlockError, match=r"World\.fill\(pattern\)"):
        w.fill(((0, 0, 0), (1, 1, 1)), "grasss_block")
    with pytest.raises(TypeError, match="block name"):
        w.set((0, 0, 0), 5)
    with pytest.raises(TypeError, match="str, bool or int"):
        c.Block("lantern", hanging=[1])
    # BlockError is a CanteraError is a ValueError, so broad handlers work.
    assert issubclass(c.BlockError, c.CanteraError) and issubclass(c.CanteraError, ValueError)


def test_find_blocks_and_block_info():
    hits = c.find_blocks("oak_stairs")
    assert hits[0] == "minecraft:oak_stairs"
    assert "minecraft:stone_stairs" in c.find_blocks("stair", limit=500)
    assert c.find_blocks("stair", limit=3) == c.find_blocks("stair")[:3]
    assert c.find_blocks("minecraft:oak_stairs")[0] == "minecraft:oak_stairs"
    assert c.find_blocks("zzzzzz") == []
    info = c.block_info("oak_stairs")
    assert info["id"] == "minecraft:oak_stairs"
    assert info["properties"]["half"] == ["bottom", "top"]
    assert c.block_info("minecraft:stone")["properties"] == {}
    with pytest.raises(c.BlockError, match="did you mean"):
        c.block_info("oak_stair")


def test_versions():
    v = c.versions()
    assert v[0] == "1.20" and "1.21.11" in v
    assert c.World().version == v[-1]
    assert c.World("1.20.4").version == "1.20.4"
    with pytest.raises(c.VersionError, match="1.20.4"):
        c.World("1.8")


# --- mix -------------------------------------------------------------------


def test_mix_is_deterministic_and_respects_weights():
    a, b = c.World(), c.World()
    for w in (a, b):
        w.box((0, 0, 0), (59, 0, 59), c.mix({"stone": 3, "dirt": 1}, seed=5))
    assert a.materials() == b.materials()
    counts = dict(a.materials())
    ratio = counts["minecraft:stone"] / counts["minecraft:dirt"]
    assert 2.4 < ratio < 3.8, ratio
    other = c.World()
    other.box((0, 0, 0), (59, 0, 59), c.mix({"stone": 3, "dirt": 1}, seed=6))
    assert other.materials() != a.materials()


def test_mix_spellings():
    names = c.mix(["stone", "dirt"], seed=1)
    pairs = c.mix([("stone", 1), (c.Block("dirt"), 1)], seed=1)
    mapping = c.mix({"stone": 1, c.Block("dirt"): 1}, seed=1)
    for x in range(20):
        p = (x, 0, 0)
        assert names.at(p) == pairs.at(p) == mapping.at(p)
    assert c.mix({"stone": 5, "dirt": 0}).at((3, 3, 3)) == c.Block("stone")


def test_mix_errors():
    with pytest.raises(c.PatternError, match="weight above 0"):
        c.mix({"stone": 0})
    with pytest.raises(c.PatternError):
        c.mix([])
    with pytest.raises(TypeError, match="pass it directly"):
        c.mix("stone")
    with pytest.raises(TypeError, match="weight"):
        c.mix({"stone": "heavy"})
    with pytest.raises(c.BlockError, match=r"mix: invalid block"):
        c.mix({"stoone": 1})


def test_mix_same_result_regardless_of_threads():
    import concurrent.futures as cf

    def build(_):
        w = c.World()
        w.sphere((0, 0, 0), 30, c.mix({"stone": 2, "glass": 1, "dirt": 1}, seed=9))
        return w.materials()

    with cf.ThreadPoolExecutor(4) as pool:
        results = list(pool.map(build, range(4)))
    assert all(r == results[0] for r in results)


# --- shapes ----------------------------------------------------------------


def test_set_get_across_zero_and_negative():
    w = c.World()
    for p in [(-1, 0, 0), (0, 0, 0), (-17, -33, -1), (15, 15, 15), (16, 16, 16)]:
        w.set(p, "stone")
        assert w.get(p).name == "minecraft:stone"
    assert w.get((1, 0, 0)).is_air
    assert w.get((-1000, 5, 9)).is_air
    assert len(w) == 5


def test_set_many_matches_set_and_later_wins():
    rng = random.Random(1)
    cells = [
        (
            (rng.randint(-40, 40), rng.randint(-5, 5), rng.randint(-40, 40)),
            rng.choice(["stone", "dirt", "glass", "air"]),
        )
        for _ in range(20000)
    ]
    a, b = c.World(), c.World()
    a.set_many(cells)
    for p, blk in cells:
        b.set(p, blk)
    assert a.materials() == b.materials()
    for p, _ in cells[:500]:
        assert a.get(p) == b.get(p)
    a.set_many(iter([((0, 0, 0), "stone"), ((0, 0, 0), "dirt")]))
    assert a.get((0, 0, 0)).name == "minecraft:dirt"
    with pytest.raises(TypeError, match=r"cells\[1\]"):
        a.set_many([((0, 0, 0), "stone"), (1, 2, 3)])
    with pytest.raises(TypeError, match=r"cells\[0\]"):
        a.set_many([((0, 0), "stone")])


def test_fill_box_hollow_and_solid():
    w = c.World()
    w.box((0, 0, 0), (9, 9, 9), "stone")
    assert len(w) == 1000
    w.box((0, 0, 0), (9, 9, 9), "glass", hollow=True)
    counts = dict(w.materials())
    assert counts["minecraft:glass"] == 1000 - 8**3
    assert counts["minecraft:stone"] == 8**3
    w2 = c.World()
    w2.fill(c.Box((0, 0, 0), (4, 4, 4)), "dirt", hollow=True)
    assert len(w2) == 125 - 27
    assert w2.get((2, 2, 2)).is_air  # hollow keeps what was inside (nothing)
    with pytest.raises(ValueError, match="hollow=True works on boxes"):
        w2.fill(c.Sphere((0, 0, 0), 3), "stone", hollow=True)


def test_sphere_matches_brute_force_including_negatives():
    rng = random.Random(3)
    for _ in range(6):
        centre = (rng.randint(-40, 40), rng.randint(-40, 40), rng.randint(-40, 40))
        r = rng.choice([1, 2.5, 5, 9.3, 17])
        w = c.World()
        w.sphere(centre, r, "stone")
        got = world_cells(w, c.Box(centre, centre).expand(int(r) + 2))
        want = {
            (x, y, z)
            for x in range(centre[0] - 20, centre[0] + 21)
            for y in range(centre[1] - 20, centre[1] + 21)
            for z in range(centre[2] - 20, centre[2] + 21)
            if (x - centre[0]) ** 2 + (y - centre[1]) ** 2 + (z - centre[2]) ** 2 <= r * r
        }
        assert got == want, (centre, r)
        assert w.get(centre).name == "minecraft:stone"


def test_sphere_shape_object_equals_method():
    a, b = c.World(), c.World()
    a.sphere((3, 4, 5), 11, "stone")
    b.fill(c.Sphere((3, 4, 5), 11), "stone")
    assert a.materials() == b.materials() and a.bounds == b.bounds
    assert c.Sphere((3, 4, 5), 11).bounds == a.bounds


def test_ellipsoid_and_fit():
    w = c.World()
    w.ellipsoid((0, 0, 0), (10, 4, 6), "stone")
    assert w.bounds == c.Box((-10, -4, -6), (10, 4, 6))
    w2 = c.World()
    box = c.Box((0, 0, 0), (19, 9, 19))
    w2.fill(c.Ellipsoid.fit(box), "stone")
    assert w2.bounds == box  # the biggest ellipsoid in a box touches all six faces
    assert len(w2) < box.volume
    for corner in [(0, 0, 0), (19, 9, 19)]:
        assert w2.get(corner).is_air
    # Symmetric: the shape is centered in the box.
    assert w2.get((9, 5, 9)) == w2.get((10, 4, 10)) == c.Block("stone")


@pytest.mark.parametrize("axis", ["x", "y", "z"])
def test_cylinder_axes_match_brute_force(axis):
    base, r, length = (2, -3, 4), 4.5, 11
    w = c.World()
    w.cylinder(base, r, length, "stone", axis=axis)
    i = "xyz".index(axis)
    other = [j for j in range(3) if j != i]
    want = set()
    for k in range(length):
        for u in range(-6, 7):
            for v in range(-6, 7):
                if u * u + v * v <= r * r:
                    p = list(base)
                    p[i] += k
                    p[other[0]] += u
                    p[other[1]] += v
                    want.add(tuple(p))
    got = world_cells(w, c.Box(base, base).expand(20))
    assert got == want
    neg = c.World()
    neg.cylinder(base, r, -length, "stone", axis=axis)
    assert len(neg) == len(want)


def test_cylinder_errors():
    w = c.World()
    with pytest.raises(ValueError, match="axis must be"):
        w.cylinder((0, 0, 0), 3, 5, "stone", axis="w")
    with pytest.raises(ValueError, match="length"):
        w.cylinder((0, 0, 0), 3, 0, "stone")
    with pytest.raises(ValueError, match="radius"):
        w.cylinder((0, 0, 0), 0, 5, "stone")
    with pytest.raises(ValueError, match="radius"):
        c.Cylinder((0, 0, 0), float("nan"), 5)


def test_polygon_square_equals_box_and_triangle_and_concave():
    w = c.World()
    w.polygon([(0, 0), (4, 0), (4, 4), (0, 4)], 2, 3, "stone")
    assert w.bounds == c.Box((0, 2, 0), (3, 3, 3)) and len(w) == 32
    tri = c.World()
    tri.fill(c.Polygon([(0, 0), (10, 0), (0, 10)], 0), "stone")
    assert 40 <= len(tri) <= 60
    l_shape = c.World()
    l_shape.polygon([(0, 0), (6, 0), (6, 2), (2, 2), (2, 6), (0, 6)], 0, 0, "stone")
    assert l_shape.get((1, 0, 5)).name == "minecraft:stone"
    assert l_shape.get((4, 0, 4)).is_air
    with pytest.raises(ValueError, match="at least 3"):
        c.Polygon([(0, 0), (1, 1)], 0)
    with pytest.raises(TypeError, match=r"points\[1\]"):
        c.Polygon([(0, 0), (1, 1, 1), (2, 2)], 0)


def test_line_endpoints_diagonal_and_negative():
    w = c.World()
    w.line((-5, 0, -5), (5, 10, 5), "stone")
    assert w.get((-5, 0, -5)).name == w.get((5, 10, 5)).name == "minecraft:stone"
    assert len(w) == 11  # the major axis advances every block
    w2 = c.World()
    w2.line((3, 3, 3), (3, 3, 3), "stone")
    assert len(w2) == 1
    with pytest.raises(ValueError, match="limit"):
        w2.line((0, 0, 0), (100_000_000, 0, 0), "stone")


def test_replace_and_clear():
    w = c.World()
    w.box((0, 0, 0), (19, 4, 19), "stone")
    w.replace("stone", "dirt", ((0, 0, 0), (9, 4, 19)))
    assert w.count("dirt") == 10 * 5 * 20
    assert w.count("stone") == 10 * 5 * 20
    w.replace("stone", c.mix({"cobblestone": 1, "andesite": 1}, seed=2))
    assert w.count("stone") == 0
    assert w.count("cobblestone") + w.count("andesite") == 1000
    w.clear(c.Box((0, 0, 0), (19, 1, 19)))
    assert len(w) == 20 * 3 * 20
    assert w.bounds.min.y == 2
    w.clear()
    assert len(w) == 0 and w.bounds is None
    c.World().replace("stone", "dirt")  # replacing in an empty world is fine


def test_overwriting_order_and_air_carving():
    w = c.World()
    w.box((0, 0, 0), (9, 9, 9), "stone")
    w.sphere((5, 5, 5), 3, "air")
    assert w.get((5, 5, 5)).is_air
    assert w.get((0, 0, 0)).name == "minecraft:stone"
    assert len(w) < 1000


def test_copy_is_independent():
    a = c.World("1.20.4")
    a.box((0, 0, 0), (99, 9, 99), "stone")
    b = a.copy()
    assert b.version == "1.20.4"
    b.sphere((50, 5, 50), 10, "air")
    b.set((0, 0, 0), "dirt")
    assert len(a) == 100 * 10 * 100 and a.get((0, 0, 0)).name == "minecraft:stone"
    assert len(b) < len(a)


def test_stats_materials_count_and_repr():
    w = c.World()
    assert w.bounds is None and len(w) == 0 and w.materials() == []
    assert "empty" in repr(w)
    w.box((0, 0, 0), (31, 0, 31), "grass_block")
    w.box((0, 1, 0), (31, 1, 31), c.mix({"oak_planks": 1, "spruce_planks": 1}, seed=1))
    s = w.stats()
    assert s.blocks == 2048 and s.kinds == 3 and s.sections == 4
    assert s.bounds == c.Box((0, 0, 0), (31, 1, 31))
    assert s.memory_bytes > 0
    assert w.count() == 2048 and w.count("grass_block") == 1024
    assert w.count(c.Block("diamond_block")) == 0
    mats = w.materials()
    assert mats[0] == ("minecraft:grass_block", 1024)
    assert sum(n for _, n in mats) == 2048
    assert "blocks=2048" in repr(w)
    assert "kinds=3" in repr(s)


def test_huge_shapes_fail_instead_of_hanging():
    w = c.World()
    with pytest.raises(ValueError, match="limit"):
        w.sphere((0, 0, 0), 1e9, "stone")
    with pytest.raises(ValueError, match="limit"):
        w.box((0, 0, 0), (1 << 28, 1 << 28, 1 << 28), "stone")
    assert len(w) == 0


# --- performance -----------------------------------------------------------


def test_fill_100_million_blocks_is_fast_and_small():
    import time

    w = c.World()
    t = time.perf_counter()
    w.box((0, 0, 0), (999, 99, 999), "stone")  # 100 million blocks
    elapsed = time.perf_counter() - t
    assert len(w) == 100_000_000
    assert elapsed < 1.5, elapsed  # target is < 1 s in release; debug builds are slower
    assert w.stats().memory_bytes < 64 * 1024 * 1024
    far = c.World()
    far.set((0, 0, 0), "stone")
    far.set((1_000_000, 300, 1_000_000), "stone")
    assert far.stats().sections == 2
