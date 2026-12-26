#!/usr/bin/env bash
# Run the tunnel (crates/tunnel, crates/agent/src/manage/tunnel.rs) on Linux, with local images only, never pulled:
#   unit     the crate's own tests, which mostly run on macOS otherwise
#   links    two network namespaces joined by a veth pair: transfers in both directions over both transports and both IP
#            versions, a link that is down for 20 s, UDP with 5 % loss
#   hosts    two Debian hosts with systemd: the agent's requests, an agent that is replaced during a download, removal
#   measure  throughput and CPU time against plain TCP over the same veth pair
#   wireguard  two hosts as above with the real wg-quick and nft: only the port in the rule is reached, a change does not
#            interrupt a transfer, an interface taken down by hand comes back, and the tunnel outlives the agent
#   arch     the agent installs the tools of WireGuard with the real pacman and offers a key then
# Name some of them to run only those. By hand, not a step of check.sh. `wireguard` runs only when it is named, as it
# needs an image of its own: the one of `hosts` with wireguard-tools, nftables and iproute2, called
# rokan-plugin-test:wireguard or whatever WIREGUARD_IMAGE says. It uses the kernel of the Docker host.
# `arch` runs only when it is named too, as it needs the network. The agent refuses to install a package while upgrades
# of the system are pending, so pacman gets the archive of the day the image was made. pacman runs under emulation, where
# its sandbox does not work. systemd does not run at all, so the directory by which the agent knows it is made by hand.
#
# The containers have the architecture of the Docker host. The Arch image exists for amd64 only and brings ip and tc;
# the static binaries run in it without emulation, so the figures are those of the machine. netem sits on both ends of
# the veth pair, half of the delay on each and the loss on each. Impaired links carry packets of one MTU, as
# netem would otherwise delay and lose the 64 KB pieces that a veth pair passes on whole. CPU time is that of the whole
# container, both ends and the program that sends and receives included, and of the two tunnel processes alone.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/build-agent.sh --env
arch=$(docker info --format '{{.Architecture}}')
triple=$arch-unknown-linux-musl
name=rokan-tunnel-tests-$$
target=${CARGO_TARGET_DIR:-target}
tmp=$(mktemp -d)
cleanup() {
    docker rm -fv "$name-links" "$name-a" "$name-b" >/dev/null 2>&1 || true
    docker network rm "$name" >/dev/null 2>&1 || true
    rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

parts=("$@")
(( $# )) || parts=(unit links hosts measure)
cargo build -p rokan-agent --profile agent --target "$triple"
cargo build -p rokan-tunnel --release --example traffic --target "$triple"
agent=$target/$triple/agent/rokan-agent
traffic=$target/$triple/release/examples/traffic

unit() {
    local test
    test=$(cargo test -p rokan-tunnel --lib --release --target "$triple" --no-run --message-format=json-render-diagnostics |
        jq -r 'select(.executable and .profile.test) | .executable')
    docker run -d --rm --name "$name-a" --pull=never --network none --init debian:13-slim sleep infinity >/dev/null
    docker cp -q "$test" "$name-a:/test"
    docker exec "$name-a" /test -q
    docker rm -fv "$name-a" >/dev/null
}

# In the container: a dials b. Rule 1 enters at a, rule 2 at b, rule 3 is UDP; each leads to `traffic serve` on 7000.
prelude=$(cat <<'LINKS'
set -euo pipefail
cd /
on() { ip netns exec "$1" "${@:2}"; }
fail() { echo "failed: $*" >&2; cat /a/log /b/log >&2; exit 1; }
links() {
    for n in a b; do
        ip netns add $n
        on $n ip link set lo up
        on $n sysctl -q -w net.ipv6.conf.all.disable_ipv6=0 net.ipv6.conf.all.keep_addr_on_down=1 net.ipv6.conf.default.keep_addr_on_down=1
        mkdir /$n
        /traffic key /$n >/$n/public
    done
    ip link add veth netns a type veth peer name veth netns b
    for side in "a 1" "b 2"; do
        read -r n host <<<"$side"
        on $n ip link set veth up
        on $n ip addr add 10.0.0.$host/24 dev veth
        on $n ip -6 addr add 2001:db8::$host/64 dev veth nodad
        on $n /traffic serve '[::]:7000' &
    done
}
impair() {
    for n in a b; do
        on $n tc qdisc del dev veth root 2>/dev/null || :
        if (( $# )); then
            on $n ip link set veth gso_max_segs 1
            on $n tc qdisc add dev veth root netem limit 100000 "$@"
        else
            on $n ip link set veth gso_max_segs 65535
        fi
    done
}
tunnel() {
    local transport=$1 dial=$2 udp='' back=''
    for n in a b; do
        if [[ -e /$n/pid ]]; then
            kill "$(cat /$n/pid)"
            wait "$(cat /$n/pid)"
        fi
    done
    if [[ $transport == quic ]]; then
        udp=',{"id":3,"protocol":"udp","side":{"entry":{"port":9003,"source":null}}}'
        back=',{"id":3,"protocol":"udp","side":{"exit":{"address":null,"port":7000}}}'
    fi
    printf '{"listen":null,"peers":[{"key":"%s","dial":"%s","transport":"%s","rules":[%s,%s%s]}]}' "$(cat /b/public)" "$dial" "$transport" \
        '{"id":1,"protocol":"tcp","side":{"entry":{"port":9001,"source":null}}}' \
        '{"id":2,"protocol":"tcp","side":{"exit":{"address":null,"port":7000}}}' "$udp" >/a/config.json
    printf '{"listen":9443,"peers":[{"key":"%s","dial":null,"transport":"%s","rules":[%s,%s%s]}]}' "$(cat /a/public)" "$transport" \
        '{"id":1,"protocol":"tcp","side":{"exit":{"address":null,"port":7000}}}' \
        '{"id":2,"protocol":"tcp","side":{"entry":{"port":9002,"source":null}}}' "$back" >/b/config.json
    for n in b a; do
        (exec ip netns exec $n /rokan-agent tunnel /$n >>/$n/log 2>&1 </dev/null) &
        echo $! >/$n/pid
    done
    for try in $(seq 100); do
        if on a timeout 5 /traffic pull 127.0.0.1:9001 1 2>/dev/null; then return; fi
        sleep .1
    done
    fail "$transport over $dial does not come up"
}
LINKS
)

links() {
    docker run -d --rm --name "$name-links" --platform linux/amd64 --pull=never --privileged --network none --init \
        --entrypoint sleep rokan-plugin-test:arch infinity >/dev/null
    docker cp -q "$agent" "$name-links:/rokan-agent"
    docker cp -q "$traffic" "$name-links:/traffic"
    { printf '%s\n' "$prelude"; cat; } | docker exec -i "$name-links" bash
    docker rm -fv "$name-links" >/dev/null
}

functions() {
    links <<'LINKS'
links
size=$((200 << 20))
for transport in tcp quic; do
    for dial in 10.0.0.2:9443 '[2001:db8::2]:9443'; do
        tunnel $transport "$dial"
        for way in "a 127.0.0.1:9001" "b [::1]:9002"; do
            read -r n entry <<<"$way"
            for command in pull push; do on $n /traffic $command "$entry" $size || fail "$transport $dial $way $command"; done
        done
        echo "ok: $transport to $dial, 200 MB four ways"
    done

    tunnel $transport 10.0.0.2:9443
    impair delay 10ms rate 100mbit
    on a /traffic pull 127.0.0.1:9001 $size &
    transfer=$!
    sleep 3
    on b ip link set veth down
    sleep 20
    kill -0 $transfer || fail "$transport: the transfer ended before the link was back"
    on b ip link set veth up
    begun=$SECONDS
    until on a timeout 2 /traffic pull 127.0.0.1:9001 1000 2>/dev/null; do
        (( SECONDS - begun <= 35 )) || fail "$transport: no new connection 35 s after the outage"
    done
    echo "ok: $transport, new connections $((SECONDS - begun)) s after an outage of 20 s"
    if wait $transfer; then echo "ok: $transport, the transfer went on after the outage"; else echo "note: $transport, the transfer broke"; fi
    impair
done

for address in 127.0.0.1 127.0.0.2 '[::1]'; do
    got=$(on a /traffic echo "$address:9003" 200 1200)
    (( got == 200 )) || fail "UDP to $address: $got of 200"
done
impair delay 5ms loss 5%
for case in "1200 1000 850" "9000 500 175"; do
    read -r bytes packets least <<<"$case"
    got=$(on a /traffic echo 127.0.0.1:9003 $packets $bytes)
    (( got >= least && got < packets )) || fail "UDP packets of $bytes bytes: $got of $packets"
    echo "ok: UDP with 5 % loss each way, $got of $packets packets of $bytes bytes"
done
LINKS
}

measure() {
    links <<'LINKS'
links
ticks() { local sum=0 stat; for n in a b; do stat=($(cut -d' ' -f14,15 /proc/$(cat /$n/pid)/stat)); sum=$((sum + stat[0] + stat[1])); done; echo $sum; }
usage() { sed -n 's/^usage_usec //p' /sys/fs/cgroup/cpu.stat; }
row() {
    local link=$1 path=$2 address=$3 seconds=$4 cpu process result
    on a /traffic measure "$address" 3 >/dev/null
    cpu=$(usage) process=$(ticks)
    result=$(on a /traffic measure "$address" "$seconds")
    read -r bytes took <<<"$result"
    awk -v link="$link" -v path="$path" -v bytes="$bytes" -v took="$took" -v cpu="$(($(usage) - cpu))" -v process="$(($(ticks) - process))" \
        'BEGIN { gb = bytes / 1e9; printf "| %s | %s | %.1f | %.2f | %.2f |\n", link, path, bytes / took / 1e6, cpu / 1e6 / gb, process / 100 / gb }'
}
echo "| link | path | MB/s | CPU s/GB, all | CPU s/GB, tunnel |"
echo "|---|---|---|---|---|"
while IFS=, read -r title seconds impairment; do
    impair $impairment
    tunnel tcp 10.0.0.2:9443
    row "$title" direct 10.0.0.2:7000 $seconds
    row "$title" "TCP transport" 127.0.0.1:9001 $seconds
    tunnel quic 10.0.0.2:9443
    row "$title" "QUIC transport" 127.0.0.1:9001 $seconds
done <<'CASES'
no impairment,10,
100 ms,20,delay 50ms
100 ms and 1 % loss,30,delay 50ms loss 1%
CASES
LINKS
}

request() { # request <host> <name> [<json>]: the data of the reply
    local body=${3-} reply
    reply=$(printf '%s %s\n%s' "$2" "${#body}" "$body" | docker exec -i "$name-$1" /opt/rokan-agent/bin/rokan-agent connect | tail -n +2)
    jq -c 'if has("error") then error("\(.)") else .data end' <<<"$reply"
}

agent_up() { # agent_up <host>: installs and starts the agent
    docker cp -q "$agent" "$name-$1:/opt/rokan-agent/bin/rokan-agent"
    docker cp -q "$tmp/rokan-agent.service" "$name-$1:/etc/systemd/system/rokan-agent.service"
    docker exec "$name-$1" sh -ec 'chown root:root /opt/rokan-agent/bin/rokan-agent /etc/systemd/system/rokan-agent.service
        systemctl daemon-reload; systemctl enable --now rokan-agent 2>/dev/null
        for i in $(seq 100); do /opt/rokan-agent/bin/rokan-agent status >/dev/null 2>&1 && exit 0; sleep .05; done; exit 1'
}

directories='d=/opt/rokan-agent; install -d -m 755 "$d" "$d/bin"; install -d -m 700 "$d/data"; install -m 644 /dev/null "$d/users"'

two_hosts() { # two_hosts <image>: a and b with systemd, the agent and `traffic`
    docker rm -fv "$name-a" "$name-b" >/dev/null 2>&1 || true
    docker network rm "$name" >/dev/null 2>&1 || true
    docker network create --internal "$name" >/dev/null
    sed -n "/<<'UNIT'/,/^UNIT\$/p" crates/core/src/ssh/agent_install.sh | sed '1d;$d' >"$tmp/rokan-agent.service"
    sed -e 's/@TOKEN@/test/' -e 's/^@TRUST@$/trusted_agent() { return 0; }/' crates/core/src/ssh/agent_uninstall.sh >"$tmp/uninstall.sh"
    local host
    for host in a b; do
        docker run -d --rm --name "$name-$host" --network "$name" --pull=never --privileged --cgroupns=host --tmpfs /run --tmpfs /tmp \
            "$1" >/dev/null
        docker exec "$name-$host" sh -ec 'for i in $(seq 100); do [ -d /run/systemd/system ] && systemctl list-units >/dev/null 2>&1 && break; sleep .1; done
            '"$directories"
        docker cp -q "$traffic" "$name-$host:/usr/local/bin/traffic"
        agent_up "$host"
    done
}

hosts() {
    two_hosts rokan-plugin-test:13
    local host offer_a offer_b dial
    offer_b=$(request b manage.tunnel_prepare '{"peer":null}')
    offer_a=$(request a manage.tunnel_prepare "{\"peer\":\"$name-b\"}")
    jq -e '.resolved and .egress' <<<"$offer_a" >/dev/null
    dial=$(jq -r .resolved <<<"$offer_a"):$(jq .port <<<"$offer_b")
    docker exec -d "$name-b" traffic serve 127.0.0.1:7000
    request b manage.tunnel_apply "$(jq -c '{revision: 0, peer: {key, host: null, name: "a", dial: null, kind: {direct: {transport: "quic"}}, rules: [
        {id: 1, protocol: "tcp", side: {exit: {address: null, port: 7000}}, opened: false, service: null}]}}' <<<"$offer_a")" >/dev/null
    request a manage.tunnel_apply "$(jq -c --arg dial "$dial" '{revision: 0, peer: {key, host: null, name: "b", dial: $dial, kind: {direct: {transport: "quic"}}, rules: [
        {id: 1, protocol: "tcp", side: {entry: {port: 443, source: null}}, opened: false, service: {address: null, port: 7000, name: "traffic"}}]}}' <<<"$offer_b")" >/dev/null
    local try
    for try in $(seq 50); do
        if docker exec "$name-a" timeout 5 traffic pull 127.0.0.1:443 1000 2>/dev/null; then break; fi
        (( try < 50 ))
        sleep .1
    done
    if docker exec "$name-a" traffic pull "$name-b:7000" 1 2>/dev/null; then echo "failed: the service listens beyond 127.0.0.1" >&2; exit 1; fi
    docker exec "$name-b" traffic pull "$name-a:443" 1000000
    request a manage.tunnel_list | jq -e '.tunnels[0].status | .link == "up" and .down == null and .rules[0].received > 1000000' >/dev/null
    echo "ok: a service on 127.0.0.1 answers through the entry port of the other host"

    docker exec "$name-a" sh -ec '
        pid=$(systemctl show -P MainPID rokan-tunnel)
        [ "$(stat -c %u /proc/$pid)" != 0 ]
        [ "$(sed -n "s/^CapEff:\t//p" /proc/$pid/status)" = 0000000000000400 ]
        [ "$(stat -c %a /var/lib/private/rokan-tunnel /var/lib/private/rokan-tunnel/key | tr "\n" " ")" = "700 600 " ]
        [ "$(stat -c %a /opt/rokan-agent/data/tunnels/key)" = 600 ]'
    echo "ok: the process has a user of its own and one capability"

    local before after
    before=$(docker exec "$name-a" systemctl show -P MainPID rokan-tunnel)
    docker exec "$name-b" traffic pull "$name-a:443" $((200 << 20)) 20 &
    local download=$!
    sleep 2
    for host in a b; do
        docker cp -q "$agent" "$name-$host:/opt/rokan-agent/bin/new"
        docker exec "$name-$host" sh -ec 'cd /opt/rokan-agent/bin; chown root:root new; mv new rokan-agent; systemctl restart rokan-agent
            for i in $(seq 100); do ./rokan-agent status >/dev/null 2>&1 && exit 0; sleep .05; done; exit 1'
    done
    kill -0 "$download"
    wait "$download"
    after=$(docker exec "$name-a" systemctl show -P MainPID rokan-tunnel)
    [[ $before == "$after" ]]
    echo "ok: a download goes on while the agents are replaced"

    docker exec "$name-a" systemctl kill -s KILL rokan-tunnel
    for try in $(seq 60); do
        if docker exec "$name-b" timeout 5 traffic pull "$name-a:443" 1000 2>/dev/null; then break; fi
        (( try < 60 ))
        sleep .5
    done
    echo "ok: the tunnel is back after its process was killed"

    local revision
    revision=$(request a manage.tunnel_list | jq .revision)
    request a manage.tunnel_remove "$(jq -c --argjson revision "$revision" '{$revision, key, rule: null}' <<<"$offer_b")" | jq -e '.tunnels == []' >/dev/null
    docker exec "$name-a" sh -ec '[ ! -e /etc/systemd/system/rokan-tunnel.service ]; ! pgrep -f "rokan-agent tunnel" 2>/dev/null; ! systemctl is-active -q rokan-tunnel'
    if docker exec "$name-a" traffic pull 127.0.0.1:443 1 2>/dev/null; then echo "failed: the entry port is still open" >&2; exit 1; fi
    for host in a b; do
        docker exec -i "$name-$host" sh <"$tmp/uninstall.sh" 2>/dev/null | grep -qx 'rokan-agent test uninstall ok'
        docker exec "$name-$host" sh -ec '
            for path in /etc/systemd/system/rokan-tunnel.service /etc/systemd/system/multi-user.target.wants/rokan-tunnel.service \
                /var/lib/rokan-tunnel /var/lib/private/rokan-tunnel /run/rokan-tunnel /run/private/rokan-tunnel /opt/rokan-agent; do
                if [ -e "$path" ] || [ -L "$path" ]; then echo "left behind: $path" >&2; exit 1; fi
            done
            for exe in /proc/[0-9]*/exe; do
                case $(readlink "$exe" || :) in *rokan-agent*) echo "still running: $exe" >&2; exit 1 ;; esac
            done'
    done
    echo "ok: nothing is left after the removal"
}

wireguard() {
    two_hosts "${WIREGUARD_IMAGE:-rokan-plugin-test:wireguard}"
    local host offer_a offer_b dial try
    on() { docker exec "$name-$1" "${@:2}"; }
    revision() { request "$1" manage.tunnel_list | jq .revision; }
    apply() { # apply <host> <own address> <peer>
        request "$1" manage.tunnel_apply "$(jq -c --argjson revision "$(revision "$1")" --arg address "$2" '{$revision, $address, peer: .}' <<<"$3")" >/dev/null
    }
    peer() { # peer <key> <WireGuard key> <address> <dial or null> <rules>
        jq -cn --arg key "$1" --arg wg "$2" --arg address "$3" --argjson dial "$4" --argjson rules "$5" \
            '{$key, host: null, name: "peer", $dial, kind: {wire_guard: {key: $wg, $address}}, opened: null, $rules}'
    }
    reaches() { # reaches <port>
        local try
        for try in $(seq 50); do
            if on a timeout 5 traffic pull "10.86.0.2:$1" 1000 2>/dev/null; then return; fi
            sleep .2
        done
        echo "failed: 10.86.0.2:$1 does not answer" >&2
        exit 1
    }
    offer_b=$(request b manage.tunnel_prepare '{"peer":null}')
    offer_a=$(request a manage.tunnel_prepare "{\"peer\":\"$name-b\"}")
    for host in "$offer_a" "$offer_b"; do jq -e '.wireguard | .support == "ready" and .port and .key' <<<"$host" >/dev/null; done
    dial=$(jq -r .resolved <<<"$offer_a"):$(jq .wireguard.port <<<"$offer_b")
    docker exec -d "$name-b" traffic serve 0.0.0.0:7000
    docker exec -d "$name-b" traffic serve 0.0.0.0:7001
    local at_b at_a
    at_b=$(peer "$(jq -r .key <<<"$offer_a")" "$(jq -r .wireguard.key <<<"$offer_a")" 10.86.0.1 null \
        '[{"id":1,"protocol":"tcp","side":{"exit":{"address":null,"port":7000}},"opened":false,"service":null}]')
    at_a=$(peer "$(jq -r .key <<<"$offer_b")" "$(jq -r .wireguard.key <<<"$offer_b")" 10.86.0.2 "\"$dial\"" \
        '[{"id":1,"protocol":"tcp","side":{"entry":{"port":443,"source":null}},"opened":false,"service":null}]')
    apply b 10.86.0.2 "$at_b"
    apply a 10.86.0.1 "$at_a"
    reaches 7000
    request a manage.tunnel_list | jq -e '.wireguard.up and (.tunnels[0].status | .link == "up" and .rtt and .handshake and .traffic.received > 1000)' >/dev/null
    on a traffic pull "$name-b:7001" 1
    if on a timeout 5 traffic pull 10.86.0.2:7001 1 2>/dev/null; then echo "failed: a port without a rule answers" >&2; exit 1; fi
    docker exec -d "$name-a" traffic serve 0.0.0.0:7001
    for try in $(seq 50); do if on a traffic pull 127.0.0.1:7001 1 2>/dev/null; then break; fi; (( try < 50 )); sleep .1; done
    on a traffic pull 10.86.0.1:7001 1
    if on b timeout 5 traffic pull 10.86.0.1:7001 1 2>/dev/null; then echo "failed: the entry answers its peer" >&2; exit 1; fi
    echo "ok: the peer reaches the port in the rule and no other"

    local before after third download
    session() { # the interface, and address and last handshake of a as b sees them
        on b sh -c 'cat /sys/class/net/rokan0/ifindex; wg show rokan0 endpoints; wg show rokan0 latest-handshakes' |
            grep -e '^[0-9]*$' -e "^$(jq -r .wireguard.key <<<"$offer_a")"
    }
    before=$(session)
    [[ $(wc -l <<<"$before") -eq 3 && $before != *$'\t0' ]]
    on a traffic pull 10.86.0.2:7000 $((200 << 20)) 10 &
    download=$!
    sleep 2
    third=$(on b sh -c 'wg genkey | wg pubkey')
    apply b 10.86.0.2 "$(peer MCowBQYDK2VwAyEABwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc= "$third" 10.86.0.3 null '[]')"
    on b ip route get 10.86.0.3 | grep -q 'dev rokan0'
    request b manage.tunnel_remove "{\"revision\":$(revision b),\"key\":\"MCowBQYDK2VwAyEABwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=\",\"rule\":null}" >/dev/null
    after=$(session)
    [[ $before == "$after" ]]
    kill -0 "$download"
    wait "$download"
    if on b ip route show 10.86.0.3 | grep -q .; then echo "failed: the route of a removed peer is left" >&2; exit 1; fi
    echo "ok: a transfer goes on while another peer comes and goes"

    on b wg-quick down rokan0 2>/dev/null
    request b manage.tunnel_list | jq -e '.wireguard.up == false' >/dev/null
    apply b 10.86.0.2 "$at_b"
    reaches 7000
    on b rm /etc/wireguard/rokan0.conf
    request b manage.tunnel_list | jq -e '.wireguard.up == false' >/dev/null
    apply b 10.86.0.2 "$at_b"
    on b test -f /etc/wireguard/rokan0.conf
    echo "ok: an interface or a file that was taken away comes back"

    for host in a b; do docker exec -i "$name-$host" sh <"$tmp/uninstall.sh" 2>/dev/null | grep -qx 'rokan-agent test uninstall ok'; done
    reaches 7000
    on b systemctl restart wg-quick@rokan0
    reaches 7000
    if on a timeout 5 traffic pull 10.86.0.2:7001 1 2>/dev/null; then echo "failed: the rules are gone with the agent" >&2; exit 1; fi
    before=$(on b cat /sys/class/net/rokan0/ifindex)
    on b sh -ec "$directories"
    agent_up b
    request b manage.tunnel_list | jq -e --argjson offer "$offer_b" '.key == $offer.key and .wireguard.up and .wireguard.key == $offer.wireguard.key and (.tunnels | length == 1)' >/dev/null
    reaches 7000
    [[ $before == "$(on b cat /sys/class/net/rokan0/ifindex)" ]]
    echo "ok: the tunnel works without an agent, and a new agent takes it up"

    request b manage.tunnel_remove "$(jq -c --argjson revision "$(revision b)" '{$revision, key, rule: null}' <<<"$offer_a")" >/dev/null
    on b sh -ec '[ ! -e /sys/class/net/rokan0 ]; [ ! -e /etc/wireguard/rokan0.conf ]; [ ! -e /etc/wireguard/rokan0 ]
        ! systemctl is-enabled -q wg-quick@rokan0 2>/dev/null; ! nft list table inet rokan0 2>/dev/null'
    echo "ok: nothing is left after the last peer"
}

arch() {
    docker run -d --rm --name "$name-a" --platform linux/amd64 --pull=never --init --entrypoint sleep rokan-plugin-test:arch infinity >/dev/null
    docker exec "$name-a" bash -ec "$directories"'
        . /etc/os-release
        day=${VERSION_ID%%.*}
        echo "Server = https://archive.archlinux.org/repos/${day:0:4}/${day:4:2}/${day:6:2}/\$repo/os/\$arch" >/etc/pacman.d/mirrorlist
        printf "\n[options]\nDisableSandbox\n" >>/etc/pacman.conf
        pacman -Sy --noconfirm >/dev/null
        mkdir -p /run/systemd/system
        if command -v wg; then exit 1; fi'
    docker cp -q "$agent" "$name-a:/opt/rokan-agent/bin/rokan-agent"
    docker exec "$name-a" chown root:root /opt/rokan-agent/bin/rokan-agent
    docker exec -d "$name-a" /opt/rokan-agent/bin/rokan-agent run
    docker exec "$name-a" sh -ec 'for i in $(seq 100); do /opt/rokan-agent/bin/rokan-agent status >/dev/null 2>&1 && exit 0; sleep .05; done; exit 1'
    request a manage.tunnel_prepare '{"peer":null}' | jq -e '.wireguard | .support == "tools" and .port and .key == null' >/dev/null
    request a manage.package '{"package":"wire_guard","action":"install"}' >/dev/null
    local try
    for try in $(seq 120); do
        if request a manage.tunnel_prepare '{"peer":null}' 2>/dev/null | jq -e '.wireguard | .support == "ready" and .key' >/dev/null; then break; fi
        if (( try == 120 )); then
            docker exec "$name-a" tail -n 20 /var/log/pacman.log >&2
            exit 1
        fi
        sleep 1
    done
    docker exec "$name-a" pacman -Q wireguard-tools nftables iproute2
    echo "ok: the agent installs the tools on Arch"
}

for part in "${parts[@]}"; do
    case $part in
        unit | hosts | measure | wireguard | arch) "$part" ;;
        links) functions ;;
        *) echo "unknown part: $part" >&2; exit 2 ;;
    esac
done
