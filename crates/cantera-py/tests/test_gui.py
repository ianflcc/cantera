"""What the GUI worker needs from the package: hand edits applied from a
`*.edits.json`, a bare `save()` that hands the world to the GUI, and the
section delta it sends."""

import json
import struct

import pytest

import cantera as c
from cantera import _cantera


def write_edits(path, edits, fmt=1):
    path.write_text(json.dumps({"format": fmt, "mc_version": "1.21.4", "edits": edits}))
    return path


def test_apply_edits_matches_gui_layer(tmp_path):
    w = c.World()
    w.box((0, 0, 0), (9, 0, 9), "stone")
    p = write_edits(
        tmp_path / "house.edits.json",
        [
            [1, 1, 1, "minecraft:glass"],
            [2, 0, 2, "minecraft:air"],
            [3, 1, 3, "minecraft:oak_stairs[facing=east,half=bottom]"],
            [0, 2, 0, 20, 2, 1, "minecraft:oak_planks"],
        ],
    )
    assert w.apply_edits(p) == []
    assert w.get((1, 1, 1)) == c.Block("glass")
    assert w.get((2, 0, 2)).is_air
    assert w.get((3, 1, 3)) == c.Block("oak_stairs[facing=east,half=bottom]")
    for x in (0, 16, 20):
        assert w.get((x, 2, 1)) == c.Block("oak_planks")
    assert w.get((21, 2, 1)).is_air

    twin = c.World()
    twin.box((0, 0, 0), (9, 0, 9), "stone")
    twin.apply_edits(str(p))
    assert twin.fingerprint() == w.fingerprint()


def test_apply_edits_unknown_block(tmp_path):
    w = c.World()
    p = write_edits(
        tmp_path / "x.edits.json",
        [[0, 0, 0, "minecraft:nope"], [1, 0, 0, "minecraft:glass"], [2, 0, 0, 3, 0, 0, "minecraft:nope"]],
    )
    assert w.apply_edits(p) == ["minecraft:nope"]
    assert w.get((1, 0, 0)) == c.Block("glass")
    assert w.get((0, 0, 0)).is_air


def test_apply_edits_bad_file(tmp_path):
    w = c.World()
    with pytest.raises(c.CanteraError, match="newer cantera"):
        w.apply_edits(write_edits(tmp_path / "x.edits.json", [], fmt=3))
    with pytest.raises(OSError):
        w.apply_edits(tmp_path / "missing.edits.json")


def test_bare_save_in_gui_mode_registers(tmp_path, monkeypatch):
    monkeypatch.setenv("CANTERA_GUI", "1")
    monkeypatch.chdir(tmp_path)
    a, b = c.World(), c.World()
    a.set((0, 0, 0), "stone")
    b.box((0, 0, 0), (3, 3, 3), "glass")
    a.save()
    s = b.save()
    assert s.blocks == 64
    shown = _cantera._take_shown()
    assert shown is b
    assert shown.fingerprint() == b.fingerprint()
    assert _cantera._take_shown() is None
    assert list(tmp_path.iterdir()) == []


def test_save_with_path_still_writes_in_gui_mode(tmp_path, monkeypatch):
    monkeypatch.setenv("CANTERA_GUI", "1")
    w = c.World()
    w.set((0, 0, 0), "stone")
    w.save(tmp_path / "x.litematic")
    assert (tmp_path / "x.litematic").exists()
    assert _cantera._take_shown() is None


@pytest.mark.parametrize("use_build", [False, True])
def test_template_bare_save_keeps_the_displayed_world(tmp_path, monkeypatch, use_build):
    monkeypatch.setenv("CANTERA_GUI", "1")
    active = c.World()
    active.set((0, 0, 0), "glass")
    active.save()
    script = tmp_path / "piece.py"
    body = (
        "import cantera as c\n"
        "w = c.World()\n"
        "w.set((0, 0, 0), 'stone')\n"
        "assert w.save().blocks == 1\n"
    )
    if use_build:
        from textwrap import indent

        body = "def build():\n" + indent(body + "return w\n", "    ")
    script.write_text(body, encoding="utf-8")
    try:
        assert len(c.template(script, cache=False)) == 1
        assert _cantera._take_shown() is active
        active.save()
        assert _cantera._take_shown() is active
    finally:
        _cantera._take_shown()


def test_bare_save_without_gui_mode_still_needs_a_path(monkeypatch):
    monkeypatch.delenv("CANTERA_GUI", raising=False)
    monkeypatch.delenv("CANTERA_OUTPUT", raising=False)
    w = c.World()
    w.set((0, 0, 0), "stone")
    with pytest.raises(ValueError, match="no file given"):
        w.save()
    assert _cantera._take_shown() is None


def test_delta_bytes_roundtrip():
    w = c.World()
    w.set((0, 0, 0), "stone")
    w.box((16, 0, 0), (40, 3, 3), "glass")
    n = w.stats().sections
    d = _cantera._delta(w, b"\0\0\0\0")
    assert struct.unpack_from("<I", d)[0] == n
    # Knowing every section already: nothing changed, nothing removed.
    known = bytearray(struct.pack("<I", 0))
    # The final zero count is the complete (empty) block-entity snapshot.
    assert _cantera._delta(c.World(), bytes(known)) == b"\0" * 12


def test_delta_rejects_bad_known():
    with pytest.raises(c.CanteraError):
        _cantera._delta(c.World(), b"\1\0\0\0")
