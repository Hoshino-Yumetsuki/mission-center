#!/bin/bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BUILD_DIR="$REPO_ROOT/build-macos"
DIST_DIR="$REPO_ROOT/dist"
APP_NAME="MissionCenter"
APP_BUNDLE="$DIST_DIR/$APP_NAME.app"
TARGET="${CARGO_BUILD_TARGET:-aarch64-apple-darwin}"
VERSION=$(grep '^version' "$REPO_ROOT/Cargo.toml" | head -1 | sed 's/.*= *"\(.*\)"/\1/')
MAGPIE_DIR="$REPO_ROOT/third_party/magpie"

CONTENTS="$APP_BUNDLE/Contents"
RESOURCES="$CONTENTS/Resources"
SHARE="$RESOURCES/share"
FRAMEWORKS="$CONTENTS/Frameworks"
PREFIX="$(brew --prefix)"
ADWAITA_SHARE="$(pkg-config --variable=pcfiledir adwaita-icon-theme)/.."

rm -rf "$APP_BUNDLE"
mkdir -p "$CONTENTS/MacOS" "$FRAMEWORKS" "$RESOURCES"/{data,resources} \
  "$SHARE"/{icons/hicolor,mime,glib-2.0/schemas}

MC_BIN="$REPO_ROOT/target/$TARGET/release/missioncenter"
if [[ ! -x "$MC_BIN" ]]; then
  MC_BIN="$REPO_ROOT/target/release/missioncenter"
fi
# run-macos.sh stages a debug build in build-macos; prefer the release binary.
MAGPIE_BIN="$MAGPIE_DIR/target/$TARGET/release/magpie"
if [[ ! -x "$MAGPIE_BIN" ]]; then
  MAGPIE_BIN="$MAGPIE_DIR/target/release/magpie"
fi
if [[ ! -x "$MAGPIE_BIN" ]]; then
  MAGPIE_BIN="$BUILD_DIR/missioncenter-magpie"
fi
install -m 755 "$MC_BIN" "$CONTENTS/MacOS/missioncenter"
install -m 755 "$MAGPIE_BIN" "$CONTENTS/MacOS/missioncenter-magpie"
cp "$BUILD_DIR/resources/missioncenter.gresource" "$RESOURCES/resources/"
cp "$BUILD_DIR/data/gschemas.compiled" "$RESOURCES/data/"
cp "$BUILD_DIR/MissionCenter.icns" "$RESOURCES/"
sed "s|@VERSION@|$VERSION|g" "$REPO_ROOT/scripts/macos/Info.plist.in" > "$CONTENTS/Info.plist"

# Only ship GTK's schemas and themes, not unrelated packages in Homebrew's share/.
glib-compile-schemas --strict --targetdir="$SHARE/glib-2.0/schemas" \
  "$PREFIX/opt/gtk4/share/glib-2.0/schemas"
cp -RL "$ADWAITA_SHARE/icons/Adwaita" "$SHARE/icons/"
cp -L "$PREFIX/share/icons/hicolor/index.theme" "$SHARE/icons/hicolor/"
cp -L "$PREFIX/share/mime/mime.cache" "$SHARE/mime/"
gtk4-update-icon-cache -q -f "$SHARE/icons/Adwaita"
mkdir -p "$RESOURCES/licenses"
cp "$REPO_ROOT/COPYING" "$RESOURCES/licenses/"
cp -R "$ADWAITA_SHARE/licenses/adwaita-icon-theme" "$RESOURCES/licenses/"
for theme in hicolor-icon-theme shared-mime-info; do
  cp "$PREFIX/opt/$theme/COPYING" "$RESOURCES/licenses/$theme.txt"
done

cat > "$RESOURCES/fonts.conf" <<'FONTS'
<fontconfig>
  <dir>/System/Library/Fonts</dir>
  <dir>/Library/Fonts</dir>
  <dir>~/Library/Fonts</dir>
  <cachedir prefix="xdg">fontconfig</cachedir>
</fontconfig>
FONTS

# These plugins are dlopen'ed, not part of the executable's link graph. Query
# them before relocation, then let dyld resolve the cache even on a read-only DMG.
ABI="$(pkg-config --variable=gdk_pixbuf_binary_version gdk-pixbuf-2.0)"
LOADERS=("$PREFIX/opt/"{gdk-pixbuf,librsvg}"/lib/gdk-pixbuf-2.0/$ABI/loaders/"*.so)
cp -L "${LOADERS[@]}" "$FRAMEWORKS/"
gdk-pixbuf-query-loaders "${LOADERS[@]}" | \
  sed -E 's|^".*/(libpixbufloader[^/]+\.so)"$|"@executable_path/../Frameworks/\1"|' \
  > "$RESOURCES/loaders.cache"
grep -q '^"@executable_path/../Frameworks/libpixbufloader_svg.so"' "$RESOURCES/loaders.cache" || {
  echo 'error: missing relocatable SVG loader (check librsvg)' >&2
  exit 1
}

cmake -DAPP="$APP_BUNDLE" -DLIBDIR="$PREFIX/lib" -P "$REPO_ROOT/scripts/macos/bundle.cmake"

# Homebrew bottles can require a newer macOS than the Rust deployment target.
BINARIES=("$CONTENTS/MacOS/"* "$FRAMEWORKS/"*)
MIN_OS=$({
  plutil -extract LSMinimumSystemVersion raw "$CONTENTS/Info.plist"
  otool -l "${BINARIES[@]}" | awk '$1 == "minos" { print $2 }'
} | sort -V | tail -1)
plutil -replace LSMinimumSystemVersion -string "$MIN_OS" "$CONTENTS/Info.plist"

# install_name_tool invalidates the original signatures. Sign inside out.
for lib in "$FRAMEWORKS/"*; do
  if [[ ! -L "$lib" ]]; then
    codesign --force --sign - "$lib"
  fi
done
codesign --force --sign - "$CONTENTS/MacOS/missioncenter-magpie"
codesign --force --sign - "$APP_BUNDLE"
codesign --verify --deep --strict "$APP_BUNDLE"

DMG_PATH="$DIST_DIR/$APP_NAME.dmg"
rm -f "$DMG_PATH"

create-dmg \
  --volname "Mission Center $VERSION" \
  --volicon "$BUILD_DIR/MissionCenter.icns" \
  --window-pos 200 120 \
  --window-size 600 400 \
  --icon-size 100 \
  --icon "$APP_NAME.app" 175 190 \
  --hide-extension "$APP_NAME.app" \
  --app-drop-link 425 190 \
  "$DMG_PATH" \
  "$DIST_DIR/"

echo "DMG created: $DMG_PATH"
