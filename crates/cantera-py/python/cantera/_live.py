"""The agent side of the live link with `cantera-gui`.

The GUI listens on 127.0.0.1 and writes `{port, token, pid}` to
`~/.cantera/live.json` (or `$CANTERA_LIVE_FILE`). `Link.push` sends it the
sections of a world that changed; `Link.user_edits` asks what the person
painted by hand. Any failure drops the link and the caller carries on
locally: nothing here raises into the build.
"""

import json
import os
import socket
import struct
from pathlib import Path

from ._cantera import _delta, _hashes

_TIMEOUT = 5.0
_EMPTY_KNOWN = b"\0\0\0\0"


def info_path():
    env = os.environ.get("CANTERA_LIVE_FILE")
    return Path(env) if env else Path.home() / ".cantera" / "live.json"


class Link:
    def __init__(self):
        self.sock = None
        self.known = _EMPTY_KNOWN  # the section hashes the window holds
        self.note = "GUI not connected (local mode)"

    @property
    def connected(self):
        return self.sock is not None

    def _drop(self, why):
        if self.sock is not None:
            try:
                self.sock.close()
            except OSError:
                pass
        self.sock = None
        self.known = _EMPTY_KNOWN
        self.note = f"GUI not connected (local mode): {why}"

    def _send(self, tag, payload=b""):
        self.sock.sendall(struct.pack("<I", len(payload) + 1) + tag + payload)

    def _read(self, n):
        out = b""
        while len(out) < n:
            chunk = self.sock.recv(n - len(out))
            if not chunk:
                raise ConnectionError("the GUI closed the connection")
            out += chunk
        return out

    def _recv(self):
        (length,) = struct.unpack("<I", self._read(4))
        body = self._read(length)
        return body[:1], body[1:]

    def connect(self):
        """Opens the link if a GUI is listening. Returns whether it is open."""
        if self.sock is not None:
            return True
        try:
            info = json.loads(info_path().read_text(encoding="utf-8"))
            sock = socket.create_connection(("127.0.0.1", int(info["port"])), timeout=0.5)
        except (OSError, ValueError, KeyError, TypeError) as e:
            self.note = "GUI not connected (local mode)" if isinstance(e, FileNotFoundError) else (
                f"GUI not connected (local mode): {type(e).__name__}"
            )
            return False
        sock.settimeout(_TIMEOUT)
        self.sock = sock
        try:
            self._send(b"H", str(info["token"]).encode())
            tag, body = self._recv()
            if tag != b"K":
                raise ConnectionError(body.decode("utf-8", "replace") or "refused")
        except (OSError, ValueError) as e:
            self._drop(str(e))
            return False
        self.note = "GUI connected: builds appear in the window"
        return True

    def push(self, world):
        """Sends what the window lacks of `world`. Returns whether it did."""
        if not self.connect():
            return False
        try:
            self._send(b"D", _delta(world, self.known))
            tag, body = self._recv()
            if tag != b"K":
                raise ConnectionError(body.decode("utf-8", "replace"))
            self.known = _hashes(world)
            return True
        except (OSError, ValueError) as e:
            self._drop(str(e))
            return False

    def user_edits(self):
        """The hand edits since the last call as `[(x, y, z, block_or_None)]`,
        or `None` when there is no GUI to ask."""
        if not self.connect():
            return None
        try:
            self._send(b"Q")
            tag, body = self._recv()
            if tag != b"U":
                raise ConnectionError(body.decode("utf-8", "replace"))
            return [tuple(e) for e in json.loads(body)]
        except (OSError, ValueError) as e:
            self._drop(str(e))
            return None

    def close(self):
        if self.sock is not None:
            try:
                self._send(b"B")
            except OSError:
                pass
        self._drop("closed")
        self.note = "GUI not connected (local mode)"
