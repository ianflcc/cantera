"""Roofs, arches, domes, tori and sweeps."""

import pytest

import cantera as c


def name(w, p):
    return str(w.get(p).name)


def no_floating(w):
    r = w.check()
    return [i for i in r.issues if i.kind == "floating"]


def house(w, **roof):
    w.box((0, 0, 0), (8, 4, 6), "stone_bricks", hollow=True)
    return w.roof(
        ((0, 5, 0), (8, 5, 6)),
        stairs="oak_stairs",
        slab="oak_slab",
        **roof,
    )


def test_roof_gable_checks_clean():
    w = c.World()
    b = house(w)
    assert b.min.y == 5 and b.max.y == 8
    assert "facing=south" in name(w, (4, 5, 0))
    assert "oak_slab" in name(w, (4, 8, 3))
    assert no_floating(w) == []


@pytest.mark.parametrize("kind", ["hip", "cone"])
def test_roof_other_kinds_check_clean(kind):
    w = c.World()
    house(w, kind=kind)
    assert no_floating(w) == []


def test_roof_closes_gable_ends_with_full():
    w = c.World()
    house(w, full="oak_planks")
    assert "oak_planks" in name(w, (0, 5, 3))


def test_roof_errors_are_actionable():
    w = c.World()
    with pytest.raises(ValueError, match="not a stairs block"):
        w.roof(((0, 0, 0), (4, 0, 4)), stairs="oak_planks", slab="oak_slab")
    with pytest.raises(ValueError, match="kind must be"):
        w.roof(((0, 0, 0), (4, 0, 4)), kind="flat", stairs="oak_stairs", slab="oak_slab")
    assert len(w) == 0


def test_arch_and_lintel():
    w = c.World()
    w.arch((0, 5, 0), (8, 5, 0), 4, 1, "stone_bricks")
    assert w.get((0, 5, 0)).name != "minecraft:air"
    assert w.get((4, 5, 0)).name == "minecraft:air"
    assert w.get((4, 8, 0)).name != "minecraft:air"
    with pytest.raises(ValueError, match="same height"):
        w.arch((0, 5, 0), (8, 6, 0), 4, 1, "stone")
    w2 = c.World()
    w2.arch((0, 3, 0), (6, 3, 0), 0, 2, "stone")
    assert len(w2) == 14


def test_dome_and_torus():
    w = c.World()
    w.dome((0, 0, 0), 8, "glass", hollow=True)
    assert w.get((0, 8, 0)).name == "minecraft:glass"
    assert w.get((0, 0, 0)).name == "minecraft:air"
    assert w.get((0, -1, 0)).name == "minecraft:air"
    t = c.World()
    t.torus((0, 0, 0), 6, 2, "stone")
    assert t.get((6, 0, 0)).name == "minecraft:stone"
    assert t.get((0, 0, 0)).name == "minecraft:air"
    t.torus((0, 20, 0), 6, 1, "stone", axis="x")
    assert t.get((0, 26, 0)).name == "minecraft:stone"
    with pytest.raises(ValueError):
        t.torus((0, 0, 0), 6, 2, "stone", axis="q")


def test_sweep_is_one_piece_and_deterministic():
    pts = [(0, 0, 0), (10, 4, 3), (20, 0, 12), (31, 6, 8)]
    a, b = c.World(), c.World()
    a.sweep(pts, 1.5, "stone")
    b.sweep(pts, 1.5, "stone")
    assert a.fingerprint() == b.fingerprint()
    assert a.get((10, 4, 3)).name == "minecraft:stone"
    assert no_floating(a) == []
    for curve, p in [("polyline", pts), ("bezier", pts)]:
        w = c.World()
        w.sweep(p, 1, "stone", curve=curve)
        assert len(w) > 0


def test_sweep_errors():
    w = c.World()
    with pytest.raises(ValueError, match="3n\+1"):
        w.sweep([(0, 0, 0), (1, 1, 1), (2, 2, 2)], 1, "stone", curve="bezier")
    with pytest.raises(ValueError, match="at least 2"):
        w.sweep([(0, 0, 0)], 1, "stone")
    with pytest.raises(ValueError, match="curve must be"):
        w.sweep([(0, 0, 0), (3, 3, 3)], 1, "stone", curve="wavy")
    with pytest.raises(ValueError, match="too large"):
        w.sweep([(0, 0, 0), (3, 3, 3)], 1e6, "stone")
    with pytest.raises(TypeError):
        w.sweep(5, 1, "stone")
