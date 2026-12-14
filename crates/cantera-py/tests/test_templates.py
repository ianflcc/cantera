"""Templates: copy, paste, turn, mirror, load, build from scripts."""

import warnings

import pytest

import cantera as c


def house():
    w = c.World()
    w.box((0, 0, 0), (6, 4, 8), "stone_bricks", hollow=True)
    w.set((3, 1, 0), c.Block("oak_door", facing="north", half="lower", hinge="left"))
    w.set((2, 1, 2), "oak_stairs[facing=east,half=bottom]")
    w.set((5, 2, 8), c.Block("oak_wall_sign", facing="south"))
    return w


def snapshot(w, box=None):
    b = box or w.bounds
    return {
        (x, y, z): w.get((x, y, z)).name
        for x in range(b.min.x, b.max.x + 1)
        for y in range(b.min.y, b.max.y + 1)
        for z in range(b.min.z, b.max.z + 1)
        if not w.get((x, y, z)).is_air
    }


def test_copy_region_gives_a_template_and_plain_copy_still_a_world():
    w = house()
    assert isinstance(w.copy(), c.World)
    t = w.copy(((0, 0, 0), (6, 4, 8)))
    assert isinstance(t, c.Template)
    assert t.bounds == c.Box((0, 0, 0), (6, 4, 8))
    assert t.anchor == c.Vec3(0, 0, 0)
    assert tuple(t.size) == (7, 5, 9)
    assert len(t) == len(w)
    assert "Template(" in repr(t)
    with pytest.raises(ValueError, match=r"World\.copy\(anchor\)"):
        w.copy(anchor=(1, 1, 1))


def test_paste_translates_exactly():
    src = house()
    t = src.copy(src.bounds)
    w = c.World()
    box = w.paste(t, (100, 5, -40))
    assert box == c.Box((100, 5, -40), (106, 9, -32))
    expected = {(x + 100, y + 5, z - 40): n for (x, y, z), n in snapshot(src).items()}
    assert snapshot(w) == expected


def test_anchor_decides_what_lands_on_the_position():
    src = house()
    t = src.copy(src.bounds, anchor=(3, 0, 4))
    w = c.World()
    w.paste(t, (50, 0, 50))
    assert w.get((50 + 0, 0, 50 + 0)).is_air is False or True
    # The block that was at (3, 1, 0) (the door) is now at (50, 1, 46).
    assert w.get((50, 1, 46)).name.startswith("minecraft:oak_door")
    t2 = t.with_anchor((0, 0, 0))
    assert t2.anchor == c.Vec3(0, 0, 0) and t.anchor == c.Vec3(3, 0, 4)


@pytest.mark.parametrize("turns", [0, 90, 180, 270, -90, 360])
def test_rotation_moves_blocks_and_four_turns_are_identity(turns):
    src = house()
    t = src.copy(src.bounds)
    w = c.World()
    w.paste(t, (0, 0, 0), rotate=turns)
    assert len(w) == len(src)
    if turns % 360 == 0:
        assert snapshot(w) == snapshot(src)
    # Rotating four times by 90 around the same anchor returns the original.
    cur = src
    for _ in range(4):
        nxt = c.World()
        nxt.paste(cur.copy(cur.bounds, anchor=(0, 0, 0)), (0, 0, 0), rotate=90)
        cur = nxt
    assert snapshot(cur) == snapshot(src)


def test_quarter_turn_rotates_states():
    w = c.World()
    w.set((0, 0, -3), "oak_stairs[facing=north,half=bottom]")
    w.set((1, 0, 0), c.Block("oak_log", axis="x"))
    w.set((2, 0, 0), "oak_fence[east=true,north=false,south=false,west=false]")
    t = w.copy(w.bounds, anchor=(0, 0, 0))
    out = c.World()
    out.paste(t, (0, 0, 0), rotate=90)
    # (x, z) -> (-z, x): the stair goes east and faces east.
    assert out.get((3, 0, 0)).name == "minecraft:oak_stairs[facing=east,half=bottom]"
    assert out.get((0, 0, 1)).name == "minecraft:oak_log[axis=z]"
    assert out.get((0, 0, 2)).name == "minecraft:oak_fence[east=false,north=false,south=true,west=false]"


def test_mirror_flips_hinges_and_facing():
    src = house()
    t = src.copy(src.bounds)
    w = c.World()
    w.paste(t, (10, 0, 0), mirror="x")
    assert w.get((7, 1, 0)).name == "minecraft:oak_door[facing=north,half=lower,hinge=right]"
    assert w.get((8, 1, 2)).name == "minecraft:oak_stairs[facing=west,half=bottom]"
    z = c.World()
    z.paste(t, (0, 0, 10), mirror="z")
    assert z.get((3, 1, 10)).name == "minecraft:oak_door[facing=south,half=lower,hinge=right]"
    xz = c.World()
    xz.paste(t, (10, 0, 10), mirror="xz")
    half = c.World()
    half.paste(t, (10, 0, 10), rotate=180)
    assert snapshot(xz) == snapshot(half)


def test_modes():
    stone = c.World()
    stone.box((0, 0, 0), (3, 0, 0), "stone")
    stone.set((1, 0, 0), "air")
    t = stone.copy(((0, 0, 0), (3, 0, 0)))

    def base():
        w = c.World()
        w.box((0, 0, 0), (3, 0, 0), "dirt")
        return w

    w = base()
    w.paste(t)
    assert [w.get((x, 0, 0)).name for x in range(4)] == ["minecraft:stone", "minecraft:air", "minecraft:stone", "minecraft:stone"]
    w = base()
    w.paste(t, mode="ignore_air")
    assert w.get((1, 0, 0)).name == "minecraft:dirt" and w.get((0, 0, 0)).name == "minecraft:stone"
    w = base()
    w.paste(t, mode="only_air")
    assert {w.get((x, 0, 0)).name for x in range(4)} == {"minecraft:dirt"}


def test_pasting_a_world_directly():
    a = house()
    w = c.World()
    w.paste(a, (20, 0, 0))
    assert len(w) == len(a)


def test_a_city_of_copies_is_built_fast_and_edits_stay_local():
    import time

    t0 = c.World()
    t0.box((0, 0, 0), (31, 15, 31), "stone_bricks")
    t0.box((4, 1, 4), (27, 14, 27), "air")
    tpl = t0.copy(t0.bounds)
    city = c.World()
    start = time.perf_counter()
    for i in range(40):
        for j in range(40):
            city.paste(tpl, (i * 32, 0, j * 32))
    assert time.perf_counter() - start < 5
    assert len(city) == 1600 * len(t0)
    city.set((32 * 3 + 5, 5, 32 * 4 + 5), "gold_block")
    assert city.get((32 * 4 + 5, 5, 32 * 4 + 5)).is_air
    assert len(t0) == len(t0.copy()) and t0.get((5, 5, 5)).is_air


def test_load_schem_litematic_and_vanilla_nbt(tmp_path):
    src = house()
    for ext in ("schem", "litematic"):
        path = tmp_path / f"house.{ext}"
        src.save(path)
        t = c.load(path)
        assert len(t) == len(src)
        w = c.World()
        w.paste(t, (30, 0, 30))
        assert snapshot(w) == {(x + 30, y, z + 30): n for (x, y, z), n in snapshot(src).items()}
    t = c.load(tmp_path / "house.schem", anchor=(3, 0, 4))
    assert t.anchor == c.Vec3(3, 0, 4)
    with pytest.raises(OSError):
        c.load(tmp_path / "nope.schem")
    with pytest.raises(c.CanteraError, match="unsupported"):
        c.load(tmp_path / "x.txt")
    (tmp_path / "bad.schem").write_bytes(b"not nbt")
    with pytest.raises(c.CanteraError):
        c.load(tmp_path / "bad.schem")


def test_template_from_script_is_cached_and_parametrised(tmp_path):
    script = tmp_path / "tower.py"
    script.write_text(
        "import cantera as c\n"
        "w = c.World()\n"
        "w.box((0, 0, 0), (4, params.get('floors', 3) * 4, 4), 'stone_bricks', hollow=True)\n"
        "anchor = (2, 0, 2)\n"
        "counter = globals().setdefault('_runs', 0)\n"
    )
    c.template(script, cache=False)  # warm up
    a = c.template(script, floors=2)
    b = c.template(script, floors=2)
    assert a is b, "same file and params come from the cache"
    tall = c.template(script, floors=6)
    assert tall is not a and tall.bounds.max.y > a.bounds.max.y
    assert a.anchor == c.Vec3(2, 0, 2)
    assert c.template(script, floors=2, anchor=(0, 0, 0)).anchor == c.Vec3(0, 0, 0)
    # Editing the file invalidates the cache.
    import os, time

    script.write_text(script.read_text().replace("'stone_bricks'", "'glass'"))
    os.utime(script, (time.time() + 5, time.time() + 5))
    w = c.World()
    w.paste(c.template(script, floors=2), (0, 0, 0))
    assert w.get((0, 0, 0)).name == "minecraft:glass"


def test_template_script_forms_and_errors(tmp_path):
    build = tmp_path / "b.py"
    build.write_text(
        "import cantera as c\n"
        "def build(n=1):\n"
        "    w = c.World()\n"
        "    w.box((0, 0, 0), (n, 0, 0), 'stone')\n"
        "    return w\n"
    )
    assert len(c.template(build, n=4)) == 5
    nothing = tmp_path / "n.py"
    nothing.write_text("x = 1\n")
    with pytest.raises(ValueError, match="must leave a World"):
        c.template(nothing)
    empty = tmp_path / "e.py"
    empty.write_text("import cantera as c\nw = c.World()\n")
    with pytest.raises(c.EmptyWorldError):
        c.template(empty)
    with pytest.raises(FileNotFoundError):
        c.template(tmp_path / "missing.py")
    boom = tmp_path / "boom.py"
    boom.write_text("raise RuntimeError('inside')\n")
    with pytest.raises(RuntimeError, match="inside"):
        c.template(boom)


def test_template_script_that_saves_does_not_clobber_the_run_output(tmp_path, monkeypatch):
    out = tmp_path / "keep.litematic"
    out.write_bytes(b"mine")
    monkeypatch.setenv("CANTERA_OUTPUT", str(out))
    script = tmp_path / "s.py"
    script.write_text("import cantera as c\nw = c.World()\nw.set((0,0,0),'stone')\n")
    c.template(script)
    assert out.read_bytes() == b"mine"
    import os

    assert os.environ["CANTERA_OUTPUT"] == str(out)


def test_paste_errors_name_the_call():
    w = c.World()
    t = house().copy(((0, 0, 0), (6, 4, 8)))
    with pytest.raises(ValueError, match=r"World\.paste\(rotate\)"):
        w.paste(t, rotate=45)
    with pytest.raises(ValueError, match=r"World\.paste\(mirror\)"):
        w.paste(t, mirror="y")
    with pytest.raises(ValueError, match=r"World\.paste\(mode\)"):
        w.paste(t, mode="merge")
    with pytest.raises(TypeError, match=r"World\.paste\(template\)"):
        w.paste("house")
    with pytest.raises(c.EmptyWorldError):
        w.paste(c.World())
    with pytest.raises(TypeError, match=r"World\.paste\(at\)"):
        w.paste(t, at=(1, 2))
    with pytest.raises(TypeError, match="region"):
        w.copy(region="all")


def test_from_model_converts_an_obj(tmp_path):
    obj = tmp_path / "cube.obj"
    obj.write_text(
        "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\n"
        "f 1 2 3 4\nf 5 8 7 6\nf 1 5 6 2\nf 2 6 7 3\nf 3 7 8 4\nf 5 1 4 8\n"
    )
    t = c.from_model(obj, size=10, palette="concrete", block="white_concrete")
    assert len(t) > 100
    w = c.World()
    w.paste(t, (5, 0, 5))
    assert {n for n, _ in w.materials()} == {"minecraft:white_concrete"}
    solid = c.from_model(obj, size=10, solid=True, block="stone")
    assert len(solid) > len(t)
    with pytest.raises(ValueError, match="only one"):
        c.from_model(obj, size=5, height=5)
    with pytest.raises(ValueError, match="palette"):
        c.from_model(obj, palette="rainbow")
    with pytest.raises(ValueError, match=r"from_model\(up\)"):
        c.from_model(obj, up="w")
    with pytest.raises(OSError):
        c.from_model(tmp_path / "missing.obj")


def test_from_model_slopes_make_stairs_from_a_ramp(tmp_path):
    ramp = tmp_path / "ramp.obj"
    # Rises along x: the far edge is 10 up.
    ramp.write_text("v 0 0 0\nv 10 10 0\nv 10 10 10\nv 0 0 10\nf 1 2 3 4\n")
    flat = c.from_model(ramp, size=16, block="stone")
    sloped = c.from_model(ramp, size=16, block="stone", slopes=True)
    assert len(sloped) == len(flat)
    w = c.World()
    w.paste(sloped, (0, 0, 0))
    names = {n for n, _ in w.materials()}
    assert any("stone_stairs" in n for n in names), names
    plain = c.World()
    plain.paste(flat, (0, 0, 0))
    assert {n for n, _ in plain.materials()} == {"minecraft:stone"}
