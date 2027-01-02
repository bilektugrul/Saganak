#!/usr/bin/env bash
# Builds the macOS app for Apple silicon and Intel, fully optimised only with SAGANAK_RELEASE set, and packs it into target/Saganak-<version>.dmg.
# Needs rsvg-convert; run on macOS (the GitHub workflow does). The app is signed ad hoc only.
# `macos.sh build <target>` builds one architecture into target/macos-bins/<target>; `macos.sh package` packs the
# programs already there. With no argument it does both architectures and then packs them.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
number="$(SAGANAK_RELEASE=1 bash scripts/version.sh)"
version="$(bash scripts/version.sh)"
export SAGANAK_VERSION="$version"
SAGANAK_BUILD="$(bash scripts/version.sh number)"
export SAGANAK_BUILD
[ -n "${SAGANAK_RELEASE:-}" ] || version="dev-$version"
profile="${SAGANAK_RELEASE:+release}"
profile="${profile:-quick}"
export CARGO_PROFILE_RELEASE_LTO=thin
export MACOSX_DEPLOYMENT_TARGET=11.0
out="target/macos"
bins="target/macos-bins"

# Each build's intermediate files are removed once its programs are kept: both together fill the runner's disk.
build() {
    local target="$1"
    cargo build --profile "$profile" --target "$target" -p saganak-desktop -p saganak-nmhost
    rm -rf "${bins:?}/$target"
    mkdir -p "$bins/$target"
    cp "target/$target/$profile/saganak" "target/$target/$profile/saganak-nmhost" "$bins/$target/"
    rm -rf "target/$target"
}

case "${1:-all}" in
    build)
        build "$2"
        exit 0
        ;;
    package) ;;
    *)
        build aarch64-apple-darwin
        build x86_64-apple-darwin
        ;;
esac

rm -rf "$out"
app="$out/Sağanak.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
for bin in saganak saganak-nmhost; do
    lipo -create -output "$app/Contents/MacOS/$bin" "$bins/aarch64-apple-darwin/$bin" "$bins/x86_64-apple-darwin/$bin"
done
sed "s/@VERSION@/$number/g" crates/saganak-desktop/packaging/Info.plist > "$app/Contents/Info.plist"
icons="$out/saganak.iconset"
mkdir -p "$icons"
for size in 16 32 128 256 512; do
    rsvg-convert -w "$size" -h "$size" crates/saganak-desktop/assets/saganak.svg -o "$icons/icon_${size}x${size}.png"
    rsvg-convert -w $((size * 2)) -h $((size * 2)) crates/saganak-desktop/assets/saganak.svg -o "$icons/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/saganak.icns"
codesign --force --deep --sign - "$app"
stage="$out/dmg"
mkdir -p "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
# hdiutil's own size guess for -srcfolder is too small for this app ("No space left on device").
size_mb=$(( $(du -sm "$stage" | cut -f1) + 64 ))
hdiutil create -volname "Sağanak" -srcfolder "$stage" -size "${size_mb}m" -fs HFS+ -ov -format UDZO "target/Saganak-$version.dmg"
ls -l "target/Saganak-$version.dmg"
