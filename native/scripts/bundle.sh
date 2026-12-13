#!/usr/bin/env bash
# Wraps the GPUI shell's binary in a macOS app bundle with its own bundle identifier, Dock icon
# and name. The bundle carries the Node it runs the sidecar with, the sidecar build from
# `.vite/sidecar`, the sidecar's native modules and the license files, so it doesn't need the
# repository or a Node install. Run the Vite and Cargo builds first, as `pnpm native:build` does.
# Usage: native/scripts/bundle.sh [debug|release] [path to node]
# The Node binary defaults to $FLUXMAIL_NODE, then the `node` on PATH. It must be a build for the
# shell's architecture that links only macOS system libraries, such as an official build from
# nodejs.org. Homebrew's links its own libraries and is refused.
set -euo pipefail

profile="${1:-debug}"
node="${2:-${FLUXMAIL_NODE:-$(command -v node || true)}}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
target="$root/native/target/$profile"
app="$target/Fluxmail Native.app"
# The shell reports the desktop app's version, which releases bump in package.json.
version="$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$root/package.json" | head -1)"
identifier="ai.fluxmail.native"
[ "$profile" = "debug" ] && identifier="ai.fluxmail.native.dev"

fail() {
  echo "bundle.sh: $*" >&2
  exit 1
}

[ -f "$target/fluxmail" ] || fail "$target/fluxmail is missing. Build the shell first."
[ -f "$root/.vite/sidecar/sidecar.cjs" ] || fail ".vite/sidecar is missing. Build the sidecar first."
[ -n "$node" ] && [ -x "$node" ] || fail "Node wasn't found. Pass its path or set FLUXMAIL_NODE."
node="$(cd "$(dirname "$node")" && pwd -P)/$(basename "$node")"

arch="$(lipo -archs "$target/fluxmail")"
case "$arch" in
  arm64 | x86_64) ;;
  *) fail "the shell is built for \"$arch\". Bundle one architecture at a time." ;;
esac
module_arch="$arch"
[ "$arch" = "x86_64" ] && module_arch="x64"
lipo -archs "$node" | tr ' ' '\n' | grep -qx "$arch" || fail "$node has no $arch build."
# The bundle has to run on Macs without the libraries a package manager installs.
libraries="$(otool -L "$node" | tail -n +2 | awk '{print $1}' | grep -vE '^/(usr/lib|System/Library)/' || true)"
[ -z "$libraries" ] || fail "$node links libraries outside macOS: $libraries"

# The packaged Electron app's native modules, as `packagedPaths` in forge.config.ts lists them.
modules=(
  better-sqlite3/LICENSE
  better-sqlite3/package.json
  better-sqlite3/lib
  "better-sqlite3/prebuilds/darwin-$module_arch.node"
  @node-rs/argon2
  "@node-rs/argon2-darwin-$module_arch"
)
for module in "${modules[@]}"; do
  [ -e "$root/node_modules/$module" ] || fail "node_modules/$module is missing. Install the dependencies for $arch."
done

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/sidecar/node_modules"
cp "$target/fluxmail" "$app/Contents/MacOS/fluxmail"
cp "$node" "$app/Contents/MacOS/node"
cp -R "$root/.vite/sidecar/." "$app/Contents/Resources/sidecar/"
for module in "${modules[@]}"; do
  mkdir -p "$app/Contents/Resources/sidecar/node_modules/$(dirname "$module")"
  cp -RL "$root/node_modules/$module" "$app/Contents/Resources/sidecar/node_modules/$module"
done

# Electron Forge generates the icon; without it the bundle uses the default app icon.
[ -f "$root/build/icon.icns" ] && cp "$root/build/icon.icns" "$app/Contents/Resources/icon.icns"
# The license files the Electron app's Resources hold, which Settings opens, and Node's license.
# `pnpm notices:generate` writes THIRD_PARTY_NOTICES.md.
legal=(
  "$root/LICENSE"
  "$root/DISTRIBUTION_NOTICES.md"
  "$root/THIRD_PARTY_NOTICES.md"
  "$root/node_modules/fluxmail/LICENSE.md"
)
for file in "${legal[@]}"; do
  if [ -f "$file" ]; then
    cp "$file" "$app/Contents/Resources/"
  else
    echo "bundle.sh: warning: $file is missing, so the bundle doesn't include it." >&2
  fi
done
# The shell's Rust crates and their licenses, after the npm packages' notices.
target_triple="aarch64-apple-darwin"
[ "$arch" = "x86_64" ] && target_triple="x86_64-apple-darwin"
rust_notices="$(mktemp)"
"$node" "$root/scripts/native-notices.mjs" "$rust_notices" "$target_triple" > /dev/null
notices="$app/Contents/Resources/THIRD_PARTY_NOTICES.md"
[ -f "$notices" ] && printf '\n' >> "$notices"
cat "$rust_notices" >> "$notices"
rm -f "$rust_notices"
node_license="$(dirname "$node")/../LICENSE"
if [ -f "$node_license" ]; then
  cp "$node_license" "$app/Contents/Resources/NODE_LICENSE"
else
  echo "bundle.sh: warning: Node's LICENSE wasn't found beside $node." >&2
fi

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
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSAppTransportSecurity</key>
  <dict>
    <key>NSAllowsArbitraryLoads</key><false/>
  </dict>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint -s "$app/Contents/Info.plist"
echo "$app"
