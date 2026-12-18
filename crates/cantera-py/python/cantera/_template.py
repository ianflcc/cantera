"""`template("tower.py", floors=5)`: a Template made by a script, cached."""

import os
import runpy

from ._cantera import EmptyWorldError, Template, World, _suppress_show

_cache = {}
_MAX_CACHE = 256


def _key(path, params):
    st = os.stat(path)
    return (os.path.abspath(path), st.st_mtime_ns, st.st_size, repr(sorted(params.items())))


def template(path, *, anchor=None, cache=True, **params):
    """A ``Template`` made by running the script at ``path``.

    The script builds in a ``World`` called ``w`` (or ``world``), or defines
    ``template`` (a ``Template``), or a function ``build(**params)`` that
    returns a ``World`` or a ``Template``. Keyword arguments reach the script
    as the dict ``params`` and as ``build``'s arguments. A script may set
    ``anchor = (x, y, z)``; the ``anchor`` argument wins over it.

    Results are cached by file, its modification time and ``params``, so
    pasting 100 towers runs the script once. ``cache=False`` always runs it.
    Edit the file and the next call notices.

    >>> tower = template("tower.py", floors=6)
    >>> for i in range(10):
    ...     w.paste(tower, (i * 32, 0, 0))
    """
    path = os.fspath(path)
    if not os.path.isfile(path):
        raise FileNotFoundError(f"template({path!r}): no such file")
    key = _key(path, {**params, "__anchor": anchor})
    if cache and key in _cache:
        return _cache[key]
    saved_out = os.environ.pop("CANTERA_OUTPUT", None)
    was_suppressed = _suppress_show(True)
    try:
        ns = runpy.run_path(path, init_globals={"params": dict(params)}, run_name="cantera_template")
        result = None
        if callable(ns.get("build")):
            result = ns["build"](**params)
        elif isinstance(ns.get("template"), Template):
            result = ns["template"]
        else:
            for name in ("w", "world"):
                if isinstance(ns.get(name), World):
                    result = ns[name]
                    break
    finally:
        if saved_out is None:
            os.environ.pop("CANTERA_OUTPUT", None)
        else:
            os.environ["CANTERA_OUTPUT"] = saved_out
        _suppress_show(was_suppressed)
    if result is None:
        raise ValueError(
            f"template({path!r}): the script must leave a World called `w` (or `world`), "
            "a Template called `template`, or define build(**params) returning one"
        )
    if isinstance(result, World):
        pos = anchor if anchor is not None else ns.get("anchor", (0, 0, 0))
        box = result.bounds
        if box is None:
            raise EmptyWorldError(f"template({path!r}): the script built nothing")
        result = result.copy(box, anchor=pos)
    elif anchor is not None:
        result = result.with_anchor(anchor)
    if cache:
        if len(_cache) >= _MAX_CACHE:
            _cache.pop(next(iter(_cache)))
        _cache[key] = result
    return result
