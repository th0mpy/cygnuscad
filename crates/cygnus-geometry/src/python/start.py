"""Runs a design written in Python and hands the result to OpenSCAD.

Each side sends one line of JSON at a time. The real input and output are kept
for that, so that whatever a design reads or prints does not get in between.
"""
import io
import json
import os
import sys
import traceback
import types

_in = os.fdopen(os.dup(0), "r", encoding="utf-8")
_out = os.fdopen(os.dup(1), "w", encoding="utf-8")
os.dup2(os.open(os.devnull, os.O_RDONLY), 0)
os.dup2(2, 1)


def _send(message):
    _out.write(json.dumps(message) + "\n")
    _out.flush()


def _ask(message):
    _send(message)
    answer = json.loads(_in.readline())
    if "error" in answer:
        raise RuntimeError(answer["error"])
    return answer["result"]


def _run(job):
    module = types.ModuleType("openscad", "OpenSCAD Python Module")
    module._ask = _ask
    sys.modules["openscad"] = module
    exec(compile(job["module"], "<openscad>", "exec"), module.__dict__)

    path = job["path"]
    sys.path[:] = [p for p in sys.path if p] + job["folders"]
    sys.argv = [path]
    main = types.ModuleType("__main__")
    main.__file__ = path
    main.t = job["time"]
    sys.modules["__main__"] = main

    old = sys.stdin, sys.stdout, sys.stderr
    sys.stdin, sys.stdout, sys.stderr = io.StringIO(""), io.StringIO(), io.StringIO()
    error, calls, line = "", "", 0
    try:
        exec(compile(job["source"], path, "exec"), main.__dict__)
    except SystemExit as e:
        if e.code not in (None, 0):
            error = "SystemExit: %s" % (e.code,)
    except BaseException as e:
        # Without the lines of this file at the start.
        frames = traceback.extract_tb(e.__traceback__)[1:]
        own = [f.lineno for f in frames if f.filename == path]
        line = own[-1] if own else 0
        if isinstance(e, SyntaxError) and e.filename == path:
            line = e.lineno or 0
        error = "%s: %s" % (type(e).__name__, e.msg if isinstance(e, SyntaxError) else e)
        # How it got there is of interest only within the design.
        if len([f for f in frames if f.filename != "<openscad>"]) > 1:
            calls = "".join(traceback.format_list(frames))
    printed, warned = sys.stdout.getvalue(), sys.stderr.getvalue()
    sys.stdin, sys.stdout, sys.stderr = old
    shown = module._shown
    _send({
        "design": "" if shown is None else module._design(shown),
        "printed": printed,
        "warned": warned + calls,
        "error": error,
        "line": line,
    })


_send({"version": "Python %d.%d.%d" % sys.version_info[:3]})
_run(json.loads(_in.readline()))
