//! Exercise the kept-session wire protocol and stalled readers via scripts/e2e.sh.
//! Run holders only in the jump container. Serialize because setup ends the user's
//! sessions. Always release blocked SSH callbacks, including on assertion failure.
//!
//! Strip shell noise with the appropriate PTY line endings. Compare signal state to
//! a plain exec because sshd ignores signal 34. Read masks with shell builtins since
//! dash blocks signals around fork and wait. During shutdown a pre-replay disconnect
//! needs confirmation that the session is gone. Once replay starts, require EXIT.
//! Keep terminal contents out of failure output.
//! docker exec --privileged keeps the seccomp filter, so remount /proc from a privileged container.

mod common;

use std::fmt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use common::{Grid, NoPrompts, grid, sum};
use rokan_collect::session::{self as wire, Decoder, Hello, Listed, Opened};
use rokan_core::connections::{AuthRef, ConnectionDraft, SecretChange};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{ConnectionManager, Mode, Settings};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh::Endpoint;
use rokan_ssh::channel::{ChannelEvent, ChannelOwner, SessionChannel};
use rokan_ssh::transport::WINDOW;
use rokan_ssh_testkit::{E2eEnv, Relay};
use rokan_term::palette::Palette;
use rokan_term::session::{Outbound, OutboundRx, TermSize, Terminal, TryRecv, outbound_channel};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep, timeout};
use uuid::Uuid;
use zeroize::Zeroizing;

const WAIT: Duration = Duration::from_secs(60);
const SETTLE: Duration = Duration::from_secs(10);
const COLS: u16 = 80;
const ROWS: u16 = 24;
const SCROLLBACK: usize = 10_000;
const PASSWORD: &str = "rokan-test-pw";
const WORK: &str = "/tmp/rokan-e2e-sessions";
const QUEUE: usize = 1 << 20;
const LINE: usize = "line 00000000\r\n".len();
const NOISE: &[u8] = b"rokan-e2e-noise\n";
const RSS_LIMIT_KB: u64 = 8192;
const MASKS: &str = r#"echo "Umask: $(umask)"; while read -r k v; do case $k in SigBlk:|SigIgn:) printf "%s\t%s\n" "$k" "$v";; esac; done < /proc/$$/status"#;
const PROCS: &str = r#"for p in /proc/[0-9]*; do
  read -r s 2>/dev/null < "$p/stat" || continue
  u=; while read -r k v rest; do if [ "$k" = Uid: ]; then u=$v; break; fi; done 2>/dev/null < "$p/status"
  c=$(tr '\0' ' ' 2>/dev/null < "$p/cmdline")
  printf '%s|%s|%s|%s\n' "${p#/proc/}" "$u" "${s##*) }" "$c"
done; true"#;
const BACKLOG: &str = r#"use Socket; use Fcntl;
my ($path, $note) = @ARGV; my @held;
while (1) {
  socket(my $s, PF_UNIX, SOCK_STREAM, 0) or die;
  fcntl($s, F_SETFL, fcntl($s, F_GETFL, 0) | O_NONBLOCK);
  if (connect($s, pack_sockaddr_un($path))) { push @held, $s; next; }
  last if $!{EAGAIN};
  die "connect: $!";
}
open(my $out, '>', $note) or die; print $out scalar(@held), "\n"; close $out;
sleep 120;"#;

static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static TAGS: AtomicU64 = AtomicU64::new(0);

fn uuid() -> Uuid {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).unwrap();
    Uuid::from_bytes(bytes)
}

fn fresh() -> String {
    uuid().simple().to_string()
}

fn tag() -> String {
    format!("t{}", TAGS.fetch_add(1, Ordering::Relaxed))
}

fn sh(script: &str) -> String {
    format!("/bin/sh -c {}", rokan_collect::quote(script))
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

fn onlcr(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 16);
    for &byte in bytes {
        if byte == b'\n' {
            out.push(b'\r');
        }
        out.push(byte);
    }
    out
}

fn median(mut values: Vec<Duration>) -> Duration {
    values.sort();
    values[values.len() / 2]
}

struct Exec {
    status: Option<u32>,
    stdout: Vec<u8>,
}

impl Exec {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
}

struct Proc {
    pid: u32,
    uid: u32,
    state: char,
    ppid: u32,
    ticks: u64,
    cmd: String,
}

fn procs(listing: &str) -> Vec<Proc> {
    listing
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '|');
            let pid = parts.next()?.parse().ok()?;
            let uid = parts.next()?.parse().ok()?;
            let fields: Vec<&str> = parts.next()?.split_whitespace().collect();
            let cmd = parts.next().unwrap_or_default().trim_end().to_owned();
            let number = |at: usize| fields.get(at)?.parse::<u64>().ok();
            Some(Proc {
                pid,
                uid,
                state: fields.first()?.chars().next()?,
                ppid: number(1)? as u32,
                ticks: number(11)? + number(12)?,
                cmd,
            })
        })
        .collect()
}

struct Env {
    _data: tempfile::TempDir,
    _home: tempfile::TempDir,
    e2e: E2eEnv,
    uid: u32,
    home: String,
    manager: Arc<ConnectionManager>,
    id: Uuid,
}

fn env(user: &'static str) -> Env {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let port = e2e.port;
    env_via(user, e2e, port)
}

fn env_via(user: &'static str, e2e: E2eEnv, port: u16) -> Env {
    let data = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(data.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
        panic!("fresh vault not ready");
    };
    let auth = if user == "sess" {
        let key = vault.import_private_key("e2e", &std::fs::read_to_string(&e2e.user_key).unwrap(), None).unwrap();
        vec![AuthRef::Key(key.id)]
    } else {
        vec![AuthRef::Password]
    };
    let password = if user != "sess" {
        SecretChange::Set(Zeroizing::new(PASSWORD.to_owned()))
    } else {
        SecretChange::Keep
    };
    let id = vault
        .save_connection(
            None,
            ConnectionDraft {
                name: user.to_owned(),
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
                options: Default::default(),
            },
            None,
            password,
            SecretChange::Keep,
        )
        .unwrap()
        .id;
    let endpoint = Endpoint {
        host: Endpoint::parse_host(&e2e.host).unwrap(),
        port,
    };
    vault.trust_host_key_if_unknown(&endpoint, &e2e.host_key).unwrap();
    let manager = ConnectionManager::new(
        Arc::new(Mutex::new(vault)),
        Handle::current(),
        home.path().to_owned(),
        Arc::new(NoPrompts),
        Settings::default(),
    );
    let mut env = Env {
        _data: data,
        _home: home,
        e2e,
        uid: 0,
        home: String::new(),
        manager,
        id,
    };
    let account = env.root(&format!("id -u {user}; getent passwd {user} | cut -d: -f6"));
    let mut lines = account.lines();
    env.uid = lines.next().unwrap().parse().unwrap();
    env.home = lines.next().unwrap().to_owned();
    env
}

async fn setup(user: &'static str) -> Env {
    let env = env(user);
    let ended = env.end(None).await;
    assert_eq!(ended.status, Some(0), "ending the sessions left by an earlier test failed");
    if user == "sess" {
        env.docker("sess", &format!("mkdir -p -m 700 {WORK}"), b"");
    }
    env
}

impl Env {
    fn dir(&self) -> String {
        format!("{}/.local/share/rokan-agent", self.home)
    }

    fn docker(&self, user: &str, script: &str, stdin: &[u8]) -> String {
        common::docker(&self.e2e.container, user, script, stdin)
    }

    fn spawn(&self, user: &str, script: &str) -> Child {
        Command::new("docker")
            .args(["exec", "-u", user, &self.e2e.container, "sh", "-c", script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    fn root(&self, script: &str) -> String {
        self.docker("root", script, b"")
    }

    fn exists(&self, path: &str) -> bool {
        self.root(&format!("if [ -e '{path}' ] || [ -L '{path}' ]; then echo yes; fi")).trim() == "yes"
    }

    fn socket(&self, name: &str) -> String {
        format!("{}/sessions/{name}.sock", self.dir())
    }

    fn procs(&self) -> Vec<Proc> {
        procs(&self.root(PROCS))
            .into_iter()
            .filter(|process| process.uid == self.uid && process.state != 'Z')
            .collect()
    }

    fn holders(&self) -> Vec<(u32, String)> {
        self.procs()
            .into_iter()
            .filter(|process| process.cmd.contains("/rokan-agent session host "))
            .filter_map(|process| Some((process.pid, process.cmd.rsplit(' ').next()?.to_owned())))
            .collect()
    }

    fn holder(&self, name: &str) -> Option<u32> {
        let found: Vec<u32> = self.holders().into_iter().filter(|(_, held)| held == name).map(|(pid, _)| pid).collect();
        assert!(found.len() <= 1, "{} holders for one session", found.len());
        found.first().copied()
    }

    async fn shell(&self, name: &str) -> u32 {
        let deadline = Instant::now() + WAIT;
        loop {
            let processes = self.procs();
            let holders: Vec<u32> = processes
                .iter()
                .filter(|process| process.cmd.contains("/rokan-agent session host ") && process.cmd.ends_with(name))
                .map(|process| process.pid)
                .collect();
            assert!(holders.len() <= 1, "{} holders for one session", holders.len());
            let shells: Vec<u32> = processes
                .iter()
                .filter(|process| holders.contains(&process.ppid))
                .map(|process| process.pid)
                .collect();
            assert!(shells.len() <= 1, "{} shells for one session", shells.len());
            if let Some(&shell) = shells.first() {
                return shell;
            }
            assert!(Instant::now() < deadline, "the session has no shell");
            sleep(Duration::from_millis(100)).await;
        }
    }

    fn alive(&self, pid: u32) -> bool {
        self.procs().iter().any(|process| process.pid == pid)
    }

    async fn gone(&self, what: &str, done: impl Fn(&Env) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done(self) {
            assert!(Instant::now() < deadline, "{what}");
            sleep(Duration::from_millis(200)).await;
        }
    }

    fn rss(&self, pid: u32) -> u64 {
        let status = self.root(&format!("grep '^VmRSS:' /proc/{pid}/status"));
        status.split_whitespace().nth(1).unwrap().parse().unwrap()
    }

    fn ticks(&self, pid: u32) -> u64 {
        self.procs().into_iter().find(|process| process.pid == pid).expect("the process is gone").ticks
    }

    async fn exec(&self, command: &str) -> Exec {
        let (events_tx, mut events) = unbounded_channel();
        let sink = Box::new(move |event| {
            let _ = events_tx.send(event);
        });
        let opening = self
            .manager
            .open_channel(self.id, Mode::Interactive, ChannelOwner::Command(uuid()), None, Some(command.to_owned()), sink);
        let _channel = timeout(WAIT, opening).await.expect("exec open timed out").unwrap();
        let (mut status, mut stdout) = (None, Vec::new());
        while let Some(event) = timeout(WAIT, events.recv()).await.expect("exec timed out") {
            match event {
                ChannelEvent::Data(bytes) => stdout.extend_from_slice(&bytes),
                ChannelEvent::ExitStatus(code) => status = Some(code),
                ChannelEvent::Closed(_) => break,
                _ => {}
            }
        }
        Exec { status, stdout }
    }

    async fn agent(&self, args: &str) -> Exec {
        self.exec(&sh(&format!(
            r#"d="$HOME/.local/share/rokan-agent"; exec /opt/rokan-agent/bin/rokan-agent {args}"#
        )))
        .await
    }

    async fn list(&self) -> Vec<Listed> {
        let listed = self.agent(r#"session list "$d""#).await;
        assert_eq!(listed.status, Some(0), "session list failed");
        wire::listed(&listed.stdout)
    }

    async fn end(&self, name: Option<&str>) -> Exec {
        self.agent(&format!(r#"session end "$d" {}"#, name.unwrap_or_default())).await
    }

    async fn ended(&self, name: &str) {
        assert_eq!(self.end(Some(name)).await.status, Some(0), "session end failed");
    }

    async fn opened_later(&self, name: &str) -> Opened {
        let deadline = Instant::now() + SETTLE;
        loop {
            let open = Open {
                view: false,
                start: false,
                ..Open::default()
            };
            let client = self.open(name, open).await;
            client
                .wait("a header or the channel's close", |state| state.opened.is_some() || state.closed)
                .await;
            let opened = client.with(|state| state.opened);
            client.channel.close().await;
            if opened == Some(Opened::Gone) || Instant::now() >= deadline {
                return opened.expect("an attach without new wrote no header");
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    async fn attach(&self, name: &str, new: bool) -> Client {
        self.open(name, Open { new, ..Open::default() }).await
    }

    async fn open(&self, name: &str, open: Open) -> Client {
        let (tx, outbound) = outbound_channel(1024);
        let (cols, rows) = open.size;
        let terminal = Terminal::new(
            TermSize {
                cols,
                rows,
                cell_width: 8,
                cell_height: 16,
            },
            Palette::default(),
            SCROLLBACK,
            tx,
            Box::new(|_| {}),
        );
        let state = Arc::new(Mutex::new(State {
            size: open.size,
            ..State::default()
        }));
        let gate = Arc::new(Gate::default());
        let (out, mut queued) = unbounded_channel::<Option<Vec<u8>>>();
        let sink = {
            let (state, terminal, gate, out, name) = (state.clone(), terminal.clone(), gate.clone(), out.clone(), name.to_owned());
            let (answer, view) = (open.answer, open.view);
            Box::new(move |event| {
                gate.pass();
                let mut state = state.lock().unwrap();
                match event {
                    ChannelEvent::Data(bytes) if state.opened.is_some() => state.decoder.push(&bytes),
                    ChannelEvent::Data(bytes) => {
                        state.early.extend_from_slice(&bytes);
                        if let Some((opened, through)) = wire::opened(&state.early, &name) {
                            let early = std::mem::take(&mut state.early);
                            state.opened = Some(opened);
                            state.noise = through - wire::header(&name, opened).len();
                            state.decoder.push(&early[through..]);
                        }
                    }
                    ChannelEvent::ExitStatus(code) => state.status = Some(code),
                    ChannelEvent::Closed(_) => state.closed = true,
                    _ => {}
                }
                deliver(&mut state, &terminal, &outbound, answer, view, &out);
            })
        };
        let command = format!("{}{}", open.prefix, wire::attach(name, open.new).unwrap());
        let opening = self
            .manager
            .open_channel(self.id, Mode::Interactive, ChannelOwner::Command(uuid()), None, Some(command), sink);
        let channel = Arc::new(timeout(WAIT, opening).await.expect("attach open timed out").unwrap());
        let writer = channel.clone();
        tokio::spawn(async move {
            while let Some(bytes) = queued.recv().await {
                let Some(bytes) = bytes else {
                    writer.eof().await;
                    continue;
                };
                if writer.write(&bytes).await.is_err() {
                    break;
                }
            }
        });
        let client = Client {
            channel,
            terminal,
            state,
            gate,
            out,
        };
        if let Some(run) = &open.run {
            client.send(wire::RUN, run.as_bytes());
        }
        if open.start {
            client.send(wire::SIZE, &wire::size(cols, rows));
        }
        client
    }
}

struct Open {
    new: bool,
    size: (u16, u16),
    run: Option<String>,
    prefix: String,
    answer: bool,
    view: bool,
    start: bool,
}

impl Default for Open {
    fn default() -> Open {
        Open {
            new: false,
            size: (COLS, ROWS),
            run: None,
            prefix: String::new(),
            answer: true,
            view: true,
            start: true,
        }
    }
}

#[derive(Default)]
struct Gate {
    stalled: Mutex<bool>,
    moved: Condvar,
}

impl Gate {
    fn pass(&self) {
        let mut stalled = self.stalled.lock().unwrap();
        while *stalled {
            stalled = self.moved.wait(stalled).unwrap();
        }
    }

    fn set(&self, stalled: bool) {
        *self.stalled.lock().unwrap() = stalled;
        self.moved.notify_all();
    }
}

struct Release<'a>(&'a Client);

impl Drop for Release<'_> {
    fn drop(&mut self) {
        self.0.stall(false);
    }
}

#[derive(Default)]
struct State {
    early: Vec<u8>,
    opened: Option<Opened>,
    noise: usize,
    decoder: Decoder,
    hello: Option<Hello>,
    replaying: bool,
    replays: u32,
    replayed: u32,
    size: (u16, u16),
    data: Vec<u8>,
    exit: Option<i32>,
    status: Option<u32>,
    closed: bool,
    broken: bool,
}

impl State {
    fn counts(&self) -> String {
        format!(
            "opened {:?}, {} bytes of DATA, {} replays ({} done), exit {:?}, status {:?}, closed {}, broken {}",
            self.opened,
            self.data.len(),
            self.replays,
            self.replayed,
            self.exit,
            self.status,
            self.closed,
            self.broken
        )
    }
}

fn resize(terminal: &Terminal, (cols, rows): (u16, u16)) {
    let size = terminal.size();
    if (size.cols, size.rows) != (cols, rows) {
        terminal.resize(TermSize { cols, rows, ..size });
    }
}

fn deliver(state: &mut State, terminal: &Terminal, outbound: &OutboundRx, answer: bool, view: bool, out: &UnboundedSender<Option<Vec<u8>>>) {
    loop {
        let (kind, payload) = match state.decoder.frame() {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(_) => {
                state.broken = true;
                break;
            }
        };
        match kind {
            wire::HELLO => state.hello = Hello::parse(&payload),
            wire::REPLAY => {
                state.replaying = true;
                state.replays += 1;
                if view {
                    if let Some(size) = wire::sized(&payload) {
                        resize(terminal, size);
                    }
                    terminal.reset_parser();
                    terminal.feed(&[b"\x1bc", payload.get(4..).unwrap_or_default()].concat());
                }
            }
            wire::RESIZE if state.replaying && view => {
                if let Some(size) = wire::sized(&payload) {
                    resize(terminal, size);
                }
            }
            wire::DATA => {
                state.data.extend_from_slice(&payload);
                if view {
                    terminal.feed(&payload);
                }
            }
            wire::REPLAYED => {
                state.replaying = false;
                state.replayed += 1;
                if view {
                    resize(terminal, state.size);
                }
            }
            wire::EXIT => state.exit = wire::exit(&payload),
            _ => {}
        }
        loop {
            match outbound.try_recv() {
                TryRecv::Msg(Outbound::Bytes(reply) | Outbound::Text(reply)) => {
                    if answer && !state.replaying {
                        let mut frame = Vec::new();
                        wire::encode(wire::INPUT, &reply, &mut frame);
                        let _ = out.send(Some(frame));
                    }
                }
                TryRecv::Msg(Outbound::Resize(_)) => {}
                _ => break,
            }
        }
    }
}

struct Client {
    channel: Arc<SessionChannel>,
    terminal: Arc<Terminal>,
    state: Arc<Mutex<State>>,
    gate: Arc<Gate>,
    out: UnboundedSender<Option<Vec<u8>>>,
}

impl Client {
    fn send(&self, kind: u8, payload: &[u8]) {
        let mut frame = Vec::new();
        wire::encode(kind, payload, &mut frame);
        let _ = self.out.send(Some(frame));
    }

    fn input(&self, bytes: &[u8]) {
        for chunk in bytes.chunks(wire::LIMIT) {
            self.send(wire::INPUT, chunk);
        }
    }

    fn line(&self, text: &str) {
        self.input(format!("{text}\r").as_bytes());
    }

    fn size(&self, cols: u16, rows: u16) {
        {
            let mut state = self.state.lock().unwrap();
            state.size = (cols, rows);
            if state.replayed > 0 && !state.replaying {
                resize(&self.terminal, (cols, rows));
            }
        }
        self.send(wire::SIZE, &wire::size(cols, rows));
    }

    fn end(&self) {
        self.send(wire::END, &[]);
    }

    fn shut(&self) {
        let _ = self.out.send(None);
    }

    fn stall(&self, stalled: bool) {
        self.gate.set(stalled);
    }

    fn with<T>(&self, read: impl FnOnce(&State) -> T) -> T {
        read(&self.state.lock().unwrap())
    }

    async fn wait(&self, what: &str, mut done: impl FnMut(&State) -> bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            {
                let state = self.state.lock().unwrap();
                if done(&state) {
                    return;
                }
                assert!(Instant::now() < deadline, "{what} not reached: {}", state.counts());
            }
            sleep(Duration::from_millis(10)).await;
        }
    }

    async fn ready(&self) -> Opened {
        self.wait("the end of the first replay", |state| state.replayed > 0).await;
        self.with(|state| state.opened.unwrap())
    }

    async fn until(&self, marker: &str) {
        let mut from = 0;
        self.wait(&format!("output {marker}"), |state| {
            let found = find(&state.data[from..], marker.as_bytes()).is_some();
            from = state.data.len().saturating_sub(marker.len());
            found
        })
        .await;
    }

    async fn echo(&self) {
        let tag = tag();
        self.line(&format!("echo {tag}-$((6*7))"));
        self.until(&format!("{tag}-42")).await;
    }

    async fn echo_to(&self, other: &Client) {
        let tag = tag();
        self.line(&format!("echo {tag}-$((6*7))"));
        self.until(&format!("{tag}-42")).await;
        other.until(&format!("{tag}-42")).await;
    }

    async fn exited(&self) -> i32 {
        self.wait("EXIT", |state| state.exit.is_some()).await;
        self.with(|state| state.exit.unwrap())
    }

    async fn closed(&self) {
        self.wait("the channel's close", |state| state.closed).await;
    }

    async fn close(&self) {
        self.channel.close().await;
        self.closed().await;
    }

    fn data(&self) -> Vec<u8> {
        self.with(|state| state.data.clone())
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.data()).into_owned()
    }
}

struct Diff {
    cells: usize,
    rows: usize,
    lines: (usize, usize),
    cursor: bool,
    mode: bool,
}

impl Diff {
    fn same(&self) -> bool {
        self.cells == 0 && self.lines.0 == self.lines.1 && self.cursor && self.mode
    }

    fn rank(&self) -> (usize, usize, bool, bool) {
        (self.cells, self.lines.0.abs_diff(self.lines.1), !self.mode, !self.cursor)
    }
}

impl fmt::Display for Diff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} cells differ in {} rows, lines {}/{}, cursor {}, modes {}",
            self.cells,
            self.rows,
            self.lines.0,
            self.lines.1,
            if self.cursor { "same" } else { "different" },
            if self.mode { "same" } else { "different" }
        )
    }
}

fn diff(got: &Grid, reference: &Grid) -> Diff {
    let common = got.lines.len().min(reference.lines.len());
    let per_line: Vec<usize> = got.lines[got.lines.len() - common..]
        .iter()
        .zip(&reference.lines[reference.lines.len() - common..])
        .map(|(a, b)| a.iter().zip(b).filter(|(x, y)| x != y).count() + a.len().abs_diff(b.len()))
        .collect();
    Diff {
        cells: per_line.iter().sum(),
        rows: per_line.iter().filter(|&&cells| cells > 0).count(),
        lines: (got.lines.len(), reference.lines.len()),
        cursor: got.cursor == reference.cursor,
        mode: got.mode == reference.mode,
    }
}

async fn best(got: &Client, reference: &Client, window: Duration) -> (Diff, u32) {
    let deadline = Instant::now() + window;
    let (mut best, mut tries): (Option<Diff>, u32) = (None, 0);
    loop {
        let now = diff(&grid(&got.terminal), &grid(&reference.terminal));
        tries += 1;
        let same = now.same();
        if best.as_ref().is_none_or(|best| now.rank() < best.rank()) {
            best = Some(now);
        }
        if same || Instant::now() >= deadline {
            return (best.unwrap(), tries);
        }
        sleep(Duration::from_millis(200)).await;
    }
}

async fn matches(got: &Client, reference: &Client, what: &str) {
    let (diff, tries) = best(got, reference, SETTLE).await;
    assert!(diff.same(), "{what}: {diff} (best of {tries} comparisons)");
}

fn generated(size: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(size + 256);
    let mut i = 0u64;
    while out.len() < size {
        out.extend_from_slice(
            format!(
                "\x1b[3{}m{i:08}\x1b[0m \x1b[1;4;38;5;{}m界面 wide\x1b[22;24m\x1b[5D\x1b[48;2;{};40;90mtail\x1b[49m\x1b[K\x1b]0;title {i}\x07 \x1b[7mrev\x1b[27m\n",
                i % 8,
                i % 256,
                i % 200
            )
            .as_bytes(),
        );
        i += 1;
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_reattaches_after_idle_periods() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let name = fresh();
    let first = env.attach(&name, true).await;
    assert_eq!(first.ready().await, Opened::New);
    first.echo().await;
    sleep(Duration::from_secs(15)).await;
    first.echo().await;
    first.close().await;
    sleep(Duration::from_secs(15)).await;
    let again = env.attach(&name, false).await;
    assert_eq!(again.ready().await, Opened::Old);
    again.echo().await;
    env.ended(&name).await;
    assert_eq!(again.exited().await, 129);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_a_shell_that_exits_at_once_or_cannot_be_executed() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let cases = [
        ("", Some("exit 4"), 4),
        ("", Some("rokan-e2e-no-such-command"), 127),
        ("SHELL=/nonexistent/rokan-e2e-shell ", None, 127),
    ];
    for (prefix, run, code) in cases {
        let name = fresh();
        let open = Open {
            new: true,
            run: run.map(str::to_owned),
            prefix: prefix.to_owned(),
            ..Open::default()
        };
        let client = env.open(&name, open).await;
        assert_eq!(client.exited().await, code, "{prefix}{run:?}");
        client.closed().await;
        assert_eq!(client.with(|state| state.opened), Some(Opened::New));
        env.gone("the holder did not leave", |env| env.holder(&name).is_none()).await;
        assert!(!env.exists(&env.socket(&name)));
        assert!(env.list().await.iter().all(|listed| listed.name != name));
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_has_job_control_and_window_changes() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let name = fresh();
    let client = env.attach(&name, true).await;
    client.ready().await;
    client.line("stty size");
    client.until("24 80\r\n").await;
    client.size(100, 30);
    client.line("stty size");
    client.until("30 100\r\n").await;

    client.line("sleep 303");
    sleep(Duration::from_millis(500)).await;
    client.input(b"\x1a");
    client.until("Stopped").await;
    assert!(!client.text().contains("no job control"));
    client.line("kill -9 %1");
    client.echo().await;

    client.line(r#"sh -c 'trap "echo winch-\$((6*7))" WINCH; while :; do sleep 0.2; done'"#);
    sleep(Duration::from_secs(1)).await;
    client.size(100, 30);
    client.until("winch-42").await;
    client.input(b"\x03");
    client.echo().await;
    env.ended(&name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_shell_inherits_only_its_terminal_and_default_signals() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let name = fresh();
    let run = format!("exec /bin/sh -c 'echo fds-start; ls -1 /proc/$$/fd; echo fds-end; {MASKS}'");
    let open = Open {
        new: true,
        run: Some(run),
        ..Open::default()
    };
    let client = env.open(&name, open).await;
    assert_eq!(client.exited().await, 0);
    let text = client.text();
    let start = text.find("fds-start\r\n").expect("no descriptor list") + "fds-start\r\n".len();
    let end = text[start..].find("fds-end").expect("no end of the descriptor list") + start;
    let fds: Vec<&str> = text[start..end].split("\r\n").filter(|line| !line.is_empty()).collect();
    assert_eq!(fds, ["0", "1", "2"], "descriptors of the shell");
    let signals: Vec<&str> = text[end..]
        .split("\r\n")
        .filter(|line| line.starts_with("Sig") || line.starts_with("Umask"))
        .collect();
    let plain = env.exec(&format!("exec /bin/sh -c '{MASKS}'")).await.text();
    let plain: Vec<&str> = plain.lines().filter(|line| line.starts_with("Sig") || line.starts_with("Umask")).collect();
    assert_eq!(signals, plain, "the shell's umask, blocked and ignored signals against a plain exec's");
    assert_eq!(signals[..2], ["Umask: 0022", "SigBlk:\t0000000000000000"]);

    let name = fresh();
    let client = env.attach(&name, true).await;
    client.ready().await;
    let holder = env.holder(&name).unwrap();
    let streams = env.docker("sess", &format!("for f in 0 1 2; do readlink /proc/{holder}/fd/$f; done"), b"");
    assert_eq!(streams.lines().collect::<Vec<_>>(), ["/dev/null"; 3]);
    env.ended(&name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_a_shell_that_exits_leaves_its_background_jobs() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let name = fresh();
    let client = env.attach(&name, true).await;
    client.ready().await;
    client.line("nohup sleep 302 >/dev/null 2>&1 &");
    client.echo().await;
    let sleeper = env
        .procs()
        .into_iter()
        .find(|process| process.cmd == "sleep 302")
        .expect("no background job")
        .pid;
    client.line("exit");
    assert_eq!(client.exited().await, 0);
    client.closed().await;
    env.gone("the holder did not leave", |env| env.holder(&name).is_none()).await;
    assert!(env.alive(sleeper));
    env.root(&format!("kill {sleeper}"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_survives_a_killed_attach_and_a_lost_transport() {
    let _turn = TURN.lock().await;
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let relay = Relay::start(e2e.port).await;
    let port = relay.port();
    let relayed = env_via("sess", e2e, port);
    assert_eq!(relayed.end(None).await.status, Some(0));
    let name = fresh();
    let first = relayed.attach(&name, true).await;
    assert_eq!(first.ready().await, Opened::New);
    let shell = relayed.shell(&name).await;

    let attaches = |env: &Env| -> Vec<u32> {
        env.procs()
            .into_iter()
            .filter(|process| process.cmd.contains("/rokan-agent session attach ") && process.cmd.contains(&name))
            .map(|process| process.pid)
            .collect()
    };
    let killed = attaches(&relayed);
    assert_eq!(killed.len(), 1);
    relayed.root(&format!("kill -9 {}", killed[0]));
    first.closed().await;
    let second = relayed.attach(&name, false).await;
    assert_eq!(second.ready().await, Opened::Old);
    second.echo().await;
    assert_eq!(relayed.shell(&name).await, shell);

    relay.cut();
    second.closed().await;
    relayed.gone("an attach outlived its connection", |env| attaches(env).is_empty()).await;
    relay.restore();
    let direct = env("sess");
    let third = direct.attach(&name, false).await;
    assert_eq!(third.ready().await, Opened::Old);
    third.echo().await;
    assert_eq!(direct.shell(&name).await, shell);
    direct.ended(&name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_survives_replacing_the_program() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let name = fresh();
    let client = env.attach(&name, true).await;
    assert_eq!(client.ready().await, Opened::New);
    client.echo().await;
    let shell = env.shell(&name).await;
    let holder = env.holder(&name).unwrap();

    env.root("cd /opt/rokan-agent/bin && cp rokan-agent new && mv new rokan-agent");
    assert_eq!(env.shell(&name).await, shell);
    assert_eq!(env.holder(&name), Some(holder));
    env.docker("sess", &format!("test ! /proc/{holder}/exe -ef /opt/rokan-agent/bin/rokan-agent"), b"");
    client.echo().await;
    let again = env.attach(&name, false).await;
    assert_eq!(again.ready().await, Opened::Old);
    again.echo().await;
    env.ended(&name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_lists_and_ends() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let begun: u64 = env.root("date +%s").trim().parse().unwrap();
    let (attached, detached) = (fresh(), fresh());
    let client = env.attach(&attached, true).await;
    client.ready().await;
    let leaving = env.attach(&detached, true).await;
    leaving.ready().await;
    leaving.close().await;
    sleep(Duration::from_millis(500)).await;
    let now: u64 = env.root("date +%s").trim().parse().unwrap();
    let mut listed = env.list().await;
    listed.sort_by_key(|listed| listed.name != attached);
    assert_eq!(listed.len(), 2);
    assert_eq!((listed[0].name.as_str(), listed[0].attached), (attached.as_str(), 1));
    assert_eq!((listed[1].name.as_str(), listed[1].attached), (detached.as_str(), 0));
    for listed in &listed {
        assert!((begun..=now).contains(&listed.created), "created {} outside {begun}..={now}", listed.created);
    }

    env.ended(&detached).await;
    assert_eq!(
        env.list().await.iter().map(|listed| listed.name.as_str()).collect::<Vec<_>>(),
        [attached.as_str()]
    );
    assert_eq!(env.end(None).await.status, Some(0));
    assert_eq!(client.exited().await, 129);
    assert!(!env.exists(&format!("{}/sessions", env.dir())));
    assert!(env.list().await.is_empty());

    let name = fresh();
    let again = env.attach(&name, true).await;
    assert_eq!(again.ready().await, Opened::New);
    again.echo().await;
    assert!(env.exists(&env.socket(&name)));
    env.ended(&name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_end_kills_what_ignores_hangup() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let name = fresh();
    let client = env.attach(&name, true).await;
    client.ready().await;
    client.line("(trap '' HUP; exec sleep 301) &");
    client.echo().await;
    let stubborn = env
        .procs()
        .into_iter()
        .find(|process| process.cmd == "sleep 301")
        .expect("no background job")
        .pid;
    let shell = env.shell(&name).await;
    let lister = self::env("sess");
    let begun = Instant::now();
    let ((), (shell_alive, job_alive, listed)) = tokio::join!(env.ended(&name), async {
        sleep(Duration::from_secs(2)).await;
        let listed = lister.list().await.iter().any(|listed| listed.name == name);
        (env.alive(shell), env.alive(stubborn), listed)
    });
    let took = begun.elapsed();
    assert!(took >= Duration::from_secs(4) && took < Duration::from_secs(10), "session end took {took:?}");
    assert!(!shell_alive && job_alive, "the shell or the job was not where the test expects it after 2 s");
    assert!(listed, "a session whose job outlived its shell was not listed during its ending");
    assert!(!env.alive(stubborn));
    client.exited().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_ends_where_proc_hides_the_processes_of_others() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let hide = |level: u8| {
        let script = r#"docker run --rm --privileged --pid="container:$0" --entrypoint nsenter "$(docker inspect -f '{{.Image}}' "$0")" -t 1 -m mount -o "remount,hidepid=$1" /proc"#;
        let status = Command::new("sh").args(["-c", script, &env.e2e.container, &level.to_string()]).status();
        assert!(status.unwrap().success());
    };
    let name = fresh();
    let client = env.attach(&name, true).await;
    client.ready().await;
    hide(1);
    let refused = env.docker("sess", "cat /proc/1/stat 2>&1 || :", b"");
    let ended = env.end(Some(&name)).await;
    hide(0);
    assert!(refused.contains("Operation not permitted"), "{refused}");
    assert_eq!(ended.status, Some(0));
    client.exited().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_end_passes_over_the_processes_of_another_user() {
    const SUDOERS: &str = "/etc/sudoers.d/rokan-sess";
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    env.root(&format!(
        "printf '%s\\n' 'Defaults:sess !use_pty' 'sess ALL=(root) NOPASSWD: /usr/bin/nohup /usr/bin/sleep 303' > {SUDOERS}; chmod 440 {SUDOERS}"
    ));
    let name = fresh();
    let client = env.attach(&name, true).await;
    client.ready().await;
    client.line("/usr/bin/sudo -n /usr/bin/nohup /usr/bin/sleep 303 >/dev/null 2>&1 &");
    client.line("(trap '' HUP; exec sleep 304) &");
    let jobs = |env: &Env| {
        let all = procs(&env.root(PROCS));
        ["/usr/bin/sleep 303", "sleep 304"].map(|cmd| all.iter().find(|process| process.cmd == cmd).map(|process| process.uid))
    };
    env.gone("the jobs did not start", |env| jobs(env) == [Some(0), Some(env.uid)]).await;
    env.ended(&name).await;
    let left = jobs(&env);
    env.root(&format!("rm {SUDOERS}; pkill -u root -x sleep"));
    assert_eq!(left, [Some(0), None], "the job of root stays, the user's own does not");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_attach_without_new_is_gone() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let name = fresh();
    let client = env.attach(&name, false).await;
    client.closed().await;
    assert_eq!(client.with(|state| (state.opened, state.status)), (Some(Opened::Gone), Some(0)));
    assert!(env.holder(&name).is_none());
    assert!(!env.exists(&env.socket(&name)));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_two_starters_make_one_holder() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    for round in 0..20 {
        let name = fresh();
        let (a, b) = tokio::join!(env.attach(&name, true), env.attach(&name, true));
        let mut opened = [a.ready().await, b.ready().await];
        opened.sort_by_key(|opened| *opened != Opened::New);
        assert_eq!(opened, [Opened::New, Opened::Old], "round {round}");
        assert_eq!(env.holders().iter().filter(|(_, held)| *held == name).count(), 1, "round {round}");
        let shell = env.shell(&name).await;
        a.echo().await;
        b.echo().await;
        assert_eq!(env.shell(&name).await, shell);
        env.ended(&name).await;
        a.closed().await;
        b.closed().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_a_killed_holder_leaves_nothing_in_the_way() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let name = fresh();
    let client = env.attach(&name, true).await;
    client.ready().await;
    let shell = env.shell(&name).await;
    let holder = env.holder(&name).unwrap();
    env.root(&format!("kill -9 {holder}"));
    client.closed().await;
    env.gone("the shell outlived its holder", |env| !env.alive(shell)).await;
    assert!(env.exists(&env.socket(&name)));
    assert!(env.list().await.iter().all(|listed| listed.name != name));
    assert!(!env.exists(&env.socket(&name)));
    let again = env.attach(&name, true).await;
    assert_eq!(again.ready().await, Opened::New);
    again.echo().await;
    assert_ne!(env.shell(&name).await, shell);
    env.ended(&name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_starting_while_others_exit_and_list() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let lister = self::env("sess");
    let looped = sh(
        r#"d="$HOME/.local/share/rokan-agent"; n=0; f=0; end=$(($(date +%s) + 30)); while [ "$(date +%s)" -lt "$end" ]; do /opt/rokan-agent/bin/rokan-agent session list "$d" >/dev/null 2>&1 || f=$((f + 1)); n=$((n + 1)); done; echo "lists $n $f""#,
    );
    let listing = lister.exec(&looped);
    let starting = async {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut started = 0;
        while Instant::now() < deadline {
            let name = fresh();
            let open = Open {
                new: true,
                run: Some("exit 0".to_owned()),
                view: false,
                ..Open::default()
            };
            let client = env.open(&name, open).await;
            assert_eq!(client.exited().await, 0, "start {started}");
            client.closed().await;
            assert_eq!(client.with(|state| state.opened), Some(Opened::New), "start {started}");
            started += 1;
        }
        started
    };
    let (listed, started) = tokio::join!(listing, starting);
    let summary = listed.text();
    let counts: Vec<u64> = summary
        .lines()
        .find_map(|line| line.strip_prefix("lists "))
        .expect("the list loop did not finish")
        .split(' ')
        .map(|count| count.parse().unwrap())
        .collect();
    assert_eq!(counts[1], 0);
    assert!(counts[0] > 0 && started > 0);
    env.gone("holders were left", |env| env.holders().is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_end_all_while_sessions_start() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let ender = self::env("sess");
    let looped = sh(
        r#"d="$HOME/.local/share/rokan-agent"; n=0; f=0; why=; end=$(($(date +%s) + 20)); while [ "$(date +%s)" -lt "$end" ]; do out=$(/opt/rokan-agent/bin/rokan-agent session end "$d" 2>&1) || { f=$((f + 1)); [ -n "$why" ] || why="$n: $out"; }; n=$((n + 1)); sleep 0.0$((n % 10)); done; echo "ends $n $f"; echo "first failure: $why""#,
    );
    let ending = ender.exec(&looped);
    let starting = async {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut worked = Vec::new();
        while Instant::now() < deadline {
            let name = fresh();
            let client = env
                .open(
                    &name,
                    Open {
                        new: true,
                        view: false,
                        start: false,
                        ..Open::default()
                    },
                )
                .await;
            client
                .wait("a header or the channel's close", |state| state.opened.is_some() || state.closed)
                .await;
            let sized = {
                let state = client.state.lock().unwrap();
                let sized = state.opened.is_some() && !state.closed;
                if sized {
                    client.send(wire::SIZE, &wire::size(COLS, ROWS));
                }
                sized
            };
            if sized {
                client.wait("a replay after SIZE", |state| state.replays > 0 || state.closed).await;
                let (replays, broken) = client.with(|state| (state.replays, state.broken));
                assert!(!broken);
                if replays > 0 {
                    worked.push(client);
                } else {
                    assert_eq!(
                        env.opened_later(&name).await,
                        Opened::Gone,
                        "an attach cut after SIZE left its session: {}",
                        client.with(State::counts)
                    );
                }
                continue;
            }
            client.closed().await;
            let (opened, status, broken) = client.with(|state| (state.opened, state.status, state.broken));
            assert!(!broken);
            if opened.is_none() {
                assert!(status.is_some_and(|status| status != 0), "an attach without a header exited {status:?}");
            }
        }
        worked
    };
    let (ended, worked) = tokio::join!(ending, starting);
    let summary = ended.text();
    let counts: Vec<u64> = summary
        .lines()
        .find_map(|line| line.strip_prefix("ends "))
        .expect("the end loop did not finish")
        .split(' ')
        .map(|count| count.parse().unwrap())
        .collect();
    assert!(!worked.is_empty() && counts[0] > 0);
    assert_eq!(counts[1], 0, "an end of all failed: {summary}");
    env.gone("a holder has no socket", |env| {
        env.holders().iter().all(|(_, name)| env.exists(&env.socket(name)))
    })
    .await;
    assert_eq!(env.end(None).await.status, Some(0));
    env.gone("holders were left", |env| env.holders().is_empty()).await;
    for client in &worked {
        client.exited().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_two_clients_see_and_type() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let name = fresh();
    let a = env.attach(&name, true).await;
    a.ready().await;
    let b = env
        .open(
            &name,
            Open {
                size: (100, 30),
                ..Open::default()
            },
        )
        .await;
    assert_eq!(b.ready().await, Opened::Old);
    let tag = tag();
    a.line(&format!("echo {tag}-$((6*7))"));
    b.until(&format!("{tag}-42")).await;
    let tag = self::tag();
    b.line(&format!("echo {tag}-$((6*7))"));
    a.until(&format!("{tag}-42")).await;
    a.line("stty size");
    b.until("30 100\r\n").await;
    a.size(90, 20);
    b.line("stty size");
    a.until("20 90\r\n").await;
    assert_eq!(
        env.list().await.iter().find(|listed| listed.name == name).map(|listed| listed.attached),
        Some(2)
    );
    b.end();
    b.shut();
    assert_eq!(a.exited().await, 129);
    assert_eq!(b.exited().await, 129);
    env.gone("the holder did not leave", |env| env.holder(&name).is_none()).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_list_and_end_work_beside_eight_clients() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let other = self::env("sess");
    let name = fresh();
    let mut clients = vec![env.attach(&name, true).await];
    clients[0].ready().await;
    clients[0].line("sleep 600");
    for at in 1..8 {
        let on = if at < 4 { &env } else { &other };
        let client = on.attach(&name, false).await;
        assert_eq!(client.ready().await, Opened::Old);
        clients.push(client);
    }
    clients[1].input(&vec![b'x'; 4 << 20]);
    sleep(Duration::from_secs(3)).await;
    let listed = env.list().await;
    assert_eq!(listed.iter().find(|listed| listed.name == name).map(|listed| listed.attached), Some(8));

    let ninth = other.attach(&name, false).await;
    ninth.closed().await;
    assert_eq!(ninth.with(|state| state.replays), 0);
    let begun = Instant::now();
    env.ended(&name).await;
    println!("session end beside eight clients took {:?}", begun.elapsed());
    for client in &clients {
        client.exited().await;
    }
}

fn held(samples: &[(Instant, u64)]) -> Option<Duration> {
    let start = samples.iter().position(|&(_, count)| count > 0)?;
    let samples = &samples[start..];
    let mut first = 0;
    while first < samples.len() {
        let mut last = first;
        while samples.get(last + 1).is_some_and(|&(_, count)| count == samples[first].1) {
            last += 1;
        }
        let after = samples.get(last + 1..)?;
        if samples[last].0 - samples[first].0 >= Duration::from_secs(1) {
            let grew = after.len() >= 5 && after[after.len() - 1].1 > after[0].1;
            return grew.then(|| after[0].0 - samples[first].0);
        }
        first = last + 1;
    }
    None
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_a_stopped_reader_holds_the_program_for_the_stall_only() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let reading = self::env("sess");
    let counting = self::env("sess");
    env.docker(
        "sess",
        &format!(
            r#"rm -f {WORK}/stop {WORK}/count; cat > {WORK}/flood.sh <<'EOF'
i=0; printf 'flood-%s\n' start
while [ ! -e {WORK}/stop ]; do i=$((i+1)); printf 'line %08d\n' $i; [ $((i % 200)) -ne 0 ] || echo $i > {WORK}/count; done
echo $i > {WORK}/count; printf 'flood-%s\n' end
EOF"#
        ),
        b"",
    );
    let name = fresh();
    let stalled = env.attach(&name, true).await;
    stalled.ready().await;
    let reader = reading
        .open(
            &name,
            Open {
                answer: false,
                ..Open::default()
            },
        )
        .await;
    reader.ready().await;

    let samples: Arc<Mutex<Vec<(Instant, u64)>>> = Arc::default();
    let (events_tx, mut events) = unbounded_channel();
    let sink = Box::new(move |event| {
        let _ = events_tx.send(event);
    });
    let command = format!("while :; do cat {WORK}/count 2>/dev/null || echo 0; sleep 0.2; done");
    let counter = timeout(
        WAIT,
        counting
            .manager
            .open_channel(counting.id, Mode::Interactive, ChannelOwner::Command(uuid()), None, Some(command), sink),
    )
    .await
    .unwrap()
    .unwrap();
    let collecting = {
        let samples = samples.clone();
        tokio::spawn(async move {
            let mut pending = Vec::new();
            while let Some(event) = events.recv().await {
                if let ChannelEvent::Data(bytes) = event {
                    pending.extend_from_slice(&bytes);
                    while let Some(at) = pending.iter().position(|&byte| byte == b'\n') {
                        let line: Vec<u8> = pending.drain(..=at).collect();
                        if let Ok(count) = String::from_utf8_lossy(&line).trim().parse() {
                            samples.lock().unwrap().push((Instant::now(), count));
                        }
                    }
                }
            }
        })
    };

    stalled.stall(true);
    let release = Release(&stalled);
    stalled.line(&format!("sh {WORK}/flood.sh"));
    let deadline = Instant::now() + WAIT;
    let held = loop {
        sleep(Duration::from_millis(200)).await;
        assert!(Instant::now() < deadline, "the program was not held and let go");
        if let Some(held) = held(&samples.lock().unwrap()) {
            break held;
        }
    };
    println!("the program was held for {held:?}");
    assert!(held >= Duration::from_millis(3500) && held <= Duration::from_secs(8), "held for {held:?}");

    let passed = (QUEUE + WINDOW as usize + (2 << 20)) / LINE;
    let deadline = Instant::now() + WAIT;
    while samples.lock().unwrap().last().is_none_or(|&(_, count)| (count as usize) < passed) {
        assert!(Instant::now() < deadline, "the program did not write {passed} lines");
        sleep(Duration::from_millis(200)).await;
    }
    env.docker("sess", &format!("touch {WORK}/stop"), b"");
    reader.until("flood-end").await;
    let count: usize = env.docker("sess", &format!("cat {WORK}/count"), b"").trim().parse().unwrap();
    let data = reader.data();
    let start = find(&data, b"flood-start\r\n").expect("no start") + b"flood-start\r\n".len();
    let end = start + find(&data[start..], b"flood-end").expect("no end");
    let mut expected = Vec::with_capacity(count * LINE);
    for i in 1..=count {
        expected.extend_from_slice(format!("line {i:08}\r\n").as_bytes());
    }
    assert_eq!(end - start, expected.len(), "bytes the reading client got against what the program wrote");
    assert!(sum(&data[start..end]) == sum(&expected), "the reading client's bytes differ from the program's");

    assert!(
        count * LINE > QUEUE + WINDOW as usize,
        "{count} lines cannot have passed the stalled client in the queue"
    );
    drop(release);
    stalled.wait("a new replay", |state| state.replayed >= 2).await;
    reader.echo_to(&stalled).await;
    matches(&stalled, &reader, "the stalled client against the reading one").await;
    counter.close().await;
    collecting.abort();
    env.ended(&name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_login_shells() {
    let _turn = TURN.lock().await;
    let users: [(&'static str, &str); 5] = [
        ("sess", "case $0 in -*) echo login-$((6*7));; esac"),
        ("szsh", "case $0 in -*) echo login-$((6*7));; esac"),
        ("sash", "case $0 in -*) echo login-$((6*7));; esac"),
        ("sfish", r#"status is-login; and echo login-(math "6*7")"#),
        ("stcsh", "@ n = 6 * 7; if ($?loginsh) echo login-$n"),
    ];
    for (user, check) in users {
        let env = setup(user).await;
        let name = fresh();
        let client = env.attach(&name, true).await;
        assert_eq!(client.ready().await, Opened::New, "{user}");
        client.line(check);
        client.until("login-42").await;
        if user == "sess" {
            assert!(client.with(|state| state.noise) > 0, "no start-up output came before the header");
        }
        env.ended(&name).await;

        let name = fresh();
        let open = Open {
            new: true,
            run: Some("echo run-marker; exit 3".to_owned()),
            ..Open::default()
        };
        let client = env.open(&name, open).await;
        assert_eq!(client.exited().await, 3, "{user}");
        assert!(client.text().contains("run-marker"), "{user}");
    }

    let env = setup("sash").await;
    env.root("chmod 700 /opt/rokan-agent/bin/rokan-agent");
    let client = env.attach(&fresh(), true).await;
    client.closed().await;
    env.root("chmod 755 /opt/rokan-agent/bin/rokan-agent");
    let (opened, status) = client.with(|state| (state.opened, state.status));
    assert_eq!(opened, None);
    assert!(status.is_some_and(|status| status != 0), "exit status {status:?} without the agent");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_an_idle_bridge_does_not_stall_the_connection() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let name = fresh();
    let client = env.attach(&name, true).await;
    client.ready().await;
    client.echo().await;
    sleep(Duration::from_secs(1)).await;
    for round in 0..5 {
        let begun = Instant::now();
        let echoed = env.exec("echo beside-$((6*7))").await;
        let took = begun.elapsed();
        assert!(echoed.text().contains("beside-42"), "round {round}");
        assert!(took < Duration::from_secs(2), "an exec beside an idle session took {took:?}");
        sleep(Duration::from_millis(500)).await;
    }
    env.ended(&name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_holder_stays_under_its_memory_target() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let name = fresh();
    let run = format!(
        r#"rm -f {WORK}/main.done {WORK}/osc.done; awk 'BEGIN {{ for (i = 0; i < 170000; i++) printf "\033[3%dm%07d main-screen line with some text in it\033[0m\n", i % 8, i }}'; touch {WORK}/main.done; printf '\033]0;'; head -c 8388608 /dev/zero | tr '\0' x; touch {WORK}/osc.done; exec sleep 600"#
    );
    let starter = env
        .open(
            &name,
            Open {
                new: true,
                run: Some(run),
                view: false,
                ..Open::default()
            },
        )
        .await;
    starter.ready().await;
    starter.close().await;
    let holder = env.holder(&name).unwrap();
    env.gone("the main-screen output did not end", |env| env.exists(&format!("{WORK}/main.done")))
        .await;
    sleep(Duration::from_secs(1)).await;
    let after_main = env.rss(holder);
    env.gone("the OSC did not end", |env| env.exists(&format!("{WORK}/osc.done"))).await;
    sleep(Duration::from_secs(1)).await;
    let after_osc = env.rss(holder);

    let client = env.attach(&name, false).await;
    client.ready().await;
    sleep(Duration::from_secs(2)).await;
    let before = env.ticks(holder);
    sleep(Duration::from_secs(30)).await;
    let idle = env.ticks(holder) - before;
    let attached = env.rss(holder);
    println!(
        "holder VmRSS: {after_main} KiB after 12 MiB of main-screen output, {after_osc} KiB after 8 MiB of unterminated OSC, {attached} KiB with a client attached; {idle} ticks in 30 idle seconds"
    );
    assert!(after_main <= RSS_LIMIT_KB && after_osc <= RSS_LIMIT_KB && attached <= RSS_LIMIT_KB);
    assert_eq!(idle, 0);
    env.ended(&name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_refuses_an_unsafe_directory() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let sessions = format!("{}/sessions", env.dir());
    let elsewhere = format!("{WORK}/elsewhere");
    let cases = [
        format!("rm -rf '{sessions}' '{elsewhere}'; mkdir -m 700 '{elsewhere}'; ln -s '{elsewhere}' '{sessions}'"),
        format!("rm -rf '{sessions}' '{elsewhere}'; mkdir -m 700 '{elsewhere}'; mkdir '{sessions}'; chmod 770 '{sessions}'"),
    ];
    for prepared in cases {
        env.docker("sess", &prepared, b"");
        let name = fresh();
        let client = env.attach(&name, true).await;
        client.closed().await;
        assert_eq!(client.with(|state| (state.opened, state.status)), (None, Some(1)));
        assert!(env.holder(&name).is_none());
        let left = env.docker("sess", &format!("ls -A '{elsewhere}' '{sessions}/'"), b"");
        assert!(left.lines().all(|line| line.is_empty() || line.ends_with(':')), "files were made");
    }
    env.docker("sess", &format!("rm -rf '{sessions}' '{elsewhere}'"), b"");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_list_and_end_work_with_a_full_backlog() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let name = fresh();
    let client = env.attach(&name, true).await;
    client.ready().await;
    let holder = env.holder(&name).unwrap();
    env.root(&format!("kill -STOP {holder}"));
    let note = format!("{WORK}/backlog");
    env.docker("sess", &format!("rm -f {note}"), b"");
    env.docker("sess", &format!("cat > {WORK}/backlog.pl"), BACKLOG.as_bytes());
    let mut filler = env.spawn("sess", &format!("exec perl {WORK}/backlog.pl '{}' {note}", env.socket(&name)));
    env.gone("the backlog did not fill", |env| env.exists(&note)).await;
    let held: u64 = env.docker("sess", &format!("cat {note}"), b"").trim().parse().unwrap();
    let listed = env.list().await;
    assert_eq!(
        listed.iter().find(|listed| listed.name == name).map(|listed| (listed.created, listed.attached)),
        Some((0, 0))
    );
    assert!(env.exists(&env.socket(&name)));

    env.root(&format!("kill -CONT {holder}"));
    let listed = env.list().await;
    assert!(listed.iter().any(|listed| listed.name == name));
    let begun = Instant::now();
    env.ended(&name).await;
    let took = begun.elapsed();
    println!("{held} connections filled the backlog; session end took {took:?} after the holder went on");
    assert!(took < Duration::from_secs(15));
    client.exited().await;
    for perl in env.procs().into_iter().filter(|process| process.cmd.starts_with("perl ")) {
        env.root(&format!("kill {}", perl.pid));
    }
    let _ = filler.kill();
    let _ = filler.wait();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_session_throughput_is_close_to_a_plain_channel() {
    let _turn = TURN.lock().await;
    let env = setup("sess").await;
    let output = generated(20 << 20);
    let path = format!("{WORK}/generated");
    env.docker("sess", &format!("cat > {path}"), &output);
    let (plain_sum, session_sum) = (sum(&output), sum(&onlcr(&output)));
    let (mut plain, mut session) = (Vec::new(), Vec::new());
    for round in 0..3 {
        let begun = Instant::now();
        let got = env.exec(&format!("cat {path}")).await;
        plain.push(begun.elapsed());
        assert_eq!(got.status, Some(0));
        let stdout = got.stdout.strip_prefix(NOISE).expect("no start-up noise before the output");
        assert!(sum(stdout) == plain_sum, "round {round}: the plain channel's bytes differ");

        let begun = Instant::now();
        let client = env
            .open(
                &fresh(),
                Open {
                    new: true,
                    run: Some(format!("cat {path}")),
                    view: false,
                    ..Open::default()
                },
            )
            .await;
        assert_eq!(client.exited().await, 0);
        session.push(begun.elapsed());
        let data = client.data();
        let data = data.strip_prefix(onlcr(NOISE).as_slice()).expect("no start-up noise before the output");
        assert!(
            sum(data) == session_sum,
            "round {round}: {} bytes of DATA differ from the program's {}",
            data.len(),
            onlcr(&output).len()
        );
        client.closed().await;
    }
    let (plain, session) = (median(plain), median(session));
    println!("20 MiB: plain exec channel {plain:?}, session {session:?} (medians of three)");
    assert!(session <= 2 * plain, "a session took {session:?} against {plain:?}");
}
