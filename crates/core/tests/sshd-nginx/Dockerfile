# Build from crates/core/tests to share the systemd SSH entrypoint. Keep the Debian default site.
FROM debian:12-slim
ENV container=docker
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends systemd openssh-server cron sudo nginx openssl curl iproute2 netcat-openbsd \
    && rm -rf /var/lib/apt/lists/* /etc/ssh/ssh_host_* \
    && for user in nopass withpass plain ttyuser limited; do useradd -m -s /bin/sh "$user" && echo "$user:fixture-only" | chpasswd; done \
    && printf '%s\n' 'nopass ALL=(ALL) NOPASSWD: ALL' 'withpass ALL=(ALL) ALL' 'ttyuser ALL=(ALL) NOPASSWD: ALL' 'Defaults:ttyuser requiretty' 'limited ALL=(ALL) NOPASSWD: /usr/bin/true' > /etc/sudoers.d/rokan \
    && chmod 440 /etc/sudoers.d/rokan && visudo -c \
    && printf '%s\n' 'PasswordAuthentication no' 'PermitRootLogin prohibit-password' 'HostKey /etc/ssh/ssh_host_ed25519_key' > /etc/ssh/sshd_config.d/test.conf \
    && systemctl enable ssh cron nginx
COPY sshd-systemd/entrypoint.sh /entrypoint.sh
STOPSIGNAL SIGRTMIN+3
ENTRYPOINT ["/bin/sh", "/entrypoint.sh"]
