#!/bin/sh
# Start the disposable OpenSSH fixture with fresh host keys and the run's authorized key.
set -eu
ssh-keygen -A
mkdir -p /run/sshd
for user in key mfa nofx few noftp agent nocron sess; do
    install -d -m 700 -o "$user" -g "$user" "/home/$user/.ssh"
    printf '%s\n' "$ROKAN_AUTHORIZED_KEY" > "/home/$user/.ssh/authorized_keys"
    chown "$user:$user" "/home/$user/.ssh/authorized_keys"
    chmod 600 "/home/$user/.ssh/authorized_keys"
done
cron
exec /usr/sbin/sshd -D -e
