#!/usr/bin/env bash
# Runs a command <count> times under CPU load to reproduce intermittent test failures.
# Usage: scripts/soak.sh <count> <timeout seconds> -- <command...>
# Give each run its own process group so a timeout reaches descendants. Redirect stdin from
# /dev/null to prevent background terminal reads from suspending the group. Clean up only the
# load workers started here. Also track descendants that leave the group by their log descriptors.
# shortcut: a daemon that changes groups and closes all inherited descriptors needs OS containment.
set -euo pipefail

if [ $# -lt 4 ] || [ "$3" != "--" ] || ! [[ $1 =~ ^0*[1-9][0-9]*$ ]]; then
    echo "usage: $0 <count> <timeout seconds> -- <command...>" >&2
    exit 2
fi
count=$1
timeout=$2
shift 3

command -v lsof >/dev/null
cores=$(sysctl -n hw.ncpu 2>/dev/null || nproc)
[[ $cores =~ ^[1-9][0-9]*$ ]] || exit 2
out="$(mktemp -d)"
load=()
run=""

stop_run() {
    local pid
    kill -KILL -- "-${run}" 2>/dev/null || true
    while read -r pid; do
        kill -KILL "$pid" 2>/dev/null || true
    done < <(lsof -nP -a -d 1,2,9 -t -- "$log")
}

cleanup() {
    trap - EXIT INT TERM
    if [ -n "${run}" ]; then
        stop_run
        wait "${run}" 2>/dev/null || true
    fi
    if [ ${#load[@]} -gt 0 ]; then
        kill "${load[@]}" 2>/dev/null || true
        wait "${load[@]}" 2>/dev/null || true
        for pid in "${load[@]}"; do
            if kill -0 "${pid}" 2>/dev/null; then
                echo "SOAK load process ${pid} still running" >&2
                exit 1
            fi
        done
        echo "SOAK load stopped"
    fi
}
trap cleanup EXIT
trap 'cleanup; exit 130' INT
trap 'cleanup; exit 143' TERM

for ((i = 0; i < cores; i++)); do
    yes > /dev/null &
    load+=("$!")
done

failed=0
first=""
for ((i = 1; i <= 10#$count; i++)); do
    log="${out}/run-${i}.log"
    set -m
    "$@" < /dev/null > "${log}" 2>&1 9>>"${log}" &
    run=$!
    set +m
    timed_out=false
    deadline=$((SECONDS + timeout))
    while kill -0 "${run}" 2>/dev/null && [ "${SECONDS}" -le "${deadline}" ]; do
        sleep 0.2
    done
    if kill -0 "${run}" 2>/dev/null; then
        timed_out=true
        echo "SOAK run ${i} timed out after ${timeout}s" >> "${log}"
        kill -TERM -- "-${run}" 2>/dev/null || true
        grace=$((SECONDS + 5))
        while kill -0 -- "-${run}" 2>/dev/null && [ "${SECONDS}" -lt "${grace}" ]; do
            sleep 0.2
        done
        kill -KILL -- "-${run}" 2>/dev/null || true
    fi
    status=0
    wait "${run}" 2>/dev/null || status=$?
    stop_run
    run=""
    if [ "${status}" -ne 0 ] || "${timed_out}"; then
        failed=$((failed + 1))
        [ -n "${first}" ] || first="${log}"
        echo "SOAK run ${i} failed (status ${status})"
    fi
done

echo "SOAK output in ${out}"
echo "SOAK runs=${count} failed=${failed}"
if [ -n "${first}" ]; then
    echo "SOAK first failure: ${first}"
    cat "${first}"
    exit 1
fi
