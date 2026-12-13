"""Phase 5: noise, terrain from heightmaps, numpy arrays, queries, brushes,
scattering, roads and layout."""

import sys
import time

import pytest

import cantera as c

np = pytest.importorskip("numpy")


def ground(n=40, h=10, **kw):
    w = c.World()
    w.terrain(np.full((n, n), h), **kw)
    return w


# --- noise ------------------------------------------------------------------


@pytest.mark.parametrize("fn", [c.noise.perlin, c.noise.simplex, c.noise.worley, c.noise.fbm])
def test_noise_is_deterministic_float32_and_seeded(fn):
    a = fn((60, 40), seed=5)
    assert a.shape == (60, 40) and a.dtype == np.float32
    assert np.array_equal(a, fn((60, 40), seed=5))
    assert not np.array_equal(a, fn((60, 40), seed=6))
    assert np.array_equal(fn(30, seed=-1), fn(30, seed=-1))  # negative seeds work
    assert fn(30).shape == (30, 30)


def test_noise_tiles_seamlessly_across_origins():
    whole = c.noise.fbm((100, 50), seed=3, scale=40)
    left = c.noise.fbm((60, 50), seed=3, scale=40, origin=(0, 0))
    right = c.noise.fbm((40, 50), seed=3, scale=40, origin=(60, 0))
    assert np.array_equal(whole, np.concatenate([left, right]))


def test_noise_ranges():
    assert -1.05 <= c.noise.perlin(200, scale=20).min() and c.noise.perlin(200, scale=20).max() <= 1.05
    w = c.noise.worley(200, scale=20)
    assert 0 <= w.min() and w.max() <= 1


def test_noise_errors_name_the_argument():
    with pytest.raises(ValueError, match=r"noise\(scale\)"):
        c.noise.perlin(10, scale=0)
    with pytest.raises(ValueError, match=r"noise\(octaves\)"):
        c.noise.perlin(10, octaves=0)


def test_heightmap_and_rivers():
    h = c.noise.heightmap(200, seed=2, base=70, amplitude=20)
    assert h.dtype == np.int32 and 40 <= h.min() and h.max() <= 100
    r = c.noise.rivers(200, seed=2)
    assert r.dtype == bool and 0 < r.mean() < 0.5


# --- terrain ----------------------------------------------------------------


def test_terrain_layers():
    w = ground(20, 12, depth=2)
    assert w.get((3, 12, 3)).name == "minecraft:grass_block"
    assert w.get((3, 11, 3)).name == "minecraft:dirt"
    assert w.get((3, 10, 3)).name == "minecraft:dirt"
    assert w.get((3, 9, 3)).name == "minecraft:stone"
    assert w.get((3, 0, 3)).name == "minecraft:stone"
    assert w.get((3, 13, 3)).name == "minecraft:air"


def test_terrain_follows_the_heights_and_the_origin():
    h = np.array([[5, 6], [7, 8]])
    w = c.World()
    w.terrain(h, origin=(100, -50), top="sand", fill="sand", deep="sandstone", depth=1)
    for (i, j), want in np.ndenumerate(h):
        assert w.highest(100 + i, -50 + j) == want


def test_terrain_rounds_floats_and_rejects_nan():
    w = c.World()
    w.terrain(np.array([[4.4, 4.6]]))
    assert w.highest(0, 0) == 4 and w.highest(0, 1) == 5
    with pytest.raises(ValueError, match="NaN"):
        w.terrain(np.array([[np.nan]]))


def test_terrain_with_a_biome_map():
    ids = {k: c.block_id(k) for k in ["sand", "grass_block"]}
    biome = np.where(np.arange(16)[:, None] < 8, ids["sand"], ids["grass_block"]) * np.ones((16, 16), dtype=np.uint32)
    w = c.World()
    w.terrain(np.full((16, 16), 10), top=biome)
    assert w.get((2, 10, 5)).name == "minecraft:sand"
    assert w.get((12, 10, 5)).name == "minecraft:grass_block"
    with pytest.raises(ValueError, match=r"terrain\(top\)"):
        w.terrain(np.full((16, 16), 10), top=np.ones((3, 3), dtype=np.uint32))
    with pytest.raises(ValueError, match="not a block id"):
        w.terrain(np.full((2, 2), 10), top=np.full((2, 2), 4_000_000, dtype=np.uint32))


def test_terrain_accepts_mixes_and_leaves_the_sky_alone():
    w = c.World()
    w.set((2, 40, 2), "glass")
    w.terrain(np.full((8, 8), 10), top=c.mix({"grass_block": 3, "moss_block": 1}, seed=1))
    assert w.get((2, 40, 2)).name == "minecraft:glass"
    kinds = {w.get((x, 10, z)).name for x in range(8) for z in range(8)}
    assert kinds == {"minecraft:grass_block", "minecraft:moss_block"}


def test_terrain_errors():
    w = c.World()
    with pytest.raises(ValueError, match=r"terrain\(depth\)"):
        w.terrain(np.full((2, 2), 3), depth=-1)
    with pytest.raises(ValueError, match="2D"):
        w.terrain(np.zeros(5))
    with pytest.raises(ValueError, match="limit"):
        w.terrain(np.full((2, 2), 2_000_000_000))
    w.terrain(np.zeros((0, 4)))  # nothing to do
    assert len(w) == 0


def test_terrain_without_numpy_says_how_to_fix_it(monkeypatch):
    monkeypatch.setitem(sys.modules, "numpy", None)
    with pytest.raises(ImportError, match="pip install numpy"):
        c.World().terrain([[1, 2]])


# --- arrays -----------------------------------------------------------------


def test_to_array_and_from_array_round_trip():
    w = c.World()
    w.box((-5, 3, -9), (30, 20, 11), "stone")
    w.set((7, 8, 1), "oak_planks")
    region = ((-3, 2, -7), (27, 18, 9))
    a = w.to_array(region)
    assert a.dtype == np.uint32 and a.shape == (31, 17, 17)
    assert a[7 + 3, 8 - 2, 1 + 7] == c.block_id("oak_planks")
    assert a[0, 0, 0] == 0  # air below the box
    assert a[0, 1, 0] == c.block_id("stone")
    copy = c.World()
    copy.from_array(a, origin=(-3, 2, -7))
    assert np.array_equal(copy.to_array(region), a)
    assert copy.count() == w.count(region=region)


def test_arrays_are_edited_with_numpy_and_written_back():
    w = c.World()
    w.box((0, 0, 0), (9, 9, 9), "stone")
    a = w.to_array(((0, 0, 0), (9, 9, 9)))
    a[a == c.block_id("stone")] = c.block_id("gold_block")
    a[:, 5:, :] = 0
    w.from_array(a)
    assert w.count("gold_block") == 10 * 5 * 10
    assert w.count("stone") == 0
    assert w.get((0, 7, 0)).name == "minecraft:air"


def test_from_array_can_skip_air():
    w = c.World()
    w.set((0, 0, 0), "stone")
    a = np.array([[[0, c.block_id("dirt")]]], dtype=np.uint32)
    w.from_array(a, skip_air=True)
    assert w.get((0, 0, 0)).name == "minecraft:stone"
    assert w.get((0, 0, 1)).name == "minecraft:dirt"
    w.from_array(a)
    assert w.get((0, 0, 0)).name == "minecraft:air"


def test_array_errors():
    w = c.World()
    with pytest.raises(ValueError, match="3D"):
        w.from_array(np.zeros((3, 3), dtype=np.uint32))
    with pytest.raises(ValueError, match="not a block id"):
        w.from_array(np.full((1, 1, 1), 99_999_999, dtype=np.uint32))
    with pytest.raises(ValueError, match="more than one array"):
        w.to_array(((0, 0, 0), (100_000, 100_000, 100_000)))


def test_block_ids_round_trip_and_air_is_zero():
    assert c.block_id("air") == 0
    i = c.block_id("minecraft:oak_stairs[facing=east]")
    assert c.block_name(i).name == "minecraft:oak_stairs[facing=east]"
    assert c.block_id(c.block_name(i)) == i
    with pytest.raises(c.BlockError):
        c.block_id("not_a_block")
    with pytest.raises(ValueError, match="not a block id"):
        c.block_name(4_000_000_000)


# --- queries ----------------------------------------------------------------


def test_surface_highest_and_heightmap():
    w = ground(10, 10)
    w.set((3, 11, 3), "oak_log")
    w.set((3, 12, 3), "oak_leaves")
    assert w.highest(3, 3) == 12
    assert w.surface(3, 3) == (3, 13, 3)
    assert w.surface((3, 3)) == (3, 13, 3)
    assert w.highest(3, 3, ignore=["oak_leaves", "oak_log"]) == 10
    assert w.surface(3, 3, ignore=["oak_leaves", "oak_log"]) == (3, 11, 3)
    assert w.highest(500, 500) is None and w.surface(500, 500) is None
    hm = w.heightmap()
    assert hm.shape == (10, 10) and hm[3, 3] == 12 and hm[0, 0] == 10
    assert w.heightmap(ignore=["oak_leaves", "oak_log"])[3, 3] == 10
    part = w.heightmap(((2, 0, 2), (4, 30, 4)))
    assert part.shape == (3, 3) and part[1, 1] == 12
    out = w.heightmap(((50, 0, 50), (52, 30, 52)), missing=-1)
    assert (out == -1).all()


def test_where_count_and_exposed():
    w = c.World()
    for p in [(1, 1, 1), (20, 5, -3), (40, 40, 40)]:
        w.set(p, "gold_block")
    w.set((2, 1, 1), "stone")
    hits = w.where("gold_block")
    assert hits.shape == (3, 3) and hits[0].tolist() == [1, 1, 1]
    assert w.where("diamond_block").shape == (0, 3)
    area = ((0, 0, -5), (25, 10, 5))
    assert w.where("gold_block", area).shape == (2, 3)
    assert w.count("gold_block", region=area) == 2
    assert w.count(region=area) == 3
    assert c.World().where("stone").shape == (0, 3)
    cube = c.World()
    cube.box((0, 0, 0), (4, 4, 4), "stone")
    assert cube.exposed().shape == (125 - 27, 3)


# --- brushes ----------------------------------------------------------------


def hills(n=60, seed=1):
    w = c.World()
    w.terrain(c.noise.heightmap(n, seed=seed, base=30, amplitude=12, scale=30, octaves=4))
    return w


def roughness(w):
    h = w.heightmap().astype(int)
    return np.abs(np.diff(h, axis=0)).sum() + np.abs(np.diff(h, axis=1)).sum()


def test_smooth_reduces_roughness_and_keeps_grass_on_top():
    w = hills()
    before = roughness(w)
    w.smooth(iterations=3)
    assert roughness(w) < before
    hm = w.heightmap()
    for x, z in [(5, 5), (30, 30), (50, 20)]:
        assert w.get((x, int(hm[x, z]), z)).name == "minecraft:grass_block"
        assert w.get((x, int(hm[x, z]) + 1, z)).name == "minecraft:air"


def test_erode_lowers_peaks():
    w = c.World()
    h = np.full((31, 31), 10)
    h[15, 15] = 30
    w.terrain(h)
    w.erode(iterations=15, talus=1)
    hm = w.heightmap()
    assert hm[15, 15] < 30 and hm[15, 16] > 10


def test_overlay_puts_a_block_on_top():
    w = ground(12, 8, top="stone", fill="stone")
    w.overlay("snow_block", depth=2)
    assert w.get((3, 8, 3)).name == "minecraft:snow_block"
    assert w.get((3, 7, 3)).name == "minecraft:snow_block"
    assert w.get((3, 6, 3)).name == "minecraft:stone"
    with pytest.raises(ValueError, match="depth"):
        w.overlay("stone", depth=0)


def test_scatter_is_seeded_spaced_and_on_the_ground():
    w = ground(80, 12)
    a = w.scatter(4, seed=3)
    assert np.array_equal(a, w.scatter(4, seed=3))
    assert not np.array_equal(a, w.scatter(4, seed=4))
    assert len(a) > 100 and (a[:, 1] == 13).all()
    d = np.hypot(*(a[:, None, [0, 2]] - a[None, :, [0, 2]]).transpose(2, 0, 1))
    np.fill_diagonal(d, 99)
    assert d.min() >= 4 - 1e-6
    with pytest.raises(ValueError, match="spacing"):
        w.scatter(0.5)


def test_road_follows_the_ground_or_stays_flat():
    h = np.fromfunction(lambda i, j: 10 + i // 10, (40, 40), dtype=int)
    w = c.World()
    w.terrain(h)
    w.road([(2, 20), (37, 20)], width=3, block="stone_bricks")
    assert w.get((5, 10, 20)).name == "minecraft:stone_bricks"
    assert w.get((35, 13, 21)).name == "minecraft:stone_bricks"
    assert w.get((5, 10, 23)).name == "minecraft:grass_block"
    w.road(np.array([[2, 5], [37, 5]]), width=1, y=30, block="oak_planks")
    assert w.get((20, 30, 5)).name == "minecraft:oak_planks"
    with pytest.raises(ValueError, match=r"road\(points\)"):
        w.road([(1, 2, 3, 4)])


def test_fill_air_only_fills_gaps():
    w = c.World()
    w.box((0, 0, 0), (9, 4, 9), "stone")
    w.fill_air(((0, 0, 0), (9, 9, 9)), "water")
    assert w.get((3, 2, 3)).name == "minecraft:stone"
    assert w.get((3, 7, 3)).name == "minecraft:water"


# --- paste_many -------------------------------------------------------------


@pytest.fixture
def tree():
    w = c.World()
    w.box((1, 0, 1), (1, 4, 1), "oak_log")
    w.sphere((1, 6, 1), 2, "oak_leaves")
    w.set((2, 0, 1), "oak_stairs[facing=north]")
    return w.copy(((-1, 0, -1), (3, 8, 3)), anchor=(1, 0, 1))


def test_paste_many_places_every_copy(tree):
    w = ground(60, 10)
    pts = w.scatter(10, seed=1)
    assert w.paste_many(tree, pts) == len(pts)
    # The leaves cover the top log, so a copy has 4 logs; copies do not touch.
    assert w.count("oak_log") == len(pts) * 4
    x, y, z = pts[0]
    assert w.get((x, y, z)).name == "minecraft:oak_log"


def test_paste_many_random_rotation_is_seeded_and_turns_states(tree):
    pts = [(i * 10, 0, 0) for i in range(40)]
    a, b = c.World(), c.World()
    a.paste_many(tree, pts, rotate="random", seed=7)
    b.paste_many(tree, pts, rotate="random", seed=7)
    assert np.array_equal(a.to_array(a.bounds), b.to_array(b.bounds))
    facings = {name for name, _ in a.materials() if name.startswith("minecraft:oak_stairs")}
    assert len(facings) >= 3, facings  # the stair faces north, east, south or west
    other = c.World()
    other.paste_many(tree, pts, rotate="random", seed=8)
    assert not np.array_equal(other.to_array(other.bounds), a.to_array(a.bounds))


def test_paste_many_per_point_angles_and_mirror(tree):
    w = c.World()
    w.paste_many(tree, [(0, 0, 0), (20, 0, 0)], rotate=[0, 90], mirror="x")
    assert w.get((-1, 0, 0)).name == "minecraft:oak_stairs[facing=north]"
    with pytest.raises(ValueError, match="2 angles for 3 points"):
        w.paste_many(tree, [(0, 0, 0)] * 3, rotate=[0, 90])
    with pytest.raises(ValueError, match="rotate"):
        w.paste_many(tree, [(0, 0, 0)], rotate="sideways")
    with pytest.raises(ValueError, match="mirror"):
        w.paste_many(tree, [(0, 0, 0)], mirror="up")
    with pytest.raises(ValueError, match=r"paste_many\(points\)"):
        w.paste_many(tree, [(0, 0)])


# --- layout -----------------------------------------------------------------


def test_layout_grid():
    pts = c.layout.grid((0, 0), (100, 50), 50)
    assert pts == [(0, 0), (0, 50), (50, 0), (50, 50), (100, 0), (100, 50)]
    jit = c.layout.grid((0, 0), (200, 200), 40, jitter=0.4, seed=1)
    assert jit == c.layout.grid((0, 0), (200, 200), 40, jitter=0.4, seed=1)
    assert jit != c.layout.grid((0, 0), (200, 200), 40)
    assert all(abs(x - round(x / 40) * 40) <= 16 for x, _ in jit)
    with pytest.raises(ValueError, match="spacing"):
        c.layout.grid((0, 0), (1, 1), 0)


def test_layout_lots_do_not_overlap_and_fit():
    parcels, streets = c.layout.lots((0, 0), (200, 150), lot=(30, 20), street=6)
    assert len(parcels) == 5 * 5
    for p in parcels:
        assert p.size == (30, 20) and p.min[0] >= 6 and p.max[0] <= 200 - 6
    cells = set()
    for p in parcels:
        box = {(x, z) for x in range(p.min[0], p.max[0] + 1) for z in range(p.min[1], p.max[1] + 1)}
        assert not cells & box
        cells |= box
    assert parcels[0].center == (6 + 14, 6 + 9)
    assert streets
    assert c.layout.lots((0, 0), (10, 10), lot=(30, 30))[0] == []


# --- the phase's acceptance test ---------------------------------------------


@pytest.mark.slow
def test_a_2000_by_2000_world_with_biomes_rivers_and_1000_trees():
    n = 2000
    t0 = time.perf_counter()
    h = c.noise.heightmap(n, seed=11, base=66, amplitude=24, scale=300)
    river = c.noise.rivers(n, seed=11)
    h = np.where(river, np.minimum(h, 60), h)
    biome = c.noise.fbm(n, seed=5, scale=500, octaves=2)
    ids = np.array([c.block_id(b) for b in ["sand", "grass_block", "snow_block"]], dtype=np.uint32)
    top = ids[np.digitize(biome, [-0.15, 0.25])]
    top = np.where(river | (h <= 62), ids[0], top)

    w = c.World()
    w.terrain(h, top=top)
    w.fill_air(((0, 61, 0), (n - 1, 62, n - 1)), "water")

    tree = c.World()
    tree.box((1, 0, 1), (1, 4, 1), "oak_log")
    tree.sphere((1, 6, 1), 2, "oak_leaves")
    template = tree.copy(((-1, 0, -1), (3, 8, 3)), anchor=(1, 0, 1))
    spots = w.scatter(30, seed=2)
    spots = spots[(w.heightmap().astype(int)[spots[:, 0], spots[:, 2]] > 63)]
    placed = w.paste_many(template, spots[:1000], rotate="random", seed=3)
    elapsed = time.perf_counter() - t0

    assert placed == 1000
    assert w.stats().memory_bytes < 500_000_000
    assert w.count("water") > 0 and w.count("oak_log") == 4 * 1000
    # No step of the script loops over blocks, and it all takes seconds.
    assert elapsed < 60, f"took {elapsed:.1f}s"


def _field(w, f, nx=40, nz=20):
    for x in range(nx):
        for z in range(nz):
            w.box((x, 0, z), (x, f(x, z), z), "dirt")
            w.set((x, f(x, z), z), "grass_block")


def test_road_respects_max_slope():

    w = c.World()
    # A 5 block wall across the field with a gap at z=15.
    _field(w, lambda x, z: 8 if x == 20 and z != 15 else 3)
    w.road([(2, 5), (35, 5)], 1, "gravel", max_slope=1)
    assert w.get((20, 3, 15)).name == "minecraft:gravel"
    assert w.get((20, 8, 5)).name == "minecraft:grass_block"
    # Same input, same road.
    w2 = c.World()
    _field(w2, lambda x, z: 8 if x == 20 and z != 15 else 3)
    w2.road([(2, 5), (35, 5)], 1, "gravel", max_slope=1)
    assert w.fingerprint() == w2.fingerprint()


def test_road_without_a_way_is_an_error_not_a_line():

    w = c.World()
    _field(w, lambda x, z: 12 if x >= 20 else 3)
    before = w.fingerprint()
    with pytest.raises(ValueError, match="no route"):
        w.road([(2, 5), (35, 5)], 1, "gravel", max_slope=1)
    assert w.fingerprint() == before
    with pytest.raises(ValueError, match="outside the built area"):
        w.road([(2, 5), (900, 5)], 1, "gravel", max_slope=1)
    with pytest.raises(ValueError, match="at least 2 points"):
        w.road([(2, 5)], 1, "gravel", max_slope=1)
    with pytest.raises(ValueError, match="need max_slope"):
        w.road([(2, 5), (9, 5)], 1, "gravel", bridge=True)


def test_road_bridges_water_and_cuts_hills():
    w = c.World()
    _field(w, lambda x, z: 3)
    w.box((15, 3, 0), (17, 3, 19), "water")
    with pytest.raises(ValueError, match="bridge=True"):
        w.road([(2, 5), (35, 5)], 1, "gravel", max_slope=1)
    w.road([(2, 5), (35, 5)], 1, "gravel", max_slope=1, bridge=True)
    assert w.get((16, 3, 5)).name == "minecraft:gravel"
    h = c.World()
    _field(h, lambda x, z: 6 if 18 <= x <= 22 else 3)
    h.road([(2, 5), (35, 5)], 1, "gravel", max_slope=1, max_cut=2)
    assert h.get((20, 4, 5)).name == "minecraft:gravel"
    assert h.get((20, 6, 5)).name == "minecraft:air"


def test_road_without_max_slope_is_unchanged():
    w = c.World()
    _field(w, lambda x, z: 3)
    w.road([(2, 5), (30, 5)], 3, "gravel")
    assert w.get((15, 3, 5)).name == "minecraft:gravel"
    assert w.get((15, 3, 4)).name == "minecraft:gravel"
