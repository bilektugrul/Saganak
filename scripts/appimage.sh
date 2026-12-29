#!/usr/bin/env bash
# Builds the Linux app, fully optimised only with SAGANAK_RELEASE set, and packs it into target/Saganak-<version>-x86_64.AppImage and a .tar.gz.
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
cargo build --profile "$profile" -p saganak-desktop -p saganak-nmhost
pkg="crates/saganak-desktop/packaging"
app="target/appimage/Saganak.AppDir"
rm -rf "$app"
mkdir -p "$app/usr/bin" "$app/usr/share/applications" "$app/usr/share/icons/hicolor/256x256/apps"
cp "target/$profile/saganak" "target/$profile/saganak-nmhost" "$app/usr/bin/"
cp "$pkg/saganak.desktop" "$app/usr/share/applications/"
cp "$pkg/saganak.desktop" "$app/"
rsvg-convert -w 256 -h 256 crates/saganak-desktop/assets/saganak.svg -o "$app/saganak.png"
cp "$app/saganak.png" "$app/usr/share/icons/hicolor/256x256/apps/"
ln -sf usr/bin/saganak "$app/AppRun"
tool="target/appimage/appimagetool"
if [ ! -x "$tool" ]; then
    curl -fsSL -o "$tool" https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
    chmod +x "$tool"
fi
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$tool" --no-appstream "$app" "target/Saganak-$version-x86_64.AppImage"
tar -C "target/$profile" -czf "target/Saganak-$version-linux-x86_64.tar.gz" saganak saganak-nmhost
ls -l target/Saganak-"$version"-*
