#!/usr/bin/env bash
# Signs the release bundle that `pnpm native:package` made, notarizes it when Apple credentials
# are set, and writes the ZIP the updater downloads and a DMG to native/out/make. Signing reads the
# variables the Electron app's packaging read, so releases keep the same identity:
#
# - No APPLE_SIGNING_IDENTITY: an ad hoc signature, as the Electron app's untrusted builds have.
#   macOS asks before opening it, and the updater refuses it, since it has no stable identity.
# - APPLE_SIGNING_IDENTITY (and APPLE_SIGNING_KEYCHAIN for a keychain off the search list): signed
#   with that identity, without the hardened runtime, as self-signed Electron builds are.
# - APPLE_API_KEY, APPLE_API_KEY_ID and APPLE_API_ISSUER as well: hardened runtime, a timestamp,
#   the entitlements Node needs, notarization and a stapled ticket.
#
# Usage: native/scripts/make.sh [path to the app]
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
app="${1:-$root/native/target/release/Fluxmail.app}"
out="$root/native/out/make"
entitlements="$root/build/entitlements.mac.plist"

fail() {
  echo "make.sh: $*" >&2
  exit 1
}

[ -d "$app/Contents/MacOS" ] || fail "$app isn't an app bundle. Run pnpm native:package first."

# Trimmed of surrounding whitespace. xargs would choke on an apostrophe in the name.
identity="$(printf '%s' "${APPLE_SIGNING_IDENTITY:-}" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')"
keychain="${APPLE_SIGNING_KEYCHAIN:-}"
notary=0
for value in "${APPLE_API_KEY:-}" "${APPLE_API_KEY_ID:-}" "${APPLE_API_ISSUER:-}"; do
  [ -n "$value" ] && notary=$((notary + 1))
done
[ "$notary" -eq 0 ] || [ "$notary" -eq 3 ] ||
  fail "set all three Apple notarization variables or remove all of them."
[ "$notary" -eq 0 ] || [ -n "$identity" ] || fail "Apple notarization requires APPLE_SIGNING_IDENTITY."

sign=(codesign --force)
if [ -z "$identity" ]; then
  mode="ad hoc"
  sign+=(--sign - --timestamp=none)
else
  sign+=(--sign "$identity")
  [ -n "$keychain" ] && sign+=(--keychain "$keychain")
  if [ "$notary" -eq 3 ]; then
    mode="Developer ID, notarized"
    sign+=(--options runtime --timestamp)
  else
    mode="self-signed"
    sign+=(--timestamp=none)
  fi
fi
echo "make.sh: signing $app ($mode)"

# Inside out: the native modules Node loads, Node with the JIT entitlements its V8 needs under the
# hardened runtime, then the bundle, which signs the shell's binary as its main executable.
while IFS= read -r -d '' module; do
  "${sign[@]}" "$module"
done < <(find "$app/Contents/Resources" -type f -name '*.node' -print0)
if [ "$notary" -eq 3 ]; then
  "${sign[@]}" --entitlements "$entitlements" "$app/Contents/MacOS/node"
else
  "${sign[@]}" "$app/Contents/MacOS/node"
fi
"${sign[@]}" "$app"
codesign --verify --deep --strict "$app"

version="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist")"
arch="$(lipo -archs "$app/Contents/MacOS/Fluxmail")"
[ "$arch" = "x86_64" ] && arch="x64"
# The file names the Electron app's releases used, which its update feed and the release
# verifier expect.
mkdir -p "$out"
zip="$out/Fluxmail-darwin-$arch-$version.zip"
dmg="$out/Fluxmail-$version-$arch.dmg"
rm -f "$zip" "$dmg"

if [ "$notary" -eq 3 ]; then
  echo "make.sh: notarizing"
  ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
  xcrun notarytool submit "$zip" --key "$APPLE_API_KEY" --key-id "$APPLE_API_KEY_ID" \
    --issuer "$APPLE_API_ISSUER" --wait
  xcrun stapler staple "$app"
  rm -f "$zip"
fi

# The updater downloads the ZIP. The DMG is for a first install, with the app beside a link to
# Applications.
ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
staging="$(mktemp -d)"
trap 'rm -rf "$staging"' EXIT
cp -R "$app" "$staging/"
ln -s /Applications "$staging/Applications"
hdiutil create -quiet -volname "Fluxmail" -srcfolder "$staging" -fs HFS+ -format UDZO "$dmg"
if [ "$notary" -eq 3 ]; then
  xcrun notarytool submit "$dmg" --key "$APPLE_API_KEY" --key-id "$APPLE_API_KEY_ID" \
    --issuer "$APPLE_API_ISSUER" --wait
  xcrun stapler staple "$dmg"
elif [ -n "$identity" ]; then
  "${sign[@]}" "$dmg"
fi
echo "$zip"
echo "$dmg"
