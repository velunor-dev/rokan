#!/usr/bin/env bash
# All links live in the offline container. Restarts share one example process
# because the connection budget belongs to the process. Check JSON on the host.
# Let IPv6 link-local duplicate address detection finish before measuring.
# The ping cases run the prober of the latency monitor: it sends an echo every
# 5 s, so many copies of one target give enough of them.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/build-agent.sh --env
triple=x86_64-unknown-linux-musl
cargo build --release -p rokan-probe --example route --example ping --target "$triple"
examples="${CARGO_TARGET_DIR:-target}/$triple/release/examples"
run_linux() {
    docker run -i --rm --name rokan-route-linux --platform linux/amd64 --pull=never --privileged \
        --network none --entrypoint bash rokan-plugin-test:arch -euo pipefail -c '
tar -xf - -C /
ns() { ip netns exec "$case-$1" "${@:2}"; }
link() {
    local n=$1 left=$2 right=$3
    ip link add out netns "$case-$left" type veth peer name in netns "$case-$right"
    for side in "$left out 1" "$right in 2"; do
        read -r node dev host <<<"$side"
        ns "$node" ip link set "$dev" up
        ns "$node" ip addr add "10.0.$n.$host/24" dev "$dev"
        ns "$node" ip -6 addr add "2001:db8:$n::$host/64" dev "$dev" nodad
    done
}
via() {
    ns "$1" ip route add default via "10.0.$2.$3"
    ns "$1" ip -6 route add default via "2001:db8:$2::$3"
}
setup() {
    for node in a r1 r2 b; do
        ip netns add "$case-$node"
        ns "$node" ip link set lo up
        ns "$node" sysctl -q -w net.ipv6.conf.all.disable_ipv6=0 net.ipv6.conf.default.disable_ipv6=0
    done
    for node in r1 r2; do ns "$node" sysctl -q -w net.ipv4.ip_forward=1 net.ipv6.conf.all.forwarding=1; done
    link 1 a r1
    link 2 r1 r2
    link 3 r2 b
    via a 1 2
    via r1 2 2
    via r2 2 1
    via b 3 1
}
probe() { ns a /route "$@" >"/tmp/$case"; }
ping() { ns a /ping "$@" >"/tmp/$case"; }
run_case() {
    local dest=10.0.3.2
    if [[ $case == v6* ]]; then
        dest=2001:db8:3::2
        sleep 2
    fi
    case "$case" in
        *open|restart)
            local seconds=4
            if [[ $case == restart ]]; then seconds=23; fi
            ns b /route listen 8080 "$seconds" >"/tmp/$case-count" &
            listener=$!
            sleep .25
            if [[ $case == restart ]]; then
                probe "$dest" --tcp 8080 --seconds 2 --runs 10
            else
                probe "$dest" --tcp 8080 --seconds 3
            fi
            wait "$listener"
            (( $(cat "/tmp/$case-count") > 0 )) ;;
        *closed) probe "$dest" --tcp 8081 --seconds 3 ;;
        delay*)
            ns r2 tc qdisc add dev out root netem delay 50ms loss 20%
            if [[ $case == delay-tcp ]]; then
                probe "$dest" --tcp 8081 --seconds 30
            else
                probe "$dest" --seconds 30
            fi ;;
        blocked)
            ns r2 ip route add unreachable "$dest/32"
            probe "$dest" --seconds 3 ;;
        *firewall)
            for tables in iptables ip6tables; do ns r2 "$tables" -A FORWARD -j REJECT; done
            probe "$dest" --tcp 8080 --seconds 3 ;;
        ping-delay)
            ns r2 tc qdisc add dev out root netem delay 50ms loss 20%
            ping 30 32 "$dest" ;;
        ping-down)
            ping 30 1 "$dest" &
            local pinger=$!
            sleep 9
            ns r2 ip link set out down
            sleep 10
            ns r2 ip link set out up
            wait "$pinger" ;;
        ping-both)
            sleep 2
            ns b /route listen 8080 28 >/dev/null &
            ping 27 2 "$dest" 2001:db8:3::2 "$dest:8080" "[2001:db8:3::2]:8081" ;;
        *) probe "$dest" --seconds 3 ;;
    esac
}
cases=(delay-icmp delay-tcp restart blocked v4-firewall v6-firewall v4-icmp v6-icmp v4-open v6-open v4-closed v6-closed ping-delay ping-down ping-both)
pids=()
for case in "${cases[@]}"; do
    setup
    run_case &
    pids+=("$!")
done
for pid in "${pids[@]}"; do wait "$pid"; done
for case in "${cases[@]}" restart-count; do printf "%s " "$case"; cat "/tmp/$case"; done
' < <(COPYFILE_DISABLE=1 tar --no-xattrs -C "$examples" -cf - route ping)
}
results=$(run_linux)
while read -r name report; do
    case "$name" in
        v4-firewall) check='.end=="blocked" and [.hops[].addresses | map(.[0])]==[["10.0.1.2"],["10.0.2.2"],["10.0.2.2"]]' ;;
        v6-firewall) check='.end=="blocked" and [.hops[].addresses | map(.[0])]==[["2001:db8:1::2"],["2001:db8:2::2"],["2001:db8:2::2"]]' ;;
        v4-closed) check='.end=="refused" and [.hops[].addresses | map(.[0])]==[["10.0.1.2"],["10.0.2.2"],["10.0.3.2"]]' ;;
        v6-closed) check='.end=="refused" and [.hops[].addresses | map(.[0])]==[["2001:db8:1::2"],["2001:db8:2::2"],["2001:db8:3::2"]]' ;;
        v4-*) check='.end=="reached" and [.hops[].addresses | map(.[0])]==[["10.0.1.2"],["10.0.2.2"],["10.0.3.2"]]' ;;
        v6-*) check='.end=="reached" and [.hops[].addresses | map(.[0])]==[["2001:db8:1::2"],["2001:db8:2::2"],["2001:db8:3::2"]]' ;;
        delay-icmp) check='.end=="reached" and .hops[0].lost==0 and (.hops[2] | .average>=50000 and .average<=80000 and .lost>0 and .lost<=.received)' ;;
        delay-tcp) check='.end=="refused" and (.hops[2].max | type=="number" and .<1000000)' ;;
        blocked) check='.end=="blocked" and (.hops|length)==2' ;;
        restart) check='.target=="10.0.3.2"' ;;
        restart-count) check='.>0 and .<=16' ;;
        ping-delay) check='.[0] | (.order | test("L") and (test("F")|not) and ([scan("R")]|length)>([scan("L")]|length)) and .average>=50000 and .average<=80000' ;;
        ping-down) check='.[0].order | test("^R+L+R+$")' ;;
        ping-both) check='length==4 and all(.[]; (.order | test("^RR+$")) and .max<1000000)' ;;
        *) exit 1 ;;
    esac
    jq -e "$check" <<<"$report" >/dev/null || { echo "$name failed: $report" >&2; exit 1; }
    echo "$name passed: $(jq -c 'if type=="number" then . elif type=="array" then map([.order, .average, .max]) else [.end, (.hops|length), .hops[-1].average, .hops[-1].max, .hops[-1].lost, .hops[-1].received] end' <<<"$report")"
done <<<"$results"
