#!/usr/bin/env bash
# Runs a command and fails when the command fails or takes longer than its budget, so a check
# that gets slower fails CI instead of slowing every run down.
#
#   scripts/within-budget.sh <seconds> <command> [arguments...]
set -uo pipefail

budget="$1"
shift
now() { perl -MTime::HiRes=time -e 'printf "%.3f", time'; }

start="$(now)"
"$@"
status=$?
elapsed="$(perl -e "printf '%.2f', $(now) - $start")"

if perl -e "exit !($elapsed > $budget)"; then
  echo "::error::$* took ${elapsed}s, over its ${budget}s budget."
  [ "$status" -ne 0 ] || status=1
else
  echo "$* took ${elapsed}s of its ${budget}s budget."
fi
exit "$status"
