#!/bin/bash
# Measures startup, memory and idle CPU externally because Release has no in-process probe.
# Self-tests require both mock markers in the main executable named by Info.plist. --release is interactive and uses
# real data and the system keychain. Reject mock builds and running instances before a Release measurement
# because another instance would hit the data directory lock. Measure by PID
# only while the launched process survives, and discard the sample if it exits on its own.
set -euo pipefail
cd "$(dirname "$0")/.."
usage() {
  echo "usage: release-measure.sh --selftest | --release <Rokan.app>" >&2
  exit 2
}
mock=/nonexistent/rokan-mock-home
args=()
case "${1:-}" in
  --selftest)
    [ "$#" = 1 ] || usage
    app="${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}/Build/Products/Perf/Rokan.app"
    executable=$(/usr/bin/plutil -extract CFBundleExecutable raw -expect string -o - "$app/Contents/Info.plist")
    if [[ -z $executable || $executable == */* ]]; then
      echo "FAIL: invalid CFBundleExecutable in $app" >&2
      exit 1
    fi
    args=(-RokanMock populated)
    label=release-selftest
    ;;
  --release)
    [ "$#" = 2 ] || usage
    app=$2
    executable=Rokan
    label=release
    ;;
  *) usage ;;
esac
bin="$app/Contents/MacOS/$executable"
if [[ ! -f $bin || ! -x $bin ]]; then
  echo "FAIL: $bin is not an executable" >&2
  exit 1
fi
check_instances() {
  local running
  [ "$label" = release ] || return 0
  running=$(pgrep -x Rokan) || [ "$?" = 1 ] || exit 1
  if [ "$running" != "${1:-}" ]; then
    echo "FAIL: unexpected Rokan instance list; quit other instances before measuring" >&2
    exit 1
  fi
}
if [ "$label" = release ]; then
  if grep -qF -- "$mock" <<<"$(find "$app/Contents" -type f -exec strings -a {} +)"; then
    echo "FAIL: $app carries the mock backend, it is not a Release build" >&2
    exit 1
  fi
  check_instances
  echo "This starts the real Release app, on your real data directory and the system keychain."
  read -r -p "Press Return to start. " _ </dev/tty
else
  markers=$(strings -a "$bin")
  if ! grep -qF -- "$mock" <<<"$markers" || ! grep -qF -- -RokanMock <<<"$markers"; then
    echo "FAIL: $bin lacks mock support; build the Perf configuration (apple/scripts/perf.sh does)" >&2
    exit 1
  fi
  unset markers
fi

tmp=$(mktemp -d)
helper=
quit() {
  local child=$helper
  helper=
  exec 3>&-
  wait "$child"
}
finish() {
  [ -z "$helper" ] || quit || true
  rm -rf "$tmp"
}
trap finish EXIT
mkfifo "$tmp/stop" "$tmp/ready"
launch() {
  check_instances
  swift scripts/first-window.swift "$bin" ${args[@]+"${args[@]}"} <"$tmp/stop" >"$tmp/ready" &
  helper=$!
  exec 3>"$tmp/stop"
  read -r ms pid <"$tmp/ready"
}
cpu_seconds() {
  ps -o cputime= -p "$pid" | awk -F: '{ s = 0; for (i = 1; i <= NF; i++) s = s * 60 + $i; print s }'
}
now() {
  perl -MTime::HiRes=time -e 'printf "%.3f", time'
}

echo "machine: $(sysctl -n hw.model)"
echo "macOS: $(sw_vers -productVersion) ($(sw_vers -buildVersion))"
echo "app: $app"
echo "load: $(sysctl -n vm.loadavg)"
starts=()
for i in 1 2 3 4 5; do
  launch
  echo "first window $i: $ms ms"
  starts+=("$ms")
  quit
done
median=$(printf '%s\n' "${starts[@]}" | sort -n | sed -n 3p)
launch
if [ "$label" = release ]; then
  read -r -p "Leave the app on the Overview page with no session and no prompt, then press Return. " _ </dev/tty
  check_instances "$pid"
  echo "page: overview, confirmed by the user"
else
  sleep 10
  echo "page: overview (mock populated launch, untouched)"
fi
footprint=$(footprint -f bytes "$pid" | awk '$1 == "phys_footprint:" { print $2 }')
if ! [[ "$footprint" =~ ^[0-9]+$ ]]; then
  echo "FAIL: expected one phys_footprint value for process $pid, got: $footprint" >&2
  exit 1
fi
before=$(cpu_seconds)
began=$(now)
sleep 60
cpu=$(awk -v a="$before" -v b="$(cpu_seconds)" -v t="$began" -v u="$(now)" 'BEGIN { printf "%.2f", (b - a) / (u - t) * 100 }')
quit
echo "load: $(sysctl -n vm.loadavg)"
echo "PERF $label first-window median_ms=$median runs=$(IFS=,; echo "${starts[*]}")"
echo "PERF $label footprint mib=$(awk -v b="$footprint" 'BEGIN { printf "%.1f", b / 1048576 }')"
echo "PERF $label idle cpu=$cpu"
