#!/usr/bin/env bash
# Repository verification gate. Run cargo-deny and cargo-audit directly to bypass Cargo aliases.
# Append Cargo's bin directory to preserve the caller's tool precedence. Disable errexit around
# tool invocation since Bash 3.2 can mask status 126 as 1. Forward arguments to the macOS gate.
# ROKAN_CHECK_KEEP_GOING=1 collects failures and runs every independent check. Each step prints its wall time
# when it ends, and the gate prints a table of them and a FULL or PARTIAL summary on exit (scripts/steps.sh).
# ROKAN_CHECK_SKIP_BENCH=1 leaves the benchmark tests out, all of rokan-bench and every bench::tests, since those that
# measure fail on a slow or busy machine.
# Pick steps with one --only or one --since; --dry-run prints the selection and runs nothing. The default runs every
# step, the desktop steps (desktop/scripts/check.sh and the Windows cross clippy) included. Off macOS the macOS stages
# cannot run: the default leaves them out and ends PARTIAL, and naming one is an error.
# --only <step>[,<step>...] runs just those steps, macOS stages included; it adds no prerequisites, so name
# generate too when package-tests or hosted-tests need fresh bindings, and build before hosted-tests (xcodebuild test
# alone can compile the tests against a stale copy of the RokanCore module). --ui=... goes to the macOS gate and needs
# hosted-tests; any other option is an error.
# --since <commit> picks steps from the paths changed between that commit and the working tree, untracked files
# included, one path per line, by the kind since_kind gives each path: docs runs nothing unless a file under crates/,
# desktop/ or apple/ names it (a core test includes docs/shell-integration.md); desktop runs the desktop steps,
# check-labels and list-separator; apple runs the macOS stages and list-separator; crate (a directory with a Cargo.toml
# under crates/) and vendor (the vendored rokan-plugin-core, contract cases and plugin packages under vendor/plugins/)
# run the Rust steps, plus the macOS stages or the desktop steps when cargo tree (all features, all targets, --locked)
# lists the crate under rokan-app-swift or the desktop workspace at run time. scripts/vendor-plugins.sh runs vendor,
# scripts/zig-cc (the musl C compiler) runs build-agent, and scripts/plugin-linux-tests.sh and
# scripts/win-agent-tests.sh (run by hand, not steps) run nothing more.
# Paths under desktop_inputs are read by desktop code outside the Cargo graph (include_bytes!, a build script) and
# also run the desktop steps. Any other path, Git's quoted names included, runs everything. script-tests always runs,
# and perf-build runs whenever build does. A git, sort or cargo failure stops the gate instead of reading as no
# change.
# The plugin steps: vendor checks vendor/plugins/ against its LOCK, plugin-contract runs the contract cases through
# the vendored core's own runner, and engine-isolation keeps the script engine behind rokan-agent __js.
# list-separator keeps names inside a sentence off a fixed ", ": i18n::list, or the message of that name in the views,
# joins them as the language does. Its Perl goes without an empty pair of braces, which GNU find would fill in.
# code-rules keeps one way of doing a thing that was once done in several: rokan_collect::quote quotes a word for a remote
# shell, except in crates/tools/src/run.rs, which escapes secret values between quotes of its own so that every copy of
# them is wiped, and ? alone turns a database error into a VaultError. It also keeps /// comments to the items of
# crates/ declared with plain pub, not pub(crate), whatever attributes stand in between; what is worth knowing of
# anything else, and everything in desktop/ and apple/, goes into the header of its file. crates/term and crates/vte come
# from upstream and are left out, and so is what Git ignores, such as the generated RokanCore. Nothing here makes help
# or tool texts out of /// comments; uniffi copies those of its types into RokanCore, where they are only comments again.
# acknowledgments writes the Mac and Windows third-party notices offline, after fetching what the two lock files name
# (the generator needs every platform's crates, more than the other steps download), and discards them, so a dependency without a
# licence the generator can find fails here and not when a release is packaged; acknowledgment_inputs (the lock
# files, the vendored crates and the generator with its texts) select it under --since, as does any Rust change.
# shortcut: desktop_inputs is kept by hand from the ../ paths in desktop/ and crates/app/build.rs; script-tests checks
# that every apple/ or crates/ path desktop/ names is covered, extend that check if another tree starts reading files
# outside its own.
set -euo pipefail
default_cargo_home=~/.cargo
export PATH="${PATH}:${CARGO_HOME:-$default_cargo_home}/bin"
cd "$(dirname "$0")/.."
. scripts/steps.sh

crate_dir() {
    local dir=${1#crates/}
    echo "${dir%%/*}"
}

since_kind() {
    case $1 in
        docs/*) echo docs ;;
        desktop/*) echo desktop ;;
        apple/*) echo apple ;;
        vendor/plugins/*) echo vendor ;;
        scripts/vendor-plugins.sh) echo vendor-script ;;
        scripts/zig-cc) echo musl-cc ;;
        scripts/plugin-linux-tests.sh | scripts/win-agent-tests.sh | scripts/win-app-tests.sh | scripts/win-host.sh | scripts/win-tools-tests.sh) echo run-by-hand ;;
        crates/*/*) if [[ -f crates/$(crate_dir "$1")/Cargo.toml ]]; then echo crate; else echo unmapped; fi ;;
        */*) echo unmapped ;;
        *.md) echo docs ;;
        *) echo unmapped ;;
    esac
}
desktop_inputs="apple/Rokan/Assets.xcassets/AppIcon.appiconset/ apple/RokanKit/Sources/RokanTerminal/Fonts/
    apple/RokanKit/Sources/RokanViews/Resources/Distributions/ crates/agent/tests/fixtures/certs/ crates/app-swift/Cargo.toml"

# The crate directories under crates/ in a cargo tree, and vendor when it lists the vendored rokan-plugin-core.
crates_of() {
    local tree line root vendored name names=
    root="$(pwd -P)/crates/"
    vendored="($(pwd -P)/vendor/plugins/core)"
    tree=$(cargo tree "$@" --locked --all-features --target all --prefix none --format '{p}') || return
    while IFS= read -r line; do
        if [[ $line == *"$vendored"* ]]; then
            name=vendor
        elif [[ $line == *"($root"* ]]; then
            line=${line#*"($root"}
            name=${line%%[/)]*}
        else
            continue
        fi
        has "$names" "$name" || names+=" $name"
    done <<<"$tree"
    echo "$names"
}

acknowledgment_inputs="Cargo.lock desktop/Cargo.lock vendor/plugins/ apple/scripts/acknowledgments.py apple/scripts/licenses/"

# under <prefixes> <path>
under() {
    local prefix
    for prefix in $1; do [[ $2 == "$prefix"* ]] && return 0; done
    return 1
}

skip() {
    local reason=$1 name names=
    shift
    for name in "$@"; do has "$ROKAN_CHECK_ONLY" "$name" || names+=" $name"; done
    if [[ -n $names ]]; then echo "Skipping$names: $reason"; fi
}

since() {
    local base=$1 changed untracked paths path kind dir mac desktop want=script-tests name selection=
    if ! git rev-parse -q --verify "${base}^{commit}" >/dev/null; then
        echo "--since needs a commit, got '$base'" >&2
        exit 2
    fi
    changed=$(git diff --name-only --no-renames "$base" --) || { echo "--since: git diff failed" >&2; exit 2; }
    untracked=$(git ls-files --others --exclude-standard) || { echo "--since: git ls-files failed" >&2; exit 2; }
    paths=$(sort -u <<<"$changed"$'\n'"$untracked") || { echo "--since: sort failed" >&2; exit 2; }
    if ! { mac=$(crates_of -p rokan-app-swift -e normal,build) && has "$mac" app-swift &&
        desktop=$(crates_of --manifest-path desktop/Cargo.toml --workspace -e normal,build,dev) && has "$desktop" app; }; then
        echo "--since: cargo tree failed or listed none of the workspace crates; fix the manifests or run without --since" >&2
        exit 2
    fi
    echo "Changes since $base:"
    while IFS= read -r path; do
        [[ -n $path ]] || continue
        kind=$(since_kind "$path")
        if [[ $kind == docs ]]; then
            if git grep --untracked -qF "${path##*/}" -- crates desktop apple; then kind=unmapped; else no_match $?; fi
        fi
        case $kind in
            desktop) want+=" $desktop_steps check-labels code-rules list-separator" ;;
            apple) want+=" ${mac_stages/ build-agent/} list-separator" ;;
            crate | vendor)
                if [[ $kind == crate ]]; then dir=$(crate_dir "$path"); else dir=vendor; fi
                want+=" $rust_steps"
                if has "$mac" "$dir"; then want+=" $mac_stages" kind+=", Mac app"; fi
                if has "$desktop" "$dir"; then want+=" $desktop_steps" kind+=", desktop"; fi
                ;;
            vendor-script) want+=" vendor" ;;
            musl-cc) want+=" build-agent" ;;
            unmapped) want+=" $rust_steps $mac_stages $desktop_steps" kind+=", runs everything" ;;
        esac
        if under "$desktop_inputs" "$path"; then want+=" $desktop_steps" kind+=", desktop input"; fi
        if under "$acknowledgment_inputs" "$path"; then want+=" acknowledgments" kind+=", notices"; fi
        echo "  $path ($kind)"
    done <<<"$paths"
    for name in $rust_steps $desktop_steps $mac_stages; do
        if has "$want" "$name" && ! has "$selection" "$name"; then selection+="${selection:+ }$name"; fi
    done
    steps_select "--since $base" "$selection"
    skip "no crate, workspace or gate file changed" $rust_steps
    skip "nothing desktop builds from changed" $desktop_steps
    skip "nothing the Mac app builds from changed" ${mac_stages/ build-agent/}
}

if [[ $(uname) == Darwin ]]; then
    steps_init "$rust_steps $desktop_steps" "" "$mac_stages"
else
    steps_init "$rust_steps $desktop_steps" "" ""
    steps_unavailable=$mac_stages
fi
forward=()
dry_run=
pick=()
while (( $# )); do
    case $1 in
        --only | --since)
            if (( $# < 2 )); then echo "$1 needs a value" >&2; exit 2; fi
            if (( ${#pick[@]} )); then echo "pick steps with a single --only or --since, got ${pick[*]} and $1 $2" >&2; exit 2; fi
            pick=("$1" "$2")
            shift
            ;;
        --dry-run) dry_run=1 ;;
        --ui=?*) forward+=("$1") ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done
case ${pick[0]-} in
    --only) steps_only "${pick[1]}" ;;
    --since) since "${pick[1]}" ;;
    *) if [[ $(uname) != Darwin ]]; then steps_source="default selection off macOS"; fi ;;
esac
if (( ${#forward[@]} )) && ! selected hosted-tests; then
    echo "${forward[*]}: the UI tests run with hosted-tests, which is not selected" >&2
    exit 2
fi
if [[ -n $dry_run ]]; then
    echo "Selected (${steps_source:-default selection}): $(steps_expected | tr '\n' ' ')"
    trap - EXIT
    rm -f "$ROKAN_CHECK_TIMES"
    exit 0
fi

run_tool() {
    local status
    set +e
    "$@"
    status=$?
    set -e
    if [ "${status}" -eq 126 ] || [ "${status}" -eq 127 ]; then
        echo "$1 is not installed. Install with: cargo install cargo-deny cargo-audit --locked" >&2
        return 1
    fi
    return "${status}"
}

acknowledgments() {
    cargo fetch --locked && cargo fetch --locked --manifest-path desktop/Cargo.toml &&
        CARGO_NET_OFFLINE=true apple/scripts/acknowledgments.py >/dev/null &&
        CARGO_NET_OFFLINE=true python3 apple/scripts/acknowledgments.py windows >/dev/null
}

engine_isolation() {
    local engine calls
    engine=$(grep -rlE 'rquickjs|rokan_plugin_core::(child|engine)([^_[:alnum:]]|$)' crates) || no_match $?
    calls=$(grep -rl child_main crates) || no_match $?
    calls=$(grep -vxF crates/agent/src/main.rs <<<"$calls") || no_match $?
    if [[ -n $engine$calls ]]; then
        echo "only crates/agent/src/main.rs may reach the script engine (child_main):" $engine $calls >&2
        return 1
    fi
}

code_rules() {
    local found
    found=$(grep -rnE "replace\\((.\\\\..|\"'\"), r?\"'\\\\{1,2}''\"\\)" crates desktop/src --include='*.rs') || no_match $?
    found=$(grep -vE '^crates/(collect/src/script|tools/src/run)\.rs:' <<<"$found") || no_match $?
    if [[ -n $found ]]; then
        printf 'quote a shell word with rokan_collect::quote:\n%s\n' "$found" >&2
        return 1
    fi
    found=$(grep -rnF 'map_err(StoreError::from)' crates --include='*.rs') || no_match $?
    if [[ -n $found ]]; then
        printf '? alone turns a database error into a VaultError:\n%s\n' "$found" >&2
        return 1
    fi
    found=$(git ls-files -z --cached --others --exclude-standard -- 'crates/*.rs' ':!crates/term' ':!crates/vte' 'desktop/*.rs' 'apple/*.swift' |
        xargs -0 perl -0777 -ne '
        my $public = $ARGV =~ m{^crates/} ? qr/(?!pub )/ : qr//;
        while (m{^[ \t]*///(?!/).*\n(?:\s*+(?://.*\n|#(?<attribute>\[(?:[^][\"]|"(?:[^"\\]|\\.)*"|(?&attribute))*\])))*+\s*+$public}mg) {
            print "$ARGV:", 1 + (substr($_, 0, $-[0]) =~ tr/\n//), "\n";
        }') || return
    if [[ -n $found ]]; then
        printf 'a doc comment goes on an item declared with plain pub, not pub(crate), in crates/ only; put the fact into the file header:\n%s\n' "$found" >&2
        return 1
    fi
}

list_separator() {
    local found
    found=$(find crates/app/src desktop/src apple/RokanKit/Sources \( -name '*.rs' -o -name '*.swift' \) ! -name '*tests.rs' ! -path '*/tests/*' -exec perl -0777 -ne '
        s{^#\[cfg\(test\)\]\s*(?:pub\(\w+\)\s+)?mod tests\s*\{.*}()ms;
        while (/(?:Arg::Str|\bL)(\((?:[^()"]|"(?:\\.|[^"\\])*"|(?1))*\))/g) {
            my ($at, $value) = ($-[0], $1);
            print "$ARGV:", 1 + (substr($_, 0, $at) =~ tr/\n//), "\n" if $value =~ /join(?:ed)?\((?:separator: )?", "\)/;
        }' {} +) || return
    if [[ -n $found ]]; then
        printf 'join names in a sentence with i18n::list or list-separator, not ", ":\n%s\n' "$found" >&2
        return 1
    fi
}

failures=()
test_flags=()
if [[ ${ROKAN_CHECK_KEEP_GOING:-} == 1 ]]; then test_flags=(--no-fail-fast); fi
skip_bench=()
bench_flags=()
if [[ ${ROKAN_CHECK_SKIP_BENCH:-} == 1 ]]; then skip_bench=(-- --skip bench::tests::) bench_flags=(--exclude rokan-bench "${skip_bench[@]}"); fi

step() {
    local name=$1
    shift
    if [[ ${ROKAN_CHECK_KEEP_GOING:-} == 1 ]]; then
        timed "$name" "$@" || failures+=("$name")
    else
        timed "$name" "$@"
    fi
}

step script-tests scripts/tests/gate.sh
step vendor scripts/vendor-plugins.sh --check
step engine-isolation engine_isolation
step code-rules code_rules
step list-separator list_separator
step acknowledgments acknowledgments
step fmt cargo fmt --check
step workspace-clippy cargo clippy --workspace --all-targets -- -D warnings
step windows-agent-clippy cargo clippy -p rokan-agent -p rokan-host -p rokan-winsec --lib --bins --test windows --target x86_64-pc-windows-gnu -- -D warnings
step workspace-tests cargo test --workspace ${test_flags[@]+"${test_flags[@]}"} ${bench_flags[@]+"${bench_flags[@]}"}
step plugin-contract cargo test -p rokan-plugin-core --features engine ${test_flags[@]+"${test_flags[@]}"}
step app-clippy cargo clippy -p rokan-app --all-targets --features mock,uniffi -- -D warnings
step swift-clippy cargo clippy -p rokan-app-swift --all-targets --features mock,cli -- -D warnings
step app-tests cargo test -p rokan-app --features mock ${test_flags[@]+"${test_flags[@]}"} ${skip_bench[@]+"${skip_bench[@]}"}
step app-check cargo check -p rokan-app --no-default-features
step ffi-layout cc -fsyntax-only -Wall -Werror -I crates/term/include crates/term/tests/ffi_layout.c
step build-agent scripts/build-agent.sh
step cargo-deny run_tool cargo-deny deny --all-features check
step cargo-audit run_tool cargo-audit audit
step desktop desktop/scripts/check.sh
step windows-clippy cargo clippy --manifest-path desktop/Cargo.toml --workspace --target x86_64-pc-windows-gnu --all-targets -- -D warnings
if [ "$(uname)" = Darwin ]; then step macOS apple/scripts/check.sh ${forward[@]+"${forward[@]}"}; fi
if (( ${#failures[@]} )); then
    printf 'Failed checks:\n' >&2
    printf '  %s\n' "${failures[@]}" >&2
    exit 1
fi
