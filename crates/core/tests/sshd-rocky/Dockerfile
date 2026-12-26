# Disposable login and firewall fixture of the Red Hat family. Generate host keys only at boot.
FROM rockylinux/rockylinux:10
ENV container=docker
RUN dnf -y install systemd openssh-server sudo firewalld nftables iproute procps-ng python3 \
    && dnf clean all && rm -f /etc/ssh/ssh_host_* \
    && for user in nopass withpass plain ttyuser limited; do useradd -m -s /bin/sh "$user"; done \
    && printf '%s\n' 'PermitRootLogin prohibit-password' 'HostKey /etc/ssh/ssh_host_ed25519_key' > /etc/ssh/sshd_config.d/01-fixture.conf \
    && systemctl enable sshd firewalld
COPY sshd-systemd/entrypoint.sh /entrypoint.sh
STOPSIGNAL SIGRTMIN+3
ENTRYPOINT ["/bin/sh", "/entrypoint.sh"]
