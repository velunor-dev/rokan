#!/bin/bash
# Replay pinned, monitor and terminal memory budgets with a large WindowServer CPU difference.
set -eu
perf=$(dirname "$0")/../perf.sh
sample() {
  cat <<EOF
PERF cold start median ms 210
PERF footprint 69.9
PERF idle cpu 0.400
PERF transitions cpu 2.000
PERF spinner cpu 2.000
PERF terminal-grid frames=501 elapsed=9 p50=1 p95=2 p99=3 max=4 dropped=0 refresh=16 cols=120 rows=40 fed=100 slow_acquire=1 slow_layout=1 slow_raster=1 slow_commit=1
PERF terminal-grid windowserver cpu=3
PERF terminal-full frames=501 elapsed=9 p50=1 p95=2 p99=3 max=4 dropped=0 refresh=16 cols=180 rows=50 fed=100 slow_acquire=1 slow_layout=1 slow_raster=1 slow_commit=1
PERF terminal-full windowserver cpu=3
PERF keystroke samples=200 commit_p50=1 commit_p99=3
PERF terminal-idle cpu=0.480 active=1
PERF terminal-memory empty=62 footprint=69
PERF history-default empty=62 footprint=84 history=10000
PERF history-max empty=62 footprint=164 history=100000
PERF monitor-idle cpu=4.9996 footprint=99.96 commits=180
PERF monitor-idle windowserver cpu=65.0
PERF monitor-unfocused cpu=3.9996 footprint=79.5 commits=180
PERF monitor-unfocused windowserver cpu=80.0
PERF processes-idle cpu=0.750 footprint=68.0 commits=12
PERF processes-idle windowserver cpu=10.0
PERF hosts-scroll frames=1000 p50=2 p95=3 p99=4 max=5 dropped=0 refresh=16 rows=5000 bottom=1 top=1 elapsed=18
PERF hosts-push frames=1000 p99=4 refresh=16 pushes=10 applied=10
PERF hosts-usage frames=1000 p99=4 dropped=0 refresh=16 notices=20 applied=15 hosts=100 bottom=1 top=1
PERF hosts-filter samples=100 p50=2 p99=4 max=5 refresh=16
PERF overview-idle cpu=0.400
PERF pinned-idle $1
PERF group-hosts samples=20 rows=5000 p50=2 p99=3 max=5 expand=20
EOF
}
fields='cpu=0.996 items=4 updates=50 redraws=0 hidden=1'
sample "$fields" | "$perf" --check /dev/stdin
sample "${fields/0.996/0.9999999999999999}" | "$perf" --check /dev/stdin
for bad in 's/cpu=0.996/cpu=2.000/' 's/updates=50/updates=49/' 's/ redraws=0//' \
           's/redraws=0/redraws=nan/' 's/redraws=0/redraws=0 redraws=1/' \
           's/PERF footprint 69.9/PERF footprint 70/' 's/empty=62 footprint=69/empty=0 footprint=69/' \
           '/terminal-memory/d' 's/footprint=69/footprint=71/' 's/history=10000$/history=1000/' \
           's/footprint=84/footprint=86/' 's/footprint=164/footprint=182/' '/history-max/p' \
           's/empty=62 footprint=84/empty=62.1 footprint=86.1/' \
           's/empty=62 footprint=84/empty=81 footprint=100/' 's/empty=62 footprint=164/empty=80 footprint=190/' \
           's/footprint=68.0/footprint=90/' 's/cpu=3.9996/cpu=4.000/' 's/cpu=4.9996/cpu=5.000/' 's/footprint=99.96/footprint=100/'; do
  status=0
  sample "$fields" | sed "$bad" | "$perf" --check /dev/stdin 2>/dev/null || status=$?
  [[ $status == 1 ]] || { echo "FAIL: $bad returned $status" >&2; exit 1; }
done
echo 'PASS: pinned-idle, monitor and terminal memory replay samples'
