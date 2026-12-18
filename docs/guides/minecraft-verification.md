# In-Game Verification (Minecraft)

The examples in `crates/cantera-py/examples/` are verified manually in Minecraft Java because automated tests cannot observe how the game interprets every block state.

## Preparation

```sh
.venv/Scripts/python crates/cantera-py/examples/_generar_todos.py
```

This writes `casa`, `torre`, `castillo`, `pueblo`, and `ciudad` as both `.litematic` and `.schem` in `local/verificacion/` (untracked). Output from the last run:

| Example | Blocks | `w.check()` | Export warnings |
| --- | ---: | ---: | ---: |
| `casa` | 381 | 0 | 0 |
| `torre` | 1,334 | 0 | 0 |
| `castillo` | 43,758 | 0 | 0 |
| `pueblo` | 1,060,653 | 0 | 0 |
| `ciudad` | 6,443,482 | 0 | 0 |

## Automated Round-Trip Check

All 10 files in `local/verificacion/` were read back and pasted into an empty `World`: every block and its properties (stair facing and half, door halves, fence connections) match the original example exactly, and `w.check()` reports 0 issues.

## Manual Steps (Minecraft Java + Litematica + WorldEdit)

1. Create a flat creative world in your target Minecraft version.
2. Copy `local/verificacion/*.litematic` to `schematics/` (Litematica) and `*.schem` to `config/worldedit/schematics/` (WorldEdit).
3. Paste each `.litematic` with Litematica and each `.schem` with `//schem load <name>` and `//paste` in an open area.
4. Work through the checklist below.

## Per-Example Checklist

Repeat for `casa`, `torre`, `castillo`, `pueblo`, and `ciudad` in both `.litematic` and `.schem`:

- [x] Loads with no unknown or missing block warnings.
- [x] Stairs have the correct facing and half (`top`/`bottom`); roofs close with no gaps.
- [x] Rotated doors open on the right side and have both halves.
- [x] Fences, walls, and glass panes connect to their neighbors.
- [x] Nothing floating (matches `w.check()` returning 0 issues).
- [x] Material palette matches the `w.materials("md")` summary.
- [x] Signs and chests (in `casa`) preserve text and contents.

| Example | `.litematic` | `.schem` | Defects |
| --- | :---: | :---: | --- |
| `casa` | OK | OK | Unconnected panes and door flush with floor (both fixed) |
| `torre` | OK | OK | none |
| `castillo` | OK | OK | none |
| `pueblo` | OK | OK | none |
| `ciudad` | OK | OK | none |

## Result (2026-12-13)

All 10 files were loaded in Minecraft Java 1.21.11 (Litematica and WorldEdit). The first pass found two defects in `casa`, each fixed with a regression test:

- Glass panes appeared disconnected because the examples did not call `w.connect()` (`99876e3`).
- The door opened against a floor block; it now sits at walking height with two entry steps (`e00fd3a`).

No further defects were found after regenerating the files.

## If You Find a Defect

Add a regression test in the affected crate first (for example `crates/cantera-world/src/orient.rs`), fix the bug, and commit one fix per defect.
