#!/bin/bash
# Installs, starts, upgrades and removes the packages of package-linux.sh in clean containers of the supported systems:
#   package-linux.sh <directory of the tar.gz, deb and rpm> [<image>...]
# Needs Docker and a host of the packages' architecture (another one works through emulation, slowly).
# The upgrade starts from packages of version 0.0.1 with the same files, which package-linux.sh makes here twice: both
# runs must give the same bytes.
# Every system runs twice, each time from the clean image. `system` installs the deb or the rpm without its recommended
# packages, so the declared dependencies alone must start the app. `user` runs setup.sh as a user whose home has a space
# and other special characters in its name, and installs just what the check asks for, by the command it prints.
# Then the system package comes on top, and the command that setup.sh prints must leave only that and the data.
# In `user`, stand-ins for the commands that change files kill setup.sh before each of them in turn: the app must open
# after every kill, and the next install must finish the job. These runs use the small command line tool as the app.
# The app starts under Xvfb with mock data (--smoke), drawn by the software Vulkan driver.
# The repository named in the packages may not exist yet. On Fedora it stays switched on at first, which must not stop dnf.
set -euo pipefail
id=dev.rokan.Rokan

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

quiet() {
  "$@" > /tmp/log 2>&1 || { cat /tmp/log >&2; fail "$*"; }
}

get() {
  if [ "$kind" = deb ]; then
    quiet apt-get install -y --no-install-recommends "$@"
  else
    quiet dnf install -y --setopt=install_weak_deps=False "$@"
  fi
}

prepare() {
  export DEBIAN_FRONTEND=noninteractive
  if command -v apt-get > /dev/null; then
    kind=deb
    quiet apt-get update
  else
    kind=rpm
    get util-linux
  fi
  home="/home/te ster 空\$1\"q"
  useradd -d "$home" -m tester
  install -d -o tester -m 700 /run/tester
}

display() {
  if [ "$kind" = deb ]; then
    get xvfb xauth desktop-file-utils libglib2.0-bin
  else
    get xorg-x11-server-Xvfb xorg-x11-xauth desktop-file-utils glib2
  fi
}

as_user() {
  runuser -u tester -- env HOME="$home" XDG_RUNTIME_DIR=/run/tester PATH="${shims:+$shims:}/usr/bin:/bin" "$@"
}

says() {
  grep -qF -- "$1" <<< "$2" || fail "expected '$1' in: $2"
}

refused() {
  local want=$1 out
  shift
  if out=$("$@" 2>&1); then fail "$* succeeded: $out"; fi
  says "$want" "$out"
}

# starts <command...>: a command that starts the app with --smoke
starts() {
  local out
  out=$(as_user timeout 120 xvfb-run -a "$@" 2>&1) || fail "$* did not start: $out"
  says 'SMOKE ready' "$out"
}

links() {
  if ldd "$@" | grep 'not found'; then fail "a library is missing"; fi
}

system() {
  local source off
  prepare
  if [ "$kind" = deb ]; then
    source=/etc/apt/sources.list.d/rokan.sources off='Enabled: no'
  else
    source=/etc/yum.repos.d/rokan.repo off='enabled=0'
  fi
  get /old/*."$kind"
  if [ "$kind" = deb ]; then echo "$off" >> "$source"; fi
  links /opt/rokan/rokan-desktop /opt/rokan/rokan
  display
  starts /opt/rokan/rokan-desktop --mock populated --smoke
  as_user rokan --version
  desktop-file-validate "/usr/share/applications/$id.desktop"
  grep -q x-scheme-handler/rokan /usr/share/applications/mimeinfo.cache || fail "rokan:// is not registered"
  [ "$(cat /opt/rokan/package)" = "$kind" ] || fail "/opt/rokan/package does not say $kind"
  as_user tar -xzf /new/*.tar.gz -C "$home"
  refused 'installed as a system package' as_user "$home/rokan-$version/setup.sh" install
  as_user mkdir -p "$home/.local/share/rokan"
  as_user touch "$home/.local/share/rokan/keep"
  sed -i "s/^enabled=1/$off/" "$source"
  get /new/*."$kind"
  if [ "$kind" = deb ]; then dpkg-query -W -f '${Version}\n' rokan; else rpm -q --qf '%{VERSION}\n' rokan; fi | grep -qx "$version" ||
    fail "the upgrade did not install $version"
  grep -qx "$off" "$source" || fail "the upgrade changed $source"
  starts /opt/rokan/rokan-desktop --mock populated --smoke
  if [ "$kind" = deb ]; then quiet apt-get remove -y rokan; else quiet dnf remove -y rokan; fi
  if [ -e /opt/rokan ] || [ -L /usr/bin/rokan ] || [ -e "/usr/share/applications/$id.desktop" ]; then fail "the package left files"; fi
  [ -e "$home/.local/share/rokan/keep" ] || fail "removing the package removed the data"
}

# unpack <directory of the packages>: prints the unpacked directory, new each time
unpack() {
  local dir
  dir=$(as_user mktemp -d "$home/un pack.XXXXXX")
  as_user tar -xzf "$1"/*.tar.gz -C "$dir"
  echo "$dir"/rokan-*
}

# killed <directory of the packages>: installs it over 0.0.1, killed before the first command that changes files, then
# before the second and so on, until a run gets through
killed() {
  local at=0 status tree
  while :; do
    at=$((at + 1))
    rm -rf "$home/.local"
    cp -a "$light/before" "$home/.local"
    tree=$home/again
    rm -rf "$tree"
    cp -a "$light/${1#/}" "$tree"
    echo 0 > "$light/count"
    echo "$at" > "$light/at"
    status=0
    shims=$light/shims as_user sh -c 'echo $$ > "$0/pid"; exec sh "$1" install' "$light" "$tree/setup.sh" > /dev/null 2>&1 || status=$?
    as_user "$data/rokan-app/current/rokan-desktop" --version > /dev/null || fail "killed at $at, the app does not open"
    [ -s "$data/applications/$id.desktop" ] || fail "killed at $at, the menu entry is gone"
    if [ "$status" = 0 ]; then break; fi
    rm -rf "$tree"
    cp -a "$light/${1#/}" "$tree"
    quiet as_user "$tree/setup.sh" install
    [ -z "$(find "$data/rokan-app" -name '.setup.*')" ] || fail "killed at $at, the next install left a staging directory"
  done
  if [ "$at" -lt 10 ]; then fail "setup.sh got through after $at stand-in calls"; fi
  echo "killed before each of $((at - 1)) commands"
}

user() {
  local out tree data name shims='' light
  prepare
  data=$home/.local/share
  tree=$(unpack /old)
  refused 'without sudo' "$tree/setup.sh" install
  refused 'does not start without these' as_user "$tree/setup.sh" install
  [ ! -e "$data/rokan-app" ] || fail "a refused install changed files"
  out=$(as_user "$tree/setup.sh" check 2>&1) || true
  out=$(sed -n 's/^  sudo //p' <<< "$out")
  echo "$out"
  # shellcheck disable=SC2086 # the command as a user would type it
  quiet $out -y
  out=$(as_user "$tree/setup.sh" check)
  [ -z "$out" ] || fail "the check still asks for something: $out"
  mv /usr/share/vulkan/icd.d /usr/share/vulkan/off
  out=$(as_user "$tree/setup.sh" check)
  says 'No Vulkan driver' "$out"
  says 'install mesa-vulkan-drivers' "$out"
  mv /usr/share/vulkan/off /usr/share/vulkan/icd.d
  light=$(mktemp -d)
  chmod 777 "$light"
  mkdir "$light/shims"
  printf '#!/bin/sh\necho glibc 2.31\n' > "$light/shims/getconf"
  chmod 755 "$light/shims" "$light/shims/getconf"
  shims=$light/shims refused 'needs glibc 2.35' as_user "$tree/setup.sh" check
  rm "$light/shims/getconf"

  display
  as_user mkdir -p "$home/.local/bin"
  as_user touch "$home/.local/bin/rokan"
  out=$(as_user "$tree/setup.sh" install)
  says 'was left alone' "$out"
  says 'is not in PATH' "$out"
  rm "$home/.local/bin/rokan"
  links "$data/rokan-app/current/rokan-desktop" "$data/rokan-app/current/rokan"
  starts "$data/rokan-app/current/rokan-desktop" --mock populated --smoke
  tree=$(unpack /new)
  as_user "$tree/setup.sh" install
  [ "$(readlink "$data/rokan-app/current")" = "$version" ] || fail "current is not $version"
  [ -x "$data/rokan-app/0.0.1/rokan-desktop" ] || fail "the old version is gone while it may run"
  as_user "$home/.local/bin/rokan" --version
  quiet as_user "$data/rokan-app/current/setup.sh" install
  desktop-file-validate "$data/applications/$id.desktop"
  grep -q x-scheme-handler/rokan "$data/applications/mimeinfo.cache" || fail "rokan:// is not registered"
  sed 's/ %u$/ --mock populated --smoke/' "$data/applications/$id.desktop" > "$light/smoke.desktop"
  chmod 644 "$light/smoke.desktop"
  # shellcheck disable=SC2016
  starts sh -c 'gio launch "$0" | grep -m 1 "^SMOKE ready"' "$light/smoke.desktop"

  as_user mkdir -p "$data/rokan" "$home/.config/autostart"
  as_user touch "$data/rokan/keep"
  as_user cp "$data/applications/$id.desktop" "$home/.config/autostart"
  get /new/*."$kind"
  out=$(as_user "$(unpack /new)/setup.sh" install 2>&1) && fail "installed beside the system package"
  says 'installed twice' "$out"
  as_user sh -c "$(sed -n 's/^  //p' <<< "$out")"
  [ -x /opt/rokan/rokan-desktop ] || fail "uninstalling the user's copy removed the system package"
  if [ "$kind" = deb ]; then quiet apt-get remove -y rokan; else quiet dnf remove -y rokan; fi
  out=$(find "$home/.local" "$home/.config" ! -type d ! -name mimeinfo.cache)
  [ "$out" = "$data/rokan/keep" ] || fail "after uninstalling: $out"

  for name in old new; do
    tree=$(unpack "/$name")
    cp "$tree/rokan" "$tree/rokan-desktop"
    mv "$tree" "$light/$name"
  done
  rm -rf "$home/.local"
  cp -a "$light/old" "$home/again"
  quiet as_user "$home/again/setup.sh" install
  mv "$home/.local" "$light/before"
  for name in cp ln mkdir mktemp mv rm sed sync touch; do
    cat > "$light/shims/$name" <<SH
#!/bin/sh
count=\$((\$(cat $light/count) + 1))
echo "\$count" > $light/count
if [ "\$count" = "\$(cat $light/at)" ]; then kill -9 "\$(cat $light/pid)"; exit 1; fi
exec /usr/bin/$name "\$@"
SH
    chmod 755 "$light/shims/$name"
  done
  touch "$light/count"
  chmod 666 "$light/count"
  killed /new
  killed /old
}

if [ "${1:-}" = --inside ]; then
  version=$3
  "$2"
  exit
fi

[ $# -gt 0 ] && [ -d "$1" ] || { echo "usage: $0 <directory of the packages> [<image>...]" >&2; exit 2; }
root=$(cd "$(dirname "$0")/../../.." && pwd)
new=$(cd "$1" && pwd)
shift
if [ $# = 0 ]; then set -- debian:12 debian:13 ubuntu:22.04 ubuntu:24.04 ubuntu:26.04 fedora:40 fedora:latest; fi
tar=$(basename "$new"/Rokan-*-linux-*.tar.gz .tar.gz)
version=${tar#Rokan-}
version=${version%%-*}
arch=${tar##*-linux-}
platform=linux/amd64
[ "$arch" = x86_64 ] || platform=linux/arm64
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
docker run --rm -v "$root:/src:ro" -v "$new:/new:ro" -v "$work:/work" -e SOURCE_DATE_EPOCH=1700000000 -e DEBIAN_FRONTEND=noninteractive ubuntu:22.04 bash -euc '
  { apt-get update && apt-get install -y --no-install-recommends ca-certificates curl; } > /dev/null 2>&1
  mkdir /tmp/new
  tar -xzf /new/*.tar.gz --strip-components=1 -C /tmp/new
  dpkg-deb -x /new/*.deb /tmp/deb
  for name in old again; do
    /src/desktop/scripts/package-linux.sh 0.0.1 "$1" /tmp/new /tmp/new/agents /tmp/deb/etc/apt/keyrings/rokan.asc "/work/$name"
  done
  diff -r /work/old /work/again
  chown -R "$2" /work # on a Linux host, root owns what the container writes
' bash "$arch" "$(id -u):$(id -g)"
rm -rf "$work/again"
for image in "$@"; do
  for mode in system user; do
    echo "== $image $mode"
    docker run --rm --init --platform "$platform" -v "$work/old:/old:ro" -v "$new:/new:ro" -v "$root/desktop/scripts/tests/package-linux.sh:/test.sh:ro" \
      "$image" bash /test.sh --inside "$mode" "$version" || fail "$image $mode"
  done
done
echo "OK: $version for $arch on $*"
