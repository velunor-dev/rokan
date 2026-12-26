#!/bin/bash
# Thread Sanitizer run of the terminal flood stress suite (RokanTests/TerminalStressTests), manual and not part of
# check.sh: Debug with -enableThreadSanitizer YES, in derived data of its own (ROKAN_DERIVED_DATA with -tsan appended)
# so the sanitized build does not replace check.sh's. It fails when xcodebuild fails or when its output carries a
# ThreadSanitizer report ("ThreadSanitizer:", as in its WARNING and SUMMARY lines; the hosted app's standard error
# reaches the test log, and the echoed command line names the flag, so the bare word is not enough).
# shortcut: only Swift is instrumented; the Rust static library is not, since TSan needs a nightly Rust toolchain and
# the workspace is pinned to 1.100.0, so races inside the core are left to the Rust tests; instrument the
# library too (-Zsanitizer=thread with build-std) once a nightly toolchain is allowed in CI.
set -euo pipefail
cd "$(dirname "$0")/.."
DD="${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}-tsan"
scripts/gen.sh >/dev/null
log=$(mktemp)
trap 'rm -f "$log"' EXIT
status=0
xcodebuild test -project Rokan.xcodeproj -scheme Rokan -configuration Debug -destination "platform=macOS,arch=$(uname -m)" \
  -derivedDataPath "$DD" -parallel-testing-enabled NO -enableThreadSanitizer YES \
  -only-testing RokanTests/TerminalStressTests 2>&1 | tee "$log" || status=$?
if [ "$status" != 0 ]; then
  echo "FAIL: xcodebuild exited with status $status" >&2
  exit 1
fi
if grep -q "ThreadSanitizer:" "$log"; then
  echo "FAIL: ThreadSanitizer reported a problem" >&2
  exit 1
fi
echo "TSan: TerminalStressTests passed with no ThreadSanitizer report"
