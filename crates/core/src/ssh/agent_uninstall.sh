exec </dev/null
export LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin
fail() { printf 'rokan-agent @TOKEN@ uninstall error %s\n' "$1"; exit 0; }
os=$(uname -s)
case "$os" in
  Linux) service=/etc/systemd/system/rokan-agent.service; mark='# rokan-agent managed' ;;
  Darwin) service=/Library/LaunchDaemons/dev.rokan.agent.plist; mark='<!-- rokan-agent managed -->' ;;
  *) fail init ;;
esac
[ ! -L "$service" ] || fail foreign
if [ -e "$service" ]; then
  [ -f "$service" ] && grep -Fxq "$mark" "$service" || fail foreign
fi
@TRUST@
trusted_agent || fail foreign
if [ "$os" = Linux ] && [ -d /opt/rokan-agent/data ]; then
  command -v flock >/dev/null 2>&1 || fail missing_flock
  exec 9</opt/rokan-agent/data
  flock -n 9 || fail busy
fi
[ ! -e /etc/nginx/rokan/pending.json ] || fail pending_sites
[ ! -e /opt/rokan-agent/data/firewall/pending.json ] || fail pending
a=/opt/rokan-agent/bin/rokan-agent
still_running() {
  [ -x "$a" ] && "$a" status >/dev/null 2>&1
}
if [ "$os" = Linux ]; then
  if ! systemctl stop rokan-agent; then
    systemctl is-active --quiet rokan-agent && fail stop
    still_running && fail stop
  fi
else
  if ! launchctl bootout system/dev.rokan.agent; then
    launchctl print system/dev.rokan.agent >/dev/null 2>&1 && fail stop
    still_running && fail stop
  fi
fi
if [ -e /etc/nginx/rokan/pending.json ] || [ -e /opt/rokan-agent/data/firewall/pending.json ]; then
  reason=pending
  if [ -e /etc/nginx/rokan/pending.json ]; then reason=pending_sites; fi
  if [ "$os" = Linux ]; then
    exec 9<&-
    systemctl start rokan-agent || fail stop
  fi
  fail "$reason"
fi
if [ "$os" = Linux ] && [ -f "$service" ]; then systemctl disable rokan-agent || fail stop; fi
rm -f "$service" || fail remove
if [ "$os" = Linux ]; then
  tunnel=/etc/systemd/system/rokan-tunnel.service
  used=
  if [ ! -L "$tunnel" ] && [ -f "$tunnel" ] && [ "$(head -n 1 "$tunnel")" = "$mark" ]; then
    used=1
    systemctl disable --now rokan-tunnel || fail stop
    rm -f "$tunnel" || fail remove
  elif [ ! -L "$tunnel" ] && [ ! -e "$tunnel" ] && [ -d /opt/rokan-agent/data/tunnels ]; then
    used=1
    if ! systemctl stop rokan-tunnel; then
      case $(systemctl is-active rokan-tunnel) in inactive|failed|unknown) ;; *) fail stop ;; esac
    fi
  fi
  if [ -n "$used" ]; then
    rm -rf /var/lib/private/rokan-tunnel /var/lib/rokan-tunnel || fail remove
  fi
fi
if [ "$os" = Linux ]; then
  state=/opt/rokan-agent/data/tunnels
  if [ -f "$state/key" ] && [ -f "$state/wireguard" ] && grep -Fq '"wire_guard":{' "$state/state.json" 2>/dev/null; then
    kept=/etc/wireguard/rokan0
    rm -rf "$kept" && mkdir -p -m 700 "$kept" && cp -p "$state/key" "$state/wireguard" "$state/state.json" "$kept/" || fail remove
  fi
fi
if [ "$os" = Linux ]; then systemctl daemon-reload || fail remove; fi
rm -rf /opt/rokan-agent || fail remove
printf 'rokan-agent @TOKEN@ uninstall ok\n'
