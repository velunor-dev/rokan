//! Local PTY shell integration on macOS with an empty environment and temporary
//! HOME and TMPDIR. Send Return separately from bracketed paste and match output
//! absent from the echoed command. Canonicalize HOME before comparing OSC 7 paths.
//! Wrap mktemp to track zsh leftovers because macOS mktemp -d can ignore TMPDIR.

#![cfg(target_os = "macos")]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rokan_core::shell::local_script;
use rokan_term::palette::Palette;
use rokan_term::pty::LocalPty;
use rokan_term::session::{TermEvent, TermSize, Terminal, outbound_channel};
use tempfile::TempDir;

const SIZE: TermSize = TermSize {
    cols: 160,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};

struct Shell {
    terminal: Arc<Terminal>,
    pty: Option<LocalPty>,
    events: Arc<Mutex<Vec<TermEvent>>>,
    home: PathBuf,
    tmp: PathBuf,
    _root: TempDir,
}

impl Drop for Shell {
    fn drop(&mut self) {
        if let Some(pty) = self.pty.take() {
            pty.shutdown();
        }
    }
}

fn root() -> (TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(root.path()).unwrap();
    let (home, tmp) = (base.join("h é;%x"), base.join("tmp"));
    fs::create_dir(&home).unwrap();
    fs::create_dir(&tmp).unwrap();
    (root, home, tmp)
}

fn start(shell: &str, files: &[(&str, &str)], env: &[String]) -> Shell {
    start_in(root(), shell, files, env)
}

fn start_in((root, home, tmp): (TempDir, PathBuf, PathBuf), shell: &str, files: &[(&str, &str)], env: &[String]) -> Shell {
    for (name, text) in files {
        let path = home.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let events: Arc<Mutex<Vec<TermEvent>>> = Arc::default();
    let sink = events.clone();
    let (tx, rx) = outbound_channel(64);
    let callback = move |event| {
        if event != TermEvent::Wakeup {
            sink.lock().unwrap().push(event);
        }
    };
    let terminal = Terminal::new(SIZE, Palette::default(), 1000, tx, Box::new(callback));
    let mut args = vec![
        "-i".to_owned(),
        format!("HOME={}", home.display()),
        "PATH=/usr/bin:/bin".to_owned(),
        "TERM=xterm-256color".to_owned(),
        format!("TMPDIR={}", tmp.display()),
        "LC_ALL=en_US.UTF-8".to_owned(),
    ];
    args.extend(env.iter().cloned());
    args.extend(["/bin/sh".to_owned(), "-c".to_owned(), local_script(), shell.to_owned()]);
    let pty = LocalPty::spawn(terminal.clone(), rx, Some(("/usr/bin/env".into(), args)), Some(home.clone()), vec![]).unwrap();
    Shell {
        terminal,
        pty: Some(pty),
        events,
        home,
        tmp,
        _root: root,
    }
}

fn decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            out.push(u8::from_str_radix(&path[at + 1..at + 3], 16).unwrap());
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

impl Shell {
    fn wait_until(&self, what: &str, condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "not reached within 10 s: {what}\n{}\n{:?}",
                self.screen(),
                self.events()
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn screen(&self) -> String {
        common::rows(&self.terminal).join("\n")
    }

    fn events(&self) -> Vec<TermEvent> {
        self.events.lock().unwrap().clone()
    }

    fn ends(&self) -> usize {
        self.events().iter().filter(|event| matches!(event, TermEvent::CommandEnd(_))).count()
    }

    fn urls(&self) -> Vec<String> {
        self.events()
            .into_iter()
            .filter_map(|event| match event {
                TermEvent::WorkingDirectory(url) => Some(url),
                _ => None,
            })
            .collect()
    }

    fn dirs(&self) -> Vec<String> {
        self.urls().iter().map(|url| path(url)).collect()
    }

    fn at_prompt(&self) -> bool {
        self.screen().lines().rfind(|line| !line.is_empty()).is_some_and(|line| line.ends_with("rk>"))
    }

    fn wait_screen(&self, text: &str) {
        self.wait_until(text, || self.screen().contains(text));
    }

    fn wait_prompt(&self) {
        self.wait_until("a prompt", || self.at_prompt());
    }

    fn send(&self, line: &str) {
        assert!(self.terminal.text(line));
        assert!(self.terminal.text("\r"));
    }

    fn run(&self, line: &str) {
        let ends = self.ends();
        self.send(line);
        let echo = format!("rk> {line}");
        self.wait_until(line, || {
            let screen = self.screen();
            let rows: Vec<&str> = screen.lines().filter(|row| !row.is_empty()).collect();
            let prompt_after_echo = rows
                .iter()
                .rposition(|row| row.ends_with(&echo))
                .is_some_and(|at| at + 1 < rows.len() && rows[rows.len() - 1].ends_with("rk>"));
            self.ends() > ends && prompt_after_echo
        });
    }

    fn jumps_to_a_prompt(&self) {
        self.send("seq 60");
        self.wait_until("seq output and a prompt", || self.screen().lines().any(|line| line == "60") && self.at_prompt());
        assert!(self.terminal.jump_prompt(false));
        let screen = self.screen();
        assert!(screen.starts_with("rk> "), "{screen}");
    }

    fn home_dir(&self) -> String {
        self.home.to_str().unwrap().to_owned()
    }

    fn tmp_is_empty(&self) {
        assert_eq!(fs::read_dir(&self.tmp).unwrap().count(), 0, "{}", self.tmp.display());
    }
}

fn fake_mktemp((_, home, _): &(TempDir, PathBuf, PathBuf), body: &str) -> String {
    let bin = home.parent().unwrap().join("bin");
    fs::create_dir(&bin).unwrap();
    fs::write(bin.join("mktemp"), format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(bin.join("mktemp"), fs::Permissions::from_mode(0o755)).unwrap();
    format!("PATH={}:/usr/bin:/bin", bin.display())
}

fn path(url: &str) -> String {
    let rest = url.strip_prefix("file://").unwrap();
    decode(&rest[rest.find('/').unwrap()..])
}

#[test]
fn zsh_reports_directory_prompts_and_command_results() {
    let shell = start("/bin/zsh", &[(".zshrc", "PS1='rk> '\n")], &[]);
    shell.wait_prompt();
    shell.wait_until("home directory", || shell.dirs().contains(&shell.home_dir()));
    shell.run("cd /usr/bin");
    shell.wait_until("/usr/bin", || shell.dirs().iter().any(|dir| dir == "/usr/bin"));
    let from = shell.events().len();
    shell.run("true");
    let events = shell.events()[from..].to_vec();
    let start = events.iter().position(|event| *event == TermEvent::CommandStart).unwrap();
    assert!(events[start..].contains(&TermEvent::CommandEnd(Some(0))), "{events:?}");
    let from = shell.events().len();
    shell.run("false");
    assert!(shell.events()[from..].contains(&TermEvent::CommandEnd(Some(1))));
    shell.jumps_to_a_prompt();
}

#[test]
fn zsh_restores_zdotdir_and_leaves_no_files() {
    let dirs = root();
    let made = dirs.1.parent().unwrap().join("made");
    let record = format!(
        "d=$(/usr/bin/mktemp \"$@\") && printf '%s\\n' \"$d\" >>'{}' && printf '%s\\n' \"$d\"",
        made.display()
    );
    let path = fake_mktemp(&dirs, &record);
    let files = [(".zshenv", "echo env-$((6*7))\n"), (".zshrc", "echo rc-$((6*7))\n")];
    let shell = start_in(dirs, "/bin/zsh", &files, &[path]);
    shell.wait_screen("env-42");
    shell.wait_screen("rc-42");
    shell.send(r#"print -r -- "zd=${ZDOTDIR-unset} hist=$HISTFILE""#);
    shell.wait_screen("zd=unset hist=");
    let screen = shell.screen();
    let hist = screen.lines().find_map(|line| line.strip_prefix("zd=unset hist=")).unwrap();
    assert_eq!(hist, format!("{}/.zsh_history", shell.home_dir()));
    let made = fs::read_to_string(made).unwrap();
    assert_eq!(made.lines().count(), 1, "{made}");
    assert!(!Path::new(made.trim_end()).exists(), "{made}");
    shell.tmp_is_empty();
    for entry in fs::read_dir(&shell.home).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        assert!(
            [".zshenv", ".zshrc"].contains(&name.as_str()) || name.starts_with(".zsh_history") || name.starts_with(".zcompdump"),
            "{name}"
        );
    }
}

#[test]
fn zsh_follows_a_zdotdir_set_in_the_users_zshenv() {
    let files = [(".zshenv", "ZDOTDIR=$HOME/cfg\n"), ("cfg/.zshrc", "echo cfg-$((6*7)); PS1='rk> '\n")];
    let shell = start("/bin/zsh", &files, &[]);
    shell.wait_screen("cfg-42");
    shell.wait_prompt();
    shell.run("false");
    assert!(shell.events().contains(&TermEvent::CommandEnd(Some(1))));
}

#[test]
fn zsh_survives_ksh_arrays_and_a_reset_prompt() {
    let shell = start("/bin/zsh", &[(".zshrc", "setopt KSH_ARRAYS SH_WORD_SPLIT\nprecmd() { PS1='rk> ' }\n")], &[]);
    shell.wait_prompt();
    shell.run("true");
    shell.run("echo ok-$((6*7))");
    let screen = shell.screen();
    assert!(screen.contains("ok-42") && !screen.to_lowercase().contains("rokan"), "{screen}");
    shell.jumps_to_a_prompt();
}

#[test]
fn zsh_leaves_the_prompt_alone_without_prompt_percent() {
    let shell = start("/bin/zsh", &[(".zshrc", "unsetopt PROMPT_PERCENT\nPS1='rk> '\n")], &[]);
    shell.wait_prompt();
    shell.run("false");
    let screen = shell.screen();
    assert!(screen.trim_end().ends_with("rk> false\nrk>") && !screen.contains("%{"), "{screen}");
    assert!(shell.events().contains(&TermEvent::CommandEnd(Some(1))));
}

#[test]
fn zsh_without_mktemp_still_logs_in() {
    let dirs = root();
    let called = dirs.1.parent().unwrap().join("called");
    let path = fake_mktemp(&dirs, &format!("printf '%s\\n' called >>'{}'; exit 1", called.display()));
    let shell = start_in(dirs, "/bin/zsh", &[], &[path]);
    shell.send("echo ok-$((6*7))");
    shell.wait_screen("ok-42");
    assert_eq!(fs::read_to_string(called).unwrap(), "called\n");
    let events = shell.events();
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, TermEvent::WorkingDirectory(_) | TermEvent::CommandEnd(_))),
        "{events:?}"
    );
    shell.tmp_is_empty();
}

#[test]
fn the_manual_snippet_and_the_bootstrap_install_once() {
    let script = include_str!("../src/shell/zsh.zsh");
    let snippet = &script[script.find("# >>> manual install").unwrap()..];
    let zshrc = format!("PS1='rk> '\n{snippet}");
    let shell = start("/bin/zsh", &[(".zshrc", &zshrc)], &[]);
    shell.wait_prompt();
    shell.run("false");
    shell.run("echo ok-$((6*7))");
    shell.wait_screen("ok-42");
    let ends = shell.events().into_iter().filter(|event| *event == TermEvent::CommandEnd(Some(1))).count();
    assert_eq!(ends, 1);
}

#[test]
fn bash_env_is_not_sourced_and_reaches_the_interactive_shell_unchanged() {
    let dirs = root();
    let file = "env 'single' \"double\"";
    let value = dirs.1.join(file);
    let profile = r#"printf '%s' "$BASH_ENV" > "$HOME/value"
PS1='rk> '
"#;
    let shell = start_in(
        dirs,
        "/bin/bash",
        &[(".bash_profile", profile), (file, r#": > "$HOME/sourced""#)],
        &[format!("BASH_ENV={}", value.display())],
    );
    shell.wait_prompt();
    assert_eq!(fs::read(shell.home.join("value")).unwrap(), value.as_os_str().as_encoded_bytes());
    assert!(!shell.home.join("sourced").exists());
}

#[test]
fn bash_reports_directory_and_prompts() {
    let shell = start("/bin/bash", &[(".bash_profile", "PS1='rk> '\necho profile-$((6*7))\n")], &[]);
    shell.wait_screen("profile-42");
    shell.wait_prompt();
    shell.wait_until("home directory", || shell.dirs().contains(&shell.home_dir()));
    shell.jumps_to_a_prompt();
    shell.terminal.scroll_to_bottom();
    shell.send("echo ok-$((6*7))");
    shell.wait_screen("ok-42");
    assert!(!shell.events().contains(&TermEvent::CommandStart));
}

#[test]
fn bash_keeps_the_users_prompt_command_and_status() {
    let profile = "set -u\nunset HOSTNAME\nPROMPT_COMMAND='last=$?;'\nPS1='[$last] rk> '\n";
    let shell = start("/bin/bash", &[(".bash_profile", profile)], &[]);
    shell.wait_prompt();
    shell.send("false");
    shell.wait_screen("rk> false\n[1] rk>");
    shell.wait_prompt();
    shell.send("true");
    shell.wait_screen("rk> true\n[0] rk>");
    shell.wait_until("home directory", || shell.dirs().contains(&shell.home_dir()));
    let screen = shell.screen();
    assert!(!screen.contains("unbound variable") && !screen.contains("syntax error"), "{screen}");
}

#[test]
fn bash_runs_commands_with_readonly_prompt_or_without_process_substitution() {
    for (profile, env, forbidden) in [
        ("PROMPT_COMMAND=:\nreadonly PROMPT_COMMAND\nPS1='rk> '\n", vec![], &["readonly"][..]),
        ("PS1='rk> '\n", vec!["POSIXLY_CORRECT=y".to_owned()], &["syntax error", "Rokan:"][..]),
    ] {
        let shell = start("/bin/bash", &[(".bash_profile", profile)], &env);
        shell.send("echo ok-$((6*7))");
        shell.wait_screen("ok-42");
        let screen = shell.screen();
        for message in forbidden {
            assert!(!screen.contains(message), "{profile}: {screen}");
        }
    }
}

#[test]
fn bash_survives_errexit_with_a_readonly_prompt() {
    let shell = start("/bin/bash", &[(".bash_profile", "readonly PS1='rk> '\nset -e\n")], &[]);
    shell.wait_prompt();
    shell.send("seq $((6*10))");
    shell.wait_until("seq output and a prompt", || {
        shell.screen().lines().any(|line| line == "60") && shell.at_prompt()
    });
    assert!(!shell.terminal.jump_prompt(false), "{}", shell.screen());
    let events = shell.events();
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, TermEvent::WorkingDirectory(_) | TermEvent::CommandEnd(_))),
        "{events:?}"
    );
}

#[test]
fn shells_encode_every_unsafe_byte_of_the_directory() {
    for (program, startup) in [("/bin/bash", ".bash_profile"), ("/bin/zsh", ".zshrc")] {
        let files = [(startup, "PS1='rk> '\ncd \"$HOME/中 a;b%\"\n"), ("中 a;b%/.keep", "")];
        let shell = start(program, &files, &[]);
        shell.wait_until(&format!("the odd directory in {program}"), || {
            shell.urls().iter().any(|url| url.is_ascii() && path(url).ends_with("/中 a;b%"))
        });
        let url = shell.urls().into_iter().find(|url| url.is_ascii() && path(url).ends_with("/中 a;b%")).unwrap();
        assert!(!url.contains(';'), "{program}: {url}");
    }
}
