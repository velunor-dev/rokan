#!/bin/bash
# Builds the Rust library and Swift bindings for RokanKit, plus the universal CLI for Release. Release links a universal
# library; Debug and Perf only this Mac's architecture, the only one their builds link (ONLY_ACTIVE_ARCH: Xcode's
# default for Debug, project.yml for Perf). Debug goes without link-time optimization, which takes about as long as
# compiling the logic layer again. The mode stamp records the architectures and that choice, so a switch rebuilds.
# --arch <aarch64|x86_64> only builds the Release library and CLI of that architecture into target/ and stops.
# ROKAN_PREBUILT=1 has Release take both architectures from target/ instead of building them; Debug and Perf ignore it.
# The library has to be only a staticlib: with "lib" beside it, Cargo leaves out link-time optimization.
# RokanCore is replaced in full. Keep the UniFFI and terminal headers together in the rokan_appFFI module.
# Serialize writers from Cargo through publication. Debug and Perf include mock APIs, Release excludes them.
# SwiftPM maps Perf to release. Expose a marker module only alongside mock bindings so package
# sources can use canImport(RokanMock) regardless of SwiftPM's configuration name.
# The archive path is shared and Cargo can reuse timestamps across feature changes, so check the mode stamp too.
# Read library paths literally from the xcframework plist and check the count in case jq cannot emit a path.
# Refresh copied product headers even on a cache hit because incremental Xcode builds can reuse stale copies.
# Match the app's deployment target. Normalize Xcode's compiler environment for Cargo's environment-sensitive
# build scripts, keeping an explicit SDKROOT because cc may otherwise have no SDK. Xcode can lack mise on PATH.
# shortcut: the lock does not cover consumers, so building two configurations at the same time (parallel xcodebuild or
# swift test processes in different modes) is unsupported; isolate the outputs per mode if that is ever needed.
set -euo pipefail
unset DEVELOPER_DIR TOOLCHAINS CC SWIFT_DEBUG_INFORMATION_FORMAT SWIFT_DEBUG_INFORMATION_VERSION XCODE_DEVELOPER_DIR_PATH
SDKROOT=$(/usr/bin/xcrun --sdk macosx --show-sdk-path)
export SDKROOT
apple=$(cd "$(dirname "$0")/.." && pwd)
cd "$apple/.."
mise=$(command -v mise || echo /opt/homebrew/bin/mise)
cargo() { "$mise" exec -- cargo "$@"; }
target=${CARGO_TARGET_DIR:-$PWD/target}
out=$apple/build
xcf=$out/RokanFFI.xcframework
gen=$apple/RokanKit/Sources/RokanCore
stamp=$out/RokanFFI.mode
term=crates/term/include/rokan_term.h
case "$*" in
  '') only= ;;
  '--arch aarch64' | '--arch x86_64') only=$2 CONFIGURATION=Release ;;
  *) echo "usage: $0 [--arch aarch64|x86_64]" >&2; exit 2 ;;
esac
case ${CONFIGURATION:-Debug} in
  Debug | Perf)
    mode=mock features="--features mock" archs=$(uname -m | sed s/arm64/aarch64/)
    if [ "${CONFIGURATION:-Debug}" = Debug ]; then export CARGO_PROFILE_RELEASE_LTO=${CARGO_PROFILE_RELEASE_LTO:-false}; fi
    ;;
  Release) mode=release features= archs=${only:-aarch64 x86_64} ;;
  *) echo "unknown CONFIGURATION: $CONFIGURATION" >&2; exit 1 ;;
esac
built="$mode $archs lto=${CARGO_PROFILE_RELEASE_LTO:-true}"
mkdir -p "$out"
exec 9>"$out/build-rust.lock"
lockf 9
libs=() clis=()
for arch in $archs; do
  libs+=("$target/$arch-apple-darwin/release/librokan_app_swift.a")
  clis+=("$target/$arch-apple-darwin/release/rokan")
done
if [ "$mode" = release ] && [ -z "$only" ] && [ "${ROKAN_PREBUILT:-}" = 1 ]; then
  for f in "${libs[@]}" "${clis[@]}"; do
    [ -f "$f" ] || { echo "$f is missing, run build-rust.sh --arch for its architecture first" >&2; exit 1; }
  done
else
  for arch in $archs; do
    if [ "$mode" = release ]; then
      version=$(cargo pkgid -p rokan-app-swift)
      ROKAN_VERSION=${version##*@} MACOSX_DEPLOYMENT_TARGET=14.0 cargo build -p rokan-cli --release --target "$arch-apple-darwin"
    fi
    MACOSX_DEPLOYMENT_TARGET=14.0 cargo build -p rokan-app-swift --release --target "$arch-apple-darwin" $features
  done
fi
[ -z "$only" ] || exit 0
if [ "$mode" = release ]; then
  lipo -create "${clis[@]}" -output "$out/rokan"
fi
up_to_date() {
  local plist=$xcf/Info.plist json path n=0 f
  json=$(plutil -extract AvailableLibraries json -o - "$plist" 2>/dev/null) || return 1
  jq -e 'type == "array" and length == 1 and (.[0] | type == "object")
    and all(.[0].LibraryIdentifier, .[0].LibraryPath, .[0].HeadersPath; type == "string")' <<<"$json" >/dev/null || return 1
  while IFS= read -r -d '' path; do
    [ -f "$xcf/$path" ] || return 1
    n=$((n + 1))
  done < <(jq --raw-output0 '.[0] as $l | "\($l.LibraryIdentifier)/\($l.LibraryPath)",
    ("rokan_appFFI.h", "rokan_term.h", "module.modulemap" | "\($l.LibraryIdentifier)/\($l.HeadersPath)/\(.)")' \
    <<<"$json" 2>/dev/null)
  [ $n = 4 ] || return 1
  for f in "$out/rust/librokan_app_swift.a" "$gen/rokan_app.swift"; do
    [ -f "$f" ] || return 1
  done
  [ "$(cat "$stamp" 2>/dev/null)" = "$built" ] || return 1
  for f in "${libs[@]}" "$term" "$apple/scripts/build-rust.sh"; do
    [ ! "$f" -nt "$plist" ] || return 1
  done
}
sync_products() {
  local dir=${BUILT_PRODUCTS_DIR:-}/include f
  [ -n "${BUILT_PRODUCTS_DIR:-}" ] && [ -d "$dir" ] || return 0
  for f in rokan_appFFI.h rokan_term.h module.modulemap; do
    cmp -s "$out/rust/Headers/$f" "$dir/$f" || cp "$out/rust/Headers/$f" "$dir/$f"
  done
}
if up_to_date; then
  echo "RokanFFI.xcframework is up to date ($mode)"
  sync_products
  exit 0
fi
rm -rf "$out/rust" "$xcf" "$gen" "$stamp"
mkdir -p "$out/rust/Headers" "$gen"
lipo -create "${libs[@]}" -output "$out/rust/librokan_app_swift.a"
cargo run -q -p rokan-bindgen -- generate "${libs[0]}" --language swift --out-dir "$out/rust/gen"
mv "$out/rust/gen/rokan_app.swift" "$gen/"
mv "$out/rust/gen/rokan_appFFI.h" "$out/rust/Headers/"
cp "$term" "$out/rust/Headers/"
echo 'module rokan_appFFI { header "rokan_appFFI.h" header "rokan_term.h" export * }' >"$out/rust/Headers/module.modulemap"
if [ "$mode" = mock ]; then
  echo 'module RokanMock {}' >>"$out/rust/Headers/module.modulemap"
fi
xcodebuild -create-xcframework -library "$out/rust/librokan_app_swift.a" -headers "$out/rust/Headers" -output "$xcf"
echo "$built" >"$stamp"
sync_products
