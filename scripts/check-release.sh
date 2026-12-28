#!/usr/bin/env bash
# Check Mac release isolation, bundled agents, signatures and update metadata, or the files of a Linux release.
# Usage: check-release.sh <Release .app>, or check-release.sh <Rokan-x.y.z-linux-arch.tar.gz>.
# check-release.sh --debug <Debug .app> proves on a Debug app that the searches for the test markers work, and that it has
# no agents and no feed. A renamed marker would pass the Release check unseen, so the packaging step of
# apple/scripts/check.sh runs it.
# On Linux: the architecture and the glibc symbol versions of the binaries, no symbol table, the update feed and key
# compiled in, and the agents. The deb and the rpm hold the same files.
# Run before switching to Debug so the Rust archive and header still match Release.
#
# Invert the feature tree because Cargo collapses repeated nodes. Check the UniFFI header
# because nm can silently miss LLVM bitcode. Keep markers in sync with their sources and use
# Swift strings longer than 15 UTF-8 bytes to avoid immediate literals. --debug reads the
# Mach-O files in MacOS and Frameworks. PlugIns and resources can carry their own
# copy. A grep error cannot establish absence.
#
# A stable designated requirement preserves keychain access across signed updates.
# Keep the Debug feed empty and require a signed HTTPS feed in Release.
# The website lists open-source components. Release must omit Acknowledgments.txt.
# Xcode can leave a stale copy in the bundle.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
real=settings.json.tmp
mock=/nonexistent/rokan-mock-home
isolated=-RokanIsolated
sample="Sample summary for mock runs"
shot=rokan-shot-capture-diagnostic
update=RokanUpdateTestRecord
absent=("$mock" "$isolated" "$shot" "$sample")
status=0
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

fail() {
  echo "FAIL: $*" >&2
  status=1
}

found() {
  local rc=0
  grep -qF -- "$1" || rc=$?
  if [ "$rc" -gt 1 ]; then
    echo "FAIL: grep error ($rc)" >&2
    exit 2
  fi
  return "$rc"
}

check() {
  local file=$1 archs arch strs
  shift
  archs=$(lipo -archs "$file")
  for arch in arm64 x86_64; do
    case " $archs " in
      *" $arch "*) ;;
      *) fail "$file lacks architecture $arch" ;;
    esac
  done
  for arch in $archs; do
    if [ "$archs" = "$arch" ]; then
      cp "$file" "$tmp/thin"
    else
      lipo -thin "$arch" "$file" -output "$tmp/thin"
    fi
    strs=$(strings -a "$tmp/thin")
    if ! found "$real" <<<"$strs"; then
      fail "$file ($arch) lacks the real backend string $real, check is not working"
    fi
    for needle in "$@"; do
      if found "$needle" <<<"$strs"; then
        fail "$file ($arch) contains \"$needle\""
      fi
    done
  done
}

# agents <directory>: file on Linux names the architecture of a Mach-O before "executable"
agents() {
  local pair name arch agent kind
  for pair in linux-x86_64:x86-64 linux-aarch64:aarch64 darwin-x86_64:x86_64 darwin-aarch64:arm64 windows-x86_64.exe:x86-64; do
    name=rokan-agent-${pair%%:*}
    arch=${pair#*:}
    agent=$1/$name
    if [ ! -f "$agent" ]; then
      fail "$1 lacks the agent $name"
      continue
    fi
    kind=$(file -b "$agent")
    case "$name:$kind" in
      rokan-agent-linux-*:ELF*"$arch"*"statically linked"* | rokan-agent-linux-*:ELF*"$arch"*"static-pie linked"*) ;;
      rokan-agent-darwin-*:Mach-O*"executable $arch"* | rokan-agent-darwin-*:Mach-O*"$arch executable"*)
        [[ $OSTYPE != darwin* ]] || codesign -v "$agent" || fail "$agent has an invalid signature"
        ;;
      rokan-agent-windows-*:"PE32+"*"$arch"*) ;;
      *) fail "unexpected binary for $name: $kind" ;;
    esac
  done
}

linux() {
  local name app arch file kind glibc key strs
  name=$(basename "$1" .tar.gz)
  arch=${name##*-linux-}
  tar -xzf "$1" -C "$tmp"
  app=$tmp/rokan-$(cut -d - -f 2 <<<"$name")
  for file in rokan-desktop rokan; do
    kind=$(file -b "$app/$file")
    case "$kind" in
      ELF*"${arch/x86_64/x86-64}"*"dynamically linked"*", stripped") ;;
      *) fail "unexpected binary for $file: $kind" ;;
    esac
    glibc=$(strings -a "$app/$file" | grep -oE '^GLIBC_[0-9.]+$' | cut -d _ -f 2 | sort -uV | tail -n 1)
    if [ "$(printf '%s\n' 2.35 "$glibc" | sort -V | tail -n 1)" != 2.35 ]; then
      fail "$file needs glibc $glibc"
    fi
  done
  key=$(sed -nE 's/^ +ROKAN_ED_PUBLIC_KEY: ([A-Za-z0-9+/]+=)$/\1/p' "$root/apple/project.yml")
  strs=$(strings -a "$app/rokan-desktop")
  for file in https://rokan.dev/releases/linux/appcast.xml "${key:?}"; do
    if ! found "$file" <<<"$strs"; then
      fail "rokan-desktop lacks $file"
    fi
  done
  agents "$app/agents"
}

plist() {
  /usr/libexec/PlistBuddy -c "Print :$2" "$1/Contents/Info.plist" 2>/dev/null || true
}

debug() {
  local debug=$1 strs binary kind needle
  strs=$(
    find "$debug/Contents" \( -name Resources -o -name PlugIns \) -prune -o -type f \
      \( -path "$debug/Contents/MacOS/*" -o -path "$debug/Contents/Frameworks/*" \) -print0 |
    while IFS= read -r -d '' binary; do
      kind=$(file -b "$binary") || exit 1
      if [[ $kind == *Mach-O* ]]; then strings -a "$binary" || exit 1; fi
    done
  )
  for needle in "${absent[@]}" "$update"; do
    if ! found "$needle" <<<"$strs"; then
      fail "$debug lacks \"$needle\", the probe for it is not working"
    fi
  done
  if compgen -G "$debug/Contents/Resources/agent/rokan-agent-*"; then
    fail "$debug carries agents"
  fi
  if [ -n "$(plist "$debug" SUFeedURL)" ]; then
    fail "$debug has SUFeedURL $(plist "$debug" SUFeedURL)"
  fi
}

case "$#:${1-}" in
  1:*.tar.gz)
    linux "$1"
    if [ "$status" = 0 ]; then echo "OK: $1"; fi
    exit "$status"
    ;;
  2:--debug)
    debug "$2"
    if [ "$status" = 0 ]; then echo "OK: every test marker is found in $2, which has no agents and no feed"; fi
    exit "$status"
    ;;
  1:[!-]*) release=$1 ;;
  *)
    echo "usage: $0 <Release .app> | --debug <Debug .app> | <Rokan-x.y.z-linux-arch.tar.gz>" >&2
    exit 2
    ;;
esac

tree=$(cargo tree --manifest-path "$root/Cargo.toml" -p rokan-app-swift -e normal,build,features -i rokan-app)
if found 'rokan-app feature "mock"' <<<"$tree"; then
  fail 'rokan-app-swift dependency tree enables rokan-app feature "mock"'
fi
check "$root/apple/build/rust/librokan_app_swift.a" "${absent[@]}"
check "$release/Contents/MacOS/Rokan" "${absent[@]}" "$update"
modules=$(cat "$root"/apple/build/RokanFFI.xcframework/*/Headers/module.modulemap)
if found RokanMock <<<"$modules"; then
  fail "the Release XCFramework exposes RokanMock"
fi
header=$(cat "$root/apple/build/rust/Headers/rokan_appFFI.h")
if ! found uniffi_rokan_app_fn_constructor_app_new <<<"$header"; then
  fail "the binding header lacks uniffi_rokan_app_fn_constructor_app_new, check is not working"
fi
for symbol in constructor_app_isolated method_app_mock_put method_app_mock_local method_app_mock_transfers \
  method_app_mock_transfer_step method_app_mock_agent; do
  if found "uniffi_rokan_app_fn_$symbol" <<<"$header"; then
    fail "the Release binding header declares uniffi_rokan_app_fn_$symbol"
  fi
done
agents "$release/Contents/Resources/agent"
if ! codesign --verify --deep --strict "$release"; then
  fail "$release does not pass codesign --verify --deep --strict"
fi
if [ -n "${ROKAN_SIGN_IDENTITY:-}" ]; then
  keychain=${ROKAN_SIGN_KEYCHAIN:-$HOME/Library/Keychains/rokan-release.keychain-db}
  sha=$(security find-certificate -c "$ROKAN_SIGN_IDENTITY" -Z "$keychain" | awk '/^SHA-1 hash:/ { print tolower($3) }' || true)
  requirement=$(codesign -d -r- "$release" 2>/dev/null)
  if [ "$requirement" != "designated => identifier \"dev.rokan.Rokan\" and certificate leaf = H\"$sha\"" ]; then
    fail "$release is not signed by $ROKAN_SIGN_IDENTITY from $keychain: $requirement"
  fi
fi
for key in SUFeedURL SUPublicEDKey; do
  if [ -z "$(plist "$release" "$key")" ]; then
    fail "$release has no $key"
  fi
done
case "$(plist "$release" SUFeedURL)" in
  https://*) ;;
  *) fail "$release has a SUFeedURL that is not HTTPS: $(plist "$release" SUFeedURL)" ;;
esac
if [ "$(plist "$release" SURequireSignedFeed)" != true ]; then
  fail "$release does not require a signed appcast (SURequireSignedFeed)"
fi
sparkle="$release/Contents/Frameworks/Sparkle.framework"
if [ ! -d "$sparkle" ]; then
  fail "$release lacks Sparkle.framework"
fi
if [ -e "$release/Contents/Resources/Acknowledgments.txt" ]; then
  fail "$release carries Acknowledgments.txt; delete the app and build it again"
fi
version=$(plist "$release" CFBundleShortVersionString)
for language in zh-Hans en; do
  source="$root/target/release-notes/$version.$language.md"
  copy="$release/Contents/Resources/release-notes/$version.$language.md"
  if [ -f "$source" ] && ! cmp -s "$source" "$copy"; then
    fail "$release does not carry $source as $copy"
  elif [ ! -f "$source" ] && [ -e "$copy" ]; then
    fail "$release carries $copy without $source"
  fi
done
if [ "$status" = 0 ]; then
  echo "OK: no mock backend, no isolated backend, no sample panels and no update test entry in $release; all five agents, Sparkle and the release notes in place"
fi
exit "$status"
