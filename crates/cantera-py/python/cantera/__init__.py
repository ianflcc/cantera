"""Build huge Minecraft structures from Python.

>>> import cantera as c
>>> w = c.World()
>>> w.box((0, 0, 0), (9, 0, 9), "stone")
>>> w.sphere((5, 6, 5), 4, c.mix({"glass": 3, "air": 1}, seed=1))
>>> w.save("build.litematic")

Python gives the orders and Rust does the work, so avoid loops over single
blocks: one `fill`, `sphere`, `cylinder`... call can place millions of
blocks. See `help(cantera.World)` for everything a world can do.
"""

from ._cantera import (
    Block,
    BlockError,
    Box,
    CanteraError,
    CanteraWarning,
    CheckReport,
    Cylinder,
    Ellipsoid,
    EmptyWorldError,
    Image,
    Issue,
    PartInfo,
    PartsSummary,
    Pattern,
    PatternError,
    Polygon,
    SaveSummary,
    Sphere,
    Stats,
    Template,
    Vec3,
    VersionError,
    World,
    WorldSummary,
    __version__,
    block_id,
    block_info,
    block_name,
    find_blocks,
    from_model,
    load,
    mix,
    versions,
)
from . import layout, noise
from ._template import template


def guide():
    """The guide for agents (AGENTS.md) as text: the build, look, check, correct
    loop, the rules that make builds right the first time and the API cheat sheet."""
    from pathlib import Path

    return Path(__file__).with_name("AGENTS.md").read_text(encoding="utf-8")

__all__ = [
    "Block",
    "BlockError",
    "Box",
    "CanteraError",
    "CanteraWarning",
    "CheckReport",
    "Cylinder",
    "Ellipsoid",
    "EmptyWorldError",
    "Image",
    "Issue",
    "PartInfo",
    "PartsSummary",
    "Pattern",
    "PatternError",
    "Polygon",
    "SaveSummary",
    "Sphere",
    "Stats",
    "Template",
    "Vec3",
    "VersionError",
    "World",
    "WorldSummary",
    "__version__",
    "block_id",
    "block_info",
    "block_name",
    "find_blocks",
    "from_model",
    "guide",
    "layout",
    "load",
    "mix",
    "noise",
    "template",
    "versions",
]
