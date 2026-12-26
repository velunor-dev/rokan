trusted() {
  [ ! -L "$1" ] && [ "$(/usr/bin/find "$1" -prune -type "$2" -user root ! -perm -020 ! -perm -002 -print)" = "$1" ];
};
trusted_agent() {
  for dir in /opt /opt/rokan-agent /opt/rokan-agent/bin; do
    if [ -e "$dir" ] || [ -L "$dir" ]; then trusted "$dir" d || return 1; fi;
  done;
  if [ -e /opt/rokan-agent/bin/rokan-agent ] || [ -L /opt/rokan-agent/bin/rokan-agent ]; then
    trusted /opt/rokan-agent/bin/rokan-agent f || return 1;
  fi;
};
