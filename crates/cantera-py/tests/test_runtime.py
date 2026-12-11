"""Things that are not about one method: the GIL, import time, the stubs,
the script runner."""

import ast
import inspect
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest

import cantera as c

PACKAGE = Path(c.__file__).parent
STUB = PACKAGE / "__init__.pyi"


def test_heavy_operations_release_the_gil():
    """A Python thread keeps running while another thread builds a lot."""
    ticks = []
    stop = threading.Event()

    def ticker():
        while not stop.is_set():
            ticks.append(time.perf_counter())
            time.sleep(0.001)

    w = c.World()
    t = threading.Thread(target=ticker)
    t.start()
    time.sleep(0.05)
    before = len(ticks)
    start = time.perf_counter()
    # Mixed pattern: the slow per-block path, a few hundred ms even in release.
    w.box((0, 0, 0), (799, 39, 799), c.mix({"stone": 1, "dirt": 1, "glass": 1}, seed=1))
    w.sphere((400, 20, 400), 300, c.mix({"stone": 1, "air": 1}, seed=2))
    duration = time.perf_counter() - start
    gained = len(ticks) - before
    stop.set()
    t.join()
    # With the GIL held, the ticker would be stuck for the whole duration.
    assert duration > 0.05, duration
    assert gained >= duration * 100 * 0.2, (gained, duration)


def test_two_worlds_build_in_parallel_threads():
    results = {}

    def build(name, block):
        w = c.World()
        w.box((0, 0, 0), (199, 19, 199), block)
        results[name] = len(w)

    threads = [threading.Thread(target=build, args=(i, b)) for i, b in enumerate(["stone", "dirt", "glass", "sand"])]
    [t.start() for t in threads]
    [t.join() for t in threads]
    assert results == {i: 200 * 20 * 200 for i in range(4)}


def test_import_is_fast():
    code = (
        "import time; t = time.perf_counter(); import cantera; "
        "print((time.perf_counter() - t) * 1000)"
    )
    runs = [
        float(subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, check=True).stdout)
        for _ in range(5)
    ]
    assert min(runs) < 100, runs


def test_first_block_name_check_is_cheap():
    """The block table loads on first use, not on import."""
    code = (
        "import time, cantera as c; t = time.perf_counter(); c.Block('stone'); "
        "print((time.perf_counter() - t) * 1000)"
    )
    first = float(subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, check=True).stdout)
    assert first < 100, first


def test_per_call_overhead_is_small():
    w = c.World()
    n = 20000
    start = time.perf_counter()
    for i in range(n):
        w.set((i % 100, 0, i // 100), "stone")
    per_call_us = (time.perf_counter() - start) / n * 1e6
    assert per_call_us < 50, per_call_us  # ~1-3 µs in release builds


# --- documentation ---------------------------------------------------------


def _stub_tree():
    return ast.parse(STUB.read_text(encoding="utf-8"))


def _public(names):
    return sorted(n for n in names if not n.startswith("_"))


def test_stub_covers_every_public_name_with_a_docstring():
    tree = _stub_tree()
    assert ast.get_docstring(tree), "the module needs a docstring explaining how to build"
    stub_classes = {n.name: n for n in tree.body if isinstance(n, ast.ClassDef)}
    stub_funcs = {n.name: n for n in tree.body if isinstance(n, ast.FunctionDef)}
    runtime_classes = {n for n in c.__all__ if inspect.isclass(getattr(c, n))}
    runtime_funcs = {n for n in c.__all__ if callable(getattr(c, n)) and not inspect.isclass(getattr(c, n))}
    assert _public(stub_classes) == _public(runtime_classes), "stub and module disagree on classes"
    assert _public(stub_funcs) == _public(runtime_funcs), "stub and module disagree on functions"
    for name, node in {**stub_classes, **stub_funcs}.items():
        assert ast.get_docstring(node), f"{name} has no docstring in the stub"
    for name, node in stub_classes.items():
        if name.endswith(("Error", "Warning")):
            continue
        cls = getattr(c, name)
        stub_members = {
            m.name for m in node.body if isinstance(m, ast.FunctionDef) and not m.name.startswith("_")
        }
        stub_attrs = {
            m.target.id for m in node.body if isinstance(m, ast.AnnAssign) and isinstance(m.target, ast.Name)
        }
        runtime = {n for n in dir(cls) if not n.startswith("_")}
        assert stub_members | stub_attrs == runtime, f"{name}: stub and class disagree: {stub_members | stub_attrs ^ runtime}"
        for m in node.body:
            if isinstance(m, ast.FunctionDef) and not m.name.startswith("_") and m.name != "__init__":
                assert ast.get_docstring(m), f"{name}.{m.name} has no docstring in the stub"
        # Constructors are documented on the class itself.


def test_runtime_help_has_docs_too():
    for name in c.__all__:
        obj = getattr(c, name)
        if name.startswith("_") or not callable(obj):
            continue
        assert obj.__doc__ and obj.__doc__.strip(), f"help({name}) is empty"
        if inspect.isclass(obj) and not name.endswith(("Error", "Warning")):
            for m in dir(obj):
                if m.startswith("_"):
                    continue
                member = getattr(obj, m)
                assert getattr(member, "__doc__", None) or isinstance(member, property) and member.__doc__, f"help({name}.{m}) is empty"


def test_py_typed_marker_ships():
    assert (PACKAGE / "py.typed").exists()


def test_examples_in_stub_docstrings_that_are_runnable_work():
    """The few `>>>` lines that need no setup really run."""
    w = c.World()
    w.box((0, 0, 0), (9, 0, 9), "stone")
    w.sphere((5, 6, 5), 4, c.mix({"glass": 3, "air": 1}, seed=1))
    assert c.Vec3(1, 2, 3) + (1, 0, 0) == c.Vec3(2, 2, 3)
    assert c.Box((0, 0, 0), (9, 4, 9)).volume == 500
    assert repr(c.Block("oak_stairs", facing="north", half="bottom")) == "Block('minecraft:oak_stairs[facing=north,half=bottom]')"
    assert c.Block("lantern", hanging=True).name == "minecraft:lantern[hanging=true]"
    assert c.find_blocks("stair")[:2] == ["minecraft:acacia_stairs", "minecraft:andesite_stairs"]
    assert c.block_info("oak_stairs")["properties"]["half"] == ["bottom", "top"]
    assert c.Block("oak_stairs", facing="north").with_state(facing="south").name == "minecraft:oak_stairs[facing=south]"


# --- the script runner -----------------------------------------------------

SCRIPT = """
import sys
import cantera as c

w = c.World()
w.box((0, 0, 0), (9, 0, 9), "stone")
w.sphere((5, 4, 5), 4, "glass")
print("args:", sys.argv[1:])
w.save()
"""


def run(script, *args, env=None, cwd=None):
    full_env = {**os.environ, **(env or {})}
    return subprocess.run(
        [sys.executable, "-m", "cantera._run", str(script), *args],
        capture_output=True,
        text=True,
        env=full_env,
        cwd=cwd,
    )


def test_runner_saves_to_the_requested_output(tmp_path):
    script = tmp_path / "build.py"
    script.write_text(SCRIPT)
    out = tmp_path / "out.litematic"
    r = run(script, "--flag", "x", env={"CANTERA_OUTPUT": str(out)})
    assert r.returncode == 0, r.stderr
    assert "args: ['--flag', 'x']" in r.stdout
    assert out.exists()


def test_runner_reports_a_script_that_forgot_to_save(tmp_path):
    script = tmp_path / "lazy.py"
    script.write_text("import cantera as c\nc.World().box((0,0,0),(1,1,1),'stone')\n")
    r = run(script, env={"CANTERA_OUTPUT": str(tmp_path / "nothing.litematic")})
    assert r.returncode == 3
    assert "w.save()" in r.stderr


def test_runner_shows_errors_from_the_script_not_the_runner(tmp_path):
    script = tmp_path / "broken.py"
    script.write_text("import cantera as c\nw = c.World()\nw.set((0, 0, 0), 'stoone')\n")
    r = run(script)
    assert r.returncode == 1
    assert "BlockError" in r.stderr and "did you mean minecraft:stone?" in r.stderr
    assert "runpy" not in r.stderr and "_run.py" not in r.stderr
    assert "broken.py" in r.stderr


def test_runner_traceback_starts_at_the_script_for_relative_paths_and_syntax_errors(tmp_path):
    (tmp_path / "rel.py").write_text("import cantera as c\nc.World().set((0, 0, 0), 'stoone')\n")
    r = run("rel.py", cwd=tmp_path)
    assert r.returncode == 1
    assert "runpy" not in r.stderr and "_run.py" not in r.stderr, r.stderr
    assert 'File "rel.py", line 2' in r.stderr
    (tmp_path / "bad.py").write_text("def (:\n")
    r = run("bad.py", cwd=tmp_path)
    assert r.returncode == 1
    assert "SyntaxError" in r.stderr and "runpy" not in r.stderr, r.stderr


def test_runner_missing_script_and_mc_version(tmp_path):
    r = run(tmp_path / "nope.py")
    assert r.returncode == 2 and "no such file" in r.stderr
    script = tmp_path / "v.py"
    script.write_text("import cantera as c\nprint(c.World().version)\n")
    r = run(script, env={"CANTERA_MC_VERSION": "1.20.4"})
    assert r.stdout.strip() == "1.20.4"


def test_script_can_import_its_neighbours(tmp_path):
    (tmp_path / "parts.py").write_text("def tower(w):\n    w.cylinder((0, 0, 0), 3, 10, 'stone')\n")
    script = tmp_path / "main.py"
    script.write_text("import cantera as c, parts\nw = c.World()\nparts.tower(w)\nprint(len(w))\n")
    r = run(script, cwd=tmp_path.parent)
    assert r.returncode == 0, r.stderr
    assert int(r.stdout) > 0


def test_castle_example_builds_a_valid_litematic(tmp_path):
    from conftest import litematic_cells

    example = Path(__file__).parent.parent / "examples" / "castle.py"
    out = tmp_path / "castle.litematic"
    r = run(example, env={"CANTERA_OUTPUT": str(out)})
    assert r.returncode == 0, r.stderr
    cells, size, root = litematic_cells(out)
    assert len(cells) == root["Metadata"]["TotalBlocks"] > 20_000
    assert size[1] > 30  # the towers are tall
    names = set(cells.values())
    assert {"minecraft:stone_bricks", "minecraft:dark_oak_planks", "minecraft:grass_block"} <= names
    # Nothing leaked outside the world's height range.
    assert size[1] <= 384
