#!/bin/bash
# Runs hosted tests, UI tests and captures on a Mac with matching Xcode and a logged-in console session.
# The UI runner needs permission to control that Mac. Keep products and the xctestrun file together under
# ~/rokan-tests for test-without-building. Screenshot runs replace the remote shots directory.
# The test host is chosen as in check.sh.
# The optional Sparkle test needs sign_update from the same derived data as the Debug app.
# --no-smoke leaves out the smoke launches; --smoke-only builds the app and runs only them.
# shortcut: one remote at a time and no locking, upgrade if two checkouts ever share a test Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ -n ${ROKAN_TEST_HOST+x} || ! -f ${XDG_CONFIG_HOME:-$HOME/.config}/rokan/test-host ]] ||
  { set -a; . "${XDG_CONFIG_HOME:-$HOME/.config}/rokan/test-host"; set +a; }
: "${ROKAN_TEST_HOST:?set ROKAN_TEST_HOST=user@host}"
SSH="${ROKAN_TEST_SSH:-ssh -o BatchMode=yes}"
DD="${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}"
action=build-for-testing
only=(-only-testing:RokanTests)
smoke=' && ROKAN_DERIVED_DATA=$HOME/rokan-tests/dd scripts/smoke.sh'
repeat=${ROKAN_TEST_REPEAT:+-run-tests-until-failure -test-iterations $ROKAN_TEST_REPEAT}
for arg in "$@"; do
case $arg in
  --no-smoke) smoke= ;;
  --smoke-only) action=build ;;
  --shots-only)
    : "${ROKAN_SHOTS:?set ROKAN_SHOTS to a local output directory}"
    action=build smoke= ;;
  --ui=all) only+=(-only-testing:RokanUITests) ;;
  --ui=?*) IFS=, read -ra names <<< "${arg#--ui=}"
    for name in "${names[@]}"; do only+=("-only-testing:RokanUITests/UITests/$name"); done ;;
  --host=?*) IFS=, read -ra names <<< "${arg#--host=}"
    only=(); smoke=
    for name in "${names[@]}"; do only+=("-only-testing:RokanTests/$name"); done ;;
  *) echo "usage: $0 [--no-smoke] [--smoke-only|--shots-only|--ui=all|--ui=testA,testB|--host=Suite/test,...]" >&2; exit 2 ;;
esac
done
xcodebuild -project Rokan.xcodeproj -scheme Rokan -configuration Debug -destination "platform=macOS,arch=$(uname -m)" \
  -derivedDataPath "$DD" "$action"
products="$DD/Build/Products"
$SSH "$ROKAN_TEST_HOST" 'mkdir -p rokan-tests/dd/Build/Products/Debug rokan-tests/scripts'
if [[ $action == build ]]; then
  rsync -a --delete -e "$SSH" "$products/Debug/Rokan.app" "$ROKAN_TEST_HOST:rokan-tests/dd/Build/Products/Debug/"
  if [[ -n $smoke ]]; then
    rsync -a -e "$SSH" scripts/smoke.sh "$ROKAN_TEST_HOST:rokan-tests/scripts/"
    $SSH "$ROKAN_TEST_HOST" "cd rokan-tests$smoke"
  fi
else
  run=$(cd "$products" && ls -t *.xctestrun | head -1)
  rsync -a --delete -e "$SSH" "$products/Debug" "$products/$run" "$ROKAN_TEST_HOST:rokan-tests/dd/Build/Products/"
  rsync -a -e "$SSH" scripts/smoke.sh "$ROKAN_TEST_HOST:rokan-tests/scripts/"
  $SSH "$ROKAN_TEST_HOST" "cd rokan-tests && xcodebuild test-without-building -xctestrun dd/Build/Products/$run \
    -destination platform=macOS -parallel-testing-enabled NO $(printf "%q " "${only[@]}")$repeat$smoke"
fi
if [ -n "${ROKAN_SHOTS:-}" ]; then
  rsync -aR -e "$SSH" scripts/shots.sh Rokan/ProbeShots.swift "$ROKAN_TEST_HOST:rokan-tests/"
  pages=
  if [[ ${ROKAN_SHOT_PAGES+x} ]]; then
    printf -v pages 'ROKAN_SHOT_PAGES=%q' "$ROKAN_SHOT_PAGES"
  fi
  if [[ -n ${ROKAN_SHOT_LANG:-} ]]; then
    printf -v pages '%s ROKAN_SHOT_LANG=%q' "$pages" "$ROKAN_SHOT_LANG"
  fi
  $SSH "$ROKAN_TEST_HOST" "cd rokan-tests && rm -rf shots && $pages ROKAN_DERIVED_DATA=\$HOME/rokan-tests/dd scripts/shots.sh shots"
  mkdir -p "$ROKAN_SHOTS"
  rsync -a -e "$SSH" "$ROKAN_TEST_HOST:rokan-tests/shots/" "$ROKAN_SHOTS/"
fi
if [[ $action != build && ${ROKAN_UPDATE_E2E:-} == 1 ]]; then
  bin=SourcePackages/artifacts/sparkle/Sparkle/bin
  $SSH "$ROKAN_TEST_HOST" "mkdir -p rokan-tests/scripts/tests rokan-tests/dd/$bin"
  rsync -a -e "$SSH" scripts/package.sh "$ROKAN_TEST_HOST:rokan-tests/scripts/"
  rsync -a -e "$SSH" scripts/tests/update-e2e.sh "$ROKAN_TEST_HOST:rokan-tests/scripts/tests/"
  rsync -a -e "$SSH" "$DD/$bin/sign_update" "$ROKAN_TEST_HOST:rokan-tests/dd/$bin/"
  $SSH "$ROKAN_TEST_HOST" 'cd rokan-tests && ROKAN_DERIVED_DATA=$HOME/rokan-tests/dd scripts/tests/update-e2e.sh'
fi
