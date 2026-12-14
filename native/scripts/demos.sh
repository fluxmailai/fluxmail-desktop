#!/usr/bin/env bash
# Runs the shell's demos on a debug build, each with fake mail, a new profile and its window kept
# off the screen, and fails if one panics, logs an error or doesn't quit in time. CI runs it after
# `pnpm native:build`.
# Usage: native/scripts/demos.sh [demo files]   (default: every file in native/demos)
# Logs go to $FLUXMAIL_DEMO_LOGS, or a new temporary directory, one file per demo.
set -uo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
binary="$root/native/target/debug/fluxmail"
limit="${FLUXMAIL_DEMO_LIMIT:-150}"
logs="${FLUXMAIL_DEMO_LOGS:-$(mktemp -d)}"
mkdir -p "$logs"
[ -x "$binary" ] || { echo "demos.sh: $binary is missing. Run pnpm native:build first." >&2; exit 1; }

if [ "$#" -eq 0 ]; then
  set -- "$root"/native/demos/*.txt
fi

failed=()
for demo in "$@"; do
  name="$(basename "$demo" .txt)"
  extra=()
  case "$name" in
    # restart needs a database from a newer Fluxmail, save-panel opens a panel on the real screen
    # and edit-menu writes the clipboard, so these run only by hand.
    restart | save-panel | edit-menu)
      echo "skip  $name"
      continue
      ;;
    updates)
      extra=(FLUXMAIL_DESKTOP_FAKE_UPDATES=current,available FLUXMAIL_DESKTOP_FAKE_UPDATE_DELAY_MS=1500)
      ;;
    delete-forever)
      extra=(FLUXMAIL_DESKTOP_FAKE_PERMANENT_DELETE=1)
      ;;
  esac
  profile="$(mktemp -d)"
  printf '%s\n' '{"version":5,"appearance":"system","dockBadge":true,"blockRemoteImages":true,"imageRelay":false,"undoSendDelaySeconds":10}' \
    > "$profile/desktop-preferences.json"
  log="$logs/$name.log"
  (
    cd "$root" &&
      exec env RUST_LOG=fluxmail=debug FLUXMAIL_NATIVE_ROOT="$root" FLUXMAIL_NATIVE_DEMO="$demo" \
        FLUXMAIL_DESKTOP_FAKE_MAIL=1 FLUXMAIL_DESKTOP_E2E_HEADLESS=1 \
        FLUXMAIL_DESKTOP_TEST_DATA_DIR="$profile" FLUXMAIL_DATA_DIR="$profile/.fluxmail" \
        ${extra[@]+"${extra[@]}"} "$binary"
  ) > "$log" 2>&1 &
  pid=$!
  waited=0
  while kill -0 "$pid" 2> /dev/null && [ "$waited" -lt "$limit" ]; do
    sleep 1
    waited=$((waited + 1))
  done
  problem=""
  if kill -0 "$pid" 2> /dev/null; then
    kill "$pid" 2> /dev/null
    problem="didn't quit within ${limit}s"
  fi
  wait "$pid" 2> /dev/null
  status=$?
  if [ -z "$problem" ] && [ "$status" -ne 0 ]; then
    problem="exited with status $status"
  fi
  errors="$(grep -cE 'panicked| ERROR ' "$log")"
  if [ -z "$problem" ] && [ "$errors" -ne 0 ]; then
    problem="logged $errors errors"
  fi
  rm -rf "$profile"
  if [ -n "$problem" ]; then
    echo "FAIL  $name: $problem ($log)"
    grep -E 'panicked| ERROR ' "$log" | head -5 | sed 's/^/      /'
    failed+=("$name")
  else
    echo "ok    $name (${waited}s)"
  fi
done

if [ "${#failed[@]}" -ne 0 ]; then
  echo "demos.sh: ${#failed[@]} demos failed: ${failed[*]}" >&2
  exit 1
fi
