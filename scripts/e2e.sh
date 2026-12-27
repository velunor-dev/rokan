#!/usr/bin/env bash
# Run SSH fixtures and selected commands in disposable Docker environments. Only publish SSH on
# loopback. Reach the unpublished target through the jump host. Keep the user key temporary and
# use fresh host keys.
#
# The systemd fixtures require privileged containers. Keep real nginx isolated from the panel stubs.
# Run real firewall tests separately on fresh hosts with NET_ADMIN and NET_RAW added.
# Apple Silicon emulation cannot start Arch systemd or OpenSSH's seccomp sandbox.
# Only sshd runs in a native sidecar sharing the Arch network and agent socket.
# Drop the default route on both package fixtures before starting any tests.
# Benchmark on a volume because the container root may be overlayfs. For budget measurements
# run each prebuilt benchmark separately with --run.
# Both plugin tests use local rokan-plugin-test images only, never pulled (CONTRIBUTING.md).
# e2e_plugins_real runs offline on Debian 13 and 12. Only --run e2e_official_real uses distribution
# mirrors and the official sources of the plugins, on both Debians, Rocky 10 and emulated Arch in parallel.
# --run e2e_tunnels_real, by hand only, joins three hosts with systemd and a firewall: Debian with ufw, Rocky with
# firewalld, and Debian again. The app and the hosts find each other by the same names: here a name below .localhost is
# loopback, where the SSH ports are published, there /etc/hosts leads to the address in the network. That is one of the
# documentation, which the app takes for a public one. --run e2e_wireguard_real, by hand only too, uses the same three
# hosts and has the app install wireguard-tools on them from the mirrors of the distributions.
# --run e2e_route leaves out the systemd fixture and the panel certificates.
# ROKAN_PREBUILT=1 expects agent artifacts from the build machine.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
    echo "usage: $0 [--bench | --run <command...>]" >&2
    exit 2
}
bench=false
run=false
panel=false
route=false
firewall=false
security=false
packages=
sites=false
stats=false
issue=false
plugins=false
tunnels=false
case "${1:-}" in
    "") ;;
    --bench) bench=true ;;
    --run)
        shift
        [ "$#" -gt 0 ] || usage
        run=true
        ;;
    *) usage ;;
esac

case "$run:$#:${1:-}" in
    true:1:e2e_docker)
        set -- cargo test -p rokan-core --test e2e_docker -- --ignored e2e_docker
        ;;
    true:1:e2e_tools|true:1:e2e_cli|true:1:e2e_secrets)
        if [ "$1" != e2e_tools ]; then
            cargo build -p rokan-cli
            ROKAN_E2E_CLI="$(cd "${CARGO_TARGET_DIR:-target}/debug" && pwd)/rokan"
            export ROKAN_E2E_CLI
        fi
        set -- cargo test -p rokan-tools --test e2e_tools -- --ignored "$1"
        ;;
    *)
        if [ "${ROKAN_PREBUILT:-}" != 1 ]; then
            source scripts/build-agent.sh
        fi
        agents="$(cd "${CARGO_TARGET_DIR:-target}" && pwd)"
        export ROKAN_E2E_AGENT_X86_64="${agents}/agent/rokan-agent-linux-x86_64"
        export ROKAN_E2E_AGENT_AARCH64="${agents}/agent/rokan-agent-linux-aarch64"
        if [ "$run:$#:${1:-}" = true:1:e2e_panel ]; then
            panel=true
            set -- cargo test -p rokan-core --test e2e_agent -- --ignored e2e_panel
        elif [ "$run:$#:${1:-}" = true:1:e2e_route ]; then
            route=true
            set -- cargo test -p rokan-core --test e2e_agent -- --ignored e2e_route
        elif [ "$run:$#:${1:-}" = true:1:e2e_arch_real ] || [ "$run:$#:${1:-}" = true:1:e2e_nginx_repo_real ]; then
            packages="$1"
            set -- cargo test -p rokan-core --test e2e_agent -- --ignored "$1"
        elif [ "$run:$#:${1:-}" = true:1:e2e_security_real ]; then
            security=true
            set -- cargo test -p rokan-core --test e2e_agent -- --ignored e2e_security_real
        elif [ "$run:$#:${1:-}" = true:1:e2e_firewall_real ]; then
            firewall=true
            set -- cargo test -p rokan-core --test e2e_agent -- --ignored e2e_firewall_real
        elif [ "$run:$#:${1:-}" = true:1:e2e_issue_real ]; then
            sites=true
            issue=true
            set -- cargo test -p rokan-core --test e2e_agent -- --ignored e2e_issue_real
        elif [ "$run:$#:${1:-}" = true:1:e2e_site_stats_real ]; then
            sites=true
            stats=true
            set -- cargo test -p rokan-core --test e2e_agent -- --ignored e2e_site_stats_real
        elif [ "$run:$#:${1:-}" = true:1:e2e_sites_real ]; then
            sites=true
            set -- cargo test -p rokan-core --test e2e_agent -- --ignored e2e_sites_real
        elif [ "$run:$#:${1:-}" = true:1:e2e_tunnels_real ] || [ "$run:$#:${1:-}" = true:1:e2e_wireguard_real ]; then
            tunnels=true
            set -- cargo test -p rokan-app --features mock --test e2e_tunnels -- --ignored --nocapture "$1"
        elif [ "$run:$#:${1:-}" = true:1:e2e_plugins_real ]; then
            plugins=fixture
            set -- cargo test -p rokan-agent --test e2e_plugins -- --ignored --nocapture e2e_plugins_real
        elif [ "$run:$#:${1:-}" = true:1:e2e_official_real ]; then
            plugins=official
            images=(13 12 rocky10 arch)
            set -- cargo test -p rokan-agent --test e2e_official -- --ignored --nocapture e2e_official_real
        fi
        ;;
esac

container="rokan-e2e-$$"
target="rokan-e2e-$$-target"
network="rokan-e2e-$$"
tmp="$(mktemp -d)"
systemd=
fixture_image=
cleanup() {
    if [ "$plugins" = official ]; then
        for image in "${images[@]}"; do docker rm -fv "$container-$image" >/dev/null 2>&1 || true; done
    fi
    if [ "$tunnels" = true ]; then docker rm -fv "$container-web" "$container-db" "$container-spare" >/dev/null 2>&1 || true; fi
    if [ "$issue" = true ]; then docker rm -fv "$container-pebble" "$container-chall" >/dev/null 2>&1 || true; fi
    if [ -n "$systemd" ] && [ "$systemd" != "$container" ]; then docker rm -fv "$systemd" >/dev/null 2>&1 || true; fi
    docker rm -fv "${container}" "${target}" >/dev/null 2>&1 || true
    if [ -n "$fixture_image" ]; then docker image rm "$fixture_image" >/dev/null 2>&1 || true; fi
    docker network rm "${network}" >/dev/null 2>&1 || true
    rm -rf "${tmp}"
}
trap cleanup EXIT

HOME="${tmp}" ssh-keygen -q -t ed25519 -N '' -C rokan-e2e -f "${tmp}/user_key"
identification='exec 3<>"/dev/tcp/$0/$1" || exit 1; IFS= read -r -t 2 line <&3 || exit 1; [[ "${line}" == SSH-2.0-* ]]'
wait_for_sshd() {
    local name="$1"
    shift
    local deadline=$((SECONDS + 30))
    until "$@" 2>/dev/null; do
        if [ "${SECONDS}" -ge "${deadline}" ]; then
            echo "sshd in ${name} did not answer within 30 seconds" >&2
            docker logs "${name}" >&2 || true
            exit 1
        fi
        sleep 0.5
    done
}

start_systemd() {
    docker run -d --name "$systemd" --privileged --cgroupns=host --tmpfs /run --tmpfs /tmp --network "$network" \
        "$@" -p 127.0.0.1::22 -e ROKAN_AUTHORIZED_KEY="$authorized_key" "$systemd_image" >/dev/null
    if [ -n "$packages" ]; then docker exec "$systemd" ip route del default; fi
    systemd_port="$(docker port "$systemd" 22/tcp | head -n 1)"
    export ROKAN_E2E_SYSTEMD_PORT="${systemd_port##*:}"
    wait_for_sshd "$systemd" /usr/bin/env -u BASH_ENV /bin/bash -c "$identification" 127.0.0.1 "$ROKAN_E2E_SYSTEMD_PORT"
    ROKAN_E2E_SYSTEMD_HOST_KEY="$(docker exec "$systemd" cat /etc/ssh/ssh_host_ed25519_key.pub)"
    export ROKAN_E2E_SYSTEMD_HOST_KEY
    export ROKAN_E2E_SYSTEMD_CONTAINER="$systemd"
}

start_nginx_repo() {
    docker cp crates/agent/src/manage/tests/fixtures/nginx_signing.key "$systemd:/srv/keys/"
    docker exec "$systemd" sh -ec '
        openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 -subj /CN=nginx.org \
            -addext subjectAltName=DNS:nginx.org -addext basicConstraints=CA:FALSE \
            -keyout /run/mirror.key -out /etc/mirror.crt
        dir=/etc/systemd/system/rokan-agent.service.d
        mkdir -p "$dir"
        printf "%s\n" "[Service]" "Environment=ROKAN_NGINX_REPO=https://nginx.org" "Environment=ROKAN_ACME_ROOTS=/etc/mirror.crt" >"$dir/mirror.conf"'
    docker exec -d "$systemd" python3 /opt/mirror.py
    docker exec "$systemd" curl --retry 5 --retry-connrefused --cacert /etc/mirror.crt -fsS https://nginx.org/packages/debian/dists/bookworm/Release -o /dev/null
}

start_agent() {
    if [ "$panel" = true ] || [ "$firewall" = true ] || [ "$run" = false ] || [[ "$*" == *e2e_panel* || "$*" == *e2e_bench* || "$*" == *e2e_collect* ]]; then
        triple="$(docker exec "$container" uname -m)-unknown-linux-musl"
        if [ "${ROKAN_PREBUILT:-}" != 1 ]; then
            cargo build -p rokan-agent --profile agent --target "$triple" --example bench_agent
        fi
        export ROKAN_E2E_BENCH_AGENT="$agents/$triple/agent/examples/bench_agent"
    fi
    docker exec "$container" sh -ec '
        d=/opt/rokan-agent
        install -d -m 755 "$d/bin"
        install -d -m 700 "$d/data"
        for user in panel panelsudo sess agent; do id "$user" >/dev/null 2>&1 || continue; echo "$(id -u "$user") $user admin"; done > "$d/users"
        chmod 644 "$d/users"'
    binary="$agents/agent/rokan-agent-linux-$(docker exec "$container" uname -m)"
    docker cp "$binary" "$container:/opt/rokan-agent/bin/rokan-agent"
    docker exec "$container" sh -ec 'cd /opt/rokan-agent/bin; chown root:root rokan-agent; chmod 755 rokan-agent'
    if [ -n "${ROKAN_E2E_BENCH_AGENT:-}" ]; then
        docker cp "$ROKAN_E2E_BENCH_AGENT" "$container:/opt/rokan-agent/bin/bench"
        docker exec -d -e ROKAN_E2E_FIREWALL_CONFIRM=30 "$container" /opt/rokan-agent/bin/bench /opt/rokan-agent
    else
        docker exec -d "$container" /opt/rokan-agent/bin/rokan-agent run
    fi
    docker exec "$container" sh -c 'for i in $(seq 1 100); do /opt/rokan-agent/bin/rokan-agent status >/dev/null 2>&1 && exit 0; sleep 0.05; done; exit 1'
}

plugin_host() {
    local image=$1
    shift
    export ROKAN_E2E_CONTAINER="$container"
    if [ "$image" = arch ]; then
        docker run -d --name "$container" --pull=never --platform linux/amd64 --init --entrypoint sleep rokan-plugin-test:arch infinity >/dev/null
        docker cp crates/agent/tests/fixtures/plugins/systemctl "$container:/usr/local/bin/systemctl"
        docker exec "$container" sh -ec 'chmod 755 /usr/local/bin/systemctl; printf "\n[options]\nDisableSandbox\n" >>/etc/pacman.conf; pacman -Sy --noconfirm'
    else
        docker run -d --name "$container" --pull=never --privileged --cgroupns=host --tmpfs /run --tmpfs /tmp "$@" "rokan-plugin-test:$image" >/dev/null
        docker exec "$container" sh -ec 'for i in $(seq 100); do [ -d /run/systemd/system ] && systemctl list-units >/dev/null 2>&1 && exit 0; sleep .1; done; exit 1'
    fi
    docker exec "$container" sh -ec 'd=/opt/rokan-agent; install -d -m 755 "$d" "$d/bin"; install -d -m 700 "$d/data"; install -m 644 /dev/null "$d/users"'
    docker cp "$agents/agent/rokan-agent-linux-$(docker exec "$container" uname -m)" "$container:/opt/rokan-agent/bin/rokan-agent"
    docker exec "$container" sh -ec 'cd /opt/rokan-agent/bin; chown root:root rokan-agent; chmod 755 rokan-agent'
    if [ "$image" = arch ]; then
        docker exec -d "$container" sh -c 'exec /opt/rokan-agent/bin/rokan-agent run >/var/log/rokan-agent.log 2>&1'
    else
        docker cp "$tmp/rokan-agent.service" "$container:/etc/systemd/system/rokan-agent.service"
        docker exec "$container" sh -ec 'chown root:root /etc/systemd/system/rokan-agent.service; systemctl daemon-reload; systemctl enable --now rokan-agent'
    fi
    docker exec "$container" sh -ec 'for i in $(seq 100); do /opt/rokan-agent/bin/rokan-agent status >/dev/null 2>&1 && exit 0; sleep .05; done; exit 1'
}

if [ "$plugins" != false ]; then
    sed -n "/<<'UNIT'/,/^UNIT\$/p" crates/core/src/ssh/agent_install.sh | sed '1d;$d' >"$tmp/rokan-agent.service"
    if [ "$plugins" = official ]; then
        trap 'exit 130' INT TERM
        jobs=()
        for image in "${images[@]}"; do
            (
                container="$container-$image"
                plugin_host "$image"
                ROKAN_E2E_IMAGE="$image" "$@"
            ) >"$tmp/$image.log" 2>&1 &
            jobs+=("$!")
        done
        status=0
        for i in "${!images[@]}"; do
            wait "${jobs[i]}" || status=$?
            echo "Testing official plugins on ${images[i]}"
            cat "$tmp/${images[i]}.log"
        done
        exit "$status"
    fi
    for debian in 13 12; do
        echo "Testing plugins on Debian $debian"
        plugin_host "$debian" --network none
        if ! "$@"; then
            docker exec "$container" journalctl -u rokan-agent --no-pager -n 60 >&2 || true
            exit 1
        fi
        docker rm -fv "$container" >/dev/null
    done
    exit 0
fi

authorized_key="$(cat "$tmp/user_key.pub")"
export ROKAN_E2E_HOST=127.0.0.1
export ROKAN_E2E_USER_KEY="$tmp/user_key"
export ROKAN_E2E_CONTAINER="$container"

if [ "$tunnels" = true ]; then
    trap 'exit 130' INT TERM
    docker network create --subnet 203.0.113.0/24 "$network" >/dev/null
    debian="$(docker build -q --pull=false --build-arg FIREWALL=ufw -f crates/core/tests/sshd-security/Dockerfile crates/core/tests)"
    rocky="$(docker build -q --pull=false -f crates/core/tests/sshd-rocky/Dockerfile crates/core/tests)"
    address=11
    for host in web db spare; do
        systemd="$container-$host"
        systemd_image="$debian"
        if [ "$host" = db ]; then systemd_image="$rocky"; fi
        start_systemd --hostname "$host" --ip "203.0.113.$address" \
            --add-host web.localhost:203.0.113.11 --add-host db.localhost:203.0.113.12 --add-host spare.localhost:203.0.113.13
        address=$((address + 1))
    done
    if ! "$@"; then
        for host in web db spare; do
            echo "Journal of $host" >&2
            docker exec "$container-$host" journalctl -u rokan-agent -u rokan-tunnel -u wg-quick@rokan0 --no-pager -n 40 >&2 || true
        done
        exit 1
    fi
    exit 0
fi

docker network create "$network" >/dev/null
if [ -n "$packages" ]; then
    fixture_image="$container"
    if [ "$packages" = e2e_arch_real ]; then
        docker build --platform linux/amd64 -t "$container" -f crates/core/tests/sshd-arch/Dockerfile crates/core/tests
        docker run -d --platform linux/amd64 --name "$container" --network "$network" --cap-add NET_ADMIN --cap-add NET_RAW \
            -v /opt/rokan-agent -p 127.0.0.1::22 "$fixture_image" >/dev/null
        docker exec "$container" ip route del default
        ssh_image="$(docker build -q crates/core/tests/sshd-systemd)"
        docker run -d --name "$target" --network "container:$container" --volumes-from "$container" \
            -e ROKAN_AUTHORIZED_KEY="$authorized_key" --entrypoint /bin/sh "$ssh_image" -ec '
                ssh-keygen -A
                mkdir -p /run/sshd /root/.ssh
                printf "%s\n" "$ROKAN_AUTHORIZED_KEY" > /root/.ssh/authorized_keys
                exec /usr/sbin/sshd -D -e' >/dev/null
        port="$(docker port "$container" 22/tcp)"
        export ROKAN_E2E_PORT="${port##*:}"
        wait_for_sshd "$target" /usr/bin/env -u BASH_ENV /bin/bash -c "$identification" 127.0.0.1 "$ROKAN_E2E_PORT"
        ROKAN_E2E_HOST_KEY="$(docker exec "$target" cat /etc/ssh/ssh_host_ed25519_key.pub)"
        export ROKAN_E2E_HOST_KEY
        start_agent
    else
        source scripts/e2e-pebble.sh
        systemd="$container"
        systemd_image="$fixture_image"
        docker build --target nginx-repo -t "$container" -f crates/core/tests/sshd-security/Dockerfile crates/core/tests
        start_systemd --add-host nginx.org:127.0.0.1
        build_net_agent
        start_nginx_repo
        export ROKAN_E2E_PORT="$ROKAN_E2E_SYSTEMD_PORT" ROKAN_E2E_HOST_KEY="$ROKAN_E2E_SYSTEMD_HOST_KEY"
    fi
    export ROKAN_E2E_TARGET_NAME="$container" ROKAN_E2E_TARGET_HOST_KEY="$ROKAN_E2E_HOST_KEY"
    "$@"
    exit 0
fi

if [ "$security" = true ]; then
    systemd="$container"
    security_status=0
    for kind in firewalld ufw; do
        base=debian:12-slim
        if [ "$kind" = firewalld ]; then base=ubuntu:24.04; fi
        echo "Testing security with $base and $kind"
        systemd_image="$(docker build -q --build-arg BASE="$base" --build-arg FIREWALL="$kind" -f crates/core/tests/sshd-security/Dockerfile crates/core/tests)"
        docker run -d --name "$target" --network "$network" --entrypoint nginx "$systemd_image" -g 'daemon off;' >/dev/null
        start_systemd --network-alias security-host -p 127.0.0.1::2222 -p 127.0.0.1::2223
        docker exec "$systemd" sh -ec 'for i in $(seq 100); do systemctl is-active --quiet nginx && fail2ban-client ping >/dev/null 2>&1 && exit 0; sleep .1; done; journalctl -u fail2ban --no-pager; exit 1'
        export ROKAN_E2E_FIREWALL="$kind"
        export ROKAN_E2E_PORT="$ROKAN_E2E_SYSTEMD_PORT" ROKAN_E2E_HOST_KEY="$ROKAN_E2E_SYSTEMD_HOST_KEY"
        export ROKAN_E2E_TARGET_NAME="$target" ROKAN_E2E_TARGET_HOST_KEY="$ROKAN_E2E_SYSTEMD_HOST_KEY"
        new_port="$(docker port "$systemd" 2222/tcp)"
        blocked_port="$(docker port "$systemd" 2223/tcp)"
        export ROKAN_E2E_NEW_PORT="${new_port##*:}" ROKAN_E2E_BLOCKED_PORT="${blocked_port##*:}"
        "$@" || security_status=$?
        docker rm -fv "$container" "$target" >/dev/null
    done
    exit "$security_status"
fi

if [ "$sites" = true ]; then
    systemd_image="$(docker build -q -t "$container" -f crates/core/tests/sshd-nginx/Dockerfile crates/core/tests)"
    fixture_image="$container"
    systemd="$container"
    start_systemd
    docker exec "$systemd" sh -ec 'for i in $(seq 100); do systemctl is-active --quiet nginx && exit 0; sleep .1; done; exit 1'
    if [ "$issue" = true ]; then
        source scripts/e2e-pebble.sh
        start_pebble
    elif [ "$stats" = true ]; then
        source scripts/e2e-pebble.sh
        build_net_agent
    fi
    export ROKAN_E2E_PORT="$ROKAN_E2E_SYSTEMD_PORT" ROKAN_E2E_HOST_KEY="$ROKAN_E2E_SYSTEMD_HOST_KEY"
    export ROKAN_E2E_TARGET_NAME="$container" ROKAN_E2E_TARGET_HOST_KEY="$ROKAN_E2E_SYSTEMD_HOST_KEY"
    "$@"
    exit 0
fi

if [ "$firewall" = true ]; then
    for kind in ufw firewalld; do
        echo "Testing real $kind"
        image="$(docker build -q --target "$kind" crates/core/tests/sshd-firewall)"
        docker run -d --name "$container" --network "$network" --cap-add NET_ADMIN --cap-add NET_RAW \
            -p 127.0.0.1::22 -e ROKAN_AUTHORIZED_KEY="$authorized_key" "$image" >/dev/null
        port="$(docker port "$container" 22/tcp | head -n 1)"
        export ROKAN_E2E_PORT="${port##*:}"
        wait_for_sshd "$container" /usr/bin/env -u BASH_ENV /bin/bash -c "$identification" 127.0.0.1 "$ROKAN_E2E_PORT"
        if [ "$kind" = ufw ]; then
            docker exec "$container" sh -ec 'ufw allow 22/tcp; ufw --force enable; ufw status; ufw show added; ufw version'
        else
            docker exec "$container" sh -ec '
                mkdir -p /run/dbus
                dbus-daemon --system
                firewalld --log-target=file
                for i in $(seq 100); do firewall-cmd --state && exit 0; sleep .1; done
                cat /var/log/firewalld >&2
                exit 1'
        fi
        start_agent
        host_key="$(docker exec "$container" cat /etc/ssh/ssh_host_ed25519_key.pub)"
        export ROKAN_E2E_HOST_KEY="$host_key" ROKAN_E2E_FIREWALL="$kind"
        export ROKAN_E2E_TARGET_NAME="$container" ROKAN_E2E_TARGET_HOST_KEY="$host_key"
        "$@"
        docker rm -fv "$container" >/dev/null
    done
    exit 0
fi

if [ "$panel" = true ]; then
    image="$(docker build -q -t "$container" tests/sshd)"
    fixture_image="$container"
else
    image="$(docker build -q tests/sshd)"
fi
docker run -d --init --name "${container}" --volume /home/bash/.cache --network "${network}" -p 127.0.0.1::22 -e ROKAN_AUTHORIZED_KEY="${authorized_key}" "${image}" >/dev/null
docker run -d --name "${target}" --network "${network}" -e ROKAN_AUTHORIZED_KEY="${authorized_key}" "${image}" >/dev/null
if [ -n "${agents:-}" ]; then start_agent "$@"; fi
if [ "$panel" = true ] || [ "$run" = false ] || [[ "$*" == *e2e_agent* && "$route" = false ]]; then
    docker exec "$container" sh -ec '
        umask 022
        printf "%s\n" "$ROKAN_AUTHORIZED_KEY" > /etc/ssh/rokan-panel.pub
        issue() {
            openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout /dev/null \
                -subj "/CN=$1" -set_serial "$2" -days 90 -out "$3"
        }
        issue panel.example.test 1001 /etc/letsencrypt/live/panel.example.test/cert.pem
        issue other.example.test 1002 /etc/nginx/other.pem
        issue panel.example.test 1003 /run/renewed.pem
        issue panel.example.test 1004 /run/forced.pem'
fi
port="$(docker port "${container}" 22/tcp | head -n 1)"
port="${port##*:}"

wait_for_sshd "${container}" /usr/bin/env -u BASH_ENV /bin/bash -c "${identification}" 127.0.0.1 "${port}"
wait_for_sshd "${target}" docker exec "${target}" /usr/bin/env -u BASH_ENV /bin/bash -c "${identification}" 127.0.0.1 22

if [[ "$*" == *e2e_agent* && "$panel" = false && "$route" = false ]]; then
    systemd_image="$(docker build -q crates/core/tests/sshd-systemd)"
    systemd="$container-systemd"
    start_systemd
fi

host_key="$(docker exec "${container}" cat /etc/ssh/ssh_host_ed25519_key.pub)"
target_host_key="$(docker exec "${target}" cat /etc/ssh/ssh_host_ed25519_key.pub)"
export ROKAN_E2E_PORT="${port}"
export ROKAN_E2E_HOST_KEY="${host_key}"
export ROKAN_E2E_TARGET_NAME="${target}"
export ROKAN_E2E_TARGET_HOST_KEY="${target_host_key}"
if [ "${run}" = true ]; then
    "$@"
    exit
fi
cargo test -p rokan-ssh -p rokan-core -- --ignored e2e_ --skip e2e_security_real --skip e2e_firewall_real --skip e2e_sites_real --skip e2e_site_stats_real --skip e2e_issue_real --skip e2e_arch_real --skip e2e_nginx_repo_real
ROKAN_PREBUILT=1 scripts/e2e.sh --run e2e_security_real
ROKAN_PREBUILT=1 scripts/e2e.sh --run e2e_firewall_real
ROKAN_PREBUILT=1 scripts/e2e.sh --run e2e_sites_real
ROKAN_PREBUILT=1 scripts/e2e.sh --run e2e_site_stats_real
ROKAN_PREBUILT=1 scripts/e2e.sh --run e2e_issue_real
ROKAN_PREBUILT=1 scripts/e2e.sh --run e2e_arch_real
ROKAN_PREBUILT=1 scripts/e2e.sh --run e2e_nginx_repo_real
ROKAN_PREBUILT=1 scripts/e2e.sh --run e2e_plugins_real
if [ "${bench}" = true ]; then
    cargo build --release -p rokan-core --example bench_ssh --example bench_sftp || exit 2
    status=0
    for example in bench_ssh bench_sftp; do
        code=0
        "${agents}/release/examples/${example}" || code=$?
        case "${code}" in
            0) ;;
            1) if [ "${status}" -eq 0 ]; then status=1; fi ;;
            *) status=2 ;;
        esac
    done
    exit "${status}"
fi
