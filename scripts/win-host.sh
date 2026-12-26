# Sourced by scripts/win-app-tests.sh and scripts/win-tools-tests.sh from the root of the repository. Names the computer
# of ROKAN_WIN_SSH to tests that connect by themselves: what `ssh -G` says goes to ROKAN_REAL_WIN_* and none of it is
# printed. With ROKAN_REAL_WIN_INSTALL=1 also the agent to install there.
: "${ROKAN_WIN_SSH:?set it to the ssh target of a Windows machine}"
settings=$(ssh -G -- "$ROKAN_WIN_SSH")
setting() { sed -n "s/^$1 //p" <<<"$settings"; }
first_file() {
    local file
    while read -r file; do
        file=${file/#\~/$HOME}
        if [[ -f $file ]]; then echo "$file"; return; fi
    done
    echo "ssh names no $1 that exists" >&2
    return 1
}
ROKAN_REAL_WIN_HOST=$(setting hostname)
ROKAN_REAL_WIN_PORT=$(setting port)
ROKAN_REAL_WIN_USER=$(setting user)
ROKAN_REAL_WIN_KEY=$(setting identityfile | first_file key)
ROKAN_REAL_WIN_KNOWN_HOSTS=$(setting userknownhostsfile | tr ' ' '\n' | first_file known_hosts)
export ROKAN_REAL_WIN_{HOST,PORT,USER,KEY,KNOWN_HOSTS}
if [[ ${ROKAN_REAL_WIN_INSTALL:-} == 1 ]]; then
    export ROKAN_REAL_WIN_AGENT="${ROKAN_REAL_WIN_AGENT:-$PWD/target/agent/rokan-agent-windows-x86_64.exe}"
    [[ -f $ROKAN_REAL_WIN_AGENT ]] || { echo "build the agent first: scripts/build-agent.sh" >&2; exit 1; }
fi
