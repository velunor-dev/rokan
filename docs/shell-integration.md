# Shell integration

Shell integration lets your shell tell Rokan where each prompt starts, when a command starts and
ends and with what status, and which directory the shell is in. With it you can jump between
prompts with Command-Up Arrow and Command-Down Arrow (Ctrl+Shift+Up and Ctrl+Shift+Down on
Windows), and Rokan can report the result of the last command.

## Turning it on

- **Local terminals** always start with shell integration when your login shell is bash, zsh or
  fish. Other shells start as before.
- **SSH hosts** have it off by default. Turn on "Shell integration" in the window that edits the host;
  it applies from the next shell you open there.

Rokan starts your login shell with a small script attached. Nothing is installed on the server:
bash gets the script as its startup file, zsh reads it from a temporary directory that it deletes
right away, and fish gets it as an extra command. Your own startup files are read as usual.

## What each shell gets

- **bash 4.4 and later**: prompt marks, command start and end with the exit status, and the
  current directory.
- **bash 3.2 to 4.3** (including the bash that comes with macOS): prompt marks and the current
  directory only. These versions cannot report when a command starts, so Rokan does not learn
  whether a command succeeded.
- **zsh**: prompt marks, command start and end with the exit status, and the current directory.
- **fish 3**: the same as zsh. **fish 4** and later send all of this themselves, so Rokan adds
  nothing.

## Known limitations

- With shell integration, bash runs as an interactive shell that reads the login files itself
  (`/etc/profile`, then the first of `~/.bash_profile`, `~/.bash_login`, `~/.profile`). It is not
  a real login shell: `shopt login_shell` is off, `~/.bash_logout` is not read when you leave, and
  `$0` has no leading `-`. Before your interactive bash starts, Rokan runs two short `bash -c`
  helpers (a check and the start itself); both read the file named by `BASH_ENV` if it is set in
  the session's environment.
- In bash, nothing is installed when `PROMPT_COMMAND`, `PS1` or `PS0` is read-only. A
  `PROMPT_COMMAND` array with gaps in its indexes is rebuilt without the gaps, so its elements get
  new indexes. A prompt hook that replaces `PS0` at every prompt removes the command-start mark, and
  Rokan then shows no command results.
- If zsh never reads Rokan's temporary startup file (for example a system `/etc/zshenv` that turns
  off the other startup files, or a connection that drops in its first moments), a small directory
  with one file is left in the system's temporary directory.
- zsh runs the system `/etc/zshenv` while `ZDOTDIR` still points at Rokan's temporary directory
  (your own startup files see the original value), so a system `zshenv` that derives a path from
  `ZDOTDIR` gets the temporary one.
- When you connect with shell integration on, the server does not print its welcome message, so
  Rokan prints the readable `/run/motd.dynamic`, `/etc/motd` and `/etc/motd.d/*` itself (unless
  `~/.hushlogin` exists). The "Last login" line, other messages from the login system and welcome
  text kept elsewhere do not appear, and a file found in two of these places is printed twice.
- Do not turn it on for servers whose login shell is not a normal Unix shell: restricted shells,
  Windows servers, the command line of network devices, or accounts that run a fixed command. If
  the server refuses Rokan's start command, Rokan opens a plain shell once and says so. If the
  session ends within five seconds of starting with an error exit status (or none at all), Rokan
  prints a note saying to turn the option off; if it just hangs, or ends quickly but reports
  success, there is no note, and you turn the option off for that host yourself.
- If your login shell is not bash, zsh or fish, or bash runs in POSIX mode (for example with
  `POSIXLY_CORRECT` set) or cannot use process substitution, you get a plain login shell; on a
  server Rokan prints one line saying so.
- Integration stops working when a startup file replaces `precmd_functions` in zsh, or sets
  `PROMPT_COMMAND` again at every prompt in bash. In zsh, a hook that sets `PS1` again at every
  prompt leaves the first prompt without a mark. In bash, an `ERR` trap runs once more for each
  command that fails.
- Directory names that are not valid UTF-8 are not reported. Directory reports from other tools
  that do not encode the path are ignored or cut short when the path contains `;` or control
  characters. A directory report longer than 4096 bytes is ignored. The reported directory is only
  what the shell says; it does not identify the host.
- A jump scrolls the prompt's line to the top of the view and only lands on prompts that have
  scrolled up out of the screen, since the ones on the screen are already in view. Going up
  does nothing when there is no earlier prompt; going down scrolls to the bottom when there is no
  later one.
- Jumping between prompts can be off by one line or miss one prompt: when the cursor waits at the
  very end of a line as the prompt starts, when a program rewrites a prompt in place without
  clearing it, or, in fish 3, when fish erases and redraws the prompt (for example after a window
  resize).

## Installing it by hand

If you would rather not use the option, or start shells some other way, paste the block for your
shell at the end of its startup file. If the option is also on, the script is not installed twice.

bash, in `~/.bashrc`:

```bash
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
```

zsh, in `~/.zshrc`:

```zsh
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
```

fish, in `~/.config/fish/config.fish`:

```fish
if string match -qr -- "^[0-3]\." "$version"; and not functions -q __rokan_prompt
    function __rokan_prompt --on-event fish_prompt
        set -l __rokan_status $status
        printf "\e]7;file://%s%s\a\e]133;A\a" "$hostname" (string escape --style=url -- $PWD)
        return $__rokan_status
    end
    function __rokan_preexec --on-event fish_preexec
        set -l __rokan_status $status
        printf "\e]133;C\a"
        return $__rokan_status
    end
    function __rokan_postexec --on-event fish_postexec
        set -l __rokan_status $status
        printf "\e]133;D;%s\a" $__rokan_status
        return $__rokan_status
    end
end
```
