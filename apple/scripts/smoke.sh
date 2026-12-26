#!/bin/bash
# Smoke checks for selected Debug boot scenarios. Match Probe's "SMOKE ready <screen> <ms>" output
# and require a clean exit. Use Perl's alarm because macOS lacks a timeout command.
set -euo pipefail
DD="${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}"
app="$DD/Build/Products/Debug/Rokan.app/Contents/MacOS/Rokan"
for pair in populated:shell first-run:welcome root-missing:root-missing keystore-unavailable:keystore-unavailable keystore-denied:keystore-denied keystore-waiting:keystore-waiting locked:locked; do
  scenario=${pair%%:*}
  screen=${pair#*:}
  status=0
  out=$(perl -e 'alarm shift; exec @ARGV' 10 "$app" -RokanMock "$scenario" -RokanSmoke 1) || status=$?
  echo "$scenario: $out (exit $status)"
  if [ "$status" != 0 ] || ! grep -qE "^SMOKE ready $screen [0-9]+$" <<<"$out"; then
    echo "FAIL: $scenario did not reach $screen with exit 0 within 10 s" >&2
    exit 1
  fi
done
