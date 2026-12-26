#!/bin/bash
# Usage: apple/scripts/shots.sh --list | <output directory>. Run once per page against a built Debug app.
# ROKAN_SHOT_PAGES selects a space-separated subset from ShotPage, e.g. "agent-states sudo-prompt agent-uninstall".
# ROKAN_SHOT_LANG (zh-Hans, en, ja, ko, or ru) switches the app language before each capture.
# ROKAN_SHOT_SCALE=2 doubles the 1440x900 pixels, for images shown on high-density displays.
# Set ROKAN_DERIVED_DATA to the xcodebuild derived data directory when using a worktree build.
set -euo pipefail
if [[ $# != 1 || -z $1 ]]; then
  echo "Usage: $0 --list | <output directory>" >&2
  exit 2
fi
script_dir=$(cd -- "$(dirname "$0")" && pwd -P)
catalog=$({
  sed -n '/^enum ShotPage:/,/^}/p' "$script_dir/../Rokan/ProbeShots.swift"
  echo 'for page in ShotPage.allCases { print(page.rawValue, page.scenario) }'
} | swift -)
pages=()
while read -r page scenario; do
  pages+=("$page")
done <<< "$catalog"
if [[ $1 == --list ]]; then
  printf '%s\n' "${pages[@]}"
  exit 0
fi
DD="${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}"
app="$DD/Build/Products/Debug/Rokan.app/Contents/MacOS/Rokan"
mkdir -p -- "$1"
dir=$(cd -- "$1" && pwd -P)
if [[ ${ROKAN_SHOT_PAGES+x} ]]; then
  read -ra selected <<< "$ROKAN_SHOT_PAGES"
  if [[ -z ${selected[0]:-} || $ROKAN_SHOT_PAGES == *$'\n'* ]]; then
    echo "ROKAN_SHOT_PAGES needs space-separated page names" >&2
    exit 2
  fi
  for page in "${selected[@]}"; do
    if [[ " ${pages[*]} " != *" $page "* ]]; then
      echo "Unknown shot page: $page" >&2
      exit 2
    fi
  done
  pages=("${selected[@]}")
fi
scale=${ROKAN_SHOT_SCALE:-1}
for page in "${pages[@]}"; do
  scenario=$(awk -v page="$page" '$1 == page { print $2 }' <<< "$catalog")
  path="$dir/$page.png"
  status=0
  out=$(perl -e 'alarm shift; exec @ARGV' 120 "$app" -RokanMock "$scenario" -RokanShot "$page" "$path" -RokanShotScale "$scale" ${ROKAN_SHOT_LANG:+-AppleLanguages "($ROKAN_SHOT_LANG)"}) || status=$?
  echo "$out"
  if [[ $status != 0 ]] || ! grep -Fxq -- "SHOT $page $path" <<<"$out"; then
    echo "FAIL: $page capture (exit $status)" >&2
    exit 1
  fi
  info=$(sips -g format -g pixelWidth -g pixelHeight "$path")
  for field in 'format: png' "pixelWidth: $((1440 * scale))" "pixelHeight: $((900 * scale))"; do
    if ! grep -Fxq "  $field" <<<"$info"; then
      echo "FAIL: $path lacks $field" >&2
      exit 1
    fi
  done
done
