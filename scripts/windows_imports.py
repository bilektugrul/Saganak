"""Fails when a Windows program asks for a library that is neither part of Windows nor beside it.

python scripts/windows_imports.py <folder or file>...   The files of a folder may use each other; a single file has nothing.
"""
import struct
import sys
from pathlib import Path

WINDOWS = set("""
advapi32 avrt bcrypt bcryptprimitives cfgmgr32 combase comctl32 comdlg32 crypt32 d3d11 d3d12 d3dcompiler_47 dbghelp dcomp
dnsapi dwmapi dwrite dxgi gdi32 imm32 iphlpapi kernel32 mpr msi msimg32 mswsock ncrypt netapi32 normaliz ntdll ole32 oleacc
oleaut32 opengl32 pdh powrprof propsys psapi rpcrt4 secur32 setupapi shcore shell32 shlwapi urlmon user32 userenv
uiautomationcore uxtheme version winhttp winmm winspool.drv wintrust ws2_32 wtsapi32
""".split())


def imports(path):
    """The libraries in the import table and in the one of those loaded at their first use."""
    data = path.read_bytes()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    sections, optional = struct.unpack_from("<H", data, pe + 6)[0], struct.unpack_from("<H", data, pe + 20)[0]
    wide = struct.unpack_from("<H", data, pe + 24)[0] == 0x20B
    table = [struct.unpack_from("<IIII", data, pe + 24 + optional + 40 * i + 8) for i in range(sections)]

    def offset(address):
        for size, start, raw_size, raw in table:
            if start <= address < start + max(size, raw_size):
                return address - start + raw
        raise ValueError(f"{path}: {address:#x} is in no section")

    def name(address):
        at = offset(address)
        return data[at:data.index(b"\0", at)].decode("ascii").lower()

    directories = pe + 24 + (112 if wide else 96)
    found = set()
    for index, step, position in ((1, 20, 12), (13, 32, 4)):
        address = struct.unpack_from("<I", data, directories + 8 * index)[0]
        if not address:
            continue
        at = offset(address)
        while struct.unpack_from("<I", data, at + position)[0]:
            found.add(name(struct.unpack_from("<I", data, at + position)[0]))
            at += step
    return found


def known(library):
    return library.removesuffix(".dll") in WINDOWS or library.startswith(("api-ms-win-", "ext-ms-"))


def problems(path):
    files = sorted(p for p in path.iterdir() if p.suffix.lower() in (".exe", ".dll")) if path.is_dir() else [path]
    if not any(p.suffix.lower() == ".exe" for p in files):
        yield f"{path} has no program"
    beside = {p.name.lower() for p in files} if path.is_dir() else set()
    for file in files:
        asked = imports(file)
        print(f"{file}: {' '.join(sorted(asked))}")
        if not asked:
            yield f"{file} asks for nothing, so it wasn't read right"
        for library in sorted(asked):
            if not known(library) and library not in beside:
                yield f"{file} asks for {library}, which neither Windows nor the package has"


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    bad = [line for path in map(Path, sys.argv[1:]) for line in problems(path)]
    print(*bad, sep="\n")
    sys.exit(bool(bad))
