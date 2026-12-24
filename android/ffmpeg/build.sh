#!/usr/bin/env bash
# Builds a small ffmpeg executable for Android that copies video and audio streams into MP4, MKV, WebM or M4A files, with
# chapters and subtitles, and encodes sound as MP3 (LAME), Opus (libopus), FLAC or AAC. No video encoders, no network or
# hardware access, no GPL parts.
# Output: out/<abi>/libffmpeg.so (named like a library so Android installs it where it may be executed).
# Needs ANDROID_NDK_HOME, curl, make, pkg-config, perl and a POSIX shell (Linux or macOS).
set -euo pipefail

FFMPEG_VERSION="${FFMPEG_VERSION:-7.1.1}"
FFMPEG_SHA256="${FFMPEG_SHA256:-733984395e0dbbe5c046abda2dc49a5544e7e0e1e2366bba849222ae9e3a03b1}"
LAME_VERSION="${LAME_VERSION:-4.1}"
LAME_SHA256="${LAME_SHA256:-9e429838b6f7d222c1c8b13aba22adf51a3dbb5e85ef835a1a9dc3d17967bb11}"
OPUS_VERSION="${OPUS_VERSION:-1.6.1}"
OPUS_SHA256="${OPUS_SHA256:-6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1}"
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
JOBS="$(nproc 2>/dev/null || sysctl -n hw.ncpu)"

# source_of <name-version> <archive suffix> <sha256> <url>
source_of() {
  local tarball="$WORK/$1.$2"
  [ -f "$tarball" ] || curl -fL -o "$tarball" "$4"
  echo "$3  $tarball" | sha256sum -c -
  [ -d "$WORK/$1" ] || tar -xf "$tarball" -C "$WORK"
}

source_of "ffmpeg-$FFMPEG_VERSION" tar.xz "$FFMPEG_SHA256" "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz"
source_of "lame-$LAME_VERSION" tar.gz "$LAME_SHA256" \
  "https://downloads.sourceforge.net/project/lame/lame/$LAME_VERSION/lame-$LAME_VERSION.tar.gz"
source_of "opus-$OPUS_VERSION" tar.gz "$OPUS_SHA256" \
  "https://downloads.xiph.org/releases/opus/opus-$OPUS_VERSION.tar.gz"
SRC="$WORK/ffmpeg-$FFMPEG_VERSION"
LAME="$WORK/lame-$LAME_VERSION"
OPUS="$WORK/opus-$OPUS_VERSION"

# library <source folder> <configure options...>
library() {
  local src="$1"
  shift
  rm -rf "$src-$ABI"
  mkdir -p "$src-$ABI"
  (
    cd "$src-$ABI"
    "$src/configure" --host="$HOST_TRIPLE" --prefix="$PREFIX" --disable-shared --enable-static --with-pic "$@" \
      CC="$TOOLCHAIN/bin/$TARGET$API-clang" AR="$TOOLCHAIN/bin/llvm-ar" RANLIB="$TOOLCHAIN/bin/llvm-ranlib" \
      CFLAGS="-O2 -fPIC"
    make -j"$JOBS"
    make install
  )
}

for ABI in $ABIS; do
  case "$ABI" in
    arm64-v8a) ARCH=aarch64; TARGET=aarch64-linux-android; HOST_TRIPLE=aarch64-linux-android ;;
    armeabi-v7a) ARCH=arm; TARGET=armv7a-linux-androideabi; HOST_TRIPLE=arm-linux-androideabi ;;
    x86_64) ARCH=x86_64; TARGET=x86_64-linux-android; HOST_TRIPLE=x86_64-linux-android ;;
    *) echo "Unknown ABI $ABI" >&2; exit 1 ;;
  esac
  PREFIX="$WORK/prefix-$ABI"
  rm -rf "$PREFIX"
  # LAME's decoder is under the GPL.
  library "$LAME" --disable-frontend --disable-decoder
  library "$OPUS" --disable-doc --disable-extra-programs
  BUILD="$WORK/build-$ABI"
  rm -rf "$BUILD"
  mkdir -p "$BUILD"
  (
    cd "$BUILD"
    export PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig"
    "$SRC/configure" \
      --target-os=android --arch="$ARCH" --enable-cross-compile \
      --cc="$TOOLCHAIN/bin/$TARGET$API-clang" --cxx="$TOOLCHAIN/bin/$TARGET$API-clang++" \
      --ar="$TOOLCHAIN/bin/llvm-ar" --nm="$TOOLCHAIN/bin/llvm-nm" --ranlib="$TOOLCHAIN/bin/llvm-ranlib" \
      --strip="$TOOLCHAIN/bin/llvm-strip" --sysroot="$TOOLCHAIN/sysroot" \
      --pkg-config=pkg-config --pkg-config-flags=--static \
      --extra-cflags="-O2 -fPIE -I$PREFIX/include" \
      --extra-ldflags="-pie -Wl,-z,max-page-size=16384 -Wl,-z,common-page-size=16384 -L$PREFIX/lib" \
      --disable-everything --disable-autodetect --disable-asm --disable-doc --disable-debug \
      --disable-network --disable-ffplay --disable-ffprobe --disable-avdevice --disable-swscale \
      --disable-shared --enable-static --enable-small --enable-ffmpeg \
      --enable-libmp3lame --enable-libopus \
      --enable-protocol=file,pipe \
      --enable-demuxer=mpegts,mov,webvtt,srt,aac,ac3,eac3,mp3,matroska,ffmetadata,ogg,flac,wav \
      --enable-muxer=mp4,mov,matroska,webm,ipod,mp3,opus,flac \
      --enable-decoder=webvtt,subrip,text,aac,aac_latm,ac3,eac3,mp3,opus,vorbis,flac,pcm_s16le,pcm_s24le \
      --enable-encoder=movtext,srt,webvtt,libmp3lame,libopus,flac,aac \
      --enable-parser=h264,hevc,av1,vp9,aac,aac_latm,ac3,mpegaudio,opus,flac,vorbis,vp8 \
      --enable-bsf=aac_adtstoasc,extract_extradata,h264_metadata,hevc_metadata,vp9_superframe \
      --enable-filter=null,anull,aresample,aformat,format,copy,acopy
    # An unknown name in the lists above is only a warning to configure.
    for part in FFMETADATA_DEMUXER MATROSKA_MUXER WEBM_MUXER IPOD_MUXER MP3_MUXER OPUS_MUXER FLAC_MUXER \
      LIBMP3LAME_ENCODER LIBOPUS_ENCODER FLAC_ENCODER AAC_ENCODER SRT_ENCODER WEBVTT_ENCODER OPUS_DECODER; do
      grep -q "^#define CONFIG_$part 1$" config_components.h || { echo "ffmpeg lacks $part" >&2; exit 1; }
    done
    make -j"$JOBS" ffmpeg
  )
  mkdir -p "$OUT/$ABI"
  "$TOOLCHAIN/bin/llvm-strip" -o "$OUT/$ABI/libffmpeg.so" "$BUILD/ffmpeg"
  ls -l "$OUT/$ABI/libffmpeg.so"
done
cp "$SRC/COPYING.LGPLv2.1" "$OUT/COPYING.LGPLv2.1"
cp "$LAME/COPYING" "$OUT/COPYING.LAME"
cp "$OPUS/COPYING" "$OUT/COPYING.OPUS"
echo "ffmpeg $FFMPEG_VERSION, LAME $LAME_VERSION, Opus $OPUS_VERSION" > "$OUT/VERSION"
