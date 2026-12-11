"""World.render: the agent's eyes."""

import struct
import zlib

import pytest

import cantera as c

BG = (24, 28, 38, 255)


def png_size(data: bytes):
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    w, h = struct.unpack(">II", data[16:24])
    return w, h


def decode_png(data: bytes):
    """Tiny PNG reader (8-bit RGBA, no interlace): rows of RGBA tuples."""
    pos, idat, w, h = 8, b"", 0, 0
    while pos < len(data):
        (n,) = struct.unpack(">I", data[pos : pos + 4])
        kind = data[pos + 4 : pos + 8]
        body = data[pos + 8 : pos + 8 + n]
        if kind == b"IHDR":
            w, h, depth, ctype = struct.unpack(">IIBB", body[:10])
            assert (depth, ctype) == (8, 6)
        elif kind == b"IDAT":
            idat += body
        pos += 12 + n
    raw = zlib.decompress(idat)
    stride = w * 4
    rows, prev = [], bytearray(stride)
    i = 0
    for _ in range(h):
        f = raw[i]
        line = bytearray(raw[i + 1 : i + 1 + stride])
        i += 1 + stride
        for x in range(stride):
            a = line[x - 4] if x >= 4 else 0
            b = prev[x]
            cc = prev[x - 4] if x >= 4 else 0
            if f == 1:
                line[x] = (line[x] + a) & 255
            elif f == 2:
                line[x] = (line[x] + b) & 255
            elif f == 3:
                line[x] = (line[x] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - cc
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - cc)
                pred = a if pa <= pb and pa <= pc else b if pb <= pc else cc
                line[x] = (line[x] + pred) & 255
        rows.append(bytes(line))
        prev = line
    return w, h, rows


@pytest.fixture()
def house():
    w = c.World()
    w.box((0, 0, 0), (19, 0, 19), "grass_block")
    w.box((4, 1, 4), (14, 6, 14), "stone_bricks", hollow=True)
    w.box((4, 7, 4), (14, 7, 14), "dark_oak_planks")
    w.box((8, 1, 4), (10, 3, 4), "air")
    return w


def test_render_writes_a_png_and_returns_the_image(tmp_path, house):
    out = tmp_path / "shot.png"
    img = house.render(out, size=(320, 200))
    assert out.exists() and not (tmp_path / "shot.png.tmp").exists()
    assert (img.width, img.height) == (320, 200)
    assert img.path == str(out)
    assert img.backend in ("gpu", "cpu")
    assert img.quads > 0
    data = out.read_bytes()
    assert png_size(data) == (320, 200)
    assert img.png() == data


def test_png_pixels_match_pixel_method(tmp_path, house):
    img = house.render(size=(120, 90), backend="cpu", supersample=1)
    w, h, rows = decode_png(img.png())
    assert (w, h) == (120, 90)
    for x, y in [(0, 0), (60, 45), (119, 89), (30, 70)]:
        assert tuple(rows[y][x * 4 : x * 4 + 4]) == img.pixel(x, y)
    assert len(img.rgba()) == 120 * 90 * 4
    assert img.path is None


def test_every_view_gives_a_different_picture(house):
    views = {
        "iso0": dict(view="iso"),
        "iso1": dict(view="iso", angle=1),
        "iso_sw": dict(view="iso", angle="sw"),
        "top": dict(view="top"),
        "south": dict(view="side", side="south"),
        "east": dict(view="side", side="east"),
        "free": dict(view="free", eye=(10, 14, 40), target=(10, 3, 10), fov=50),
        "slice": dict(view="slice", y=1),
    }
    pics = {k: house.render(size=(160, 120), backend="cpu", supersample=1, **kw).rgba() for k, kw in views.items()}
    assert len(set(pics.values())) == len(pics)
    # Corner names and numbers agree.
    a = house.render(size=(160, 120), backend="cpu", view="iso", angle=2).rgba()
    assert a == pics["iso_sw"] or a != pics["iso0"]


def test_top_view_colors_roof_and_grass(house):
    img = house.render(view="top", size=(200, 200), backend="cpu", supersample=1)
    roof = c.Block("dark_oak_planks")
    assert roof.name.endswith("dark_oak_planks")
    center = img.pixel(100, 100)
    edge = img.pixel(100, 6)
    assert center != edge
    assert center[:3] != BG[:3] and edge[:3] != BG[:3]
    # The corner of the frame is background, the lawn is not.
    assert img.pixel(0, 0) == BG


def test_slice_shows_only_that_layer(house):
    floor = house.render(view="slice", y=0, size=(200, 200))
    walls = house.render(view="slice", y=3, size=(200, 200))
    assert floor.backend == "cpu"
    assert floor.pixel(100, 100)[:3] != BG[:3]
    # At y=3 the middle of the house is air (hollow): background shows.
    assert walls.pixel(100, 100) == BG
    assert walls.rgba() != floor.rgba()


def test_region_zoom_changes_framing(house):
    full = house.render(size=(200, 200), backend="cpu", supersample=1, view="top")
    zoom = house.render(size=(200, 200), backend="cpu", supersample=1, view="top", region=((4, 0, 4), (14, 7, 14)))
    assert zoom.rgba() != full.rgba()
    assert zoom.quads < full.quads
    # Zoomed in on the house: no background left in the frame's middle row.
    assert all(zoom.pixel(x, 100)[:3] != BG[:3] for x in range(10, 190))


def test_grid_and_axes_draw_marks(house):
    plain = house.render(view="top", size=(300, 300), backend="cpu")
    marked = house.render(view="top", size=(300, 300), backend="cpu", grid=True, axes=True)
    assert plain.rgba() != marked.rgba()
    reds = sum(1 for y in range(300) for x in range(300) if marked.pixel(x, y)[:3] == (235, 64, 52))
    assert reds > 10


def test_background_color_and_backends(house):
    img = house.render(view="top", size=(50, 50), background=(255, 0, 255), backend="cpu")
    assert img.pixel(0, 0)[:3] == (255, 0, 255)
    assert img.backend == "cpu"
    try:
        g = house.render(view="top", size=(50, 50), backend="gpu")
    except RuntimeError as e:
        assert "no usable GPU" in str(e)
    else:
        assert g.backend == "gpu"


def test_gpu_and_cpu_agree_on_most_pixels(house):
    try:
        g = house.render(view="iso", size=(240, 180), backend="gpu", supersample=1)
    except RuntimeError:
        pytest.skip("no GPU adapter here")
    cpu = house.render(view="iso", size=(240, 180), backend="cpu", supersample=1)
    gp, cp = g.rgba(), cpu.rgba()
    bad = sum(1 for i in range(0, len(gp), 4) if any(abs(gp[i + k] - cp[i + k]) > 12 for k in range(3)))
    assert bad / (240 * 180) < 0.02


def test_rendering_again_after_edits_shows_them(house):
    before = house.render(view="top", size=(120, 120), backend="cpu", supersample=1)
    house.box((4, 7, 4), (14, 7, 14), "gold_block")
    after = house.render(view="top", size=(120, 120), backend="cpu", supersample=1)
    assert before.rgba() != after.rgba()
    house.box((4, 7, 4), (14, 7, 14), "dark_oak_planks")
    again = house.render(view="top", size=(120, 120), backend="cpu", supersample=1)
    assert again.rgba() == before.rgba()


@pytest.mark.parametrize("backend", ["cpu", "gpu"])
def test_clearing_the_world_drops_what_was_drawn_before(backend):
    w = c.World()
    w.set((0, 0, 0), "stone")
    try:
        w.render(size=(80, 80), backend=backend)
    except RuntimeError:
        pytest.skip("no GPU adapter")
    w.clear()
    w.set((200, 0, 0), "dirt")
    # Only the dirt may be in the scene, not the stone cleared before.
    assert w.render(size=(80, 80), backend=backend).quads == 6


def test_copy_renders_independently(house):
    other = house.copy()
    other.box((0, 8, 0), (19, 12, 19), "glass")
    a = house.render(view="side", size=(100, 80), backend="cpu")
    b = other.render(view="side", size=(100, 80), backend="cpu")
    assert a.rgba() != b.rgba()


def test_render_errors_name_the_call(tmp_path, house):
    with pytest.raises(c.EmptyWorldError, match=r"World\.render"):
        c.World().render()
    with pytest.raises(ValueError, match=r"World\.render\(view\).*iso"):
        house.render(view="sideways")
    with pytest.raises(ValueError, match=r"World\.render\(side\)"):
        house.render(view="side", side="up")
    with pytest.raises(ValueError, match=r"World\.render\(angle\)"):
        house.render(angle="xx")
    with pytest.raises(ValueError, match=r"World\.render\(y\)"):
        house.render(view="slice")
    with pytest.raises(ValueError, match=r"eye"):
        house.render(view="free")
    with pytest.raises(ValueError, match=r"World\.render\(backend\)"):
        house.render(backend="quantum")
    with pytest.raises(ValueError, match=r"World\.render\(supersample\)"):
        house.render(supersample=9)
    with pytest.raises(ValueError, match="size"):
        house.render(size=(0, 10))
    with pytest.raises(TypeError, match="size"):
        house.render(size=1024)
    with pytest.raises(ValueError, match="too big"):
        house.render(size=(40000, 40000))
    with pytest.raises(ValueError, match="PNG"):
        house.render(tmp_path / "x.jpg")
    with pytest.raises(c.EmptyWorldError):
        house.render(region=((500, 0, 500), (510, 5, 510)))
    img = house.render(size=(10, 10), backend="cpu")
    with pytest.raises(ValueError, match="outside"):
        img.pixel(10, 0)
    assert not list(tmp_path.glob("*"))


def test_image_save_and_repr(tmp_path, house):
    img = house.render(size=(64, 48), backend="cpu")
    img.save(tmp_path / "again.png")
    assert (tmp_path / "again.png").read_bytes() == img.png()
    assert "64x48" in repr(img) and "cpu" in repr(img)


def test_big_build_renders_fast_enough():
    import time

    w = c.World()
    w.box((0, 0, 0), (511, 0, 511), "grass_block")
    for i in range(40):
        x, z = (i % 8) * 60 + 5, (i // 8) * 90 + 5
        w.box((x, 1, z), (x + 20, 8 + i % 20, z + 30), c.mix({"stone_bricks": 4, "mossy_stone_bricks": 1}, seed=i))
    start = time.perf_counter()
    img = w.render(size=(800, 600))
    first = time.perf_counter() - start
    assert first < 20, first
    start = time.perf_counter()
    w.render(size=(800, 600), view="top")
    second = time.perf_counter() - start
    assert second < first + 5
    assert img.quads > 1000
