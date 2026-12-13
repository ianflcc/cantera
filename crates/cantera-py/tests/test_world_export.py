"""Tests for Phase 8: direct Minecraft Java Anvil (.mca) world export and
partitioned .litematic export."""

import gzip
import os
import struct
import time
import warnings
import zlib

import pytest

import cantera as c


def read_mca_chunk_raw(mca_path, cx, cz):
    data = mca_path.read_bytes()
    assert len(data) % 4096 == 0
    slot = (cx % 32) + (cz % 32) * 32
    (loc,) = struct.unpack(">I", data[slot * 4 : slot * 4 + 4])
    assert loc != 0, f"chunk ({cx}, {cz}) missing"
    offset = (loc >> 8) * 4096
    (length,) = struct.unpack(">I", data[offset : offset + 4])
    assert data[offset + 4] == 2  # zlib
    return zlib.decompress(data[offset + 5 : offset + 4 + length])


def test_save_world_new_and_update_with_backup(tmp_path):
    world_dir = tmp_path / "mi_mundo"
    w = c.World("1.21.4")
    w.box((0, 0, 0), (5, 3, 5), "stone")
    w.set((2, 4, 2), "oak_stairs[facing=north,half=bottom]")

    s1 = w.save_world(world_dir, y_offset=64, biome="minecraft:meadow", level_name="Prueba")
    assert s1.created is True
    assert s1.regions == 1
    assert s1.chunks == 1
    assert s1.blocks == 6 * 4 * 6 + 1
    assert s1.backup is None
    assert s1.version == "1.21.4"

    level_dat = world_dir / "level.dat"
    assert level_dat.is_file()
    raw_level = gzip.decompress(level_dat.read_bytes())
    assert b"Prueba" in raw_level
    assert b"minecraft:meadow" in raw_level

    mca = world_dir / "region" / "r.0.0.mca"
    assert mca.is_file()
    raw_chunk = read_mca_chunk_raw(mca, 0, 0)
    assert b"minecraft:oak_stairs" in raw_chunk
    assert b"isLightOn" in raw_chunk

    # Second write into chunk (1, 0) preserves chunk (0, 0) and creates a backup.
    w2 = c.World("1.21.4")
    w2.set((16, 64, 0), "gold_block")
    s2 = w2.save_world(world_dir)
    assert s2.created is False
    assert s2.backup is not None
    assert (tmp_path / "mi_mundo" / os.path.basename(s2.backup) / "r.0.0.mca").is_file()

    # Both chunks are present in r.0.0.mca
    assert b"minecraft:stone" in read_mca_chunk_raw(mca, 0, 0)
    assert b"minecraft:gold_block" in read_mca_chunk_raw(mca, 1, 0)


def test_save_world_warns_outside_build_height(tmp_path):
    w = c.World("1.21.4")
    w.set((0, 319, 0), "stone")
    w.set((0, 325, 0), "stone")
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        s = w.save_world(tmp_path / "tall", backup=False)
    assert s.blocks == 1
    assert len(s.warnings) >= 1
    assert any(issubclass(x.category, c.CanteraWarning) for x in caught)


def test_save_parts_splits_and_reloads(tmp_path):
    w = c.World("1.21.4")
    w.box((0, 0, 0), (3, 2, 3), "stone")
    w.box((32, 0, 32), (34, 2, 34), "oak_planks")

    out = tmp_path / "partes"
    summary = w.save_parts(out, name="bloque", max_size=16)
    assert summary.blocks == 4 * 3 * 4 + 3 * 3 * 3
    assert len(summary.parts) == 2
    assert len(summary.files) == 2
    assert summary.version == "1.21.4"

    # Each tile reloads cleanly as a valid .litematic and reassembles identically
    rebuilt = c.World("1.21.4")
    for part in summary.parts:
        tpl = c.load(part.path)
        rebuilt.paste(tpl, part.region.min)
    assert rebuilt.stats().blocks == summary.blocks
    assert rebuilt.fingerprint() == w.fingerprint()


def test_save_world_2000x2000_city(tmp_path):
    """Phase 8 acceptance: a 2000x2000 terrain + structures world exports
    cleanly to Anvil .mca regions and level.dat."""
    w = c.World("1.21.4")
    # Flat base layer across 2000x2000 (0..1999) + scattered pillars across all regions
    w.box((0, 0, 0), (1999, 0, 1999), "grass_block")
    for x in range(100, 2000, 400):
        for z in range(100, 2000, 400):
            w.box((x, 1, z), (x + 15, 20, z + 15), "stone_bricks")

    world_dir = tmp_path / "ciudad_2000"
    t0 = time.perf_counter()
    summary = w.save_world(world_dir, y_offset=64, level_name="Ciudad 2000")
    elapsed = time.perf_counter() - t0

    assert summary.created is True
    # 2000 blocks = 125 chunks per axis -> 4 regions per axis -> 16 regions total
    assert summary.regions == 16
    assert summary.chunks == 125 * 125
    assert (world_dir / "level.dat").is_file()
    assert len(list((world_dir / "region").glob("r.*.*.mca"))) == 16
    # Sanity-check corner chunks in r.0.0.mca and r.3.3.mca
    assert b"minecraft:grass_block" in read_mca_chunk_raw(world_dir / "region" / "r.0.0.mca", 0, 0)
    assert b"minecraft:grass_block" in read_mca_chunk_raw(
        world_dir / "region" / "r.3.3.mca", 124, 124
    )
    assert elapsed < 30.0, f"2000x2000 save_world took {elapsed:.2f}s"
