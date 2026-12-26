use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::Instant;

use rokan_collect::session::{self, Hello, Opened};
use rokan_ssh::BoxFuture;
use rokan_ssh::Endpoint;
use rokan_ssh::auth::KbdRequest;
use rokan_ssh::channel::ChannelEvent;
use rokan_ssh::transport::Timeouts;
use rokan_ssh_testkit::{Arrival, Output, Pty, Relay, ServerConfig, TestServer};
use rokan_term::frame::WIDE_SPACER;
use rokan_term::input::{Mods, MouseAction, MouseButton, MouseEvent};
use rokan_term::palette::Palette;
use rokan_term::session::{TermEvent, TermSize, outbound_channel};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;
use zeroize::Zeroizing;

use super::kept::{REPLAY_IDLE, REPLAY_LIMIT};
use super::*;
use crate::connections::ConnectionOptions;
use crate::ssh::forward::tests::until;

use crate::ssh::{HostKeyPrompt, ReconnectPolicy, Settings, UserPrompts};
use crate::testing::{Fixture, WAIT, draft_of, fast, fixture, fixture_with, windows};

pub(crate) const SIZE: TermSize = TermSize {
    cols: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};

struct EditOnConfirm(Mutex<Option<Box<dyn FnOnce() + Send>>>);

impl UserPrompts for EditOnConfirm {
    fn confirm_new_host_key<'a>(&'a self, _prompt: &'a HostKeyPrompt) -> BoxFuture<'a, bool> {
        if let Some(edit) = self.0.lock().unwrap().take() {
            edit();
        }
        Box::pin(async { true })
    }

    fn password<'a>(&'a self, _connection: Uuid, _user: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>> {
        Box::pin(async { None })
    }

    fn keyboard_interactive<'a>(&'a self, _connection: Uuid, _request: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>> {
        Box::pin(async { None })
    }

    fn banner(&self, _connection: Uuid, _hop: Uuid, _text: &str) {}
}

pub(crate) struct Session {
    pub(crate) terminal: Arc<Terminal>,
    pub(crate) ssh: SshTerminal,
    pub(crate) events: UnboundedReceiver<SessionEvent>,
}

pub(crate) fn terminal() -> (Arc<Terminal>, OutboundRx) {
    let (tx, rx) = outbound_channel(1024);
    (Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(|_| {})), rx)
}

impl Fixture {
    pub(crate) async fn open(&self) -> Session {
        let (terminal, outbound) = terminal();
        self.open_with(terminal, outbound, |_| {}).await
    }

    pub(crate) async fn open_with(&self, terminal: Arc<Terminal>, outbound: OutboundRx, hook: impl Fn(&SessionEvent) + Send + Sync + 'static) -> Session {
        let (tx, events) = unbounded_channel();
        let sink = Box::new(move |event: SessionEvent| {
            hook(&event);
            let _ = tx.send(event);
        });
        let opening = self.manager.open_terminal(self.id, Uuid::from_u128(7), terminal.clone(), outbound, sink);
        let ssh = timeout(WAIT, opening).await.expect("the open never returned").unwrap();
        Session { terminal, ssh, events }
    }

    pub(crate) async fn open_slot(
        &self,
        hook: impl Fn(&SessionEvent, &Slot) + Send + Sync + 'static,
    ) -> (Slot, Arc<Terminal>, UnboundedReceiver<SessionEvent>) {
        let slot = Slot::default();
        let hooked = slot.clone();
        let (terminal, outbound) = terminal();
        let Session { terminal, ssh, events } = self.open_with(terminal, outbound, move |event| hook(event, &hooked)).await;
        *slot.lock().unwrap() = Some(ssh);
        (slot, terminal, events)
    }

    pub(crate) fn set_options(&self, edit: impl FnOnce(&mut ConnectionOptions)) {
        let vault = self.vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(self.id).unwrap().unwrap());
        edit(&mut draft.options);
        vault.update_connection(self.id, draft).unwrap();
    }

    pub(crate) fn prompting(&mut self, prompts: Arc<dyn UserPrompts>) {
        self.vault.lock().unwrap().set_connection_password(self.id, None).unwrap();
        let home = self.home.path().to_owned();
        self.manager = ConnectionManager::new(self.vault.clone(), Handle::current(), home, prompts, self.manager.settings);
    }

    pub(crate) fn relay(&self) -> &Relay {
        self.relay.as_ref().unwrap()
    }

    pub(crate) async fn input(&self, shell: usize, done: impl Fn(&[u8]) -> bool) -> Vec<u8> {
        let deadline = Instant::now() + WAIT;
        loop {
            let input = self.server.inputs().get(shell).cloned().unwrap_or_default();
            if done(&input) {
                return input;
            }
            assert!(Instant::now() < deadline, "shell {shell} input so far: {:?}", String::from_utf8_lossy(&input));
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    pub(crate) async fn shells(&self, count: usize) {
        until(|| self.server.inputs().len() >= count, &format!("waiting for {count} shells")).await;
    }
}

impl Session {
    pub(crate) async fn event(&mut self) -> SessionEvent {
        timeout(WAIT, self.events.recv()).await.expect("no session event").expect("events closed")
    }

    pub(crate) async fn bound(&mut self) -> Line {
        match self.event().await {
            SessionEvent::Bound(line) => line,
            other => panic!("expected Bound, got {other:?}"),
        }
    }

    pub(crate) async fn until(&mut self, done: impl Fn(&SessionEvent) -> bool) -> Vec<SessionEvent> {
        let mut seen = Vec::new();
        loop {
            let event = self.event().await;
            let last = done(&event);
            seen.push(event);
            if last {
                return seen;
            }
        }
    }

    pub(crate) async fn quiet(&mut self, period: Duration) {
        if let Ok(Some(event)) = timeout(period, self.events.recv()).await {
            panic!("unexpected {event:?}");
        }
    }

    pub(crate) async fn screen(&self, needle: &str) {
        let deadline = Instant::now() + WAIT;
        loop {
            let text = screen(&self.terminal);
            if text.contains(needle) {
                return;
            }
            assert!(Instant::now() < deadline, "{needle:?} not on screen: {text:?}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

pub(crate) type Slot = Arc<Mutex<Option<SshTerminal>>>;

pub(crate) async fn rest(events: &mut UnboundedReceiver<SessionEvent>) -> Vec<SessionEvent> {
    let mut seen = Vec::new();
    while let Some(event) = timeout(WAIT, events.recv()).await.expect("events never ended") {
        seen.push(event);
    }
    seen
}

fn drain(events: &mut UnboundedReceiver<SessionEvent>) -> Vec<SessionEvent> {
    let mut seen = Vec::new();
    while let Ok(event) = events.try_recv() {
        seen.push(event);
    }
    seen
}

pub(crate) fn screen(terminal: &Terminal) -> String {
    let frame = terminal.acquire().unwrap();
    let cols = usize::from(frame.header().cols);
    frame
        .cells()
        .chunks(cols)
        .map(|row| {
            row.iter()
                .filter(|cell| cell.flags & WIDE_SPACER == 0)
                .map(|cell| char::from_u32(cell.ch).unwrap_or(' '))
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_agent_forwarding_notifies_only_the_requesting_shell() {
    let env = fixture(
        ServerConfig {
            agent_reply: false,
            ..ServerConfig::default()
        },
        true,
        fast(),
    )
    .await;
    env.open().await.bound().await;
    env.set_options(|options| options.forward_agent = true);
    let mut session = env.open().await;
    let events = session.until(|event| matches!(event, SessionEvent::Bound(_))).await;
    assert!(
        matches!(events[..], [SessionEvent::AgentForwardingRefused, SessionEvent::Bound(_)]),
        "{events:?}"
    );
    assert!(session.terminal.text("hi\r"));
    session.screen("hi").await;
    env.relay().cut();
    session.until(|event| matches!(event, SessionEvent::Disconnected(_))).await;
    env.relay().restore();
    let events = session.until(|event| matches!(event, SessionEvent::Reconnected)).await;
    assert_eq!(events.iter().filter(|event| matches!(event, SessionEvent::AgentForwardingRefused)).count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn shell_echo_resize_and_ordered_paste() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let session = env.open().await;
    assert!(session.terminal.text("hi\r"));
    session.screen("hi").await;
    assert_eq!(env.input(0, |input| input.len() >= 3).await, b"hi\r");

    session.terminal.resize(TermSize { cols: 100, rows: 30, ..SIZE });
    until(|| env.server.window_changes().contains(&(100, 30)), "terminal resize never arrived").await;

    let paste: String = (0..1024 * 1024).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
    assert!(session.terminal.paste(&paste));
    let input = env.input(0, |input| input.len() >= 3 + paste.len()).await;
    assert!(&input[3..] == paste.as_bytes(), "{} bytes differ", input.len());
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_reply_reaches_server() {
    let config = ServerConfig {
        shell: "query".to_owned(),
        ..ServerConfig::default()
    };
    let env = fixture(config, false, fast()).await;
    let session = env.open().await;
    let input = env.input(0, |input| input.ends_with(b"c")).await;
    assert!(input.starts_with(b"\x1b[?"), "{input:?}");
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_exit_and_close_are_final() {
    for (shell, expected) in [("exit 0", Some(0)), ("close", None)] {
        let config = ServerConfig {
            shell: shell.to_owned(),
            ..ServerConfig::default()
        };
        let env = fixture(config, false, fast()).await;
        let mut session = env.open().await;
        session.bound().await;
        assert!(matches!(session.event().await, SessionEvent::Exited(status) if status == expected), "{shell}");
        session.quiet(Duration::from_millis(500)).await;
        session.ssh.reconnect_now();
        session.quiet(Duration::from_millis(500)).await;
        assert_eq!(env.server.session_opens(), 1);
        assert!(!session.terminal.text("x"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_keys_follow_any_startup_command() {
    for expected in [b"early\r".as_slice(), b"echo hi\rearly\r"] {
        let env = fixture(ServerConfig::default(), false, fast()).await;
        if expected.starts_with(STARTUP) {
            startup(&env, "echo hi");
        }
        let (terminal, outbound) = terminal();
        assert!(terminal.text("early\r"));
        let session = env.open_with(terminal, outbound, |_| {}).await;
        assert_eq!(env.input(0, |input| input.len() >= expected.len()).await, expected);
        session.ssh.close();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn close_inside_exited_callback() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let (slot, _terminal, mut events) = env
        .open_slot(|event, slot| {
            if matches!(event, SessionEvent::Exited(_)) {
                slot.lock().unwrap().as_ref().unwrap().close();
            }
        })
        .await;
    let bound = timeout(WAIT, events.recv()).await.unwrap();
    assert!(matches!(bound, Some(SessionEvent::Bound(_))), "{bound:?}");
    env.server.output(0, Output::Exit(0)).await;
    env.server.output(0, Output::End).await;
    let exited = timeout(WAIT, events.recv()).await.unwrap();
    assert!(matches!(exited, Some(SessionEvent::Exited(Some(0)))), "{exited:?}");
    let ssh = slot.lock().unwrap().take();
    ssh.unwrap().reconnect_now();
    assert!(rest(&mut events).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn input_is_refused_once_exited_is_published() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let (terminal, outbound) = terminal();
    let (typed, mut accepted) = unbounded_channel();
    let keys = terminal.clone();
    let mut session = env
        .open_with(terminal, outbound, move |event| {
            if matches!(event, SessionEvent::Exited(_)) {
                let _ = typed.send(keys.text("x"));
            }
        })
        .await;
    session.bound().await;
    env.server.output(0, Output::Exit(0)).await;
    env.server.output(0, Output::End).await;
    assert!(matches!(session.event().await, SessionEvent::Exited(Some(0))));
    assert_eq!(accepted.recv().await, Some(false));
}

#[tokio::test(flavor = "multi_thread")]
async fn drop_inside_disconnected_callback() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let (_slot, _terminal, mut events) = env
        .open_slot(|event, slot| {
            if matches!(event, SessionEvent::Disconnected(_)) {
                drop(slot.lock().unwrap().take());
            }
        })
        .await;
    env.server.disconnect_all("bye").await;
    let seen = rest(&mut events).await;
    assert!(matches!(seen[..], [SessionEvent::Bound(_), SessionEvent::Disconnected(_)]), "{seen:?}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(env.server.session_opens(), 1);
}

const GBK_HELLO: &[u8] = b"\xc4\xe3\xba\xc3";

async fn settled(session: &mut Session) -> String {
    session.bound().await;
    assert!(matches!(session.event().await, SessionEvent::Exited(None)));
    session.terminal.feed(b"|");
    session.screen("|").await;
    screen(&session.terminal)
}

async fn gbk() -> Fixture {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    env.set_options(|options| options.encoding = "gb18030".to_owned());
    env
}

#[tokio::test(flavor = "multi_thread")]
async fn gbk_eof_flushes_stdout_and_stderr_separately() {
    for stderr in [false, true] {
        let env = gbk().await;
        let mut session = env.open().await;
        env.server.output(0, Output::Stdout(b"\xc4".to_vec())).await;
        if stderr {
            env.server.output(0, Output::Stderr(b"\xe3".to_vec())).await;
        }
        env.server.output(0, Output::End).await;
        let text = settled(&mut session).await;
        if stderr {
            assert!(text.contains("\u{fffd}\u{fffd}|") && !text.contains('你'), "{text:?}");
        } else {
            assert!(text.contains("\u{fffd}|"), "{text:?}");
            assert_eq!(text.matches('\u{fffd}').count(), 1, "{text:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mouse_reports_are_not_transcoded() {
    let env = gbk().await;
    let (tx, outbound) = outbound_channel(1024);
    let size = TermSize { cols: 200, rows: 150, ..SIZE };
    let terminal = Terminal::new(size, Palette::default(), 100, tx, Box::new(|_| {}));
    let session = env.open_with(terminal, outbound, |_| {}).await;
    let click = MouseEvent {
        button: MouseButton::Left,
        action: MouseAction::Press,
        col: 162,
        row: 136,
        mods: Mods::empty(),
    };
    session.terminal.feed(b"\x1b[?1000h");
    assert!(session.terminal.mouse(&click));
    session.terminal.feed(b"\x1b[?1005h");
    assert!(session.terminal.mouse(&click));
    let expected = b"\x1b[M \xc3\xa9\x1b[M \xc3\x83\xc2\xa9";
    assert_eq!(env.input(0, |input| input.len() >= expected.len()).await, expected);
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn utf8_connections_pass_bytes_through() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let session = env.open().await;
    env.server.output(0, Output::Stdout(b"a\xffb\xc4".to_vec())).await;
    session.screen("a\u{fffd}b").await;
    assert_eq!(session.terminal.fed_bytes(), 4);
    assert!(session.terminal.text("é中"));
    assert_eq!(env.input(0, |input| input.len() >= 5).await, "é中".as_bytes());
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn pty_request_sets_iutf8_by_encoding() {
    let utf8 = fixture(ServerConfig::default(), false, fast()).await;
    let session = utf8.open().await;
    assert!(utf8.server.pty_modes()[0].contains(&(Pty::IUTF8, 1)), "{:?}", utf8.server.pty_modes());
    session.ssh.close();
    let gbk = gbk().await;
    let session = gbk.open().await;
    assert!(gbk.server.pty_modes()[0].contains(&(Pty::IUTF8, 0)), "{:?}", gbk.server.pty_modes());
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn reconnect_starts_a_fresh_decoder() {
    let env = gbk().await;
    let mut session = env.open().await;
    env.server.output(0, Output::Stdout(b"x\xc4".to_vec())).await;
    session.screen("x").await;
    env.server.disconnect_all("bye").await;
    let reconnected = session.until(|event| matches!(event, SessionEvent::Reconnected));
    timeout(WAIT, reconnected).await.expect("not reconnected");
    env.server.output(1, Output::Stdout(b"\xba\xc3".to_vec())).await;
    session.screen("x好").await;
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_channel_starts_with_a_fresh_parser() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    let (tx, outbound) = outbound_channel(1024);
    let terminal = Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(move |event| record.lock().unwrap().push(event)));
    let mut session = env.open_with(terminal, outbound, |_| {}).await;
    env.server.output(0, Output::Stdout(b"\x1b]9;half".to_vec())).await;
    until(|| session.terminal.fed_bytes() >= 8, "terminal did not receive eight bytes").await;
    env.server.disconnect_all("bye").await;
    reconnected(&mut session).await;
    env.server.output(1, Output::Stdout(b"fresh\r\n".to_vec())).await;
    session.screen("fresh").await;
    env.server.output(1, Output::Stdout(b"\x07".to_vec())).await;
    until(|| seen.lock().unwrap().contains(&TermEvent::Bell), "terminal bell never arrived").await;
    let seen = seen.lock().unwrap();
    assert!(!seen.iter().any(|event| matches!(event, TermEvent::Notify { .. })), "{seen:?}");
    assert!(!seen.iter().any(|event| matches!(event, TermEvent::Title(_))), "{seen:?}");
    drop(seen);
    session.ssh.close();
}

#[tokio::test]
async fn each_reconnect_announces_its_own_line() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let mut session = env.open().await;
    let first = match session.events.try_recv() {
        Ok(SessionEvent::Bound(line)) => line,
        other => panic!("expected Bound at once, got {other:?}"),
    };
    let mut other = env.open().await;
    assert_eq!(other.bound().await, first);
    assert_eq!(env.server.accepted_connections(), 1);
    other.ssh.close();
    let mut lines = vec![first];
    for reconnect in 1..=2 {
        timeout(WAIT, env.server.disconnect_all("bye")).await.expect("the disconnect never returned");
        let seen = reconnected(&mut session).await;
        let [
            SessionEvent::Disconnected(_),
            SessionEvent::Reconnecting { .. },
            SessionEvent::Bound(second),
            SessionEvent::Reconnected,
        ] = seen[..]
        else {
            panic!("{seen:?}");
        };
        assert!(!lines.contains(&second), "reconnect {reconnect}: {seen:?}");
        lines.push(second);
        assert_eq!(env.server.accepted_connections(), 1 + reconnect);
    }
    session.ssh.close();
}

const STARTUP: &[u8] = b"echo hi\r";

fn startup(env: &Fixture, command: &str) {
    env.set_options(|options| options.startup = command.to_owned());
}

fn stalling(reconnect: ReconnectPolicy) -> (ServerConfig, Settings) {
    let config = ServerConfig {
        window_size: 1,
        ..ServerConfig::default()
    };
    let timeouts = Timeouts {
        handshake: Duration::from_secs(1),
        ..Timeouts::default()
    };
    (config, Settings { timeouts, reconnect })
}

async fn reconnected(session: &mut Session) -> Vec<SessionEvent> {
    let until = session.until(|event| matches!(event, SessionEvent::Reconnected));
    timeout(WAIT, until).await.expect("not reconnected")
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_runs_again_after_reconnect() {
    let env = fixture(ServerConfig::default(), true, fast()).await;
    startup(&env, "echo hi");
    let mut session = env.open().await;
    session.bound().await;
    env.input(0, |input| input.starts_with(STARTUP)).await;
    env.relay().cut();
    assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
    assert!(session.terminal.text("lost\r"));
    session.terminal.resize(TermSize { cols: 100, rows: 30, ..SIZE });
    env.relay().restore();
    reconnected(&mut session).await;
    assert!(session.terminal.text("after\r"));
    assert_eq!(env.input(1, |input| input.len() >= 14).await, b"echo hi\rafter\r");
    let arrivals = env.server.arrivals();
    assert_eq!(
        arrivals[1][..2],
        [Arrival::WindowChange(100, 30), Arrival::Data(STARTUP.to_vec())],
        "{:?}",
        arrivals[1]
    );
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn replies_to_startup_output_reach_the_new_shell() {
    let config = ServerConfig {
        cue: Some((STARTUP.to_vec(), b"\x1b[c".to_vec())),
        ..ServerConfig::default()
    };
    let env = fixture(config, true, fast()).await;
    startup(&env, "echo hi");
    let mut session = env.open().await;
    session.bound().await;
    env.input(0, |input| input.ends_with(b"c")).await;
    env.relay().cut();
    assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
    env.relay().restore();
    reconnected(&mut session).await;
    let input = env.input(1, |input| input.ends_with(b"c")).await;
    assert!(input.starts_with(b"echo hi\r\x1b[?"), "{input:?}");
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn gbk_encodes_startup_typed_text_and_bracketed_paste() {
    let env = gbk().await;
    startup(&env, "echo 你好");
    let session = env.open().await;
    let expected = b"echo \xc4\xe3\xba\xc3\r";
    let input = env.input(0, |input| input.len() >= expected.len()).await;
    assert!(input.starts_with(expected), "{input:?}");
    let start = input.len();
    assert!(session.terminal.text("你好"));
    assert_eq!(&env.input(0, |input| input.len() >= start + 4).await[start..], GBK_HELLO);
    session.terminal.feed(b"\x1b[?2004h");
    assert!(session.terminal.paste("你好"));
    let expected = b"\xc4\xe3\xba\xc3\x1b\x5b\x32\x30\x30\x7e\xc4\xe3\xba\xc3\x1b\x5b\x32\x30\x31\x7e";
    assert_eq!(&env.input(0, |input| input.len() >= start + expected.len()).await[start..], expected);
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn stalled_startup_write_fails_the_open() {
    let (config, settings) = stalling(fast());
    let env = fixture_with(config, false, settings).await;
    startup(&env, "echo hi");
    let (terminal, outbound) = terminal();
    let opening = env.manager.open_terminal(env.id, Uuid::from_u128(7), terminal, outbound, Box::new(|_| {}));
    let error = timeout(WAIT, opening).await.expect("open did not fail within its deadline").err();
    assert!(matches!(error, Some(ManagerError::Channel(ChannelError::Timeout))), "{error:?}");
    assert_eq!(env.input(0, |input| !input.is_empty()).await, b"e");
}

struct Held {
    held: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
    fed: mpsc::Receiver<()>,
}

fn hold_first_feed(env: &Fixture, of: u64) -> Held {
    let (held, held_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let (fed, fed_rx) = mpsc::channel();
    let gates = Mutex::new((held, release_rx, fed));
    let first = AtomicBool::new(true);
    *env.manager.feed_hook.lock().unwrap() = Some(Arc::new(move |generation, feed: &dyn Fn()| {
        if generation != of || !first.swap(false, Ordering::SeqCst) {
            return feed();
        }
        let gates = gates.lock().unwrap();
        gates.0.send(()).unwrap();
        gates.1.recv_timeout(WAIT).expect("held feed never released");
        feed();
        gates.2.send(()).unwrap();
    }));
    Held {
        held: held_rx,
        release,
        fed: fed_rx,
    }
}

async fn stalled_candidate() -> (Fixture, Session, Line, Held, mpsc::Sender<()>) {
    let (config, settings) = stalling(ReconnectPolicy {
        initial: Duration::from_secs(5),
        ..ReconnectPolicy::default()
    });
    let env = fixture_with(config, true, settings).await;
    let (reached, reached_rx) = mpsc::channel();
    let (proceed, proceed_rx) = mpsc::channel::<()>();
    let barrier = Mutex::new((reached, proceed_rx));
    let (terminal, outbound) = terminal();
    let mut session = env
        .open_with(terminal, outbound, move |event| {
            if matches!(event, SessionEvent::Reconnecting { attempt: 1, .. }) {
                let barrier = barrier.lock().unwrap();
                barrier.0.send(()).unwrap();
                barrier.1.recv_timeout(WAIT).expect("next attempt never let through");
            }
        })
        .await;
    let first = session.bound().await;
    startup(&env, "echo hi");
    let candidate = hold_first_feed(&env, 2);
    env.relay().cut();
    assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
    env.relay().restore();
    session.ssh.reconnect_now();
    candidate.held.recv_timeout(WAIT).expect("the stalled candidate's echo never arrived");
    reached_rx.recv_timeout(WAIT).expect("the stalled attempt was not counted");
    (env, session, first, candidate, proceed)
}

#[tokio::test(flavor = "multi_thread")]
async fn stalled_startup_write_fails_the_reconnect_attempt() {
    let (env, mut session, _, candidate, proceed) = stalled_candidate().await;
    let seen = drain(&mut session.events);
    assert!(!seen.iter().any(|event| matches!(event, SessionEvent::Reconnected)), "{seen:?}");
    candidate.release.send(()).unwrap();
    candidate.fed.recv_timeout(WAIT).expect("held feed never ran");
    assert_eq!(session.terminal.fed_bytes(), 0);
    assert_eq!(env.server.inputs()[1], b"e");
    proceed.send(()).unwrap();
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_abandoned_candidate_announces_nothing() {
    let (env, mut session, first, candidate, proceed) = stalled_candidate().await;
    let seen = drain(&mut session.events);
    assert!(!seen.iter().any(|event| matches!(event, SessionEvent::Bound(_))), "{seen:?}");
    startup(&env, "");
    candidate.release.send(()).unwrap();
    candidate.fed.recv_timeout(WAIT).expect("held feed never ran");
    session.ssh.reconnect_now();
    proceed.send(()).unwrap();
    let seen = reconnected(&mut session).await;
    let lines: Vec<_> = seen
        .iter()
        .filter_map(|event| match event {
            SessionEvent::Bound(line) => Some(*line),
            _ => None,
        })
        .collect();
    assert!(matches!(seen[..], [.., SessionEvent::Bound(_), SessionEvent::Reconnected]), "{seen:?}");
    assert!(matches!(lines[..], [line] if line != first), "{seen:?}");
    assert_eq!(env.server.accepted_connections(), 2);
    session.ssh.close();
}

fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::task::Waker::from(Arc::new(Unpark(thread::current())));
    let mut cx = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    let deadline = Instant::now() + WAIT;
    loop {
        if let std::task::Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return output;
        }
        thread::park_timeout(deadline.checked_duration_since(Instant::now()).expect("not ready in time"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_is_typed_when_polled_outside_tokio() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    startup(&env, "echo hi");
    let (terminal, outbound) = terminal();
    let (manager, id) = (env.manager.clone(), env.id);
    let polled = thread::spawn(move || block_on(manager.open_terminal(id, Uuid::from_u128(7), terminal, outbound, Box::new(|_| {}))).map(drop));
    let opened = polled.join().expect("open_terminal panicked outside a Tokio runtime");
    assert!(opened.is_ok(), "{opened:?}");
    let input = env.input(0, |input| input.len() >= STARTUP.len()).await;
    assert!(input.starts_with(STARTUP), "{input:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn dropped_open_abandons_the_startup_write() {
    let (config, settings) = stalling(fast());
    let env = fixture_with(config, false, settings).await;
    startup(&env, "echo hi");
    let first = hold_first_feed(&env, 1);
    let (terminal, outbound) = terminal();
    let (tx, mut events) = unbounded_channel();
    let sink = Box::new(move |event| {
        let _ = tx.send(event);
    });
    let opening = env.manager.open_terminal(env.id, Uuid::from_u128(7), terminal.clone(), outbound, sink);
    let held = first.held;
    let waiting = tokio::task::spawn_blocking(move || held.recv_timeout(WAIT));
    tokio::select! {
        _ = opening => panic!("the stalled open finished"),
        held = waiting => held.unwrap().expect("the stalled write's echo never arrived"),
    }
    first.release.send(()).unwrap();
    first.fed.recv_timeout(WAIT).expect("held feed never ran");
    assert_eq!(terminal.fed_bytes(), 0);
    until(|| !env.server.client_closes().is_empty(), "the abandoned channel was never closed").await;
    let seen = drain(&mut events);
    assert!(!seen.iter().any(|event| matches!(event, SessionEvent::Bound(_))), "{seen:?}");
}

fn integrated(env: &Fixture, on: bool) {
    env.set_options(|options| options.shell_integration = on);
}

fn unwrapped(terminal: &Terminal) -> String {
    screen(terminal).replace('\n', "")
}

async fn shows(terminal: &Terminal, text: &str) {
    let deadline = Instant::now() + WAIT;
    while !unwrapped(terminal).contains(text) {
        assert!(Instant::now() < deadline, "{text:?} not on screen: {:?}", unwrapped(terminal));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_bootstrap_falls_back_to_a_plain_shell() {
    let config = ServerConfig {
        reject_exec: true,
        shell: "drain".to_owned(),
        ..ServerConfig::default()
    };
    let env = fixture(config, false, fast()).await;
    integrated(&env, true);
    startup(&env, "s");
    let session = env.open().await;
    let notice = shell::REFUSED.trim();
    assert!(!unwrapped(&session.terminal).contains(notice));
    env.server.output(0, Output::Stdout(b"hello".to_vec())).await;
    session.screen("hello").await;
    let text = unwrapped(&session.terminal);
    assert_eq!(text.matches(notice).count(), 1, "{text:?}");
    assert!(text.find(notice) < text.find("hello"), "{text:?}");
    assert_eq!(env.server.requests(), [vec!["pty-req", "exec"], vec!["pty-req", "shell"]]);
    assert_eq!(env.input(0, |input| input.len() >= 2).await, b"s\r");
    assert_eq!(env.server.inputs(), [b"s\r".to_vec()]);
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn windows_terminals_skip_integration_and_keeping() {
    let env = fixture(windows(ServerConfig::default()), false, fast()).await;
    integrated(&env, true);
    let mut session = env.open_kept(Open::New).opened().await;
    assert!(matches!(session.event().await, SessionEvent::Keeping(Keeping::Failed)));
    session.bound().await;
    env.server.output(0, Output::End).await;
    assert!(matches!(session.event().await, SessionEvent::Exited(None)));
    assert!(!unwrapped(&session.terminal).contains(shell::ENDED_EARLY.trim()));
    assert_eq!(env.server.requests(), [vec!["pty-req", "shell"]]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bootstrap_session_that_ends_at_once_says_how_to_turn_it_off() {
    let notice = shell::ENDED_EARLY.trim();
    for on in [true, false] {
        let env = fixture(ServerConfig::default(), false, fast()).await;
        integrated(&env, on);
        let mut session = env.open().await;
        env.server.output(0, Output::End).await;
        session.bound().await;
        assert!(matches!(session.event().await, SessionEvent::Exited(None)));
        if on {
            shows(&session.terminal, notice).await;
        } else {
            let text = unwrapped(&session.terminal);
            assert!(!text.contains(notice), "{text:?}");
        }
        assert_eq!(env.server.session_opens(), 1);
        let request = if on { "exec" } else { "shell" };
        assert_eq!(env.server.requests(), [vec!["pty-req", request]]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bootstrap_that_closes_before_the_startup_command_still_ends_with_the_note() {
    for stalled in [true, false] {
        let mut config = ServerConfig::default();
        if stalled {
            config.window_size = 1;
        }
        let env = fixture(config, false, fast()).await;
        integrated(&env, true);
        startup(&env, "echo hi");
        let ending = async {
            env.shells(1).await;
            if !stalled {
                env.input(0, |input| input == STARTUP).await;
            }
            env.server.output(0, Output::End).await;
        };
        let (mut session, ()) = tokio::join!(env.open(), ending);
        let seen = session.until(|event| matches!(event, SessionEvent::Exited(_))).await;
        assert!(matches!(seen[..], [SessionEvent::Bound(_), SessionEvent::Exited(None)]), "{seen:?}");
        shows(&session.terminal, shell::ENDED_EARLY.trim()).await;
        assert_eq!(env.server.session_opens(), 1);
        assert_eq!(env.server.requests(), [vec!["pty-req", "exec"]]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_takes_its_options_from_the_route_it_opens_on() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let first = TestServer::start(ServerConfig::default()).await;
    let vault = env.vault.clone();
    let edit = move |port: u16, startup: &str, encoding: &str| {
        let vault = vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
        draft.port = port;
        draft.options.startup = startup.to_owned();
        draft.options.encoding = encoding.to_owned();
        vault.update_connection(env.id, draft).unwrap();
        vault.set_connection_password(env.id, Some("secret")).unwrap();
    };
    edit(first.port(), "echo old", "UTF-8");
    let port = env.server.port();
    let edit_on_confirm = edit.clone();
    let prompts = EditOnConfirm(Mutex::new(Some(Box::new(move || edit_on_confirm(port, "echo new", "gb18030")))));
    let settings = Settings {
        reconnect: fast(),
        ..Settings::default()
    };
    let manager = ConnectionManager::new(env.vault.clone(), Handle::current(), env.home.path().to_owned(), Arc::new(prompts), settings);
    let (terminal, outbound) = terminal();
    let opening = manager.open_terminal(env.id, Uuid::from_u128(7), terminal, outbound, Box::new(|_| {}));
    let session = timeout(WAIT, opening).await.expect("the open never finished").unwrap();
    let input = env.input(0, |input| input.len() >= b"echo new\r".len()).await;
    assert!(input.starts_with(b"echo new\r"), "{input:?}");
    assert!(env.server.pty_modes()[0].contains(&(Pty::IUTF8, 0)), "{:?}", env.server.pty_modes());
    assert_eq!(first.session_opens(), 0);
    let profile = env.vault.lock().unwrap().get_connection(env.id).unwrap().unwrap();
    let shell = Shell {
        user: profile.user,
        endpoint: Endpoint {
            host: profile.host,
            port: env.server.port(),
        },
        encoding: "gb18030".to_owned(),
        route: transfer::Route(vec![(env.id, profile.revision)]),
    };
    assert_eq!(session.shell(), Some(shell.clone()));
    edit(first.port(), "echo later", "UTF-8");
    assert_eq!(session.shell(), Some(shell));
    session.close();
}

const STALLED: usize = 16 * 1024;

fn received(env: &Fixture, channel: usize) -> Vec<u8> {
    let log = env.server.arrivals().into_iter().nth(channel).unwrap_or_default();
    log.into_iter()
        .filter_map(|arrival| match arrival {
            Arrival::Data(data) => Some(data),
            Arrival::WindowChange(..) => None,
        })
        .flatten()
        .collect()
}

async fn stuck() -> (Fixture, Session) {
    let config = ServerConfig {
        shell: "hold".to_owned(),
        window_size: 1,
        ..ServerConfig::default()
    };
    let env = fixture(config, false, fast()).await;
    let mut session = env.open().await;
    session.bound().await;
    assert!(session.terminal.text(&"a".repeat(STALLED)));
    until(|| !received(&env, 0).is_empty(), "the write never started").await;
    session.quiet(Duration::from_millis(100)).await;
    assert!(received(&env, 0) == b"a", "{} bytes went through a one-byte window", received(&env, 0).len());
    (env, session)
}

async fn held() -> (Fixture, Session) {
    let config = ServerConfig {
        shell: "hold".to_owned(),
        window_size: 4096,
        ..ServerConfig::default()
    };
    let env = fixture(config, true, fast()).await;
    let mut session = env.open().await;
    session.bound().await;
    env.relay().hold_upstream();
    assert!(session.terminal.text(&"a".repeat(STALLED)));
    timeout(WAIT, env.relay().holding(4096))
        .await
        .expect("a window of the write never reached the relay");
    assert!(received(&env, 0).is_empty());
    (env, session)
}

fn summary(arrivals: &[Arrival]) -> Vec<(u8, usize)> {
    let mut summary: Vec<(u8, usize)> = Vec::new();
    for arrival in arrivals {
        match (arrival, summary.last_mut()) {
            (Arrival::Data(data), Some((b'd', len))) => *len += data.len(),
            (Arrival::Data(data), _) => summary.push((b'd', data.len())),
            (Arrival::WindowChange(..), _) => summary.push((b'w', 0)),
        }
    }
    summary
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_write_does_not_hide_an_exit() {
    let (env, mut session) = stuck().await;
    env.server.output(0, Output::Exit(3)).await;
    env.server.output(0, Output::End).await;
    assert!(matches!(session.event().await, SessionEvent::Exited(Some(3))));
    assert!(received(&env, 0) == b"a", "the write went on");
    assert!(!session.terminal.text("x"));
    session.quiet(Duration::from_millis(300)).await;
    assert_eq!(env.server.session_opens(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_write_does_not_hide_a_lost_transport() {
    let (env, mut session) = stuck().await;
    env.server.disconnect_all("bye").await;
    assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
    reconnected(&mut session).await;
    assert!(session.terminal.text("z"));
    until(|| !received(&env, 1).is_empty(), "nothing reached the new shell").await;
    assert!(received(&env, 1) == b"z", "the new shell got other input");
    assert!(received(&env, 0) == b"a", "the old write went on");
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_during_a_stalled_write_leaves_nothing() {
    let (env, session) = stuck().await;
    let Session { ssh, mut events, .. } = session;
    drop(ssh);
    assert!(rest(&mut events).await.is_empty());
    until(|| !env.server.client_closes().is_empty(), "the channel was never closed").await;
    assert!(received(&env, 0) == b"a", "{} bytes", received(&env, 0).len());
    assert_eq!(env.server.session_opens(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn bytes_and_resizes_keep_their_order_after_a_stall() {
    let (env, session) = held().await;
    session.terminal.resize(TermSize { cols: 100, rows: 30, ..SIZE });
    assert!(session.terminal.text("b"));
    session.terminal.resize(TermSize { cols: 90, rows: 20, ..SIZE });
    assert!(session.terminal.text("c"));
    env.relay().release();
    let expected = [b"a".repeat(STALLED), b"bc".to_vec()].concat();
    let input = env.input(0, |input| input.len() >= expected.len()).await;
    assert!(input == expected, "{} bytes", input.len());
    session.terminal.resize(TermSize { cols: 80, rows: 25, ..SIZE });
    assert!(session.terminal.text("d"));
    assert!(env.input(0, |input| input.len() > expected.len()).await.ends_with(b"bcd"));
    until(|| env.server.window_changes().len() >= 2, "terminal resize never arrived").await;
    assert_eq!(env.server.window_changes(), [(90, 20), (80, 25)]);
    let arrivals = summary(&env.server.arrivals()[0]);
    assert_eq!(arrivals, [(b'd', STALLED), (b'w', 0), (b'd', 2), (b'w', 0), (b'd', 1)]);
    session.ssh.close();
}

pub(crate) const KEPT: Uuid = Uuid::from_u128(7);

fn kept_name() -> String {
    KEPT.simple().to_string()
}

fn wire(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    session::encode(kind, payload, &mut out);
    out
}

fn hello(protocol: u16) -> Vec<u8> {
    let hello = Hello {
        protocol,
        created: 1,
        attached: 0,
    };
    wire(session::HELLO, &hello.payload())
}

fn replay(cols: u16, rows: u16) -> Vec<u8> {
    wire(session::REPLAY, &session::size(cols, rows))
}

fn data(bytes: &[u8]) -> Vec<u8> {
    wire(session::DATA, bytes)
}

fn replayed() -> Vec<u8> {
    wire(session::REPLAYED, b"")
}

pub(crate) fn exit(code: i32) -> Vec<u8> {
    wire(session::EXIT, &code.to_be_bytes())
}

pub(crate) fn greeting(opened: Opened) -> Vec<u8> {
    [session::header(&kept_name(), opened).into_bytes(), hello(session::PROTOCOL)].concat()
}

pub(crate) fn holder() -> ServerConfig {
    ServerConfig {
        hold_exec: true,
        ..ServerConfig::default()
    }
}

fn size_frame(cols: u16, rows: u16) -> (u8, Vec<u8>) {
    (session::SIZE, session::size(cols, rows).to_vec())
}

fn input_frame(bytes: &[u8]) -> (u8, Vec<u8>) {
    (session::INPUT, bytes.to_vec())
}

fn shape(frames: &[(u8, Vec<u8>)]) -> Vec<(u8, usize)> {
    frames.iter().map(|(kind, payload)| (*kind, payload.len())).collect()
}

pub(crate) fn sent(env: &Fixture, channel: usize) -> Vec<(u8, Vec<u8>)> {
    let mut decoder = session::Decoder::default();
    decoder.push(&received(env, channel));
    let mut frames = Vec::new();
    while let Some(frame) = decoder.frame().expect("the client sent a frame over the limit") {
        frames.push(frame);
    }
    frames
}

pub(crate) async fn frames(env: &Fixture, channel: usize, count: usize) -> Vec<(u8, Vec<u8>)> {
    let deadline = Instant::now() + WAIT;
    loop {
        let frames = sent(env, channel);
        if frames.len() >= count {
            return frames;
        }
        assert!(Instant::now() < deadline, "{} frames on channel {channel}, expected {count}", frames.len());
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn settled_frames(env: &Fixture, channel: usize, count: usize) -> Vec<(u8, Vec<u8>)> {
    frames(env, channel, count).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    sent(env, channel)
}

fn cell(terminal: &Terminal, row: usize, col: usize) -> Option<char> {
    screen(terminal).lines().nth(row)?.chars().nth(col)
}

pub(crate) async fn released(env: &Fixture) {
    until(
        || crate::ssh::manager_tests::pooled(&env.manager).transport.channel_count() == 0,
        "a channel was left open",
    )
    .await;
}

struct Opening {
    terminal: Arc<Terminal>,
    events: UnboundedReceiver<SessionEvent>,
    task: tokio::task::JoinHandle<Result<SshTerminal, ManagerError>>,
}

impl Fixture {
    fn open_kept(&self, open: Open) -> Opening {
        let (terminal, outbound) = terminal();
        self.open_kept_with(open, terminal, outbound)
    }

    fn open_kept_with(&self, open: Open, terminal: Arc<Terminal>, outbound: OutboundRx) -> Opening {
        self.observe_kept(open, terminal, outbound, |_| {})
    }

    fn observe_kept(&self, open: Open, terminal: Arc<Terminal>, outbound: OutboundRx, observe: impl Fn(&SessionEvent) + Send + Sync + 'static) -> Opening {
        let (tx, events) = unbounded_channel();
        let sink = Box::new(move |event| {
            observe(&event);
            let _ = tx.send(event);
        });
        let (manager, id, kept) = (self.manager.clone(), self.id, terminal.clone());
        let task = tokio::spawn(async move { manager.open_kept_terminal(id, KEPT, open, kept, outbound, sink).await });
        Opening { terminal, events, task }
    }

    pub(crate) async fn play(&self, channel: usize, parts: &[&[u8]]) {
        self.server.output(channel, Output::Stdout(parts.concat())).await;
    }

    pub(crate) async fn end(&self, channel: usize, status: u32) {
        self.server.output(channel, Output::Exit(status)).await;
        self.server.output(channel, Output::End).await;
    }
}

impl Opening {
    async fn opened(self) -> Session {
        let ssh = timeout(WAIT, self.task).await.expect("the open never returned").unwrap().unwrap();
        Session {
            terminal: self.terminal,
            ssh,
            events: self.events,
        }
    }

    async fn failed(self) -> (ManagerError, Vec<SessionEvent>) {
        let Opening { mut events, task, .. } = self;
        let Err(error) = timeout(WAIT, task).await.expect("the open never returned").unwrap() else {
            panic!("the open succeeded");
        };
        (error, drain(&mut events))
    }
}

async fn attached(env: &Fixture, opening: Opening, channel: usize) -> Session {
    env.shells(channel + 1).await;
    env.play(channel, &[&greeting(Opened::New)]).await;
    frames(env, channel, 1).await;
    env.play(channel, &[&replay(80, 24), &replayed()]).await;
    let mut session = opening.opened().await;
    assert!(matches!(session.event().await, SessionEvent::Keeping(Keeping::On)));
    session.bound().await;
    session
}

async fn foreign_greeting(env: &Fixture) {
    env.play(0, &[&session::header(&kept_name(), Opened::Old).into_bytes(), &hello(session::PROTOCOL + 1)])
        .await;
}

async fn opening_session() -> (Fixture, Opening) {
    let env = fixture(holder(), false, fast()).await;
    let opening = env.open_kept(Open::New);
    env.shells(1).await;
    (env, opening)
}

async fn replaying() -> (Fixture, Opening) {
    let (env, opening) = opening_session().await;
    env.play(0, &[&greeting(Opened::Old)]).await;
    frames(&env, 0, 1).await;
    (env, opening)
}

async fn kept(env: &Fixture) -> Session {
    attached(env, env.open_kept(Open::New), 0).await
}

fn plain_requests(env: &Fixture, channels: usize) -> Vec<Vec<String>> {
    let mut expected = vec![vec!["exec".to_owned()]];
    expected.resize(channels + 1, vec!["pty-req".to_owned(), "shell".to_owned()]);
    assert_eq!(env.server.requests(), expected);
    expected
}

#[tokio::test(flavor = "multi_thread")]
async fn kept_session_sends_a_bounded_run_frame_only_for_integrated_new_shells() {
    let command = shell::remote_command();
    assert!(command.len() <= session::LIMIT, "{} bytes", command.len());
    assert!(!command.contains('\0'));

    for (on, opened, run) in [(true, Opened::New, true), (true, Opened::Old, false), (false, Opened::New, false)] {
        let env = fixture(holder(), false, fast()).await;
        integrated(&env, on);
        let mut opening = env.open_kept(Open::New);
        env.shells(1).await;
        env.play(0, &[&greeting(opened)]).await;
        let mut expected = vec![size_frame(80, 24)];
        if run {
            assert_eq!(env.server.commands(), [session::attach(&kept_name(), true).unwrap().into_bytes()]);
            assert_eq!(env.server.requests(), [vec!["exec"]]);
            expected.insert(0, (session::RUN, command.as_bytes().to_vec()));
        }
        let got = settled_frames(&env, 0, expected.len()).await;
        assert!(got == expected, "integration {on}, {opened:?}: {:?}", shape(&got));
        if run {
            assert!(opening.events.try_recv().is_err());
            assert!(!opening.task.is_finished());
            env.play(0, &[&replay(80, 24), &data(b"restored"), &replayed()]).await;
            let mut session = opening.opened().await;
            assert!(matches!(session.event().await, SessionEvent::Keeping(Keeping::On)));
            session.bound().await;
            shows(&session.terminal, "restored").await;
            session.ssh.close();
        } else {
            env.play(0, &[&replay(80, 24), &replayed()]).await;
            opening.opened().await.ssh.close();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_header_split_across_reads_and_frames_in_the_same_read_are_both_handled() {
    let (env, opening) = opening_session().await;
    let greeting = greeting(Opened::Old);
    let (first, rest) = greeting.split_at(20);
    env.play(0, &[first]).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    env.play(0, &[rest, &replay(80, 24), &data(b"together"), &replayed()]).await;
    let mut session = opening.opened().await;
    assert!(matches!(session.event().await, SessionEvent::Keeping(Keeping::On)));
    session.bound().await;
    shows(&session.terminal, "together").await;
    let got = settled_frames(&env, 0, 1).await;
    assert!(got == [size_frame(80, 24)], "{:?}", shape(&got));
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn noise_before_the_header_and_stderr_are_dropped() {
    let (env, opening) = opening_session().await;
    env.play(0, &[b"Last login: never\r\nmotd "]).await;
    env.server.output(0, Output::Stderr(b"stderr words".to_vec())).await;
    env.play(0, &[&greeting(Opened::New)]).await;
    frames(&env, 0, 1).await;
    env.server.output(0, Output::Stderr(b"more stderr".to_vec())).await;
    env.play(0, &[&replay(80, 24), &data(b"clean"), &replayed()]).await;
    let session = opening.opened().await;
    shows(&session.terminal, "clean").await;
    let text = unwrapped(&session.terminal);
    assert!(!["Last", "motd", "stderr"].iter().any(|noise| text.contains(noise)), "noise reached the screen");
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_startup_command_is_typed_once_into_a_new_session_before_queued_keys() {
    for opened in [Opened::New, Opened::Old] {
        let env = fixture(holder(), false, fast()).await;
        startup(&env, "echo hi");
        let (terminal, outbound) = terminal();
        assert!(terminal.text("early"));
        let opening = env.open_kept_with(Open::New, terminal, outbound);
        env.shells(1).await;
        env.play(0, &[&greeting(opened)]).await;
        env.play(0, &[&replay(80, 24), &replayed()]).await;
        let session = opening.opened().await;
        let mut expected = vec![size_frame(80, 24)];
        if opened == Opened::New {
            expected.push(input_frame(STARTUP));
        }
        expected.push(input_frame(b"early"));
        let got = settled_frames(&env, 0, expected.len()).await;
        assert!(got == expected, "{opened:?}: {:?}", shape(&got));
        session.ssh.close();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_attach_drops_keys_queued_before_hello_and_sends_the_newest_size() {
    let env = fixture(holder(), false, fast()).await;
    startup(&env, "echo hi");
    let (terminal, outbound) = terminal();
    assert!(terminal.text("early"));
    terminal.resize(TermSize { cols: 90, rows: 20, ..SIZE });
    let opening = env.open_kept_with(Open::Attach, terminal, outbound);
    env.shells(1).await;
    env.play(0, &[&greeting(Opened::Old)]).await;
    env.play(0, &[&replay(90, 20), &replayed()]).await;
    let session = opening.opened().await;
    assert!(session.terminal.text("late"));
    let got = settled_frames(&env, 0, 2).await;
    assert!(got == [size_frame(90, 20), input_frame(b"late")], "{:?}", shape(&got));
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn resizes_before_the_first_size_collapse_into_it() {
    let env = fixture(holder(), false, fast()).await;
    let (terminal, outbound) = terminal();
    terminal.resize(TermSize { cols: 100, rows: 30, ..SIZE });
    terminal.resize(TermSize { cols: 90, rows: 20, ..SIZE });
    let opening = env.open_kept_with(Open::New, terminal, outbound);
    env.shells(1).await;
    env.play(0, &[&greeting(Opened::New)]).await;
    env.play(0, &[&replay(90, 20), &replayed()]).await;
    let session = opening.opened().await;
    assert!(session.terminal.text("x"));
    let got = settled_frames(&env, 0, 2).await;
    assert!(got == [size_frame(90, 20), input_frame(b"x")], "{:?}", shape(&got));
    session.terminal.resize(TermSize { cols: 70, rows: 10, ..SIZE });
    let got = settled_frames(&env, 0, 3).await;
    assert!(got[2..] == [size_frame(70, 10)], "{:?}", shape(&got));
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_exit_and_handshake_failures_report_the_fallback_reason() {
    for (status, expected) in [(127, Keeping::NoAgent), (2, Keeping::Version), (1, Keeping::Failed)] {
        let env = fixture(holder(), false, fast()).await;
        if status == 127 {
            startup(&env, "echo hi");
        }
        let opening = env.open_kept(Open::New);
        env.shells(1).await;
        env.end(0, status).await;
        let mut session = opening.opened().await;
        assert!(
            matches!(session.event().await, SessionEvent::Keeping(reason) if reason==expected),
            "exit {status}"
        );
        session.bound().await;
        plain_requests(&env, 1);
        assert_eq!(env.server.commands().len(), 1);
        if status == 127 {
            until(|| received(&env, 1).len() >= STARTUP.len(), "the startup command never reached the shell").await;
            session.quiet(Duration::from_millis(100)).await;
            assert!(received(&env, 1) == STARTUP, "the shell got {} bytes", received(&env, 1).len());
            assert!(received(&env, 0).is_empty());

            env.server.disconnect_all("bye").await;
            let seen = reconnected(&mut session).await;
            assert!(!seen.iter().any(|event| matches!(event, SessionEvent::Keeping(_))), "{seen:?}");
            plain_requests(&env, 2);
            assert_eq!(env.server.commands().len(), 1);
        }
        session.ssh.close();
    }
    let (env, opening) = opening_session().await;
    foreign_greeting(&env).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(sent(&env, 0).is_empty());
    env.server.output(0, Output::Close).await;
    let mut session = opening.opened().await;
    assert!(matches!(session.event().await, SessionEvent::Keeping(Keeping::Version)));
    session.bound().await;
    plain_requests(&env, 1);
    session.ssh.close();
    let config = ServerConfig { reject_exec: true, ..holder() };
    let env = fixture(config, false, fast()).await;
    let mut session = env.open_kept(Open::New).opened().await;
    assert!(matches!(session.event().await, SessionEvent::Keeping(Keeping::Failed)));
    session.bound().await;
    assert_eq!(env.server.requests(), [vec!["exec"], vec!["pty-req", "shell"]]);
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_encoding_other_than_utf8_is_not_tried() {
    let env = fixture(holder(), false, fast()).await;
    env.set_options(|options| options.encoding = "gb18030".to_owned());
    let mut session = env.open_kept(Open::New).opened().await;
    assert!(matches!(session.event().await, SessionEvent::Keeping(Keeping::Encoding)));
    session.bound().await;
    assert!(env.server.commands().is_empty());
    assert_eq!(env.server.requests(), [vec!["pty-req", "shell"]]);
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_plain_fallback_opens_after_the_failed_channel_closed() {
    let one = || ServerConfig {
        max_sessions: Some(1),
        ..holder()
    };
    for reason in [Keeping::NoAgent, Keeping::Version] {
        let env = fixture(one(), false, fast()).await;
        let opening = env.open_kept(Open::New);
        env.shells(1).await;
        if reason == Keeping::NoAgent {
            env.server.output(0, Output::Exit(127)).await;
        } else {
            foreign_greeting(&env).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(env.server.session_opens(), 1);
        env.server.output(0, Output::Close).await;
        let mut session = opening.opened().await;
        assert!(matches!(session.event().await, SessionEvent::Keeping(got) if got==reason), "{reason:?}");
        session.bound().await;
        assert_eq!(env.server.session_opens(), 2);
        session.ssh.close();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ambiguous_end_fails_the_open_without_a_shell() {
    let short = Settings {
        timeouts: Timeouts {
            handshake: Duration::from_secs(1),
            ..Timeouts::default()
        },
        reconnect: fast(),
    };
    for case in 0..4 {
        let env = fixture_with(holder(), false, short).await;
        let opening = env.open_kept(Open::New);
        env.shells(1).await;
        match case {
            0 => env.server.output(0, Output::Close).await,
            1 => {
                env.play(0, &[&session::header(&kept_name(), Opened::Old).into_bytes()]).await;
                env.end(0, 0).await;
            }
            2 => {}
            _ => {
                let over = [&[session::DATA][..], &(session::LIMIT as u32 + 1).to_be_bytes()].concat();
                env.play(0, &[&greeting(Opened::Old), &over]).await;
            }
        }
        let (error, seen) = opening.failed().await;
        let expected = if case == 2 { ChannelError::Timeout } else { ChannelError::Closed };
        assert!(matches!(&error, ManagerError::Channel(error) if *error == expected), "case {case}: {error:?}");
        assert!(seen.is_empty(), "case {case}: {seen:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(env.server.requests(), [vec!["exec"]], "case {case}");
        released(&env).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_attach_only_open_never_falls_back() {
    for case in 0..4 {
        let env = fixture(holder(), false, fast()).await;
        startup(&env, "echo hi");
        if case == 3 {
            env.set_options(|options| options.encoding = "gb18030".to_owned());
        }
        let (terminal, outbound) = terminal();
        let keys = terminal.clone();
        let opening = env.observe_kept(Open::Attach, terminal, outbound, move |event| {
            if matches!(event, SessionEvent::Exited(None)) {
                assert!(!keys.text("x"));
            }
        });
        if case < 3 {
            env.shells(1).await;
            assert_eq!(env.server.commands(), [session::attach(&kept_name(), false).unwrap().into_bytes()]);
        }
        match case {
            0 => {
                env.play(0, &[&session::header(&kept_name(), Opened::Gone).into_bytes()]).await;
                env.end(0, 0).await;
            }
            1 => env.end(0, 127).await,
            2 => {
                foreign_greeting(&env).await;
                env.server.output(0, Output::Close).await;
            }
            _ => {}
        }
        let (_, seen) = opening.failed().await;
        let said = match &seen[..] {
            [SessionEvent::Exited(None)] => 0,
            [SessionEvent::Keeping(Keeping::NoAgent)] => 1,
            [SessionEvent::Keeping(Keeping::Version)] => 2,
            [SessionEvent::Keeping(Keeping::Encoding)] => 3,
            _ => panic!("case {case}: {seen:?}"),
        };
        assert_eq!(said, case);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let requests = env.server.requests();
        assert!(!requests.iter().flatten().any(|request| request == "shell"), "case {case}: {requests:?}");
        assert!(env.server.inputs().iter().all(Vec::is_empty), "case {case}: something was typed");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replay_reaches_the_terminal_at_its_recorded_size() {
    let (env, opening) = replaying().await;
    env.play(0, &[&replay(40, 10), &data(b"\x1b[999;999Hz"), &replayed()]).await;
    let session = opening.opened().await;
    shows(&session.terminal, "z").await;
    assert_eq!(session.terminal.acquire().unwrap().header().cols, 80);
    assert_eq!(cell(&session.terminal, 9, 39), Some('z'));
    let got = settled_frames(&env, 0, 1).await;
    assert!(got == [size_frame(80, 24)], "{:?}", shape(&got));
    assert!(env.server.window_changes().is_empty());
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn live_session_ignores_unknown_and_resize_frames_and_encodes_input() {
    let env = fixture(holder(), false, fast()).await;
    let session = kept(&env).await;
    let resize = wire(session::RESIZE, &session::size(40, 10));
    env.play(0, &[&resize, &wire(99, b"unknown"), &replayed(), &data(b"\x1b[999;999Hz")]).await;
    shows(&session.terminal, "z").await;
    assert_eq!(cell(&session.terminal, 23, 79), Some('z'));

    assert!(session.terminal.text("hi"));
    frames(&env, 0, 2).await;
    session.terminal.resize(TermSize { cols: 100, rows: 30, ..SIZE });
    frames(&env, 0, 3).await;
    let long = "y".repeat(session::LIMIT + 10);
    assert!(session.terminal.text(&long));
    let deadline = Instant::now() + WAIT;
    let got = loop {
        let got = sent(&env, 0);
        if got[3..].iter().map(|(_, payload)| payload.len()).sum::<usize>() >= long.len() {
            break got;
        }
        assert!(Instant::now() < deadline, "{:?}", shape(&got));
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    assert!(got[..3] == [size_frame(80, 24), input_frame(b"hi"), size_frame(100, 30)], "{:?}", shape(&got));
    assert!(
        got[3..]
            .iter()
            .all(|(kind, payload)| *kind == session::INPUT && payload.len() <= session::LIMIT),
        "{:?}",
        shape(&got)
    );
    assert!(got.len() > 4, "{:?}", shape(&got));
    assert!(got[3..].iter().flat_map(|(_, payload)| payload).copied().eq(long.bytes()));
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn hostile_frames_do_not_panic_or_allocate() {
    let over = [&[session::DATA][..], &u32::MAX.to_be_bytes()].concat();
    let noise = vec![b'x'; session::LIMIT];
    let failing: [&[&[u8]]; 4] = [
        &[&noise, &greeting(Opened::Old)],
        &[&greeting(Opened::Old), &over],
        &[&session::header(&kept_name(), Opened::Old).into_bytes(), &data(b"early")],
        &[&session::header(&kept_name(), Opened::Old).into_bytes(), &wire(session::HELLO, &[0, 1])],
    ];
    for (case, parts) in failing.into_iter().enumerate() {
        let (env, opening) = opening_session().await;
        env.play(0, parts).await;
        let (error, seen) = opening.failed().await;
        assert!(matches!(error, ManagerError::Channel(ChannelError::Closed)), "case {case}: {error:?}");
        assert!(seen.is_empty(), "case {case}: {seen:?}");
        released(&env).await;
    }

    for (cols, rows) in [(0, 0), (4096, 4096)] {
        let (env, opening) = replaying().await;
        env.play(
            0,
            &[
                &replay(cols, rows),
                &wire(session::RESIZE, &session::size(cols, rows)),
                &data(b"\x1b[999;999Hz"),
                &replayed(),
            ],
        )
        .await;
        let session = opening.opened().await;
        shows(&session.terminal, "z").await;
        assert_eq!(cell(&session.terminal, 23, 79), Some('z'), "{cols}x{rows}");
        session.ssh.close();
    }

    let env = fixture(holder(), false, fast()).await;
    let mut session = kept(&env).await;
    env.play(0, &[&wire(session::EXIT, &[0, 0, 1])]).await;
    assert!(matches!(session.event().await, SessionEvent::Exited(None)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replay_that_stops_fails_after_the_idle_deadline_and_a_dripping_one_at_the_cap() {
    let (env, opening) = replaying().await;
    let started = Instant::now();
    env.play(0, &[&replay(80, 24), &data(b"partial")]).await;
    let terminal = opening.terminal.clone();
    let (error, seen) = opening.failed().await;
    let took = started.elapsed();
    assert!(matches!(error, ManagerError::Channel(ChannelError::Timeout)), "{error:?}");
    assert!(seen.is_empty(), "{seen:?}");
    assert!(took >= REPLAY_IDLE && took < REPLAY_LIMIT, "{took:?}");
    terminal.feed(b"|free");
    shows(&terminal, "|free").await;
    released(&env).await;

    let (env, opening) = opening_session().await;
    let started = Instant::now();
    env.play(0, &[&greeting(Opened::Old)]).await;
    frames(&env, 0, 1).await;
    env.play(0, &[&replay(80, 24)]).await;
    let terminal = opening.terminal.clone();
    let failing = opening.failed();
    tokio::pin!(failing);
    let (error, _) = loop {
        tokio::select! {
            failed = &mut failing => break failed,
            () = tokio::time::sleep(REPLAY_IDLE / 4) => env.play(0, &[&data(b".")]).await,
        }
    };
    let took = started.elapsed();
    assert!(matches!(error, ManagerError::Channel(ChannelError::Timeout)), "{error:?}");
    assert!(took >= REPLAY_LIMIT && took < REPLAY_LIMIT + REPLAY_IDLE, "{took:?}");
    terminal.feed(b"|free");
    shows(&terminal, "|free").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_replay_that_keeps_arriving_is_not_cut() {
    let (env, opening) = replaying().await;
    env.play(0, &[&replay(80, 24)]).await;
    let started = Instant::now();
    while started.elapsed() < REPLAY_IDLE * 2 {
        tokio::time::sleep(REPLAY_IDLE / 4).await;
        env.play(0, &[&data(b".")]).await;
    }
    env.play(0, &[&data(b"slow"), &replayed()]).await;
    let mut session = opening.opened().await;
    assert!(matches!(session.event().await, SessionEvent::Keeping(Keeping::On)));
    shows(&session.terminal, "slow").await;
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exit_before_replayed_opens_then_exits() {
    let (env, opening) = replaying().await;
    env.play(0, &[&replay(80, 24), &data(b"bye"), &exit(3)]).await;
    let mut session = opening.opened().await;
    assert!(matches!(session.event().await, SessionEvent::Keeping(Keeping::On)));
    session.bound().await;
    assert!(matches!(session.event().await, SessionEvent::Exited(Some(3))));
    shows(&session.terminal, "bye").await;
    session.terminal.feed(b"|after");
    shows(&session.terminal, "|after").await;
    assert!(!session.terminal.text("x"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_query_right_after_replayed_is_answered() {
    let (env, opening) = replaying().await;
    env.play(0, &[&replay(80, 24), &data(b"\x1b[c"), &replayed(), &data(b"\x1b[c")]).await;
    let session = opening.opened().await;
    let got = settled_frames(&env, 0, 2).await;
    let inputs: Vec<_> = got.iter().filter(|(kind, _)| *kind == session::INPUT).collect();
    assert_eq!(inputs.len(), 1, "{:?}", shape(&got));
    assert!(inputs[0].1.starts_with(b"\x1b[?"));
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_during_replay_are_forwarded_and_a_new_replay_resets_the_screen() {
    let (env, opening) = replaying().await;
    env.play(0, &[&replay(80, 24), &data(b"history")]).await;
    assert!(opening.terminal.text("k"));
    let got = frames(&env, 0, 2).await;
    assert!(got == [size_frame(80, 24), input_frame(b"k")], "{:?}", shape(&got));
    assert!(!opening.task.is_finished());

    env.play(0, &[&replay(80, 24), &data(b"first")]).await;
    env.play(0, &[&replay(80, 24), &data(b"second"), &replayed()]).await;
    let session = opening.opened().await;
    shows(&session.terminal, "second").await;
    assert!(!unwrapped(&session.terminal).contains("first"));
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exit_frame_ends_the_session_with_its_code() {
    let codes: [(&[u8], Option<u32>); 4] = [(&[0, 0, 0, 0], Some(0)), (&[0, 0, 0, 3], Some(3)), (&[0xff; 4], None), (&[0, 0, 3], None)];
    for (payload, code) in codes {
        let env = fixture(holder(), false, fast()).await;
        let mut session = kept(&env).await;
        env.play(0, &[&wire(session::EXIT, payload)]).await;
        let event = session.event().await;
        assert!(matches!(event, SessionEvent::Exited(got) if got == code), "{event:?}");
        assert!(!session.terminal.text("x"));
        session.ssh.reconnect_now();
        session.quiet(Duration::from_millis(300)).await;
        assert_eq!(env.server.session_opens(), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exit_already_delivered_wins_over_a_close() {
    let orders: [&[Output]; 3] = [
        &[Output::Exit(0), Output::Eof, Output::Close],
        &[Output::Eof, Output::Exit(1), Output::Close],
        &[Output::Close],
    ];
    for (order, ends) in orders.into_iter().enumerate() {
        let env = fixture(holder(), false, fast()).await;
        let mut session = kept(&env).await;
        env.play(0, &[&exit(5)]).await;
        for end in ends {
            env.server.output(0, end.clone()).await;
        }
        let event = session.event().await;
        assert!(matches!(event, SessionEvent::Exited(Some(5))), "order {order}: {event:?}");
        session.quiet(Duration::from_millis(300)).await;
        assert_eq!(env.server.session_opens(), 1);
    }

    let env = fixture(holder(), false, fast()).await;
    let mut session = kept(&env).await;
    env.play(0, &[&data(b"done"), &exit(6)]).await;
    shows(&session.terminal, "done").await;
    env.server.disconnect_all("bye").await;
    let event = session.event().await;
    assert!(matches!(event, SessionEvent::Exited(Some(6))), "{event:?}");
    session.quiet(Duration::from_millis(300)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_write_does_not_hide_an_exit_frame() {
    let config = ServerConfig { window_size: 4096, ..holder() };
    let env = fixture(config, true, fast()).await;
    let mut session = kept(&env).await;
    let before = received(&env, 0).len();
    env.relay().hold_upstream();
    assert!(session.terminal.text(&"a".repeat(STALLED)));
    timeout(WAIT, env.relay().holding(4096))
        .await
        .expect("a window of the write never reached the relay");
    assert_eq!(received(&env, 0).len(), before);
    env.play(0, &[&exit(4)]).await;
    let event = session.event().await;
    assert!(matches!(event, SessionEvent::Exited(Some(4))), "{event:?}");
    assert_eq!(received(&env, 0).len(), before, "the write went on");
    env.relay().release();
    session.quiet(Duration::from_millis(300)).await;
    assert!(!session.terminal.text("x"));
    assert_eq!(env.server.session_opens(), 1);
}

async fn reattached(env: &Fixture, session: &mut Session, channel: usize, text: &[u8]) -> Vec<SessionEvent> {
    env.shells(channel + 1).await;
    assert_eq!(env.server.commands()[channel], session::attach(&kept_name(), false).unwrap().into_bytes());
    assert_eq!(env.server.requests()[channel], ["exec"]);
    env.play(channel, &[&greeting(Opened::Old)]).await;
    frames(env, channel, 1).await;
    env.play(channel, &[&replay(80, 24), &data(text), &replayed()]).await;
    let seen = reconnected(session).await;
    assert!(
        matches!(
            seen[..],
            [.., SessionEvent::Keeping(Keeping::On), SessionEvent::Bound(_), SessionEvent::Reconnected]
        ),
        "{seen:?}"
    );
    seen
}

fn closed_channel(event: &SessionEvent) -> bool {
    matches!(event, SessionEvent::Disconnected(Disconnect::Io(reason)) if reason == "session channel closed")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_that_ends_while_the_transport_lives_reconnects_at_once() {
    for status in [None, Some(137)] {
        let env = fixture(holder(), false, fast()).await;
        let mut session = kept(&env).await;
        match status {
            Some(status) => env.end(0, status).await,
            None => env.server.output(0, Output::Close).await,
        }
        let event = session.event().await;
        assert!(closed_channel(&event), "{event:?}");
        reattached(&env, &mut session, 1, b"back").await;
        shows(&session.terminal, "back").await;
        assert_eq!(env.server.accepted_connections(), 1);
        session.ssh.close();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_lost_mid_replay_ends_that_replay_and_reattaches() {
    let env = fixture(holder(), false, fast()).await;
    let mut session = kept(&env).await;
    env.play(0, &[&replay(80, 24), &data(b"half")]).await;
    env.server.output(0, Output::Close).await;
    let event = session.event().await;
    assert!(closed_channel(&event), "{event:?}");
    session.terminal.feed(b"|free");
    shows(&session.terminal, "|free").await;

    env.shells(2).await;
    env.play(1, &[&greeting(Opened::Old)]).await;
    frames(&env, 1, 1).await;
    env.play(1, &[&replay(80, 24), &data(b"cut")]).await;
    env.server.output(1, Output::Close).await;
    let seen = reattached(&env, &mut session, 2, b"whole").await;
    let bound = seen.iter().filter(|event| matches!(event, SessionEvent::Bound(_))).count();
    assert_eq!(bound, 1, "{seen:?}");
    assert!(
        seen.iter().any(|event| matches!(event, SessionEvent::Reconnecting { attempt: 1, .. })),
        "{seen:?}"
    );
    shows(&session.terminal, "whole").await;
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reconnect_attaches_only_and_a_gone_session_exits_without_retrying() {
    for redial in [false, true] {
        let env = fixture(holder(), false, fast()).await;
        startup(&env, "echo hi");
        let mut session = kept(&env).await;
        match redial {
            true => env.server.disconnect_all("bye").await,
            false => env.server.output(0, Output::Close).await,
        }
        assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
        env.shells(2).await;
        assert_eq!(env.server.commands()[1], session::attach(&kept_name(), false).unwrap().into_bytes());
        env.play(1, &[&session::header(&kept_name(), Opened::Gone).into_bytes()]).await;
        env.end(1, 0).await;
        let seen = session.until(|event| matches!(event, SessionEvent::Exited(_))).await;
        assert!(matches!(seen[..], [.., SessionEvent::Exited(None)]), "{seen:?}");
        assert!(!seen.iter().any(|event| matches!(event, SessionEvent::Bound(_))), "{seen:?}");
        assert!(!session.terminal.text("x"));
        session.ssh.reconnect_now();
        session.quiet(Duration::from_millis(300)).await;
        assert_eq!(env.server.commands().len(), 2);
        assert_eq!(env.server.accepted_connections(), 1 + usize::from(redial));
        assert!(env.server.inputs()[1].is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reconnect_reports_keeping_bound_then_reconnected() {
    let env = fixture(holder(), true, fast()).await;
    integrated(&env, true);
    startup(&env, "echo hi");
    let mut session = kept(&env).await;
    let first = crate::ssh::manager_tests::line(&env.manager);
    env.relay().cut();
    assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
    assert!(session.terminal.text("lost"));
    session.terminal.resize(TermSize { cols: 100, rows: 30, ..SIZE });
    env.relay().restore();
    env.shells(2).await;
    env.play(1, &[&greeting(Opened::Old)]).await;
    let got = settled_frames(&env, 1, 1).await;
    assert!(got == [size_frame(100, 30)], "{:?}", shape(&got));
    env.play(1, &[&replay(80, 24), &replayed()]).await;
    let seen = reconnected(&mut session).await;
    let [.., SessionEvent::Keeping(Keeping::On), SessionEvent::Bound(second), SessionEvent::Reconnected] = seen[..] else {
        panic!("{seen:?}");
    };
    assert_ne!(second, first);
    assert!(session.terminal.text("after"));
    let got = settled_frames(&env, 1, 2).await;
    assert!(got == [size_frame(100, 30), input_frame(b"after")], "{:?}", shape(&got));
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn frames_of_an_old_generation_touch_nothing() {
    let env = fixture(holder(), true, fast()).await;
    let mut session = kept(&env).await;
    let old = hold_first_feed(&env, 1);
    env.play(0, &[&replay(80, 24), &data(b"stale"), &replayed()]).await;
    old.held.recv_timeout(WAIT).expect("the old channel's frame never arrived");
    env.relay().cut();
    assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
    env.relay().restore();
    reattached(&env, &mut session, 1, b"fresh").await;
    shows(&session.terminal, "fresh").await;
    old.release.send(()).unwrap();
    old.fed.recv_timeout(WAIT).expect("the held frame never ran");
    session.quiet(Duration::from_millis(100)).await;
    assert!(!unwrapped(&session.terminal).contains("stale"));
    session.terminal.feed(b"|live");
    shows(&session.terminal, "|live").await;
    session.ssh.close();
}

fn watched() -> (Arc<Terminal>, OutboundRx, Arc<Mutex<Vec<bool>>>) {
    let (tx, rx) = outbound_channel(1024);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let events = Box::new(move |event| {
        if let TermEvent::Replay(on) = event {
            log.lock().unwrap().push(on);
        }
    });
    (Terminal::new(SIZE, Palette::default(), 100, tx, events), rx, seen)
}

async fn replay_is(seen: &Mutex<Vec<bool>>, on: bool) {
    until(|| seen.lock().unwrap().last() == Some(&on), &format!("the replay never became {on}")).await;
}

fn handshaking(config: ServerConfig, relayed: bool) -> impl Future<Output = Fixture> {
    let timeouts = Timeouts {
        handshake: Duration::from_secs(1),
        ..Timeouts::default()
    };
    fixture_with(config, relayed, Settings { timeouts, reconnect: fast() })
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exit_status_followed_by_a_lost_transport_does_not_fall_back() {
    let env = fixture(holder(), true, fast()).await;
    let opening = env.open_kept(Open::New);
    env.shells(1).await;
    env.server.output(0, Output::Exit(127)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    env.relay().cut();
    let (error, events) = opening.failed().await;
    assert!(matches!(error, ManagerError::Channel(ChannelError::TransportLost)), "{error:?}");
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(env.server.requests(), [["exec"]]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_protocol_whose_channel_never_closes_does_not_fall_back() {
    let env = handshaking(holder(), false).await;
    let opening = env.open_kept(Open::New);
    env.shells(1).await;
    foreign_greeting(&env).await;
    let (error, events) = opening.failed().await;
    assert!(matches!(error, ManagerError::Channel(ChannelError::Timeout)), "{error:?}");
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(env.server.requests(), [["exec"]]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exit_handed_over_while_the_handshake_write_fails_opens_then_exits() {
    let config = ServerConfig { window_size: 1, ..holder() };
    let env = handshaking(config, false).await;
    startup(&env, "echo hi");
    let opening = env.open_kept(Open::New);
    env.shells(1).await;
    env.play(0, &[&greeting(Opened::New)]).await;
    env.input(0, |input| !input.is_empty()).await;
    env.play(0, &[&exit(5)]).await;
    let mut session = opening.opened().await;
    assert!(matches!(session.event().await, SessionEvent::Keeping(Keeping::On)));
    session.bound().await;
    assert!(matches!(session.event().await, SessionEvent::Exited(Some(5))));
    assert_eq!(env.server.commands().len(), 1);
}

#[tokio::test]
async fn a_flood_of_replays_hands_over_one_completion() {
    let (mut sink, _ended, mut hosted) = super::wire(None, kept_name(), false);
    sink(ChannelEvent::Data(greeting(Opened::Old).into()));
    let pair = [replay(80, 24), replayed()].concat();
    for _ in 0..100 {
        sink(ChannelEvent::Data(pair.repeat(100).into()));
    }
    let mut handed = 0;
    while hosted.handed.try_recv().is_ok() {
        handed += 1;
    }
    assert_eq!(handed, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_later_replay_that_stops_reconnects_after_the_idle_deadline() {
    let env = fixture(holder(), false, fast()).await;
    let (terminal, outbound, seen) = watched();
    let mut session = attached(&env, env.open_kept_with(Open::New, terminal, outbound), 0).await;
    env.play(0, &[&replay(80, 24), &data(b"half")]).await;
    replay_is(&seen, true).await;
    let started = Instant::now();
    let event = session.event().await;
    assert!(closed_channel(&event), "{event:?}");
    assert!(started.elapsed() >= REPLAY_IDLE - Duration::from_millis(100));
    replay_is(&seen, false).await;
    reattached(&env, &mut session, 1, b"back").await;
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_or_reopening_mid_replay_ends_the_replay() {
    let env = fixture(holder(), false, fast()).await;
    let (terminal, outbound, seen) = watched();
    let session = attached(&env, env.open_kept_with(Open::New, terminal.clone(), outbound), 0).await;
    env.play(0, &[&replay(80, 24), &data(b"half")]).await;
    replay_is(&seen, true).await;
    session.ssh.close();
    replay_is(&seen, false).await;

    terminal.replay(Replay::Begin { cols: 80, rows: 24 });
    replay_is(&seen, true).await;
    let (_, outbound) = super::tests::terminal();
    let opening = env.open_kept_with(Open::Attach, terminal, outbound);
    env.shells(2).await;
    replay_is(&seen, false).await;
    env.play(1, &[&session::header(&kept_name(), Opened::Gone).into_bytes()]).await;
    opening.failed().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_later_replay_that_keeps_dripping_reconnects_at_the_cap() {
    let env = fixture(holder(), false, fast()).await;
    let mut session = kept(&env).await;
    env.play(0, &[&replay(80, 24)]).await;
    let started = Instant::now();
    let event = loop {
        assert!(started.elapsed() < WAIT, "the dripping replay was never cut");
        if let Ok(event) = timeout(Duration::from_millis(200), session.events.recv()).await {
            break event.unwrap();
        }
        env.play(0, &[&data(b"."), &replay(80, 24)]).await;
    };
    assert!(closed_channel(&event), "{event:?}");
    assert!(started.elapsed() >= REPLAY_LIMIT - Duration::from_millis(100));
    reattached(&env, &mut session, 1, b"back").await;
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_attach_only_open_answered_new_fails_without_feeding_or_writing() {
    let env = fixture(holder(), false, fast()).await;
    let (terminal, outbound, seen) = watched();
    let opening = env.open_kept_with(Open::Attach, terminal, outbound);
    env.shells(1).await;
    env.play(0, &[&greeting(Opened::New), &replay(80, 24), &data(b"x")]).await;
    let (error, events) = opening.failed().await;
    assert!(matches!(error, ManagerError::Channel(ChannelError::Closed)), "{error:?}");
    assert!(events.is_empty(), "{events:?}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(sent(&env, 0).is_empty());
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reconnect_answered_new_is_a_failed_attempt_without_writing() {
    let env = fixture(holder(), false, fast()).await;
    let mut session = kept(&env).await;
    env.server.output(0, Output::Close).await;
    let event = session.event().await;
    assert!(closed_channel(&event), "{event:?}");
    env.shells(2).await;
    env.play(1, &[&greeting(Opened::New), &replay(80, 24), &data(b"x")]).await;
    let seen = reattached(&env, &mut session, 2, b"back").await;
    assert!(
        seen.iter().any(|event| matches!(event, SessionEvent::Reconnecting { attempt: 1, .. })),
        "{seen:?}"
    );
    assert!(sent(&env, 1).is_empty());
    assert!(!unwrapped(&session.terminal).contains('x'));
    session.ssh.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replay_completed_together_with_the_close_opens_and_then_reconnects() {
    let env = fixture(holder(), false, fast()).await;
    let held = hold_first_feed(&env, 1);
    let opening = env.open_kept(Open::New);
    env.shells(1).await;
    env.play(0, &[&greeting(Opened::New)]).await;
    frames(&env, 0, 1).await;
    env.play(0, &[&replay(80, 24)]).await;
    held.held.recv_timeout(WAIT).expect("the replay never reached the terminal");
    env.play(0, &[&replayed()]).await;
    env.server.output(0, Output::Close).await;
    until(
        || crate::ssh::manager_tests::pooled(&env.manager).transport.channel_count() == 0,
        "the close never reached the client",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    held.release.send(()).unwrap();
    let mut session = opening.opened().await;
    assert!(matches!(session.event().await, SessionEvent::Keeping(Keeping::On)));
    session.bound().await;
    let event = session.event().await;
    assert!(closed_channel(&event), "{event:?}");
    reattached(&env, &mut session, 1, b"back").await;
    session.ssh.close();
}
