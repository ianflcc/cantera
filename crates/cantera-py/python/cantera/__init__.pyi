"""Build huge Minecraft structures from Python.

>>> import cantera as c
>>> w = c.World()
>>> w.box((0, 0, 0), (9, 0, 9), "stone")
>>> w.sphere((5, 6, 5), 4, c.mix({"glass": 3, "air": 1}, seed=1))
>>> w.save("build.litematic")

How to build well
-----------------
* Python gives the orders, Rust does the work. One ``box``/``fill``/``sphere``/
  ``cylinder``/``replace`` call can place millions of blocks in milliseconds;
  a Python ``for`` loop over single blocks is hundreds of times slower. Use
  ``set_many`` when you really have a list of single blocks.
* Empty space costs nothing: only what you build uses memory.
* Coordinates are block positions: x east, y up, z south. Any integer,
  negative ones too. Wherever a position is expected, a tuple ``(x, y, z)``,
  a list or a ``Vec3`` works.
* Wherever a block is expected, a name works: ``"stone"``,
  ``"minecraft:oak_stairs[facing=east,half=top]"``. A wrong name raises
  ``BlockError`` that names the closest valid block.
* Wherever a pattern is expected you can pass a block or ``mix(...)``.
* Later calls overwrite earlier ones, block by block. Fill the big shapes
  first, then carve with ``"air"``, then add details.
* Two corners always include both corners: ``box((0,0,0), (9,0,9), ...)`` is
  10 x 1 x 10 blocks.
* Same seed, same result: ``mix`` is deterministic.
* Look at what you built: ``w.render("shot.png")`` draws it (isometric by
  default) and ``w.render("top.png", view="top", grid=True)`` gives a map with
  coordinates, so you can find what to fix. Build, render, look, correct.

Errors
------
Every error says which call failed and why. ``CanteraError`` (a
``ValueError``) is the base class; ``BlockError`` means a bad block name or
state, ``PatternError`` a bad mix, ``VersionError`` an unknown Minecraft
version and ``EmptyWorldError`` that there was nothing to save. A wrong
argument type raises ``TypeError``, a wrong value ``ValueError``.
"""

from os import PathLike
from typing import Any, Dict, Iterable, Iterator, List, Mapping, Optional, Sequence, Tuple, Union, overload

__version__: str

Coord = Union["Vec3", Sequence[int]]
"""A block position: ``Vec3`` or three integers ``(x, y, z)``."""
BlockLike = Union[str, "Block"]
"""A block: its name (``"stone"``) or a ``Block``."""
PatternLike = Union[str, "Block", "Pattern"]
"""What to fill with: a block name, a ``Block`` or ``mix(...)``."""
RegionLike = Union["Box", Tuple[Coord, Coord], Tuple[range, range, range]]
"""A box: ``Box``, two corners (both included) or three ``range``s (end excluded)."""
ShapeLike = Union["Box", "Sphere", "Ellipsoid", "Cylinder", "Polygon", Tuple[Coord, Coord]]
"""Anything that can be filled: a shape, or two corners meaning a box."""

class CanteraError(ValueError):
    """Base class of every error cantera raises on purpose."""

class BlockError(CanteraError):
    """A block name or block state that does not exist.

    The message names the closest valid block when there is one:
    ``invalid block "stone_brick": unknown block; did you mean minecraft:stone_bricks?``
    """

class PatternError(CanteraError):
    """A pattern (mix) that cannot be built, e.g. every weight is 0."""

class VersionError(CanteraError):
    """A Minecraft version cantera does not know. The message lists the known ones."""

class EmptyWorldError(CanteraError):
    """There is nothing to save: the world (or the region) has no blocks."""

class CanteraWarning(UserWarning):
    """Something may not work in the target version, e.g. a block newer than it."""

class Vec3:
    """A block position or offset: three integers, with arithmetic.

    >>> Vec3(1, 2, 3) + (1, 0, 0)
    Vec3(2, 2, 3)

    Tuples work everywhere a ``Vec3`` does; use it for ``a + b``, ``a - b`` and ``a * 2``.
    """

    x: int
    y: int
    z: int
    def __init__(self, x: int, y: int, z: int) -> None: ...
    def to_tuple(self) -> Tuple[int, int, int]:
        """The position as a plain ``(x, y, z)`` tuple."""
    def __len__(self) -> int: ...
    def __getitem__(self, i: int) -> int: ...
    def __iter__(self) -> Iterator[int]: ...
    def __add__(self, other: Coord) -> Vec3: ...
    def __radd__(self, other: Coord) -> Vec3: ...
    def __sub__(self, other: Coord) -> Vec3: ...
    def __rsub__(self, other: Coord) -> Vec3: ...
    def __mul__(self, k: int) -> Vec3: ...
    def __rmul__(self, k: int) -> Vec3: ...
    def __neg__(self) -> Vec3: ...
    def __hash__(self) -> int: ...

class Box:
    """An axis-aligned box of blocks, both corners included.

    >>> b = Box((0, 0, 0), (9, 4, 9))
    >>> b.size, b.volume
    (Vec3(10, 5, 10), 500)

    Wherever a box is expected you can also pass ``((x1, y1, z1), (x2, y2, z2))``
    or ``(range(0, 10), range(0, 5), range(0, 10))`` (ranges exclude their end,
    like Python).
    """

    min: Vec3
    """Lowest corner."""
    max: Vec3
    """Highest corner (included)."""
    size: Vec3
    """Blocks along x, y and z."""
    volume: int
    """Number of blocks inside."""
    def __init__(self, a: Coord, b: Coord) -> None:
        """The box between two opposite corners, in any order."""
    @staticmethod
    def from_size(origin: Coord, size: Coord) -> Box:
        """The box of ``size`` blocks whose lowest corner is ``origin``."""
    def contains(self, p: Coord) -> bool:
        """``True`` when block ``p`` is inside (``p in box`` works too)."""
    def intersect(self, other: RegionLike) -> Optional[Box]:
        """The part both boxes share, or ``None``."""
    def union(self, other: RegionLike) -> Box:
        """The smallest box holding both."""
    def expand(self, n: int) -> Box:
        """The box grown by ``n`` blocks on every side (shrunk when negative)."""
    def shifted(self, offset: Coord) -> Box:
        """The box moved by ``offset``."""
    def __contains__(self, p: Coord) -> bool: ...
    def __hash__(self) -> int: ...

class Block:
    """A Minecraft block state such as ``oak_stairs[facing=north,half=bottom]``.

    >>> Block("oak_stairs", facing="north", half="bottom")
    Block('minecraft:oak_stairs[facing=north,half=bottom]')
    >>> Block("lantern", hanging=True).name
    'minecraft:lantern[hanging=true]'

    Anywhere a block is expected a plain string works and is checked the same
    way. Unknown names raise ``BlockError`` with a suggestion. Use
    ``find_blocks`` to look names up and ``block_info`` to see the state
    values a block accepts.
    """

    name: str
    """Full canonical name: ``minecraft:oak_stairs[facing=north,half=bottom]``."""
    id: str
    """Name without state: ``minecraft:oak_stairs``."""
    properties: Dict[str, str]
    """The state values this block has."""
    is_air: bool
    """``True`` for air, cave air and void air."""
    def __init__(self, name: str, **props: Union[str, bool, int]) -> None:
        """``props`` are state values; ``True`` becomes ``"true"``."""
    def with_state(self, **props: Union[str, bool, int]) -> Block:
        """The same block with some state values changed.

        >>> Block("oak_stairs", facing="north").with_state(facing="south").name
        'minecraft:oak_stairs[facing=south]'
        """
    def __hash__(self) -> int: ...

class Pattern:
    """A seeded, weighted mix of blocks. Make one with ``mix``.

    Each block position picks its block from a hash of the position and the
    seed, so the same seed always builds the same thing, in any order.
    """

    def at(self, pos: Coord) -> Block:
        """The block this pattern puts at ``pos``."""

def guide() -> str:
    """The guide for agents (AGENTS.md) as text: the build, look, check, correct
    loop, the rules that make builds right the first time and the API cheat sheet.
    ``python -m cantera`` prints it too."""

class Issue:
    """One problem found by ``World.check()``."""

    kind: str
    """``"unsupported"``, ``"broken_door"``, ``"broken_bed"``, ``"broken_plant"``,
    ``"loose_fluid"``, ``"falling_block"``, ``"blocked_access"`` (only with
    ``gameplay=True``), ``"floating"`` or ``"too_new"``."""
    pos: Optional[Tuple[int, int, int]]
    """Where it is: the block itself, or for ``"floating"`` the lowest corner of the loose group."""
    block: Optional[str]
    """The block there, with its state."""
    message: str
    """A sentence saying what is wrong and where."""

class CheckReport:
    """The result of ``World.check()``: ``report.ok``, ``report.issues`` and ``print(report)``.

    >>> report = w.check()
    >>> if not report.ok:
    ...     for issue in report.issues:
    ...         print(issue.kind, issue.pos, issue.message)
    """

    ok: bool
    """``True`` when nothing was found (skipped checks are in ``notes``)."""
    issues: List[Issue]
    """The problems found, sorted by kind and position; at most ``limit`` of each kind."""
    totals: Dict[str, int]
    """How many problems there are of each kind, all of them: ``{"unsupported": 3}``."""
    notes: List[str]
    """Checks that were skipped and why."""
    def __len__(self) -> int: ...
    def __iter__(self) -> Iterator[Issue]: ...

def mix(blocks: Union[Mapping[BlockLike, int], Iterable[Union[BlockLike, Tuple[BlockLike, int]]]], seed: int = 0) -> Pattern:
    """A weighted random mix of blocks.

    ``blocks`` is a list of names (equal weights), a list of ``(block, weight)``
    pairs or a dict ``{block: weight}``. Weights are whole numbers; entries
    with weight 0 are dropped and at least one must remain.

    >>> mix({"stone_bricks": 6, "mossy_stone_bricks": 2, "cracked_stone_bricks": 2}, seed=7)
    >>> mix(["stone", "cobblestone", "andesite"])
    >>> mix({"glass": 1, "air": 1})   # half of the blocks become holes
    """

class Sphere:
    """A ball: every block whose center is within ``radius`` of the center of block ``center``.

    >>> w.fill(Sphere((0, 10, 0), 8), "stone")
    """

    bounds: Box
    """The box that contains the shape."""
    def __init__(self, center: Coord, radius: float) -> None: ...

class Ellipsoid:
    """A stretched ball with a radius per axis.

    ``center`` is a block position (fractions allowed, so a dome over an even
    width can sit between two blocks) and ``radii`` are ``(rx, ry, rz)``.
    """

    bounds: Box
    """The box that contains the shape."""
    def __init__(self, center: Sequence[float], radii: Sequence[float]) -> None: ...
    @staticmethod
    def fit(region: RegionLike) -> Ellipsoid:
        """The largest ellipsoid that fits inside ``region``."""

class Cylinder:
    """A round column along an axis.

    It starts at block ``base`` and is ``length`` blocks long along ``axis``
    (``"x"``, ``"y"`` or ``"z"``); a negative ``length`` goes the other way.

    >>> w.fill(Cylinder((0, 0, 0), 4.5, 30), "stone_bricks")   # a tower
    """

    bounds: Box
    """The box that contains the shape."""
    def __init__(self, base: Coord, radius: float, length: int, axis: str = "y") -> None: ...

class Polygon:
    """A flat polygon extruded up: ``(x, z)`` corners from ``y0`` to ``y1`` (both included).

    The corners can be in any winding order and the polygon may be concave.
    They are block-*corner* coordinates, so ``[(0, 0), (4, 0), (4, 4), (0, 4)]``
    covers blocks 0 to 3 on both axes.
    """

    bounds: Box
    """The box that contains the shape."""
    def __init__(self, points: Iterable[Sequence[int]], y0: int, y1: Optional[int] = None) -> None: ...

class Stats:
    """What ``World.stats()`` reports."""

    bounds: Optional[Box]
    """Box around every block, or ``None`` when the world is empty."""
    blocks: int
    """Non-air blocks."""
    kinds: int
    """Different block states in use."""
    sections: int
    """16x16x16 sections that exist in memory."""
    memory_bytes: int
    """Heap memory used, in bytes (an estimate)."""

class SaveSummary:
    """What ``World.save()`` wrote."""

    path: str
    """The file written."""
    region: Box
    """The region saved."""
    blocks: int
    """Non-air blocks in the file."""
    counts: List[Tuple[str, int]]
    """``[(block name, count), ...]``, most used first."""
    warnings: List[str]
    """Problems that did not stop the save (also issued as ``CanteraWarning``)."""
    version: str
    """Minecraft version the file was written for."""

class WorldSummary:
    """What ``World.save_world()`` wrote."""

    folder: str
    """Target world folder."""
    regions: int
    """Number of ``.mca`` region files written."""
    chunks: int
    """Number of chunks written."""
    blocks: int
    """Non-air blocks written inside Minecraft's build height (-64..=319)."""
    created: bool
    """``True`` when ``level.dat`` was created (new world)."""
    backup: Optional[str]
    """Folder containing backups of modified ``.mca`` files, if any."""
    warnings: List[str]
    """Problems that did not stop the save (also issued as ``CanteraWarning``)."""
    version: str
    """Minecraft version the world was written for."""

class PartInfo:
    """One ``.litematic`` tile written by ``World.save_parts()``."""

    path: str
    """File path of this part."""
    region: Box
    """World coordinates covered by this part."""
    blocks: int
    """Non-air blocks in this part."""

class PartsSummary:
    """What ``World.save_parts()`` wrote."""

    folder: str
    """Output folder."""
    parts: List[PartInfo]
    """Metadata for each non-empty ``.litematic`` part written."""
    files: List[str]
    """File paths of all parts written."""
    blocks: int
    """Total non-air blocks across all parts."""
    version: str
    """Minecraft version the files were written for."""

class Image:
    """A rendered picture, made by ``World.render()``."""

    width: int
    """Width in pixels."""
    height: int
    """Height in pixels."""
    backend: str
    """``"gpu"`` or ``"cpu"``: which engine drew it."""
    path: Optional[str]
    """The PNG file it was saved to, or ``None``."""
    quads: int
    """Rectangles drawn (faces merged); a rough measure of the scene's size."""
    def pixel(self, x: int, y: int) -> Tuple[int, int, int, int]:
        """The ``(r, g, b, a)`` of a pixel; row 0 is the top."""
    def png(self) -> bytes:
        """The picture as PNG bytes."""
    def rgba(self) -> bytes:
        """Raw pixels: ``width * height * 4`` bytes, RGBA, row 0 first."""
    def save(self, path: Union[str, PathLike[str]]) -> None:
        """Writes the picture as a PNG file."""

class Template:
    """A region of blocks with an anchor point, pasted with ``World.paste``.

    Get one from ``World.copy(region)``, ``load(path)``, ``from_model(path)``
    or ``template(script)``.
    """

    bounds: Box
    """The box it covers in its own coordinates (air inside counts)."""
    anchor: Vec3
    """The point that lands on the paste position."""
    size: Vec3
    """Width, height and depth of the box."""
    def with_anchor(self, anchor: Coord) -> Template:
        """The same blocks with another anchor."""
    def __len__(self) -> int:
        """Number of non-air blocks."""

class World:
    """A Minecraft build of any size.

    Only the parts you touch use memory: an empty sky costs nothing, and a
    filled box of one block costs a few bytes per 16x16x16 section. Every
    operation that does real work runs in parallel and releases the GIL.

    >>> w = World()
    >>> w.box((0, 0, 0), (19, 0, 19), "grass_block")
    >>> w.box((2, 1, 2), (17, 8, 17), "stone_bricks", hollow=True)
    >>> w.save("house.litematic")

    A ``World`` is not thread-safe: while one thread edits it, any other call
    on it from another thread raises ``RuntimeError`` ("Already mutably
    borrowed", or "Already borrowed" when the edit comes second). Use one
    world per thread, or ``copy`` it.
    """

    version: str
    """Minecraft version ``save`` writes for by default, like ``"1.21.11"``."""
    bounds: Optional[Box]
    """The box around everything built, or ``None`` for an empty world."""
    def __init__(self, version: Optional[str] = None) -> None:
        """A new empty world for ``version`` (default: the newest, or the one
        ``cantera run --mc-version`` set). See ``versions()``."""
    def get(self, pos: Coord) -> Block:
        """The block at ``pos``; air where nothing was built."""
    def set(self, pos: Coord, block: BlockLike) -> None:
        """Puts one block at ``pos``.

        For more than a handful of blocks use ``fill``, the shape methods or
        ``set_many``: they do the work in Rust.
        """
    def set_many(self, cells: Iterable[Tuple[Coord, BlockLike]]) -> None:
        """Puts many blocks at once: ``cells`` is an iterable of ``(pos, block)``.

        When a position appears twice the later one wins. Much faster than
        calling ``set`` in a loop.
        """
    def fill(self, shape: ShapeLike, pattern: PatternLike, hollow: bool = False) -> None:
        """Fills ``shape`` with ``pattern``.

        ``shape`` is a ``Box``, ``Sphere``, ``Ellipsoid``, ``Cylinder`` or
        ``Polygon``, or two corners ``((x1, y1, z1), (x2, y2, z2))`` (both
        included). With ``hollow=True`` a box gets only its six faces and keeps
        whatever is inside.

        >>> w.fill(((0, 0, 0), (9, 0, 9)), "stone")
        >>> w.fill(Sphere((5, 5, 5), 4), mix({"glass": 1, "air": 1}))
        """
    def box(self, a: Coord, b: Coord, pattern: PatternLike, hollow: bool = False) -> None:
        """A box between corners ``a`` and ``b`` (both included), solid or ``hollow``.

        >>> w.box((0, 0, 0), (9, 4, 9), "oak_planks", hollow=True)  # a 10x5x10 room shell
        """
    def sphere(self, center: Coord, radius: float, pattern: PatternLike) -> None:
        """A ball of ``radius`` blocks around the block at ``center``."""
    def ellipsoid(self, center: Sequence[float], radii: Sequence[float], pattern: PatternLike) -> None:
        """A stretched ball: ``radii`` is ``(rx, ry, rz)``; ``center`` is a block
        position (fractions allowed)."""
    def cylinder(self, base: Coord, radius: float, length: int, pattern: PatternLike, axis: str = "y") -> None:
        """A round column from block ``base``, ``length`` blocks long along
        ``axis`` (``"x"``, ``"y"`` or ``"z"``; negative ``length`` goes the other way).

        >>> w.cylinder((0, 0, 0), 4.5, 30, "stone_bricks")        # a tower
        >>> w.cylinder((0, 5, 0), 3, 20, "air", axis="x")         # a tunnel through it
        """
    def polygon(self, points: Iterable[Sequence[int]], y0: int, y1: int, pattern: PatternLike) -> None:
        """A flat polygon of ``(x, z)`` corners extruded from ``y0`` to ``y1`` (both
        included). See ``Polygon``."""
    def line(self, a: Coord, b: Coord, pattern: PatternLike) -> None:
        """A straight line of blocks from ``a`` to ``b``, both included."""
    def weather(
        self,
        region: Optional[RegionLike] = None,
        snow_above: Optional[int] = None,
        moss_near_water: Optional[int] = None,
        wear: float = 0.0,
        seed: int = 0,
    ) -> int:
        """Weathers ``region`` (default: the whole build) by exposure and returns
        how many blocks changed or were added. ``snow_above=y`` lays snow on the
        tops the sky sees at ``y`` or higher (never under an overhang);
        ``moss_near_water=n`` turns stone bricks and cobblestone (and their
        stairs, slabs and walls) within ``n`` blocks (at most 32) of water mossy;
        ``wear`` (0 to 1) is the chance that an exposed edge of stone, deepslate,
        nether or blackstone bricks cracks. The same ``seed`` gives the same
        result. Each block changes at most once.

        >>> w.weather(snow_above=80, moss_near_water=6, wear=0.15, seed=3)
        """
    def sign(self, pos: Coord, lines: Sequence[str], block: str = "oak_sign[rotation=0]",
             glow: bool = False, color: str = "black") -> None:
        """A sign with up to 4 ``lines`` of at most 15 characters. ``block`` is any
        sign block (``"oak_wall_sign[facing=north]"``, ``"oak_hanging_sign"``...);
        a block that is not a sign raises ``ValueError``. The text goes away if
        another block replaces the sign.

        >>> w.sign((3, 1, 0), ["Panadería", "Doña Rosa"], block="oak_wall_sign[facing=south]")
        """
    def chest(self, pos: Coord, items: Sequence[Sequence[Union[str, int]]] = (),
              facing: str = "north") -> None:
        """A chest holding ``items``: ``(item, count)`` pairs take the slots in
        order, ``(item, count, slot)`` choose them (0 to 26, counts 1 to 64).

        >>> w.chest((2, 1, 2), [("bread", 12), ("minecraft:diamond", 3, 13)], facing="west")
        """
    def barrel(self, pos: Coord, items: Sequence[Sequence[Union[str, int]]] = ()) -> None:
        """A barrel holding ``items`` (same forms as :meth:`chest`)."""
    def banner(self, pos: Coord, color: str, patterns: Sequence[Tuple[str, str]] = (),
               rotation: int = 0) -> None:
        """A standing banner of ``color`` with ``(pattern, color)`` layers, bottom
        first, such as ``("stripe_top", "red")`` or ``("creeper", "black")``.
        ``rotation`` is 0 to 15."""
    def entity_count(self) -> int:
        """How many blocks carry a block entity (sign text, chest contents...)."""
    def dome(self, center: Coord, radius: float, pattern: PatternLike, hollow: bool = False) -> None:
        """The upper half (``y >= center.y``) of a ball of ``radius`` blocks.
        ``hollow=True`` keeps a one-block shell, open below.

        >>> w.dome((10, 12, 10), 8, "glass", hollow=True)
        """
    def torus(self, center: Coord, major: float, minor: float, pattern: PatternLike, axis: str = "y") -> None:
        """A ring: the blocks within ``minor`` of the circle of radius ``major``
        around ``center``; it lies flat for ``axis="y"``."""
    def roof(self, footprint: Any, kind: str = "gable", *, stairs: str, slab: str, full: Optional[str] = None) -> Box:
        """A roof over ``footprint`` (a box; its lowest ``y`` is the eave level)
        of oriented ``stairs`` and ``slab``, one block higher per step, with the
        stair corners already joined. ``kind`` is ``"gable"`` (ridge along the
        longer side; an odd width ends in a slab ridge), ``"hip"`` or ``"cone"``.
        ``full`` closes the gable ends with that block. Returns the box it fills.

        >>> w.roof(((0, 5, 0), (8, 5, 6)), stairs="oak_stairs", slab="oak_slab")
        """
    def arch(self, a: Coord, b: Coord, rise: int, thickness: int, pattern: PatternLike) -> None:
        """An arch between the pillar blocks ``a`` and ``b`` (same ``y``): a half
        ellipse ``rise`` blocks tall and ``thickness`` thick, one block deep.
        ``rise=0`` is a flat lintel."""
    def sweep(self, points: Iterable[Sequence[float]], radius: float, pattern: PatternLike,
              curve: str = "catmull_rom", spacing: float = 1.0) -> None:
        """A tube of ``radius`` blocks (at most 32) along a curve through
        ``points``. ``curve`` is ``"catmull_rom"`` (passes through every point),
        ``"bezier"`` (3n+1 points) or ``"polyline"``.

        >>> w.sweep([(0, 5, 0), (10, 9, 4), (20, 5, 0)], 1.5, "stone_bricks")  # a curved bridge
        """
    def replace(self, old: BlockLike, new: PatternLike, shape: Optional[ShapeLike] = None) -> None:
        """Inside ``shape`` (every block built so far when ``None``), every
        ``old`` block becomes ``new``, which can be a mix.

        >>> w.replace("stone_bricks", mix({"stone_bricks": 5, "mossy_stone_bricks": 1}, seed=3))
        """
    def clear(self, shape: Optional[ShapeLike] = None) -> None:
        """Turns the blocks of ``shape`` into air; with no shape, empties the whole world."""
    @overload
    def copy(self) -> World:
        """A copy of the whole world that shares memory with it until either is edited."""
    @overload
    def copy(self, region: RegionLike, anchor: Optional[Coord] = None) -> Template:
        """The blocks of ``region`` (air included) as a ``Template``.

        ``anchor`` is a world position that lands on the paste position; it
        defaults to the region's lowest corner. Sections wholly inside the
        region are shared, not copied.
        """
    def paste(
        self,
        template: Union[Template, World],
        at: Optional[Coord] = None,
        rotate: int = 0,
        mirror: Optional[str] = None,
        mode: str = "replace",
    ) -> Box:
        """Puts a ``Template`` (or another ``World``) here so its anchor lands
        on ``at`` (default ``(0, 0, 0)``); returns the ``Box`` it covers.

        ``rotate`` is 0, 90, 180 or 270 degrees clockwise seen from above;
        ``mirror`` is ``"x"``, ``"z"`` or ``"xz"`` and happens first. Block
        states turn too: stairs, doors, logs, fences, signs, rails, chests and
        similar blocks keep facing the right way.

        ``mode``: ``"replace"`` overwrites everything in the template's box,
        air included; ``"ignore_air"`` writes only its solid blocks;
        ``"only_air"`` writes its blocks only where this world is empty.

        Pasting the same template at multiples of 16 blocks into empty space
        shares memory instead of copying, so a hundred identical houses cost
        about one.

        >>> house = w.copy(((0, 0, 0), (9, 5, 9)))
        >>> for i in range(10):
        ...     w2.paste(house, (i * 16, 0, 0), rotate=90 * (i % 4))
        """
    def compact(self) -> None:
        """Frees memory held by sections that are all air or hold stale palette entries."""
    def count(self, block: Optional[BlockLike] = None, region: Optional[RegionLike] = None) -> int:
        """How many blocks of ``block`` there are (all non-air blocks if omitted).
        With ``region`` only that part is counted."""
    def terrain(
        self,
        heights: Any,
        top: Union[PatternLike, Any, None] = None,
        fill: Union[PatternLike, Any, None] = None,
        depth: int = 3,
        deep: Union[PatternLike, Any, None] = None,
        origin: Tuple[int, int] = (0, 0),
        bottom: int = 0,
    ) -> None:
        """Turns a heightmap into ground (needs numpy).

        ``heights`` is a 2D array ``[x][z]`` (rounded to whole blocks): the
        ``y`` of the surface block of every column. That block is ``top``
        (default ``grass_block``), the ``depth`` blocks under it are ``fill``
        (``dirt``) and everything below down to ``bottom`` is ``deep``
        (``stone``). Each can be a block, a ``mix(...)`` or a 2D array of
        block ids shaped like ``heights`` (a biome map). ``origin`` is the
        ``(x, z)`` of ``heights[0][0]``. Only cells from ``bottom`` up to the
        surface are written; what is above stays.

        >>> w.terrain(noise.heightmap(2000, seed=7), top="grass_block")
        >>> sand = block_id("sand"); grass = block_id("grass_block")
        >>> w.terrain(h, top=np.where(h < 62, sand, grass))   # beaches below the sea
        """
    def fill_air(self, shape: ShapeLike, pattern: PatternLike) -> None:
        """Like ``fill``, but only air cells change: water into a valley,
        snow into the gaps."""
    def to_array(self, region: RegionLike) -> Any:
        """The ids of a region as a numpy ``uint32`` array ``[x][y][z]`` (0 is
        air; see ``block_id``). It is a copy: editing it does not change the
        world; write it back with ``from_array``.

        >>> a = w.to_array(w.bounds)
        >>> a[a == block_id("stone")] = block_id("deepslate")
        >>> w.from_array(a, origin=w.bounds.min)
        """
    def from_array(self, array: Any, origin: Optional[Coord] = None, skip_air: bool = False) -> None:
        """Writes a 3D array of block ids ``[x][y][z]`` with its first cell at
        ``origin`` (default ``(0, 0, 0)``). With ``skip_air=True`` the zeros
        leave the world as it is."""
    def heightmap(self, region: Optional[RegionLike] = None, ignore: Optional[Iterable[BlockLike]] = None, missing: int = -2147483648) -> Any:
        """The ``y`` of the highest block of every column of ``region``
        (default: the whole build), as an ``[x][z]`` numpy ``int32`` array.
        Columns with nothing are ``missing``. ``ignore`` lists blocks to see
        through (``["oak_leaves", "oak_log"]``); air always is."""
    def highest(self, x: int, z: int, ignore: Optional[Iterable[BlockLike]] = None) -> Optional[int]:
        """The ``y`` of the highest block at ``(x, z)``, or ``None`` for an
        empty column. ``ignore`` as in ``heightmap``."""
    def surface(self, x: Union[int, Tuple[int, int]], z: Optional[int] = None, ignore: Optional[Iterable[BlockLike]] = None) -> Optional[Tuple[int, int, int]]:
        """The position just above the ground at ``(x, z)``: ``(x, highest + 1,
        z)``, where something can stand; ``None`` for an empty column. Both
        ``surface(x, z)`` and ``surface((x, z))`` work, so
        ``w.paste(house, w.surface(lot))`` is a complete line."""
    def where(self, block: BlockLike, region: Optional[RegionLike] = None) -> Any:
        """Where a block is: an ``(N, 3)`` numpy array of positions, sorted.
        Looks in ``region`` (default: the whole build)."""
    def exposed(self, region: Optional[RegionLike] = None) -> Any:
        """The visible shell of the build: an ``(N, 3)`` numpy array with every
        block of ``region`` (default: all) that touches air."""
    def smooth(self, region: Optional[RegionLike] = None, iterations: int = 1, ignore: Optional[Iterable[BlockLike]] = None) -> None:
        """Blurs the ground of ``region`` (default: all) ``iterations`` times,
        so hills lose their jagged steps. The surface block stays on top."""
    def erode(self, region: Optional[RegionLike] = None, iterations: int = 10, talus: float = 1.0, ignore: Optional[Iterable[BlockLike]] = None) -> None:
        """Thermal erosion: ground steeper than ``talus`` blocks per step
        slides down into its lower neighbours, ``iterations`` times."""
    def overlay(self, block: PatternLike, region: Optional[RegionLike] = None, depth: int = 1, ignore: Optional[Iterable[BlockLike]] = None) -> None:
        """Replaces the top ``depth`` blocks of the ground of ``region``
        (default: all) with ``block``: grass over dirt, snow over stone."""
    def scatter(self, spacing: float, region: Optional[RegionLike] = None, seed: int = 0, ignore: Optional[Iterable[BlockLike]] = None) -> Any:
        """Evenly spread random points on the ground (Poisson disk): no two
        closer than ``spacing`` blocks. An ``(N, 3)`` numpy array of positions
        just above the surface, ready for ``paste_many``. The same ``seed``
        gives the same points.

        >>> w.paste_many(tree, w.scatter(12, seed=1), rotate="random")
        """
    def road(
        self,
        points: Any,
        width: int = 3,
        block: PatternLike = "stone_bricks",
        y: Optional[int] = None,
        ignore: Optional[Iterable[BlockLike]] = None,
        *,
        max_slope: Optional[float] = None,
        bridge: bool = False,
        slab: Optional[PatternLike] = None,
        max_cut: int = 2,
    ) -> None:
        """Lays a road along ``points`` (``(x, z)`` pairs), ``width`` blocks
        wide. It follows the ground and replaces its top block, or is flat at
        ``y``.

        With ``max_slope`` the road finds its own way between consecutive
        points (A*): it rises at most ``max_slope`` blocks per block (``1``
        allows one-block steps), puts ``slab`` before one-block rises, digs up
        to ``max_cut`` blocks (0 to 8) into hills and, with ``bridge=True``,
        decks over water. When no way exists under those rules it raises a
        ``ValueError`` instead of drawing a straight line.

        >>> w.road([(2, 10), (80, 40)], 3, "gravel", max_slope=1, slab="stone_slab", bridge=True)
        """
    def paste_many(
        self,
        template: Union[Template, World],
        points: Any,
        rotate: Union[int, str, Sequence[int], None] = None,
        mirror: Optional[str] = None,
        seed: int = 0,
        mode: str = "replace",
    ) -> int:
        """``paste`` at many places in one call: ``points`` is an ``(N, 3)``
        array or list of positions (what ``scatter`` returns). ``rotate`` is
        0/90/180/270, ``"random"`` (each copy turns by a quarter chosen from
        ``seed``) or one angle per point; ``mirror`` is ``None``, ``"x"``,
        ``"z"``, ``"xz"`` or ``"random"``. Returns how many copies were pasted."""
    def check(
        self,
        region: Optional[RegionLike] = None,
        *,
        floating: bool = True,
        ground: Optional[int] = None,
        gameplay: bool = False,
        limit: int = 50,
    ) -> CheckReport:
        """Looks for the mistakes that look fine in a render but break in the game,
        with exact coordinates: torches, plants, carpets, rails, signs and ladders
        with nothing to hold them, door halves and beds that are incomplete, tall
        plants missing a half, water or lava that can flow out, groups of blocks
        that do not touch the ground layer (``floating``; ``ground`` is that
        layer's ``y``, default the lowest block) and blocks that do not exist in
        the world's Minecraft version. Sand, gravel, concrete powder, anvils and
        dragon eggs over nothing, and scaffolding more than 6 blocks from a
        supported column, are ``"falling_block"``. With ``gameplay=True`` it also
        reports ``"blocked_access"``: doors with a solid block in front or behind
        and stairs with less than 2 blocks of headroom.

        Looks in ``region`` (default: the whole build); ``limit`` caps how many of
        each kind are listed (the totals still count all).

        >>> report = w.check()
        >>> print(report)            # "check: nothing found" or each problem with (x, y, z)
        """
    def describe(self, region: Optional[RegionLike] = None, top: int = 8) -> str:
        """A plain-text summary of ``region`` (default: the whole build) for
        reasoning without a picture: size, how full the box is, the ``top`` main
        blocks and what each band of heights is made of."""
    def slice_text(
        self,
        y: Optional[int] = None,
        *,
        x: Optional[int] = None,
        z: Optional[int] = None,
        region: Optional[RegionLike] = None,
    ) -> str:
        """One plane of the build as text, to check walls, doors and stairs to the
        block without a picture. ``y=`` is a floor plan (north up, east right),
        ``z=`` and ``x=`` are elevations (sky up). Give exactly one. Each block is
        one character (``.`` is air) with exact coordinates on the edges and a
        ``Legend:`` at the bottom; the same build always prints the same text.
        ``region`` limits it; a side may be at most 128 blocks.

        >>> print(w.slice_text(y=1))
        """
    def connect(self, region: Optional[RegionLike] = None) -> int:
        """Rewrites the connection state of every fence, wall, glass pane, iron bar
        and stair from its neighbours: fence arms (``north=true``), wall arms and
        posts (``east=low``, ``up=false``), pane arms and stair corners
        (``shape=inner_left``...). Call it after placing roofs, enclosures or
        windows. Looks in ``region`` (default: the whole build) and returns how
        many blocks changed; a second call returns 0.

        >>> w.connect()
        0
        """
    def fingerprint(self) -> str:
        """A 16-digit hex hash of every block and where it is. The same build always
        has the same fingerprint, in any process, however it was made: compare two
        to know if a change altered anything."""
    def apply_edits(self, path: Union[str, PathLike[str]]) -> List[str]:
        """Lays the hand edits the GUI saved next to a script (a ``*.edits.json``)
        over this world, so ``cantera run`` builds what the GUI shows. Later
        entries win. Returns the block names the file uses that are not blocks;
        those entries are skipped."""
    @overload
    def materials(self) -> List[Tuple[str, int]]: ...
    @overload
    def materials(self, format: str, stacks: bool = True) -> str: ...
    def materials(self, format=None, stacks=True):
        """The bill of materials: ``[(name, count), ...]``, most used first.

        With ``format`` (``"text"``, ``"md"`` or ``"csv"``) it is a string
        instead: blocks fold into the items they cost (states dropped, door
        halves and bed heads counted once, double slabs twice), and with
        ``stacks=True`` each line also gives its stacks and shulker boxes
        (27 stacks each; signs and banners stack to 16, beds to 1). Empty
        builds give just the header.

        >>> print(w.materials("md"))
        """
    def stats(self) -> Stats:
        """Size and memory of the build."""
    def save(self, path: Union[str, PathLike[str], None] = None, version: Optional[str] = None, region: Optional[RegionLike] = None) -> SaveSummary:
        """Writes the build to a ``.litematic`` or ``.schem`` file (the extension
        picks the format) and returns a ``SaveSummary``.

        ``path`` may be left out when the script runs under
        ``cantera run script.py -o out.litematic``. ``version`` overrides the
        world's Minecraft version; ``region`` saves only that part instead of
        everything. An existing file is replaced, and only once the new one is
        complete. Problems that do not stop the save (a block newer than the
        version, a build taller than the world) are issued as
        ``CanteraWarning`` and listed in ``SaveSummary.warnings``.

        Under ``cantera-gui`` a ``save()`` without ``path`` writes nothing and
        shows the world in the viewer instead (``SaveSummary.path`` is
        ``"<gui>"``).

        Raises ``EmptyWorldError`` when there is nothing to save.
        """
    def save_world(
        self,
        folder: Union[str, PathLike[str], None] = None,
        *,
        version: Optional[str] = None,
        y_offset: int = 0,
        biome: str = "minecraft:plains",
        backup: bool = True,
        level_name: Optional[str] = None,
    ) -> WorldSummary:
        """Writes the build directly into a Minecraft Java 1.18+ world folder
        (``region/r.<x>.<z>.mca``).

        Creates ``level.dat`` if the folder is not a world yet, leaving lighting
        to be computed by Minecraft on load (``isLightOn = 0``). When writing into
        an existing world, untouched chunks inside modified region files are
        preserved and modified ``.mca`` files are backed up to
        ``region.backup-<timestamp>`` unless ``backup=False``.
        """
    def save_parts(
        self,
        folder: Union[str, PathLike[str]],
        *,
        name: Optional[str] = None,
        max_size: Union[int, Coord, None] = None,
        version: Optional[str] = None,
        region: Optional[RegionLike] = None,
    ) -> PartsSummary:
        """Splits the build into tiles of at most ``max_size`` blocks (default
        ``(256, 384, 256)``; an int ``n`` means ``(n, 384, n)``) and writes each
        non-empty tile as a ``.litematic`` file inside ``folder``.
        """
    def save_nbt_parts(
        self,
        folder: Union[str, PathLike[str]],
        *,
        name: Optional[str] = None,
        tile: int = 48,
        version: Optional[str] = None,
        region: Optional[RegionLike] = None,
    ) -> PartsSummary:
        """Splits the build into vanilla structure files (``.nbt``, loaded by
        structure blocks and datapacks) of at most ``tile`` blocks per side
        (48 is the structure block's limit) inside ``folder``, named
        ``<name>_<x>_<y>_<z>.nbt``; empty tiles are skipped.
        """
    def render(
        self,
        path: Union[str, PathLike[str], None] = None,
        view: str = "iso",
        *,
        angle: Union[int, str, None] = None,
        side: str = "south",
        y: Optional[int] = None,
        size: Optional[Tuple[int, int]] = None,
        region: Optional[RegionLike] = None,
        eye: Optional[Coord] = None,
        target: Optional[Coord] = None,
        fov: float = 60.0,
        grid: bool = False,
        axes: bool = False,
        backend: str = "auto",
        background: Optional[Tuple[int, int, int]] = None,
        supersample: int = 2,
        highlight_issues: Union[bool, CheckReport, Iterable[Issue]] = False,
    ) -> Image:
        """A picture of the build, to see what you made.

        ``view`` picks the camera:

        * ``"iso"``: isometric from a corner; ``angle`` is 0-3 or ``"ne"``,
          ``"se"``, ``"sw"``, ``"nw"``.
        * ``"top"``: straight down with north at the top and east on the right.
        * ``"side"``: horizontal, looking from ``side`` (``"north"``,
          ``"south"``, ``"east"`` or ``"west"``).
        * ``"slice"``: the single layer at height ``y``, seen from above.
        * ``"free"``: a perspective camera at ``eye`` looking at ``target``
          with ``fov`` degrees of view.

        ``region`` frames that part (a ``Box`` or two corners) and draws only
        it, so you can zoom in on a detail. ``grid=True`` writes block
        coordinates on the picture and ``axes=True`` draws x (red), y (green)
        and z (blue) from the lowest corner. ``size`` is ``(width, height)`` in
        pixels (default ``(1024, 768)``); ``supersample`` 1-4 smooths edges.

        ``highlight_issues`` circles the exact blocks that ``check()`` complains
        about, in red (structure and physics), cyan (loose fluid) or amber
        (floating, too new, blocked access), even when a wall hides them.
        ``True`` runs ``check()`` for you; pass a ``CheckReport`` (for example
        ``w.check(gameplay=True)``) or a list of its ``Issue`` objects to mark
        only those. Anything else raises ``TypeError``. It works in every view,
        and in ``"slice"`` marks the issues on that layer.

        With ``path`` (a ``.png``) the file is written; the returned ``Image``
        holds the pixels either way. The GPU is used when there is one;
        otherwise the CPU draws the same picture, only slower
        (``backend="cpu"`` forces it, ``"gpu"`` raises ``RuntimeError`` when
        there is no adapter). Meshes are kept between calls, so re-rendering
        after a small change only redraws what changed.

        Raises ``EmptyWorldError`` when there is nothing in view.
        """
    def __len__(self) -> int:
        """Number of non-air blocks."""

def load(path: Union[str, PathLike[str]], anchor: Optional[Coord] = None) -> Template:
    """Reads a ``.schem``, ``.litematic`` or vanilla ``.nbt`` structure file
    as a ``Template`` whose box is the file's size with its corner at
    ``(0, 0, 0)``. ``anchor`` picks the point that lands on the paste position
    (default that corner).
    """

def from_model(
    path: Union[str, PathLike[str]],
    *,
    size: Optional[int] = None,
    height: Optional[int] = None,
    scale: Optional[float] = None,
    up: Optional[str] = None,
    palette: str = "all",
    solid: bool = False,
    block: Optional[str] = None,
    interior: Optional[str] = None,
    exclude: Optional[Sequence[str]] = None,
    anchor: Optional[Coord] = None,
    slopes: bool = False,
    glass: bool = False,
) -> Template:
    """Converts a 3D model (``.obj``, ``.glb``, ``.gltf``, ``.stl``) into a
    ``Template``, picking blocks by color.

    Give at most one of ``size`` (longest side in blocks), ``height`` or
    ``scale`` (blocks per model unit); the default is ``size=64``.
    ``palette`` is ``"all"``, ``"survival"``, ``"wool"``, ``"concrete"``,
    ``"terracotta"`` or the path of a block list. ``solid=True`` fills the
    inside, ``block`` forces one block everywhere and ``exclude`` removes
    blocks from the palette. ``up`` is ``"y"`` or ``"z"`` (STL defaults to z).
    ``slopes=True`` swaps in slabs and stairs of the matched material where the
    surface is thin or sloped (never more blocks than without); ``glass=True``
    makes stained glass of translucent texture pixels instead of dropping them.

    >>> statue = from_model("statue.glb", height=40)
    >>> w.paste(statue, (100, 0, 100))
    """

def template(path: Union[str, PathLike[str]], *, anchor: Optional[Coord] = None, cache: bool = True, **params: object) -> Template:
    """A ``Template`` made by running the script at ``path``.

    The script builds in a ``World`` called ``w`` (or ``world``), or defines
    ``template`` (a ``Template``), or a function ``build(**params)`` that
    returns a ``World`` or a ``Template``. Keyword arguments reach the script
    as the dict ``params`` and as ``build``'s arguments; ``anchor = (x, y, z)``
    in the script sets the anchor. Results are cached by file, modification
    time and ``params``, so pasting 100 towers runs the script once.
    """

def block_id(block: BlockLike) -> int:
    """The id of a block (any state): the number ``to_array``, ``from_array``
    and block maps use for it. 0 is air.

    >>> block_id("stone") != block_id("dirt")
    True
    """

def block_name(id: int) -> Block:
    """The ``Block`` with this id, the inverse of ``block_id``."""

def find_blocks(query: str, limit: int = 40) -> List[str]:
    """Block names containing ``query``, best matches first.

    >>> find_blocks("stair")[:2]
    ['minecraft:acacia_stairs', 'minecraft:andesite_stairs']
    """

def block_info(name: str) -> Dict[str, object]:
    """What a block is: ``{"id", "added", "properties"}``, where ``properties``
    maps each state property to the values it takes.

    >>> block_info("oak_stairs")["properties"]["half"]
    ['bottom', 'top']
    """

def versions() -> List[str]:
    """The Minecraft versions cantera can write for, oldest first."""
