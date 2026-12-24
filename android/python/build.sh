#!/usr/bin/env bash
# Puts together the Python and the QuickJS that run yt-dlp in the Android app: python.org's Android packages for
# arm64-v8a and x86_64, the same Python built from source for armeabi-v7a, a small launcher that runs it as a process of
# its own, and QuickJS-ng.
# Output: out/jniLibs/<abi>/ (programs and libraries, all named lib*.so so that Android installs them where they may be
# executed) and out/assets/python/ (the standard library, run.py and an id that changes with any of the files).
# Needs Linux, ANDROID_NDK_HOME, ANDROID_HOME (armeabi-v7a only), curl, git, cmake, make and Python 3.15 as python3.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=versions.sh
. "$HERE/versions.sh"
PYTHON_SHA_arm64=d15c5fd798d5e159754a75ac7a20af3915a6204f2afa49fbc82b49eb367dbdeb
PYTHON_SHA_x86_64=afa3a725a5ac5855b266d2da4e81b83971dcd85a064c42c5409943c2827d3350
PYTHON_SHA_source=c2ff884704a084b8c9ef7b63f4ab2f1c533901fad36be52cfac6835be8e6baf6
API="${API:-26}"
ABIS="${ABIS:-arm64-v8a armeabi-v7a x86_64}"
WORK="$HERE/work"
OUT="$HERE/out"
NDK="${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME}"
TOOLCHAIN="$NDK/toolchains/llvm/prebuilt/linux-x86_64"
PYTHON_URL="https://www.python.org/ftp/python/$PYTHON_VERSION"
PAGES="-Wl,-z,max-page-size=16384 -Wl,-z,common-page-size=16384"
JOBS="$(nproc)"

# Unused by yt-dlp on Android. _ctypes also needs libffi, whose armeabi-v7a package has no published checksum.
SKIPPED='^(_sqlite3|_ctypes|_ctypes_test|_test.*|_?xx.*|_tkinter|_dbm|_gdbm|_curses.*|readline|_interp.*|_remote_debugging)$'

mkdir -p "$WORK"
rm -rf "$OUT"
mkdir -p "$OUT/assets/python"

# official_python <triplet> <sha256>; sets PREFIX
official_python() {
  local name="python-$PYTHON_VERSION-$1"
  fetch "$PYTHON_URL/$name.tar.gz" "$WORK/$name.tar.gz" "$2"
  if [ ! -d "$WORK/$name" ]; then
    mkdir "$WORK/$name.part"
    tar -xzf "$WORK/$name.tar.gz" -C "$WORK/$name.part"
    mv "$WORK/$name.part" "$WORK/$name"
  fi
  PREFIX="$WORK/$name/prefix"
}

# python.org has no 32-bit package, but its source has the script that builds one; sets PREFIX
armv7_python() {
  : "${ANDROID_HOME:?Set ANDROID_HOME}"
  local host=arm-linux-androideabi src="$WORK/Python-$PYTHON_VERSION"
  local script="$src/Platforms/Android/__main__.py" downloads="$src/cross-build/downloads"
  local deps=https://github.com/beeware/cpython-android-source-deps/releases/download
  PREFIX="$src/cross-build/$host/prefix"
  [ -f "$PREFIX/lib/libpython3.15.so" ] && return
  fetch "$PYTHON_URL/Python-$PYTHON_VERSION.tgz" "$WORK/Python-$PYTHON_VERSION.tgz" "$PYTHON_SHA_source"
  rm -rf "$src"
  tar -xzf "$WORK/Python-$PYTHON_VERSION.tgz" -C "$WORK"

  # The script downloads its dependencies unchecked unless they are already there. Its xz has no published checksum;
  # the one here is what the next Python version uses.
  sed -i -e '/"libffi-3\.4\.4-3",/d' -e '/"sqlite-3\.53\.4-0",/d' -e 's/"xz-5\.4\.6-1"/"xz-5.8.5-0"/' "$script"
  local pinned
  pinned="$(grep -oE '"[a-z0-9]+-[0-9.]+-[0-9]+"' "$script" | tr -d '"' | xargs)"
  if [ "$pinned" != "bzip2-1.0.8-3 openssl-3.5.10-0 xz-5.8.5-0 zstd-1.6.0-0" ]; then
    echo "The dependency list in Platforms/Android changed: $pinned" >&2
    exit 1
  fi
  dependency() { fetch "$deps/$1/$1-$host.tar.gz" "$downloads/$1-$host.tar.gz" "$2"; }
  dependency bzip2-1.0.8-3 6a337ab443e2639bdcc24e1db867728bfcf15661ee7a5319fe41157249aa79c7
  dependency openssl-3.5.10-0 fc8c0ca1e0f5f0f0cb8561ac4de503726073ea71d6a174bd7aaddcb0b103cdf8
  dependency xz-5.8.5-0 fae411ee38458ae194ee379fc23c8dca90e2fb058bb6324ebe8adcf17c216ea4
  dependency zstd-1.6.0-0 cdfd64b8ff37bf1a58e65bd18763d7b00d0a51a74371e52ade63c292c98af75f

  # With a higher API level Python would use system calls that end the process on older Android versions.
  (
    cd "$src"
    env -u ANDROID_API_LEVEL python3 Platforms/Android build build
    env -u ANDROID_API_LEVEL python3 Platforms/Android build "$host"
  )
}

quickjs_source "$WORK/quickjs"

STDLIBS=()
for ABI in $ABIS; do
  case "$ABI" in
    arm64-v8a) TARGET=aarch64-linux-android; official_python "$TARGET" "$PYTHON_SHA_arm64" ;;
    armeabi-v7a) TARGET=armv7a-linux-androideabi; armv7_python ;;
    x86_64) TARGET=x86_64-linux-android; official_python "$TARGET" "$PYTHON_SHA_x86_64" ;;
    *) echo "Unknown ABI $ABI" >&2; exit 1 ;;
  esac
  LIBS="$OUT/jniLibs/$ABI"
  mkdir -p "$LIBS"
  cp -L "$PREFIX/lib/libpython3.15.so" "$PREFIX/lib/libcrypto_python.so" "$PREFIX/lib/libssl_python.so" "$LIBS/"
  for module in "$PREFIX"/lib/python3.15/lib-dynload/*.so; do
    name="$(basename "$module")"
    name="${name%%.*}"
    [[ "$name" =~ $SKIPPED ]] || cp "$module" "$LIBS/libpymod-$name.so"
  done

  # shellcheck disable=SC2086
  "$TOOLCHAIN/bin/$TARGET$API-clang" -O2 -Wall -fPIE -pie -I"$PREFIX/include/python3.15" "$HERE/launcher.c" \
    -L"$PREFIX/lib" -lpython3.15 $PAGES -o "$LIBS/libsaganak_python.so"

  rm -rf "$WORK/quickjs-$ABI"
  cmake -S "$WORK/quickjs" -B "$WORK/quickjs-$ABI" \
    -DCMAKE_TOOLCHAIN_FILE="$NDK/build/cmake/android.toolchain.cmake" \
    -DANDROID_ABI="$ABI" -DANDROID_PLATFORM="android-$API" -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF \
    -DCMAKE_EXE_LINKER_FLAGS="$PAGES"
  cmake --build "$WORK/quickjs-$ABI" --target qjs_exe -j "$JOBS"
  cp "$WORK/quickjs-$ABI/qjs" "$LIBS/libsaganak_qjs.so"

  chmod u+w "$LIBS"/*.so
  "$TOOLCHAIN/bin/llvm-strip" "$LIBS"/*.so
  python3 "$HERE/check_elf.py" "$TOOLCHAIN/bin/llvm-readelf" "$ABI" "$LIBS"/*.so
  STDLIBS+=("$PREFIX/lib/python3.15")
done

python3 "$HERE/pack_stdlib.py" "$OUT/assets/python/stdlib.bin" "${STDLIBS[@]}"
cp "$HERE/run.py" "$OUT/assets/python/run.py"
(
  cd "$OUT"
  id="$(find . -type f | LC_ALL=C sort | xargs sha256sum | sha256sum | cut -c1-16)"
  echo "$id" > assets/python/id.txt
)

{
  echo "### Python and QuickJS for Android"
  echo ""
  echo "| Part | Bytes | Compressed |"
  echo "|---|---|---|"
  for part in "$OUT"/jniLibs/* "$OUT/assets"; do
    raw="$(find "$part" -type f -exec cat {} + | wc -c)"
    packed="$(find "$part" -type f -exec cat {} + | gzip -9 | wc -c)"
    echo "| $(basename "$part") | $raw | $packed |"
  done
} | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
