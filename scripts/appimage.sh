#!/usr/bin/env bash
# Builds the Linux app, fully optimised only with SAGANAK_RELEASE set, and packs it into target/Saganak-<version>-<arch>.AppImage and a .tar.gz.
# The architecture is the first argument: x86_64 (the default), aarch64, i686 or armv7. The last two are built on a
# 64-bit computer of the same family with its cross compiler and the target's libfontconfig1-dev and libwayland-dev.
# Needs rsvg-convert and network access for appimagetool; run on Linux (the GitHub workflow does).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
version="$(bash scripts/version.sh)"
export SAGANAK_VERSION="$version"
SAGANAK_BUILD="$(bash scripts/version.sh number)"
export SAGANAK_BUILD
[ -n "${SAGANAK_RELEASE:-}" ] || version="dev-$version"
profile="${SAGANAK_RELEASE:+release}"
profile="${profile:-quick}"
arch="${1:-x86_64}"
output="target/$profile"
target=()
image="$arch"
case "$arch" in
    x86_64 | aarch64) ;;
    i686) triple=i686-unknown-linux-gnu gcc=i686-linux-gnu libs=i386-linux-gnu ;;
    armv7) triple=armv7-unknown-linux-gnueabihf gcc=arm-linux-gnueabihf libs=arm-linux-gnueabihf image=armhf ;;
    *) echo "Unknown architecture: $arch" >&2; exit 1 ;;
esac
if [ -n "${triple:-}" ]; then
    name="${triple//-/_}"
    export PKG_CONFIG_ALLOW_CROSS=1
    export "PKG_CONFIG_LIBDIR_$name=/usr/lib/$libs/pkgconfig:/usr/share/pkgconfig"
    export "CC_$name=$gcc-gcc" "CXX_$name=$gcc-g++" "AR_$name=$gcc-ar"
    export "CARGO_TARGET_${name^^}_LINKER=$gcc-gcc"
    # BoringSSL needs SSE2, which Rust takes for granted there too.
    [ "$arch" != i686 ] || export "CFLAGS_$name=-msse2" "CXXFLAGS_$name=-msse2"
    output="target/$triple/$profile"
    target=(--target "$triple")
fi
cargo build --profile "$profile" "${target[@]}" -p saganak-desktop -p saganak-nmhost
pkg="crates/saganak-desktop/packaging"
app="target/appimage/Saganak.AppDir"
rm -rf "$app"
mkdir -p "$app/usr/bin" "$app/usr/share/applications" "$app/usr/share/icons/hicolor/256x256/apps"
cp "$output/saganak" "$output/saganak-nmhost" "$app/usr/bin/"
cp "$pkg/saganak.desktop" "$app/usr/share/applications/"
cp "$pkg/saganak.desktop" "$app/"
rsvg-convert -w 256 -h 256 crates/saganak-desktop/assets/saganak.svg -o "$app/saganak.png"
cp "$app/saganak.png" "$app/usr/share/icons/hicolor/256x256/apps/"
ln -sf usr/bin/saganak "$app/AppRun"
tool="target/appimage/appimagetool"
if [ ! -x "$tool" ]; then
    curl -fsSL -o "$tool" https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-"$(uname -m)".AppImage
    chmod +x "$tool"
fi
APPIMAGE_EXTRACT_AND_RUN=1 ARCH="$image" "$tool" --no-appstream "$app" "target/Saganak-$version-$arch.AppImage"
tar -C "$output" -czf "target/Saganak-$version-linux-$arch.tar.gz" saganak saganak-nmhost
ls -l target/Saganak-"$version"-*
