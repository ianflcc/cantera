"""Runs a build script for `cantera run script.py -o out.litematic`.

The CLI starts `python -m cantera._run script.py [args...]` with
CANTERA_OUTPUT (and CANTERA_MC_VERSION) in the environment; scripts then call
`w.save()` with no path, or `w.save("their/own.litematic")`.
"""

import os
import runpy
import sys
import time
import traceback


def main(argv):
    if not argv:
        print("usage: python -m cantera._run script.py [args...]", file=sys.stderr)
        return 2
    script, args = argv[0], argv[1:]
    if not os.path.isfile(script):
        print(f"cantera run: {script}: no such file", file=sys.stderr)
        return 2
    output = os.environ.get("CANTERA_OUTPUT")
    sys.argv = [script, *args]
    sys.path.insert(0, os.path.dirname(os.path.abspath(script)))
    started = time.time()
    try:
        runpy.run_path(script, run_name="__main__")
    except SystemExit as e:
        if e.code not in (None, 0):
            raise
    except KeyboardInterrupt:
        print("cantera run: interrupted", file=sys.stderr)
        return 130
    except BaseException:
        # Print the traceback without this runner's own frames.
        etype, evalue, tb = sys.exc_info()
        while tb is not None and tb.tb_frame.f_code.co_filename != os.path.abspath(script):
            tb = tb.tb_next
        traceback.print_exception(etype, evalue, tb or evalue.__traceback__)
        return 1
    if output and not (os.path.exists(output) and os.path.getmtime(output) >= started - 1):
        print(
            f"cantera run: the script finished but {output} was not written; "
            "end it with w.save() (no arguments) or w.save(\"somefile.litematic\")",
            file=sys.stderr,
        )
        return 3
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
