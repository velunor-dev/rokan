#!/bin/sh
# Installs this copy of Rokan for the current user, without root:
#   setup.sh install     move the directory of this file to <data>/rokan-app/<version> and make it the current version
#   setup.sh check       only check glibc and the system libraries
#   setup.sh uninstall   remove the app and keep its data
# <data> is $XDG_DATA_HOME, by default ~/.local/share. The website's installer and the updates inside the app both unpack
# the tar.gz and run this.
# Killed at any point, the app still opens: a version is complete and on disk before `current` names it, one rename
# replaces `current`, and a version that is installed again gets its files replaced one by one. Other versions stay,
# because a running copy still uses its files; the app removes them after it starts.
# The staging directory .setup.* is this script's own and a killed run's is removed by the next, so nothing may be
# unpacked under that name.
# The libraries that rokan-desktop opens at run time do not show in ldd. EGL and Wayland are required, a Vulkan driver is
# only asked for, since the app starts without one in an X11 session. GPUI needs one of the families in `fonts` (its
# text_system.rs) for the interface and panics without.
# shortcut: with a percent sign in the path of <data>, GNOME does not show the menu entry, because GLib looks the program
# up before it undoes %%. Start it through a script without one if that ever matters.
# The shell has read all of it before main runs, because install moves the file.
set -eu
version='@VERSION@'
id=dev.rokan.Rokan
here=$(cd "$(dirname "$0")" && pwd -P)
case ${XDG_DATA_HOME:-} in /*) data=$XDG_DATA_HOME ;; *) data=$HOME/.local/share ;; esac
case ${XDG_CONFIG_HOME:-} in /*) config=$XDG_CONFIG_HOME ;; *) config=$HOME/.config ;; esac
app=$data/rokan-app
command=$HOME/.local/bin/rokan
fonts='Adwaita Sans|Arial|Cantarell|DejaVu Sans|Helvetica|IBM Plex Sans|Lilex|Noto Sans|Segoe UI|Ubuntu'

fail() {
  printf '%s\n' "$@" >&2
  exit 1
}

if command -v apt-get > /dev/null; then
  system=apt
elif command -v dnf > /dev/null; then
  system=dnf
else
  system=
fi

# package <deb name> <rpm name>
package() {
  if [ "$system" = dnf ]; then packages="$packages $2"; else packages="$packages $1"; fi
}

to_install() {
  if [ -n "$system" ]; then echo "  sudo $system install$packages"; else echo "  $packages (names on Debian and Ubuntu)"; fi
}

check() {
  glibc=$(getconf GNU_LIBC_VERSION 2> /dev/null) || glibc=
  glibc=${glibc#glibc }
  minor=${glibc#2.}
  if [ "$glibc" = "$minor" ] || [ "${minor%%.*}" -lt 35 ]; then
    fail "Rokan needs glibc 2.35 or later, as in Ubuntu 22.04, Debian 12 and Fedora 40. This system has ${glibc:-another C library}."
  fi
  linked=$(ldd "$here/rokan-desktop" "$here/rokan" 2>&1) || fail "Rokan cannot run on this computer ($(uname -m)):" "$linked"
  missing=$(printf '%s\n' "$linked" | sed -n 's/^[[:space:]]*\([^ ]*\) => not found.*/\1/p' | sort -u)
  case $(uname -m) in x86_64) kind=x86-64 ;; *) kind=AArch64 ;; esac
  cache=$(PATH=$PATH:/usr/sbin:/sbin ldconfig -p)
  for library in libEGL.so.1 libwayland-client.so.0 libwayland-egl.so.1 libvulkan.so.1; do
    printf '%s\n' "$cache" | grep -q "^[[:space:]]*$library (libc6,$kind" || missing="$missing $library"
  done
  packages=
  required=
  for library in $missing; do
    if [ "$library" = libvulkan.so.1 ]; then
      package libvulkan1 vulkan-loader
      continue
    fi
    case $library in
      libEGL.so.1) package libegl1 libglvnd-egl ;;
      libgcc_s.so.1) package libgcc-s1 libgcc ;;
      libwayland-client.so.0) package libwayland-client0 libwayland-client ;;
      libwayland-egl.so.1) package libwayland-egl1 libwayland-egl ;;
      libxcb.so.1) package libxcb1 libxcb ;;
      libxkbcommon-x11.so.0) package libxkbcommon-x11-0 libxkbcommon-x11 ;;
      libxkbcommon.so.0) package libxkbcommon0 libxkbcommon ;;
    esac
    required="$required $library"
  done
  if ! command -v fc-list > /dev/null; then package fontconfig fontconfig; fi
  if ! fc-list : family 2> /dev/null | grep -Eq "(^|,)($fonts)(,|\$)"; then
    package fonts-dejavu-core dejavu-sans-fonts
    required="$required fonts"
  fi
  driver=
  for file in /usr/share/vulkan/icd.d/*.json /usr/local/share/vulkan/icd.d/*.json /etc/vulkan/icd.d/*.json; do
    if [ -e "$file" ]; then driver=1; fi
  done
  if [ -z "$driver" ]; then package mesa-vulkan-drivers mesa-vulkan-drivers; fi
  if [ -n "$required" ]; then
    fail "Rokan does not start without these, which this system lacks:$required" "Install them, then run this again:" "$(to_install)"
  fi
  if [ -n "$packages" ]; then
    echo "No Vulkan driver was found. Without one Rokan does not start in a Wayland session. To install it:"
    to_install
  fi
}

# link <target> <path>: replaces the link at path in one step.
link() {
  ln -s "$1" "$stage/link"
  mv -fT "$stage/link" "$2"
}

ours() {
  case $(readlink "$command") in "$app"/*) ;; *) return 1 ;; esac
}

refresh() {
  if command -v update-desktop-database > /dev/null; then
    update-desktop-database "$data/applications" || true
  elif [ "$1" = install ] && command -v xdg-mime > /dev/null; then
    xdg-mime default "$id.desktop" x-scheme-handler/rokan || true
  fi
}

install() {
  if [ -e /opt/rokan ]; then
    if [ -e "$app/current" ]; then
      fail "Rokan is installed twice: as a system package in /opt/rokan and for this user in $app." \
        "The applications menu and the rokan command open the copy of this user, which no longer updates." \
        "To keep only the system package, run this in a terminal. It removes the copy of this user and keeps the data:" \
        "  '$(printf '%s\n' "$app/current/setup.sh" | sed "s/'/'\\\\''/g")' uninstall"
    fi
    case $(cat /opt/rokan/package 2> /dev/null) in
      deb) update='sudo apt update && sudo apt install rokan' ;;
      rpm) update='sudo dnf upgrade --refresh rokan' ;;
      *) update='the software update of the system' ;;
    esac
    fail "Rokan is installed as a system package in /opt/rokan. Update it with:" "  $update"
  fi
  check
  mkdir -p "$app" "$data/applications" "${command%/*}"
  rm -rf "$app"/.setup.*
  stage=$(mktemp -d "$app/.setup.XXXXXX")
  trap 'rm -rf "$stage"' EXIT
  trap 'exit 1' HUP INT TERM
  target=$app/$version
  if [ "$here" != "$(cd "$target" 2> /dev/null && pwd -P)" ]; then
    mv "$here" "$stage/new"
    sync -f "$stage"
    if [ -d "$target" ]; then
      (cd "$stage/new" && find . -type f) > "$stage/files"
      while IFS= read -r file; do
        mkdir -p "$target/${file%/*}"
        mv -f "$stage/new/$file" "$target/$file"
      done < "$stage/files"
    else
      mv "$stage/new" "$target"
    fi
  fi
  link "$version" "$app/current"

  if ours || ! { [ -e "$command" ] || [ -L "$command" ]; }; then
    link "$app/current/rokan" "$command"
  else
    echo "$command is something else and was left alone. The command line tool is $app/current/rokan."
  fi
  cp -R "$target/share/icons" "$data"
  touch "$data/icons/hicolor" # a newer directory makes GTK ignore an old icon cache
  # Quoted as an argument of Exec, then as a string of the file, in which %% is a percent sign.
  path=$(printf '%s\n' "$app/current/rokan-desktop" | sed -e 's/[\\"`$]/\\&/g' -e 's/\\/\\\\/g' -e 's/%/%%/g')
  entry=$target/share/applications/$id.desktop
  {
    sed '/^Exec=/,$d' "$entry"
    printf 'Exec="%s" %%u\n' "$path"
    sed '1,/^Exec=/d' "$entry"
  } > "$stage/entry"
  mv -f "$stage/entry" "$data/applications/$id.desktop"
  refresh install

  echo "Rokan $version is installed in $app. Open it from the applications menu."
  case ":$PATH:" in
    *":${command%/*}:"*) ;;
    *) echo "${command%/*} is not in PATH. Log in again or add it to PATH to use the rokan command." ;;
  esac
  if command -v fc-list > /dev/null && [ -z "$(fc-list :lang=zh)" ]; then
    packages=
    package fonts-noto-cjk google-noto-sans-cjk-vf-fonts
    echo "No font for Chinese, Japanese and Korean was found. To install one:"
    to_install
  fi
}

uninstall() {
  [ -d "$app" ] || fail "Rokan is not installed in $app."
  rm -f "$data/applications/$id.desktop" "$data"/icons/hicolor/*/apps/"$id.png"
  if grep -qs '^Exec=.*/rokan-app/current/' "$config/autostart/$id.desktop"; then rm -f "$config/autostart/$id.desktop"; fi
  if ours; then rm -f "$command"; fi
  refresh uninstall
  rm -rf "$app"
  echo "Rokan was removed. Its data is still in $data/rokan."
}

main() {
  if [ "$(id -u)" = 0 ]; then
    fail "Rokan installs for one user. Run this as that user, without sudo."
  fi
  case "$*" in
    install | check | uninstall) "$1" ;;
    *) fail "usage: $0 install | check | uninstall" ;;
  esac
}
main "$@"
