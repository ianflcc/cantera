"""Measures what a Python -> Rust call costs, and how long `import cantera`
takes. Run it from a release build (`maturin develop --release`):

    python bench/overhead.py
"""

import subprocess
import sys
import time

import cantera as c


def per_call(label, fn, n):
    start = time.perf_counter()
    fn(n)
    us = (time.perf_counter() - start) / n * 1e6
    print(f"{label:<44} {us:8.2f} µs/call")


def import_ms():
    code = "import time; t = time.perf_counter(); import cantera; print((time.perf_counter() - t) * 1000)"
    runs = [float(subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, check=True).stdout) for _ in range(7)]
    print(f"{'import cantera (best of 7)':<44} {min(runs):8.2f} ms")


def main():
    import_ms()
    w = c.World()

    def set_loop(n):
        for i in range(n):
            w.set((i & 1023, 0, i >> 10), "stone")

    def get_loop(n):
        for i in range(n):
            w.get((i & 1023, 0, i >> 10))

    def noop_fill(n):
        for i in range(n):
            w.box((0, 0, 0), (0, 0, 0), "stone")

    cells = [((i & 1023, 1, i >> 10), "dirt") for i in range(1_000_000)]

    def many(n):
        w.set_many(cells[:n])

    block = c.Block("stone")

    def block_loop(n):
        for _ in range(n):
            c.Block("oak_stairs", facing="north")

    per_call("World.set((x,y,z), 'stone')", set_loop, 200_000)
    per_call("World.get((x,y,z))", get_loop, 200_000)
    per_call("World.box(1 block) - a whole shape call", noop_fill, 100_000)
    per_call("World.set_many, per cell", many, 1_000_000)
    per_call("Block('oak_stairs', facing='north')", block_loop, 100_000)

    start = time.perf_counter()
    w.box((0, 0, 0), (999, 99, 999), "stone")
    print(f"{'box of 100,000,000 blocks':<44} {(time.perf_counter() - start) * 1000:8.1f} ms")
    start = time.perf_counter()
    big = c.World()
    big.sphere((0, 0, 0), 200, c.mix({"stone": 1, "dirt": 1}, seed=1))
    print(f"{'mixed sphere r=200 (33M blocks)':<44} {(time.perf_counter() - start) * 1000:8.1f} ms")


if __name__ == "__main__":
    main()
