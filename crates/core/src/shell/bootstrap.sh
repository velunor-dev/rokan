# POSIX sh bootstrap for local and remote shell integration. mod.rs supplies B, Z
# and F (hooks), s (shell path) and r (nonempty for SSH). See mod.rs for login limits.
#
# Probe both process substitution and POSIX mode: Bash can accept the former
# while ignoring --rcfile in the latter. Keep BASH_ENV out of both bash -c calls.
# Pass the original ZDOTDIR to the temporary .zshenv so it can restore startup paths.
case $s in /*) [ -x "$s" ] || s=/bin/sh ;; *) s=/bin/sh ;; esac
if [ -n "$r" ] && [ ! -e "$HOME/.hushlogin" ]; then
  for f in /run/motd.dynamic /etc/motd /etc/motd.d/*; do
    [ -f "$f" ] && [ -r "$f" ] && cat "$f"
  done
fi
case ${s##*/} in
bash)
  BASH_ENV= "$s" -c 'case $SHELLOPTS in *posix*) exit 1 ;; esac; : <(:)' 2>/dev/null &&
    BASH_ENV= exec "$s" -c '[ "$2" ] && export BASH_ENV="$3" || unset BASH_ENV; exec "$0" --rcfile <(printf %s "$1")' "$s" "$B" "${BASH_ENV+x}" "${BASH_ENV-}" ;;
zsh)
  if d=$(mktemp -d 2>/dev/null); then
    if printf %s "$Z" >"$d/.zshenv"; then
      [ "${ZDOTDIR+x}" ] && { __rokan_zdotdir=$ZDOTDIR; export __rokan_zdotdir; }
      ZDOTDIR=$d
      export ZDOTDIR
      exec "$s" -l
    fi
    rm -f "$d/.zshenv"
    rmdir "$d"
  fi ;;
fish) exec "$s" -l -C "$F" ;;
esac
[ -n "$r" ] && printf '%s\n' 'Rokan: shell integration did not start for this shell (it supports bash, zsh and fish); continuing without it.'
exec "$s" -l
