#!/bin/bash
# Manual hidden-window SSH keepalive check via scripts/e2e.sh --run apple/scripts/hidden-keepalive.sh.
# Require the Debug isolation entry before launch or an unrecognized flag could open real data. Use only the
# fixture's key paths and private home. Match IsolatedLog by the started PID and clean up by the unique root
# so even a launch that never reported its PID is covered.
# Bridge coalesces state changes. Disable monitoring because incoming traffic resets the keepalive timer.
# Capture sshd logs before probing the forward and verify listener ownership first. Sleep voids the measurement
# (exit 3). Preserve the temporary directory on failure for the app and sshd logs.
# Lock and wake behavior require separate manual checks. --selftest uses synthetic inputs.
set -euo pipefail

app_state() {
  perl -e '
    use strict; use warnings;
    my ($app, $port, $mode, $hidden, $seconds) = @ARGV;
    sub fail { print STDERR "FAIL: $_[0]\n"; exit 1 }
    open(my $states, "<", $app) or fail("cannot read $app");
    my (%sessions, %seen, %pins, %forwards, $monitor, $window, $invisible);
    sub ready {
      fail("expected one session") unless keys(%sessions) == 1;
      my ($session) = values %sessions;
      my ($connection) = $session =~ /^(\S+) connected$/;
      fail("expected a connected SSH session") unless defined($connection) && $connection ne "-";
      fail("expected one live pin on the session connection")
        unless keys(%pins) == 1 && ($pins{$connection} // "") eq "live";
      my ($forward) = values %forwards;
      fail("expected one running local forward on the session connection, 127.0.0.1:$port to 127.0.0.1:22")
        unless keys(%forwards) == 1 && $forward eq "$connection running local 127.0.0.1:$port fixtureTarget=1";
      fail("expected resource monitoring off") unless ($monitor // "") eq "off";
    }
    while (<$states>) {
      next unless /^ISOLATED /;
      my ($time, $event) = /^ISOLATED (\d+\.\d+) pid=\d+ (.*?)\s*$/ or fail("malformed ISOLATED line");
      next if defined($hidden) && $time > $hidden + $seconds;
      if ($event =~ /^session (\S+) (\S+) (\S+)$/) {
        my ($id, $connection, $status) = ($1, $2, $3);
        $seen{$id} = 1;
        fail("expected one session throughout the run") if keys(%seen) > 1;
        fail("the session went $status") if $status =~ /^(disconnected|reconnecting|failed|exited)$/;
        if ($status eq "removed") { delete $sessions{$id} } else { $sessions{$id} = "$connection $status" }
      } elsif ($event =~ /^pin (\S+) (\S+)$/) {
        if ($2 eq "removed") { delete $pins{$1} } else { $pins{$1} = $2 }
      } elsif ($event =~ /^forward (\S+) (\S+) (.+)$/) {
        if ($3 eq "removed") { delete $forwards{$1} } else { $forwards{$1} = "$2 $3" }
      } elsif ($event =~ /^monitor (on|off)$/) {
        $monitor = $1;
      } elsif ($event eq "hidden") {
        $invisible = 1;
        $window = 1 if defined($hidden) && $time == $hidden;
      } elsif ($event eq "shown") {
        fail("the app was shown again while it had to stay hidden") if $window;
        $invisible = 0;
      } elsif ($event ne "started") {
        fail("unrecognized app state: $event");
      }
      ready() if $window;
    }
    if (defined $hidden) {
      fail("missing start of hidden window") unless $window;
    } else {
      fail("the app must be visible during setup") if $mode eq "setup" && $invisible;
      ready();
    }
  ' "$@"
}

window_stats() {
  local app=$1 sshd=$2 hidden=$3 seconds=$4 port=$5 slept=$6
  if ! [[ "$seconds" =~ ^[1-9][0-9]*$ && "$hidden" =~ ^[0-9]+([.][0-9]+)?$ &&
          "$port" =~ ^[1-9][0-9]{0,4}$ && "$port" -le 65535 && "$slept" =~ ^[01]$ ]]; then
    echo "invalid window, port or sleep result" >&2
    return 2
  fi
  if [ "$slept" = 1 ]; then
    echo "FAIL: the machine slept during the window, run is void" >&2
    return 3
  fi
  app_state "$app" "$port" window "$hidden" "$seconds" || return 1
  perl -e '
    use strict; use warnings; use Time::Local qw(timegm);
    my ($sshd, $hidden, $seconds) = @ARGV;
    my $end = $hidden + $seconds;
    sub fail { print STDERR "FAIL: $_[0]\n"; exit 1 }
    open(my $log, "<", $sshd) or fail("cannot read $sshd");
    my ($accepted, @beats) = (0);
    while (<$log>) {
      my ($y, $mo, $d, $h, $mi, $s, $fraction, $text) = /^(\d{4})-(\d\d)-(\d\d)T(\d\d):(\d\d):(\d\d)(\.\d+)?Z (.*?)\s*$/ or next;
      my $time = timegm($s, $mi, $h, $d, $mo - 1, $y) + ($fraction // 0);
      $accepted++ if $text =~ /Accepted publickey for key /;
      next if $time < $hidden || $time > $end;
      if ($text =~ /rtype keepalive\@openssh\.com/) {
        fail("keepalive timestamps must increase") if @beats && $time <= $beats[-1];
        push @beats, $time;
      }
      fail("sshd logged the connection ending: $text")
        if $text =~ /Disconnected from user key|Connection (closed|reset) by|Timeout, client not responding/;
    }
    fail("sshd accepted $accepted logins of key, expected one") if $accepted != 1;
    my $least = $seconds / 15 - 2;
    fail(sprintf("sshd logged %d keepalives in the window, fewer than %d", scalar @beats, $least)) if @beats < $least;
    my ($gap, $last) = (0, $hidden);
    for (@beats, $end) {
      $gap = $_ - $last if $_ - $last > $gap;
      $last = $_;
    }
    fail(sprintf("a gap of %.1f s without a keepalive", $gap)) if $gap >= 30;
    printf "keepalives=%d max_gap=%.1f\n", scalar @beats, $gap;
  ' "$sshd" "$hidden" "$seconds"
}

judge() {
  local probe=$6 stats
  if [ "$7" != 1 ] && ! [[ "$probe" =~ ^(open|closed)$ ]]; then
    echo "invalid forward probe result" >&2
    return 2
  fi
  stats=$(window_stats "$1" "$2" "$3" "$4" "$5" "$7") || return $?
  if [ "$probe" != open ]; then
    echo "FAIL: the forward did not return an SSH identification line" >&2
    return 1
  fi
  echo "$stats pin=live forward=open monitor=off"
}

probe_forward() {
  perl -e 'alarm 5; exec @ARGV or die "exec: $!"' /usr/bin/env -i PATH=/usr/bin:/bin /bin/bash -c '
    exec 3<>"/dev/tcp/127.0.0.1/$1" || exit 1
    IFS= read -r line <&3 && [[ "$line" == SSH-2.0-* ]]
  ' bash "$1"
}

finish_measurement() {
  local stats owner
  if [ "$slept" = 0 ]; then
    if ! docker logs -t "$ROKAN_E2E_CONTAINER" >"$tmp/sshd.log" 2>&1; then
      echo "FAIL: cannot capture the fixture sshd log" >&2
      return 2
    fi
    grep -E "^ISOLATED [^ ]+ pid=$pid " "$log" >"$tmp/states.log" || { echo "FAIL: missing isolated app log" >&2; return 1; }
  fi
  stats=$(window_stats "$tmp/states.log" "$tmp/sshd.log" "$hidden" "$seconds" "$port" "$slept") || return $?
  app_state <(grep -E "^ISOLATED [^ ]+ pid=$pid " "$log") "$port" current || return 1
  if ! owner=$(lsof -nP -a -p "$pid" "-i4TCP@127.0.0.1:$port" -sTCP:LISTEN -t) || [ "$owner" != "$pid" ]; then
    echo "FAIL: the isolated app does not own the listener at 127.0.0.1:$port" >&2
    return 1
  fi
  if ! probe_forward "$port"; then
    echo "FAIL: the forward did not return an SSH identification line" >&2
    return 1
  fi
  if ! kill -0 "$pid" 2>/dev/null; then
    echo "FAIL: the isolated app exited" >&2
    return 1
  fi
  echo "PERF hidden-keepalive seconds=$seconds $stats pin=live forward=open monitor=off power=$power slept=$slept"
}

selftest() (
  local tmp app sshd sample expected status output failures=0
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  app="$tmp/app.log"
  sshd="$tmp/sshd.log"
  cat >"$tmp/beats" <<'EOF'
1970-01-01T00:01:30Z Accepted publickey for key from 127.0.0.1
1970-01-01T00:01:55Z rtype keepalive@openssh.com
1970-01-01T00:02:10Z rtype keepalive@openssh.com
1970-01-01T00:02:25Z rtype keepalive@openssh.com
EOF
  for sample in pass pin-drop forward-removed probe-failed different-connection late-pin monitor-on monitor-resumed \
      session-dropped session-removed wrong-listener wrong-target wrong-kind shown sparse-beats long-gap sshd-closed extra-login \
      duplicate-beat bad-seconds bad-sleep missing-monitor malformed-state slept; do
    local host=c monitor=off probe=open slept=0 pin=live listen=127.0.0.1:51234 target=1 kind=local
    local duration=60
    expected=1
    cp "$tmp/beats" "$sshd"
    case "$sample" in
      pass) expected=0 ;;
      different-connection) host=other ;;
      bad-seconds) duration=foo; expected=2 ;;
      bad-sleep) slept=unknown; expected=2 ;;
      duplicate-beat) sed -n '1,2p;2,$p' "$tmp/beats" >"$sshd" ;;
      late-pin) pin=connecting ;;
      monitor-on) monitor=on ;;
      probe-failed) probe=closed ;;
      wrong-listener) listen=127.0.0.1:51345 ;;
      wrong-target) target=0 ;;
      wrong-kind) kind=remote ;;
      sparse-beats) head -n 2 "$tmp/beats" >"$sshd" ;;
      long-gap) sed '3d' "$tmp/beats" >"$sshd" ;;
      sshd-closed) echo "1970-01-01T00:02:00Z Disconnected from user key" >>"$sshd" ;;
      extra-login) head -n 1 "$tmp/beats" >>"$sshd" ;;
      slept) expected=3; slept=1; probe=closed ;;
    esac
    cat >"$app" <<EOF
ISOLATED 90.000 pid=42 session s c connected
ISOLATED 91.000 pid=42 pin c $pin
ISOLATED 92.000 pid=42 forward f $host running $kind $listen fixtureTarget=$target
ISOLATED 93.000 pid=42 monitor $monitor
EOF
    case "$sample" in
      pass|different-connection|late-pin|monitor-on|wrong-listener|wrong-target|wrong-kind)
        status=0
        app_state "$app" 51234 setup >/dev/null 2>&1 || status=$?
        if [ "$status" != "$expected" ]; then
          echo "FAIL: $sample setup expected $expected, got $status" >&2
          failures=$((failures + 1))
        fi ;;
    esac
    echo "ISOLATED 100.000 pid=42 hidden" >>"$app"
    case "$sample" in
      missing-monitor) sed -i.bak '/monitor/d' "$app" ;;
      malformed-state) echo "ISOLATED bad-time pid=42 pin c reconnecting" >>"$app" ;;
      pass) echo "ISOLATED 160.001 pid=42 shown" >>"$app" ;;
      pin-drop) echo "ISOLATED 110.000 pid=42 pin c reconnecting" >>"$app"
                echo "ISOLATED 111.000 pid=42 pin c live" >>"$app" ;;
      forward-removed) echo "ISOLATED 110.000 pid=42 forward f c removed" >>"$app" ;;
      late-pin) echo "ISOLATED 100.000 pid=42 pin c live" >>"$app" ;;
      monitor-resumed) echo "ISOLATED 110.000 pid=42 monitor on" >>"$app" ;;
      session-dropped) echo "ISOLATED 110.000 pid=42 session s c disconnected" >>"$app"
                       echo "ISOLATED 111.000 pid=42 session s c connected" >>"$app" ;;
      session-removed) echo "ISOLATED 110.000 pid=42 session s c removed" >>"$app" ;;
      shown) echo "ISOLATED 110.000 pid=42 shown" >>"$app" ;;
    esac
    status=0
    output=$(judge "$app" "$sshd" 100.000 "$duration" 51234 "$probe" "$slept" 2>&1) || status=$?
    if [ "$status" != "$expected" ] || { [ "$expected" = 0 ] && [ "$output" != "keepalives=3 max_gap=15.0 pin=live forward=open monitor=off" ]; }; then
      echo "FAIL: $sample expected $expected, got $status ($output)" >&2
      failures=$((failures + 1))
    fi
  done
  local log="$tmp/live.log" pid=42 port=51234 hidden=100.000 seconds=60 power=AC-Power ROKAN_E2E_CONTAINER=fixture
  docker() {
    [[ "$*" == "logs -t fixture" ]] || return 2
    echo capture >>"$tmp/trace"
    if [ "$sample" = late-removal ]; then echo "ISOLATED 160.001 pid=42 forward f c removed" >>"$log"; fi
    cat "$tmp/beats"
  }
  lsof() {
    echo owner >>"$tmp/trace"
    [[ "$*" == "-nP -a -p 42 -i4TCP@127.0.0.1:51234 -sTCP:LISTEN -t" ]] || return 1
    case "$sample" in
      no-listener) return 1 ;;
      wrong-owner) echo 43 ;;
      *) echo 42 ;;
    esac
  }
  probe_forward() {
    echo probe >>"$tmp/trace"
    [[ "$1" = 51234 && "$sample" != no-banner ]]
  }
  kill() {
    [[ "$*" == "-0 42" && "$sample" != app-exited ]]
  }
  for sample in pass window-drop late-removal no-listener wrong-owner no-banner app-exited slept; do
    cat >"$log" <<EOF
ISOLATED 90.000 pid=42 session s c connected
ISOLATED 91.000 pid=42 pin c live
ISOLATED 92.000 pid=42 forward f c running local 127.0.0.1:51234 fixtureTarget=1
ISOLATED 93.000 pid=42 monitor off
ISOLATED 100.000 pid=42 hidden
EOF
    : >"$tmp/trace"
    local trace="capture owner probe"
    expected=1
    slept=0
    case "$sample" in
      pass) expected=0 ;;
      window-drop) echo "ISOLATED 120.000 pid=42 pin c reconnecting" >>"$log"
                   echo "ISOLATED 121.000 pid=42 pin c live" >>"$log"; trace=capture ;;
      late-removal) trace=capture ;;
      no-listener|wrong-owner) trace="capture owner" ;;
      slept) slept=1; expected=3; trace="" ;;
    esac
    status=0
    output=$(finish_measurement 2>"$tmp/diagnostic") || status=$?
    local perf="PERF hidden-keepalive seconds=60 keepalives=3 max_gap=15.0 pin=live forward=open monitor=off power=AC-Power slept=0"
    if [ "$status" != "$expected" ] || [ "$(paste -sd ' ' "$tmp/trace")" != "$trace" ] ||
       { [ "$expected" = 0 ] && [ "$output" != "$perf" ]; } ||
       { [ "$expected" != 0 ] && { [ -n "$output" ] || [ ! -s "$tmp/diagnostic" ]; }; }; then
      echo "FAIL: live $sample returned $status, calls [$(paste -sd ' ' "$tmp/trace")], stdout [$output]" >&2
      failures=$((failures + 1))
    fi
  done
  [ "$failures" = 0 ] || return 1
  echo "hidden-keepalive selftest passed"
)

if [ "${1:-}" = --selftest ]; then
  selftest
  exit
fi
cd "$(dirname "$0")/.."
seconds=${1:-300}
wait=300
if [ "$#" -gt 1 ] || ! [[ "$seconds" =~ ^[1-9][0-9]*$ ]]; then
  echo "usage: hidden-keepalive.sh [<positive integer seconds>]" >&2
  exit 2
fi
for name in ROKAN_E2E_PORT ROKAN_E2E_HOST_KEY ROKAN_E2E_USER_KEY ROKAN_E2E_CONTAINER; do
  if [ -z "${!name:-}" ]; then
    echo "$name is not set; run scripts/e2e.sh --run apple/scripts/hidden-keepalive.sh" >&2
    exit 2
  fi
done

DD="${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}"
app="$DD/Build/Products/Debug/Rokan.app"
scripts/gen.sh >/dev/null
xcodebuild -project Rokan.xcodeproj -scheme Rokan -configuration Debug -destination "platform=macOS,arch=$(uname -m)" \
  -derivedDataPath "$DD" -quiet build
if ! grep -qF -- -RokanIsolated <<<"$(find "$app/Contents/MacOS" -type f -exec strings -a {} +)"; then
  echo "FAIL: $app has no -RokanIsolated entry; it would start on the real data directory" >&2
  exit 1
fi

tmp=$(mktemp -d)
cleanup() {
  local status=$?
  pkill -f -- "-RokanIsolated $tmp" || true
  if (( status == 0 )); then
    rm -rf "$tmp"
  else
    echo "Keepalive diagnostics retained in $tmp" >&2
  fi
}
trap cleanup EXIT
mkdir -p "$tmp/home/.ssh"
cat >"$tmp/home/.ssh/config" <<EOF
Host rokan-keepalive
  HostName 127.0.0.1
  Port $ROKAN_E2E_PORT
  User key
  IdentityFile $ROKAN_E2E_USER_KEY
  IdentitiesOnly yes
EOF
echo "[127.0.0.1]:$ROKAN_E2E_PORT $ROKAN_E2E_HOST_KEY" >"$tmp/home/.ssh/known_hosts"
log="$tmp/app.log"
touch "$log"
open -n --stdout "$log" --stderr "$tmp/app.err" "$app" --args -RokanIsolated "$tmp"

await() {
  local deadline=$((SECONDS + $1)) line
  until line=$(tail -n "+$2" "$log" | grep -m1 -E "$3"); do
    [ "$SECONDS" -lt "$deadline" ] || return 1
    sleep 0.5
  done
  echo "$line"
}
if ! started=$(await 30 1 '^ISOLATED [0-9.]+ pid=[0-9]+ started$'); then
  echo "FAIL: the app did not report its start within 30 s" >&2
  exit 1
fi
pid=$(sed -E 's/.* pid=([0-9]+) .*/\1/' <<<"$started")
port=$(perl -MIO::Socket::INET -e '
  my $s = IO::Socket::INET->new(LocalAddr => "127.0.0.1", LocalPort => 0, Listen => 1) or die "loopback port: $!";
  print $s->sockport;
')
cat <<EOF
The app is running on a temporary directory (process $pid). In it:
  1. Finish the welcome page.
  2. Import > SSH Config > Read; select rokan-keepalive and its test key, then import.
  3. Double-click rokan-keepalive and wait for the terminal.
  4. Pin rokan-keepalive from the host actions. Check its status in Settings > Menu Bar.
  5. In Forwards, create and start a Local forward for rokan-keepalive:
     listen on 127.0.0.1:$port and target 127.0.0.1:22 (inside the jump container).
  6. In Settings, turn resource monitoring off. Leave the app visible until prompted.
EOF
deadline=$((SECONDS + wait))
while :; do
  from=$(($(wc -l <"$log") + 1))
  if app_state <(grep -E "^ISOLATED [^ ]+ pid=$pid " "$log") "$port" setup 2>"$tmp/setup.err"; then break; fi
  if [ "$SECONDS" -ge "$deadline" ]; then
    cat "$tmp/setup.err" >&2
    exit 1
  fi
  sleep 0.5
done
echo "Ready. Press Command-H in Rokan. Check that it hides, then leave the machine awake and idle for $seconds s."
if ! hidden=$(await "$wait" "$from" "^ISOLATED [0-9.]+ pid=$pid hidden$"); then
  echo "FAIL: the app was not hidden within $wait s" >&2
  exit 1
fi
hidden=$(awk '{ print $2 }' <<<"$hidden")
sleep "$seconds"

stamp() {
  date -r "${1%.*}" '+%Y-%m-%d %H:%M:%S'
}
slept=$(pmset -g log | awk -v a="$(stamp "$hidden")" -v b="$(stamp "$((${hidden%.*} + seconds))")" \
  '$4 == "Sleep" && ($1 " " $2) >= a && ($1 " " $2) <= b { found = 1 } END { print found + 0 }') || exit 2
power=$(pmset -g batt | sed -nE "1s/.*'(.*)'.*/\\1/p" | tr ' ' '-') || exit 2
finish_measurement
cat <<EOF
Manual checks after the timed window:
  [ ] Show Rokan. Verify the original terminal responds, the pin is live in Settings > Menu Bar,
      and the forward is running in Forwards.
  [ ] Lock the Mac, then unlock it. Check the same session, pin and forward again.
  [ ] Put the Mac to sleep, wake it, and verify the session, pin and forward recover.
EOF
if [ -t 0 ]; then read -r -p "Press Return after the manual checks to close the isolated app. " _ || true; fi
