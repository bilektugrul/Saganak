#!/usr/bin/env bash
# Builds a small ffmpeg executable for Android that can only remux: copy video and audio streams from TS or MP4 segments
# into an MP4 and turn WebVTT or SubRip subtitles into MP4 text. Only audio decoders, which reading audio stream details
# from TS needs; no encoders but MP4 text, no network or hardware access.
# Output: out/<abi>/libffmpeg.so (named like a library so Android installs it where it may be executed).
# Needs ANDROID_NDK_HOME, curl, make and a POSIX shell (Linux or macOS).
set -euo pipefail

FFMPEG_VERSION="${FFMPEG_VERSION:-7.1.1}"
FFMPEG_SHA256="${FFMPEG_SHA256:-733984395e0dbbe5c046abda2dc49a5544e7e0e1e2366bba849222ae9e3a03b1}"
API="${API:-26}"
ABIS="${ABIS:-arm64-v8a armeabi-v7a x86_64}"
HERE="$(cd "$(dirname "$0")" && pwd)"
WORK="$HERE/work"
OUT="$HERE/out"
NDK="${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME}"

case "$(uname -s)" in
  Linux) HOST=linux-x86_64 ;;
  Darwin) HOST=darwin-x86_64 ;;
  *) echo "Unsupported host $(uname -s)" >&2; exit 1 ;;
esac
TOOLCHAIN="$NDK/toolchains/llvm/prebuilt/$HOST"

mkdir -p "$WORK" "$OUT"
TARBALL="$WORK/ffmpeg-$FFMPEG_VERSION.tar.xz"
if [ ! -f "$TARBALL" ]; then
  curl -fL -o "$TARBALL" "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz"
fi
echo "sha256 $(sha256sum "$TARBALL" | cut -d' ' -f1)  ffmpeg-$FFMPEG_VERSION.tar.xz"
if [ -n "$FFMPEG_SHA256" ]; then
  echo "$FFMPEG_SHA256  $TARBALL" | sha256sum -c -
fi
SRC="$WORK/ffmpeg-$FFMPEG_VERSION"
[ -d "$SRC" ] || tar -xf "$TARBALL" -C "$WORK"

for ABI in $ABIS; do
  case "$ABI" in
    arm64-v8a) ARCH=aarch64; TARGET=aarch64-linux-android ;;
    armeabi-v7a) ARCH=arm; TARGET=armv7a-linux-androideabi ;;
    x86_64) ARCH=x86_64; TARGET=x86_64-linux-android ;;
    *) echo "Unknown ABI $ABI" >&2; exit 1 ;;
  esac
  BUILD="$WORK/build-$ABI"
  rm -rf "$BUILD"
  mkdir -p "$BUILD"
  (
    cd "$BUILD"
    "$SRC/configure" \
      --target-os=android --arch="$ARCH" --enable-cross-compile \
      --cc="$TOOLCHAIN/bin/$TARGET$API-clang" --cxx="$TOOLCHAIN/bin/$TARGET$API-clang++" \
      --ar="$TOOLCHAIN/bin/llvm-ar" --nm="$TOOLCHAIN/bin/llvm-nm" --ranlib="$TOOLCHAIN/bin/llvm-ranlib" \
      --strip="$TOOLCHAIN/bin/llvm-strip" --sysroot="$TOOLCHAIN/sysroot" \
      --extra-cflags="-O2 -fPIE" --extra-ldflags="-pie -Wl,-z,max-page-size=16384" \
      --disable-everything --disable-autodetect --disable-asm --disable-doc --disable-debug \
      --disable-network --disable-ffplay --disable-ffprobe --disable-avdevice --disable-swscale \
      --disable-shared --enable-static --enable-small --enable-ffmpeg \
      --enable-protocol=file,pipe \
      --enable-demuxer=mpegts,mov,webvtt,srt,aac,ac3,eac3,mp3,matroska \
      --enable-muxer=mp4,mov \
      --enable-decoder=webvtt,subrip,text,aac,aac_latm,ac3,eac3,mp3 \
      --enable-encoder=movtext \
      --enable-parser=h264,hevc,av1,vp9,aac,aac_latm,ac3,mpegaudio,opus \
      --enable-bsf=aac_adtstoasc,extract_extradata,h264_metadata,hevc_metadata,vp9_superframe \
      --enable-filter=null,anull,aresample,aformat,format,copy,acopy
    make -j"$(nproc 2>/dev/null || sysctl -n hw.ncpu)" ffmpeg
  )
  mkdir -p "$OUT/$ABI"
  "$TOOLCHAIN/bin/llvm-strip" -o "$OUT/$ABI/libffmpeg.so" "$BUILD/ffmpeg"
  ls -l "$OUT/$ABI/libffmpeg.so"
done
cp "$SRC/COPYING.LGPLv2.1" "$OUT/COPYING.LGPLv2.1"
echo "ffmpeg $FFMPEG_VERSION" > "$OUT/VERSION"
