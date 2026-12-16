#!/usr/bin/env bash
# Runs the hk that this script pins, for the git hooks in hk.pkl. The first run downloads it from
# its GitHub release, checks it against the SHA-256 digest below and keeps it in
# ~/.cache/fluxmail-desktop/hk.
#
# To change versions, update version below and add the new release's digests from
# `gh api repos/jdx/hk/releases/tags/v<version> --jq '.assets[] | .name + " " + .digest'`.
set -euo pipefail

version=2.16.0

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) platform=x86_64-unknown-linux-gnu ;;
  Linux-aarch64 | Linux-arm64) platform=aarch64-unknown-linux-gnu ;;
  Darwin-arm64) platform=aarch64-apple-darwin ;;
  # A shell under Rosetta reports x86_64 on Apple silicon, where the arm64 build runs.
  Darwin-x86_64)
    [ "$(sysctl -n sysctl.proc_translated 2>/dev/null)" = 1 ] || {
      echo "hk publishes no build for Intel Macs." >&2
      exit 1
    }
    platform=aarch64-apple-darwin
    ;;
  *)
    echo "No hk build is pinned for $(uname -s) $(uname -m)." >&2
    exit 1
    ;;
esac

case "$version $platform" in
  "2.16.0 x86_64-unknown-linux-gnu") digest=d6c0cc24138dadf16ac63f815316db3a7d596868f49b6ac11cde2f7c9add1a33 ;;
  "2.16.0 aarch64-unknown-linux-gnu") digest=9085cf9a8eaaf9b29044490c61f496042fda8d154520c738e169d98b1f04bdd1 ;;
  "2.16.0 aarch64-apple-darwin") digest=490bf2fe9746f50843066825d7b3e0d0cd66b7d9f84d3bcba74fb3d66e271aaf ;;
  *)
    echo "scripts/hk.sh has no digest for hk $version on $platform. Add it." >&2
    exit 1
    ;;
esac

cache="${XDG_CACHE_HOME:-$HOME/.cache}/fluxmail-desktop/hk/$version-$platform"
bin="$cache/hk"

if [ ! -x "$bin" ]; then
  mkdir -p "$cache"
  # The download goes in the cache folder, so the last step is a rename on one file system:
  # another run sees either no binary or the whole checked one.
  tmp="$(mktemp -d "$cache/download.XXXXXX")"
  trap 'rm -rf "$tmp"' EXIT
  echo "Downloading hk $version for $platform." >&2
  curl -fsSL "https://github.com/jdx/hk/releases/download/v$version/hk-$platform.tar.gz" -o "$tmp/hk.tar.gz"
  actual="$(openssl dgst -sha256 -r "$tmp/hk.tar.gz" | cut -d' ' -f1)"
  if [ "$actual" != "$digest" ]; then
    echo "The hk download doesn't match its pinned digest: expected $digest, got $actual." >&2
    exit 1
  fi
  tar -xzf "$tmp/hk.tar.gz" -C "$tmp" hk
  mv -f "$tmp/hk" "$bin"
  # exec skips the EXIT trap.
  rm -rf "$tmp"
  trap - EXIT
fi

exec "$bin" "$@"
