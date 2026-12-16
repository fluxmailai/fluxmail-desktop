#!/usr/bin/env bash
# The pre-push hook. hk.pkl's pre-push checks run on the files in this checkout, so this script
# first makes sure those files are what the push sends: every pushed commit is the checked-out
# HEAD, and nothing is changed or new. Then it runs the checks.
set -euo pipefail

# Git sets GIT_DIR and similar variables for hooks. A test that runs git in a temporary folder
# would inherit them and change this repository instead.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_OBJECT_DIRECTORY GIT_COMMON_DIR GIT_PREFIX

head="$(git rev-parse HEAD)"
refs="$(cat)"
branches=0
while read -r local_ref local_sha _remote_ref _remote_sha; do
  [ -n "${local_ref:-}" ] || continue
  # A tag names a commit that CI has already checked, such as a release tag on main.
  case "$local_ref" in refs/tags/*) continue ;; esac
  # A push that deletes a branch sends no commit.
  [ "$local_sha" != "0000000000000000000000000000000000000000" ] || continue
  branches=$((branches + 1))
  if [ "$local_sha" != "$head" ]; then
    echo "The pre-push checks run on this checkout, but the push sends $local_ref, which isn't HEAD." >&2
    echo "Push from a checkout of $local_ref, or skip the checks with HK=0." >&2
    exit 1
  fi
done <<<"$refs"
# Only tags or branch deletions: no commit for the checks to cover.
[ "$branches" -gt 0 ] || exit 0

if [ -n "$(git status --porcelain)" ]; then
  echo "The pre-push checks run on this checkout, and it has changes the push doesn't send:" >&2
  git status --short >&2
  echo "Commit them or set them aside, or skip the checks with HK=0." >&2
  exit 1
fi

printf '%s\n' "$refs" | scripts/hk.sh run pre-push --from-hook "$@"
