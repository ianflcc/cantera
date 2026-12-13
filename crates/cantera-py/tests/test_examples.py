"""The example library: every example builds, passes check() and is
deterministic, also across processes (block ids differ between processes)."""

import subprocess
import sys
from pathlib import Path

import pytest

EXAMPLES = Path(__file__).resolve().parent.parent / "examples"
NAMES = ["casa", "torre", "castillo", "pueblo", "ciudad", "mirador"]


@pytest.fixture(scope="module", autouse=True)
def on_path():
    sys.path.insert(0, str(EXAMPLES))
    yield
    sys.path.remove(str(EXAMPLES))


def build(name):
    pytest.importorskip("numpy")
    module = __import__(name)
    return module.build()


@pytest.mark.parametrize("name", NAMES)
def test_example_is_clean(name):
    w = build(name)
    report = w.check()
    assert report.ok, str(report)
    assert w.stats().blocks > 100


@pytest.mark.parametrize("name", NAMES)
def test_example_is_deterministic_in_process(name):
    assert build(name).fingerprint() == build(name).fingerprint()


@pytest.mark.parametrize("name", ["casa", "torre", "pueblo"])
def test_example_fingerprint_is_the_same_in_another_process(name):
    pytest.importorskip("numpy")
    code = f"import sys; sys.path.insert(0, {str(EXAMPLES)!r}); import {name}; print({name}.build().fingerprint())"
    other = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, check=True)
    assert other.stdout.strip() == build(name).fingerprint()


def test_castle_reuses_the_tower():
    castle, tower = build("castillo"), build("torre")
    assert castle.count("lightning_rod") >= 4 * tower.count("lightning_rod")


def test_examples_save(tmp_path):
    w = build("casa")
    summary = w.save(str(tmp_path / "casa.litematic"))
    assert summary.blocks == w.stats().blocks
    assert not summary.warnings


def test_terreno_example_small_is_clean_and_deterministic():
    pytest.importorskip("numpy")
    import terreno

    w1 = terreno.build(size=64)
    w2 = terreno.build(size=64)
    assert w1.fingerprint() == w2.fingerprint()
    report = w1.check()
    assert report.ok, str(report)
    assert w1.count("water") > 0
    assert w1.count("grass_block") > 0


def test_the_guide_ships_with_the_package():
    import cantera

    text = cantera.guide()
    assert "build, look, check, correct" in text.lower() or "The loop" in text
    for name in NAMES:
        assert name in text
    assert "w.check()" in text
    out = subprocess.run([sys.executable, "-m", "cantera"], capture_output=True, text=True, check=True)
    assert out.stdout.strip() == text.strip()


def test_every_api_name_in_the_guide_exists():
    """The guide is read by agents that will believe it: its method names must be real."""
    import re

    import cantera

    text = cantera.guide()
    methods = set(re.findall(r"\bw\.([a-z_]+)\(", text))
    assert methods
    for m in methods:
        assert hasattr(cantera.World, m), f"the guide mentions w.{m}() but World has no {m}"
    for m in set(re.findall(r"\bc\.noise\.([a-z_]+)\(", text)):
        assert hasattr(cantera.noise, m), m
    for m in set(re.findall(r"\bc\.layout\.([a-z_]+)\(", text)):
        assert hasattr(cantera.layout, m), m
