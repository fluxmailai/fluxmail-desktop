#!/usr/bin/env bash
# Runs a command and fails when the command fails or takes longer than its budget, so a check
# that gets slower fails CI instead of slowing every run down.
#
#   scripts/within-budget.sh <seconds> <label> <command> [arguments...]
set -uo pipefail

budget="$1"
label="$2"
shift 2
now() { perl -MTime::HiRes=time -e 'printf "%.3f", time'; }

start="$(now)"
"$@"
status=$?
elapsed="$(perl -e "printf '%.2f', $(now) - $start")"

if perl -e "exit !($elapsed > $budget)"; then
  echo "::error::$label took ${elapsed}s, over its ${budget}s budget."
  [ "$status" -ne 0 ] || status=1
else
  echo "$label took ${elapsed}s of its ${budget}s budget."
fi
exit "$status"
