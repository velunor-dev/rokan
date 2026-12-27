#!/usr/bin/env bash
# Run the agent's Linux-only plugin tests (crates/agent/tests/plugin_api.rs) and its library tests for plugin storage,
# the package step, the plugin tasks, calls and faults and the job slot (the module names at the end) as root in a
# throwaway debian:13-slim container (the local linux/arm64 image only, never pulled, no network), with the musl
# toolchain of build-agent.sh. Release mode, because zig enables the undefined-behaviour sanitizer in debug builds. The
# repository and the target directory are mounted at their own paths so CARGO_MANIFEST_DIR and CARGO_BIN_EXE_* resolve
# inside the container; the library tests run from crates/agent, as cargo would run them. Before any test the container
# compares the SHA-256 of the test binaries and of the agent binary (the engine) with the host's and stops at the first
# difference: a stale or partial copy seen through file sharing must not pass for an engine crash. Contract calls marked
# host act on the machine; ROKAN_CONTRACT_DISPOSABLE=1 lets them run, and --init reaps what a killed script leaves
# behind (docs/testing.md in the plugin repository). Set both only for this container. Arguments go to the plugin_api
# test binary.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/build-agent.sh --env
built=$(cargo test -p rokan-agent --lib --test plugin_api --release --target aarch64-unknown-linux-musl --no-run \
    --message-format=json-render-diagnostics)
executable() { jq -r "select(.executable and $1) | .executable" <<<"$built"; }
api=$(executable '.target.name == "plugin_api"')
lib=$(executable '.target.kind == ["lib"] and .profile.test')
agent=$(executable '.target.kind == ["bin"] and .target.name == "rokan-agent"')
for file in "$api" "$lib" "$agent"; do
    [[ -f $file ]] || { echo "cargo named no built binary for one of the plugin tests" >&2; exit 1; }
done
hashes=$(shasum -a 256 "$api" "$lib" "$agent")
mounts=(-v "$PWD:$PWD:ro")
target_dir=$(cd "${CARGO_TARGET_DIR:-target}" && pwd)
if [[ $target_dir != "$PWD"/* ]]; then mounts+=(-v "$target_dir:$target_dir:ro"); fi
docker run --rm --init --pull=never --network none --platform linux/arm64 -e ROKAN_CONTRACT_DISPOSABLE=1 \
    -e HASHES="$hashes" "${mounts[@]}" -w "$PWD/crates/agent" debian:13-slim sh -euc '
    printf "%s\n" "$HASHES" | while read -r sum file; do
        seen=$(sha256sum "$file")
        if [ "${seen%% *}" != "$sum" ]; then echo "the container sees a different $file than the host" >&2; exit 1; fi
    done
    lib=$1 api=$2
    shift 2
    "$api" "$@"
    "$lib" plugins:: plugin_packages plugin_source plugin_tasks plugin_calls plugin_faults job::
' sh "$lib" "$api" "$@"
