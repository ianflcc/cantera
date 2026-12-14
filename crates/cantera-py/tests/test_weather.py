"""w.weather: snow, moss and wear by exposure."""

import pytest

import cantera as c


def test_snow_on_tops_not_under_overhangs():
    w = c.World()
    w.box((0, 0, 0), (9, 0, 9), "stone")
    w.box((0, 5, 0), (4, 5, 9), "stone")
    n = w.weather(snow_above=0)
    assert n == 50 + 50
    assert w.get((2, 6, 4)).name == "minecraft:snow"
    assert w.get((7, 1, 4)).name == "minecraft:snow"
    assert w.get((2, 1, 4)).name == "minecraft:air"


def test_moss_wear_and_determinism():
    def build():
        w = c.World()
        w.box((0, 0, 0), (30, 6, 30), "stone_bricks")
        w.set((0, 7, 0), "water")
        return w

    a, b = build(), build()
    n = a.weather(moss_near_water=8, wear=0.5, seed=4)
    assert n == b.weather(moss_near_water=8, wear=0.5, seed=4)
    assert a.fingerprint() == b.fingerprint()
    assert a.get((1, 6, 1)).name == "minecraft:mossy_stone_bricks"
    assert a.get((30, 0, 30)).name in (
        "minecraft:stone_bricks",
        "minecraft:cracked_stone_bricks",
    )
    other = build()
    other.weather(moss_near_water=8, wear=0.5, seed=5)
    assert other.fingerprint() != a.fingerprint()


def test_weather_on_empty_and_bad_arguments():
    w = c.World()
    assert w.weather(snow_above=0, moss_near_water=3, wear=1.0) == 0
    assert len(w) == 0
    w.set((0, 0, 0), "stone")
    assert w.weather(region=((50, 50, 50), (60, 60, 60)), snow_above=0) == 0
    assert len(w) == 1
    with pytest.raises(ValueError, match="wear must be between 0 and 1"):
        w.weather(wear=1.5)
    with pytest.raises(ValueError, match="moss_near_water must be between"):
        w.weather(moss_near_water=99)
    with pytest.raises(ValueError, match="moss_near_water must be between"):
        w.weather(moss_near_water=-1)
