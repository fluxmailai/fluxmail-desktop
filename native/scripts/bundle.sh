#!/usr/bin/env bash
# Wraps the GPUI shell's binary in a macOS app bundle, so it gets its own bundle identifier,
# Dock icon and name. Usage: native/scripts/bundle.sh [debug|release]
set -euo pipefail

profile="${1:-debug}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
target="$root/native/target/$profile"
app="$target/Fluxmail Native.app"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/native/Cargo.toml" | head -1)"
identifier="ai.fluxmail.native"
[ "$profile" = "debug" ] && identifier="ai.fluxmail.native.dev"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/fluxmail" "$app/Contents/MacOS/fluxmail"
# Electron Forge generates the icon; without it the bundle uses the default app icon.
[ -f "$root/build/icon.icns" ] && cp "$root/build/icon.icns" "$app/Contents/Resources/icon.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Fluxmail</string>
  <key>CFBundleDisplayName</key><string>Fluxmail</string>
  <key>CFBundleExecutable</key><string>fluxmail</string>
  <key>CFBundleIdentifier</key><string>$identifier</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
echo "$app"
