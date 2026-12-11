"""Seeded 2D noise as numpy arrays, computed in parallel in Rust.

>>> import cantera as c
>>> h = c.noise.heightmap(2000, seed=7)        # int32 [x][z], 2000 x 2000
>>> w = c.World()
>>> w.terrain(h)

Every function takes `shape` (a size for a square, or `(nx, nz)`), `scale`
(blocks across the biggest features), `seed`, and `origin` (the `(x, z)` of
the array's `[0][0]`, so two arrays with different origins tile seamlessly).
The same arguments always give the same array.
"""

from ._cantera import noise_grid as _grid

__all__ = ["perlin", "simplex", "worley", "fbm", "heightmap", "rivers"]

_MASK = (1 << 64) - 1


def _size(shape):
    if isinstance(shape, int):
        return shape, shape
    nx, nz = shape
    return int(nx), int(nz)


def _noise(kind, shape, scale, seed, octaves, lacunarity, gain, origin):
    nx, nz = _size(shape)
    return _grid(kind, nx, nz, int(seed) & _MASK, float(scale), int(octaves),
                 float(lacunarity), float(gain), int(origin[0]), int(origin[1]))


def perlin(shape, scale=64.0, seed=0, octaves=1, lacunarity=2.0, gain=0.5, origin=(0, 0)):
    """Perlin noise, float32 in about [-1, 1]. `octaves > 1` adds finer detail."""
    return _noise("perlin", shape, scale, seed, octaves, lacunarity, gain, origin)


def simplex(shape, scale=64.0, seed=0, octaves=1, lacunarity=2.0, gain=0.5, origin=(0, 0)):
    """Simplex noise, float32 in about [-1, 1]; fewer axis-aligned artifacts than Perlin."""
    return _noise("simplex", shape, scale, seed, octaves, lacunarity, gain, origin)


def worley(shape, scale=64.0, seed=0, octaves=1, lacunarity=2.0, gain=0.5, origin=(0, 0)):
    """Cellular noise, float32 in [0, 1]: the distance to the nearest random point
    (0 at a point, rising to 1 between them). Good for rocks, cracks and biomes."""
    return _noise("worley", shape, scale, seed, octaves, lacunarity, gain, origin)


def fbm(shape, scale=128.0, seed=0, octaves=5, lacunarity=2.0, gain=0.5, origin=(0, 0), kind="perlin"):
    """Fractal noise: `octaves` layers of `kind` ("perlin", "simplex" or "worley"),
    each finer and weaker than the last. The usual base for landscapes."""
    return _noise(kind, shape, scale, seed, octaves, lacunarity, gain, origin)


def heightmap(shape, seed=0, base=64, amplitude=32.0, scale=256.0, octaves=5, origin=(0, 0)):
    """A landscape heightmap: int32 `[x][z]` around `base` blocks, hills up to
    about `amplitude` higher or lower. Feed it to `World.terrain`."""
    import numpy as np

    n = fbm(shape, scale=scale, seed=seed, octaves=octaves, origin=origin)
    return np.rint(base + n * amplitude).astype(np.int32)


def rivers(shape, seed=0, width=0.03, scale=300.0, origin=(0, 0)):
    """A boolean mask `[x][z]` that is True along winding rivers about `width`
    wide (in noise units; 0.03 is a few blocks at the default scale)."""
    import numpy as np

    return np.abs(perlin(shape, scale=scale, seed=seed, octaves=2, origin=origin)) < width
