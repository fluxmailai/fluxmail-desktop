#!/usr/bin/env bash
# Runs the Bun that .bun-version pins. The first run downloads it from npm, checks it against the
# integrity hash below and keeps it in ~/.cache/fluxmail-desktop/bun.
#
# To change versions, update .bun-version and add the new version's hashes from
# `npm view @oven/bun-<platform>@<version> dist.integrity`. The pin is a canary build because
# `bun fmt`, `bun lint` and `bun check`, which the fmt, lint and check scripts and CI's Format,
# Lint and Types steps run, aren't in a stable release yet. bun-types in package.json is the
# canary published from the same day's build.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
version="$(tr -d '[:space:]' <"$root/.bun-version")"

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) platform=linux-x64 ;;
  Linux-aarch64 | Linux-arm64) platform=linux-aarch64 ;;
  Darwin-arm64) platform=darwin-aarch64 ;;
  Darwin-x86_64) platform=darwin-x64 ;;
  *)
    echo "No Bun build is pinned for $(uname -s) $(uname -m)." >&2
    exit 1
    ;;
esac

case "$version $platform" in
  "1.4.5-canary.20261208.1 linux-x64") integrity="sha512-ew3sOvj+MjcroKXKZy16mRqXM9GzwLbXitMBR+YQuxcOlCI2ivGAaZnccSVmp9wM/fyWpi8a0th+LBya2zPMbg==" ;;
  "1.4.5-canary.20261208.1 linux-aarch64") integrity="sha512-+H6YRK8KrZgIrRpWB1aoZEzQqfrQhd/iUJSscAoVYvvO2HFH0fjpmEO4GHAz9pE4EQ8EzTOupfjXvDuoYNVPMw==" ;;
  "1.4.5-canary.20261208.1 darwin-aarch64") integrity="sha512-r+zsr8FfqdN7BdppOdJi74b1rCwfJAfZnKAXF9RAHoL4YRaDDAQG9B/chGJqpNKa86U3mCeIz1ciSgG6FUr2Bg==" ;;
  "1.4.5-canary.20261208.1 darwin-x64") integrity="sha512-JT9I2aMEP5ElWSm1LPxwAdgkz2j6qGPnSpMYioheU7hoMWNDvihHzV8rymM56dY2wAYX7iV1gGlQsK25drO3QQ==" ;;
  *)
    echo "scripts/bun.sh has no hash for Bun $version on $platform. Add it." >&2
    exit 1
    ;;
esac

cache="${XDG_CACHE_HOME:-$HOME/.cache}/fluxmail-desktop/bun"
bin="$cache/bun-$version-$platform"

# The package is kept next to the binary. CI caches only the package, so each job checks a
# restored copy against the pinned hash before it runs anything from it.
package="$bin.tgz"

if [ ! -x "$bin" ]; then
  mkdir -p "$cache"
  # Work happens in the cache folder, so the last steps are renames on one file system: another
  # run sees either nothing or a whole checked file.
  tmp="$(mktemp -d "$cache/download.XXXXXX")"
  trap 'rm -rf "$tmp"' EXIT
  if [ -f "$package" ]; then
    cp "$package" "$tmp/bun.tgz"
  else
    echo "Downloading Bun $version for $platform." >&2
    curl -fsSL "https://registry.npmjs.org/@oven/bun-$platform/-/bun-$platform-$version.tgz" -o "$tmp/bun.tgz"
  fi
  actual="sha512-$(openssl dgst -sha512 -binary "$tmp/bun.tgz" | base64 | tr -d '\n')"
  if [ "$actual" != "$integrity" ]; then
    rm -f "$package"
    echo "The Bun package doesn't match its pinned hash: expected $integrity, got $actual." >&2
    exit 1
  fi
  tar -xzf "$tmp/bun.tgz" -C "$tmp" package/bin/bun
  [ -f "$package" ] || mv -f "$tmp/bun.tgz" "$package"
  mv -f "$tmp/package/bin/bun" "$bin"
  # exec skips the EXIT trap.
  rm -rf "$tmp"
  trap - EXIT
fi

exec "$bin" "$@"
