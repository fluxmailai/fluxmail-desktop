#!/usr/bin/env bash
# Sets up the git hooks in hk.pkl. `pnpm install` runs it through the prepare script. It never
# fails the install: when it can't set the hooks up, it says why and stops.
#
# The hooks are git config entries (hook.<name>.command, Git 2.54 or later), which every
# worktree of this repository shares. Each one runs this repository's scripts from the checkout
# the commit or push happens in, so a checkout of a branch without them does nothing, and the
# pinned hk is downloaded again if its cache is gone. HK=0 skips them.
#
# Because they run the checked-out branch's hk.pkl, scripts and tests, a commit or push on a
# branch runs that branch's code. Set HK=0 to work on a branch whose code you don't trust.
set -uo pipefail

[ -z "${CI:-}" ] || exit 0
command -v git >/dev/null && git rev-parse --git-dir >/dev/null 2>&1 || exit 0

skip() {
  echo "The git hooks aren't set up: $1" >&2
  exit 0
}

read -r major minor < <(git --version | sed -E 's/^git version ([0-9]+)\.([0-9]+).*/\1 \2/')
if [ "$major" -lt 2 ] || { [ "$major" -eq 2 ] && [ "$minor" -lt 54 ]; }; then
  skip "they need Git 2.54 or later, and this is $(git --version)."
fi
scripts/hk.sh --version >/dev/null || skip "hk doesn't run here."

set_config() {
  # Several worktrees can install at once, and git doesn't wait for another's lock on the shared
  # config, so write only what differs, and try again when the lock is taken.
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    [ "$(git config --local --get "$1")" != "$2" ] || return 0
    git config --local "$1" "$2" 2>/dev/null && return 0
    sleep 0.2
  done
  skip "git config $1 failed. Run bash scripts/install-hooks.sh again."
}

# Git refuses to run any hook while one has an event but no command, so each command goes in
# before its event: an install that stops halfway leaves nothing that breaks git.
skip_unless='test "${HK:-1}" = 0 || test ! -x'
set_config hook.fluxmail-pre-commit.command \
  "$skip_unless scripts/hk.sh || scripts/hk.sh run pre-commit --from-hook"
set_config hook.fluxmail-pre-commit.event pre-commit
set_config hook.fluxmail-pre-push.command \
  "$skip_unless scripts/pre-push.sh || scripts/pre-push.sh"
set_config hook.fluxmail-pre-push.event pre-push
