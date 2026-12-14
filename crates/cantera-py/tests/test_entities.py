"""Block entities: signs, chests, barrels and banners."""

import gzip

import pytest

import cantera as c


def schem_bytes(w, tmp_path, name="e.schem"):
    path = tmp_path / name
    w.save(str(path))
    return gzip.decompress(path.read_bytes())


def test_sign_is_saved_with_its_text(tmp_path):
    w = c.World("1.21.11")
    w.box((0, 0, 0), (4, 0, 4), "stone")
    w.sign((1, 1, 1), ["Panadería", "de Rosa"], block="oak_sign[rotation=4]")
    assert w.entity_count() == 1
    raw = schem_bytes(w, tmp_path)
    assert "Panadería".encode() in raw and b"BlockEntities" in raw
    assert b"minecraft:sign" in raw


def test_old_versions_write_json_text(tmp_path):
    w = c.World("1.20.1")
    w.set((0, 0, 0), "stone")
    w.sign((0, 1, 0), ["Hola"])
    assert b'{"text":"Hola"}' in schem_bytes(w, tmp_path)


def test_sign_errors_are_actionable():
    w = c.World()
    with pytest.raises(ValueError, match="is not a sign"):
        w.sign((0, 0, 0), ["hi"], block="oak_planks")
    with pytest.raises(ValueError, match="4 lines"):
        w.sign((0, 0, 0), list("abcde"))
    with pytest.raises(ValueError, match="line 2 has 25 characters"):
        w.sign((0, 0, 0), ["ok", "x" * 25])
    assert len(w) == 0 and w.entity_count() == 0


def test_chest_barrel_banner(tmp_path):
    w = c.World("1.21.11")
    w.chest((0, 0, 0), [("bread", 12), ("minecraft:diamond", 3, 13), ("apple", 1)], facing="west")
    w.barrel((2, 0, 0), [("cod", 64)])
    w.banner((4, 0, 0), "red", [("stripe_top", "white"), ("creeper", "black")], rotation=8)
    assert w.entity_count() == 3
    assert w.get((0, 0, 0)).name == "minecraft:chest[facing=west]"
    assert w.get((4, 0, 0)).name == "minecraft:red_banner[rotation=8]"
    raw = schem_bytes(w, tmp_path)
    for needle in (b"minecraft:diamond", b"minecraft:barrel", b"minecraft:stripe_top"):
        assert needle in raw


def test_item_validation():
    w = c.World()
    with pytest.raises(ValueError, match="slot 27"):
        w.chest((0, 0, 0), [("bread", 1, 27)])
    with pytest.raises(ValueError, match="count"):
        w.barrel((0, 0, 0), [("bread", 99)])
    with pytest.raises(ValueError, match="used twice"):
        w.chest((0, 0, 0), [("bread", 1, 3), ("apple", 1, 3)])
    with pytest.raises(ValueError, match="unknown banner pattern"):
        w.banner((0, 0, 0), "red", [("nope", "white")])
    with pytest.raises(ValueError, match="unknown color"):
        w.banner((0, 0, 0), "mauve")
    with pytest.raises(ValueError, match="rotation"):
        w.banner((0, 0, 0), "red", rotation=16)


def test_replacing_the_block_drops_the_entity():
    w = c.World()
    w.sign((0, 0, 0), ["a"])
    w.set((0, 0, 0), "stone")
    assert w.entity_count() == 0
    w.chest((1, 0, 0), [("bread", 1)])
    w.box((0, 0, 0), (3, 3, 3), "dirt")
    assert w.entity_count() == 0


def test_entities_follow_templates(tmp_path):
    src = c.World("1.21.11")
    src.box((0, 0, 0), (3, 0, 3), "stone")
    src.sign((1, 1, 1), ["Tienda"])
    t = src.copy(((0, 0, 0), (3, 2, 3)))
    dst = c.World("1.21.11")
    dst.paste(t, (50, 10, 50))
    assert dst.entity_count() == 1
    dst.paste_many(t, [(100, 10, 100), (120, 10, 100)], rotate="random", seed=1)
    assert dst.entity_count() == 3
    assert b"Tienda" in schem_bytes(dst, tmp_path)


def test_entities_survive_a_schem_roundtrip(tmp_path):
    src = c.World("1.21.11")
    src.set((0, 0, 0), "stone")
    src.sign((0, 1, 0), ["Vuelta"])
    path = tmp_path / "r.litematic"
    src.save(str(path))
    t = c.load(str(path))
    back = c.World("1.21.11")
    back.paste(t, (0, 0, 0))
    assert back.entity_count() == 1
