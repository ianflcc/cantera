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


def script_traceback(script, evalue, tb):
    """`tb` without the runner's own frames: it starts at the script (runpy
    names its code with the path as it was given)."""
    names = {script, os.path.abspath(script)}
    start = tb
    while start is not None and start.tb_frame.f_code.co_filename not in names:
        start = start.tb_next
    if start is None:
        # A syntax error has no script frame, only the runner's.
        start = None if isinstance(evalue, SyntaxError) else tb
    return start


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
        etype, evalue, tb = sys.exc_info()
        traceback.print_exception(etype, evalue, script_traceback(script, evalue, tb))
        return 1
    if output:
        written = False
        if os.path.isfile(output) and os.path.getmtime(output) >= started - 1:
            written = True
        elif os.path.isdir(output):
            # World folder (`region/*.mca`) or split `.litematic` folder.
            for root, _dirs, files in os.walk(output):
                if any(
                    os.path.getmtime(os.path.join(root, f)) >= started - 1
                    for f in files
                ):
                    written = True
                    break
        if not written:
            print(
                f"cantera run: the script finished but {output} was not written; "
                "end it with w.save() (no arguments) or w.save(\"somefile.litematic\")",
                file=sys.stderr,
            )
            return 3
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
