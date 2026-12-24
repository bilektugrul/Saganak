"""Packs Python's standard library, compiled, into one uncompressed zip.

pack_stdlib.py <output> <lib/python3.15 folder> [the same folder for other ABIs...]
"""

import importlib._bootstrap_external
import os
import sys
import zipfile

SKIPPED_DIRS = {
    "test",
    "idlelib",
    "tkinter",
    "turtledemo",
    "ensurepip",
    "pydoc_data",
    "lib-dynload",
    "site-packages",
    "__pycache__",
}
SKIPPED_FILES = {"turtle.py"}
DATE = (2000, 1, 1, 0, 0, 0)


def sources(root):
    for folder, dirs, files in os.walk(root):
        dirs[:] = sorted(d for d in dirs if d not in SKIPPED_DIRS and not d.startswith("config-"))
        for file in sorted(files):
            if file.endswith(".py") and file not in SKIPPED_FILES:
                path = os.path.join(folder, file)
                yield os.path.relpath(path, root).replace(os.sep, "/"), path


def add(out, name, path):
    with open(path, "rb") as file:
        code = compile(file.read(), name, "exec", dont_inherit=True)
    data = importlib._bootstrap_external._code_to_hash_pyc(code, bytes(8), False)
    out.writestr(zipfile.ZipInfo(name + "c", DATE), bytes(data))


def main():
    if sys.version_info[:2] != (3, 15):
        sys.exit("Compiling the library for Python 3.15 needs Python 3.15")
    output, first, *others = sys.argv[1:]
    with zipfile.ZipFile(output, "w", zipfile.ZIP_STORED) as out:
        for name, path in sources(first):
            add(out, name, path)
        for root in others:
            for file in sorted(os.listdir(root)):
                if file.startswith("_sysconfigdata_") and file.endswith(".py") and file + "c" not in out.namelist():
                    add(out, file, os.path.join(root, file))


main()
