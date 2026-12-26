# Mount a fresh TLS identity only in Pebble. The nginx host needs the public
# certificate for the directory, never the endpoint key or a system trust change.
build_net_agent() {
    local arch
    arch="$(docker exec "$systemd" uname -m)"
    cargo build -p rokan-agent --profile agent --target "$arch-unknown-linux-musl" --features net-test
    local binary="$agents/$arch-unknown-linux-musl/agent/rokan-agent"
    case "$arch" in
        aarch64) export ROKAN_E2E_AGENT_AARCH64="$binary" ;;
        x86_64) export ROKAN_E2E_AGENT_X86_64="$binary" ;;
        *) exit 1 ;;
    esac
}

start_pebble() {
    local ip
    build_net_agent
    ip="$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$systemd")"
    mkdir -m 700 "$tmp/pebble"
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 -subj /CN=pebble \
        -addext subjectAltName=DNS:pebble -addext basicConstraints=CA:FALSE \
        -keyout "$tmp/pebble/key.pem" -out "$tmp/pebble/cert.pem"
    cat > "$tmp/pebble/config.json" <<'JSON'
{
    "pebble": {
        "listenAddress": ":14000",
        "managementListenAddress": ":15000",
        "certificate": "/fixture/cert.pem",
        "privateKey": "/fixture/key.pem",
        "httpPort": 80,
        "tlsPort": 443
    }
}
JSON
    docker run -d --name "$container-chall" --network "$network" --network-alias chall \
        ghcr.io/letsencrypt/pebble-challtestsrv:2.8.0 -dns01 :8053 -management :8055 \
        -defaultIPv4 "$ip" -defaultIPv6 "" >/dev/null
    docker run -d --name "$container-pebble" --network "$network" --network-alias pebble \
        --user 0:0 -v "$tmp/pebble:/fixture:ro" -e PEBBLE_VA_NOSLEEP=1 -e PEBBLE_WFE_NONCEREJECT=0 -e PEBBLE_AUTHZREUSE=100 \
        ghcr.io/letsencrypt/pebble:2.8.0 -config /fixture/config.json -dnsserver chall:8053 >/dev/null
    docker cp "$tmp/pebble/cert.pem" "$systemd:/etc/pebble.crt"
    docker exec "$systemd" sh -ec '
        dir=/etc/systemd/system/rokan-agent.service.d
        mkdir -p "$dir"
        printf "%s\n" "[Service]" "Environment=ROKAN_ACME_DIRECTORY=https://pebble:14000/dir" "Environment=ROKAN_ACME_ROOTS=/etc/pebble.crt" >"$dir/pebble.conf"
        for i in $(seq 60); do
            if curl -fs --max-time 2 --cacert /etc/pebble.crt https://pebble:14000/dir >/dev/null && curl -fsS --max-time 2 --cacert /etc/pebble.crt https://pebble:15000/roots/0 >/etc/pebble-issuer.pem && nc -z chall 8055; then exit 0; fi
            sleep .25
        done
        exit 1'
}
