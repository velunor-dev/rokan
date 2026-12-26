#!/usr/bin/env bash
# Self-test for the gate scripts: step selection, --since, the closing summary and failure handling in scripts/check.sh,
# scripts/steps.sh, apple/scripts/check.sh, apple/scripts/remote-tests.sh and desktop/scripts/check.sh.
# The crate table of CONTRIBUTING.md is checked against crates/ here too.
# Nothing real is built, tested or contacted: cargo (except cargo tree), cc, swift, xcodebuild, rsync and the test Mac's
# ssh are stubs that log their arguments, and git, grep and sort pass through to the real tools unless a case asks
# them to fail. uname names Darwin unless a case names another system, so the cases hold on Linux too. Every case runs
# in a throwaway clone under a directory whose name holds regex characters (not [, which Cargo's workspace globs
# reject), committed without the user's hooks or signing; its base commit carries this tree's gate scripts and a Swift
# file with a space in its name, so --since HEAD sees only what a case changes. No case runs --since for real: that
# would start this self-test again inside itself.
# grep -q stops at the first match, so it reads $out from a here-string: a writer in a pipe would die of SIGPIPE when
# the output is long or the machine busy, and pipefail would report a match as a failure.
# Bash 3.2 is what macOS ships; it goes first on PATH as bash, so every script under test runs on it.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd -P)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/rokan-gate-test.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
stubs=$tmp/stubs
log=$tmp/log
clone="$tmp/w*x (1)/rokan"
mkdir -p "$stubs" "${clone%/*}"
ln -s /bin/bash "$stubs/bash"
stub() {
  printf '#!/bin/bash\n%s\n' "$2" >"$stubs/$1"
  chmod +x "$stubs/$1"
}
stub cargo "if [[ \$1 == tree ]]; then PATH='$PATH' exec cargo \"\$@\"; fi; echo \"cargo \$*\" >>'$log'
if [[ \$1 == run ]]; then id=\${!#}; id=\${id##*/}; cp \"\${!#}/server.js\" \"\$id-\$(sed -n 's/^version = \"\(.*\)\"/\1/p' \"\${!#}/plugin.toml\").tar.gz\"; fi
if [[ \$1 == \${STUB_CARGO_FAIL:-none} ]]; then exit 1; fi"
stub cc "echo \"cc \$*\" >>'$log'; exit \${STUB_CC:-0}"
stub swift "echo \"Swift version \${STUB_SWIFT:-6.3} (stub)\""
stub xcodebuild "echo \"xcodebuild \$*\" >>'$log'; mkdir -p \"\$ROKAN_DERIVED_DATA/Build/Products\"; touch \"\$ROKAN_DERIVED_DATA/Build/Products/Rokan.xctestrun\""
stub rsync "echo \"rsync \$*\" >>'$log'"
stub ssh "echo \"ssh \$*\" >>'$log'"
stub git "if [[ \$1 == \${STUB_GIT_FAIL:-none} ]]; then exit 128; fi; exec '$(command -v git)' \"\$@\""
stub grep "if [[ -n \${STUB_GREP_FAIL:-} ]]; then exit 2; fi; exec '$(command -v grep)' \"\$@\""
stub sort "if [[ -n \${STUB_SORT_FAIL:-} ]]; then exit 2; fi; exec '$(command -v sort)' \"\$@\""
stub uname "if [[ \$# == 0 ]]; then echo \"\${STUB_UNAME:-Darwin}\"; else exec '$(command -v uname)' \"\$@\"; fi"
isolated=(-c core.hooksPath=/dev/null -c commit.gpgsign=false -c user.name=gate-test -c user.email=gate-test@localhost)

git "${isolated[@]}" clone -q --shared "$root" "$clone"
for dir in scripts apple/scripts desktop/scripts; do cp -R "$root/$dir/." "$clone/$dir/"; done
printf 'let gateTest = 1\n' >"$clone/apple/Rokan/Gate Test.swift"
git -C "$clone" add -A
git -C "$clone" "${isolated[@]}" commit -q --allow-empty -m base

failures=0
out=
# run <expected status> <command...>: runs in the clone with the stubs first on PATH, keep-going and the screenshot,
# repeat and update options off, and the test Mac only when the case sets STUB_TEST_HOST.
run() {
  local want=$1 status=0
  shift
  : >"$log"
  out=$(cd "$clone" && PATH="$stubs:$PATH" ROKAN_TEST_HOST=${STUB_TEST_HOST-} ROKAN_TEST_SSH="$stubs/ssh" ROKAN_SHOTS= \
    ROKAN_SHOT_PAGES= ROKAN_SHOT_LANG= ROKAN_TEST_REPEAT= ROKAN_UPDATE_E2E= ROKAN_CHECK_KEEP_GOING= \
    ROKAN_CHECK_SKIP_BENCH= ROKAN_CHECK_SKIP_UI= ROKAN_DERIVED_DATA="$tmp/dd" \
    "$@" 2>&1) || status=$?
  out+=$'\n'$(cat "$log")
  if [[ $status != "$want" ]]; then fail "exit $status, expected $want"; fi
}
fail() {
  failures=$((failures + 1))
  printf 'FAIL %s: %s\n%s\n\n' "$case" "$1" "$out" >&2
}
want() { grep -qE -- "$1" <<<"$out" || fail "no line matches: $1"; }
reject() { ! grep -qE -- "$1" <<<"$out" || fail "a line matches: $1"; }
fresh() {
  case=$1
  git -C "$clone" "${isolated[@]}" reset -q --hard
  git -C "$clone" clean -fdq
}
touch_file() { printf '\n' >>"$clone/$1"; }
since() { run 0 scripts/check.sh --since HEAD --dry-run; }
selected() { want "^Selected \(.*\):.* $1( |$)"; }
unselected() { reject "^Selected \(.*\):.* $1( |$)"; }

fresh "a missing --since change set is an error, not nothing to check"
touch_file crates/app/src/lib.rs
STUB_GIT_FAIL=diff run 2 scripts/check.sh --since HEAD --dry-run
reject 'Nothing to check'
fresh "a failing git ls-files is an error"
STUB_GIT_FAIL=ls-files run 2 scripts/check.sh --since HEAD --dry-run
fresh "a failing sort is an error"
touch_file crates/app/src/lib.rs
STUB_SORT_FAIL=1 run 2 scripts/check.sh --since HEAD --dry-run
reject 'Nothing to check'
reject '^Selected'
fresh "a failing docs search is an error"
printf 'note\n' >"$clone/docs/gate-test-note.md"
STUB_GIT_FAIL=grep run 2 scripts/check.sh --since HEAD --dry-run

fresh "nothing changed still runs script-tests"
since
want '^Selected \(--since HEAD\): script-tests $'
fresh "a gate script change runs script-tests"
touch_file apple/scripts/remote-tests.sh
since
selected script-tests

fresh "an app change reaches the Mac app and desktop from a path with regex characters"
touch_file crates/app/src/lib.rs
since
selected workspace-tests
selected build
selected perf-build
selected desktop
fresh "an unknown top-level file runs everything"
printf 'x\n' >"$clone/UNKNOWN"
since
want '^  UNKNOWN \(unmapped, runs everything\)$'
want '^Selected \(--since HEAD\): script-tests vendor engine-isolation code-rules list-separator acknowledgments fmt .* cargo-audit desktop windows-clippy check-labels .* smoke $'
selected perf-build
fresh "a directory under crates/ without a manifest stops the gate (Cargo reads crates/* as members)"
mkdir -p "$clone/crates/unknown"
printf 'x\n' >"$clone/crates/unknown/new.txt"
run 2 scripts/check.sh --since HEAD --dry-run
want 'cargo tree failed'
fresh "a file directly under crates/ runs everything"
printf 'x\n' >"$clone/crates/NOTES.txt"
since
want '^  crates/NOTES\.txt \(unmapped, runs everything\)$'
selected smoke
selected desktop
fresh "a Swift change runs perf-build with build"
touch_file apple/Rokan/LockTriggers.swift
since
selected build
selected perf-build
selected cross-check
selected script-tests
unselected workspace-tests
fresh "an added Swift file with a space in its name runs perf-build"
printf 'let a = 1\n' >"$clone/apple/Rokan/New File.swift"
since
want '^  apple/Rokan/New File\.swift \(apple\)$'
selected perf-build
fresh "a deleted Swift file with a space in its name runs perf-build"
git -C "$clone" rm -q "apple/Rokan/Gate Test.swift"
since
want '^  apple/Rokan/Gate Test\.swift \(apple\)$'
selected perf-build
fresh "a renamed Swift file with a space in its name lists both names"
git -C "$clone" mv "apple/Rokan/Gate Test.swift" "apple/Rokan/Gate Test 2.swift"
since
want '^  apple/Rokan/Gate Test\.swift \(apple\)$'
want '^  apple/Rokan/Gate Test 2\.swift \(apple\)$'
selected perf-build
fresh "a renamed app icon runs the desktop steps"
git -C "$clone" mv apple/Rokan/Assets.xcassets/AppIcon.appiconset/icon_128x128.png \
  apple/Rokan/Assets.xcassets/AppIcon.appiconset/icon-128.png
since
selected desktop
selected windows-clippy
reject '^Skipping.* desktop windows-clippy'
fresh "a new font with a space in its name runs the desktop steps"
printf 'x' >"$clone/apple/RokanKit/Sources/RokanTerminal/Fonts/New Font.ttf"
since
want '^  apple/RokanKit/Sources/RokanTerminal/Fonts/New Font\.ttf \(apple, desktop input\)$'
selected desktop
fresh "the agent's certificate fixture runs the desktop steps"
touch_file crates/agent/tests/fixtures/certs/chain.pem
since
selected desktop
selected workspace-tests
fresh "the app-swift manifest runs the desktop steps (crates/app/build.rs reads it)"
touch_file crates/app-swift/Cargo.toml
since
selected desktop
selected build

fresh "a vendored plugin file runs the Rust steps, the plugin checks and both apps, which embed the packages"
touch_file vendor/plugins/core/src/lib.rs
since
want '^  vendor/plugins/core/src/lib\.rs \(vendor, Mac app, desktop, notices\)$'
selected vendor
selected engine-isolation
selected plugin-contract
selected workspace-tests
selected build-agent
selected acknowledgments
selected build
selected desktop
fresh "the root lock file runs everything, the notices included"
touch_file Cargo.lock
since
want '^  Cargo\.lock \(unmapped, runs everything, notices\)$'
selected acknowledgments
fresh "the desktop lock file runs the notices with the desktop steps"
touch_file desktop/Cargo.lock
since
want '^  desktop/Cargo\.lock \(desktop, notices\)$'
selected acknowledgments
selected desktop
unselected workspace-tests
fresh "the notices generator and its texts run the notices"
touch_file apple/scripts/acknowledgments.py
printf 'x\n' >"$clone/apple/scripts/licenses/New.txt"
since
want '^  apple/scripts/acknowledgments\.py \(apple, notices\)$'
want '^  apple/scripts/licenses/New\.txt \(apple, notices\)$'
selected acknowledgments
selected build
fresh "the vendor script runs the vendor check"
touch_file scripts/vendor-plugins.sh
since
want '^Selected \(--since HEAD\): script-tests vendor $'
fresh "the musl C compiler runs build-agent"
touch_file scripts/zig-cc
since
want '^Selected \(--since HEAD\): script-tests build-agent $'
fresh "the offline notices check first fetches what both lock files name"
STUB_CARGO_FAIL=fetch run 1 scripts/check.sh --only acknowledgments
want '^cargo fetch --locked$'
reject '^cargo metadata'
fresh "the Linux plugin tests and the Windows agent tests, run by hand, run only script-tests"
touch_file scripts/plugin-linux-tests.sh
touch_file scripts/win-agent-tests.sh
since
want '^Selected \(--since HEAD\): script-tests $'

case="the scan for files desktop/ reads elsewhere"
status=0
out=$(git -C "$root" grep -ohE '"(\.\./)+(apple|crates)/[^"]*"' -- desktop) || status=$?
if (( status )); then fail "git grep exited $status"; fi
status=0
out=$(sed 's|^"\(\.\./\)*||; s|"$||' <<<"$out" | sort -u) || status=$?
if (( status )); then fail "sed or sort exited $status"; fi
want '^apple/Rokan/Assets\.xcassets/AppIcon\.appiconset/icon_128x128\.png$'
want '^apple/RokanKit/Sources/RokanTerminal/Fonts/JetBrainsMono-Regular\.ttf$'
want '^apple/RokanKit/Sources/RokanViews/Resources/Distributions/$'
while IFS= read -r path; do
  fresh "desktop reads $path"
  if [[ -d $clone/$path ]]; then printf 'x\n' >"$clone/${path%/}/gate test new"; else touch_file "$path"; fi
  since
  selected desktop
done <<<"$out"

fresh "a desktop change runs check-labels but no other macOS stage"
touch_file desktop/src/welcome.rs
since
selected check-labels
selected code-rules
selected desktop
unselected build
reject '^Skipping.* check-labels'
want '^Skipping ui-literals motion-policy sf-symbols shared-format clipboard-writes generate perf-build build cross-check package-tests hosted-tests smoke: '
fresh "a setup change runs the desktop steps"
touch_file desktop/setup/src/main.rs
since
selected desktop
selected windows-clippy
fresh "an unreferenced doc runs only script-tests"
printf 'note\n' >"$clone/docs/gate-test-note.md"
since
want '^Selected \(--since HEAD\): script-tests $'
fresh "a doc a test includes runs everything"
touch_file docs/shell-integration.md
since
selected workspace-tests
selected smoke

fresh "two --only are an error"
run 2 scripts/check.sh --only workspace-tests --only fmt
fresh "--since with --only is an error before anything is read"
run 2 scripts/check.sh --since HEAD --only fmt
reject 'Changes since'
fresh "space-joined names are an error"
run 2 scripts/check.sh --only 'fmt workspace-clippy'
reject '^== '
fresh "an unknown name is an error"
run 2 scripts/check.sh --only nope
fresh "--only without names is an error"
run 2 scripts/check.sh --only
fresh "a trailing comma is an error"
run 2 scripts/check.sh --only 'fmt,' --dry-run
fresh "an empty name is an error"
run 2 scripts/check.sh --only 'fmt,,ffi-layout' --dry-run
fresh "a second line of names is an error"
run 2 scripts/check.sh --only $'fmt\nnope' --dry-run
fresh "a macOS stage off macOS is an error"
STUB_UNAME=Linux run 2 scripts/check.sh --only hosted-tests --dry-run
fresh "off macOS the default is partial and leaves out the macOS stages"
STUB_UNAME=Linux run 0 scripts/check.sh --dry-run
want '^Selected \(default selection off macOS\): script-tests vendor engine-isolation code-rules list-separator acknowledgments fmt workspace-clippy windows-agent-clippy workspace-tests plugin-contract app-clippy swift-clippy app-tests app-check ffi-layout build-agent cargo-deny cargo-audit desktop windows-clippy $'
fresh "off macOS a run lists the macOS stages as skipped"
STUB_UNAME=Linux run 0 scripts/check.sh --only fmt
want '^PARTIAL \(--only fmt\): ran fmt; skipped script-tests vendor engine-isolation code-rules list-separator acknowledgments workspace-clippy .* desktop windows-clippy check-labels ui-literals motion-policy sf-symbols shared-format clipboard-writes generate perf-build build cross-check package-tests hosted-tests smoke$'
fresh "the default runs every step, desktop included"
run 0 scripts/check.sh --dry-run
want '^Selected \(default selection\): script-tests vendor engine-isolation code-rules list-separator acknowledgments fmt workspace-clippy windows-agent-clippy workspace-tests plugin-contract app-clippy swift-clippy app-tests app-check ffi-layout build-agent cargo-deny cargo-audit desktop windows-clippy check-labels ui-literals motion-policy sf-symbols shared-format clipboard-writes generate perf-build build cross-check build-agent package-tests hosted-tests smoke $'
fresh "UI options without hosted-tests are an error"
run 2 scripts/check.sh --only fmt --ui=all
fresh "UI options with only smoke are an error, also in a dry run"
run 2 scripts/check.sh --only smoke --ui=all --dry-run
fresh "UI options go with hosted-tests"
run 0 scripts/check.sh --only hosted-tests --ui=all --dry-run
fresh "an unknown option is an error, also in a dry run"
run 2 scripts/check.sh --only smoke --typo --dry-run
fresh "the entry point ignores selection and timing left in the environment"
ROKAN_CHECK_TIMES=/dev/null ROKAN_CHECK_ONLY=fmt ROKAN_CHECK_PARENT=$$ run 0 scripts/check.sh --dry-run
want '^Selected \(default selection\): script-tests vendor engine-isolation code-rules list-separator acknowledgments fmt workspace-clippy windows-agent-clippy workspace-tests .* desktop windows-clippy .* smoke $'
fresh "a standalone macOS gate ignores selection and timing left in the environment"
ROKAN_CHECK_TIMES=/dev/null ROKAN_CHECK_ONLY= ROKAN_CHECK_PARENT=1 run 0 apple/scripts/check.sh --only sf-symbols
want '^== sf-symbols: '
want '^PARTIAL \(--only sf-symbols\): ran sf-symbols;'

fresh "a partial run says what ran and what was skipped"
run 0 scripts/check.sh --only ffi-layout
want '^PARTIAL \(--only ffi-layout\): ran ffi-layout; skipped script-tests vendor engine-isolation code-rules list-separator acknowledgments fmt '
fresh "a failed partial run still ends with the summary"
STUB_CC=1 run 1 scripts/check.sh --only ffi-layout
want '^PARTIAL \(--only ffi-layout\): ran ffi-layout; failed: ffi-layout;'
fresh "the default selection ends FULL when every step ran"
run 0 bash -c '. scripts/steps.sh; steps_init "fmt ffi-layout" "" ""; timed fmt true; timed ffi-layout true'
want '^FULL: all 2 steps ran$'
fresh "a selected step that never ran fails a passing gate"
run 1 bash -c '. scripts/steps.sh; steps_init "fmt ffi-layout" "" ""; timed fmt true'
want '^PARTIAL \(default selection\): ran fmt; selected but not run: ffi-layout;'
fresh "workspace-tests includes rokan-app's default features again"
run 0 scripts/check.sh --only workspace-tests
want '^cargo test --workspace$'
fresh "the benchmark tests can stay out"
run 0 env ROKAN_CHECK_SKIP_BENCH=1 ROKAN_CHECK_KEEP_GOING=1 scripts/check.sh --only workspace-tests,app-tests
want '^cargo test --workspace --no-fail-fast --exclude rokan-bench -- --skip bench::tests::$'
want '^cargo test -p rokan-app --features mock --no-fail-fast -- --skip bench::tests::$'
fresh "the desktop tests can stay out, not their clippy"
run 0 env ROKAN_CHECK_SKIP_UI=1 scripts/check.sh --only desktop
want '^cargo clippy --manifest-path desktop/Cargo.toml --workspace --all-targets '
reject '^cargo test'
fresh "the Windows clippy covers the whole desktop workspace"
run 0 scripts/check.sh --only windows-clippy
want '^cargo clippy --manifest-path desktop/Cargo.toml --workspace --target x86_64-pc-windows-gnu '
fresh "the agent and what it is made of on Windows have a clippy of their own"
run 0 scripts/check.sh --only windows-agent-clippy
want '^cargo clippy -p rokan-agent -p rokan-host -p rokan-winsec --lib --bins --test windows --target x86_64-pc-windows-gnu -- -D warnings$'
fresh "the contract cases run through the vendored core with its engine"
run 0 scripts/check.sh --only plugin-contract
want '^cargo test -p rokan-plugin-core --features engine$'
fresh "vendor passes on the committed tree and names a changed vendored file"
run 0 scripts/check.sh --only vendor
touch_file vendor/plugins/core/src/lib.rs
run 1 scripts/check.sh --only vendor
want '^vendor/plugins/core/src/lib\.rs does not match vendor/plugins/LOCK'
fresh "vendor names a changed package and an unlisted file beside the packages"
package=$(cd "$clone" && echo vendor/plugins/packages/redis-*.tar.gz)
touch_file "$package"
run 1 scripts/check.sh --only vendor
want "^$package does not match vendor/plugins/LOCK"
git -C "$clone" checkout -q -- vendor
printf 'x\n' >"$clone/vendor/plugins/packages/extra-1.0.0.tar.gz"
run 1 scripts/check.sh --only vendor
want '^vendor/plugins/packages/extra-1\.0\.0\.tar\.gz does not match vendor/plugins/LOCK'
fresh "vendoring packs every plugin of the commit and refuses other bytes under a vendored version"
plugins=$tmp/plugins
mkdir -p "$plugins/core" "$plugins/tests/api" "$plugins/plugins/demo" "$plugins/plugins/other"
touch "$plugins/core/lib.rs" "$plugins/tests/api/case.js" "$plugins/LICENSE" "$plugins/rustfmt.toml"
for id in demo other; do
  printf 'version = "1.0.0"\n' >"$plugins/plugins/$id/plugin.toml"
  printf '%s one\n' "$id" >"$plugins/plugins/$id/server.js"
done
commit_plugins() { git -C "$plugins" add -A && git -C "$plugins" "${isolated[@]}" commit -qm "$1"; }
git init -q "$plugins"
commit_plugins one
vendor_plugins() { ROKAN_PLUGINS_REPO=$plugins run "$1" scripts/vendor-plugins.sh HEAD; }
vendor_plugins 0
want '^cargo run .*--locked .*-p rokan-plugin '
run 0 cat vendor/plugins/LOCK vendor/plugins/packages/demo-1.0.0.tar.gz vendor/plugins/packages/other-1.0.0.tar.gz
want '^[0-9a-f]{64}  packages/demo-1\.0\.0\.tar\.gz$'
want '^other one$'
run 0 scripts/check.sh --only vendor
vendor_plugins 0
printf 'demo two\n' >"$plugins/plugins/demo/server.js"
commit_plugins two
vendor_plugins 1
want '^demo-1\.0\.0\.tar\.gz is already vendored with other contents; raise the version of the plugin'
run 0 cat vendor/plugins/packages/demo-1.0.0.tar.gz
want '^demo one$'
printf 'version = "1.0.1"\n' >"$plugins/plugins/demo/plugin.toml"
commit_plugins three
vendor_plugins 0
run 0 ls -A vendor vendor/plugins/packages
want '^demo-1\.0\.1\.tar\.gz$'
reject '^(demo-1\.0\.0\.tar\.gz|\.plugins\..*)$'
fresh "vendor refuses a symlink among the vendored files and a symlinked LOCK"
ln -s ../LICENSE "$clone/vendor/plugins/core/gate-test-link"
run 1 scripts/check.sh --only vendor
want '^vendor/plugins/core/gate-test-link is neither a regular file nor a directory$'
rm "$clone/vendor/plugins/core/gate-test-link"
mv "$clone/vendor/plugins/LOCK" "$clone/vendor/plugins/LOCK.real"
ln -s LOCK.real "$clone/vendor/plugins/LOCK"
run 1 scripts/check.sh --only vendor
want '^vendor/plugins/LOCK is missing, not a regular file'
fresh "engine-isolation passes on this tree and fails on an engine module named under crates/"
run 0 scripts/check.sh --only engine-isolation
printf 'use rokan_plugin_core::engine;\n' >"$clone/crates/agent/src/gate_test.rs"
run 1 scripts/check.sh --only engine-isolation
want 'script engine .*crates/agent/src/gate_test\.rs'
fresh "engine-isolation fails on child_main outside the agent's main.rs"
printf 'fn f() { rokan_plugin_core::child_main(); }\n' >"$clone/crates/core/src/gate_test.rs"
run 1 scripts/check.sh --only engine-isolation
want 'script engine .*crates/core/src/gate_test\.rs'
fresh "a failing search fails engine-isolation"
STUB_GREP_FAIL=1 run 2 scripts/check.sh --only engine-isolation
fresh "code-rules passes on this tree and fails on another way to quote a word"
run 0 scripts/check.sh --only code-rules
cat >"$clone/crates/core/src/gate_test.rs" <<'RUST'
fn f() { text.replace('\'', r"'\''"); }
fn f() { text.replace("'", "'\\''"); }
fn f() { text.replace('\'', "''").replace('\\', "\\\\"); }
RUST
run 1 scripts/check.sh --only code-rules
want '^crates/core/src/gate_test\.rs:1:'
want '^crates/core/src/gate_test\.rs:2:'
reject 'gate_test\.rs:3:'
fresh "code-rules fails on a database error converted by hand"
printf 'fn f() { a().map_err(StoreError::from)?; }\n' >"$clone/crates/core/src/gate_test.rs"
run 1 scripts/check.sh --only code-rules
want '^crates/core/src/gate_test\.rs:1:'
fresh "code-rules fails on a doc comment in crates/ on anything that does not start with pub"
cat >"$clone/crates/core/src/gate_test.rs" <<'RUST'
/// Public, behind attributes and a comment.
#[cfg(any(
    unix,
    doc = "] fn",
))]
#[derive(Debug)]
// A comment.
pub struct A {
    /// A public field.
    pub a: u8,
    /// A private field
    /// of two lines.
    b: u8,
}
/// Private, behind attributes.
#[cfg(any(
    unix,
    windows,
))]
fn f() {}
/// In the crate.
pub(crate) fn g() {}
//// Not a doc comment.
fn h() {}
RUST
run 1 scripts/check.sh --only code-rules
want '^crates/core/src/gate_test\.rs:11$'
want '^crates/core/src/gate_test\.rs:15$'
want '^crates/core/src/gate_test\.rs:21$'
reject 'gate_test\.rs:(1|9|12|23)$'
fresh "code-rules fails on any doc comment in both apps, and leaves upstream code and the generated bindings alone"
printf '/// A public item.\npub fn f() {}\n' >"$clone/desktop/src/gate_test.rs"
printf '/// A public item.\npublic let a = 1\n' >"$clone/apple/RokanKit/Sources/RokanViews/GateTest.swift"
printf '/// Private.\nfn f() {}\n' >"$clone/crates/term/src/gate_test.rs"
mkdir -p "$clone/apple/RokanKit/Sources/RokanCore"
printf '/// Generated.\nlet a = 1\n' >"$clone/apple/RokanKit/Sources/RokanCore/GateTest.swift"
run 1 scripts/check.sh --only code-rules
want '^desktop/src/gate_test\.rs:1$'
want '^apple/RokanKit/Sources/RokanViews/GateTest\.swift:1$'
reject '(crates/term|RokanCore)/'
fresh "a failing search fails code-rules"
STUB_GREP_FAIL=1 run 2 scripts/check.sh --only code-rules
STUB_GIT_FAIL=ls-files run 128 scripts/check.sh --only code-rules
fresh "list-separator passes on this tree and fails on a fixed comma in a sentence, over several lines too"
run 0 scripts/check.sh --only list-separator
printf 'fn f() {\n    Arg::Str(names.join(", "));\n    Arg::Str(\n        name(")").join(", "),\n    );\n}\n' >"$clone/crates/app/src/gate_test.rs"
run 1 scripts/check.sh --only list-separator
want '^crates/app/src/gate_test\.rs:2$'
want '^crates/app/src/gate_test\.rs:3$'
fresh "list-separator reads both apps, and leaves what is spoken or in a cell alone"
printf 'fn f() { tf("a", &[("b", Arg::Str(names.join(", ")))]); }\n' >"$clone/desktop/src/gate_test.rs"
printf 'let a = [L("b"), c].joined(separator: ", ")\nlet d = L("e", ["f": names.joined(separator: ", ")])\n' >"$clone/apple/RokanKit/Sources/RokanViews/GateTest.swift"
run 1 scripts/check.sh --only list-separator
want '^desktop/src/gate_test\.rs:1$'
want '^apple/RokanKit/Sources/RokanViews/GateTest\.swift:2$'
reject 'GateTest\.swift:1$'
fresh "list-separator leaves cells and tests alone"
printf 'fn f() { let ports = ports.join(", "); }\n#[cfg(test)]\nmod tests {\n    fn f() { Arg::Str(names.join(", ")); }\n}\n' >"$clone/crates/app/src/gate_test.rs"
run 0 scripts/check.sh --only list-separator

fresh "CONTRIBUTING.md lists every crate and no other"
out=$(diff <(cd "$root" && for file in crates/*/Cargo.toml; do echo "${file%/*}"; done | sort) \
  <(sed -n 's/^| `\(crates\/[^`]*\)\/` |.*/\1/p' "$root/CONTRIBUTING.md" | sort)) || fail "crates/ and the table differ"

fresh "remote smoke runs alone"
STUB_TEST_HOST=tester@test-mac run 0 apple/scripts/check.sh --only smoke
want '^ssh .*scripts/smoke\.sh'
reject 'test-without-building'
fresh "remote hosted tests run without the smoke launches"
STUB_TEST_HOST=tester@test-mac run 0 apple/scripts/check.sh --only hosted-tests
want '^ssh .*test-without-building'
reject '^ssh .*smoke\.sh'
fresh "a single stage does not need the package-test Swift"
STUB_SWIFT=6.2 run 0 apple/scripts/check.sh --only sf-symbols
fresh "a failing search fails the motion policy"
STUB_GIT_FAIL=grep run 2 apple/scripts/check.sh --only motion-policy
fresh "the motion policy reads untracked files"
printf 'let a = CABasicAnimation()\n' >"$clone/apple/Rokan/New.swift"
run 1 apple/scripts/check.sh --only motion-policy
want '^Rokan/New\.swift:1:'
fresh "the symbol policy reads untracked files"
printf 'let a = NSImage(systemSymbolName: "x", accessibilityDescription: nil)\n' >"$clone/apple/Rokan/New.swift"
run 1 apple/scripts/check.sh --only sf-symbols
want '^Rokan/New\.swift:1:'
fresh "cross-check type-checks the other Mac architecture"
run 0 apple/scripts/check.sh --only cross-check
if [[ $(uname -m) == x86_64 ]]; then other=aarch64; else other=x86_64; fi
want "^cargo check --manifest-path \.\./Cargo\.toml -p rokan-app-swift --release --features mock --target $other-apple-darwin$"
fresh "two --only in the macOS gate are an error"
run 2 apple/scripts/check.sh --only smoke --only build

fresh "a failing grep fails the desktop check"
STUB_GREP_FAIL=1 run 2 desktop/scripts/check.sh
fresh "the desktop check covers the whole workspace"
run 0 desktop/scripts/check.sh
want '^cargo clippy --manifest-path desktop/Cargo.toml --workspace '
want '^cargo test --manifest-path desktop/Cargo.toml --workspace '

if (( failures )); then
  echo "gate self-test: $failures failed" >&2
  exit 1
fi
echo "gate self-test: ok"
