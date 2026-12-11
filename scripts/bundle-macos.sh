#!/usr/bin/env bash
# Builds a macOS .app bundle around the cargo binary.
#
# Usage: scripts/bundle-macos.sh [debug|release|universal]
#
# `universal` builds both macOS architectures, merges them with lipo, and also
# writes dist/Ophel-Atlas-<version>.dmg for a GitHub release.
# A bundle is what makes macOS treat the process as a regular foreground app:
# it gets a Dock icon, a menu bar and takes keyboard focus. Running the bare
# binary from a terminal still opens a window, but it will not activate.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROFILE="${1:-release}"
APP_NAME="Trove"
APP="$ROOT/dist/$APP_NAME.app"
VERSION="${APP_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)}"

if [[ "$PROFILE" == "universal" ]]; then
  rustup target add x86_64-apple-darwin aarch64-apple-darwin
  cargo build --release --target x86_64-apple-darwin
  cargo build --release --target aarch64-apple-darwin
  mkdir -p "$ROOT/target/universal"
  lipo -create \
    "$ROOT/target/x86_64-apple-darwin/release/trove" \
    "$ROOT/target/aarch64-apple-darwin/release/trove" \
    -output "$ROOT/target/universal/trove"
  BIN="$ROOT/target/universal/trove"
elif [[ "$PROFILE" == "release" ]]; then
  cargo build --release
  BIN="$ROOT/target/release/trove"
else
  cargo build
  BIN="$ROOT/target/debug/trove"
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/trove"
cp "$ROOT/LICENSE" "$APP/Contents/Resources/LICENSE"

if [[ -f "$ROOT/assets/icon.png" ]]; then
  ICONSET="$(mktemp -d)/AppIcon.iconset"
  mkdir -p "$ICONSET"
  for size in 16 32 128 256; do
    sips -z "$size" "$size" "$ROOT/assets/icon.png" \
      --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" "$ROOT/assets/icon.png" \
      --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
  rm -rf "$(dirname "$ICONSET")"
fi

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>zh_CN</string>
  <key>CFBundleExecutable</key>
  <string>trove</string>
  <key>CFBundleIdentifier</key>
  <string>app.trove.desktop</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Trove</string>
  <key>CFBundleDisplayName</key>
  <string>Trove</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSPrincipalClass</key>
  <string>NSApplication</string>
  <key>NSHumanReadableCopyright</key>
  <string>MIT License. Information architecture follows ophel.</string>
</dict>
</plist>
PLIST

echo "Bundled $APP"

# Ad-hoc signature: the release is not notarized, but signing keeps the bundle
# internally consistent for Gatekeeper and `codesign --verify`.
codesign --force --deep --sign - "$APP"

if [[ "$PROFILE" == "universal" ]]; then
  DMG="$ROOT/dist/Trove-$VERSION.dmg"
  rm -f "$DMG"
  hdiutil create -volname "Trove" -srcfolder "$APP" -ov -format UDZO "$DMG"
  echo "DMG $DMG"
fi
