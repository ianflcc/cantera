# Examples

Each example has a `build()` that returns a `World` and can be run as a
script. Run them from this folder (the castle imports the tower, the village
imports the house):

```sh
python casa.py casa.litematic
cantera run castillo.py -o castillo.litematic
```

| File | What it shows | Size |
|---|---|---|
| `castle.py` | The first example: curtain walls, four round towers with domes, a stepped keep. Plain script, no `build()`. | 33 069 blocks |
| `casa.py` | A house with log frame, windows, a two-half door, a bed, a wall torch and a stair roof. Pass `at=` to place it anywhere. | 380 blocks |
| `torre.py` | A round tower: hollow shell, floors, a ladder, arrow slits, battlements through one `set_many`, a cone roof. | 1 334 blocks |
| `castillo.py` | A castle built from `torre.build()` on the four corners, a gate, a keep with a door. | 43 758 blocks |
| `pueblo.py` | A village: noise terrain levelled under each lot, streets, one house per lot with `paste_many`, lamp posts and trees. Needs numpy. | 160 x 160, 1.06 M blocks |
| `ciudad.py` | A city: office towers of three heights, parks, avenues and lamp posts. `build(size=2000)` for the full size: 252 M blocks, 2.1 s and 69 MB to build, and `check()` takes about 19 s. Needs numpy. | 320 x 320, 6.4 M blocks |
| `mirador.py` | A pavilion with an arched gate, a hip roof, a round tower and a glass dome, built with `arch`, `roof`, `dome` and `torus`. | 812 blocks |
| `terreno.py` | A large terrain: noise heightmap with grass/sand, dirt, stone layers and water at sea level. Optional first argument sets the side length (2000 by default). Needs numpy. | 2000 x 2000 |

`castle.py` is kept because the `cantera run` tests of the CLI and Python
run it; `castillo.py` is the version that is checked by the test suite.

## They are tests

`tests/test_examples.py` builds every example and asserts that:

- `check()` finds nothing,
- building twice gives the same `fingerprint()`, and so does another process,
- `casa.py` saves a `.litematic` without warnings.

While writing them, `check()` found real mistakes: an arrow slit carved behind
a ladder (`torre.py`), and lamp posts placed at the height of a different
column so they floated (`pueblo.py`). If you change an example, run
`python -m pytest crates/cantera-py/tests/test_examples.py`.

`pueblo.py` only uses calls described in `cantera.guide()`, on purpose: it is
the check that the guide is enough to build a village.
