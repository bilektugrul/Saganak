#!/usr/bin/env bash
# Puts together the Python and the QuickJS that run yt-dlp in the Android app: python.org's Android packages for
# arm64-v8a and x86_64, a small launcher that runs it as a process of its own, and QuickJS-ng.
# Output: out/jniLibs/<abi>/ (programs and libraries, all named lib*.so so that Android installs them where they may be
# executed) and out/assets/python/ (the standard library, run.py and an id that changes with any of the files).
# Needs Linux, ANDROID_NDK_HOME, curl, git, cmake, make and Python 3.15 as python3.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=versions.sh
. "$HERE/versions.sh"
PYTHON_SHA_arm64=d15c5fd798d5e159754a75ac7a20af3915a6204f2afa49fbc82b49eb367dbdeb
PYTHON_SHA_x86_64=afa3a725a5ac5855b266d2da4e81b83971dcd85a064c42c5409943c2827d3350
API="${API:-26}"
ABIS="${ABIS:-arm64-v8a x86_64}"
WORK="$HERE/work"
OUT="$HERE/out"
NDK="${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME}"
TOOLCHAIN="$NDK/toolchains/llvm/prebuilt/linux-x86_64"
PYTHON_URL="https://www.python.org/ftp/python/$PYTHON_VERSION"
PAGES="-Wl,-z,max-page-size=16384 -Wl,-z,common-page-size=16384"
JOBS="$(nproc)"

# Unused by yt-dlp on Android. _ctypes also needs libffi.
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

quickjs_source "$WORK/quickjs"

STDLIBS=()
for ABI in $ABIS; do
  case "$ABI" in
    arm64-v8a) TARGET=aarch64-linux-android; official_python "$TARGET" "$PYTHON_SHA_arm64" ;;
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
