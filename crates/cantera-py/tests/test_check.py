"""World.check / describe / fingerprint: what is wrong with a build, in words."""

import pytest

import cantera as c


def floor(w, n=9):
    w.box((0, 0, 0), (n, 0, n), "stone")


def kinds(report):
    return sorted({i.kind for i in report.issues})


def test_empty_world_is_clean():
    r = c.World().check()
    assert r.ok and len(r) == 0 and not r.issues
    assert str(r) == "check: nothing found"


def test_torch_on_nothing_is_unsupported_with_coordinates():
    w = c.World()
    floor(w)
    w.set((3, 5, 3), "torch")
    r = w.check(floating=False)
    assert not r.ok and kinds(r) == ["unsupported"]
    (issue,) = r.issues
    assert issue.pos == (3, 5, 3) and issue.block == "minecraft:torch"
    assert "(3, 5, 3)" in issue.message and str(issue) == issue.message


def test_supported_things_pass():
    w = c.World()
    floor(w)
    w.set((1, 1, 1), "torch")
    w.set((2, 1, 1), "oak_pressure_plate")
    w.set((3, 1, 1), "red_carpet")
    assert w.check().ok


def test_wall_torch_needs_its_wall():
    w = c.World()
    floor(w)
    w.box((5, 1, 5), (5, 3, 5), "stone")
    w.set((4, 2, 5), "wall_torch[facing=west]")  # leans on the stone at x=5
    w.set((7, 2, 7), "wall_torch[facing=east]")  # leans on nothing
    r = w.check(floating=False)
    assert [i.pos for i in r.issues] == [(7, 2, 7)]


def test_doors_and_beds_need_both_halves():
    w = c.World()
    floor(w)
    w.set((1, 1, 1), "oak_door[half=lower]")
    w.set((3, 1, 1), "oak_door[half=lower]")
    w.set((3, 2, 1), "oak_door[half=upper]")
    w.set((5, 1, 5), "red_bed[facing=south,part=foot]")
    r = w.check(floating=False)
    assert kinds(r) == ["broken_bed", "broken_door"]
    assert r.totals == {"broken_bed": 1, "broken_door": 1}
    assert [i.pos for i in r.issues if i.kind == "broken_door"] == [(1, 1, 1)]


def test_loose_water_flows_but_contained_water_does_not():
    w = c.World()
    floor(w)
    w.set((4, 1, 4), "water")
    assert kinds(w.check(floating=False)) == ["loose_fluid"]
    pool = c.World()
    floor(pool)
    pool.box((2, 1, 2), (6, 1, 6), "stone")
    pool.box((3, 2, 3), (5, 2, 5), "water")
    pool.box((2, 2, 2), (6, 2, 6), "stone", hollow=True)
    assert pool.check(floating=False).ok


def test_floating_group_is_reported_and_ground_connected_is_not():
    w = c.World()
    floor(w)
    w.box((2, 1, 2), (4, 4, 4), "stone")  # touches the ground layer
    w.box((6, 8, 6), (7, 9, 7), "stone")  # in the air
    r = w.check()
    assert kinds(r) == ["floating"]
    assert r.issues[0].pos == (6, 8, 6)
    assert w.check(floating=False).ok


def test_ground_argument_moves_the_ground_layer():
    w = c.World()
    w.box((0, 5, 0), (3, 5, 3), "stone")
    w.box((0, 0, 0), (0, 0, 0), "stone")  # a stray block makes y=0 the lowest layer
    assert not w.check().ok
    assert w.check(ground=5).ok is False  # the stray block now floats
    assert w.check(ground=0).issues[0].pos != (0, 0, 0)


def test_limit_caps_the_list_but_not_the_totals():
    w = c.World()
    floor(w, 20)
    w.set_many(((x, 3, 2), "torch") for x in range(1, 15))
    r = w.check(floating=False, limit=5)
    assert len(r.issues) == 5 and r.totals == {"unsupported": 14} and len(r) == 14
    assert "and 9 more" in str(r)


def test_region_limits_the_search():
    w = c.World()
    floor(w)
    w.set((1, 4, 1), "torch")
    w.set((8, 4, 8), "torch")
    r = w.check(((6, 0, 6), (9, 9, 9)), floating=False)
    assert [i.pos for i in r.issues] == [(8, 4, 8)]


def test_report_is_iterable_and_has_a_readable_repr():
    w = c.World()
    floor(w)
    w.set((4, 4, 4), "torch")
    r = w.check(floating=False)
    assert [i.kind for i in r] == ["unsupported"]
    assert "ok=False" in repr(r) and "unsupported" in repr(next(iter(r)))


def test_bad_arguments_name_the_call():
    w = c.World()
    w.set((0, 0, 0), "stone")
    with pytest.raises(TypeError, match=r"World\.check\(region\)"):
        w.check(region="nope")


def test_describe_is_a_readable_summary():
    w = c.World()
    assert "empty" in w.describe()
    w.box((0, 0, 0), (9, 0, 9), "stone")
    w.box((0, 1, 0), (9, 4, 9), "oak_planks", hollow=True)
    text = w.describe()
    assert "Main blocks:" in text and "stone" in text and "oak_planks" in text
    assert "Layers, from the bottom" in text
    assert w.describe(top=1).count("%") < text.count("%")  # fewer blocks listed


def test_fingerprint_depends_on_content_only():
    a, b = c.World(), c.World()
    a.box((0, 0, 0), (9, 3, 9), "stone")
    b.box((0, 0, 0), (9, 0, 9), "stone")
    assert a.fingerprint() != b.fingerprint()
    b.box((0, 1, 0), (9, 3, 9), "stone")
    assert a.fingerprint() == b.fingerprint()
    assert len(a.fingerprint()) == 16
    int(a.fingerprint(), 16)
    b.set((0, 0, 0), "dirt")
    assert a.fingerprint() != b.fingerprint()
    assert c.World().fingerprint() == "0" * 16


def test_fingerprint_survives_a_template_round_trip():
    house = c.World()
    house.box((0, 0, 0), (4, 3, 4), "oak_planks", hollow=True)
    t = house.copy(((0, 0, 0), (4, 3, 4)))
    w = c.World()
    w.paste(t, (10, 0, 10))
    shifted = c.World()
    shifted.box((10, 0, 10), (14, 3, 14), "oak_planks", hollow=True)
    assert w.fingerprint() == shifted.fingerprint()
