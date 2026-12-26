#!/usr/bin/env bash
# Run the app's checks against a real Windows machine (crates/core/tests/real_windows.rs).
#
#   ROKAN_WIN_SSH=<target> scripts/win-app-tests.sh
#   ROKAN_WIN_SSH=<target> ROKAN_REAL_WIN_INSTALL=1 scripts/win-app-tests.sh
#
# ROKAN_WIN_SSH is a target for ssh, such as an alias in its configuration. The host, port, user, key and known_hosts
# come from `ssh -G` and go to the tests in the environment; none of them is printed. The account must be an
# administrator, the key without a passphrase, and the host key known already. The first form leaves nothing behind.
# The second also installs, updates and removes the agent at its real paths, and stops first if any of it is there. It
# takes target/agent/rokan-agent-windows-x86_64.exe, or the file named by ROKAN_REAL_WIN_AGENT. Arguments go to the
# test binary.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/win-host.sh
skip=(--skip the_agent_installs_answers_updates_and_uninstalls)
if [[ ${ROKAN_REAL_WIN_INSTALL:-} == 1 ]]; then
    skip=()
fi
cargo test -p rokan-core --test real_windows -- --ignored --nocapture --test-threads=1 ${skip[@]+"${skip[@]}"} "$@"
