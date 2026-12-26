# OpenSSH server for scripts/e2e.sh. Every user has the password rokan-test-pw; sshd_config
# decides which methods each user may use. The users fish and ash have those login shells (ash is
# busybox), bash and hush have /bin/bash, zsh has /bin/zsh, noftp has /usr/local/bin/nosftp (it
# exits 1 when asked to run sftp-server and otherwise runs /bin/sh with its arguments, so noftp's
# SFTP handshake fails while exec works), every other user /bin/sh. /etc/motd is
# the single line rokan-e2e-motd. The shell-integration tests read these startup files: bash's
# .bash_profile sets PROMPT_COMMAND as a sparse array (no index 0) and PS1='rk> ', hush has an
# empty .hushlogin and a .bash_profile with that PS1, zsh's .zshrc sets that PS1.
# cron is installed for the rokan-agent tests (the entrypoint starts it); agent and nocron have
# /bin/sh, and nocron is in /etc/cron.deny, so crontab refuses that user.
# Panel tests use a run-specific public key for panel, panelsudo and root. Real sudo
# permits only fake nginx actions and two tail commands for a private test log. The cron file is
# readable by all users and has a non-default group and mode for replacement checks.
# The kept-session tests (e2e_sessions.rs) have users of their own: sess (/bin/bash, key login;
# its .bashrc first writes the line rokan-e2e-noise, also for exec requests) and the password
# users sfish (fish), szsh (zsh, an empty .zshrc), sash (busybox ash) and stcsh (tcsh, home
# "/home/stcsh home"); tcsh and htop are installed for them. The kept-terminal tests of the client
# (e2e_keep.rs) use sess too and run vim-tiny, less, tmux and htop inside its sessions.
FROM debian:12-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends openssh-server openssl fish busybox zsh cron sudo tcsh htop vim-tiny less tmux \
    && rm -rf /var/lib/apt/lists/* /etc/ssh/ssh_host_* \
    && ln -s /bin/busybox /bin/ash \
    && add() { useradd -m -s "$1" "$2" && echo "$2:rokan-test-pw" | chpasswd; } \
    && printf '%s\n' '#!/bin/sh' 'case "$2" in *sftp-server*) exit 1;; esac; exec /bin/sh "$@"' > /usr/local/bin/nosftp \
    && chmod 755 /usr/local/bin/nosftp \
    && for user in pw key kbd mfa deploy forced nofx few agent nocron; do add /bin/sh "$user"; done \
    && printf '%s\n' nocron > /etc/cron.deny \
    && add /usr/local/bin/nosftp noftp \
    && add /usr/bin/fish fish \
    && add /bin/ash ash \
    && add /bin/bash bash \
    && add /bin/bash hush \
    && add /bin/zsh zsh \
    && add /bin/bash sess \
    && add /usr/bin/fish sfish \
    && add /bin/zsh szsh \
    && add /bin/ash sash \
    && useradd -m -d '/home/stcsh home' -s /usr/bin/tcsh stcsh && echo 'stcsh:rokan-test-pw' | chpasswd \
    && sed -i '1i echo rokan-e2e-noise' /home/sess/.bashrc \
    && : > /home/szsh/.zshrc \
    && chown szsh:szsh /home/szsh/.zshrc \
    && printf '%s\n' rokan-e2e-motd > /etc/motd \
    && printf '%s\n' "PROMPT_COMMAND=([3]=':')" "PS1='rk> '" > /home/bash/.bash_profile \
    && printf '%s\n' "PS1='rk> '" > /home/hush/.bash_profile \
    && : > /home/hush/.hushlogin \
    && printf '%s\n' "PS1='rk> '" > /home/zsh/.zshrc \
    && chown bash:bash /home/bash/.bash_profile \
    && chown hush:hush /home/hush/.bash_profile /home/hush/.hushlogin \
    && chown zsh:zsh /home/zsh/.zshrc
COPY docker /usr/local/bin/docker
COPY systemctl /usr/local/bin/systemctl
RUN chmod 755 /usr/local/bin/docker /usr/local/bin/systemctl \
    && ln -s systemctl /usr/local/bin/journalctl \
    && ln -s docker /usr/local/bin/sudo \
    && useradd -m -s /bin/sh dockersudo \
    && echo 'dockersudo:rokan-test-pw' | chpasswd
RUN useradd -m -s /bin/sh panel && useradd -m -s /bin/sh panelsudo \
    && printf '%s\n' 'panelsudo ALL=(root) NOPASSWD: /usr/local/bin/systemctl --no-pager start -- nginx.service, /usr/local/bin/systemctl --no-pager stop -- nginx.service, /usr/bin/tail -c +1 -- /var/log/rokan-panel-private.log, /usr/bin/tail -c 0 -F -- /var/log/rokan-panel-private.log' > /etc/sudoers.d/rokan-panel \
    && chmod 440 /etc/sudoers.d/rokan-panel \
    && visudo -c \
    && printf '%s\n' '12 4 * * * root true' > /etc/cron.d/rokan-panel \
    && chgrp adm /etc/cron.d/rokan-panel && chmod 604 /etc/cron.d/rokan-panel \
    && truncate -s 4194304 /var/log/rokan-panel-private.log \
    && chmod 600 /var/log/rokan-panel-private.log \
    && printf '%s\n' initial > /var/log/rokan-panel.log
COPY sshd_config /etc/ssh/sshd_config
COPY entrypoint.sh /entrypoint.sh
EXPOSE 22
ENTRYPOINT ["/bin/sh", "/entrypoint.sh"]

COPY ufw firewall-cmd ss certbot /usr/local/bin/
COPY letsencrypt /etc/letsencrypt
COPY nginx /etc/nginx
RUN chmod 755 /usr/local/bin/ufw /usr/local/bin/firewall-cmd /usr/local/bin/ss /usr/local/bin/certbot \
    && mkdir -p /etc/ufw /etc/letsencrypt/live/panel.example.test \
    && printf '%s\n' 'DEFAULT_INPUT_POLICY="DROP"' 'DEFAULT_OUTPUT_POLICY="ACCEPT"' > /etc/default/ufw \
    && echo ENABLED=yes > /etc/ufw/ufw.conf && echo 'ufw allow 22/tcp' > /etc/ufw/user.rules \
    && touch /etc/ufw/user6.rules
