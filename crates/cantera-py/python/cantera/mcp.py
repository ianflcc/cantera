"""A Model Context Protocol server for agents that cannot run Python themselves.

    python -m cantera.mcp            # speaks MCP over stdin/stdout

Add it to an MCP client (Claude Code, Claude Desktop...) as a stdio server
with command `python` and args `-m cantera.mcp`. It keeps one `World` between
calls and gives the agent the same loop as the library: `build` (run Python
that edits the world `w`), `render` (a picture), `check`, `describe`, `slice_text`, `save`.

`build` runs the code it is given in this process, exactly like a Python
prompt would: only connect it to agents you would let run Python.
"""

import base64
import contextlib
import io
import json
import sys
import traceback

import cantera as c
from cantera._live import Link

PROTOCOL = "2024-11-05"

_REGION = {
    "type": "array",
    "description": "Two opposite corners [[x1, y1, z1], [x2, y2, z2]], both included. Default: the whole build.",
    "items": {"type": "array", "items": {"type": "integer"}, "minItems": 3, "maxItems": 3},
    "minItems": 2,
    "maxItems": 2,
}

TOOLS = [
    {
        "name": "build",
        "description": (
            "Run Python that builds in the world `w` (a cantera.World; `c` is the cantera module, "
            "`np` is numpy when installed). Variables stay between calls. Prefer whole-shape calls "
            "(w.box, w.sphere, w.fill, w.terrain, w.paste_many) over loops over blocks. Returns what "
            "the code printed, any error with its traceback, and a one-line summary of the world. "
            "Call `guide` first if you have not read it."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "code": {"type": "string", "description": "Python source to run."},
                "reset": {"type": "boolean", "description": "Start from an empty world and clean variables first."},
            },
            "required": ["code"],
        },
    },
    {
        "name": "render",
        "description": (
            "A picture of the build. view: iso (default), top, side, slice (needs y) or free. "
            "Draws real client geometry when a client .jar is loaded with cantera.use_client. "
            "Stairs (with corners), slabs, doors, plants and connected fences/walls/panes show their real "
            "shape. highlight_issues=true circles the blocks check() reports."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "view": {"type": "string", "enum": ["iso", "top", "side", "slice", "free"]},
                "angle": {"type": "string", "description": "For iso: ne, se, sw or nw."},
                "side": {"type": "string", "description": "For side: north, south, east or west."},
                "y": {"type": "integer", "description": "For slice: the height of the layer."},
                "region": _REGION,
                "size": {"type": "array", "items": {"type": "integer"}, "minItems": 2, "maxItems": 2},
                "grid": {"type": "boolean", "description": "Draw block coordinates."},
                "highlight_issues": {
                    "type": "boolean",
                    "description": "Circle the blocks that check() reports (red, cyan or amber).",
                },
            },
        },
    },
    {
        "name": "check",
        "description": (
            "Find what breaks in the game with exact coordinates: unsupported torches/plants/ladders, "
            "broken doors/beds/tall plants, water or lava that can flow out, sand/gravel/anvils/scaffolding that "
            "would fall, floating structures, blocks too new for the version; with gameplay=true also doors "
            "with a solid block in the way and stairs without 2 blocks of headroom. Fix every issue, then check again."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "region": _REGION,
                "floating": {"type": "boolean", "description": "Look for floating groups (default true)."},
                "gameplay": {
                    "type": "boolean",
                    "description": "Also report doors with a solid block in front/behind and stairs with less than 2 blocks of headroom (default false).",
                },
                "limit": {"type": "integer", "description": "Most issues listed per kind (default 50)."},
            },
        },
    },
    {
        "name": "describe",
        "description": "A text summary of the build: size, main blocks and what each band of heights holds.",
        "inputSchema": {"type": "object", "properties": {"region": _REGION}},
    },
    {
        "name": "slice_text",
        "description": (
            "One plane of the build as compact text, to verify walls, doors and stairs to the block. "
            "Give exactly one of y (floor plan), z or x (elevations). Each block is one character, "
            "with exact coordinates on the edges and a legend."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "y": {"type": "integer", "description": "Floor plan at this height."},
                "x": {"type": "integer", "description": "Elevation cut at this x."},
                "z": {"type": "integer", "description": "Elevation cut at this z."},
                "region": _REGION,
            },
        },
    },
    {
        "name": "save",
        "description": "Write the build to a .litematic (Litematica) or .schem (WorldEdit) file.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "version": {"type": "string", "description": "Minecraft version, e.g. 1.21.4."},
            },
            "required": ["path"],
        },
    },
    {
        "name": "live_status",
        "description": (
            "Whether a cantera-gui window is open and linked: when it is, every successful build shows up "
            "in it as it happens. Without one, everything keeps working locally."
        ),
        "inputSchema": {"type": "object", "properties": {}},
    },
    {
        "name": "user_edits",
        "description": (
            "Blocks the person painted by hand in the linked cantera-gui window since the last time you "
            "asked, as 'x y z block' lines ('removed' when they undid one). Ask before rebuilding so you "
            "respect what they changed; a rebuild of those cells will overwrite them."
        ),
        "inputSchema": {"type": "object", "properties": {}},
    },
    {
        "name": "blocks",
        "description": "Search the active block catalog or return a block's valid states as JSON.",
        "inputSchema": {"type": "object", "properties": {
            "query": {"type": "string"}, "family": {"type": "string"},
            "name": {"type": "string"}, "limit": {"type": "integer", "default": 30},
        }},
    },
    {
        "name": "guide",
        "description": "How to build well with cantera: the loop, the rules and the API cheat sheet.",
        "inputSchema": {"type": "object", "properties": {}},
    },
]


class Session:
    """The world and the variables the agent's code shares."""

    def __init__(self):
        self.link = Link()
        self.link_was_up = False
        self.reset()

    def reset(self):
        self.scope = {"c": c, "w": c.World(), "__name__": "__main__"}
        try:
            import numpy

            self.scope["np"] = numpy
        except ImportError:
            pass

    @property
    def world(self):
        w = self.scope.get("w")
        if not isinstance(w, c.World):
            raise TypeError("`w` is not a cantera.World any more; run build with reset=true or assign w = c.World()")
        return w

    def build(self, code, reset=False):
        if reset:
            self.reset()
        out = io.StringIO()
        try:
            with contextlib.redirect_stdout(out):
                exec(compile(code, "<build>", "exec"), self.scope)
        except BaseException:
            # The traceback without this server's own frames.
            tb = traceback.extract_tb(sys.exc_info()[2])
            frames = [f for f in tb if f.filename == "<build>"]
            lines = traceback.format_list(frames) + traceback.format_exception_only(*sys.exc_info()[:2])
            return out.getvalue() + "Error:\n" + "".join(lines), True
        try:
            summary = f"world: {self.world!r}"
        except TypeError as e:
            return (out.getvalue() + str(e)).strip(), False
        return (out.getvalue() + summary + self.sync()).strip(), False

    def sync(self):
        """Shows the world in the linked GUI; the line to add to the result
        (empty when there never was a GUI). A broken link never fails a build."""
        try:
            sent = self.link.push(self.world)
        except Exception as e:  # nothing about the link may break a build
            self.link._drop(f"{type(e).__name__}: {e}")
            sent = False
        if sent:
            self.link_was_up = True
            return "\nGUI: synced"
        if self.link_was_up:
            self.link_was_up = False
            return f"\n{self.link.note}; building continues locally"
        return ""


def _region(value):
    return None if value is None else tuple(tuple(corner) for corner in value)


class _UnknownTool(Exception):
    pass


def call(session, name, args):
    """Runs one tool. Returns (content list, is_error)."""
    text = lambda s: [{"type": "text", "text": s}]  # noqa: E731
    if name == "build":
        out, bad = session.build(args["code"], bool(args.get("reset")))
        return text(out), bad
    if name == "render":
        kw = {k: args[k] for k in ("angle", "side", "y", "grid", "highlight_issues") if args.get(k) is not None}
        if args.get("size") is not None:
            kw["size"] = tuple(args["size"])
        if args.get("region") is not None:
            kw["region"] = _region(args["region"])
        image = session.world.render(view=args.get("view", "iso"), **kw)
        return [{"type": "image", "data": base64.b64encode(image.png()).decode(), "mimeType": "image/png"}], False
    if name == "check":
        report = session.world.check(
            _region(args.get("region")),
            floating=args.get("floating", True),
            gameplay=bool(args.get("gameplay", False)),
            limit=int(args.get("limit", 50)),
        )
        return text(str(report)), False
    if name == "describe":
        return text(session.world.describe(_region(args.get("region")))), False
    if name == "slice_text":
        plane = {k: args[k] for k in ("y", "x", "z") if args.get(k) is not None}
        return text(session.world.slice_text(**plane, region=_region(args.get("region")))), False
    if name == "save":
        summary = session.world.save(args["path"], version=args.get("version"))
        shown = f"{summary.blocks:,} blocks in {tuple(summary.region.size)} -> {summary.path}"
        return text("\n".join([shown, *summary.warnings])), False
    if name == "live_status":
        session.link.connect()
        return text(session.link.note), False
    if name == "user_edits":
        edits = session.link.user_edits()
        if edits is None:
            return text(session.link.note), False
        if not edits:
            return text("no hand edits since the last check"), False
        lines = [f"{x} {y} {z} {block or 'removed'}" for x, y, z, block in edits]
        return text("\n".join(lines)), False
    if name == "guide":
        return text(c.guide()), False
    if name == "blocks":
        if args.get("name"):
            return text(json.dumps(c.block_info(args["name"]), ensure_ascii=False, sort_keys=True)), False
        ids = c.find_blocks(args.get("query", ""), limit=int(args.get("limit", 30)), family=args.get("family"))
        return text("\n".join(f"{i} — {c.block_info(i)['family']} — {c.block_info(i)['source']}" for i in ids)), False
    raise _UnknownTool(name)


def handle(session, message):
    """The reply to one JSON-RPC message, or None for a notification."""
    if not isinstance(message, dict):
        return {"jsonrpc": "2.0", "id": None, "error": {"code": -32600, "message": "invalid request"}}
    method, ident = message.get("method"), message.get("id")

    def ok(result):
        return {"jsonrpc": "2.0", "id": ident, "result": result}

    def fail(code, text):
        return {"jsonrpc": "2.0", "id": ident, "error": {"code": code, "message": text}}

    if ident is None:  # a notification (initialized, cancelled...): no answer
        return None
    if method == "initialize":
        asked = (message.get("params") or {}).get("protocolVersion", PROTOCOL)
        return ok({
            "protocolVersion": asked,
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "cantera", "version": c.__version__},
        })
    if method == "ping":
        return ok({})
    if method == "tools/list":
        return ok({"tools": TOOLS})
    if method == "tools/call":
        params = message.get("params") or {}
        try:
            content, bad = call(session, params.get("name"), params.get("arguments") or {})
        except _UnknownTool as e:
            return fail(-32602, f"unknown tool {e}")
        except Exception as e:  # a tool failed: the agent reads why and corrects
            return ok({"content": [{"type": "text", "text": f"{type(e).__name__}: {e}"}], "isError": True})
        return ok({"content": content, "isError": bad})
    return fail(-32601, f"method not found: {method}")


def main():
    if hasattr(sys.stdin, "reconfigure"):
        sys.stdin.reconfigure(encoding="utf-8")
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    session = Session()
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            reply = {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "parse error"}}
        else:
            reply = handle(session, message)
        if reply is not None:
            sys.stdout.write(json.dumps(reply) + "\n")
            sys.stdout.flush()


if __name__ == "__main__":
    main()
