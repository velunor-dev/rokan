#!/bin/bash
# macOS verification gate. UI tests take over the screen and require explicit selection and permission.
# ROKAN_TEST_HOST moves hosted tests, UI tests and smoke launches to the test Mac. Release checks belong to
# package.sh; packaging proves on the Debug app that their searches work, and tests package.sh and its installer with
# throwaway keys. Without ROKAN_TEST_HOST in the environment, ~/.config/rokan/test-host (ROKAN_TEST_HOST,
# ROKAN_TEST_SSH) is loaded; renaming that file switches the gate back to this Mac. ROKAN_TEST_HOST= forces
# a local run. Keep derived data outside Desktop to avoid repeated privacy prompts for ad-hoc builds.
# Swift Testing needs Swift 6.3 to honor the width limit. Unbounded main-actor contention starves timed waits.
# See Fixture.swift for process isolation when switching languages.
# shortcut: the width is Swift Testing's experimental SWT_EXPERIMENTAL_MAXIMUM_PARALLELIZATION_WIDTH, so a plain
# `swift test` still starts everything at once; pass the same variable by hand, and move to the stable option once
# Swift Testing has one.
# ROKAN_CHECK_KEEP_GOING=1 lists failures and skips checks missing a prerequisite. Each stage prints its wall time
# when it ends; run on its own, the gate prints a table of them and a FULL or PARTIAL summary on exit
# (scripts/steps.sh). --only <stage>[,...] runs just those stages, without their prerequisites; the Swift version and
# core count are checked only when package-tests runs. The source policy searches include untracked files.
# cross-check type-checks the Rust library for the other Mac architecture, since Debug and Perf build only this one;
# Release (package.sh) still builds both.
# perf-build comes before build: they share one Rust library, and package-tests and hosted-tests need the Debug one.
# The shared-format guard is a tripwire checked against its own samples first; it drops // comments outside string
# literals and reads one line at a time. Its one exception is the certificate date, which Certs.swift writes as an ISO
# date in UTC on purpose.
set -euo pipefail
cd "$(dirname "$0")/.."
. ../scripts/steps.sh
steps_init "$mac_stages" "" "" inherit
[[ -n ${ROKAN_TEST_HOST+x} || ! -f ${XDG_CONFIG_HOME:-$HOME/.config}/rokan/test-host ]] ||
  { set -a; . "${XDG_CONFIG_HOME:-$HOME/.config}/rokan/test-host"; set +a; }
DD="${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}"
ui=()
ui_flag=
while (( $# )); do
  case $1 in
    --ui=all) ui=(-only-testing:RokanUITests) ui_flag=$1 ;;
    --ui=?*) IFS=, read -ra names <<< "${1#--ui=}"
      ui_flag=$1
      for name in "${names[@]}"; do ui+=("-only-testing:RokanUITests/UITests/$name"); done ;;
    --only) steps_only "${2:-}" "$mac_stages"; shift ;;
    *) echo "usage: $0 [--ui=all|--ui=testA,testB] [--only stage,...]" >&2; exit 2 ;;
  esac
  shift
done
failures=()
failed() {
  local status=$?
  if [[ ${ROKAN_CHECK_KEEP_GOING:-} != 1 ]]; then exit "$status"; fi
  failures+=("$1")
}

package=
package_blocked=
app_blocked=
if selected package-tests; then
swift_version="$(swift --version 2>&1 || true)"
if ! [[ "$swift_version" =~ Swift\ version\ ([0-9]+)\.([0-9]+) ]] || (( BASH_REMATCH[1] * 100 + BASH_REMATCH[2] < 603 )); then
  echo "check.sh: the package tests need Swift 6.3 or later (exit tests, SWT_EXPERIMENTAL_MAXIMUM_PARALLELIZATION_WIDTH); found: ${swift_version%%$'\n'*}" >&2
  if [[ ${ROKAN_CHECK_KEEP_GOING:-} != 1 ]]; then exit 1; fi
  failures+=(swift-version)
  package_blocked=swift-version
fi
cores="$(/usr/sbin/sysctl -n hw.ncpu || true)"
if ! [[ "$cores" =~ ^[1-9][0-9]*$ ]]; then
  echo "check.sh: /usr/sbin/sysctl -n hw.ncpu gave '$cores', not a positive core count" >&2
  if [[ ${ROKAN_CHECK_KEEP_GOING:-} != 1 ]]; then exit 1; fi
  failures+=(cpu-count)
  package_blocked=cpu-count
fi
fi
timed check-labels ../scripts/check-labels.sh || failed check-labels
timed ui-literals scripts/check-ui-literals.sh || failed ui-literals
motion_policy() {
local hits
hits=$(git grep --untracked -nE '(CA([[:alnum:]]*Animation(Group)?|DisplayLink|FrameRateRange)|\.displayLink|\.repeatForever)[[:space:]]*\(|\.preferredFrameRateRange[[:space:]]*=[^=]' -- \
    'Rokan/*.swift' 'RokanKit/Sources/*.swift' ':!Rokan/Probe*.swift') || no_match $?
hits=$(grep -Ev -e '^RokanKit/Sources/RokanKit/MotionPolicy\.swift:.*CAFrameRateRange\(' \
             -e '^RokanKit/Sources/RokanTerminal/FramePump\.swift:.*((view\.displayLink|blinkRate = CAFrameRateRange)\(|preferredFrameRateRange = .*motion\.range$)' \
             -e '^RokanKit/Sources/RokanViews/Components/LayerMotion\.swift:.*(CA(Basic|Keyframe|Spring)Animation\(keyPath: keyPath\)|CAAnimationGroup\(\)|preferredFrameRateRange = policy\.range$)' \
             -e '^RokanKit/Sources/RokanViews/Monitor/Chart\.swift:.*(CAKeyframeAnimation\(|preferredFrameRateRange = rate$)' \
             -e '^RokanKit/Sources/RokanViews/Sidebar/SidebarCells\.swift:.*(CABasicAnimation\(|preferredFrameRateRange = MotionPolicy\()' <<<"$hits") ||
  no_match $?
if [[ -n $hits ]]; then
  printf '%s\n' "$hits"
  echo "check.sh: route new animations through MotionPolicy before adding an entry point" >&2
  return 1
fi
}
timed motion-policy motion_policy || failed motion-policy
sf_symbols() {
if git grep --untracked -nE '(^|[^A-Za-z0-9_])(systemName|systemImage|systemSymbolName)[[:space:]]*:' -- '*.swift'; then
  echo "check.sh: use the shared Phosphor icons" >&2
  false
else
  [[ $? == 1 ]]
fi
}
timed sf-symbols sf_symbols || failed sf-symbols
shared_format='ByteCountFormatter|RelativeDateTimeFormatter|\.relative\(presentation:|time: \.shortened|Date\.FormatStyle\(|localized(Standard|CaseInsensitive)Contains|lowercased\(\)\.contains\(|\.formatted\((\.(dateTime|iso8601)|date:)'
utc_dates='Manage/Certs\.swift:[0-9]+:.*\.formatted\(\.iso8601\.year\(\)\.month\(\)\.day\(\)\)'
code_only() { sed -E 's#^(([^"/]|"([^"\\]|\\.)*"|/[^/])*)//.*#\1#'; }
manage_texts='[!=]= *L\("manage-|L\("manage-[^"]*"\) *[!=]='
code_guard() {
local sample hits
code() { code_only | grep -E "$1" | grep -vE "${allowed:-^$}"; }
for sample in "${@:3}"; do
  if code "$1" <<<"${sample:1}" >/dev/null; then [[ $sample == +* ]]; else [[ $sample == -* ]]; fi ||
    { echo "check.sh: the guard $1 gets this sample wrong: ${sample:1}" >&2; return 1; }
done
hits=$(git grep --untracked -nE "$1" -- 'Rokan/*.swift' 'RokanKit/Sources/*.swift') || no_match $?
hits=$(code "$1" <<<"$hits") || no_match $?
if [[ -n $hits ]]; then
  printf '%s\n' "$hits"
  echo "check.sh: $2" >&2
  return 1
fi
}
shared_format_guard() {
allowed=$utc_dates code_guard "$shared_format" "write sizes and times with the RokanCore formatters and match text with textMatches" \
  '+let formatter = ByteCountFormatter()' '+Text(at, format: Date.FormatStyle(time: .shortened))' \
  '+name.lowercased().contains(query)' '+let s = "a // b"; title.localizedStandardContains(s)' \
  '+at.formatted(.dateTime.hour().minute())' '+at.formatted(date: .omitted, time: .standard)' \
  '+Manage/Sites.swift:1: at.formatted(.iso8601.year().month().day())' \
  '-Manage/Certs.swift:1: at.formatted(.iso8601.year().month().day())' '-n.formatted(.number)' \
  '-let n = 1 // ByteCountFormatter' '-// RelativeDateTimeFormatter' '-textMatches(haystack: name, query: query)' &&
code_guard "$manage_texts" "decide by the kind the shared manage model reports, not by its translated text" \
  '+if L("manage-site-applied") == result.message {' '-Button(L("manage-start")) {' &&
code_guard '(^|[^A-Za-z0-9_])ProgressView *[({]' "show work in progress with Spinner" \
  '+ProgressView().controlSize(.small)' '+ProgressView(L("ui-manage-checking"))' '-Spinner() // ProgressView()' &&
code_guard 'Text\(.*"ui-(search-empty|monitor-off)"' "show an empty search with NoMatches or EmptyPage and disabled monitoring with MonitorOff" \
  '+Text(L("ui-search-empty")).padding(3)' '+Text(L(rows.isEmpty ? "ui-known-hosts-empty" : "ui-search-empty"))' \
  '+Text(L("ui-monitor-off"))' '-EmptyPage("ui-search-empty", identifier: "empty")' '-ListRow(text: L("ui-monitor-off"))' &&
code_guard 'catch let AppError\.Failed' "show error.message, which covers every kind of error" \
  '+} catch let AppError.Failed(message) {' '-} catch let AppError.AlternativeConfirm(message) {'
}
focus_ring='focusRing\((true|false)|focusRingType = \.(default|exterior)|drawFocusRingMask|strokeBorder\([^,]*\.statusInfo|nsColor\(\.statusInfo\)\.setStroke'
focus_ring_files='^RokanKit/Sources/RokanViews/(Components/(Texture|ComponentsGallery)|Controls/(TextInput|Splitter)|Lock/LockView|Overview/HostCells|Sidebar/SidebarTable|Terminal/SearchBar)\.swift:'
hosting='NSHosting(View|Controller)(<[A-Za-z]+>)?(\(| *\{)'
hosting_files='^(Rokan/Probe(Shots)?|RokanKit/Sources/RokanViews/(Components/(DropdownWindow|Toast|Tooltip)|Files/FileTable|Forwards/ForwardCells|Overview/HostTable|Sidebar/Sidebar(Cells|Table)|Tray/TrayHostingView))\.swift:|focusRings\(\)'
focus_ring_guard() {
allowed=$focus_ring_files code_guard "$focus_ring" "draw focus rings with focusRing, or in AppKit after asking showsFocusRing, and mark a default button by its kind" \
  '+.focusRing(true, theme: theme, radius: radius)' '-.focusRing(focused, theme: theme, radius: radius)' \
  '+override func drawFocusRingMask() {' '+shape.strokeBorder(theme.color(.statusInfo), lineWidth: line)' \
  '+theme.nsColor(.statusInfo).setStroke()' '-theme.nsColor(.statusInfo).setFill()' \
  '-RokanKit/Sources/RokanViews/Controls/Splitter.swift:1: override func drawFocusRingMask() {' &&
allowed=$hosting_files code_guard "$hosting" "give a hosting view focusRings, or the system draws its focus ring after a click" \
  '+let host = NSHostingView(rootView: content)' '-let host = NSHostingView(rootView: content.focusRings())' \
  '+NSWindow(contentViewController: NSHostingController(rootView: $0))' '+final class Host: NSHostingView<AnyView> {'
}
timed shared-format shared_format_guard || failed shared-format
timed focus-ring focus_ring_guard || failed focus-ring
clipboard_write='\.(clearContents|prepareForNewContents|declareTypes|writeObjects)\('
clipboard_write_code() { code_only | grep -E "$clipboard_write"; }
clipboard_writes() {
local sample hits
for sample in '+board.clearContents(); board.setData(data, forType: .png)' '-item.setString(id, forType: .row) // board.clearContents()'; do
  if clipboard_write_code <<<"${sample:1}" >/dev/null; then [[ $sample == +* ]]; else [[ $sample == -* ]]; fi ||
    { echo "check.sh: the clipboard guard gets this sample wrong: ${sample:1}" >&2; return 1; }
done
hits=$(git grep --untracked -nE "$clipboard_write" -- \
    'Rokan/*.swift' 'RokanKit/Sources/*.swift' ':!RokanKit/Sources/RokanKit/Services.swift') || no_match $?
hits=$(clipboard_write_code <<<"$hits") || no_match $?
if [[ -n $hits ]]; then
  printf '%s\n' "$hits"
  echo "check.sh: copy through SystemPasteboard, which confirms the copy" >&2
  return 1
fi
}
timed clipboard-writes clipboard_writes || failed clipboard-writes
timed generate scripts/gen.sh || { failed generate; app_blocked=generate; package_blocked=generate; }
if [[ -n $app_blocked ]]; then
  failures+=("build skipped because $app_blocked failed")
else
  timed perf-build xcodebuild -project Rokan.xcodeproj -scheme Rokan -configuration Perf -destination "platform=macOS,arch=$(uname -m)" -derivedDataPath "$DD" -quiet build ||
    failed perf-build
  timed build xcodebuild -project Rokan.xcodeproj -scheme Rokan -configuration Debug -destination "platform=macOS,arch=$(uname -m)" -derivedDataPath "$DD" build ||
    { failed build; app_blocked=build; }
fi
cross_arch=x86_64
if [[ $(uname -m) == x86_64 ]]; then cross_arch=aarch64; fi
timed cross-check cargo check --manifest-path ../Cargo.toml -p rokan-app-swift --release --features mock --target "$cross_arch-apple-darwin" ||
  failed cross-check
timed build-agent ../scripts/build-agent.sh || failed build-agent
packaging() {
  ../scripts/check-release.sh --debug "$DD/Build/Products/Debug/Rokan.app" && scripts/tests/package.sh
}
if [[ -n $app_blocked ]]; then
  failures+=("packaging skipped because $app_blocked failed")
else
  timed packaging packaging || failed packaging
fi

package_tests() {
  (cd RokanKit && SWT_EXPERIMENTAL_MAXIMUM_PARALLELIZATION_WIDTH="$cores" swift test -Xswiftc -warnings-as-errors)
}

if [[ -n $package_blocked ]]; then
  failures+=("package-tests skipped because $package_blocked failed")
elif [[ -n ${ROKAN_TEST_HOST:-} && -z $app_blocked ]]; then
  timed package-tests package_tests &
  package=$!
else
  timed package-tests package_tests || failed package-tests
fi
if [[ -n $app_blocked ]]; then
  failures+=("hosted-tests and smoke skipped because $app_blocked failed")
elif [[ -n ${ROKAN_TEST_HOST:-} ]]; then
  remote=0
  timed hosted-tests scripts/remote-tests.sh --no-smoke ${ui_flag:+"$ui_flag"} || { remote=$?; failures+=(hosted-tests); }
  if (( remote == 0 )) || [[ ${ROKAN_CHECK_KEEP_GOING:-} == 1 ]]; then
    timed smoke scripts/remote-tests.sh --smoke-only || { remote=$?; failures+=(smoke); }
  fi
  if [[ -n ${package:-} ]]; then wait "$package" || failed package-tests; fi
  if [[ ${ROKAN_CHECK_KEEP_GOING:-} != 1 ]] && (( remote )); then exit "$remote"; fi
else
  timed hosted-tests xcodebuild test -project Rokan.xcodeproj -scheme Rokan -configuration Debug -destination "platform=macOS,arch=$(uname -m)" \
    -derivedDataPath "$DD" -parallel-testing-enabled NO -only-testing:RokanTests ${ui[@]+"${ui[@]}"} || failed hosted-tests
  timed smoke scripts/smoke.sh || failed smoke
fi
if (( ${#failures[@]} )); then
  printf 'macOS check failures:\n' >&2
  printf '  %s\n' "${failures[@]}" >&2
  exit 1
fi
