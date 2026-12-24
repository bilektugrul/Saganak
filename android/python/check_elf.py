"""Checks that the libraries load on devices with 16 KB pages and need nothing Android doesn't have.

check_elf.py <llvm-readelf> <abi> <files...>
"""

import os
import re
import subprocess
import sys

PAGE = 0x4000
NEEDED = {
    f"lib{name}.so"
    for name in ("c", "m", "dl", "log", "z", "python3.15", "crypto_python", "ssl_python")
}


def segments(readelf, file):
    text = subprocess.run([readelf, "-lW", file], check=True, capture_output=True, text=True).stdout
    for line in text.splitlines():
        words = line.split()
        if words and words[0] in ("LOAD", "GNU_RELRO"):
            start, size = int(words[2], 16), int(words[5], 16)
            yield words[0], start, start + size, int(words[-1], 16)


def problems(readelf, file):
    """Pairs of a problem and whether python.org's own files may have it."""
    found = list(segments(readelf, file))
    loads = [s for s in found if s[0] == "LOAD"]
    if not loads:
        yield "no LOAD segments", False
    for _, _, _, align in loads:
        if align < PAGE:
            yield f"a LOAD segment is aligned to {align:#x}", False
    for kind, start, end, _ in found:
        if kind == "GNU_RELRO" and end % PAGE and any(a <= start < b and b > end for _, a, b, _ in loads):
            yield f"GNU_RELRO ends at {end:#x}, inside a 16 KB page", True


def main():
    readelf, abi, *files = sys.argv[1:]
    failed = False
    for file in files:
        name = os.path.basename(file)
        dynamic = subprocess.run([readelf, "-dW", file], check=True, capture_output=True, text=True).stdout
        for library in re.findall(r"\(NEEDED\).*\[(.+?)\]", dynamic):
            if library not in NEEDED:
                print(f"::error::{abi}/{name} needs {library}")
                failed = True
        if abi not in ("arm64-v8a", "x86_64"):
            continue
        for problem, official_may in problems(readelf, file):
            warns = official_may and not name.startswith("libsaganak_")
            print(f"::{'warning' if warns else 'error'}::{abi}/{name}: {problem}")
            failed = failed or not warns
    sys.exit(1 if failed else 0)


main()
