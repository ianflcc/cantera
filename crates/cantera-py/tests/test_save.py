import os
import warnings

import pytest
from conftest import litematic_cells, read_nbt, schem_cells

import cantera as c


def small_build():
    w = c.World("1.21.11")
    w.box((-3, 0, -3), (6, 0, 4), "grass_block")
    w.box((0, 1, 0), (4, 3, 3), "stone_bricks", hollow=True)
    w.set((2, 1, 0), c.Block("oak_door", facing="south", half="lower"))
    w.set((2, 1, 1), "oak_stairs[facing=east,half=top]")
    return w


def expected_cells(w):
    b = w.bounds
    lo = b.min
    return {
        (x - lo.x, y - lo.y, z - lo.z): w.get((x, y, z)).name
        for x in range(b.min.x, b.max.x + 1)
        for y in range(b.min.y, b.max.y + 1)
        for z in range(b.min.z, b.max.z + 1)
        if not w.get((x, y, z)).is_air
    }


@pytest.mark.parametrize("ext", ["litematic", "schem"])
def test_saved_file_matches_the_world_cell_by_cell(tmp_path, ext):
    w = small_build()
    path = tmp_path / f"build.{ext}"
    summary = w.save(path)
    assert path.exists() and not (tmp_path / f"build.{ext}.tmp").exists()
    reader = litematic_cells if ext == "litematic" else schem_cells
    cells, size, *_ = reader(path)
    assert cells == expected_cells(w)
    assert size == tuple(w.bounds.size)
    assert summary.blocks == len(w) == len(cells)
    assert summary.region == w.bounds
    assert summary.path == str(path)
    assert summary.version == "1.21.11"
    assert summary.counts == w.materials()
    assert summary.warnings == []


def test_litematic_metadata(tmp_path):
    w = small_build()
    w.save(tmp_path / "castle.litematic")
    _, _, root = litematic_cells(tmp_path / "castle.litematic")
    assert root["Metadata"]["Name"] == "castle"
    assert root["Metadata"]["Author"] == "cantera"
    assert root["Metadata"]["TotalBlocks"] == len(w)
    assert root["MinecraftDataVersion"] == 4671  # 1.21.11


def test_region_saves_only_that_part(tmp_path):
    w = small_build()
    path = tmp_path / "part.litematic"
    s = w.save(path, region=((0, 1, 0), (4, 3, 3)))
    assert s.region == c.Box((0, 1, 0), (4, 3, 3))
    cells, size, _ = litematic_cells(path)
    assert size == (5, 3, 4)
    assert all(not n.endswith("grass_block") for n in cells.values())
    s2 = w.save(tmp_path / "part2.schem", region=c.Box((0, 1, 0), (4, 3, 3)))
    assert s2.blocks == s.blocks


def test_negative_coordinates_are_normalised_to_the_origin(tmp_path):
    w = c.World()
    w.set((-100, -5, -100), "stone")
    w.set((-98, -5, -99), "dirt")
    w.save(tmp_path / "n.schem")
    cells, size = schem_cells(tmp_path / "n.schem")
    assert size == (3, 1, 2)
    assert cells == {(0, 0, 0): "minecraft:stone", (2, 0, 1): "minecraft:dirt"}


def test_many_block_kinds_cross_the_bit_widths(tmp_path):
    names = c.find_blocks("planks") + c.find_blocks("wool") + c.find_blocks("concrete")
    names = [n for n in names if "[" not in n][:40]
    w = c.World()
    for i, n in enumerate(names):
        w.set((i, 0, 0), n)
    w.save(tmp_path / "m.litematic")
    cells, size, _ = litematic_cells(tmp_path / "m.litematic")
    assert {x: n for (x, _, _), n in cells.items()} == {i: n for i, n in enumerate(names)}


def test_save_replaces_existing_file_only_when_done(tmp_path):
    path = tmp_path / "keep.litematic"
    path.write_bytes(b"old content")
    with pytest.raises(c.EmptyWorldError):
        c.World().save(path)
    assert path.read_bytes() == b"old content"
    assert not (tmp_path / "keep.litematic.tmp").exists()
    small_build().save(path)
    assert path.read_bytes() != b"old content"
    assert len(read_nbt(path)[1]["Regions"]) == 1


def test_save_errors_name_the_call(tmp_path):
    w = small_build()
    with pytest.raises(c.EmptyWorldError, match=r"World\.save\(.*empty\.litematic\).*no blocks"):
        c.World().save(tmp_path / "empty.litematic")
    with pytest.raises(c.CanteraError, match="unsupported format"):
        w.save(tmp_path / "x.png")
    with pytest.raises(c.VersionError, match=r"World\.save\(version\)"):
        w.save(tmp_path / "x.litematic", version="9.9")
    with pytest.raises(c.EmptyWorldError):
        w.save(tmp_path / "x.litematic", region=((1000, 0, 0), (1001, 0, 0)))
    with pytest.raises(OSError):
        w.save(tmp_path / "no_such_dir" / "x.litematic")
    with pytest.raises(TypeError, match="region"):
        w.save(tmp_path / "x.litematic", region="everything")
    assert not list(tmp_path.glob("*.tmp"))


def test_save_without_path_needs_cantera_run(tmp_path, monkeypatch):
    w = small_build()
    monkeypatch.delenv("CANTERA_OUTPUT", raising=False)
    with pytest.raises(ValueError, match="cantera run"):
        w.save()
    out = tmp_path / "from_env.litematic"
    monkeypatch.setenv("CANTERA_OUTPUT", str(out))
    assert w.save().path == str(out)
    assert out.exists()


def test_cantera_mc_version_env_sets_default_version(monkeypatch):
    monkeypatch.setenv("CANTERA_MC_VERSION", "1.20.4")
    assert c.World().version == "1.20.4"
    assert c.World("1.21").version == "1.21"
    monkeypatch.setenv("CANTERA_MC_VERSION", "nope")
    with pytest.raises(c.VersionError):
        c.World()


def test_version_warnings_are_python_warnings_and_in_the_summary(tmp_path):
    w = c.World("1.20")
    w.set((0, 0, 0), "pale_oak_planks")  # added in 1.21.11
    with pytest.warns(c.CanteraWarning, match="pale_oak_planks.*1.21.11"):
        s = w.save(tmp_path / "new.litematic")
    assert len(s.warnings) == 1 and "pale_oak_planks" in s.warnings[0]
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        w.save(tmp_path / "ok.litematic", version="1.21.11")  # no warning in a new enough version
    tall = c.World()
    tall.box((0, 0, 0), (0, 399, 0), "stone")
    with pytest.warns(c.CanteraWarning, match="384"):
        tall.save(tmp_path / "tall.litematic")


def test_pathlike_and_str_paths(tmp_path):
    w = small_build()
    w.save(str(tmp_path / "a.schem"))
    w.save(tmp_path / "b.schem")
    assert (tmp_path / "a.schem").stat().st_size == (tmp_path / "b.schem").stat().st_size
    os.chdir(tmp_path)
    w.save("relative.litematic")
    assert (tmp_path / "relative.litematic").exists()


def test_big_world_saves_and_reopens(tmp_path):
    w = c.World()
    w.box((0, 0, 0), (299, 3, 299), c.mix({"stone": 3, "dirt": 1, "gravel": 1}, seed=4))
    for i in range(200):
        w.sphere((i * 7 % 300, 8 + i % 5, i * 13 % 300), 4 + i % 5, "oak_leaves")
    s = w.save(tmp_path / "big.litematic")
    assert s.blocks == len(w)
    cells, size, _ = litematic_cells(tmp_path / "big.litematic")
    assert len(cells) == len(w)
    s2 = w.save(tmp_path / "big.schem")
    cells2, _ = schem_cells(tmp_path / "big.schem")
    assert cells2 == cells
