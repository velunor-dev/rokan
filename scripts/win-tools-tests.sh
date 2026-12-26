#!/usr/bin/env bash
# Run the tests of rokan-tools that need the Windows computer that ROKAN_WIN_SSH names, a target ssh and scp accept:
#   ROKAN_WIN_SSH=<target> scripts/win-tools-tests.sh [files] [desktop]
# Without a part both run.
#
# files needs no administrator. It moves files over a named pipe on that computer: the files:: tests of
# crates/tools/tests/service.rs, then the_command_line_moves_files, which drives the real rokan.exe. The SSH server is
# in the test process, and each test has a pipe name and temporary folders of its own. The two programs go to
# rokan-tools-test in the account's home folder. A folder of that name that is already there stops the script, so what
# it deletes at the end is always its own. Commands have no quotes, so they mean the same whether the computer's SSH
# shell is cmd or PowerShell.
#
# desktop runs here and connects like Rokan does (crates/tools/tests/transport/real.rs), in under two minutes. The same
# account has to be signed in there with the screen unlocked, nobody at the mouse for a minute, Notepad closed and no
# window of an administrator in front, such as the Task Manager. It needs the agent of this version, which an
# administrator can have installed for the run and removed again with ROKAN_REAL_WIN_INSTALL=1. The setting «Allow AI to
# use the desktop» is put back at the end.
set -euo pipefail
cd "$(dirname "$0")/.."
computer=${ROKAN_WIN_SSH:?names the Windows computer to test on}
parts=("$@")
if (( $# == 0 )); then parts=(files desktop); fi
files='' desktop=''
for part in "${parts[@]}"; do
    case $part in
        files) files=1 ;;
        desktop) desktop=1 ;;
        *) echo "unknown part: $part (files, desktop)" >&2; exit 2 ;;
    esac
done

if [[ -n $desktop ]]; then
    (
        source scripts/win-host.sh
        cargo test -p rokan-tools --test service a_real_windows_desktop -- --ignored --nocapture
    )
fi
[[ -n $files ]] || exit 0

target=x86_64-pc-windows-gnu
built=$(cargo test -p rokan-tools --test service --target "$target" --no-run --message-format=json-render-diagnostics)
tests=$(jq -r 'select(.executable and .profile.test and .target.name == "service") | .executable' <<<"$built")
cargo build -p rokan-cli --target "$target"
cli=${CARGO_TARGET_DIR:-target}/$target/debug/rokan.exe
for file in "$tests" "$cli"; do
    [[ -f $file ]] || { echo "cargo named no built program for one of the tests" >&2; exit 1; }
done

remote() { ssh -o BatchMode=yes "$computer" "cmd /c $*" </dev/null; }
clean() {
    local status=$?
    remote taskkill /f /t /im rokan-tools-test.exe >/dev/null 2>&1 || true
    if ! remote rmdir /s /q %USERPROFILE%\\rokan-tools-test; then
        echo "the folder rokan-tools-test is still on the Windows computer" >&2
        status=1
    fi
    exit "$status"
}
remote mkdir %USERPROFILE%\\rokan-tools-test
trap clean EXIT
trap 'exit 130' INT TERM
scp -q -C -o BatchMode=yes "$tests" "$computer:rokan-tools-test/rokan-tools-test.exe"
scp -q -C -o BatchMode=yes "$cli" "$computer:rokan-tools-test/rokan.exe"

run() {
    local output
    output=$(remote "$* --test-threads=1" 2>&1) || { echo "$output"; return 1; }
    echo "$output"
    grep -Eq '^test result: ok\. [1-9][0-9]* passed' <<<"$output"
}
failed=0
run 'rokan-tools-test\rokan-tools-test.exe files::' || failed=1
run 'rokan-tools-test\rokan-tools-test.exe the_command_line_moves_files --ignored' || failed=1
exit "$failed"
