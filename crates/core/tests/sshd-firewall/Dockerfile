# The two services run in separate network namespaces and never share a ruleset.
# Keys and kernel rules belong to the running container, not the image.
FROM debian:12-slim AS base
RUN apt-get update && apt-get install -y --no-install-recommends openssh-server iproute2 iptables \
    && rm -f /etc/ssh/ssh_host_* && mkdir -p /run/sshd \
    && useradd -m -s /bin/sh panel \
    && printf '%s\n' 'Port 22' 'HostKey /etc/ssh/ssh_host_ed25519_key' 'UsePAM yes' \
       'PasswordAuthentication no' 'KbdInteractiveAuthentication no' 'PermitRootLogin no' \
       'AllowUsers panel' 'AuthorizedKeysFile /etc/ssh/rokan-panel.pub' > /etc/ssh/sshd_config
ENTRYPOINT ["sh","-ec","ssh-keygen -A; printf '%s\\n' \"$ROKAN_AUTHORIZED_KEY\" > /etc/ssh/rokan-panel.pub; exec /usr/sbin/sshd -D -e"]

FROM base AS ufw
RUN apt-get install -y --no-install-recommends ufw

FROM base AS firewalld
RUN apt-get install -y --no-install-recommends dbus firewalld
COPY --chmod=755 systemctl /usr/local/bin/systemctl
