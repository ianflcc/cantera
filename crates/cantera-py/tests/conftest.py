"""Shared helpers: a tiny NBT reader to check the files cantera writes."""

import gzip
import io
import struct

import pytest


def read_nbt(path):
    """Reads a gzip NBT file into (root_name, value). Compounds become dicts,
    arrays become lists, lists become lists."""
    with gzip.open(path, "rb") as f:  # gzip.open reads multi-member files
        data = f.read()
    buf = io.BytesIO(data)

    def take(fmt):
        size = struct.calcsize(fmt)
        return struct.unpack(fmt, buf.read(size))[0]

    def string():
        return buf.read(take(">H")).decode("utf-8")

    def payload(tag):
        if tag == 1:
            return take(">b")
        if tag == 2:
            return take(">h")
        if tag == 3:
            return take(">i")
        if tag == 4:
            return take(">q")
        if tag == 5:
            return take(">f")
        if tag == 6:
            return take(">d")
        if tag == 7:
            n = take(">i")
            return list(buf.read(n))
        if tag == 8:
            return string()
        if tag == 9:
            elem, n = take(">b"), take(">i")
            return [payload(elem) for _ in range(n)]
        if tag == 10:
            out = {}
            while True:
                t = take(">b")
                if t == 0:
                    return out
                key = string()
                out[key] = payload(t)
        if tag == 11:
            n = take(">i")
            return list(struct.unpack(f">{n}i", buf.read(4 * n)))
        if tag == 12:
            n = take(">i")
            return list(struct.unpack(f">{n}q", buf.read(8 * n)))
        raise ValueError(f"unknown NBT tag {tag}")

    assert take(">b") == 10, "root must be a compound"
    name = string()
    return name, payload(10)


def schem_cells(path):
    """`.schem` as {(x, y, z): block name} (air left out), plus its size."""
    _, root = read_nbt(path)
    root = root.get("Schematic", root)
    width, height, length = root["Width"], root["Height"], root["Length"]
    blocks = root["Blocks"] if "Blocks" in root else root
    palette = {v: k for k, v in blocks["Palette"].items()} if "Blocks" in root else {
        v: k for k, v in root["Palette"].items()
    }
    raw = blocks["Data"] if "Blocks" in root else root["BlockData"]
    # Varints.
    values, i = [], 0
    raw = [b & 0xFF for b in raw]
    while i < len(raw):
        shift = v = 0
        while True:
            b = raw[i]
            i += 1
            v |= (b & 0x7F) << shift
            if not b & 0x80:
                break
            shift += 7
        values.append(v)
    assert len(values) == width * height * length
    cells = {}
    for n, idx in enumerate(values):
        name = palette[idx]
        if name != "minecraft:air":
            x, z, y = n % width, (n // width) % length, n // (width * length)
            cells[(x, y, z)] = name
    return cells, (width, height, length)


def litematic_cells(path):
    """`.litematic` as {(x, y, z): block name} (air left out), plus its size."""
    _, root = read_nbt(path)
    region = next(iter(root["Regions"].values()))
    sx, sy, sz = (region["Size"][k] for k in "xyz")
    palette = [e["Name"] + _props(e) for e in region["BlockStatePalette"]]
    bits = max(2, (len(palette) - 1).bit_length())
    longs = [v & 0xFFFFFFFFFFFFFFFF for v in region["BlockStates"]]
    total = abs(sx) * abs(sy) * abs(sz)
    mask = (1 << bits) - 1
    cells = {}
    for n in range(total):
        start = n * bits
        word, off = divmod(start, 64)
        v = longs[word] >> off
        if off + bits > 64:
            v |= longs[word + 1] << (64 - off)
        name = palette[v & mask]
        if name != "minecraft:air":
            x, z, y = n % abs(sx), (n // abs(sx)) % abs(sz), n // (abs(sx) * abs(sz))
            cells[(x, y, z)] = name
    return cells, (abs(sx), abs(sy), abs(sz)), root


def _props(entry):
    props = entry.get("Properties")
    if not props:
        return ""
    return "[" + ",".join(f"{k}={v}" for k, v in sorted(props.items())) + "]"


@pytest.fixture
def out(tmp_path):
    return tmp_path
