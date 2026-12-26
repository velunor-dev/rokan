@TRUST@
r() {
  export LC_ALL=C
  d=/opt/rokan-agent
  a=$d/bin/rokan-agent
  os=$(uname -s)
  arch=$(uname -m)
  init=none
  case "$os" in
    Linux) if [ -d /run/systemd/system ]; then init=systemd; fi ;;
    Darwin) init=launchd ;;
    *) os=none ;;
  esac
  uid=$(id -u) || return 1
  if [ "$uid" = 0 ]; then root=root
  elif ! command -v sudo >/dev/null 2>&1; then root=none
  elif sudo -k -n /bin/sh -c : sh "$HOME" </dev/null >/dev/null 2>&1; then root=sudo
  else root=password
  fi
  others=0
  version=- sum=- run=absent
  if ! trusted_agent; then
    run="absent foreign"
  elif [ -e "$d/users" ] || [ -L "$d/users" ]; then
    trusted "$d/users" f || run="absent foreign"
  fi
  if [ "$run" = absent ] && [ -f "$d/users" ]; then
    others=$(awk -v uid="$uid" '$1 != uid {n++} END {print n+0}' "$d/users") || return 1
  fi
  if [ "$run" = absent ] && [ -f "$a" ]; then
    version=$("$a" version) || return 1
    case "$os" in
      Darwin) hash=$(shasum -a 256 "$a") || return 1 ;;
      *) hash=$(sha256sum "$a") || return 1 ;;
    esac
    sum=${hash%% *}
    status=$("$a" status 2>/dev/null)
    case $? in
      0) run="running $(printf '%s\n' "$status" | awk 'NR==1 && $1=="protocol" {print $2}')" ;;
      3) run=denied ;;
      *) run=stopped ;;
    esac
  fi
  printf 'rokan-uid @TOKEN@ %s\n' "$uid"
  printf 'rokan-agent @TOKEN@ probe %s %s %s %s %s %s %s %s\n' "$os" "$arch" "$init" "$root" "$others" "$version" "$sum" "$run"
}
r
