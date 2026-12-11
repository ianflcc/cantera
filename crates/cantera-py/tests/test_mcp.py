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
    assert {t["name"] for t in tools} == {"build", "render", "check", "describe", "save", "guide"}
    assert all(t["inputSchema"]["type"] == "object" and t["description"] for t in tools)
    assert client.send("ping")["result"] == {}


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
