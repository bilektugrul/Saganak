#!/usr/bin/env python3
"""The libtorrent the torrent engine is linked with.

python scripts/libtorrent.py fetch <target>...   downloads the library built on GitHub, into target/libtorrent
python scripts/libtorrent.py build <target>      builds it here instead; needs CMake, Ninja and a C++17 compiler

"host" stands for this computer's own target.
"""
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NATIVE = ROOT / "native" / "libtorrent"
PINS = json.loads((NATIVE / "libtorrent.json").read_text("utf-8"))
RELEASE = PINS["release"]
OUT = ROOT / "target" / "libtorrent" / RELEASE
RELEASES = "https://github.com/bilektugrul/Saganak/releases/download"

OPTIONS = """
-DBUILD_SHARED_LIBS=OFF -DCMAKE_BUILD_TYPE=Release -DCMAKE_CXX_STANDARD=17 -DCMAKE_CXX_STANDARD_REQUIRED=ON
-DCMAKE_POSITION_INDEPENDENT_CODE=ON -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreadedDLL -DCMAKE_POLICY_DEFAULT_CMP0091=NEW
-DCMAKE_POLICY_DEFAULT_CMP0167=OLD -DBoost_NO_BOOST_CMAKE=ON
-Dstatic_runtime=OFF -Ddeprecated-functions=OFF -Dwebtorrent=OFF -Di2p=OFF -Dmmap-disk-io=OFF -Dmutable-torrents=OFF
-Dshare-mode=OFF -Dlogging=OFF -Dpredictive-pieces=OFF -Dencryption=ON -Ddht=ON -Dextensions=ON -Dstreaming=ON
-Dsuper-seeding=ON -Dgnutls=OFF -Dbuild_tests=OFF -Dbuild_examples=OFF -Dbuild_tools=OFF -Dpython-bindings=OFF
-DCMAKE_DISABLE_FIND_PACKAGE_OpenSSL=ON -DCMAKE_DISABLE_FIND_PACKAGE_GnuTLS=ON -DCMAKE_DISABLE_FIND_PACKAGE_LibGcrypt=ON
""".split()

GUARDED = "-fstack-protector-strong -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=2 -ffunction-sections -fdata-sections"
LINUX = GUARDED + " -D_GLIBCXX_ASSERTIONS"
ANDROID = {"aarch64-linux-android": "arm64-v8a", "armv7-linux-androideabi": "armeabi-v7a", "x86_64-linux-android": "x86_64"}
WINDOWS = {"x86_64-pc-windows-msvc": "x64", "aarch64-pc-windows-msvc": "x64_arm64", "i686-pc-windows-msvc": "x64_x86"}
CROSS = {
    "i686-unknown-linux-gnu": ("i686-linux-gnu", "i686", LINUX + " -msse2"),
    "armv7-unknown-linux-gnueabihf": ("arm-linux-gnueabihf", "armv7l", LINUX),
}


def download(url, digest, folder):
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / url.rsplit("/", 1)[1]
    if not path.exists():
        with urllib.request.urlopen(url) as answer, open(path.with_suffix(".new"), "wb") as out:
            shutil.copyfileobj(answer, out)
        path.with_suffix(".new").replace(path)
    found = hashlib.sha256(path.read_bytes()).hexdigest()
    if found != digest:
        path.unlink()
        sys.exit(f"{path.name} has the hash {found} instead of {digest}")
    return path


def unpack(archive, folder, wanted=lambda name: True):
    with tarfile.open(archive) as tar:
        for member in tar:
            target = (folder / member.name).resolve()
            if wanted(member.name) and folder.resolve() in target.parents and (member.isfile() or member.isdir()):
                tar.extract(member, folder)


def fetch(target):
    digest = PINS["libraries"].get(target)
    if not digest:
        sys.exit(f"There is no library for {target}; build it with: python scripts/libtorrent.py build {target}")
    folder = OUT / target
    mark = folder / "sha256"
    if mark.exists() and mark.read_text() == digest:
        return
    archive = download(f"{RELEASES}/{RELEASE}/{RELEASE}-{target}.tar.xz", digest, OUT / "archives")
    shutil.rmtree(folder, ignore_errors=True)
    unpack(archive, OUT)
    mark.write_text(digest)
    print(f"{target}: {folder}")


def patch(folder, patches):
    # Without a repository of its own git would look at the patched paths from this one's root and skip them.
    subprocess.run(["git", "init", "-q"], cwd=folder, check=True)
    for path in sorted(patches.glob("*.patch")):
        subprocess.run(["git", "-c", "core.autocrlf=false", "apply", "--whitespace=nowarn", str(path)], cwd=folder, check=True)


def sources(work):
    lt, boost = PINS["libtorrent"], PINS["boost"]
    source = work / f"libtorrent-rasterbar-{lt['version']}"
    if not source.exists():
        unpack(download(lt["url"], lt["sha256"], work), work)
        patch(source, NATIVE / "patches")
    headers = work / f"boost_{boost['version'].replace('.', '_')}"
    if not headers.exists():
        part = re.compile(r"^[^/]+/(boost/|LICENSE_1_0\.txt$)")
        unpack(download(boost["url"], boost["sha256"], work), work, lambda name: bool(part.match(name)))
        patch(headers, NATIVE / "patches" / "boost")
    return source, headers


def toolchain(target):
    """What CMake is told about the target, and the environment it runs in."""
    env = dict(os.environ)
    if target in WINDOWS:
        vswhere = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
        place = subprocess.run([vswhere, "-latest", "-products", "*", "-property", "installationPath"],
                               capture_output=True, text=True, check=True).stdout.strip()
        ready = Path(place) / "VC/Auxiliary/Build/vcvarsall.bat"
        said = subprocess.run(f'"{ready}" {WINDOWS[target]} >nul && set', shell=True, capture_output=True, text=True, check=True)
        # Python has the names in capitals; "Path" beside "PATH" would hide the compiler.
        env.update((name.upper(), value) for name, _, value in (line.partition("=") for line in said.stdout.splitlines()) if name)
        return ["-DCMAKE_CXX_FLAGS=/EHsc /guard:cf /Gy", "-DCMAKE_C_COMPILER=cl", "-DCMAKE_CXX_COMPILER=cl"] + (
            [] if target.startswith("x86_64") else
            ["-DCMAKE_SYSTEM_NAME=Windows", f"-DCMAKE_SYSTEM_PROCESSOR={'ARM64' if 'aarch64' in target else 'x86'}"]), env
    if target in ANDROID:
        ndk = Path(os.environ["ANDROID_NDK_HOME"])
        return [f"-DCMAKE_TOOLCHAIN_FILE={ndk / 'build/cmake/android.toolchain.cmake'}", f"-DANDROID_ABI={ANDROID[target]}",
                "-DANDROID_PLATFORM=android-26", "-DANDROID_STL=c++_shared", f"-DCMAKE_CXX_FLAGS={GUARDED} -g0"], env  # the NDK asks for -g
    if target in CROSS:
        gcc, processor, flags = CROSS[target]
        return [f"-DCMAKE_C_COMPILER={gcc}-gcc", f"-DCMAKE_CXX_COMPILER={gcc}-g++", "-DCMAKE_SYSTEM_NAME=Linux",
                f"-DCMAKE_SYSTEM_PROCESSOR={processor}", f"-DCMAKE_CXX_FLAGS={flags}"], env
    if target.endswith("-apple-darwin"):
        arch = "arm64" if target.startswith("aarch64") else "x86_64"
        return [f"-DCMAKE_OSX_ARCHITECTURES={arch}", "-DCMAKE_OSX_DEPLOYMENT_TARGET=11.0", f"-DCMAKE_CXX_FLAGS={GUARDED}"], env
    return [f"-DCMAKE_CXX_FLAGS={LINUX}"], env


def defines(build):
    """Every definition libtorrent itself was compiled with; its classes look different without them."""
    entry = next(e for e in json.loads((build / "compile_commands.json").read_text("utf-8"))
                 if e["file"].replace("\\", "/").endswith("/src/session_impl.cpp"))
    words = shlex.split(entry["command"], posix=os.name != "nt")
    found = [w.strip('"')[2:].replace('\\"', '"') for w in words if re.match(r'"?-D', w)]
    found = [d for d in found if not d.startswith(("TORRENT_BUILDING_LIBRARY", "_FORTIFY_SOURCE", "NDEBUG"))]
    for name in ["TORRENT_ABI_VERSION=100"] + ["_WIN32_WINNT=0x0A00"] * (os.name == "nt"):
        if name not in found:
            sys.exit(f"{name} isn't among the definitions: {found}")
    return found


def libraries(build):
    """What else has to be linked: processors without 64-bit atomics need a library for them."""
    return ["atomic"] if re.search(r"^HAVE_CXX_ATOMICS\d*_WITH_LIB:INTERNAL=1$", (build / "CMakeCache.txt").read_text("utf-8"), re.M) else []


def headers_used(build, boost, env):
    said = subprocess.run(["ninja", "-C", str(build), "-t", "deps"], capture_output=True, text=True, check=True, env=env).stdout
    root = boost.resolve()
    for line in {line.strip() for line in said.splitlines() if line.startswith("    ")}:
        path = Path(line)
        path = (path if path.is_absolute() else build / path).resolve()
        if root in path.parents:
            yield path.relative_to(root)


def build(target):
    work = ROOT / "target" / "libtorrent" / "build"
    source, boost = sources(work)
    made = work / target
    told, env = toolchain(target)
    subprocess.run(["cmake", "-G", "Ninja", "-S", str(NATIVE), "-B", str(made), f"-DLIBTORRENT_SOURCE={source.as_posix()}",
                    f"-DBoost_INCLUDE_DIR={boost.as_posix()}", *OPTIONS, *told], check=True, env=env)
    subprocess.run(["cmake", "--build", str(made)], check=True, env=env)
    folder = OUT / target
    shutil.rmtree(folder, ignore_errors=True)
    (folder / "lib").mkdir(parents=True)
    library = next(p for p in made.rglob("*torrent-rasterbar*") if p.suffix in (".a", ".lib"))
    shutil.copy(library, folder / "lib" / ("torrent-rasterbar.lib" if target in WINDOWS else "libtorrent-rasterbar.a"))
    shutil.copytree(source / "include" / "libtorrent", folder / "include" / "libtorrent")
    for header in sorted(headers_used(made, boost, env)):
        (folder / "include" / header).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(boost / header, folder / "include" / header)
    (folder / "defines.txt").write_text("\n".join(defines(made)) + "\n", "utf-8")
    (folder / "libraries.txt").write_text("\n".join(libraries(made)), "utf-8")
    shutil.copy(source / "COPYING", folder / "LICENSE-libtorrent")
    shutil.copy(boost / "LICENSE_1_0.txt", folder / "LICENSE-boost")
    archive = OUT / "archives" / f"{RELEASE}-{target}.tar.xz"
    archive.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(archive, "w:xz") as tar:
        tar.add(folder, arcname=target)
    (folder / "sha256").write_text(PINS["libraries"].get(target, ""))
    print(f'"{target}": "{hashlib.sha256(archive.read_bytes()).hexdigest()}"')
    print(f"{library.stat().st_size} bytes, {archive.stat().st_size} packed")


def host():
    said = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True, cwd=ROOT).stdout
    return re.search(r"^host: (\S+)", said, re.M)[1]


if __name__ == "__main__":
    if len(sys.argv) < 3 or sys.argv[1] not in ("fetch", "build"):
        sys.exit(__doc__)
    for wanted in sys.argv[2:]:
        {"fetch": fetch, "build": build}[sys.argv[1]](host() if wanted == "host" else wanted)
