# Bash prompt hooks for the bootstrap rcfile and manual installation.
# Read login files explicitly (see mod.rs). Preserve the user's status and run
# their PROMPT_COMMAND between hooks, including sparse arrays on Bash 5.1+.
# Probe assignments in a subshell: readonly variables can otherwise terminate
# the shell under set -e. Keep unset paths safe under set -u and encode OSC 7
# bytewise in the C locale. Before Bash 4.4 there is no PS0 command-start mark.
# shortcut: a startup file that resets PROMPT_COMMAND at every prompt drops the hooks, and an ERR
# trap fires once more for each failing command (__rokan_precmd returns that status), keep until
# users report either.
[ -r /etc/profile ] && . /etc/profile
for __rokan_f in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
  if [ -r "$__rokan_f" ]; then
    . "$__rokan_f"
    break
  fi
done
unset __rokan_f
# >>> manual install
if ! declare -F __rokan_precmd >/dev/null && (PROMPT_COMMAND= PS1= PS0=) 2>/dev/null; then
  __rokan_precmd() {
    local __rokan_status=$? LC_ALL=C __rokan_p=${PWD-} __rokan_d= __rokan_c __rokan_i=0
    while [ "$__rokan_i" -lt "${#__rokan_p}" ]; do
      __rokan_c=${__rokan_p:__rokan_i:1}
      case $__rokan_c in
        [A-Za-z0-9/._~-]) ;;
        *) printf -v __rokan_c %d "'$__rokan_c"; printf -v __rokan_c %%%02X "$((__rokan_c & 255))" ;;
      esac
      __rokan_d+=$__rokan_c
      __rokan_i=$((__rokan_i + 1))
    done
    printf "\033]133;D;%s\007\033]7;file://%s%s\007" "$__rokan_status" "${HOSTNAME-}" "$__rokan_d"
    return "$__rokan_status"
  }
  __rokan_prompt() {
    local __rokan_status=$?
    case ${PS1-} in
      *"133;A"*) ;;
      *) PS1="\[\033]133;A\007\]${PS1-}" ;;
    esac
    return "$__rokan_status"
  }
  if ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 501)) && [[ ${PROMPT_COMMAND[@]@a} == *a* ]]; then
    PROMPT_COMMAND=(__rokan_precmd "${PROMPT_COMMAND[@]}" __rokan_prompt)
  else
    PROMPT_COMMAND=__rokan_precmd$'\n'${PROMPT_COMMAND:+$PROMPT_COMMAND$'\n'}__rokan_prompt
  fi
  if ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404)); then
    PS0=${PS0-}"\033]133;C\007"
  fi
fi
