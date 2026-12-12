"""The GUI's worker: `python -m cantera._worker`, one run per process.

The GUI keeps one started in reserve, so the imports below are already paid
for when a script changes. The worker answers on its original stdout with
frames (`u32` LE length of tag + payload, `u8` tag, payload); everything the
script prints, even from native code, goes to stderr instead.

- worker -> GUI: `R` ready; `I` imports (JSON); then `D` delta or `E` error.
- GUI -> worker (stdin): one `X` run: `u32` JSON length, JSON
  `{"script", "args", "mc_version"}`, then the known section hashes in the
  `encode_known` format.

After `D` or `E` the worker exits with 0; the end of the pipe marks the end.
"""

import functools
import importlib
import io
import json
import os
import runpy
import struct
import sys
import sysconfig
import time
import traceback

import cantera
from ._cantera import World, _delta, _take_shown
from ._run import script_traceback

NO_WORLD = "end the script with w.save() to choose which world to show"

_STDLIB = frozenset(getattr(sys, "stdlib_module_names", ()))
_STDLIB_DIR = os.path.normcase(sysconfig.get_paths()["stdlib"])


def _binary(fd):
    if sys.platform == "win32":
        import msvcrt

        msvcrt.setmode(fd, os.O_BINARY)


def _send(proto, tag, *parts):
    proto.write(struct.pack("<I", 1 + sum(len(p) for p in parts)))
    proto.write(tag)
    for p in parts:
        proto.write(p)
    proto.flush()


def _read_run(stdin):
    """The `X` frame's request and known bytes, or None at end of input."""
    head = stdin.read(4)
    if len(head) < 4:
        return None
    (n,) = struct.unpack("<I", head)
    body = stdin.read(n)
    if len(body) < n or body[:1] != b"X":
        return None
    (jn,) = struct.unpack_from("<I", body, 1)
    return json.loads(body[5 : 5 + jn]), body[5 + jn :]


def _preload():
    names = ["numpy", *(s.strip() for s in os.environ.get("CANTERA_PRELOAD", "").split(","))]
    for name in filter(None, names):
        try:
            importlib.import_module(name)
        except Exception:
            pass


def _under(path, folder):
    return os.path.normcase(path).startswith(folder)


def _is_stdlib(top, mod):
    if _STDLIB:
        return top in _STDLIB
    f = getattr(mod, "__file__", None)
    return f is None or (_under(f, _STDLIB_DIR) and "site-packages" not in f)


def _watching(fn, seen):
    """`fn` (template, load), noting the file it is given."""

    @functools.wraps(fn)
    def wrapper(path, *args, **kwargs):
        try:
            seen.append(os.path.realpath(os.fspath(path)))
        except TypeError:
            pass
        return fn(path, *args, **kwargs)

    return wrapper


def _imports(before, folder, seen):
    """The `I` payload: local files the run read, other packages it imported."""
    local, local_tops, others = list(seen), set(), []
    for name, mod in list(sys.modules.items()):
        if name in before or name == "__main__" or mod is None:
            continue
        f = getattr(mod, "__file__", None)
        if f and _under(os.path.realpath(f), folder):
            local.append(os.path.realpath(f))
            local_tops.add(name.partition(".")[0])
        else:
            others.append((name.partition(".")[0], mod))
    pre = {n.partition(".")[0] for n in before}
    modules = sorted(
        {t for t, m in others if t not in pre and t not in local_tops and not _is_stdlib(t, m)}
    )
    return {"local": sorted(set(local)), "modules": modules}


def _error(script, folder, etype, evalue, tb):
    start = script_traceback(script, evalue, tb)
    text = "".join(traceback.format_exception(etype, evalue, start))
    if isinstance(evalue, SyntaxError):
        return {
            "kind": "syntax",
            "message": f"{etype.__name__}: {evalue.msg}",
            "traceback": text,
            "file": evalue.filename,
            "line": evalue.lineno,
        }
    file = line = None
    for fs in traceback.extract_tb(start):
        if _under(os.path.realpath(fs.filename), folder):
            file, line = fs.filename, fs.lineno
    message = "".join(traceback.format_exception_only(etype, evalue)).strip()
    return {"kind": "exception", "message": message, "traceback": text, "file": file, "line": line}


def _shown(ns):
    w = _take_shown()
    if w is not None:
        return w, None
    worlds = list({id(v): v for v in (ns or {}).values() if isinstance(v, World)}.values())
    if len(worlds) == 1:
        return worlds[0], None
    kind = "many_worlds" if worlds else "no_world"
    return None, {"kind": kind, "message": NO_WORLD, "traceback": "", "file": None, "line": None}


def main():
    proto_fd = os.dup(1)
    _binary(proto_fd)
    _binary(0)
    proto = os.fdopen(proto_fd, "wb")
    os.dup2(2, 1)
    sys.stdout = io.TextIOWrapper(
        os.fdopen(1, "wb", closefd=False), encoding="utf-8", line_buffering=True
    )
    os.environ["CANTERA_GUI"] = "1"
    os.environ.pop("CANTERA_OUTPUT", None)
    _preload()
    _send(proto, b"R")

    run = _read_run(sys.stdin.buffer)
    if run is None:
        return 0
    req, known = run
    script = os.path.abspath(req["script"])
    folder = os.path.dirname(script)
    sys.argv = [script, *req.get("args", [])]
    sys.path[0] = folder
    os.chdir(folder)
    if req.get("mc_version"):
        os.environ["CANTERA_MC_VERSION"] = req["mc_version"]

    seen = []
    cantera.template = _watching(cantera.template, seen)
    cantera.load = _watching(cantera.load, seen)
    before = set(sys.modules)
    ns, err = None, None
    started = time.perf_counter()
    try:
        ns = runpy.run_path(script, run_name="__main__")
    except SystemExit as e:
        if e.code not in (None, 0):
            err = _error(script, os.path.normcase(os.path.realpath(folder)), *sys.exc_info())
    except BaseException:
        err = _error(script, os.path.normcase(os.path.realpath(folder)), *sys.exc_info())
    ms = (time.perf_counter() - started) * 1000.0

    real = os.path.normcase(os.path.realpath(folder)) + os.sep
    _send(proto, b"I", json.dumps(_imports(before, real, seen)).encode("utf-8"))
    world = None
    if err is None:
        world, err = _shown(ns)
    if world is not None:
        try:
            delta = _delta(world, known)
            meta = json.dumps({"mc_version": world.version, "script_ms": ms}).encode("utf-8")
            _send(proto, b"D", struct.pack("<I", len(meta)), meta, delta)
            return 0
        except Exception:
            err = _error(script, real, *sys.exc_info())
    _send(proto, b"E", json.dumps(err).encode("utf-8"))
    return 0


if __name__ == "__main__":
    code = main()
    for f in (sys.stdout, sys.stderr):
        try:
            f.flush()
        except Exception:
            pass
    # Skip freeing a possibly huge world: the GUI already has what it needs.
    os._exit(code)
