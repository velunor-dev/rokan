# Zsh integration. The bootstrap writes it as .zshenv into a temporary directory and starts a login
# zsh with ZDOTDIR pointing there. Before anything else it removes that file and directory, puts
# ZDOTDIR back (the value kept in __rokan_zdotdir, or unset) and reads the user's own
# ${ZDOTDIR:-$HOME}/.zshenv, so the later startup files and the history file are the user's usual
# ones (a ZDOTDIR set in that .zshenv is followed). If zsh never reads this file (a global
# /etc/zshenv that turns off further startup files, or a connection cut in its first moments), the
# temporary directory with this one small file stays behind.
# The part after the manual-install line also works pasted into ~/.zshrc, and is skipped when
# __rokan_precmd already exists. It adds a one-time __rokan_install to precmd_functions; at the
# first prompt, after every startup file, that moves __rokan_precmd to the end of precmd_functions
# and __rokan_preexec to the end of preexec_functions, so the hooks run after the user's own, and
# calls __rokan_precmd itself (zsh does not run hooks added during the round). __rokan_precmd sends
# 133;D with the last status and OSC 7 with the working directory, every byte outside
# A-Za-z0-9/._~- written as %XX under LC_ALL=C, and when PROMPT_PERCENT is on and PS1 has no
# 133;A, puts it in front of PS1 inside %{ %}. __rokan_preexec sends 133;C. The hooks run under
# `emulate -L zsh`, so options such as KSH_ARRAYS or SH_WORD_SPLIT do not reach them.
# shortcut: a startup file that replaces precmd_functions drops the hooks, and a hook added after
# __rokan_install that resets PS1 at every prompt leaves the first prompt unmarked, keep until
# users report either.
command rm -f -- "$ZDOTDIR/.zshenv"
command rmdir -- "$ZDOTDIR"
if [[ -n ${__rokan_zdotdir+x} ]]; then
  ZDOTDIR=$__rokan_zdotdir
else
  unset ZDOTDIR
fi
unset __rokan_zdotdir
[[ -r ${ZDOTDIR:-$HOME}/.zshenv ]] && source "${ZDOTDIR:-$HOME}/.zshenv"
# >>> manual install
if (( ! ${+functions[__rokan_precmd]} )); then
  __rokan_precmd() {
    local __rokan_status=$? __rokan_percent=${options[promptpercent]}
    emulate -L zsh
    local LC_ALL=C __rokan_d= __rokan_c __rokan_i
    for (( __rokan_i = 1; __rokan_i <= $#PWD; __rokan_i++ )); do
      __rokan_c=$PWD[__rokan_i]
      case $__rokan_c in
        ([A-Za-z0-9/._~-]) __rokan_d+=$__rokan_c ;;
        (*) __rokan_d+=%${(l:2::0:)$(( [##16] #__rokan_c ))} ;;
      esac
    done
    printf "\033]133;D;%s\007\033]7;file://%s%s\007" "$__rokan_status" "$HOST" "$__rokan_d"
    if [[ $__rokan_percent == on && $PS1 != *"133;A"* ]]; then
      PS1=$'%{\033]133;A\007%}'$PS1
    fi
    return 0
  }
  __rokan_preexec() {
    local __rokan_status=$?
    emulate -L zsh
    printf "\033]133;C\007"
    return $__rokan_status
  }
  __rokan_install() {
    local __rokan_status=$?
    emulate -L zsh
    precmd_functions=(${precmd_functions:#__rokan_install} __rokan_precmd)
    preexec_functions+=(__rokan_preexec)
    () { return $1 } $__rokan_status
    __rokan_precmd
  }
  precmd_functions+=(__rokan_install)
fi
