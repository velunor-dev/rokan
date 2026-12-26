//! Terminal, reconnect and shell integration tests in the jump container via
//! scripts/e2e.sh. Forward only a private test agent with temporary HOME and socket.
//! Send Return separately because bracketed paste quotes embedded newlines. Wait
//! for markers absent from typed input since the shell can echo before the prompt.

mod common;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{NoPrompts, fast_reconnect, rows};
use rokan_core::connections::{AuthRef, ConnectionDraft, ConnectionOptions, SecretChange};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{ConnectionManager, SessionEvent, Settings, SshTerminal};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh::Endpoint;
use rokan_ssh::transport::Disconnect;
use rokan_ssh_testkit::{E2eEnv, Relay};
use rokan_term::frame::WIDE_SPACER;
use rokan_term::palette::Palette;
use rokan_term::session::{TermEvent, TermSize, Terminal, outbound_channel};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;
use uuid::Uuid;
use zeroize::Zeroizing;

const PASSWORD: &str = "rokan-test-pw";
const WAIT: Duration = Duration::from_secs(20);
const SIZE: TermSize = TermSize {
    cols: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};

struct Env {
    _data: tempfile::TempDir,
    _home: tempfile::TempDir,
    manager: Arc<ConnectionManager>,
    id: Uuid,
}

struct Session {
    terminal: Arc<Terminal>,
    ssh: SshTerminal,
    events: UnboundedReceiver<SessionEvent>,
    term: UnboundedReceiver<TermEvent>,
    seen: Vec<TermEvent>,
}

fn env(e2e: &E2eEnv, port: u16, settings: Settings, options: ConnectionOptions) -> Env {
    account(e2e, port, settings, options, "pw", vec![AuthRef::Password])
}

fn account(e2e: &E2eEnv, port: u16, settings: Settings, options: ConnectionOptions, user: &str, auth: Vec<AuthRef>) -> Env {
    let data = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(data.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
        panic!("fresh vault not ready");
    };
    let id = vault
        .save_connection(
            None,
            ConnectionDraft {
                name: "e2e".to_owned(),
                host: e2e.host.clone(),
                port,
                user: user.to_owned(),
                auth,
                jump: vec![],
                proxy: None,
                known_hosts: None,
                group: None,
                notes: String::new(),
                incomplete: vec![],
                tags: vec![],
                favorite: false,
                options,
            },
            None,
            SecretChange::Set(Zeroizing::new(PASSWORD.to_owned())),
            SecretChange::Keep,
        )
        .unwrap()
        .id;
    let endpoint = Endpoint {
        host: Endpoint::parse_host(&e2e.host).unwrap(),
        port,
    };
    assert!(vault.trust_host_key_if_unknown(&endpoint, &e2e.host_key).unwrap());
    let manager = ConnectionManager::new(
        Arc::new(Mutex::new(vault)),
        Handle::current(),
        home.path().to_owned(),
        Arc::new(NoPrompts),
        settings,
    );
    Env {
        _data: data,
        _home: home,
        manager,
        id,
    }
}

impl Env {
    async fn open(&self) -> Session {
        let (tx, outbound) = outbound_channel(1024);
        let (term_tx, term) = unbounded_channel();
        let callback = move |event| {
            if event != TermEvent::Wakeup {
                let _ = term_tx.send(event);
            }
        };
        let terminal = Terminal::new(SIZE, Palette::default(), 1000, tx, Box::new(callback));
        let (events_tx, events) = unbounded_channel();
        let sink = Box::new(move |event| {
            let _ = events_tx.send(event);
        });
        let ssh = self
            .manager
            .open_terminal(self.id, Uuid::from_u128(1), terminal.clone(), outbound, sink)
            .await
            .unwrap();
        Session {
            terminal,
            ssh,
            events,
            term,
            seen: Vec::new(),
        }
    }
}

impl Session {
    async fn until(&mut self, done: impl Fn(&SessionEvent) -> bool) {
        loop {
            let event = timeout(WAIT, self.events.recv()).await.expect("no session event").expect("events closed");
            if done(&event) {
                return;
            }
        }
    }

    async fn wait_screen(&self, found: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + WAIT;
        loop {
            let text = screen(&self.terminal);
            if found(&text) {
                return text;
            }
            assert!(Instant::now() < deadline, "screen: {text}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn run(&self, command: &str, expect: &str) -> String {
        self.send(command);
        self.wait_screen(|text| text.contains(expect)).await
    }

    fn send(&self, line: &str) {
        assert!(self.terminal.text(line));
        assert!(self.terminal.text("\r"));
    }

    fn collect(&mut self) -> &[TermEvent] {
        while let Ok(event) = self.term.try_recv() {
            self.seen.push(event);
        }
        &self.seen
    }

    async fn wait_for(&mut self, what: &str, done: impl Fn(&str, &[TermEvent]) -> bool) -> String {
        let deadline = Instant::now() + WAIT;
        loop {
            self.collect();
            let text = screen(&self.terminal);
            if done(&text, &self.seen) {
                return text;
            }
            assert!(Instant::now() < deadline, "{what} not reached\nscreen:\n{text}\nevents: {:?}", self.seen);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn prompted(&mut self, prompt: &str) -> String {
        self.wait_for("a prompt", |text, _| at_prompt(text, prompt)).await
    }

    async fn command(&mut self, line: &str, prompt: &str) -> Vec<TermEvent> {
        self.prompted(prompt).await;
        let (from, before) = (self.seen.len(), ends(&self.seen));
        self.send(line);
        let echo = format!("{prompt} {line}");
        self.wait_for(line, |text, seen| {
            let rows: Vec<&str> = text.lines().filter(|row| !row.is_empty()).collect();
            let below = rows.iter().rposition(|row| row.ends_with(&echo)).is_some_and(|at| at + 1 < rows.len());
            ends(seen) > before && below && at_prompt(text, prompt)
        })
        .await;
        self.seen[from..].to_vec()
    }

    async fn jumps_to_a_prompt(&mut self, prompt: &str, row: &str) {
        self.prompted(prompt).await;
        self.send("seq 60");
        self.wait_for("seq output and a prompt", |text, _| {
            text.lines().any(|line| line == "60") && at_prompt(text, prompt)
        })
        .await;
        assert!(self.terminal.jump_prompt(false));
        let text = screen(&self.terminal);
        assert!(text.starts_with(row), "{text}");
        self.terminal.scroll_to_bottom();
    }
}

fn at_prompt(text: &str, prompt: &str) -> bool {
    text.lines().rfind(|row| !row.is_empty()).is_some_and(|row| row.ends_with(prompt))
}

fn ends(seen: &[TermEvent]) -> usize {
    seen.iter().filter(|event| matches!(event, TermEvent::CommandEnd(_))).count()
}

fn dirs(seen: &[TermEvent]) -> Vec<&str> {
    seen.iter()
        .filter_map(|event| match event {
            TermEvent::WorkingDirectory(url) => {
                let rest = url.strip_prefix("file://")?;
                Some(&rest[rest.find('/')?..])
            }
            _ => None,
        })
        .collect()
}

fn flat(terminal: &Terminal) -> String {
    let frame = terminal.acquire().unwrap();
    frame
        .cells()
        .iter()
        .filter(|cell| cell.flags & WIDE_SPACER == 0)
        .map(|cell| char::from_u32(cell.ch).unwrap_or(' '))
        .collect()
}

fn screen(terminal: &Terminal) -> String {
    rows(terminal).join("\n")
}

fn pids(text: &str) -> Vec<String> {
    text.split("pid=")
        .skip(1)
        .map(|rest| rest.chars().take_while(char::is_ascii_digit).collect::<String>())
        .filter(|pid| !pid.is_empty())
        .collect()
}

fn startups(text: &str) -> Vec<String> {
    text.split_whitespace()
        .filter_map(|word| word.strip_prefix("rokan-")?.strip_suffix("-42"))
        .filter(|pid| !pid.is_empty() && pid.bytes().all(|byte| byte.is_ascii_digit()))
        .map(str::to_owned)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_terminal_echo_and_resize() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let env = env(&e2e, e2e.port, Settings::default(), ConnectionOptions::default());
    let session = env.open().await;
    session.run("stty size", "24 80").await;
    session.terminal.resize(TermSize { cols: 100, rows: 30, ..SIZE });
    session.run("stty size", "30 100").await;
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_reconnect_through_relay() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let relay = Relay::start(e2e.port).await;
    let env = env(&e2e, relay.port(), fast_reconnect(), ConnectionOptions::default());
    let mut session = env.open().await;
    assert!(session.terminal.text("echo pid=$$\r"));
    let before = pids(&session.wait_screen(|text| !pids(text).is_empty()).await);
    relay.cut();
    session.until(|event| matches!(event, SessionEvent::Disconnected(_))).await;
    assert!(session.terminal.text("echo lost-$((6*7))\r"));
    relay.restore();
    session.until(|event| matches!(event, SessionEvent::Reconnected)).await;
    session.run("echo after-$((6*7))", "after-42").await;
    assert!(session.terminal.text("echo pid=$$\r"));
    let after = session.wait_screen(|text| pids(text).iter().any(|pid| !before.contains(pid))).await;
    assert!(!after.contains("lost-42"), "{after}");
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keepalive_timeout_through_blackholed_relay() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let relay = Relay::start(e2e.port).await;
    let options = ConnectionOptions {
        keepalive: 1,
        ..ConnectionOptions::default()
    };
    let env = env(&e2e, relay.port(), Settings::default(), options);
    let mut session = env.open().await;
    session.run("echo up-$((6*7))", "up-42").await;
    relay.blackhole();
    let timed_out = session.until(|event| matches!(event, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)));
    timeout(Duration::from_secs(10), timed_out).await.expect("no keepalive timeout within 10 s");
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_flood_resize_and_close() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let env = env(&e2e, e2e.port, Settings::default(), ConnectionOptions::default());
    let flood = env.open().await;
    let other = env.open().await;
    other.run("echo ready-$((6*7))", "ready-42").await;
    assert!(flood.terminal.text("cat /dev/zero | head -c 200000000\r"));
    for i in 0..40u16 {
        flood.terminal.resize(TermSize {
            cols: 80 + i % 7,
            rows: 24 + i % 5,
            ..SIZE
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    other.run("echo during-$((6*7))", "during-42").await;
    flood.ssh.close();
    other.run("echo after-$((6*7))", "after-42").await;
    other.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_gbk_roundtrip() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let options = ConnectionOptions {
        encoding: "gb18030".to_owned(),
        ..ConnectionOptions::default()
    };
    let env = env(&e2e, e2e.port, Settings::default(), options);
    let session = env.open().await;
    session.run(r"printf '\304\343\272\303\n'", "你好").await;
    session.run("printf %s 你好 | od -An -tx1", "c4 e3 ba c3").await;
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_startup_command_runs_in_each_shell() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let relay = Relay::start(e2e.port).await;
    let settings = fast_reconnect();
    let options = ConnectionOptions {
        startup: "echo rokan-$$-$((40+2))".to_owned(),
        ..ConnectionOptions::default()
    };
    let env = env(&e2e, relay.port(), settings, options);
    let mut session = env.open().await;
    let first = startups(&session.wait_screen(|text| !startups(text).is_empty()).await);
    relay.cut();
    let disconnected = session.until(|event| matches!(event, SessionEvent::Disconnected(_)));
    timeout(WAIT, disconnected).await.expect("not disconnected");
    relay.restore();
    let reconnected = session.until(|event| matches!(event, SessionEvent::Reconnected));
    timeout(WAIT, reconnected).await.expect("not reconnected");
    session.wait_screen(|text| startups(text).iter().any(|pid| !first.contains(pid))).await;
    session.ssh.close();
}

struct Agent(Child);

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_agent(home: &Path, socket: &Path, key: &Path) -> Agent {
    let agent = Agent(
        Command::new("/usr/bin/ssh-agent")
            .arg("-D")
            .arg("-a")
            .arg(socket)
            .env_clear()
            .env("HOME", home)
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let started = Instant::now();
    while !socket.exists() {
        assert!(started.elapsed() < WAIT, "ssh-agent did not create its socket");
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut adding = Agent(
        Command::new("/usr/bin/ssh-add")
            .arg("-q")
            .arg(key)
            .env_clear()
            .env("HOME", home)
            .env("SSH_AUTH_SOCK", socket)
            .spawn()
            .unwrap(),
    );
    let added = loop {
        if let Some(status) = adding.0.try_wait().unwrap() {
            break status;
        }
        assert!(started.elapsed() < WAIT, "ssh-add did not finish");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(added.success());
    agent
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_agent_forwarding_lists_the_local_key() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("agent.sock");
    let _agent = start_agent(home.path(), &socket, &e2e.user_key);
    let login = |forward_agent| {
        let options = ConnectionOptions {
            forward_agent,
            ..ConnectionOptions::default()
        };
        account(&e2e, e2e.port, Settings::default(), options, "key", vec![AuthRef::AgentPath(socket.clone())])
    };
    let forwarding = login(true);
    let session = forwarding.open().await;
    session.run("ssh-add -l", "rokan-e2e (ED25519)").await;
    session.ssh.close();
    let plain = login(false);
    let session = plain.open().await;
    let text = session.run("ssh-add -l; echo listed-$((6*7))", "listed-42").await;
    assert!(!text.contains("rokan-e2e (ED25519)"), "{text}");
    assert!(text.contains("Could not open a connection to your authentication agent"), "{text}");
    session.ssh.close();
}

const NOT_STARTED: &str = "Rokan: shell integration did not start for this shell (it supports bash, zsh and fish); continuing without it.";

fn integrated(e2e: &E2eEnv, port: u16, settings: Settings, user: &str, options: ConnectionOptions) -> Env {
    let options = ConnectionOptions {
        shell_integration: true,
        ..options
    };
    account(e2e, port, settings, options, user, vec![AuthRef::Password])
}

fn started() -> ConnectionOptions {
    ConnectionOptions {
        startup: "echo started-$((6*7))".to_owned(),
        ..ConnectionOptions::default()
    }
}

fn assert_ended(events: &[TermEvent], code: i32) {
    let start = events.iter().position(|event| *event == TermEvent::CommandStart);
    assert!(
        start.is_some_and(|start| events[start..].contains(&TermEvent::CommandEnd(Some(code)))),
        "{events:?}"
    );
}

async fn reports_directories_results_and_prompts(session: &mut Session, home: &str) {
    session.wait_for(home, |_, seen| dirs(seen).contains(&home)).await;
    session.command("cd /tmp", "rk>").await;
    assert_eq!(dirs(&session.seen).last(), Some(&"/tmp"));
    let events = session.command("true", "rk>").await;
    assert_ended(&events, 0);
    let events = session.command("false", "rk>").await;
    assert_ended(&events, 1);
    session.jumps_to_a_prompt("rk>", "rk> ").await;
}

async fn listing(session: &mut Session) -> String {
    session.command("ls -A ~", "rk>").await;
    let text = screen(&session.terminal);
    text[text.rfind("rk> ls -A ~").unwrap()..].to_owned()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_shell_integration_bash() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let env = integrated(&e2e, e2e.port, Settings::default(), "bash", started());
    let mut session = env.open().await;
    let text = session
        .wait_for("started-42 and a prompt", |text, _| text.contains("started-42") && at_prompt(text, "rk>"))
        .await;
    assert_eq!(text.matches("rokan-e2e-motd").count(), 1, "{text}");
    assert_eq!(text.matches("started-42").count(), 1, "{text}");
    reports_directories_results_and_prompts(&mut session, "/home/bash").await;
    session.command("declare -p PROMPT_COMMAND", "rk>").await;
    let text = screen(&session.terminal);
    assert!(
        text.contains(r#"declare -a PROMPT_COMMAND=([0]="__rokan_precmd" [1]=":" [2]="__rokan_prompt")"#),
        "{text}"
    );
    let listed = listing(&mut session).await;
    assert!(!listed.contains("rokan"), "{listed}");
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_shell_integration_zsh() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let env = integrated(&e2e, e2e.port, Settings::default(), "zsh", ConnectionOptions::default());
    let mut session = env.open().await;
    let text = session.prompted("rk>").await;
    assert_eq!(text.matches("rokan-e2e-motd").count(), 1, "{text}");
    reports_directories_results_and_prompts(&mut session, "/home/zsh").await;
    session.command("print -r -- zd-${ZDOTDIR-unset}", "rk>").await;
    let text = screen(&session.terminal);
    assert!(text.contains("\nzd-unset\n"), "{text}");
    let listed = listing(&mut session).await;
    assert!(!listed.contains("rokan") && !listed.contains(".zshenv"), "{listed}");
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_shell_integration_fish() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let env = integrated(&e2e, e2e.port, Settings::default(), "fish", ConnectionOptions::default());
    let mut session = env.open().await;
    session.wait_for("/home/fish", |_, seen| dirs(seen).contains(&"/home/fish")).await;
    let events = session.command("false", ">").await;
    assert_ended(&events, 1);
    session.jumps_to_a_prompt(">", "fish@").await;
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_shell_integration_leaves_other_shells_alone() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    for user in ["pw", "ash"] {
        let env = integrated(&e2e, e2e.port, Settings::default(), user, ConnectionOptions::default());
        let mut session = env.open().await;
        let terminal = session.terminal.clone();
        session.wait_for(NOT_STARTED, |_, _| flat(&terminal).contains(NOT_STARTED)).await;
        session.run("echo ok-$((6*7))", "ok-42").await;
        let text = flat(&session.terminal);
        assert_eq!(text.matches(NOT_STARTED).count(), 1, "{user}: {text}");
        session.ssh.close();
    }
    let env = integrated(&e2e, e2e.port, Settings::default(), "forced", ConnectionOptions::default());
    let mut session = env.open().await;
    let event = timeout(WAIT, session.events.recv()).await.expect("no session event");
    assert!(matches!(event, Some(SessionEvent::Bound(_))), "{event:?}");
    let event = timeout(WAIT, session.events.recv()).await.expect("no session event");
    assert!(matches!(event, Some(SessionEvent::Exited(Some(0)))), "{event:?}");
    let text = flat(&session.terminal);
    assert!(!text.contains("Rokan:"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_shell_integration_survives_a_reconnect() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let relay = Relay::start(e2e.port).await;
    let settings = fast_reconnect();
    let env = integrated(&e2e, relay.port(), settings, "zsh", started());
    let mut session = env.open().await;
    session
        .wait_for("started-42 and a prompt", |text, seen| {
            text.contains("started-42") && at_prompt(text, "rk>") && !dirs(seen).is_empty()
        })
        .await;
    relay.cut();
    session.until(|event| matches!(event, SessionEvent::Disconnected(_))).await;
    let before = session.collect().len();
    relay.restore();
    session.until(|event| matches!(event, SessionEvent::Reconnected)).await;
    let text = session
        .wait_for("a second started-42, a prompt and a directory", |text, seen| {
            text.matches("started-42").count() >= 2 && at_prompt(text, "rk>") && !dirs(&seen[before..]).is_empty()
        })
        .await;
    assert_eq!(text.matches("started-42").count(), 2, "{text}");
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_shell_integration_hushlogin() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let env = integrated(&e2e, e2e.port, Settings::default(), "hush", ConnectionOptions::default());
    let mut session = env.open().await;
    let text = session
        .wait_for("a prompt in /home/hush", |text, seen| {
            at_prompt(text, "rk>") && dirs(seen).contains(&"/home/hush")
        })
        .await;
    assert!(!text.contains("rokan-e2e-motd"), "{text}");
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_shell_integration_with_a_legacy_encoding() {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let options = ConnectionOptions {
        encoding: "gb18030".to_owned(),
        ..ConnectionOptions::default()
    };
    let env = integrated(&e2e, e2e.port, Settings::default(), "bash", options);
    let mut session = env.open().await;
    session.wait_for("/home/bash", |_, seen| dirs(seen).contains(&"/home/bash")).await;
    let events = session.command("false", "rk>").await;
    assert!(events.contains(&TermEvent::CommandEnd(Some(1))), "{events:?}");
    session.ssh.close();
}
