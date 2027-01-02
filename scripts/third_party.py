"""Writes the open-source libraries the desktop and Android apps ship with, and their licenses, for their About screens.

Run from the repository root: python scripts/third_party.py

The texts come from the crates themselves. Those of other libraries, and of crates that come without one, are in
scripts/licenses; a crate that isn't named here gets the usual text of its license with its authors, and is printed.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

LICENSES = Path("scripts/licenses")
FFMPEG = "../../android/ffmpeg/COPYING"

# What a crate's repository has and its package doesn't, by how its name begins.
LEFT_OUT = {
    "accesskit": ["accesskit-apache", "accesskit-mit", "accesskit-chromium"],
    "alloc-stdlib": ["alloc-stdlib"],
    "clipboard-win": ["boost"],
    "lyon_": ["lyon-apache", "lyon-mit"],
    "profiling": ["profiling-apache", "profiling-mit"],
    "rspolib": ["rspolib"],
    "skia-": ["rust-skia", "skia"],
    "spirv": ["rspirv"],
    "taffy": ["taffy"],
    "uniffi": ["uniffi"],
}
# Code that isn't built, and licenses that weren't chosen where there are several.
UNUSED = re.compile(r"(^|/)(tests?|benches|examples|fuzz|sqlcipher)/|^zstd/COPYING$|/GPL-3\.0-only|Slint-Software|/CC-BY-ND")
TEXT = re.compile(r"^(.*[-_.])?(licen[cs]es?|copying|copyright|notice|unlicense|patents)([-_.].*)?$", re.IGNORECASE)

SHARED = [
    {"name": "Boost", "version": "1.91.0", "license": "BSL-1.0", "url": "https://www.boost.org", "texts": ["boost"]},
    {"name": "DB-IP IP to Country Lite (shortened)", "version": "", "license": "CC-BY-4.0", "url": "https://db-ip.com/db/download/ip-to-country-lite", "texts": ["cc-by-4.0"]},
    {"name": "ed25519", "version": "", "license": "Zlib", "url": "https://github.com/orlp/ed25519", "texts": ["ed25519"]},
    {"name": "FFmpeg", "version": "", "license": "LGPL-2.1-or-later", "url": "https://ffmpeg.org", "texts": [FFMPEG + ".LGPLv2.1"]},
    {"name": "libtorrent", "version": "2.1.3", "license": "BSD-3-Clause", "url": "https://libtorrent.org", "texts": ["libtorrent"]},
    {"name": "puff", "version": "", "license": "Zlib", "url": "https://github.com/madler/zlib", "texts": ["puff"]},
    {"name": "try_signal", "version": "", "license": "BSD-3-Clause", "url": "https://github.com/arvidn/try_signal", "texts": ["try_signal"]},
    {"name": "Unicode CLDR", "version": "49.1.0", "license": "Unicode-3.0", "url": "https://cldr.unicode.org", "texts": ["cldr"]},
]

DESKTOP = [
    {"name": "flag-icons", "version": "7.10.0", "license": "MIT", "url": "https://github.com/lipis/flag-icons", "texts": ["flag-icons"]},
    {"name": "Microsoft Visual C++ runtime", "version": "", "license": "Microsoft Software License Terms", "url": "https://visualstudio.microsoft.com/license-terms/", "texts": ["visual-cpp-runtime"]},
]

ANDROID = [
    {"name": "AndroidX and Jetpack Compose", "version": "", "license": "Apache-2.0", "url": "https://developer.android.com/jetpack/androidx", "texts": ["androidx"]},
    {"name": "bzip2", "version": "1.0.8", "license": "bzip2-1.0.6", "url": "https://sourceware.org/bzip2/", "texts": ["bzip2"]},
    {"name": "Compose Multiplatform", "version": "", "license": "Apache-2.0", "url": "https://github.com/JetBrains/compose-multiplatform", "texts": ["compose-multiplatform"]},
    {"name": "JNA", "version": "5.17.0", "license": "Apache-2.0 OR LGPL-2.1-or-later", "url": "https://github.com/java-native-access/jna", "texts": ["jna", "androidx"]},
    {"name": "Kotlin", "version": "", "license": "Apache-2.0", "url": "https://kotlinlang.org", "texts": ["kotlin", "kotlin-notice"]},
    {"name": "kotlinx.coroutines", "version": "", "license": "Apache-2.0", "url": "https://github.com/Kotlin/kotlinx.coroutines", "texts": ["kotlinx-coroutines"]},
    {"name": "kotlinx.serialization", "version": "", "license": "Apache-2.0", "url": "https://github.com/Kotlin/kotlinx.serialization", "texts": ["kotlinx-serialization"]},
    {"name": "LAME", "version": "", "license": "LGPL-2.0-or-later", "url": "https://lame.sourceforge.io", "texts": [FFMPEG + ".LAME"]},
    {"name": "OpenSSL", "version": "3.5.10", "license": "Apache-2.0", "url": "https://openssl-library.org", "texts": ["openssl"]},
    {"name": "Opus", "version": "", "license": "BSD-3-Clause", "url": "https://opus-codec.org", "texts": [FFMPEG + ".OPUS"]},
    {"name": "Python", "version": "3.15.3", "license": "PSF-2.0", "url": "https://www.python.org", "texts": ["python"]},
    {"name": "QuickJS-ng", "version": "0.19.0", "license": "MIT", "url": "https://github.com/quickjs-ng/quickjs", "texts": ["quickjs-ng"]},
    {"name": "XZ Utils", "version": "", "license": "0BSD, public domain", "url": "https://tukaani.org/xz/", "texts": ["xz", "xz-0bsd"]},
    {"name": "Zstandard", "version": "1.6.0", "license": "BSD-3-Clause", "url": "https://github.com/facebook/zstd", "texts": ["zstd"]},
]


def shipped(crate):
    """The license texts in a crate's package."""
    folder = Path(crate["manifest_path"]).parent
    found = [f for f in sorted(folder.rglob("*")) if f.is_file() and f.suffix.lower() not in (".rs", ".toml", ".json", ".py")]
    found = [(f.relative_to(folder).as_posix(), f) for f in found]
    inside = [f for name, f in found if (TEXT.match(f.name) or f.parent.name.lower() == "licenses") and not UNUSED.search(name)]
    texts = [f.read_text("utf-8-sig", errors="replace") for f in inside]
    # Shorter ones only name a license, or the file a link led to.
    return [t for t in texts if len(t) > 200]


def usual(crate):
    """The usual text of a crate's license, in its authors' names."""
    print(f"  {crate['name']} {crate['version']} ({crate['license']}) comes without a text")
    name = next((n for n in ("MIT", "BSD-3-Clause") if n in crate["license"]), None)
    if not name:
        sys.exit("Put its text into scripts/licenses and name it in LEFT_OUT")
    authors = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in crate["authors"]) or f"The {crate['name']} authors"
    return [local(name.lower()).replace("{copyright}", f"Copyright (c) {authors}")]


def local(name):
    path = LICENSES / name
    return (path if path.exists() else path.with_name(path.name + ".txt")).read_text("utf-8-sig")


def texts_of(crate):
    left_out = next((names for start, names in LEFT_OUT.items() if crate["name"].startswith(start)), None)
    return shipped(crate) or ([local(n) for n in left_out] if left_out else usual(crate))


def crates(root, platform):
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", platform],
        check=True, capture_output=True, text=True, encoding="utf-8").stdout)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    workspace = set(meta["workspace_members"])
    start = next(i for i in workspace if packages[i]["name"] == root)
    seen, todo = set(), [start]
    while todo:
        node = nodes[todo.pop()]
        for dep in node["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]) and dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                todo.append(dep["pkg"])
    return [{
        "name": p["name"],
        "version": p["version"],
        "license": p.get("license") or "see repository",
        "url": p.get("repository") or p.get("homepage") or f"https://crates.io/crates/{p['name']}",
        "texts": texts_of(p),
    } for i, p in ((i, packages[i]) for i in seen) if i not in workspace]


def tidy(text):
    return "\n".join(line.rstrip() for line in text.replace("\x0c", "\n").splitlines()).strip("\n")


def save(path, what):
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(what, f, ensure_ascii=False, indent=1)
        f.write("\n")


def named(libraries):
    return [{**l, "texts": [local(name) for name in l["texts"]]} for l in libraries]


def write(folder, libraries):
    """Each text once, and for each library which ones are its own."""
    libraries = sorted(libraries, key=lambda l: (l["name"].lower(), l["version"]))
    texts, places = [], {}
    for library in libraries:
        numbers = []
        for text in library["texts"]:
            text = tidy(text)
            same = " ".join(text.split())
            if same not in places:
                places[same] = len(texts)
                texts.append(text)
            if places[same] not in numbers:
                numbers.append(places[same])
        library["texts"] = numbers
    save(f"{folder}/third-party.json", libraries)
    save(f"{folder}/third-party-licenses.json", texts)
    print(folder, len(libraries), "libraries,", len(texts), "texts")


write("crates/saganak-desktop/assets", crates("saganak-desktop", "x86_64-pc-windows-msvc") + named(DESKTOP + SHARED))
write("android/ui/src/commonMain/composeResources/files",
      crates("saganak-ffi", "aarch64-linux-android") + named(ANDROID + SHARED))
