FROM debian:12-slim
ENV container=docker
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends systemd openssh-server cron sudo libnss-extrausers \
    && rm -rf /var/lib/apt/lists/* /etc/ssh/ssh_host_* \
    && for user in nopass withpass plain ttyuser limited; do useradd -m -s /bin/sh "$user" && echo "$user:fixture-only" | chpasswd; done \
    && sed -i -E 's/^(passwd|group|shadow):.*/& extrausers/' /etc/nsswitch.conf \
    && echo 'directory:x:20001:20001::/home/directory:/bin/sh' > /var/lib/extrausers/passwd \
    && echo 'directory:x:20001:' > /var/lib/extrausers/group \
    && echo 'directory:*:20000:0:99999:7:::' > /var/lib/extrausers/shadow \
    && install -d -m 755 -o directory -g directory /home/directory \
    && printf '%s\n' 'nopass ALL=(ALL) NOPASSWD: ALL' 'withpass ALL=(ALL) ALL' 'ttyuser ALL=(ALL) NOPASSWD: ALL' 'Defaults:ttyuser requiretty' 'directory ALL=(ALL) NOPASSWD: ALL' 'limited ALL=(ALL) NOPASSWD: /usr/bin/true' > /etc/sudoers.d/rokan \
    && chmod 440 /etc/sudoers.d/rokan && visudo -c \
    && printf '%s\n' 'PasswordAuthentication no' 'PermitRootLogin prohibit-password' 'HostKey /etc/ssh/ssh_host_ed25519_key' > /etc/ssh/sshd_config.d/test.conf \
    && systemctl enable ssh cron
COPY entrypoint.sh /entrypoint.sh
STOPSIGNAL SIGRTMIN+3
ENTRYPOINT ["/bin/sh", "/entrypoint.sh"]
