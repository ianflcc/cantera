"""Bedrock .mcstructure and vanilla .nbt tiles."""

import gzip
import warnings

import pytest

import cantera as c


def build():
    w = c.World()
    w.box((0, 0, 0), (59, 1, 4), "stone")
    w.set((0, 5, 0), "oak_stairs[facing=east,half=bottom,shape=straight]")
    return w


def test_mcstructure_is_little_endian_and_maps_known_blocks(tmp_path):
    out = tmp_path / "a.mcstructure"
    s = build().save(out)
    data = out.read_bytes()
    assert data[:3] == bytes([10, 0, 0])
    assert b"minecraft:stone" in data and b"minecraft:oak_stairs" in data
    assert b"weirdo_direction" in data
    assert s.blocks == 60 * 2 * 5 + 1


def test_mcstructure_unmapped_block_warns_and_is_absent(tmp_path):
    w = c.World()
    w.set((0, 0, 0), "stone")
    w.set((1, 0, 0), "cake")
    out = tmp_path / "a.mcstructure"
    with pytest.warns(c.CanteraWarning, match="cake"):
        w.save(out)
    assert b"cake" not in out.read_bytes()


def test_nbt_parts_stay_within_48_and_skip_empty(tmp_path):
    w = build()
    r = w.save_nbt_parts(tmp_path / "tiles", name="casa")
    assert len(r.files) == 2  # 60 wide: tiles of 48 and 12
    for part in r.parts:
        b = part.region
        assert all(hi - lo + 1 <= 48 for lo, hi in zip(b.min, b.max))
    assert (tmp_path / "tiles" / "casa_0_0_0.nbt").exists()
    raw = gzip.decompress((tmp_path / "tiles" / "casa_0_0_0.nbt").read_bytes())
    assert b"DataVersion" in raw and b"palette" in raw
    for bad in (0, 49):
        with pytest.raises(ValueError, match="48"):
            w.save_nbt_parts(tmp_path / "x", tile=bad)
    with pytest.raises(ValueError):
        c.World().save_nbt_parts(tmp_path / "y")
