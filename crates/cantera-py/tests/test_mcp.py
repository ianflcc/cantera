"""The MCP server: the build, render, check, save loop over stdio JSON-RPC."""

import base64
import json
import subprocess
import sys

import pytest


class Client:
    def __init__(self):
        self.proc = subprocess.Popen(
            [sys.executable, "-m", "cantera.mcp"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        self.n = 0

    def send(self, method, params=None, notify=False):
        message = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            message["params"] = params
        if not notify:
            self.n += 1
            message["id"] = self.n
        self.proc.stdin.write(json.dumps(message) + "\n")
        self.proc.stdin.flush()
        if notify:
            return None
        return json.loads(self.proc.stdout.readline())

    def tool(self, name, **arguments):
        reply = self.send("tools/call", {"name": name, "arguments": arguments})
        return reply["result"]

    def close(self):
        self.proc.stdin.close()
        self.proc.wait(timeout=10)


@pytest.fixture
def client():
    c = Client()
    yield c
    c.close()


def text(result):
    return "\n".join(part["text"] for part in result["content"] if part["type"] == "text")


def test_handshake_and_tool_list(client):
    reply = client.send("initialize", {"protocolVersion": "2024-11-05", "capabilities": {}})
    assert reply["result"]["serverInfo"]["name"] == "cantera"
    assert reply["result"]["protocolVersion"] == "2024-11-05"
    assert client.send("notifications/initialized", notify=True) is None
    tools = client.send("tools/list")["result"]["tools"]
    assert {t["name"] for t in tools} == {"build", "render", "check", "describe", "slice_text", "save", "guide", "live_status", "user_edits"}
    assert all(t["inputSchema"]["type"] == "object" and t["description"] for t in tools)
    assert client.send("ping")["result"] == {}


def test_check_gameplay_flag(client):
    code = "\n".join(
        [
            "w.box((0,0,0),(9,0,9),'stone')",
            "w.set((4,1,4),'oak_door[half=lower,facing=south]')",
            "w.set((4,2,4),'oak_door[half=upper,facing=south]')",
            "w.set((4,1,5),'stone')",
        ]
    )
    client.tool("build", code=code)
    assert "nothing found" in text(client.tool("check", floating=False))
    assert "blocked_access" in text(client.tool("check", floating=False, gameplay=True))


def test_slice_text_tool(client):
    client.tool("build", code="w.box((0,0,0),(4,0,4),'stone')")
    plan = client.tool("slice_text", y=0)
    assert not plan["isError"] and "Legend:" in text(plan) and "#####" in text(plan)
    assert client.tool("slice_text")["isError"]


def test_the_whole_loop(client, tmp_path):
    built = client.tool("build", code="w.box((0,0,0),(9,0,9),'stone')\nw.set((4,4,4),'torch')\nprint('hi')")
    assert not built["isError"] and "hi" in text(built)

    found = client.tool("check", floating=False)
    assert "unsupported" in text(found) and "(4, 4, 4)" in text(found)

    fixed = client.tool("build", code="w.set((4,4,4),'air')")
    assert not fixed["isError"]
    assert "nothing found" in text(client.tool("check"))

    described = client.tool("describe")
    assert "stone" in text(described)

    image = client.tool("render", view="top", size=[120, 120])
    (part,) = image["content"]
    assert part["type"] == "image" and part["mimeType"] == "image/png"
    assert base64.b64decode(part["data"])[:8] == b"\x89PNG\r\n\x1a\n"

    out = tmp_path / "x.litematic"
    saved = client.tool("save", path=str(out))
    assert not saved["isError"] and out.exists()


def test_variables_persist_and_reset_clears_them(client):
    client.tool("build", code="size = 7")
    assert "7" in text(client.tool("build", code="print(size)"))
    again = client.tool("build", code="print(size)", reset=True)
    assert again["isError"] and "NameError" in text(again)


def test_a_failing_build_reports_the_error_and_keeps_going(client):
    bad = client.tool("build", code="w.box((0,0,0),(1,1,1),'not_a_block')")
    assert bad["isError"]
    assert "not_a_block" in text(bad) and "Traceback" not in text(bad)
    assert not client.tool("build", code="w.set((0,0,0),'stone')")["isError"]


def test_the_guide_tool_and_unknown_things(client):
    assert "check" in text(client.tool("guide"))
    reply = client.send("tools/call", {"name": "nope", "arguments": {}})
    assert reply["error"]["code"] == -32602
    assert client.send("no/such/method")["error"]["code"] == -32601
    client.proc.stdin.write("this is not json\n")
    client.proc.stdin.flush()
    assert json.loads(client.proc.stdout.readline())["error"]["code"] == -32700


# --- the live link with cantera-gui, against a stand-in for its server ---

import socket
import struct
import threading

from cantera import mcp as mcp_module


class FakeGui:
    """Speaks the GUI's side of the live protocol (see cantera-gui/src/live.rs)."""

    def __init__(self, tmp_path, token="s3cret", edits=b"[]"):
        self.token, self.edits = token, edits
        self.deltas = 0
        self.server = socket.socket()
        self.server.bind(("127.0.0.1", 0))
        self.server.listen(4)
        self.conn = None
        self.info = tmp_path / "live.json"
        self.info.write_text(json.dumps({"port": self.server.getsockname()[1], "token": token, "pid": 1}))
        threading.Thread(target=self.run, daemon=True).start()

    def reply(self, tag, body=b""):
        self.conn.sendall(struct.pack("<I", len(body) + 1) + tag + body)

    def read(self, n):
        out = b""
        while len(out) < n:
            chunk = self.conn.recv(n - len(out))
            if not chunk:
                raise ConnectionError
            out += chunk
        return out

    def run(self):
        try:
            self.conn, _ = self.server.accept()
            while True:
                (length,) = struct.unpack("<I", self.read(4))
                body = self.read(length)
                tag, payload = body[:1], body[1:]
                if tag == b"H":
                    if payload.decode() != self.token:
                        self.reply(b"E", b"bad token")
                        return
                    self.reply(b"K")
                elif tag == b"D":
                    self.deltas += 1
                    self.reply(b"K")
                elif tag == b"Q":
                    self.reply(b"U", self.edits)
                else:
                    return
        except (ConnectionError, OSError):
            return

    def close(self):
        for s in (self.conn, self.server):
            if s is not None:
                s.close()


@pytest.fixture
def no_gui(monkeypatch, tmp_path):
    monkeypatch.setenv("CANTERA_LIVE_FILE", str(tmp_path / "missing.json"))


def test_build_without_gui_still_works(no_gui):
    s = mcp_module.Session()
    out, bad = s.build("w.box((0, 0, 0), (3, 3, 3), 'stone')")
    assert not bad and "blocks=64" in out and "GUI" not in out
    content, bad = mcp_module.call(s, "live_status", {})
    assert not bad and "not connected" in content[0]["text"]
    content, _ = mcp_module.call(s, "user_edits", {})
    assert "not connected" in content[0]["text"]


def test_a_stale_info_file_is_not_an_error(monkeypatch, tmp_path):
    # A port nobody listens on (the GUI crashed and left its file behind).
    free = socket.socket()
    free.bind(("127.0.0.1", 0))
    port = free.getsockname()[1]
    free.close()
    info = tmp_path / "live.json"
    info.write_text(json.dumps({"port": port, "token": "x", "pid": 1}))
    monkeypatch.setenv("CANTERA_LIVE_FILE", str(info))
    s = mcp_module.Session()
    out, bad = s.build("w.set((0, 0, 0), 'stone')")
    assert not bad and "blocks=1" in out
    info.write_text("not json")
    out, bad = s.build("w.set((1, 0, 0), 'stone')")
    assert not bad and "blocks=2" in out


def test_builds_reach_the_gui_and_hand_edits_come_back(monkeypatch, tmp_path):
    gui = FakeGui(tmp_path, edits=b'[[0, 70, 0, "minecraft:gold_block"], [1, 70, 0, null]]')
    monkeypatch.setenv("CANTERA_LIVE_FILE", str(gui.info))
    s = mcp_module.Session()
    out, bad = s.build("w.box((0, 0, 0), (3, 3, 3), 'stone')")
    assert not bad and out.endswith("GUI: synced") and gui.deltas == 1
    out, _ = s.build("w.set((9, 9, 9), 'dirt')")
    assert gui.deltas == 2
    content, _ = mcp_module.call(s, "user_edits", {})
    assert content[0]["text"].splitlines() == ["0 70 0 minecraft:gold_block", "1 70 0 removed"]
    content, _ = mcp_module.call(s, "live_status", {})
    assert "connected" in content[0]["text"] and "not connected" not in content[0]["text"]
    gui.close()


def test_a_wrong_token_leaves_the_build_local(monkeypatch, tmp_path):
    gui = FakeGui(tmp_path)
    info = json.loads(gui.info.read_text())
    info["token"] = "wrong"
    gui.info.write_text(json.dumps(info))
    monkeypatch.setenv("CANTERA_LIVE_FILE", str(gui.info))
    s = mcp_module.Session()
    out, bad = s.build("w.set((0, 0, 0), 'stone')")
    assert not bad and "blocks=1" in out and gui.deltas == 0
    gui.close()


def test_gui_closing_midsession_falls_back_to_local(monkeypatch, tmp_path):
    gui = FakeGui(tmp_path)
    monkeypatch.setenv("CANTERA_LIVE_FILE", str(gui.info))
    s = mcp_module.Session()
    out, _ = s.build("w.box((0, 0, 0), (3, 3, 3), 'stone')")
    assert out.endswith("GUI: synced")
    gui.close()
    gui.info.unlink()
    out, bad = s.build("w.set((9, 9, 9), 'dirt')")
    assert not bad and "blocks=65" in out
    assert "not connected (local mode)" in out and "continues locally" in out
    # Later builds are quiet and still work; the world is intact.
    out, bad = s.build("w.set((8, 9, 9), 'dirt')")
    assert not bad and "blocks=66" in out and "GUI" not in out
    content, _ = mcp_module.call(s, "user_edits", {})
    assert "not connected" in content[0]["text"]


def test_reset_world_removes_what_the_gui_had(monkeypatch, tmp_path):
    from cantera import _live

    gui = FakeGui(tmp_path)
    monkeypatch.setenv("CANTERA_LIVE_FILE", str(gui.info))
    s = mcp_module.Session()
    s.build("w.box((0, 0, 0), (3, 3, 3), 'stone')")
    known_before = s.link.known
    s.build("w.set((0, 0, 0), 'dirt')", reset=True)
    assert s.link.known != known_before
    # What the window now holds is exactly the new world's sections.
    assert s.link.known == _live._hashes(s.world)
    gui.close()
