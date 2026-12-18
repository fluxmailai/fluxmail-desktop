#!/usr/bin/env bash
# Runs the shell's demos on a debug build, each with fake mail, a new profile and its window kept
# off the screen, and fails if one panics, logs an error, reports a script error in the reading pane
# or doesn't quit in time. CI runs it after `pnpm native:build`.
# Usage: native/scripts/demos.sh [demo files]   (default: every file in native/demos)
# Logs go to $FLUXMAIL_DEMO_LOGS, or a new temporary directory, one file per demo.
# $FLUXMAIL_DEMO_JOBS sets how many run at once (default 8).
set -uo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
binary="$root/native/target/debug/fluxmail"
limit="${FLUXMAIL_DEMO_LIMIT:-150}"
# How many demos run at once. A demo spends nearly all its time in its `wait` steps: with its
# WebKit processes and mail service it averages a few percent of one core and about 150 MB, so 8
# fit on CI's 3-core macOS runner.
parallel="${FLUXMAIL_DEMO_JOBS:-8}"
logs="${FLUXMAIL_DEMO_LOGS:-$(mktemp -d)}"
# Log lines that fail a demo: a panic, an error, or a script error in the reading pane.
failure='panicked| ERROR |the reader failed'
mkdir -p "$logs"
[ -x "$binary" ] || { echo "demos.sh: $binary is missing. Run pnpm native:build first." >&2; exit 1; }

if [ "$#" -eq 0 ]; then
  set -- "$root"/native/demos/*.txt
fi

# Each demo as an absolute path, since the app starts from the repository root.
demos=()
for demo in "$@"; do
  [ -r "$demo" ] || { echo "demos.sh: can't read $demo" >&2; exit 1; }
  demos+=("$(cd "$(dirname "$demo")" && pwd)/$(basename "$demo")")
done

# Longest first, by the time each demo's `wait` steps add up to, so a long demo doesn't start
# last and hold up the end of the run.
ordered=()
while IFS= read -r demo; do
  ordered+=("$demo")
done < <(for demo in "${demos[@]}"; do
  awk -v file="$demo" '$1 == "wait" { total += $2 } END { printf "%d\t%s\n", total, file }' < "$demo"
done | sort -rn | cut -f2-)
if [ "${#ordered[@]}" -ne "${#demos[@]}" ]; then
  echo "demos.sh: couldn't order the demos" >&2
  exit 1
fi
set -- "${ordered[@]}"

# Runs one demo and prints its result. Each demo has its own profile and a hidden window, so
# several can run at once.
run_demo() {
  local demo="$1" name="$2"
  shift 2
  local profile log pid waited problem status errors report error_lines
  profile="$(mktemp -d)"
  printf '%s\n' '{"version":5,"appearance":"system","dockBadge":true,"blockRemoteImages":true,"imageRelay":false,"undoSendDelaySeconds":10}' \
    > "$profile/desktop-preferences.json"
  log="$logs/$name.log"
  (
    cd "$root" &&
      exec env RUST_LOG=fluxmail=debug FLUXMAIL_NATIVE_ROOT="$root" FLUXMAIL_NATIVE_DEMO="$demo" \
        FLUXMAIL_DESKTOP_FAKE_MAIL=1 FLUXMAIL_DESKTOP_E2E_HEADLESS=1 \
        FLUXMAIL_DESKTOP_TEST_DATA_DIR="$profile" FLUXMAIL_DATA_DIR="$profile/.fluxmail" \
        "$@" "$binary"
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
  errors="$(grep -cE "$failure" "$log")"
  if [ -z "$problem" ] && [ "$errors" -ne 0 ]; then
    problem="logged $errors errors"
  fi
  rm -rf "$profile"
  if [ -n "$problem" ]; then
    report="FAIL  $name: $problem ($log)"
    error_lines="$(grep -E "$failure" "$log" | head -5 | sed 's/^/      /')"
    [ -n "$error_lines" ] && report="$report
$error_lines"
    # One write, so lines from demos running at once don't interleave.
    printf '%s\n' "$report"
    touch "$results/$name"
  else
    echo "ok    $name (${waited}s)"
  fi
}

# A failed demo leaves a file named after it here.
results="$(mktemp -d)"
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
    update-unsupported)
      extra=(FLUXMAIL_DESKTOP_FAKE_UPDATES=current,unsupported FLUXMAIL_DESKTOP_FAKE_UPDATE_DELAY_MS=1500)
      ;;
    delete-forever)
      extra=(FLUXMAIL_DESKTOP_FAKE_PERMANENT_DELETE=1)
      ;;
    account-filter)
      extra=(FLUXMAIL_DESKTOP_FAKE_SECOND_ACCOUNT=1)
      ;;
  esac
  # Bash 3.2, which macOS ships, has no `wait -n`, so this checks for a free slot each second.
  while [ "$(jobs -pr | wc -l)" -ge "$parallel" ]; do
    sleep 1
  done
  run_demo "$demo" "$name" ${extra[@]+"${extra[@]}"} &
done
wait

failed="$(ls "$results")"
rm -rf "$results"
if [ -n "$failed" ]; then
  echo "demos.sh: $(echo "$failed" | wc -l | tr -d ' ') demos failed: $(echo "$failed" | paste -sd ' ' -)" >&2
  exit 1
fi
