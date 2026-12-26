# Disposable login and HTTP fixtures. Generate host keys only at boot. Debian
# exercises ssh.service and Ubuntu exercises ssh.socket with its generator.
ARG BASE=debian:12-slim
FROM debian:12-slim AS nginx-repo
ENV container=docker
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      systemd dbus openssh-server curl ca-certificates openssl python3 iproute2 libpcre2-8-0 lsb-base \
    && rm -rf /var/lib/apt/lists/* /etc/apt/sources.list* /etc/ssh/ssh_host_* \
    && mkdir -p /etc/apt/sources.list.d /srv/keys \
    && for user in nopass withpass plain ttyuser limited; do useradd -m -s /bin/sh "$user"; done \
    && systemctl enable ssh
RUN <<'SH'
set -eu
cd /srv
base=packages/debian
dist=$base/dists/bookworm
index=$dist/nginx/binary-$(dpkg --print-architecture)
get() {
    curl -fsS --retry 3 --create-dirs "https://nginx.org/$1" -o "$1"
}
for file in Release Release.gpg InRelease; do get "$dist/$file"; done
get "$index/Packages.gz"
gzip -dc "$index/Packages.gz" > "$index/Packages"
awk '/^Package: / { nginx = $2 == "nginx" } nginx && /^Version: / { v=$2 } nginx && /^Filename: / { print v, $2 }' "$index/Packages" | sort -V | tail -2 > /tmp/packages
test "$(wc -l < /tmp/packages)" = 2
while read -r version path; do get "$base/$path"; done < /tmp/packages
awk 'NR==1 {print $1}' /tmp/packages > /opt/older
awk 'NR==2 {print $1}' /tmp/packages > /opt/newer
printf '%s\n' 'Acquire::https::nginx.org::CaInfo "/etc/mirror.crt";' > /etc/apt/apt.conf.d/99mirror
SH
COPY <<'PYTHON' /opt/mirror.py
import base64
import http.server
import os
import ssl
from pathlib import Path

os.chdir('/srv')
block = Path('keys/nginx_signing.key').read_text().split('-----END')[0]
data = bytearray(base64.b64decode(block.split('\n\n', 1)[1].split('\n=')[0]))
data[6] ^= 1
Path('/tmp/foreign.asc').write_text('\n-----BEGIN PGP PUBLIC KEY BLOCK-----\n\n' +
    base64.b64encode(data).decode() + '\n-----END PGP PUBLIC KEY BLOCK-----\n')
server = http.server.ThreadingHTTPServer(('127.0.0.1', 443), http.server.SimpleHTTPRequestHandler)
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain('/etc/mirror.crt', '/run/mirror.key')
server.socket = ctx.wrap_socket(server.socket, server_side=True)
server.serve_forever()
PYTHON
COPY sshd-systemd/entrypoint.sh /entrypoint.sh
STOPSIGNAL SIGRTMIN+3
ENTRYPOINT ["/bin/sh", "/entrypoint.sh"]

FROM ${BASE}
ENV container=docker
ARG FIREWALL=ufw
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      systemd dbus openssh-server openssh-client sudo nginx curl iproute2 iputils-ping netcat-openbsd sshpass \
      fail2ban python3-systemd nftables iptables "$FIREWALL" \
    && rm -rf /var/lib/apt/lists/* /etc/ssh/ssh_host_* \
    && for user in nopass withpass plain ttyuser limited; do useradd -m -s /bin/sh "$user"; done \
    && echo 'plain:fixture-only' | chpasswd \
    && printf '%s\n' 'PasswordAuthentication yes' 'PermitRootLogin prohibit-password' 'HostKey /etc/ssh/ssh_host_ed25519_key' > /etc/ssh/sshd_config.d/50-cloud-init.conf \
    && echo 'forwarded' > /var/www/html/proof \
    && printf '%s\n' '[sshd]' 'backend = systemd' > /etc/fail2ban/jail.d/fixture.conf \
    && systemctl enable nginx fail2ban \
    && if [ "$FIREWALL" = ufw ]; then systemctl enable ssh.service; else systemctl disable firewalld ssh.service && systemctl enable ssh.socket; fi
COPY sshd-systemd/entrypoint.sh /entrypoint.sh
STOPSIGNAL SIGRTMIN+3
ENTRYPOINT ["/bin/sh", "/entrypoint.sh"]
