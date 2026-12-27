#!/usr/bin/env bash
# Run the agent's Windows tests on the Windows computer that ROKAN_WIN_SSH names, a target ssh and scp accept, as an
# administrator:
#   ROKAN_WIN_SSH=<target> scripts/win-agent-tests.sh [unit] [service] [desktop] [measure]
# unit is the library tests of the agent, of rokan-host and of rokan-probe, service crates/agent/tests/windows.rs. Those
# run by default. desktop and measure are the ignored tests of that file whose names start so. They need the same account
# signed in with the screen unlocked, and measure prints a table after about twelve minutes.
# The test programs and the agent (built as it ships) go to a folder of their own in the account's home folder. The
# tests use the name rokan-agent-test for the service, the folders and the pipes, so only one run at a time can use a
# computer. Once that folder is made, whatever happens, the tests still running are ended, that agent is uninstalled
# and the folder is deleted. Anything left behind is a failure, and so is a part that ran no test or a measurement
# without a table. The target is never printed. Commands have no quotes, so they mean the same whether the computer's
# SSH shell is cmd or PowerShell.
set -euo pipefail
cd "$(dirname "$0")/.."
computer=${ROKAN_WIN_SSH:?names the Windows computer to test on}
parts=("$@")
if (( $# == 0 )); then parts=(unit service); fi
for part in "${parts[@]}"; do
    case $part in
        unit | service | desktop | measure) ;;
        *) echo "unknown part: $part (unit, service, desktop, measure)" >&2; exit 2 ;;
    esac
done
source scripts/build-agent.sh --env
target=x86_64-pc-windows-gnu
built=$(cargo test -p rokan-agent -p rokan-host -p rokan-probe --lib --test windows --target "$target" --no-run --message-format=json-render-diagnostics)
executable() { jq -r "select(.executable and .profile.test and $1) | .executable" <<<"$built"; }
unit=$(executable '.target.name == "rokan_agent"')
host_unit=$(executable '.target.name == "rokan_host"')
probe_unit=$(executable '.target.name == "rokan_probe"')
service=$(executable '.target.name == "windows"')
cargo build -p rokan-agent --profile agent --target "$target"
agent=${CARGO_TARGET_DIR:-target}/$target/agent/rokan-agent.exe
for file in "$unit" "$host_unit" "$probe_unit" "$service" "$agent"; do
    [[ -f $file ]] || { echo "cargo named no built program for one of the tests" >&2; exit 1; }
done

folder=rokan-agent-test-$(od -An -N8 -tx1 /dev/urandom | tr -d ' \n')
made=
stage=$(mktemp -d "${TMPDIR:-/tmp}/rokan-win-agent.XXXXXX")
remote() { ssh -o BatchMode=yes "$computer" "cmd /c $*" </dev/null; }
clean() {
    local status=$?
    if [[ -n $made ]]; then
        remote taskkill /f /t /im rokan-test-unit.exe /im rokan-test-host.exe /im rokan-test-probe.exe /im rokan-test-service.exe >/dev/null 2>&1 || true
        remote "$folder\\rokan-agent.exe uninstall rokan-agent-test" >/dev/null 2>&1 || true
        if ! run rokan-test-service.exe nothing_is_left --exact --ignored >/dev/null 2>&1; then
            echo "something of rokan-agent-test may be left on the Windows computer" >&2
            status=1
        fi
        if ! remote "rmdir /s /q $folder"; then
            echo "the folder $folder is still on the Windows computer" >&2
            status=1
        fi
    fi
    rm -rf "$stage"
    exit "$status"
}
run() {
    remote "$folder\\$*" --test-threads=1 | tee "$stage/output" && grep -Eq '^test result: ok\. [1-9][0-9]* passed' "$stage/output"
}
trap clean EXIT
trap 'exit 130' INT TERM
cp "$unit" "$stage/rokan-test-unit.exe"
cp "$host_unit" "$stage/rokan-test-host.exe"
cp "$probe_unit" "$stage/rokan-test-probe.exe"
cp "$service" "$stage/rokan-test-service.exe"
cp "$agent" "$stage/rokan-agent.exe"
remote "mkdir $folder"
made=yes
scp -q -C -o BatchMode=yes "$stage"/*.exe "$computer:$folder/"

unit() {
    local failed=0
    for program in host probe unit; do
        run rokan-test-$program.exe || failed=1
    done
    (( failed == 0 ))
}
failed=()
for part in "${parts[@]}"; do
    echo "== $part"
    case $part in
        unit) unit ;;
        service) run rokan-test-service.exe ;;
        desktop) run rokan-test-service.exe desktop_ --ignored --nocapture ;;
        measure) run rokan-test-service.exe measure_ --ignored --nocapture && grep -q '^| ' "$stage/output" ;;
    esac || failed+=("$part")
done
if (( ${#failed[@]} )); then
    echo "failed: ${failed[*]}" >&2
    exit 1
fi
