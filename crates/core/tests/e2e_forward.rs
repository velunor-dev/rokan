//! SSH forwarding, backpressure and reconnects via scripts/e2e.sh. Reserve remote
//! ports inside the jump container: local availability says nothing about them.
//! Share a transport with the terminal to detect stalls. Always clean up container
//! process groups, even after assertion failures.

mod common;

use std::process::Output;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{NoPrompts, fast_reconnect, rows};
use rokan_core::connections::{AuthRef, ConnectionDraft};
use rokan_core::datadir::DataDir;
use rokan_core::forwards::{Forward, ForwardDraft, ForwardKind};
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{ConnectionManager, Mode, RunningForward, SessionEvent, Settings, SshTerminal};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh::Endpoint;
use rokan_ssh_testkit::{E2eEnv, Relay};
use rokan_term::palette::Palette;
use rokan_term::session::{TermSize, Terminal, outbound_channel};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::sync::oneshot;
use tokio::time::timeout;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(20);
const LIMIT: Duration = Duration::from_secs(1);
const UPLOAD: usize = 32 * 1024 * 1024;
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
}

fn e2e() -> E2eEnv {
    E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh")
}

fn env(e2e: &E2eEnv, port: u16, settings: Settings) -> Env {
    let data = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(data.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
        panic!("fresh vault not ready");
    };
    let key = vault
        .import_private_key("e2e", &std::fs::read_to_string(&e2e.user_key).unwrap(), None)
        .unwrap()
        .id;
    let id = vault
        .create_connection(ConnectionDraft {
            name: "e2e".to_owned(),
            host: e2e.host.clone(),
            port,
            user: "key".to_owned(),
            auth: vec![AuthRef::Key(key)],
            jump: vec![],
            proxy: None,
            known_hosts: None,
            group: None,
            notes: String::new(),
            incomplete: vec![],
            tags: vec![],
            favorite: false,
            options: Default::default(),
        })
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
    fn forward(&self, kind: ForwardKind, port: u16, target_host: &str, target_port: u16) -> Forward {
        Forward {
            id: Uuid::from_u128(u128::from(port)),
            draft: ForwardDraft {
                connection: self.id,
                name: "e2e".to_owned(),
                kind,
                bind: "127.0.0.1".to_owned(),
                port,
                target_host: target_host.to_owned(),
                target_port,
                auto_start: false,
            },
            created_at: 0,
            updated_at: 0,
        }
    }

    async fn start(&self, forward: &Forward) -> (RunningForward, UnboundedReceiver<SessionEvent>) {
        let (tx, events) = unbounded_channel();
        let sink = Box::new(move |event| {
            let _ = tx.send(event);
        });
        let running = self.manager.start_forward(forward, Mode::Interactive, sink).await.unwrap();
        (running, events)
    }

    async fn open(&self) -> Session {
        let (tx, outbound) = outbound_channel(1024);
        let terminal = Terminal::new(SIZE, Palette::default(), 1000, tx, Box::new(|_| {}));
        let ssh = self
            .manager
            .open_terminal(self.id, Uuid::from_u128(1), terminal.clone(), outbound, Box::new(|_| {}))
            .await
            .unwrap();
        let session = Session { terminal, ssh };
        session.run("echo ready-$((6*7))", "ready-42").await;
        session
    }
}

impl Session {
    async fn run(&self, command: &str, expect: &str) {
        assert!(self.terminal.text(&format!("{command}\r")));
        let deadline = Instant::now() + WAIT;
        loop {
            let text = screen(&self.terminal);
            if text.contains(expect) {
                return;
            }
            assert!(Instant::now() < deadline, "screen: {text}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn twenty_quick_echoes(&self) -> Duration {
        let mut slowest = Duration::ZERO;
        for i in 0..20 {
            let started = Instant::now();
            self.run(&format!("echo tick-$((1000+{i}))"), &format!("tick-{}", 1000 + i)).await;
            let took = started.elapsed();
            assert!(took < LIMIT, "echo {i} took {took:?}");
            slowest = slowest.max(took);
        }
        slowest
    }
}

fn screen(terminal: &Terminal) -> String {
    rows(terminal).join("\n")
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

async fn connect(port: u16) -> TcpStream {
    timeout(WAIT, TcpStream::connect(("127.0.0.1", port))).await.unwrap().unwrap()
}

async fn identification(stream: impl AsyncRead + Unpin) -> String {
    let mut line = String::new();
    timeout(WAIT, BufReader::new(stream).read_line(&mut line))
        .await
        .expect("no identification line")
        .unwrap();
    assert!(line.starts_with("SSH-2.0-"), "{line:?}");
    line
}

async fn until(events: &mut UnboundedReceiver<SessionEvent>, done: impl Fn(&SessionEvent) -> bool) {
    loop {
        let event = timeout(WAIT, events.recv()).await.expect("no forward event").expect("events closed");
        if done(&event) {
            return;
        }
    }
}

async fn docker_bash(container: &str, script: &str) -> Output {
    tokio::process::Command::new("docker")
        .args(["exec", container, "bash", "-c", script])
        .output()
        .await
        .unwrap()
}

fn stdout(output: Output) -> String {
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

async fn echo_target() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut read, mut write) = socket.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    port
}

async fn after_cleanup(outcome: Result<(), tokio::task::JoinError>, container: &str, cleanup: &str) {
    let _ = docker_bash(container, cleanup).await;
    if let Err(error) = outcome {
        std::panic::resume_unwind(error.into_panic());
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_local_forward_reaches_the_inner_sshd() {
    let e2e = e2e();
    let env = env(&e2e, e2e.port, Settings::default());
    let (running, _events) = env.start(&env.forward(ForwardKind::Local, free_port(), &e2e.target_name, 22)).await;
    identification(connect(running.port()).await).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_dynamic_forward_resolves_names_remotely() {
    let e2e = e2e();
    let env = env(&e2e, e2e.port, Settings::default());
    let (running, _events) = env.start(&env.forward(ForwardKind::Dynamic, free_port(), "", 0)).await;
    let mut client = connect(running.port()).await;
    let name = e2e.target_name.as_bytes();
    let request = [&[5, 1, 0, 5, 1, 0, 3, name.len() as u8][..], name, &22u16.to_be_bytes()].concat();
    timeout(WAIT, client.write_all(&request)).await.unwrap().unwrap();
    let mut answer = [0; 12];
    timeout(WAIT, client.read_exact(&mut answer)).await.expect("no SOCKS answer").unwrap();
    assert_eq!(answer, [5, 0, 5, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    identification(client).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_remote_forward_reaches_a_local_listener() {
    const PORT: u16 = 47101;
    let e2e = e2e();
    let env = env(&e2e, e2e.port, Settings::default());
    let (running, _events) = env.start(&env.forward(ForwardKind::Remote, PORT, "127.0.0.1", echo_target().await)).await;
    assert_eq!(running.port(), PORT);
    let roundtrip = format!(r#"exec 3<>/dev/tcp/127.0.0.1/{PORT} && echo rokan-forward >&3 && IFS= read -r -t 5 line <&3 && [ "$line" = rokan-forward ]"#);
    stdout(docker_bash(&e2e.container, &roundtrip).await);
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_slow_reader_keeps_the_terminal_responsive() {
    const PORT: u16 = 47102;
    const FILE: &str = "/tmp/rokan-slow-reader";
    let e2e = e2e();
    let env = env(&e2e, e2e.port, Settings::default());
    let session = env.open().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap().port();
    let (running, _events) = env.start(&env.forward(ForwardKind::Remote, PORT, "127.0.0.1", target)).await;
    let started = stdout(
        docker_bash(
            &e2e.container,
            &format!(
                r#"set -e
seq -w 0 99999999 | head -c {UPLOAD} > {FILE}
sha256sum < {FILE} | cut -d' ' -f1
setsid bash -c 'cat "$1" > "/dev/tcp/127.0.0.1/$2"; echo $? > "$1.rc"' _ {FILE} {PORT} < /dev/null > /dev/null 2>&1 &
echo $!"#
            ),
        )
        .await,
    );
    let (sha, pid) = started.trim().split_once('\n').unwrap();
    let (sha, pid) = (sha.to_owned(), pid.to_owned());
    let cleanup = format!("kill -- -{pid}; rm -f {FILE} {FILE}.rc");
    let container = e2e.container.clone();
    let outcome = tokio::spawn(async move {
        let (mut socket, _) = timeout(WAIT, listener.accept()).await.expect("the forward never reached the target").unwrap();
        let slowest = session.twenty_quick_echoes().await;
        stdout(docker_bash(&container, &format!("kill -0 {pid} && [ ! -e {FILE}.rc ]")).await);
        let reading = Instant::now();
        let mut got = Vec::with_capacity(UPLOAD);
        timeout(WAIT, socket.read_to_end(&mut got)).await.expect("the upload never ended").unwrap();
        let read_for = reading.elapsed();
        assert_eq!(got.len(), UPLOAD);
        assert_eq!(hex::encode(Sha256::digest(&got)), sha);
        let deadline = Instant::now() + WAIT;
        let status = loop {
            let output = docker_bash(&container, &format!("cat {FILE}.rc")).await;
            if output.status.success() {
                break String::from_utf8(output.stdout).unwrap();
            }
            assert!(Instant::now() < deadline, "the writing command never finished");
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        assert_eq!(status.trim(), "0");
        println!("slowest echo {slowest:?}, read {} bytes in {read_for:?}", got.len());
        session.ssh.close();
        running.stop().await;
    })
    .await;
    after_cleanup(outcome, &e2e.container, &cleanup).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_stalled_upload_keeps_the_terminal_responsive() {
    const PORT: u16 = 47103;
    let e2e = e2e();
    let env = env(&e2e, e2e.port, Settings::default());
    let session = env.open().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap().port();
    let (running, _events) = env.start(&env.forward(ForwardKind::Remote, PORT, "127.0.0.1", target)).await;
    let pid = stdout(
        docker_bash(
            &e2e.container,
            &format!(r#"setsid bash -c 'exec 3<> "/dev/tcp/127.0.0.1/$1" && exec sleep 600' _ {PORT} < /dev/null > /dev/null 2>&1 & echo $!"#),
        )
        .await,
    )
    .trim()
    .to_owned();
    let kill = format!("kill -- -{pid}");
    let container = e2e.container.clone();
    let outcome = tokio::spawn({
        let kill = kill.clone();
        async move {
            let (mut socket, _) = timeout(WAIT, listener.accept()).await.expect("the forward never reached the target").unwrap();
            let (stalled, stall) = oneshot::channel();
            let writer = tokio::spawn(async move {
                let chunk = vec![0x5a; 64 * 1024];
                let mut written = 0;
                loop {
                    let write = socket.write_all(&chunk);
                    tokio::pin!(write);
                    match timeout(LIMIT, &mut write).await {
                        Ok(result) => {
                            result.unwrap();
                            written += chunk.len();
                        }
                        Err(_) => {
                            let _ = stalled.send(written);
                            return write.await;
                        }
                    }
                }
            });
            let written = timeout(WAIT, stall).await.expect("the target's writes never stalled").unwrap();
            let slowest = session.twenty_quick_echoes().await;
            assert!(
                !writer.is_finished(),
                "the stalled write returned while the container still held the connection"
            );
            stdout(docker_bash(&container, &kill).await);
            let result = timeout(WAIT, writer).await.expect("the stalled write never returned").unwrap();
            println!("stalled after {written} bytes, slowest echo {slowest:?}, the stalled write returned {result:?}");
            session.ssh.close();
            running.stop().await;
        }
    })
    .await;
    after_cleanup(outcome, &e2e.container, &format!("{kill} 2> /dev/null; true")).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_forward_survives_a_dropped_connection() {
    let e2e = e2e();
    let relay = Relay::start(e2e.port).await;
    let env = env(&e2e, relay.port(), fast_reconnect());
    let (running, mut events) = env.start(&env.forward(ForwardKind::Local, free_port(), &e2e.target_name, 22)).await;
    identification(connect(running.port()).await).await;
    relay.cut();
    until(&mut events, |event| matches!(event, SessionEvent::Disconnected(_))).await;
    relay.restore();
    until(&mut events, |event| matches!(event, SessionEvent::Reconnected)).await;
    identification(connect(running.port()).await).await;
    running.stop().await;
}
