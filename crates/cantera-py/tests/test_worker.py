"""The GUI's worker (`python -m cantera._worker`): one run per process,
spoken over a framed binary protocol on its original stdout while the
script's own output goes to stderr."""

import json
import os
import struct
import subprocess
import sys
import textwrap

import pytest


def frame(tag, payload=b""):
    return struct.pack("<I", 1 + len(payload)) + tag + payload


def encode_known(known):
    return struct.pack("<I", len(known)) + b"".join(
        struct.pack("<iiiQ", *key, h) for key, h in known.items()
    )


def parse_delta(b):
    """The bytes of `encode_delta` as ({key: (hash, palette)}, [removed keys])."""
    off = 0
    (n,) = struct.unpack_from("<I", b, off)
    off += 4
    changed = {}
    for _ in range(n):
        x, y, z, h, _bits, npal = struct.unpack_from("<iiiQBH", b, off)
        off += 23
        names = []
        for _ in range(npal):
            (ln,) = struct.unpack_from("<H", b, off)
            off += 2
            names.append(b[off : off + ln].decode("utf-8"))
            off += ln
        (nw,) = struct.unpack_from("<I", b, off)
        off += 4 + 8 * nw
        changed[(x, y, z)] = (h, names)
    (nr,) = struct.unpack_from("<I", b, off)
    off += 4
    removed = [struct.unpack_from("<iii", b, off + 12 * i) for i in range(nr)]
    assert off + 12 * nr == len(b)
    return changed, removed


class Result:
    def __init__(self, proc):
        self.code = proc.returncode
        self.stderr = proc.stderr.decode("utf-8", "replace")
        self.frames = []
        out, off = proc.stdout, 0
        while off < len(out):
            (n,) = struct.unpack_from("<I", out, off)
            self.frames.append((out[off + 4 : off + 5], out[off + 5 : off + 4 + n]))
            off += 4 + n
        assert off == len(out), "trailing bytes on the protocol channel"

    @property
    def tags(self):
        return b"".join(t for t, _ in self.frames)

    def payload(self, tag):
        return next(p for t, p in self.frames if t == tag)

    @property
    def imports(self):
        return json.loads(self.payload(b"I"))

    @property
    def error(self):
        return json.loads(self.payload(b"E"))

    @property
    def delta(self):
        p = self.payload(b"D")
        (n,) = struct.unpack_from("<I", p)
        return json.loads(p[4 : 4 + n]), parse_delta(p[4 + n :])


class WorkerClient:
    """Starts `python -m cantera._worker` and sends it one Run."""

    def __init__(self, **env):
        self.env = {**os.environ, **env}
        self.env.pop("CANTERA_OUTPUT", None)

    def run(self, script, args=(), mc_version=None, known=None, send=True):
        data = b""
        if send:
            req = json.dumps({"script": str(script), "args": list(args), "mc_version": mc_version})
            req = req.encode("utf-8")
            data = frame(b"X", struct.pack("<I", len(req)) + req + encode_known(known or {}))
        proc = subprocess.run(
            [sys.executable, "-m", "cantera._worker"],
            input=data,
            capture_output=True,
            env=self.env,
            timeout=120,
        )
        return Result(proc)


def script(path, body):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(textwrap.dedent(body), encoding="utf-8")
    return path


TEN = """\
import cantera as c
w = c.World()
w.box((0, 0, 0), (9, 0, 0), "stone")
w.set((3, 0, 0), "{block}")
w.box((20, 0, 0), (20, 0, 0), "glass")
w.save()
"""


def test_ready_then_delta(tmp_path):
    r = WorkerClient().run(script(tmp_path / "a.py", TEN.format(block="stone")))
    assert r.code == 0, r.stderr
    assert r.tags == b"RID"
    meta, (changed, removed) = r.delta
    assert meta["mc_version"]
    assert meta["script_ms"] >= 0
    assert set(changed) == {(0, 0, 0), (1, 0, 0)}
    assert removed == []
    assert "minecraft:stone" in changed[(0, 0, 0)][1]


def test_mc_version_reaches_the_script(tmp_path):
    p = script(tmp_path / "a.py", "import cantera as c\nw = c.World()\nw.set((0,0,0), 'stone')\nprint('V', w.version)\nw.save()\n")
    r = WorkerClient().run(p, mc_version="1.20.4")
    assert r.delta[0]["mc_version"] == "1.20.4"
    assert "V 1.20.4" in r.stderr


def test_second_run_with_known_sends_only_changes(tmp_path):
    p = script(tmp_path / "a.py", TEN.format(block="stone"))
    first = WorkerClient().run(p)
    known = {k: h for k, (h, _) in first.delta[1][0].items()}
    script(p, TEN.format(block="glass"))
    second = WorkerClient().run(p, known=known)
    changed, removed = second.delta[1]
    assert set(changed) == {(0, 0, 0)}
    assert removed == []
    again = WorkerClient().run(p, known={**known, (0, 0, 0): changed[(0, 0, 0)][0], (9, 9, 9): 1})
    assert again.delta[1] == ({}, [(9, 9, 9)])


def test_prints_do_not_corrupt_protocol(tmp_path):
    p = script(
        tmp_path / "a.py",
        """\
        import os, sys
        import cantera as c
        print("x" * 100000)
        os.write(1, b"basura")
        sys.stdout.buffer.write(b"\\xff")
        w = c.World()
        w.set((0, 0, 0), "stone")
        w.save()
        """,
    )
    r = WorkerClient().run(p)
    assert r.code == 0
    assert r.tags == b"RID"
    assert "x" * 100000 in r.stderr
    assert "basura" in r.stderr


def test_exception_reports_traceback(tmp_path):
    p = script(tmp_path / "a.py", "import cantera as c\nw = c.World()\nraise ValueError('boom')\n")
    r = WorkerClient().run(p)
    assert r.code == 0
    assert r.tags == b"RIE"
    e = r.error
    assert e["kind"] == "exception"
    assert e["line"] == 3
    assert os.path.samefile(e["file"], p)
    assert "boom" in e["message"]
    assert "ValueError" in e["traceback"]
    assert "_worker.py" not in e["traceback"]
    assert "runpy" not in e["traceback"]


def test_exception_in_local_module_points_there(tmp_path):
    script(tmp_path / "piezas.py", "def techo():\n    raise KeyError('teja')\n")
    p = script(tmp_path / "a.py", "from piezas import techo\ntecho()\n")
    e = WorkerClient().run(p).error
    assert e["kind"] == "exception"
    assert os.path.samefile(e["file"], tmp_path / "piezas.py")
    assert e["line"] == 2


def test_syntax_error(tmp_path):
    p = script(tmp_path / "a.py", "import cantera as c\n\nw = c.World(\nx = = 1\n")
    r = WorkerClient().run(p)
    assert r.code == 0
    assert r.tags == b"RIE"
    e = r.error
    assert e["kind"] == "syntax"
    assert e["line"] in (3, 4)
    assert os.path.samefile(e["file"], p)
    assert "_worker.py" not in e["traceback"]
    assert "runpy" not in e["traceback"]


def test_shown_world_rules(tmp_path):
    one = script(tmp_path / "one.py", "import cantera as c\nw = c.World()\nw.set((0,0,0), 'stone')\nalias = w\n")
    r = WorkerClient().run(one)
    assert r.tags == b"RID"
    assert set(r.delta[1][0]) == {(0, 0, 0)}

    two = script(tmp_path / "two.py", "import cantera as c\na = c.World()\nb = c.World()\n")
    e = WorkerClient().run(two).error
    assert e["kind"] == "many_worlds"
    assert e["message"] == "end the script with w.save() to choose which world to show"

    none = script(tmp_path / "none.py", "x = 1\n")
    e = WorkerClient().run(none).error
    assert e["kind"] == "no_world"
    assert e["message"] == "end the script with w.save() to choose which world to show"
    assert e["file"] is None and e["line"] is None

    saved = script(tmp_path / "saved.py", "import cantera as c\na = c.World()\nb = c.World()\nb.set((40,0,0), 'stone')\nb.save()\n")
    assert set(WorkerClient().run(saved).delta[1][0]) == {(2, 0, 0)}


def test_local_imports_reported(tmp_path):
    d = tmp_path / "mis casas ñ"
    script(d / "piezas.py", "def techo():\n    return 1\n")
    script(d / "torre.py", "import cantera as c\nw = c.World()\nw.set((0,0,0), 'stone')\n")
    p = script(
        d / "casa.py",
        """\
        import json
        import cantera
        from piezas import techo
        t = cantera.template("torre.py")
        w = cantera.World()
        w.paste(t, (0, 0, 0))
        w.save()
        """,
    )
    r = WorkerClient().run(p)
    assert r.tags == b"RID", r.stderr
    local = {os.path.normcase(os.path.realpath(f)) for f in r.imports["local"]}
    for name in ("piezas.py", "torre.py"):
        assert os.path.normcase(os.path.realpath(d / name)) in local
    assert all(os.path.isabs(f) for f in r.imports["local"])
    assert not any("numpy" in f for f in r.imports["local"])
    assert "json" not in r.imports["modules"]
    assert "cantera" not in r.imports["modules"]


def test_imports_sent_after_an_error(tmp_path):
    script(tmp_path / "piezas.py", "X = 1\n")
    p = script(tmp_path / "a.py", "import piezas\nraise RuntimeError('later')\n")
    r = WorkerClient().run(p)
    assert r.tags == b"RIE"
    local = {os.path.normcase(os.path.realpath(f)) for f in r.imports["local"]}
    assert os.path.normcase(os.path.realpath(tmp_path / "piezas.py")) in local


def test_preload_env(tmp_path):
    r = WorkerClient(CANTERA_PRELOAD="json,modulo_que_no_existe").run(
        script(tmp_path / "a.py", TEN.format(block="stone"))
    )
    assert r.tags == b"RID"


def test_eof_before_run_exits(tmp_path):
    r = WorkerClient().run(None, send=False)
    assert r.code == 0
    assert r.tags == b"R"
