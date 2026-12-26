#!/bin/bash
# Run via scripts/e2e.sh --run apple/scripts/e2e.sh against the OpenSSH containers.
# Forward fixture variables through xcodebuild's TEST_RUNNER_ prefix. RealBackendHostTests is disabled
# without ROKAN_E2E_PORT, so check the result bundle for exactly one pass per test even if xcodebuild succeeds.
set -euo pipefail
cd "$(dirname "$0")/.."
DD="${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}"
names=(ROKAN_E2E_HOST ROKAN_E2E_PORT ROKAN_E2E_HOST_KEY ROKAN_E2E_USER_KEY ROKAN_E2E_CONTAINER ROKAN_E2E_TARGET_NAME
  ROKAN_E2E_TARGET_HOST_KEY)
for name in "${names[@]}"; do
  if [ -z "${!name:-}" ]; then
    echo "$name is not set; run scripts/e2e.sh --run apple/scripts/e2e.sh" >&2
    exit 2
  fi
  export "TEST_RUNNER_$name=${!name}"
done
TEST_RUNNER_ROKAN_E2E_DOCKER=$(command -v docker)
export TEST_RUNNER_ROKAN_E2E_DOCKER
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
scripts/gen.sh
xcodebuild test -project Rokan.xcodeproj -scheme Rokan -configuration Debug -destination "platform=macOS,arch=$(uname -m)" \
  -derivedDataPath "$DD" -parallel-testing-enabled NO -only-testing:RokanTests/RealBackendHostTests \
  -resultBundlePath "$tmp/result.xcresult"
results=$(xcrun xcresulttool get test-results tests --path "$tmp/result.xcresult" \
  | jq -r '.. | objects | select(.nodeType == "Test Case") | "\(.name) \(.result)"')
status=0
for name in importConnectThroughJumpAndType wrongPasswordThenReconnect floodKeepsSiblingAndKeepalive; do
  if [ "$(grep -F "$name()" <<<"$results" || true)" != "$name() Passed" ]; then
    echo "FAIL: $name did not run exactly once and pass" >&2
    status=1
  fi
done
if [ "$status" != 0 ]; then
  echo "$results" >&2
fi
exit "$status"
