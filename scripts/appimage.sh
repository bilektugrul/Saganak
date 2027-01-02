#!/usr/bin/env bash
# Builds the Linux app, fully optimised only with SAGANAK_RELEASE set, and packs it into target/Saganak-<version>-<arch>.AppImage and a .tar.gz.
# The architecture is the first argument: x86_64 (the default), or aarch64, this computer's own.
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
case "$arch" in
    x86_64 | aarch64) ;;
    *) echo "Unknown architecture: $arch" >&2; exit 1 ;;
esac
cargo build --profile "$profile" -p saganak-desktop -p saganak-nmhost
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
APPIMAGE_EXTRACT_AND_RUN=1 ARCH="$arch" "$tool" --no-appstream "$app" "target/Saganak-$version-$arch.AppImage"
tar -C "$output" -czf "target/Saganak-$version-linux-$arch.tar.gz" saganak saganak-nmhost
ls -l target/Saganak-"$version"-*
