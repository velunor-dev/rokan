//! Kept terminal replay against a continuously attached reference in the jump
//! container. Run only through scripts/e2e.sh. Serialize because setup ends all
//! sessions for the account. Cleanup checks for leaks independently of the client.
//!
//! Start programs with only the reference answering terminal queries. Synchronize
//! on output markers absent from typed input and compare stable regions after repaint.
//! Avoid dependence on checkpoint omissions (keyboard mode stacks, cursor style,
//! custom tabs, REP and saved cursor row). Keep screen contents out of failures.

mod common;

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::task::Poll;
use std::time::Duration;

use common::{Cell, NoPrompts, fast_reconnect, grid, open_for_line, rows};
use rokan_collect::session;
use rokan_core::connections::{AuthRef, ConnectionDraft, ConnectionOptions, SecretChange};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{ConnectionManager, Line, ManagerError, Mode, Open, SessionEvent, Settings, SshTerminal};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh::Endpoint;
use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner};
use rokan_ssh::transport::Disconnect;
use rokan_ssh_testkit::{E2eEnv, Relay};
use rokan_term::frame::ALT_SCREEN;
use rokan_term::palette::Palette;
use rokan_term::session::{TermEvent, TermSize, Terminal, outbound_channel};
use tokio::runtime::Handle;
use tokio::sync::mpsc::unbounded_channel;
use tokio::time::{Instant, sleep, timeout};
use uuid::Uuid;
use zeroize::Zeroizing;

const WAIT: Duration = Duration::from_secs(60);
const SCROLLBACK: usize = 20_000;
const PASSWORD: &str = "rokan-test-pw";
const WORK: &str = "/tmp/rokan-e2e-keep";
const QUEUE: u64 = 1 << 20;
const PROCS: &str = r#"for p in /proc/[0-9]*; do
  read -r s 2>/dev/null < "$p/stat" || continue
  u=; while read -r k v rest; do if [ "$k" = Uid: ]; then u=$v; break; fi; done 2>/dev/null < "$p/status"
  c=$(tr '\0' ' ' 2>/dev/null < "$p/cmdline")
  printf '%s|%s|%s|%s\n' "${p#/proc/}" "$u" "${s##*) }" "$c"
done; true"#;
const SCRIPTS: &[(&str, &str)] = &[
    (
        "lib",
        r#"mark() { printf '%s-%s' "$1" $((6*7)); }
hold() { stty -echo -icanon min 1 time 0; dd bs=1 count=1 >/dev/null 2>&1; stty echo icanon; }"#,
    ),
    ("mark", r#"mark "$1"; hold"#),
    (
        "colors",
        r#"i=0; while [ $i -lt 100 ]; do i=$((i+1)); printf '\033[3%dm%06d \033[1;4m宽字符 wide\033[0m \033[48;5;%dmback\033[49m tail\n' $((i % 8)) $i $((i % 256)); done
mark "$1"; hold"#,
    ),
    (
        "wrap",
        r#"printf '\033[44m'; i=0; while [ $i -lt 40 ]; do i=$((i+1)); printf 'bg%03d ' $i; done; printf '\033[0m\n\033[45m\033[K\033[0m\n'
mark "$1"; hold"#,
    ),
    (
        "charset",
        r#"printf '\033(0lqqqqk\nx    x\nmqqqqj\033(B ascii\n\033)0\016lqk\017 shifted\n'
mark "$1"; hold"#,
    ),
    (
        "region",
        r#"printf '\033[5;12r\033[12;1H'; i=0; while [ $i -lt 30 ]; do i=$((i+1)); printf 'region %02d\n' $i; done
mark "$1"; hold; printf '\033[r\033[24;1H\n'"#,
    ),
    (
        "pending",
        r#"m=$(mark "$1"); pad=$((80 - ${#m})); printf "%s%0${pad}d" "$m" 0; hold
mark "${1}b"; hold"#,
    ),
    (
        "seam",
        r#"mark "$1"
case $2 in
esc) printf '\033[3'; hold; printf '1mred\033[0m ';;
utf8) printf '\347\225'; hold; printf '\214 ';;
osc) printf '\033]0;tit'; hold; printf 'le\007visible ';;
esac
mark "${1}b"; hold"#,
    ),
    (
        "longline",
        r#"awk -v n="$2" 'BEGIN { for (i = 0; i < n; i++) printf "%c", 97 + i % 26 }'
mark "$1"; hold"#,
    ),
    (
        "history",
        r#"awk -v n="$2" 'BEGIN { for (i = 0; i < n; i++) { for (j = 0; j < 40; j++) printf "\033[38;5;%dm%c", (i + j) % 256, 65 + (i + j) % 26; printf "\033[0m %06d\n", i } }'
mark "$1"; hold"#,
    ),
    (
        "heavyline",
        r#"awk -v n="$2" 'BEGIN { for (i = 0; i < n; i++) printf "\033[38;5;%dm%c", i % 256, 97 + i % 26; printf "\033[0m" }'
mark "$1"; hold"#,
    ),
    (
        "alt",
        r#"printf '\033[?1049h\033[H\033[2J\033[3;5H\033[31malt red\033[0m\033[10;20H宽 wide\033[20;1H'
mark "$1"; hold
printf '\033[?1049l'
mark "${1}b"; hold"#,
    ),
    (
        "altmodes",
        r#"printf '\033[?1049h\033[?2004h\033[?1h\033[?1000h\033[?1006h\033[?25l\033=\033[3;10r\033[5;1Hmodes on'
mark "$1"; hold
printf '\033[?1049l'
mark "${1}b"; hold
printf '\033[?2004l\033[?1l\033[?1000l\033[?1006l\033[?25h\033>\033[r\033[24;1H\n'"#,
    ),
    (
        "altflood",
        r#"printf '\033[?1049h\033[H\033[2Jin the alternate screen\n'
awk 'BEGIN { for (i = 0; i < 100000; i++) printf "\033[%d;1Hrow %07d \033[3%dmcolored\033[0m", i % 22 + 1, i, i % 8 }'
mark "$1"; hold
printf '\033[?1049l'
mark "${1}b"; hold"#,
    ),
    (
        "altsize",
        r#"printf '\033[?1049h\033[H\033[2J\033[2;3Hcorner\033[22;70Hfar\033[12;30H宽 wide'
mark "$1"; hold
printf '\033[5;1H'
mark "${1}b"; hold
printf '\033[?1049l'"#,
    ),
    (
        "query",
        r#"printf '\a\033]52;c;cm9rYW4=\a\033]9;rokan\a'
stty raw -echo; printf '\033[c'; mark "$1"; exec cat > "$2""#,
    ),
    (
        "progress",
        r#"printf 'progress below\n'
i=0; while :; do n=$((i % 21)); b=; j=0; while [ $j -lt 20 ]; do if [ $j -lt $n ]; then b="$b#"; else b="$b."; fi; j=$((j+1)); done; printf '\rprogress %06d [%s]' $((i % 1000000)) "$b"; i=$((i+1)); sleep 0.05; done"#,
    ),
];

static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static TAGS: AtomicU64 = AtomicU64::new(0);

fn uuid() -> Uuid {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).unwrap();
    Uuid::from_bytes(bytes)
}

fn tag() -> String {
    format!("t{}", TAGS.fetch_add(1, Ordering::Relaxed))
}

fn size(cols: u16, rows: u16) -> TermSize {
    TermSize {
        cols,
        rows,
        cell_width: 8,
        cell_height: 16,
    }
}

struct Env {
    _data: tempfile::TempDir,
    _home: tempfile::TempDir,
    e2e: E2eEnv,
    manager: Arc<ConnectionManager>,
    id: Uuid,
    uid: u32,
    plain: tokio::sync::Mutex<Option<SshTerminal>>,
    line: Arc<Mutex<Option<Line>>>,
}

fn env(user: &str, port: u16, options: ConnectionOptions, settings: Settings) -> Env {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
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
                options,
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
        settings,
    );
    let mut env = Env {
        _data: data,
        _home: home,
        e2e,
        manager,
        id,
        uid: 0,
        plain: tokio::sync::Mutex::default(),
        line: Arc::default(),
    };
    env.uid = env.root(&format!("id -u {user}")).trim().parse().unwrap();
    env
}

fn keeping() -> ConnectionOptions {
    ConnectionOptions {
        keep: true,
        ..ConnectionOptions::default()
    }
}

async fn setup(options: ConnectionOptions, settings: Settings, port: Option<u16>) -> Env {
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let env = env("sess", port.unwrap_or(e2e.port), options, settings);
    let ended = env
        .exec(r#"d="$HOME/.local/share/rokan-agent"; exec /opt/rokan-agent/bin/rokan-agent session end "$d""#)
        .await;
    assert_eq!(ended, Some(0), "ending the sessions left by an earlier test failed");
    env.docker("sess", &format!("rm -rf {WORK}; mkdir -m 700 {WORK}"), b"");
    for (name, body) in SCRIPTS {
        let lib = if *name == "lib" { String::new() } else { format!(". {WORK}/lib.sh\n") };
        env.docker("sess", &format!("cat > {WORK}/{name}.sh"), format!("{lib}{body}\n").as_bytes());
    }
    let text: String = (1..=500)
        .map(|n| format!("L{n:04} the quick brown fox jumps over the lazy dog {n}\n"))
        .collect();
    env.docker("sess", &format!("cat > {WORK}/text.txt"), text.as_bytes());
    env
}

impl Env {
    async fn line(&self) -> Line {
        let mut plain = self.plain.lock().await;
        if plain.is_none() {
            *plain = Some(open_for_line(&self.manager, self.id, uuid(), (size(80, 24), 100), &self.line, WAIT).await);
        }
        self.line.lock().unwrap().expect("no terminal announced its line")
    }

    fn docker(&self, user: &str, script: &str, stdin: &[u8]) -> String {
        common::docker(&self.e2e.container, user, script, stdin)
    }

    fn root(&self, script: &str) -> String {
        self.docker("root", script, b"")
    }

    fn procs(&self) -> Vec<(u32, u32, String)> {
        self.root(PROCS)
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(4, '|');
                let pid = parts.next()?.parse().ok()?;
                let uid: u32 = parts.next()?.parse().ok()?;
                let fields: Vec<&str> = parts.next()?.split_whitespace().collect();
                let cmd = parts.next().unwrap_or_default().trim_end().to_owned();
                (uid == self.uid && fields.first() != Some(&"Z")).then_some((pid, fields.get(1)?.parse().ok()?, cmd))
            })
            .collect()
    }

    fn holder(&self, name: Uuid) -> Option<u32> {
        let found: Vec<u32> = self
            .procs()
            .into_iter()
            .filter(|(_, _, cmd)| cmd.contains("/rokan-agent session host ") && cmd.ends_with(&name.simple().to_string()))
            .map(|(pid, _, _)| pid)
            .collect();
        assert!(found.len() <= 1, "{} holders for one session", found.len());
        found.first().copied()
    }

    fn shell(&self, name: Uuid) -> u32 {
        let holder = self.holder(name).expect("the session has no holder");
        let shells: Vec<u32> = self.procs().into_iter().filter(|(_, ppid, _)| *ppid == holder).map(|(pid, _, _)| pid).collect();
        assert_eq!(shells.len(), 1, "shells of one session");
        shells[0]
    }

    fn attaches(&self, name: Uuid) -> Vec<u32> {
        self.procs()
            .into_iter()
            .filter(|(_, _, cmd)| cmd.contains("/rokan-agent session attach ") && cmd.contains(&name.simple().to_string()))
            .map(|(pid, _, _)| pid)
            .collect()
    }

    async fn exec(&self, command: &str) -> Option<u32> {
        let (events_tx, mut events) = unbounded_channel();
        let sink = Box::new(move |event| {
            let _ = events_tx.send(event);
        });
        let opening = self.manager.open_channel(
            self.id,
            Mode::Interactive,
            ChannelOwner::Command(uuid()),
            None,
            Some(format!("/bin/sh -c {}", rokan_collect::quote(command))),
            sink,
        );
        let _channel = timeout(WAIT, opening).await.expect("exec open timed out").unwrap();
        let mut status = None;
        while let Some(event) = timeout(WAIT, events.recv()).await.expect("exec timed out") {
            match event {
                ChannelEvent::ExitStatus(code) => status = Some(code),
                ChannelEvent::Closed(_) => break,
                _ => {}
            }
        }
        status
    }

    async fn tab(&self, name: Uuid, open: Open, (cols, rows): (u16, u16), during: Option<(u16, u16)>) -> Result<Tab, ManagerError> {
        let (tx, outbound) = outbound_channel(1 << 16);
        let seen: Arc<Mutex<Vec<TermEvent>>> = Arc::default();
        let me: Arc<OnceLock<Weak<Terminal>>> = Arc::default();
        let callback = {
            let (seen, me, during) = (seen.clone(), me.clone(), Mutex::new(during));
            move |event: TermEvent| {
                if event == TermEvent::Wakeup {
                    return;
                }
                let begun = event == TermEvent::Replay(true);
                seen.lock().unwrap().push(event);
                if begun
                    && let Some((cols, rows)) = during.lock().unwrap().take()
                    && let Some(terminal) = me.get().and_then(Weak::upgrade)
                {
                    terminal.resize(size(cols, rows));
                }
            }
        };
        let terminal = Terminal::new(size(cols, rows), Palette::default(), SCROLLBACK, tx, Box::new(callback));
        let _ = me.set(Arc::downgrade(&terminal));
        let events: Arc<Mutex<Vec<SessionEvent>>> = Arc::default();
        let sink = {
            let events = events.clone();
            Box::new(move |event| events.lock().unwrap().push(event))
        };
        let opening = self.manager.open_kept_terminal(self.id, name, open, terminal.clone(), outbound, sink);
        let ssh = timeout(WAIT, opening).await.expect("the kept terminal did not open in time")?;
        Ok(Tab {
            terminal,
            ssh: Some(ssh),
            events,
            seen,
        })
    }

    async fn kept(&self) -> Vec<rokan_core::ssh::Kept> {
        timeout(WAIT, self.manager.kept_of(self.id))
            .await
            .expect("listing timed out")
            .expect("listing failed")
            .expect("the connection does not keep")
    }

    async fn end(&self, name: Uuid) {
        let line = self.line().await;
        timeout(WAIT, self.manager.end_kept(line, name))
            .await
            .expect("ending timed out")
            .expect("ending failed");
    }

    async fn gone(&self, what: &str, done: impl Fn(&Env) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done(self) {
            assert!(Instant::now() < deadline, "{what}");
            sleep(Duration::from_millis(200)).await;
        }
    }
}

struct Cleanup<'a>(&'a Env, Vec<Uuid>);

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        let Cleanup(env, names) = self;
        let names: Vec<String> = names.iter().map(|name| name.simple().to_string()).collect();
        let script = format!(
            r#"d="$(getent passwd sess | cut -d: -f6)/.local/share/rokan-agent"; for n in {}; do timeout 30 /opt/rokan-agent/bin/rokan-agent session end "$d" "$n" >/dev/null 2>&1; done; timeout 10 /opt/rokan-agent/bin/rokan-agent session list "$d""#,
            names.join(" ")
        );
        let listed = tokio::task::block_in_place(|| {
            Command::new("docker")
                .args(["exec", "-u", "sess", &env.e2e.container, "sh", "-c", &script])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
        });
        let left = match listed {
            Ok(output) if output.status.success() => Some(session::listed(&output.stdout).iter().filter(|listed| names.contains(&listed.name)).count()),
            _ => None,
        };
        if !std::thread::panicking() {
            assert_eq!(left, Some(0), "sessions left after the cleanup");
        }
    }
}

struct Tab {
    terminal: Arc<Terminal>,
    ssh: Option<SshTerminal>,
    events: Arc<Mutex<Vec<SessionEvent>>>,
    seen: Arc<Mutex<Vec<TermEvent>>>,
}

impl Tab {
    fn keys(&self, text: &str) {
        for key in text.chars() {
            assert!(self.terminal.text(key.encode_utf8(&mut [0; 4])), "a key was not queued");
        }
    }

    fn line(&self, text: &str) {
        self.keys(text);
        self.keys("\r");
    }

    fn step(&self, script: &str, args: &str) -> String {
        let tag = tag();
        self.line(&format!("sh {WORK}/{script}.sh {tag} {args}"));
        tag
    }

    fn resize(&self, cols: u16, rows: u16) {
        self.terminal.resize(size(cols, rows));
    }

    fn close(&mut self) {
        self.ssh.take();
    }

    fn screen(&self) -> Vec<String> {
        rows(&self.terminal)
    }

    async fn until(&self, what: &str, done: impl Fn(&[String]) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done(&self.screen()) {
            assert!(Instant::now() < deadline, "{what} not shown after {} bytes", self.terminal.fed_bytes());
            sleep(Duration::from_millis(20)).await;
        }
    }

    async fn shows(&self, marker: &str) {
        self.until(marker, |rows| rows.iter().any(|row| row.contains(marker))).await;
    }

    async fn marked(&self, tag: &str) {
        self.shows(&marker(tag)).await;
    }

    fn events(&self) -> Vec<String> {
        self.events.lock().unwrap().iter().map(label).collect()
    }

    async fn event(&self, what: &str, done: impl Fn(&SessionEvent) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !self.events.lock().unwrap().iter().any(&done) {
            assert!(Instant::now() < deadline, "{what} not sent: {:?}", self.events());
            sleep(Duration::from_millis(20)).await;
        }
    }

    async fn exited(&self) -> Option<u32> {
        self.event("Exited", |event| matches!(event, SessionEvent::Exited(_))).await;
        self.events.lock().unwrap().iter().find_map(|event| match event {
            SessionEvent::Exited(code) => Some(*code),
            _ => None,
        })?
    }

    fn seen(&self, done: impl Fn(&TermEvent) -> bool) -> usize {
        self.seen.lock().unwrap().iter().filter(|event| done(event)).count()
    }
}

fn marker(tag: &str) -> String {
    format!("{tag}-42")
}

fn label(event: &SessionEvent) -> String {
    match event {
        SessionEvent::Disconnected(Disconnect::Io(reason)) => format!("Disconnected({reason})"),
        SessionEvent::Disconnected(_) => "Disconnected".to_owned(),
        SessionEvent::Reconnecting { .. } => "Reconnecting".to_owned(),
        SessionEvent::Bound(_) => "Bound".to_owned(),
        SessionEvent::Reconnected => "Reconnected".to_owned(),
        SessionEvent::ReconnectFailed(_) => "ReconnectFailed".to_owned(),
        SessionEvent::Exited(code) => format!("Exited({code:?})"),
        SessionEvent::Keeping(keeping) => format!("Keeping({keeping:?})"),
        SessionEvent::AgentForwardingRefused => "AgentForwardingRefused".to_owned(),
    }
}

#[derive(Clone, Copy)]
enum History {
    Whole,
    Evicted { skip: usize },
}

fn compare(reference: &Terminal, kept: &Terminal, what: &str, history: History, volatile: &[usize]) {
    let (want, got) = (grid(reference), grid(kept));
    let (lines, skip) = match history {
        History::Whole => {
            assert_eq!(
                got.lines.len(),
                want.lines.len(),
                "{what}: lines of the reattached terminal against the reference"
            );
            (got.lines.len(), 0)
        }
        History::Evicted { skip } => {
            assert!(
                got.lines.len() < want.lines.len(),
                "{what}: nothing was evicted, lines {}/{}",
                got.lines.len(),
                want.lines.len()
            );
            (got.lines.len(), skip)
        }
    };
    let compared = lines - skip;
    let skipped: Vec<usize> = volatile.iter().map(|row| lines - want.rows + row).collect();
    let (mut cells, mut differ, mut first) = (0, 0, None);
    for at in 0..compared {
        let line = lines - compared + at;
        if skipped.contains(&line) {
            continue;
        }
        let (a, b) = (&got.lines[got.lines.len() - lines + line], &want.lines[want.lines.len() - lines + line]);
        let count = a.iter().zip(b).filter(|(x, y)| x != y).count() + a.len().abs_diff(b.len());
        if count > 0 {
            cells += count;
            differ += 1;
            first.get_or_insert(line);
        }
    }
    assert!(
        cells == 0 && got.cursor == want.cursor && got.mode == want.mode,
        "{what}: {cells} cells differ in {differ} of {compared} lines (first at line {first:?} of {lines}), lines {}/{}, cursor {:?}/{:?}, modes {:#x}/{:#x}",
        got.lines.len(),
        want.lines.len(),
        (got.cursor.0, got.cursor.1),
        (want.cursor.0, want.cursor.1),
        got.mode,
        want.mode
    );
}

fn screen_cells(terminal: &Terminal) -> Vec<Vec<Cell>> {
    grid(terminal)
        .lines
        .iter()
        .rev()
        .take(usize::from(terminal.size().rows))
        .rev()
        .cloned()
        .collect()
}

struct Pair<'a> {
    env: &'a Env,
    name: Uuid,
    reference: Tab,
    kept: Option<Tab>,
}

impl<'a> Pair<'a> {
    async fn open(env: &'a Env, name: Uuid) -> Pair<'a> {
        let reference = env.tab(name, Open::New, (80, 24), None).await.expect("the reference did not open");
        Pair {
            env,
            name,
            reference,
            kept: None,
        }
    }

    async fn attach(&mut self, (cols, rows): (u16, u16), during: Option<(u16, u16)>) -> &Tab {
        let tab = self.env.tab(self.name, Open::Attach, (cols, rows), during).await.expect("reattaching failed");
        self.kept.insert(tab)
    }

    fn detach(&mut self) {
        self.kept.take();
    }

    fn kept(&self) -> &Tab {
        self.kept.as_ref().expect("nothing attached")
    }

    async fn both(&self, tag: &str) {
        self.reference.marked(tag).await;
        self.kept().marked(tag).await;
    }

    fn compare(&self, what: &str, history: History) {
        compare(&self.reference.terminal, &self.kept().terminal, what, history, &[]);
    }

    async fn reattached(&mut self, what: &str, marker: &str, at: (u16, u16), history: History) {
        self.detach();
        self.reference.shows(marker).await;
        self.attach(at, None).await;
        self.kept().shows(marker).await;
        self.compare(what, history);
    }
}

async fn sess() -> Env {
    setup(keeping(), Settings::default(), None).await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_opens_types_and_exits_with_the_code() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let tab = env.tab(name, Open::New, (80, 24), None).await.unwrap();
    assert_eq!(tab.events(), ["Keeping(On)", "Bound"]);
    let tag = tab.step("mark", "");
    tab.marked(&tag).await;
    tab.keys("k");
    tab.line("exit 7");
    assert_eq!(tab.exited().await, Some(7));
    assert_eq!(tab.events(), ["Keeping(On)", "Bound", "Exited(Some(7))"]);
    env.gone("the holder did not leave", |env| env.holder(name).is_none()).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_reattaches_after_the_tab_closed() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let mut first = env.tab(name, Open::New, (80, 24), None).await.unwrap();
    let tag = first.step("colors", "");
    first.marked(&tag).await;
    first.close();
    env.gone("the attach outlived its tab", |env| env.attaches(name).is_empty()).await;
    let listed = env.kept().await;
    assert_eq!(
        listed.iter().filter(|kept| kept.session == name).map(|kept| kept.attached).collect::<Vec<_>>(),
        [0]
    );
    let again = env.tab(name, Open::Attach, (80, 24), None).await.unwrap();
    assert_eq!(again.events(), ["Keeping(On)", "Bound"]);
    again.marked(&tag).await;
    compare(
        &first.terminal,
        &again.terminal,
        "the closed tab against its reattached session",
        History::Whole,
        &[],
    );
    assert_eq!(again.seen(|event| *event == TermEvent::Replay(true)), 1);
    assert_eq!(again.seen(|event| *event == TermEvent::Replay(false)), 1);
    env.end(name).await;
    assert_eq!(again.exited().await, Some(129));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_attach_only_does_not_create() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let (tx, outbound) = outbound_channel(1024);
    let terminal = Terminal::new(size(80, 24), Palette::default(), 100, tx, Box::new(|_| {}));
    let events: Arc<Mutex<Vec<SessionEvent>>> = Arc::default();
    let sink = {
        let events = events.clone();
        Box::new(move |event| events.lock().unwrap().push(event))
    };
    let opened = timeout(WAIT, env.manager.open_kept_terminal(env.id, name, Open::Attach, terminal, outbound, sink))
        .await
        .expect("the attach did not end in time");
    assert!(
        matches!(opened, Err(ManagerError::Channel(ChannelError::Closed))),
        "the attach did not fail as closed"
    );
    assert_eq!(events.lock().unwrap().iter().map(label).collect::<Vec<_>>(), ["Exited(None)"]);
    assert!(env.holder(name).is_none());
    assert!(env.kept().await.iter().all(|kept| kept.session != name));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_reconnects_after_the_transport_is_cut() {
    let _turn = TURN.lock().await;
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let relay = Relay::start(e2e.port).await;
    let env = setup(keeping(), fast_reconnect(), Some(relay.port())).await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let tab = env.tab(name, Open::New, (80, 24), None).await.unwrap();
    let tag = tab.step("mark", "");
    tab.marked(&tag).await;
    let shell = env.shell(name);
    relay.cut();
    tab.event("Disconnected", |event| matches!(event, SessionEvent::Disconnected(_))).await;
    env.gone("an attach outlived its connection", |env| env.attaches(name).is_empty()).await;
    relay.restore();
    tab.event("Reconnected", |event| matches!(event, SessionEvent::Reconnected)).await;
    let events = tab.events();
    assert!(events[2].starts_with("Disconnected") && events[3] == "Reconnecting", "{events:?}");
    let events: Vec<&str> = events.iter().map(String::as_str).filter(|event| *event != "Reconnecting").collect();
    assert_eq!(events[..2], ["Keeping(On)", "Bound"]);
    assert_eq!(events[3..], ["Keeping(On)", "Bound", "Reconnected"]);
    assert_eq!(env.shell(name), shell);
    tab.keys("k");
    let tag = tab.step("mark", "");
    tab.marked(&tag).await;
    tab.keys("k");
    env.end(name).await;
    assert_eq!(tab.exited().await, Some(129));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_reattaches_when_only_the_attach_process_dies() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let tab = env.tab(name, Open::New, (80, 24), None).await.unwrap();
    let tag = tab.step("mark", "");
    tab.marked(&tag).await;
    let shell = env.shell(name);
    let attaches = env.attaches(name);
    assert_eq!(attaches.len(), 1);
    env.root(&format!("kill -9 {}", attaches[0]));
    tab.event("Reconnected", |event| matches!(event, SessionEvent::Reconnected)).await;
    let events = tab.events();
    let events: Vec<&str> = events.iter().map(String::as_str).filter(|event| *event != "Reconnecting").collect();
    assert_eq!(
        events,
        [
            "Keeping(On)",
            "Bound",
            "Disconnected(session channel closed)",
            "Keeping(On)",
            "Bound",
            "Reconnected"
        ]
    );
    assert_eq!(env.shell(name), shell);
    tab.keys("k");
    let tag = tab.step("mark", "");
    tab.marked(&tag).await;
    tab.keys("k");
    env.end(name).await;
    assert_eq!(tab.exited().await, Some(129));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_ends_a_session() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let (name, other) = (uuid(), uuid());
    let _cleanup = Cleanup(&env, vec![name, other]);
    let tab = env.tab(name, Open::New, (80, 24), None).await.unwrap();
    let mut beside = env.tab(other, Open::New, (80, 24), None).await.unwrap();
    beside.close();
    let tag = tab.step("mark", "");
    tab.marked(&tag).await;
    let shell = env.shell(name);
    let mut listed: Vec<Uuid> = env.kept().await.iter().map(|kept| kept.session).collect();
    listed.sort();
    let mut expected = vec![name, other];
    expected.sort();
    assert_eq!(listed, expected);
    env.end(name).await;
    assert_eq!(tab.exited().await, Some(129));
    assert!(env.procs().iter().all(|(pid, _, _)| *pid != shell));
    assert!(env.holder(name).is_none());
    assert_eq!(env.kept().await.iter().map(|kept| kept.session).collect::<Vec<_>>(), [other]);
    env.end(name).await;
    env.end(other).await;
    assert!(env.kept().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_falls_back_without_the_agent() {
    let _turn = TURN.lock().await;
    let e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let env = env("pw", e2e.port, keeping(), Settings::default());
    env.root("chmod 700 /opt/rokan-agent/bin/rokan-agent");
    assert!(env.kept().await.is_empty());
    let tab = env.tab(uuid(), Open::New, (80, 24), None).await.unwrap();
    assert_eq!(tab.events(), ["Keeping(NoAgent)", "Bound"]);
    tab.line("echo plain-$((6*7))");
    tab.shows("plain-42").await;
    let attached = env.tab(uuid(), Open::Attach, (80, 24), None).await;
    env.root("chmod 755 /opt/rokan-agent/bin/rokan-agent");
    assert!(
        matches!(attached, Err(ManagerError::Channel(ChannelError::Closed))),
        "an attach-only open did not fail as closed"
    );
    tab.line("exit 3");
    assert_eq!(tab.exited().await, Some(3));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_runs_shell_integration() {
    let _turn = TURN.lock().await;
    let options = ConnectionOptions {
        shell_integration: true,
        ..keeping()
    };
    let env = setup(options, Settings::default(), None).await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let mut first = env.tab(name, Open::New, (80, 24), None).await.unwrap();
    first.line("true");
    let ended = |tab: &Tab, code: i32| tab.seen(|event| *event == TermEvent::CommandEnd(Some(code)));
    let deadline = Instant::now() + WAIT;
    while ended(&first, 0) == 0 {
        assert!(Instant::now() < deadline, "no command end in the new session");
        sleep(Duration::from_millis(20)).await;
    }
    first.close();
    let again = env.tab(name, Open::Attach, (80, 24), None).await.unwrap();
    let live = again.seen.lock().unwrap().len();
    again.line("false");
    let deadline = Instant::now() + WAIT;
    while again.seen.lock().unwrap()[live..].iter().all(|event| *event != TermEvent::CommandEnd(Some(1))) {
        assert!(Instant::now() < deadline, "no command end after reattaching");
        sleep(Duration::from_millis(20)).await;
    }
    assert!(again.seen.lock().unwrap()[..live].contains(&TermEvent::Replay(false)));
    env.end(name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_restores_eight_sessions_on_one_transport() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let names: Vec<Uuid> = (0..8).map(|_| uuid()).collect();
    let _cleanup = Cleanup(&env, names.clone());
    for &name in &names {
        let tab = env.tab(name, Open::New, (80, 24), None).await.unwrap();
        let tag = tab.step("mark", "");
        tab.marked(&tag).await;
    }
    env.gone("an attach outlived its tab", |env| names.iter().all(|&name| env.attaches(name).is_empty()))
        .await;
    let (tabs, listed) = tokio::join!(join(names.iter().map(|&name| env.tab(name, Open::Attach, (80, 24), None))), env.kept());
    let mut listed: Vec<Uuid> = listed.iter().map(|kept| kept.session).collect();
    listed.sort();
    let mut expected = names.clone();
    expected.sort();
    assert_eq!(listed, expected);
    let mut lines = Vec::new();
    for tab in tabs {
        let tab = tab.expect("an attach of the eight failed");
        lines.extend(tab.events.lock().unwrap().iter().filter_map(|event| match event {
            SessionEvent::Bound(line) => Some(*line),
            _ => None,
        }));
    }
    lines.dedup();
    assert_eq!(lines.len(), 1, "the eight attaches did not share one transport");
    for &name in &names {
        env.end(name).await;
    }
}

async fn join<F: Future>(futures: impl IntoIterator<Item = F>) -> Vec<F::Output> {
    let mut futures: Vec<_> = futures.into_iter().map(|future| Some(Box::pin(future))).collect();
    let mut done: Vec<Option<F::Output>> = futures.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (slot, future) in done.iter_mut().zip(&mut futures) {
            if let Some(running) = future {
                match running.as_mut().poll(cx) {
                    Poll::Ready(output) => {
                        *slot = Some(output);
                        *future = None;
                    }
                    Poll::Pending => pending = true,
                }
            }
        }
        if pending { Poll::Pending } else { Poll::Ready(()) }
    })
    .await;
    done.into_iter().map(Option::unwrap).collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_replays_the_main_screen() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let mut pair = Pair::open(&env, name).await;
    for (script, args, what) in [
        ("colors", "", "colors and wide characters"),
        ("wrap", "", "a long wrapped line with a background"),
        ("charset", "", "the line-drawing character set"),
        ("region", "", "a scroll region"),
        ("longline", "200000", "a long line without a newline"),
    ] {
        let tag = pair.reference.step(script, args);
        pair.reattached(what, &marker(&tag), (80, 24), History::Whole).await;
        pair.reference.keys("k");
    }
    for (script, args, what) in [
        ("pending", "", "a pending wrap"),
        ("seam", "esc", "a seam inside an escape sequence"),
        ("seam", "utf8", "a seam inside a UTF-8 character"),
        ("seam", "osc", "a seam inside an OSC"),
    ] {
        let tag = pair.reference.step(script, args);
        pair.reattached(what, &marker(&tag), (80, 24), History::Whole).await;
        pair.reference.keys("k");
        pair.both(&format!("{tag}b")).await;
        pair.compare(&format!("{what}, then live output"), History::Whole);
        pair.reference.keys("k");
    }
    pair.detach();
    env.end(name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_replays_more_than_the_history() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let mut pair = Pair::open(&env, name).await;
    let tag = pair.reference.step("history", "10000");
    pair.reattached("more lines than the history holds", &marker(&tag), (80, 24), History::Evicted { skip: 0 })
        .await;
    pair.reference.keys("k");
    let tag = pair.reference.step("heavyline", "500000");
    pair.reattached(
        "a line without a newline longer than the history",
        &marker(&tag),
        (80, 24),
        History::Evicted { skip: 1 },
    )
    .await;
    pair.reference.keys("k");
    pair.detach();
    env.end(name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_replays_the_alternate_screen() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let mut pair = Pair::open(&env, name).await;
    for (script, what) in [("alt", "a drawn alternate screen"), ("altmodes", "modes set on the alternate screen")] {
        let tag = pair.reference.step(script, "");
        pair.reattached(what, &marker(&tag), (80, 24), History::Whole).await;
        pair.detach();
        pair.reference.keys("k");
        pair.reattached(&format!("after leaving: {what}"), &marker(&format!("{tag}b")), (80, 24), History::Whole)
            .await;
        pair.reference.keys("k");
    }
    let tag = pair.reference.step("altflood", "");
    pair.reference.marked(&tag).await;
    pair.reference.keys("k");
    pair.reattached(
        "after leaving an alternate screen that outgrew the queue",
        &marker(&format!("{tag}b")),
        (80, 24),
        History::Whole,
    )
    .await;
    pair.reference.keys("k");
    pair.detach();
    env.end(name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_replays_at_other_sizes() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let mut pair = Pair::open(&env, name).await;
    let tag = pair.reference.step("colors", "");
    pair.reference.marked(&tag).await;
    pair.reference.keys("k");
    pair.reference.resize(100, 30);
    let tag = pair.reference.step("wrap", "");
    pair.reattached("created at 80x24, reattached at 100x30", &marker(&tag), (100, 30), History::Whole)
        .await;
    pair.reference.keys("k");

    pair.detach();
    pair.reference.resize(80, 24);
    let tag = pair.reference.step("altsize", "");
    pair.reference.marked(&tag).await;
    pair.reference.resize(60, 20);
    pair.reference.keys("k");
    pair.reattached(
        "an alternate screen drawn at 80x24, reattached at 60x20",
        &marker(&format!("{tag}b")),
        (60, 20),
        History::Whole,
    )
    .await;
    pair.reference.keys("k");

    pair.detach();
    pair.reference.resize(90, 28);
    let tag = pair.reference.step("mark", "");
    pair.reference.marked(&tag).await;
    pair.attach((100, 30), Some((90, 28))).await;
    pair.kept().marked(&tag).await;
    assert_eq!(pair.kept().terminal.size().cols, 90, "the size set during the replay was not kept");
    pair.compare("resized during the replay", History::Whole);
    pair.reference.keys("k");
    let tag = pair.reference.step("mark", "");
    pair.both(&tag).await;
    pair.compare("live output after a resize during the replay", History::Whole);
    pair.reference.keys("k");
    pair.detach();
    env.end(name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_replayed_queries_are_not_answered_twice() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let mut pair = Pair::open(&env, name).await;
    let file = format!("{WORK}/answers");
    let tag = pair.reference.step("query", &file);
    pair.reference.marked(&tag).await;
    let read = |env: &Env| env.docker("sess", &format!("cat {file} 2>/dev/null; true"), b"");
    env.gone("the reference did not answer", |env| read(env).contains("\x1b[?")).await;
    pair.attach((80, 24), None).await;
    pair.kept().marked(&tag).await;
    pair.kept().keys("Z");
    env.gone("the key typed after the replay did not arrive", |env| read(env).contains('Z')).await;
    assert_eq!(read(&env).matches("\x1b[?").count(), 1, "answers to one query");
    assert_eq!(pair.reference.seen(|event| *event == TermEvent::Bell), 1);
    assert_eq!(pair.kept().seen(|event| *event == TermEvent::Bell), 0, "bells from the replay");
    assert_eq!(
        pair.kept().seen(|event| matches!(event, TermEvent::ClipboardStore(_))),
        0,
        "clipboard writes from the replay"
    );
    assert_eq!(
        pair.kept().seen(|event| matches!(event, TermEvent::Notify { .. })),
        0,
        "notifications from the replay"
    );
    pair.detach();
    env.end(name).await;
}

#[derive(Clone, Copy, PartialEq)]
enum Program {
    Vim,
    Less,
    Htop,
    Tmux,
}

struct Run<'a, 'b> {
    pair: &'b mut Pair<'a>,
    program: Program,
    top: usize,
    marks: usize,
    holding: bool,
}

impl Run<'_, '_> {
    fn drawn(&self, screen: &[String]) -> bool {
        let rows = screen.len();
        match self.program {
            Program::Vim | Program::Less => screen[rows - 2].starts_with(&format!("L{:04}", self.top + rows - 2)),
            Program::Htop => screen[rows - 1].contains("F10") && screen.iter().any(|row| row.contains("PID")),
            Program::Tmux => screen[rows - 1].starts_with("[0]"),
        }
    }

    async fn drawn_in(&self, tab: &Tab) {
        let deadline = Instant::now() + WAIT;
        while !self.drawn(&tab.screen()) {
            assert!(
                Instant::now() < deadline,
                "the program's full drawing not shown after {} bytes",
                tab.terminal.fed_bytes()
            );
            sleep(Duration::from_millis(20)).await;
        }
    }

    fn mark(&mut self) -> Option<String> {
        let reference = &self.pair.reference;
        self.marks += 1;
        match self.program {
            Program::Vim => {
                let tag = tag();
                reference.line(&format!(":1s/^[^L]*/{tag}-/"));
                Some(format!("{tag}-L0001"))
            }
            Program::Less => {
                self.top = 100 + 13 * self.marks;
                reference.keys(&format!("{}g", self.top));
                Some(format!("L{:04}", self.top))
            }
            Program::Htop => None,
            Program::Tmux => {
                if std::mem::replace(&mut self.holding, true) {
                    reference.keys("k");
                }
                let tag = tag();
                reference.line(&format!("sh {WORK}/mark.sh {tag}"));
                Some(marker(&tag))
            }
        }
    }

    async fn marked(&self, tab: &Tab, marker: &Option<String>) {
        match marker {
            Some(marker) if self.program == Program::Less => tab.until(marker, |screen| screen[0].starts_with(marker.as_str())).await,
            Some(marker) => tab.shows(marker).await,
            None => self.drawn_in(tab).await,
        }
    }

    fn compare(&self, what: &str) {
        let (reference, kept) = (&self.pair.reference.terminal, &self.pair.kept().terminal);
        if self.program != Program::Htop {
            return compare(reference, kept, what, History::Whole, &[]);
        }
        let (want, got) = (screen_cells(reference), screen_cells(kept));
        let header = |terminal: &Terminal| rows(terminal).iter().position(|row| row.contains("PID"));
        let at = header(reference).expect("no header row");
        assert_eq!(header(kept), Some(at), "{what}: the header row");
        for row in [at, want.len() - 1] {
            let cells = got[row].iter().zip(&want[row]).filter(|(a, b)| a != b).count() + got[row].len().abs_diff(want[row].len());
            assert_eq!(cells, 0, "{what}: cells differ in row {row}");
        }
        assert_eq!(grid(kept).mode, grid(reference).mode, "{what}: modes");
    }

    async fn compared(&mut self, what: &str) {
        let marker = self.mark();
        self.marked(&self.pair.reference, &marker).await;
        self.marked(self.pair.kept(), &marker).await;
        self.compare(what);
    }
}

async fn program(program: Program) {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let mut pair = Pair::open(&env, name).await;
    let tag = tag();
    let launch = match program {
        Program::Vim => format!("vim.tiny -u NONE -n {WORK}/text.txt"),
        Program::Less => format!("less {WORK}/text.txt"),
        Program::Htop => "htop -d 100".to_owned(),
        Program::Tmux => format!("tmux -L rokan-{tag} -f /dev/null new-session \\; set-option -g status-right ''"),
    };
    pair.reference.line(&launch);
    let mut run = Run {
        pair: &mut pair,
        program,
        top: 1,
        marks: 0,
        holding: false,
    };
    run.drawn_in(&run.pair.reference).await;

    run.pair.attach((80, 24), None).await;
    run.compared("reattached at the same size").await;

    run.pair.detach();
    run.pair.reference.resize(100, 30);
    run.drawn_in(&run.pair.reference).await;
    let shown = run.mark();
    run.marked(&run.pair.reference, &shown).await;
    run.pair.attach((100, 30), None).await;
    run.marked(run.pair.kept(), &shown).await;
    run.compare("reattached at another size");

    run.pair.detach();
    run.pair.reference.resize(80, 24);
    run.drawn_in(&run.pair.reference).await;
    let base = run.pair.reference.terminal.fed_bytes();
    let deadline = Instant::now() + WAIT;
    while run.pair.reference.terminal.fed_bytes() - base < 2 * QUEUE {
        assert!(Instant::now() < deadline, "the program did not write enough to leave the queue");
        let before = run.pair.reference.terminal.fed_bytes();
        match program {
            Program::Tmux => {
                if std::mem::replace(&mut run.holding, false) {
                    run.pair.reference.keys("k");
                }
                run.pair.reference.line("yes filler-line | head -n 100000");
            }
            _ => run.pair.reference.keys(&"\x0c".repeat(25)),
        }
        while run.pair.reference.terminal.fed_bytes() == before {
            assert!(Instant::now() < deadline, "the program wrote nothing");
            sleep(Duration::from_millis(20)).await;
        }
    }
    let shown = run.mark();
    run.marked(&run.pair.reference, &shown).await;
    run.pair.attach((80, 24), None).await;
    run.drawn_in(run.pair.kept()).await;
    run.compared("reattached after the entry left the queue").await;

    run.pair.detach();
    match program {
        Program::Vim => run.pair.reference.line(":q!"),
        Program::Less | Program::Htop => run.pair.reference.keys("q"),
        Program::Tmux => {
            if run.holding {
                run.pair.reference.keys("k");
            }
            run.pair.reference.line("exit");
        }
    }
    run.pair
        .reference
        .until("the shell's prompt after the program", |screen| {
            screen.iter().rev().find(|row| !row.is_empty()).is_some_and(|row| row.ends_with('$'))
        })
        .await;
    assert_eq!(
        run.pair.reference.terminal.acquire().unwrap().header().mode & ALT_SCREEN,
        0,
        "still on the alternate screen"
    );
    let tag = run.pair.reference.step("mark", "");
    pair.reattached("after the program quit", &marker(&tag), (80, 24), History::Whole).await;
    pair.reference.keys("k");
    pair.detach();
    env.end(name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_runs_vim() {
    program(Program::Vim).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_runs_less() {
    program(Program::Less).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_runs_htop() {
    program(Program::Htop).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_runs_nested_tmux() {
    program(Program::Tmux).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_restores_a_half_typed_command_line() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let mut pair = Pair::open(&env, name).await;
    let tag = pair.reference.step("mark", "");
    pair.reference.marked(&tag).await;
    pair.reference.keys("k");
    pair.reference
        .until("a prompt", |rows| {
            rows.iter().rev().find(|row| !row.is_empty()).is_some_and(|row| row.ends_with('$'))
        })
        .await;
    pair.reference.keys("echo half-typed-a");
    pair.reattached("a half-typed command line", "half-typed-a", (80, 24), History::Whole).await;
    pair.detach();
    pair.reference.resize(100, 30);
    pair.reference.keys(" tail-b");
    pair.reattached("a half-typed command line at another size", "tail-b", (100, 30), History::Whole)
        .await;
    pair.detach();
    pair.reference.keys("\r");
    let tag = pair.reference.step("mark", "");
    pair.reattached("after the command line ran", &marker(&tag), (100, 30), History::Whole).await;
    pair.reference.keys("k");
    pair.detach();
    env.end(name).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keep_restores_a_progress_line() {
    let _turn = TURN.lock().await;
    let env = sess().await;
    let name = uuid();
    let _cleanup = Cleanup(&env, vec![name]);
    let mut pair = Pair::open(&env, name).await;
    let shape = |row: &str| {
        let bytes = row.as_bytes();
        row.len() == 38
            && row.starts_with("progress ")
            && bytes[9..15].iter().all(u8::is_ascii_digit)
            && &row[15..17] == " ["
            && bytes[17..37].iter().all(|byte| matches!(byte, b'#' | b'.'))
            && row.ends_with(']')
    };
    let progressing = |tab: &Tab| {
        let screen = tab.screen();
        let at = screen.iter().position(|row| shape(row));
        (at, at.and_then(|at| at.checked_sub(1)).map(|above| screen[above] == "progress below"))
    };
    pair.reference.line(&format!("sh {WORK}/progress.sh"));
    for (cols, rows, what) in [(80, 24, "a progress line"), (100, 30, "a progress line at another size")] {
        pair.detach();
        pair.reference.resize(cols, rows);
        pair.reference.until("the progress line", |screen| screen.iter().any(|row| shape(row))).await;
        pair.attach((cols, rows), None).await;
        pair.kept().until("the progress line", |screen| screen.iter().any(|row| shape(row))).await;
        let (want, got) = (progressing(&pair.reference), progressing(pair.kept()));
        assert_eq!(got, want, "{what}: the progress row");
        let row = want.0.expect("no progress row");
        compare(&pair.reference.terminal, &pair.kept().terminal, what, History::Whole, &[row]);
    }
    pair.detach();
    pair.reference.keys("\x03");
    let tag = pair.reference.step("mark", "");
    pair.reattached("after the progress loop ended", &marker(&tag), (100, 30), History::Whole).await;
    pair.reference.keys("k");
    pair.detach();
    env.end(name).await;
}
