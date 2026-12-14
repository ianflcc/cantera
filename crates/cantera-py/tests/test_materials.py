"""w.materials as a Survival shopping list."""

import pytest

import cantera as c


def build():
    w = c.World()
    w.box((0, 0, 0), (11, 11, 11), "stone")  # 1728 blocks: one shulker box
    w.set((20, 0, 0), "oak_stairs[facing=north,half=bottom,shape=straight]")
    w.set((21, 0, 0), "oak_stairs[facing=east,half=top,shape=straight]")
    w.sign((22, 0, 0), ["a"], block="oak_wall_sign[facing=north]")
    return w


def test_default_stays_a_list_of_pairs():
    assert build().materials()[0] == ("minecraft:stone", 1728)


def test_csv_and_markdown():
    w = build()
    csv = w.materials("csv").splitlines()
    assert csv[0] == "item,count,stack,stacks,shulkers"
    assert csv[1] == "stone,1728,64,27,1.00"
    assert "oak_stairs,2,64,1,0.04" in csv
    assert "oak_sign,1,16,1,0.04" in csv
    md = w.materials("md", stacks=False).splitlines()
    assert md[0] == "| Item | Count |" and "| stone | 1728 |" in md
    assert "shulker boxes in all" in w.materials("text")


def test_empty_world_is_empty_not_error():
    w = c.World()
    assert w.materials() == []
    assert w.materials("csv") == "item,count,stack,stacks,shulkers\n"
    assert w.materials("text") == "no blocks\n"


def test_bad_format():
    with pytest.raises(ValueError, match="format"):
        c.World().materials("xml")


def test_run_writes_the_list_next_to_the_save(tmp_path, monkeypatch):
    out, mats = tmp_path / "a.litematic", tmp_path / "list.md"
    monkeypatch.setenv("CANTERA_OUTPUT", str(out))
    monkeypatch.setenv("CANTERA_MATERIALS", str(mats))
    w = build()
    w.save()
    assert out.exists()
    assert "| stone | 1728 | 64 | 27 | 1.00 |" in mats.read_text()
    # An explicit path is the script's own business: no list.
    mats.unlink()
    w.save(str(tmp_path / "b.litematic"))
    assert not mats.exists()
