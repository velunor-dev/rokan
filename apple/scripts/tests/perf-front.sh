#!/bin/bash
# Exercise the LaunchServices wait/timeout contract with a stand-in for open -W and two instances of sleep.
# Only the instance with this launch's redirected output belongs to the supervisor.
set -eu
source "$(dirname "$0")/../perf.sh"
work=$(mktemp -d)
export TMPDIR="$work" HOME="$work" PATH="$work:/usr/bin:/bin:/usr/sbin:/sbin"
app="$work/Fixture.app/Contents/MacOS/Rokan"
mkdir -p "${app%/*}"
ln -s /bin/sleep "$app"
cat > "$work/open" <<'STUB'
#!/bin/bash
set -eu
while [[ $1 != --stdout ]]; do shift; done
out=$2
echo "$out" > "$TMPDIR/stdout-path"
echo "$$" > "$TMPDIR/open-pid"
shift 4
bundle=$1
case "$fixture" in
  success) echo 'PERF synthetic' > "$out"; exit 0 ;;
  error) exit 2 ;;
  running) echo 'PERF synthetic' > "$out" ;;
  delayed) sleep 1.5 ;;
  no_dispatch) exec /bin/sleep 12 ;;
esac
"$bundle/Contents/MacOS/Rokan" 30 >> "$out" &
pid=$!
echo "$pid" > "$TMPDIR/target"
if [[ $fixture == orphan ]]; then exit 2; fi
wait "$pid" || true
if [[ $fixture == stuck_waiter ]]; then exec /bin/sleep 12; fi
sleep 0.1
touch "$TMPDIR/waited"
STUB
chmod +x "$work/open"
"$app" 30 > "$work/other-output" &
other=$!
cleanup() {
  if [[ -s $work/target && ! -e $work/waited ]]; then kill "$(cat "$work/target")" 2>/dev/null || true; fi
  kill "$other" 2>/dev/null || true
  wait "$other" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT
export fixture=success
front 3 showcase -RokanPerf pinned-idle
[[ $front_output == 'PERF synthetic' ]]
fixture=error
status=0
front 3 showcase -RokanPerf pinned-idle || status=$?
[[ $status == 2 ]]
for fixture in running delayed; do
  rm -f "$work/target" "$work/waited"
  status=0
  front 1 showcase -RokanPerf pinned-idle > "$work/result" 2> "$work/error" || status=$?
  [[ $status == 124 && -s $work/target ]]
  if kill -0 "$(cat "$work/target")" 2>/dev/null; then
    echo "FAIL: timed-out $fixture instance survived" >&2
    exit 1
  fi
  [[ -e $work/waited ]]
  if [[ $fixture == running ]]; then [[ $front_output == 'PERF synthetic' ]]; fi
  kill -0 "$other"
done
fixture=orphan
status=0
front 3 showcase -RokanPerf pinned-idle || status=$?
[[ $status == 2 && ! -e $(cat "$work/stdout-path") ]]
! kill -0 "$(cat "$work/target")" 2>/dev/null || exit 1
kill -0 "$other"
for fixture in no_dispatch stuck_waiter; do
  status=0
  started=$SECONDS
  front 1 showcase -RokanPerf pinned-idle > "$work/result" 2> "$work/error" || status=$?
  [[ $status == 124 && $((SECONDS - started)) -lt 10 ]] || {
    echo "FAIL: $fixture cleanup exceeded its deadline" >&2
    exit 1
  }
  kill -0 "$other"
done
export fixture=running app
for signal in INT TERM; do
  rm -f "$work/target" "$work/waited"
  perl - "$signal" "$(dirname "$0")/../perf.sh" <<'PERL'
use strict;
use warnings;
use POSIX qw(WNOHANG WIFEXITED WEXITSTATUS);
use Time::HiRes qw(time sleep);
my ($signal, $script) = @ARGV;
my $pid = fork() // die "fork: $!";
if (!$pid) {
    $SIG{INT} = $SIG{TERM} = 'DEFAULT';
    exec '/bin/bash', '-c', 'source "$1"; front_traps; front 30 showcase -RokanPerf pinned-idle', 'fixture', $script;
    die "exec: $!";
}
my $deadline = time + 8;
while (!-s "$ENV{TMPDIR}/target" && time < $deadline) { sleep 0.05; }
kill $signal, $pid or die "signal: $!";
while (waitpid($pid, WNOHANG) == 0) {
    die "signal cleanup timed out" if time >= $deadline;
    sleep 0.05;
}
my $status = $?;
die "unexpected signal exit $status" unless WIFEXITED($status) && WEXITSTATUS($status) == ($signal eq 'INT' ? 130 : 143);
PERL
  [[ -s $work/target && ! -e $(cat "$work/stdout-path") ]]
  ! kill -0 "$(cat "$work/target")" 2>/dev/null || exit 1
  ! kill -0 "$(cat "$work/open-pid")" 2>/dev/null || exit 1
  kill -0 "$other"
done
echo 'PASS: normal exit, launch error, bounded timeouts, INT and TERM'
