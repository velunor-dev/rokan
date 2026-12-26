exec </dev/null
export LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin
umask 022
fail() { printf 'rokan-agent @TOKEN@ install error %s\n' "$1"; exit 0; }
resume() { :; }
d=/opt/rokan-agent
a=$d/bin/rokan-agent
os=$(uname -s)
case "$os" in
  Linux)
    [ -d /run/systemd/system ] || fail init
    service=/etc/systemd/system/rokan-agent.service
    mark='# rokan-agent managed'
    hash() { sha256sum "$1"; }
    ;;
  Darwin)
    service=/Library/LaunchDaemons/dev.rokan.agent.plist
    mark='<!-- rokan-agent managed -->'
    hash() { shasum -a 256 "$1"; }
    ;;
  *) fail init ;;
esac
[ ! -L "$service" ] || fail foreign
if [ -e "$service" ]; then
  [ -f "$service" ] && grep -Fxq "$mark" "$service" || fail foreign
fi
@TRUST@
trusted_agent || fail foreign
if [ -e "$d/data" ] || [ -L "$d/data" ]; then trusted "$d/data" d || fail foreign; fi
for dir in /opt "$d" "$d/bin" "$d/data"; do
  if [ ! -d "$dir" ]; then
    mode=755
    if [ "$dir" = "$d/data" ]; then mode=700; fi
    mkdir -m "$mode" "$dir" || fail start
  fi
done
if [ -e "$d/users" ] || [ -L "$d/users" ]; then trusted "$d/users" f || fail foreign; fi
chmod 755 "$d" "$d/bin" && chmod 700 "$d/data" || fail start
new=$a.new
if [ -f "$new" ] && [ ! -L "$new" ]; then
  case "$os" in
    Darwin) modified=$(stat -f %m "$new") || fail file ;;
    Linux) modified=$(stat -c %Y "$new") || fail file ;;
  esac
  if [ "$(($(date +%s) - modified))" -gt 600 ]; then rm -f "$new" || fail file; fi
fi
users=$d/users.@TOKEN@
unit=$service.@TOKEN@
set -C
( : > "$new" ) || fail file
trap 'rm -f "$users" "$unit"; if [ -n "$new" ]; then rm -f "$new"; fi' EXIT
cat "$1/.rokan-agent.new.@TOKEN@" >| "$new" || fail file
digest=$(hash "$new") || fail sum
[ "${digest%% *}" = @SUM@ ] || fail sum
chmod 755 "$new" || fail exec
sync "$new" || fail file
next=$("$new" version) || fail exec
current=0.0.0
replace=yes
if [ -f "$a" ]; then
  current=$("$a" version) || fail exec
  old=$(hash "$a") || fail sum
  if [ "${old%% *}" = @SUM@ ]; then replace=no; fi
fi
order=$(awk -v a="$next" -v b="$current" 'BEGIN {
  if (a !~ /^[0-9]+\.[0-9]+\.[0-9]+$/ || b !~ /^[0-9]+\.[0-9]+\.[0-9]+$/) exit 1
  split(a,x,"[.]"); split(b,y,"[.]")
  for (i=1;i<=3;i++) {
    sub(/^0+/, "", x[i]); sub(/^0+/, "", y[i])
    if (length(x[i]) != length(y[i])) {print (length(x[i]) < length(y[i])); exit}
    if ("v" x[i] != "v" y[i]) {print ("v" x[i] < "v" y[i]); exit}
  }
  print 0
}') || fail exec
if [ "$order" = 1 ]; then replace=no; fi
if [ "$replace" = yes ] && [ -f "$a" ]; then
  if [ "$os" = Linux ]; then
    command -v flock >/dev/null 2>&1 || fail missing_flock
    exec 9</opt/rokan-agent/data
    flock -n 9 || fail busy
    [ ! -e /etc/nginx/rokan/pending.json ] || fail pending_sites
  fi
  [ ! -e /opt/rokan-agent/data/firewall/pending.json ] || fail pending
fi
uid=${SUDO_UID:-0}
if [ -f "$d/users" ]; then
  awk -v uid="$uid" 'uid == 0 || $1 != uid' "$d/users" > "$users" || fail start
else
  : > "$users" || fail start
fi
if [ "$uid" != 0 ]; then
  name=$(id -un "$uid") || fail start
  case "$name" in ''|*[[:space:]]*) fail start ;; esac
  printf '%s %s admin\n' "$uid" "$name" >> "$users" || fail start
fi
chmod 644 "$users" || fail start
if [ "$os" = Linux ]; then
  cat > "$unit" <<'UNIT' || fail start
# rokan-agent managed
[Unit]
Description=Rokan agent
After=network.target
[Service]
ExecStart=/opt/rokan-agent/bin/rokan-agent run
Restart=on-failure
KillMode=mixed
TimeoutStopSec=30min
[Install]
WantedBy=multi-user.target
UNIT
  if [ "$replace" = yes ] && [ -f "$service" ]; then
    systemctl stop rokan-agent || fail stop
    resume() {
      exec 9<&-
      systemctl start rokan-agent || fail start
    }
  fi
else
  cat > "$unit" <<'PLIST' || fail start
<?xml version="1.0" encoding="UTF-8"?>
<!-- rokan-agent managed -->
<plist version="1.0">
<dict>
<key>Label</key><string>dev.rokan.agent</string>
<key>ProgramArguments</key><array><string>/opt/rokan-agent/bin/rokan-agent</string><string>run</string></array>
<key>StandardErrorPath</key><string>/opt/rokan-agent/agent.log</string>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
</dict>
</plist>
PLIST
  if [ "$replace" = yes ] || ! launchctl print system/dev.rokan.agent >/dev/null 2>&1; then
    launchctl bootout system/dev.rokan.agent >/dev/null 2>&1 || :
    bootstrap=yes
  fi
fi
if [ "$replace" = yes ]; then
  if [ "$os" = Linux ] && [ -f "$a" ]; then
    [ ! -e /etc/nginx/rokan/pending.json ] || { resume; fail pending_sites; }
  fi
  [ ! -e /opt/rokan-agent/data/firewall/pending.json ] || { resume; fail pending; }
  mv -f "$new" "$a" || { resume; fail start; }
  new=
fi
if [ "$replace" = yes ] || [ ! -f "$service" ]; then
  chmod 644 "$unit" && mv -f "$unit" "$service" || { resume; fail start; }
fi
mv -f "$users" "$d/users" || { resume; fail start; }
if command -v restorecon >/dev/null 2>&1; then restorecon -R "$d" || { resume; fail start; }; fi
if [ "$os" = Linux ]; then
  systemctl daemon-reload && systemctl enable --now rokan-agent || { resume; fail start; }
elif [ "$bootstrap" = yes ]; then
  launchctl bootstrap system "$service" || fail start
elif ! "$a" status >/dev/null 2>&1; then
  launchctl kickstart system/dev.rokan.agent || fail start
fi
end=$(($(date +%s) + 10))
while [ "$(date +%s)" -lt "$end" ]; do
  "$a" status >/dev/null 2>&1 &
  pid=$!
  while kill -0 "$pid" 2>/dev/null; do
    if [ "$(date +%s)" -ge "$end" ]; then
      kill "$pid" 2>/dev/null || :
      fail start
    fi
    sleep 0.1
  done
  if wait "$pid"; then break; fi
  sleep 0.1
done
[ "$(date +%s)" -lt "$end" ] || fail start
printf 'rokan-agent @TOKEN@ install ok\n'
