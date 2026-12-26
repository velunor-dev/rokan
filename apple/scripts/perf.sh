#!/bin/bash
# Manual Perf build measurements and regression checks. Use --idle for comparable runs on an unloaded machine.
# Each launch must produce exactly the expected SMOKE or PERF lines from Probe.swift, including field order.
# --check reads saved results and cannot verify launch conditions. A prebuilt app needs a matching architecture.
# The startup and group expansion limits are regression guards based on idle M4 measurements. For hosts-usage,
# a periodic refresh can raise p99 without dropping frames. Count drops and require enough applied refreshes.
# The populated mock on macOS 27.3 took 61-63 MiB at 10 seconds before history compaction.
# Terminal limits are in MiB at 120x40. Four tabs share one window. History runs feed 300,000 short log
# lines and check both the process total and the increase over the same terminal before output.
# Screen sharing and recording affect WindowServer CPU, so its values are report-only.
# Terminal WindowServer CPU covers the whole launch, including warm-up and sizing, so it understates flood load.
# macOS lacks timeout. Foreground probes need LaunchServices for focus and open reports only its own status.
# Keep front in the main shell so its traps own open and the private output directory. Removing ROKAN_PERF_FRONT's
# file invalidates late dispatches in Launch.swift. Bound cleanup waits and match both executable and stdout
# before killing an instance, since another launch may use the same binary.
# shortcut: measured on the native architecture only, x86_64 is built only in Release and never run on Intel hardware.
# Measure there when an Intel Mac is at hand. Release (no mock) numbers come from
# apple/scripts/release-measure.sh, since Release can only use the real backend and the system keychain.
front_dir=
front_open=
front_signal=0
front_output=
front_wait() {
  local pid=$1 deadline=$((SECONDS + $2))
  while kill -0 "$pid" 2>/dev/null; do
    if (( SECONDS > deadline )); then return 1; fi
    sleep 0.05
  done
}

front_instance() {
  local lookup
  /usr/sbin/lsof -wnP -a -d 1,txt -Fpf -- "$front_dir/out" "$app" > "$front_dir/files" &
  lookup=$!
  if ! front_wait "$lookup" 2; then
    kill -KILL "$lookup" 2>/dev/null || true
    return 1
  fi
  awk '/^p/ {pid=substr($0,2)} /^f1$/ {out[pid]=1} /^ftxt$/ {exe[pid]=1}
       END {for (pid in out) if (exe[pid]) print pid}' "$front_dir/files"
}

front_cleanup() {
  [[ -n $front_dir ]] || return 0
  local deadline=$((SECONDS + 3)) instance status=0
  rm -f "$front_dir/active"
  if [[ -f $front_dir/out ]]; then
    while :; do
      if ! instance=$(front_instance); then
        echo "FAIL: timed out identifying the foreground instance" >&2
        status=1
      fi
      if [[ -n $instance ]]; then
        kill -KILL "$instance" 2>/dev/null || true
        if ! front_wait "$instance" 1; then
          echo "FAIL: foreground instance did not exit" >&2
          status=1
        fi
        break
      fi
      [[ -n $front_open ]] && kill -0 "$front_open" 2>/dev/null || break
      (( SECONDS < deadline )) || break
      sleep 0.05
    done
  fi
  if [[ -n $front_open ]]; then
    if ! front_wait "$front_open" 1; then
      kill -KILL "$front_open" 2>/dev/null || true
      if ! front_wait "$front_open" 1; then
        echo "FAIL: open did not exit" >&2
        status=1
      fi
    fi
    front_open=
  fi
  if [[ -f $front_dir/out ]]; then front_output=$(cat "$front_dir/out"); fi
  if [[ -f $front_dir/err ]]; then cat "$front_dir/err" >&2; fi
  rm -rf "$front_dir"
  front_dir=
  return "$status"
}

front_traps() {
  trap 'front_cleanup' EXIT
  trap 'if [[ -n $front_dir ]]; then front_signal=130; else exit 130; fi' INT
  trap 'if [[ -n $front_dir ]]; then front_signal=143; else exit 143; fi' TERM
}

front() {
  local timeout=$1 deadline=$((SECONDS + $1)) status=0
  shift
  front_output=
  front_dir=$(mktemp -d) || return 2
  touch "$front_dir/active" "$front_dir/out" "$front_dir/err" || return 2
  open -n -W --env "ROKAN_PERF_FRONT=$front_dir/active" --stdout "$front_dir/out" --stderr "$front_dir/err" \
    "${app%/Contents/MacOS/*}" --args -RokanMock "$@" &
  front_open=$!
  while kill -0 "$front_open" 2>/dev/null && (( front_signal == 0 )); do
    if (( SECONDS >= deadline )); then
      echo "FAIL: $* timed out after ${timeout}s" >&2
      status=124
      break
    fi
    sleep 0.25
  done
  if (( status == 0 && front_signal == 0 )); then
    wait "$front_open" || status=$?
    front_open=
  fi
  front_cleanup || { (( status != 0 )) || status=1; }
  if (( front_signal )); then exit "$front_signal"; fi
  return "$status"
}

if [[ ${BASH_SOURCE[0]} != "$0" ]]; then return; fi
set -euo pipefail
front_traps
gate=0
saved=
only=
case "${1:-}" in
  "") ;;
  --idle) gate=1 ;;
  --check)
    saved=$(grep -E '^PERF[[:space:]]' "$2") || {
      status=$?
      if [ "$status" = 1 ]; then echo "FAIL: no PERF lines in $2" >&2; fi
      exit "$status"
    }
    ;;
  hosts-usage) only=$1 ;;
  *)
    echo "usage: perf.sh [--idle | --check <file> | hosts-usage]" >&2
    exit 2
    ;;
esac
cd "$(dirname "$0")/.."
number='[0-9]+(\.[0-9]+)?'
active='[01]'
[ "$gate" = 1 ] && active=1
memory="empty=$number footprint=$number"
dock="cpu=$number footprint=$number commits=[0-9]+"
pinned="PERF pinned-idle cpu=$number items=[0-9]+ updates=[0-9]+ redraws=[0-9]+ hidden=[01]"
if [ "${1:-}" = --check ]; then
  perf=$saved
else
  DD="${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}"
  app="$DD/Build/Products/Perf/Rokan.app/Contents/MacOS/Rokan"
  if [ "${ROKAN_PREBUILT:-}" != 1 ]; then
    scripts/gen.sh >/dev/null
    xcodebuild -project Rokan.xcodeproj -scheme Rokan -configuration Perf -destination "platform=macOS,arch=$(uname -m)" \
      -derivedDataPath "$DD" -quiet build
  fi
  unset launch
  run() {
    perl -e 'alarm shift; exec @ARGV' "$1" "$app" -RokanMock "$2" "${@:3}"
  }
  settled() {
    local load
    load=$(sysctl -n vm.loadavg | awk '{ print $2 }')
    if [ "$gate" = 1 ] && awk -v load="$load" 'BEGIN { exit !(load >= 3.0) }'; then
      echo "FAIL: load $load is not idle, run is void" >&2
      exit 3
    fi
  }
  probe() {
    local timeout=$1 scenario=$2 status=0 out pattern
    shift 2
    local patterns=()
    while [ "$1" != -- ]; do patterns+=("$1"); shift; done
    shift
    settled
    if [[ ${launch:-} == front ]]; then
      front "$timeout" "$scenario" "$@" || status=$?
      out=$front_output
    else
      out=$(run "$timeout" "$scenario" "$@") || status=$?
    fi
    settled
    for pattern in "${patterns[@]}"; do
      if [ "$status" != 0 ] || [ "$(grep -cE "^$pattern$" <<<"$out")" != 1 ] \
        || [ "$(grep -cE '^(PERF|SMOKE) ' <<<"$out")" != "${#patterns[@]}" ]; then
        echo "FAIL: $* ($scenario) exited with status $status, expected exactly one line matching '$pattern'; output:" >&2
        echo "$out" >&2
        exit 1
      fi
    done
    if [[ ${launch:-} == front ]]; then perf+=$'\n'"$out"; else echo "$out"; fi
  }
  echo "machine: $(sysctl -n hw.model)"
  echo "arch: $(uname -m)"
  echo "macOS: $(sw_vers -productVersion) ($(sw_vers -buildVersion))"
  echo "configuration: Perf"
  system_profiler SPDisplaysDataType | sed -nE 's/^ {8}([^ ].*):$/display: \1/p; s/^ +(Resolution|UI Looks like|Main Display): /  \1: /p'
  echo "load: $(sysctl -n vm.loadavg)"
  usage="PERF hosts-usage frames=[0-9]+ p99=$number dropped=[0-9]+ refresh=$number notices=[0-9]+ applied=[0-9]+ hosts=[0-9]+ bottom=[01] top=[01]"
  if [ -n "$only" ]; then
    perf=$(probe 120 large "$usage" -- -RokanPerf hosts-usage)
  else
    starts=()
    for i in 1 2 3 4 5; do
      line=$(probe 10 populated 'SMOKE ready shell [0-9]+' -- -RokanSmoke 1)
      echo "cold start $i: $line"
      starts+=("$(sed -nE 's/^SMOKE ready shell ([0-9]+)$/\1/p' <<<"$line")")
    done
    median=$(printf '%s\n' "${starts[@]}" | sort -n | sed -n 3p)
    perf=$(probe 120 populated "PERF footprint $number" "PERF idle cpu $number" -- -RokanPerf idle)
    perf+=$'\n'$(probe 120 populated "PERF transitions cpu $number" -- -RokanPerf transitions)
    perf+=$'\n'$(probe 120 populated "PERF spinner cpu $number" -- -RokanPerf spinner)
    ws=$(pgrep -x WindowServer)
    ws_seconds() {
      ps -o time= -p "$ws" | awk -F: '{ s = 0; for (i = 1; i <= NF; i++) s = s * 60 + $i; print s }'
    }
    times="frames=[0-9]+ elapsed=$number p50=$number p95=$number p99=$number max=$number dropped=[0-9]+ refresh=$number"
    for mode in terminal-grid terminal-full; do
      grid='cols=[0-9]+ rows=[0-9]+'
      [ "$mode" = terminal-grid ] && grid='cols=120 rows=40'
      pattern="PERF $mode $times $grid fed=$number slow_acquire=$number slow_layout=$number slow_raster=$number slow_commit=$number"
      before=$(ws_seconds)
      start=$(date +%s)
      perf+=$'\n'$(probe 120 populated "$pattern" -- -RokanPerf "$mode")
      perf+=$'\n'"PERF $mode windowserver cpu=$(awk -v a="$before" -v b="$(ws_seconds)" -v t=$(($(date +%s) - start)) 'BEGIN { printf "%.1f", (b - a) / t * 100 }')"
    done
    perf+=$'\n'$(probe 120 populated "PERF keystroke samples=[0-9]+ commit_p50=$number commit_p99=$number" -- -RokanPerf keystroke)
    launch=front probe 120 populated "PERF terminal-idle cpu=$number active=$active" -- -RokanPerf terminal-idle
    launch=front probe 120 populated "PERF terminal-memory $memory" -- -RokanPerf terminal-memory
    launch=front probe 120 populated "PERF history-default $memory history=10000" -- -RokanPerf history-default
    launch=front probe 120 populated "PERF history-max $memory history=100000" -- -RokanPerf history-max
    for mode in monitor-idle monitor-unfocused processes-idle; do
      launch=front probe 120 populated "PERF $mode $dock" "PERF $mode windowserver cpu=$number" -- -RokanPerf "$mode"
    done
    perf+=$'\n'$(probe 120 large "PERF hosts-scroll frames=[0-9]+ p50=$number p95=$number p99=$number max=$number dropped=[0-9]+ refresh=$number rows=[0-9]+ bottom=[01] top=[01] elapsed=$number" -- -RokanPerf hosts-scroll)
    perf+=$'\n'$(probe 120 large "PERF hosts-filter samples=[0-9]+ p50=$number p99=$number max=$number refresh=$number" -- -RokanPerf hosts-filter)
    perf+=$'\n'$(probe 120 large "PERF hosts-push frames=[0-9]+ p99=$number refresh=$number pushes=[0-9]+ applied=[0-9]+" -- -RokanPerf hosts-push)
    perf+=$'\n'$(probe 120 large "$usage" -- -RokanPerf hosts-usage)
    perf+=$'\n'$(probe 120 showcase "PERF overview-idle cpu=$number" -- -RokanPerf overview-idle)
    launch=front probe 120 showcase "$pinned" -- -RokanPerf pinned-idle
    perf+=$'\n'$(probe 60 one-group "PERF group-hosts samples=20 rows=5000 p50=$number p99=$number max=$number expand=$number" -- -RokanPerf group-hosts)
    perf="PERF cold start median ms $median"$'\n'"$perf"
  fi
  echo "load: $(sysctl -n vm.loadavg)"
  echo "summary:"
  echo "$perf"
fi
word() {
  awk -v n="$1" -v head="PERF ${*:2}" '
    BEGIN { m = split(head, want, " ") }
    { for (i = 1; i <= m; i++) if ($i != want[i]) next; rows++; fields = NF; v = $n }
    END { print (rows == 1 && fields == n && v ~ /^[0-9]+(\.[0-9]+)?$/ ? v : "?") }' <<<"$perf"
}
start=$(word 6 cold start median ms)
footprint=$(word 3 footprint)
idle=$(word 4 idle cpu)
field() {
  awk -v mode="$1" -v key="$2=" '
    $2 == mode && $3 != "windowserver" {
      rows++
      for (i = 3; i <= NF; i++) if (index($i, key) == 1) { n++; v = substr($i, length(key) + 1) }
    }
    END { print (rows == 1 && n == 1 && v ~ /^[0-9]+(\.[0-9]+)?$/ ? v : "?") }' <<<"$perf"
}
failed=0
check() {
  if ! awk "BEGIN { exit !($1) }" 2>/dev/null; then
    echo "FAIL: $2" >&2
    failed=1
  fi
}
frame_budget() {
  check "$(field "$1" frames) >= 1000" "$1 counted $(field "$1" frames) frames, fewer than 1000"
  check "$(field "$1" p99) < $(field "$1" refresh) && $(field "$1" p99) < 16.7" \
    "$1 p99 $(field "$1" p99) ms is not below the refresh period $(field "$1" refresh) ms and 16.7 ms"
}
check "$(field hosts-usage frames) >= 1000" "hosts-usage counted $(field hosts-usage frames) frames, fewer than 1000"
check "$(field hosts-usage dropped) * 100 <= $(field hosts-usage frames)" \
  "hosts-usage dropped $(field hosts-usage dropped) of $(field hosts-usage frames) frames, more than 1%"
check "$(field hosts-usage hosts) == 100" "hosts-usage monitored $(field hosts-usage hosts) hosts, not 100"
check "$(field hosts-usage applied) >= 15" "hosts-usage applied $(field hosts-usage applied) usage refreshes, fewer than 15"
check "$(field hosts-usage bottom) == 1 && $(field hosts-usage top) == 1" \
  "hosts-usage reached bottom=$(field hosts-usage bottom) top=$(field hosts-usage top), not both"
if [ -n "$only" ]; then exit "$failed"; fi
check "$start < 350" "cold start median $start ms is not below the 350 ms budget"
check "$footprint > 0 && $footprint < 70" "expected idle footprint $footprint MiB above zero and below 70 MiB"
check "$idle < 1" "idle CPU $idle% is not below the 1% budget"
check "$(field terminal-idle cpu) < 1" "terminal-idle CPU $(field terminal-idle cpu)% is not below the 1% budget"
for mode in monitor-idle monitor-unfocused processes-idle; do
  line=$(awk -v mode="$mode" '$2 == mode && $3 != "windowserver"' <<<"$perf")
  if ! [[ $line =~ ^PERF\ $mode\ $dock$ ]]; then
    echo "FAIL: expected one $mode line with cpu, footprint and commits" >&2
    failed=1
  fi
  check "$(field "$mode" commits) > 0" "$mode made no commits"
  check "$(field "$mode" footprint) > 0" "$mode reported no footprint"
done
memory_budget() {
  local mode=$1 limit=$2 total=$3 suffix=$4 line empty full
  line=$(awk -v mode="$mode" '$2 == mode' <<<"$perf")
  if ! [[ $line =~ ^PERF\ $mode\ $memory$suffix$ ]]; then
    echo "FAIL: expected one PERF $mode line with empty, footprint$suffix" >&2
    failed=1
    return
  fi
  empty=$(field "$mode" empty)
  full=$(field "$mode" footprint)
  check "$empty > 0 && $empty < $total && $full > 0 && $full < $total" "$mode expected both $empty and $full MiB above zero and below $total MiB"
  check "int($full * 10 + 0.5) - int($empty * 10 + 0.5) < $limit * 10" \
    "$mode footprint $full MiB from $empty MiB, expected an increase below $limit MiB"
}
memory_budget terminal-memory 9 90 ''
memory_budget history-default 24 100 ' history=10000'
memory_budget history-max 120 190 ' history=100000'
check "$(field processes-idle footprint) < 90" "processes-idle footprint $(field processes-idle footprint) MiB is not below the 90 MiB budget"
check "$(field monitor-idle cpu) < 5" "monitor-idle CPU $(field monitor-idle cpu)% is not below the 5% budget"
check "$(field monitor-idle footprint) < 100" "monitor-idle footprint $(field monitor-idle footprint) MiB is not below the 100 MiB budget"
check "$(field monitor-unfocused cpu) < 4" "monitor-unfocused CPU $(field monitor-unfocused cpu)% is not below the 4% budget"
terminal_active=$(field terminal-idle active)
check "\"$terminal_active\" ~ /^$active$/" "terminal-idle active=$terminal_active, expected $active"
for mode in terminal-grid terminal-full; do
  check "$(field $mode frames) >= 500" "$mode counted $(field $mode frames) frames, fewer than 500"
  check "$(field $mode p99) < $(field $mode refresh)" "$mode p99 $(field $mode p99) ms is not below the refresh period $(field $mode refresh) ms"
done
check "$(field keystroke samples) >= 200" "keystroke has $(field keystroke samples) samples, fewer than 200"
frame_budget hosts-scroll
frame_budget hosts-push
check "$(field hosts-scroll rows) == 5000" "hosts-scroll shows $(field hosts-scroll rows) rows, not 5000"
check "$(field hosts-scroll bottom) == 1 && $(field hosts-scroll top) == 1" \
  "hosts-scroll reached bottom=$(field hosts-scroll bottom) top=$(field hosts-scroll top), not both"
check "$(field hosts-push pushes) == 10 && $(field hosts-push applied) == 10" \
  "hosts-push applied $(field hosts-push applied) of $(field hosts-push pushes) pushes, not 10 of 10"
check "$(field hosts-filter samples) >= 100" "hosts-filter has $(field hosts-filter samples) samples, fewer than 100"
check "$(field hosts-filter p99) < $(field hosts-filter refresh) && $(field hosts-filter p99) < 16.7" \
  "hosts-filter p99 $(field hosts-filter p99) ms is not below the refresh period $(field hosts-filter refresh) ms and 16.7 ms"
check "$(field overview-idle cpu) < 1" "overview-idle CPU $(field overview-idle cpu)% is not below the 1% budget"
pinned_lines=$(awk '$2 == "pinned-idle"' <<<"$perf")
if ! [[ $pinned_lines =~ ^$pinned$ ]]; then
  echo "FAIL: expected one PERF pinned-idle line with cpu, items, updates, redraws and hidden" >&2
  failed=1
fi
check "$(field pinned-idle items) == 4" "pinned-idle has $(field pinned-idle items) items, expected 4"
check "$(field pinned-idle updates) >= 50" "pinned-idle has $(field pinned-idle updates) updates, fewer than 50"
check "$(field pinned-idle hidden) == 1" "pinned-idle measured hidden=$(field pinned-idle hidden), expected 1"
check "$(field pinned-idle cpu) < 2" "pinned-idle CPU $(field pinned-idle cpu)% is not below the 2% budget"
check "$(field group-hosts p99) < 16.7" "group-hosts block fetch p99 $(field group-hosts p99) ms is not below 16.7 ms"
check "$(field group-hosts expand) < 24" "group-hosts expand $(field group-hosts expand) ms is not below 24 ms"
exit "$failed"
