#!/usr/bin/env bash
# Sets up the git hooks in hk.pkl. `pnpm install` runs it through the prepare script.
#
# The hooks are git config entries (hook.<name>.command, Git 2.54 or later), which every
# worktree of this repository shares. Each one runs scripts/hk.sh from the checkout the
# commit or push happens in, so a checkout of a branch without hk does nothing, and the
# pinned hk is downloaded again if its cache is gone. HK=0 skips them.
set -euo pipefail

[ -z "${CI:-}" ] || exit 0

version="$(git --version | sed -E 's/^git version ([0-9]+)\.([0-9]+).*/\1 \2/')"
read -r major minor <<<"$version"
if [ "$major" -lt 2 ] || { [ "$major" -eq 2 ] && [ "$minor" -lt 54 ]; }; then
  echo "The git hooks need Git 2.54 or later, and this is $(git --version). They aren't set up." >&2
  exit 0
fi

for hook in pre-commit pre-push; do
  git config --local "hook.fluxmail-$hook.event" "$hook"
  git config --local "hook.fluxmail-$hook.command" \
    "test \"\${HK:-1}\" = 0 || test ! -x scripts/hk.sh || scripts/hk.sh run $hook --from-hook"
done
