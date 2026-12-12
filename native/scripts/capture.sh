#!/usr/bin/env bash
# Records the GPUI shell on a temporary virtual display, driven by a scripted demo, so a recording
# never takes over the desktop, the cursor or keyboard focus. Uses fake mail and a new profile.
#
# Usage: native/scripts/capture.sh <demo steps file> <output.mp4>
# See native/src/demo.rs for the steps. The demo should end with `quit`.
set -euo pipefail

steps="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
output="$2"
root="$(cd "$(dirname "$0")/../.." && pwd)"
work="$root/.context/capture"
width=1600
height=1000
mkdir -p "$work" "$(dirname "$output")"

# One capture at a time: two would each add a virtual display.
lock="$work/lock"
if ! mkdir "$lock" 2>/dev/null; then
  echo "capture: another capture is running (remove $lock if none is)." >&2
  exit 1
fi
app_pid=""
recorder_pid=""
cleanup() {
  [ -n "$recorder_pid" ] && kill -INT "$recorder_pid" 2>/dev/null && wait "$recorder_pid" 2>/dev/null || true
  [ -n "$app_pid" ] && kill "$app_pid" 2>/dev/null || true
  rmdir "$lock" 2>/dev/null || true
}
trap cleanup EXIT

helper="$work/libfluxmail-capture.dylib"
clang -fobjc-arc -dynamiclib -framework Cocoa -framework CoreGraphics \
  -o "$helper" "$root/native/scripts/capture/capture_display.m"
displays="$work/capture-displays"
clang -framework CoreGraphics -o "$displays" "$root/native/scripts/capture/capture_displays.c"

# A locked screen records as the bare desktop, and macOS won't arrange a new display on it.
# Plain grep reads all of ioreg's output: with -q, ioreg could die of SIGPIPE and fail pipefail.
if ioreg -n Root -d1 -k IOConsoleLocked | grep '"IOConsoleLocked" = Yes' >/dev/null; then
  echo "capture: the screen is locked. Unlock it and record again." >&2
  exit 1
fi

# macOS sometimes keeps a capture display after its process dies, and only a logout removes it.
# Never add another one on top.
if [ -n "$("$displays")" ]; then
  echo "capture: a capture display from an earlier run is still connected (display $("$displays" | paste -sd " " -)). Log out and back in to remove it before recording again." >&2
  exit 1
fi

(cd "$root" && pnpm exec vite build --config vite.sidecar.config.ts >/dev/null &&
  pnpm exec vite build --config vite.reader.config.ts >/dev/null &&
  pnpm exec vite build --config vite.editor.config.ts >/dev/null)
(cd "$root/native" && cargo build --quiet)

profile="$(mktemp -d "${TMPDIR:-/tmp}/fluxmail-capture-XXXXXX")"
# Saved settings, as the e2e tests seed them. The image relay is off so a recording never calls
# the hosted relay. FLUXMAIL_CAPTURE_PREFERENCES names a JSON file to use instead.
if [ -n "${FLUXMAIL_CAPTURE_PREFERENCES:-}" ]; then
  cp "$FLUXMAIL_CAPTURE_PREFERENCES" "$profile/desktop-preferences.json"
else
  printf '%s\n' '{"version":5,"appearance":"system","dockBadge":true,"blockRemoteImages":true,"imageRelay":false,"undoSendDelaySeconds":10}' \
    >"$profile/desktop-preferences.json"
fi
report="$work/report.json"
rm -f "$report"
FLUXMAIL_CAPTURE_ISOLATED=1 \
  FLUXMAIL_CAPTURE_REPORT="$report" \
  FLUXMAIL_CAPTURE_DISPLAY_WIDTH="$width" \
  FLUXMAIL_CAPTURE_DISPLAY_HEIGHT="$height" \
  DYLD_INSERT_LIBRARIES="$helper" \
  FLUXMAIL_NATIVE_ROOT="$root" \
  FLUXMAIL_NATIVE_DEMO="$steps" \
  FLUXMAIL_DESKTOP_FAKE_MAIL=1 \
  FLUXMAIL_DESKTOP_E2E_HEADLESS=1 \
  FLUXMAIL_DESKTOP_TEST_DATA_DIR="$profile" \
  FLUXMAIL_DATA_DIR="$profile/.fluxmail" \
  "$root/native/target/debug/fluxmail" 2>"$work/app.log" &
app_pid=$!

# Find the AVFoundation screen that is the virtual display, by its size. Never record another one.
screen=""
# Give macOS time to add the display: stopping the app while it does can leave the display behind.
for _ in $(seq 1 120); do
  sleep 0.25
  grep -q "capture: virtual display" "$work/app.log" 2>/dev/null || continue
  for index in $(ffmpeg -hide_banner -f avfoundation -list_devices true -i "" 2>&1 |
    sed -n 's/.*\[\([0-9]*\)\] Capture screen.*/\1/p'); do
    size="$(ffmpeg -hide_banner -f avfoundation -capture_cursor 0 -i "$index:none" -frames:v 1 \
      -f null - 2>&1 | sed -n 's/.*Video: .*, \([0-9]*x[0-9]*\).*/\1/p' | head -1)"
    if [ "$size" = "${width}x${height}" ]; then
      screen="$index"
      break 2
    fi
  done
done
if [ -z "$screen" ]; then
  echo "capture: could not find the virtual display; see $work/app.log" >&2
  exit 1
fi

# The helper centers the window, whose frame is 1440x901 (top at y=49.5) with the title bar drawn into it.
ffmpeg -hide_banner -loglevel error -y -f avfoundation -framerate 30 -capture_cursor 0 \
  -i "$screen:none" -vf "crop=1440:900:80:50" -c:v libx264 -pix_fmt yuv420p \
  -movflags +faststart "$output" </dev/null &
recorder_pid=$!

# A demo ends with `quit`. Stop one that runs past the limit, and fail the capture.
limit="${FLUXMAIL_CAPTURE_LIMIT:-180}"
for _ in $(seq 1 $((limit * 4))); do
  kill -0 "$app_pid" 2>/dev/null || break
  sleep 0.25
done
if kill -0 "$app_pid" 2>/dev/null; then
  echo "capture: the demo ran longer than ${limit}s; see $work/app.log" >&2
  exit 1
fi
wait "$app_pid" || true
app_pid=""
sleep 0.5
kill -INT "$recorder_pid" 2>/dev/null || true
wait "$recorder_pid" 2>/dev/null || true
recorder_pid=""
rm -rf "$profile"
for _ in $(seq 1 20); do
  [ -z "$("$displays")" ] && break
  sleep 0.25
done
if [ -n "$("$displays")" ]; then
  echo "capture: macOS kept the capture display after the app quit. Log out and back in to remove it." >&2
  exit 1
fi
cat "$report" 2>/dev/null || echo "capture: the helper wrote no report" >&2
echo "$output"
