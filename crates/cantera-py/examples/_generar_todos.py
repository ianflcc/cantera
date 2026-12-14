"""Builds the five bundled examples and saves each as .litematic and .schem
in `local/verificacion/`, ready to paste into a flat creative world.

    python crates/cantera-py/examples/_generar_todos.py [output-folder]

Prints one line per example: blocks, issues found by `w.check()` and any
warnings the export raised, so what loads cleanly is known before opening
Minecraft. See docs/proximos-pasos/verificacion-minecraft.md.
"""

import importlib
import sys
import warnings
from pathlib import Path

import cantera as c

EXAMPLES = ["casa", "torre", "castillo", "pueblo", "ciudad"]


def main(out_dir):
    out_dir.mkdir(parents=True, exist_ok=True)
    sys.path.insert(0, str(Path(__file__).parent))
    clean = True
    for name in EXAMPLES:
        w = importlib.import_module(name).build()
        issues = w.check()
        n_issues = len(issues.issues) if hasattr(issues, "issues") else len(list(issues))
        notes = []
        for ext in ("litematic", "schem"):
            with warnings.catch_warnings(record=True) as caught:
                warnings.simplefilter("always", c.CanteraWarning)
                w.save(out_dir / f"{name}.{ext}")
            notes += [str(x.message) for x in caught]
        blocks = w.stats().blocks
        print(f"{name:9} {blocks:>9} blocks  {n_issues:>3} issues  {len(notes):>2} warnings")
        for note in notes:
            print(f"          warning: {note}")
        clean = clean and not notes
    print(f"\n{len(EXAMPLES) * 2} files in {out_dir}")
    return 0 if clean else 1


if __name__ == "__main__":
    folder = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("local/verificacion")
    sys.exit(main(folder))
