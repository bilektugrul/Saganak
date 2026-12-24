"""Runs the yt-dlp file named by the first argument, from a compiled copy it keeps beside it."""

import atexit
import importlib.util
import marshal
import os
import runpy
import sys
import zipfile

EXTRACTORS = "yt_dlp/extractor/"
COMPILED = {"__init__.py", "common.py", "extractors.py", "_extractors.py", "lazy_extractors.py", "generic.py"}


def usage():
    try:
        import resource
    except ImportError:
        return
    parts = []
    for name, who in ("python", resource.RUSAGE_SELF), ("js", resource.RUSAGE_CHILDREN):
        used = resource.getrusage(who)
        parts.append(f"{name} {used.ru_utime + used.ru_stime:.1f} s {used.ru_maxrss // 1024} MB")
    print("saganak-usage: " + ", ".join(parts), file=sys.stderr, flush=True)


def compiles(name):
    if not name.endswith(".py"):
        return False
    rest = name.removeprefix(EXTRACTORS)
    return rest == name or "/" in rest or rest in COMPILED


def prepared(source):
    target = f"{source}.{sys.implementation.cache_tag}.zip"
    if os.path.exists(target):
        return target
    part = f"{target}.{os.getpid()}.part"
    # Flag 1: a hash based file that is never checked against its source.
    header = importlib.util.MAGIC_NUMBER + (1).to_bytes(4, "little") + bytes(8)
    with zipfile.ZipFile(source) as old, zipfile.ZipFile(part, "w", zipfile.ZIP_DEFLATED) as new:
        for name in old.namelist():
            data = old.read(name)
            if compiles(name):
                data = header + marshal.dumps(compile(data, name, "exec", dont_inherit=True))
                name += "c"
            new.writestr(name, data)
    os.replace(part, target)
    return target


atexit.register(usage)
program = sys.argv[1]
sys.argv = [program, *sys.argv[2:]]
runpy.run_path(prepared(program), run_name="__main__")
