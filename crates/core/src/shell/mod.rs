//! Assemble local and remote shell integration for OSC 133 and OSC 7.
//!
//! Keep scripts printable ASCII with no heredocs or multiline literals: assembly
//! strips leading whitespace, blank lines and comment lines. Keep manual install
//! blocks synchronized with shell-integration.md. The login shell may expand history
//! or reject multiline quoting. Octal escapes and sh printf keep the payload one
//! inert word without relying on base64 or sshd accepting environment variables.
//! Stay within 8000 bytes for Dropbear.
//! shortcut: bash runs as an interactive non-login shell that reads the login files itself (no
//! `shopt login_shell`, no ~/.bash_logout, no leading `-` in `$0`), and zsh leaves its temporary
//! directory behind when it never reads the .zshenv there; ask for the shell first over another
//! channel if users need a true login shell or no trace in the server's temporary directory.
//! shortcut: the welcome message sshd shows for a plain shell is replaced by printing the readable
//! /run/motd.dynamic, /etc/motd and /etc/motd.d/* unless ~/.hushlogin exists; the "last login" line
//! and other PAM output are lost and a file in two of those places prints twice, upgrade if users
//! miss them.
//! shortcut: the only fallback is the SSH session's single retry with a plain shell when the server
//! refuses the command; a server that accepts it but cannot run it (restricted shells, Windows,
//! network devices, forced commands) ends or hangs the session with no retry, so the option stays
//! off by default; revisit if such servers turn up often.

use std::fmt::Write;

use rokan_collect::quote;

const BOOTSTRAP: &str = include_str!("bootstrap.sh");
const BASH: &str = include_str!("bash.sh");
const ZSH: &str = include_str!("zsh.zsh");
const FISH: &str = include_str!("fish.fish");

pub const REFUSED: &str = "\r\nRokan: shell integration could not start on this server; continuing with a plain shell.\r\n";
pub const ENDED_EARLY: &str = "\r\nRokan: the session ended right after it started with shell integration. If this server cannot run it, turn off \"Shell integration\" in the connection's settings.\r\n";

pub fn remote_command() -> String {
    command(&script("s=${SHELL:-/bin/sh} r=1"))
}

pub fn local_script() -> String {
    script("s=$0 r=")
}

fn command(script: &str) -> String {
    let mut out = String::from(r#"exec sh -c 'eval "$(printf %b "$0")"' '"#);
    for byte in script.bytes() {
        if matches!(byte, b'\'' | b'\\' | b'!') || !(b' '..=b'~').contains(&byte) {
            write!(out, "\\0{byte:03o}").unwrap();
        } else {
            out.push(char::from(byte));
        }
    }
    out.push('\'');
    out
}

fn script(head: &str) -> String {
    let quoted = |text| quote(&strip(text));
    format!("B={}\nZ={}\nF={}\n{head}\n{}", quoted(BASH), quoted(ZSH), quoted(FISH), strip(BOOTSTRAP))
}

fn strip(text: &str) -> String {
    text.lines()
        .map(str::trim_start)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .flat_map(|line| [line, "\n"])
        .collect()
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn bash_env_is_only_restored_for_the_interactive_shell() {
        let script = local_script();
        let bash = script.split_once("\nbash)\n").unwrap().1.split_once("\nzsh)").unwrap().0;
        assert_eq!(bash.matches(r#""$s" -c"#).count(), 2);
        assert!(bash.starts_with(r#"BASH_ENV= "$s" -c "#));
        assert!(bash.contains(r#"BASH_ENV= exec "$s" -c "#));
        assert!(bash.contains(r#"[ "$2" ] && export BASH_ENV="$3" || unset BASH_ENV; exec "$0" --rcfile"#));
        assert!(bash.ends_with(r#""${BASH_ENV+x}" "${BASH_ENV-}" ;;"#));
    }

    #[test]
    fn the_remote_command_is_inert_text() {
        let command = remote_command();
        assert!(command.len() <= 8000, "{} bytes", command.len());
        let (head, payload) = command.split_once("' '").unwrap();
        assert_eq!(head, r#"exec sh -c 'eval "$(printf %b "$0")""#);
        let payload = payload.strip_suffix('\'').unwrap();
        assert!(payload.bytes().all(|b| (b' '..=b'~').contains(&b) && b != b'\'' && b != b'!'));
        for (at, _) in payload.match_indices('\\') {
            let escape = &payload.as_bytes()[at + 1..at + 5];
            assert!(escape[0] == b'0' && escape[1..].iter().all(|d| (b'0'..=b'7').contains(d)));
        }
    }

    #[test]
    fn the_exec_wrapper_runs_a_script_through_every_local_shell() {
        let script = "printf '%s|' 'a b' \"it's\" '!' '\\' \"$((6*7))\" 'x\ny'; echo done";
        let (home, tmp) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut ran = Vec::new();
        for shell in ["/bin/sh", "/bin/dash", "/bin/bash", "/bin/zsh", "/bin/ksh", "/bin/csh", "/bin/tcsh"] {
            if !std::path::Path::new(shell).exists() {
                continue;
            }
            let output = Command::new("/usr/bin/env")
                .args([
                    "-i",
                    &format!("HOME={}", home.path().display()),
                    "PATH=/usr/bin:/bin",
                    "TERM=xterm-256color",
                    &format!("TMPDIR={}", tmp.path().display()),
                    "LC_ALL=en_US.UTF-8",
                    shell,
                    "-c",
                    &command(script),
                ])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&output.stdout), "a b|it's|!|\\|42|x\ny|done\n", "{shell}");
            ran.push(shell);
        }
        eprintln!("ran: {ran:?}");
        assert!(["/bin/sh", "/bin/bash", "/bin/zsh"].iter().all(|shell| ran.contains(shell)), "{ran:?}");
    }

    #[test]
    fn scripts_are_printable_ascii_without_heredocs() {
        for text in [BOOTSTRAP, BASH, ZSH, FISH] {
            assert!(text.bytes().all(|b| b == b'\n' || (b' '..=b'~').contains(&b)));
            assert!(!text.contains("<<"));
        }
    }

    #[test]
    fn the_manual_install_blocks_in_the_doc_are_the_scripts() {
        let doc = include_str!("../../../../docs/shell-integration.md");
        let block = |tag: &str| {
            let fence = format!("```{tag}");
            let lines: Vec<&str> = doc
                .lines()
                .skip_while(|line| line.trim() != fence)
                .skip(1)
                .take_while(|line| line.trim() != "```")
                .map(str::trim_start)
                .collect();
            assert!(!lines.is_empty(), "{tag}");
            lines
        };
        let manual = |script: &'static str| -> Vec<&'static str> {
            script
                .lines()
                .skip_while(|line| line.trim() != "# >>> manual install")
                .skip(1)
                .map(str::trim_start)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .collect()
        };
        assert_eq!(block("bash"), manual(BASH));
        assert_eq!(block("zsh"), manual(ZSH));
        assert_eq!(block("fish"), manual(FISH));
    }
}
