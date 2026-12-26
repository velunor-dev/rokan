#!/bin/sh
set -eu
ssh-keygen -A
for user in root nopass withpass plain ttyuser limited directory; do
    home=$(getent passwd "$user" | cut -d: -f6)
    [ -n "$home" ] || continue
    install -d -m 700 -o "$user" -g "$user" "$home/.ssh"
    printf '%s\n' "$ROKAN_AUTHORIZED_KEY" > "$home/.ssh/authorized_keys"
    chown "$user:$user" "$home/.ssh/authorized_keys"
    chmod 600 "$home/.ssh/authorized_keys"
done
exec /lib/systemd/systemd
