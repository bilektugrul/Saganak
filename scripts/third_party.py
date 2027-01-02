"""Writes the open-source libraries the desktop and Android apps ship with, and their licenses, for their About screens.

Run from the repository root: python scripts/third_party.py
"""

import json
import subprocess

SHARED = [
    {"name": "Boost", "version": "1.91.0", "license": "BSL-1.0", "url": "https://www.boost.org"},
    {"name": "DB-IP IP to Country Lite (shortened)", "version": "", "license": "CC-BY-4.0", "url": "https://db-ip.com/db/download/ip-to-country-lite"},
    {"name": "ed25519", "version": "", "license": "Zlib", "url": "https://github.com/orlp/ed25519"},
    {"name": "FFmpeg", "version": "", "license": "LGPL-2.1-or-later", "url": "https://ffmpeg.org"},
    {"name": "libtorrent", "version": "2.1.3", "license": "BSD-3-Clause", "url": "https://libtorrent.org"},
    {"name": "puff", "version": "", "license": "Zlib", "url": "https://github.com/madler/zlib"},
    {"name": "try_signal", "version": "", "license": "BSD-3-Clause", "url": "https://github.com/arvidn/try_signal"},
    {"name": "Unicode CLDR", "version": "49.1.0", "license": "Unicode-3.0", "url": "https://cldr.unicode.org"},
]

DESKTOP = [
    {"name": "flag-icons", "version": "7.10.0", "license": "MIT", "url": "https://github.com/lipis/flag-icons"},
    {"name": "Microsoft Visual C++ runtime", "version": "", "license": "Microsoft Software License Terms", "url": "https://visualstudio.microsoft.com/license-terms/"},
]

ANDROID = [
    {"name": "AndroidX and Jetpack Compose", "version": "", "license": "Apache-2.0", "url": "https://developer.android.com/jetpack/androidx"},
    {"name": "bzip2", "version": "1.0.8", "license": "bzip2-1.0.6", "url": "https://sourceware.org/bzip2/"},
    {"name": "Compose Multiplatform", "version": "", "license": "Apache-2.0", "url": "https://github.com/JetBrains/compose-multiplatform"},
    {"name": "JNA", "version": "5.17.0", "license": "Apache-2.0 OR LGPL-2.1-or-later", "url": "https://github.com/java-native-access/jna"},
    {"name": "Kotlin", "version": "", "license": "Apache-2.0", "url": "https://kotlinlang.org"},
    {"name": "kotlinx.coroutines", "version": "", "license": "Apache-2.0", "url": "https://github.com/Kotlin/kotlinx.coroutines"},
    {"name": "kotlinx.serialization", "version": "", "license": "Apache-2.0", "url": "https://github.com/Kotlin/kotlinx.serialization"},
    {"name": "LAME", "version": "", "license": "LGPL-2.0-or-later", "url": "https://lame.sourceforge.io"},
    {"name": "OpenSSL", "version": "3.5.10", "license": "Apache-2.0", "url": "https://openssl-library.org"},
    {"name": "Opus", "version": "", "license": "BSD-3-Clause", "url": "https://opus-codec.org"},
    {"name": "Python", "version": "3.15.3", "license": "PSF-2.0", "url": "https://www.python.org"},
    {"name": "QuickJS-ng", "version": "0.19.0", "license": "MIT", "url": "https://github.com/quickjs-ng/quickjs"},
    {"name": "XZ Utils", "version": "", "license": "0BSD, public domain", "url": "https://tukaani.org/xz/"},
    {"name": "Zstandard", "version": "1.6.0", "license": "BSD-3-Clause", "url": "https://github.com/facebook/zstd"},
]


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
    } for i, p in ((i, packages[i]) for i in seen) if i not in workspace]


def write(path, libraries):
    libraries = sorted(libraries, key=lambda l: (l["name"].lower(), l["version"]))
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(libraries, f, ensure_ascii=False, indent=1)
        f.write("\n")
    print(path, len(libraries), "libraries")


write("crates/saganak-desktop/assets/third-party.json", crates("saganak-desktop", "x86_64-pc-windows-msvc") + DESKTOP + SHARED)
write("android/ui/src/commonMain/composeResources/files/third-party.json",
      crates("saganak-ffi", "aarch64-linux-android") + ANDROID + SHARED)
