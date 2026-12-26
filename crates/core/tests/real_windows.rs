//! Opt-in checks against a real Windows machine, run by scripts/win-app-tests.sh. They need an administrator account
//! with an unencrypted key. Files go to a new directory in its home, which is removed at the end. A machine that is not
//! Windows is left right after connecting.
//!
//! The last test installs the agent at its fixed paths and removes it. It stops first if its program directory, its
//! data directory or a service of its name is there, and it uninstalls even when a step in between fails. What is there
//! comes in brackets, so that a query that failed is never taken for nothing found.
//!
//! The script holds a part open while it hashes it, so nobody else gets that file alone until the script has ended.
//! That is how the test of a pause sees the end.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{NoPrompts, fast_reconnect, open_for_line, rows, sum};
use rokan_collect::manage::{ManageReply, ManageRequest, Scope, Service};
use rokan_core::connections::{AuthRef, ConnectionDraft, ProxyConfig};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{
    AgentArch, AgentRun, AgentSystem, AgentTarget, CommandEnd, ConnectionManager, Direction, ExecSpec, Line, Mode, Preview, ProxyKind, RootAccess,
    RunningTransfer, Source, SshTerminal, TransferEvent, TransferRequest, ps_quote, remove_tree, shown_path, windows_path,
};
use rokan_core::vault::open::{OpenOutcome, Vault, random_uuid};
use rokan_term::palette::Palette;
use rokan_term::session::{TermSize, Terminal, outbound_channel};
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::broadcast;
use tokio::time::{Instant, sleep, timeout};
use uuid::Uuid;
use zeroize::Zeroizing;

const WAIT: Duration = Duration::from_secs(60);
const SIZE: TermSize = TermSize {
    cols: 160,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};
const LEFT: &str = r"$ErrorActionPreference = 'Stop'
$left = @('C:\Program Files\Rokan Agent', 'C:\ProgramData\Rokan\agent' | Where-Object { Test-Path -LiteralPath $_ })
if (Get-Service -Name rokan-agent*) { $left += 'the service' }
'left: [' + ($left -join ', ') + ']'";
const NOTHING: &str = "left: []";

struct Windows {
    dir: tempfile::TempDir,
    manager: Arc<ConnectionManager>,
    id: Uuid,
    line: Line,
    ssh: SshTerminal,
}

fn setting(name: &str) -> String {
    let key = format!("ROKAN_REAL_WIN_{name}");
    let value = std::env::var(&key).ok().filter(|value| !value.is_empty());
    value.unwrap_or_else(|| panic!("{key} is not set; run scripts/win-app-tests.sh"))
}

struct Cut {
    port: u16,
    cut: broadcast::Sender<()>,
}

impl Cut {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let to = (setting("HOST"), setting("PORT").parse::<u16>().unwrap());
        let cut = broadcast::Sender::new(1);
        let cuts = cut.clone();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                let (to, mut cut) = (to.clone(), cuts.subscribe());
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") {
                        head.push(client.read_u8().await.unwrap());
                    }
                    let mut server = TcpStream::connect(to).await.unwrap();
                    client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                    tokio::select! {
                        _ = copy_bidirectional(&mut client, &mut server) => {}
                        _ = cut.recv() => {}
                    }
                });
            }
        });
        Self { port, cut }
    }
}

impl Windows {
    async fn connect() -> Self {
        Self::connect_through(None).await
    }

    async fn connect_through(proxy: Option<ProxyConfig>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::open(dir.path()).unwrap();
        let OpenOutcome::Ready(vault) = Vault::open(data, Arc::new(MemoryKeyStore::new())).unwrap() else {
            panic!("fresh vault not ready");
        };
        let key = Zeroizing::new(std::fs::read_to_string(setting("KEY")).expect("read the key"));
        let key = vault.import_private_key("real-windows", &key, None).expect("import the key");
        let connection = vault
            .create_connection(ConnectionDraft {
                name: "real-windows".into(),
                host: setting("HOST"),
                port: setting("PORT").parse().expect("the port"),
                user: setting("USER"),
                auth: vec![AuthRef::Key(key.id)],
                jump: vec![],
                proxy,
                known_hosts: Some(vec![PathBuf::from(setting("KNOWN_HOSTS"))]),
                group: None,
                notes: String::new(),
                incomplete: vec![],
                tags: vec![],
                favorite: false,
                options: Default::default(),
            })
            .unwrap();
        let manager = ConnectionManager::new(
            Arc::new(Mutex::new(vault)),
            Handle::current(),
            dir.path().to_owned(),
            Arc::new(NoPrompts),
            fast_reconnect(),
        );
        let line = Arc::default();
        let ssh = open_for_line(&manager, connection.id, Uuid::from_u128(1), (SIZE, 100), &line, WAIT).await;
        let line = line.lock().unwrap().expect("the terminal announced no line");
        assert!(manager.line_windows(line), "the server is not Windows");
        Self {
            dir,
            manager,
            id: connection.id,
            line,
            ssh,
        }
    }

    async fn run(&self, script: &str) -> (CommandEnd, String, String) {
        let (_cancel, stopped) = tokio::sync::watch::channel(false);
        let spec = ExecSpec {
            connection: self.id,
            route: self.ssh.shell().expect("no SSH route").route,
            mode: Mode::NonInteractive,
            script: String::new(),
            stdin_tail: None,
            timeout: Some(WAIT),
            stdout_limit: 4096,
            stderr_limit: 4096,
            follow: false,
            stopped,
        };
        let done = self.manager.exec_native(spec, script.to_owned().into(), &mut false, None).await.unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap().trim_end().to_owned();
        (done.end, text(done.stdout), text(done.stderr))
    }

    async fn says(&self, script: &str) -> String {
        let (end, stdout, stderr) = self.run(script).await;
        assert_eq!(end, CommandEnd::Exited(Some(0)), "{stderr}");
        stdout
    }

    fn start(&self, direction: Direction, local: &Path, remote: &str, overwrite: bool) -> (RunningTransfer, Events) {
        let (tx, events) = tokio::sync::mpsc::unbounded_channel();
        let request = TransferRequest {
            id: random_uuid().unwrap(),
            connection: self.id,
            direction,
            local: local.to_owned(),
            remote: remote.to_owned(),
            overwrite,
            route: None,
            expect: None,
        };
        let send = Box::new(move |event| drop(tx.send(event)));
        (self.manager.start_transfer(request, Mode::Interactive, send), events)
    }

    async fn transfer(&self, direction: Direction, local: &Path, remote: &str, overwrite: bool) -> Result<(), String> {
        let (_running, mut events) = self.start(direction, local, remote, overwrite);
        finished(&mut events).await.1
    }

    async fn resumes(&self, cut: &Cut, direction: Direction, local: &Path, remote: &str) {
        let (running, mut events) = self.start(direction, local, remote, false);
        let half = async {
            while running.progress().total == 0 || running.progress().moved < running.progress().total / 3 {
                sleep(Duration::from_millis(1)).await;
            }
        };
        timeout(WAIT, half).await.expect("the transfer did not get to a third");
        cut.cut.send(()).unwrap();
        let (offsets, result) = finished(&mut events).await;
        result.unwrap();
        println!("{direction:?} went on from {offsets:?} of {}", running.progress().total);
        assert!(matches!(offsets[..], [0, again] if again > 0), "{offsets:?}");
    }

    async fn resume_both_ways(&self, cut: &Cut, dir: &str) {
        let data: Vec<u8> = (0..48usize << 20).map(|i| (i % 251) as u8).collect();
        let (from, back) = (self.dir.path().join("from"), self.dir.path().join("back"));
        std::fs::write(&from, &data).unwrap();
        for name in ["plain.bin", "中文 [1] it's $x `n.bin"] {
            let remote = format!("{dir}/{name}");
            self.resumes(cut, Direction::Upload, &from, &remote).await;
            self.resumes(cut, Direction::Download, &back, &remote).await;
            assert_eq!(sum(&std::fs::read(&back).unwrap()), sum(&data));
            std::fs::remove_file(&back).unwrap();
        }
    }

    async fn a_pause_ends_the_hash(&self, dir: &str) {
        const SIZE: u64 = 64 << 30;
        let (from, remote) = (self.dir.path().join("sparse"), format!("{dir}/sparse"));
        std::fs::File::create(&from).unwrap().set_len(SIZE).unwrap();
        let part = ps_quote(&shown_path(&format!("{remote}.rokan-part")));
        let part = part.as_str();
        self.says(&format!(
            "[IO.File]::Create({part}).Dispose()\nfsutil sparse setflag {part} | Out-Null\n$f = [IO.File]::OpenWrite({part}); $f.SetLength({SIZE}); $f.Dispose()"
        ))
        .await;
        let alone = format!("try {{ [IO.File]::Open({part}, 'Open', 'Read', 'None').Dispose(); 'free' }} catch {{ 'held' }}");
        assert_eq!(self.says(&alone).await, "free");
        let (running, _events) = self.start(Direction::Upload, &from, &remote, false);
        let until = async |state: &str| {
            let asked = Instant::now();
            while self.says(&alone).await != state {
                assert!(asked.elapsed() < Duration::from_secs(15), "the part never was {state}");
            }
            asked.elapsed()
        };
        until("held").await;
        sleep(Duration::from_secs(1)).await;
        assert_eq!(self.says(&alone).await, "held", "the hash was over too soon to tell");
        running.pause().await;
        println!("the hash ended within {:?} of the pause", until("free").await);
    }

    async fn round_trip(&self, dir: &str) {
        let sftp = self.manager.sftp(self.id, Mode::Interactive).await.unwrap();
        let (small, large) = (self.dir.path().join("small"), self.dir.path().join("large"));
        let remote = format!("{dir}/中文 文件.bin");
        for (round, data) in [b"first".as_slice(), b"second, longer"].into_iter().enumerate() {
            std::fs::write(&small, data).unwrap();
            self.transfer(Direction::Upload, &small, &remote, round > 0).await.unwrap();
            assert_eq!(sftp.read_all(&remote, 100).await.unwrap(), data);
        }
        let data: Vec<u8> = (0..32usize << 20).map(|i| (i % 251) as u8).collect();
        std::fs::write(&large, &data).unwrap();
        let remote = format!("{dir}/large.bin");
        let (running, mut events) = self.start(Direction::Upload, &large, &remote, false);
        let moving = async {
            while running.progress().moved == 0 {
                tokio::select! {
                    (_, ended) = finished(&mut events) => panic!("the upload ended before anything moved: {ended:?}"),
                    () = sleep(Duration::from_millis(5)) => {}
                }
            }
        };
        timeout(WAIT, moving).await.expect("the upload did not begin");
        running.stop().await;
        assert!(sftp.lstat(&remote).await.is_err(), "the upload was over before it was stopped");
        self.transfer(Direction::Upload, &large, &remote, false).await.unwrap();
        let back = self.dir.path().join("back");
        self.transfer(Direction::Download, &back, &remote, false).await.unwrap();
        assert_eq!(sum(&std::fs::read(back).unwrap()), sum(&data));
        let mut names: Vec<_> = sftp.list(dir, 10).await.unwrap().into_iter().map(|entry| entry.name).collect();
        names.sort();
        assert_eq!(names, ["large.bin", "中文 文件.bin"]);
    }

    async fn agent_run(&self, sum: Option<[u8; 32]>) -> AgentRun {
        let probe = self.manager.agent_probe(self.line).await.unwrap();
        assert_eq!((probe.sum, probe.foreign), (sum, false));
        probe.run
    }

    async fn agent_rounds(&self, agent: Vec<u8>) {
        let digest = sum(&agent);
        let mut other = agent.clone();
        other.extend_from_slice(b"another build");
        let other_digest = sum(&other);
        self.manager.agent_install(self.line, agent, None).await.expect("install");
        assert!(matches!(self.agent_run(Some(digest)).await, AgentRun::Running { .. }));

        let collector = self.manager.collector(self.line).await.unwrap();
        assert_eq!(collector.source(), Source::Agent);
        let reading = collector.sample().await.unwrap();
        assert!(reading.cpu.unwrap().all.total > 0 && reading.memory.unwrap().total > 0);
        assert!(collector.info().await.unwrap().os.starts_with("Windows"));
        assert!(collector.disks().await.unwrap().unwrap().iter().any(|disk| disk.total > 0));
        let listing = collector.processes().await.unwrap();
        assert!(listing.processes.iter().any(|process| process.name.eq_ignore_ascii_case("sshd.exe")));
        let request = ManageRequest::ServiceList { scope: Scope::System };
        let bytes = self.manager.manage(self.line, request, None).await.unwrap();
        let ManageReply::<Vec<Service>>::Data { data: services, .. } = ManageReply::decode(&bytes).unwrap() else {
            panic!("no list of services");
        };
        assert!(
            services
                .iter()
                .any(|service| service.unit.eq_ignore_ascii_case("sshd") && service.sub == "running")
        );
        let services = self.manager.services(self.id, Mode::Unattended).await.unwrap();
        assert!(services.iter().any(|service| service.unit == "rokan-agent" && service.sub == "running"));

        let settings = self.manager.desktop_settings(self.line).await.unwrap();
        println!("desktop settings: {settings:?}");
        match self.manager.desktop(self.line).await.unwrap().picture(0, "").await.unwrap() {
            Preview::Picture(shot) => println!("desktop: {shot:?}, {} monitors, {} bytes", shot.monitors.len(), shot.jpeg.len()),
            Preview::None(reason) => println!("desktop: none, {reason:?}"),
            Preview::Same => panic!("the same as no picture"),
        }

        self.manager.agent_upgrade(self.line, other).await.expect("upgrade");
        assert!(matches!(self.agent_run(Some(other_digest)).await, AgentRun::Running { .. }));
        self.says("Stop-Service -Name rokan-agent").await;
        assert_eq!(self.agent_run(Some(other_digest)).await, AgentRun::Stopped);
    }
}

type Events = tokio::sync::mpsc::UnboundedReceiver<TransferEvent>;

async fn finished(events: &mut Events) -> (Vec<u64>, Result<(), String>) {
    let mut offsets = Vec::new();
    let ended = async {
        loop {
            match events.recv().await.expect("the transfer never ended") {
                TransferEvent::Started { offset, .. } => offsets.push(offset),
                TransferEvent::Finished(result) => return result.map_err(|error| format!("{error:?}")),
                _ => {}
            }
        }
    };
    let result = timeout(WAIT, ended).await.expect("the transfer took too long");
    (offsets, result)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/win-app-tests.sh"]
async fn the_greeting_and_shell_are_recognized() {
    let windows = Windows::connect().await;
    assert_eq!(windows.says("$env:OS; $PSVersionTable.PSVersion.Major").await, "Windows_NT\r\n5");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/win-app-tests.sh"]
async fn scripts_keep_exit_codes_text_and_errors() {
    let windows = Windows::connect().await;
    for (script, code) in [("'before'\nexit 0", 0), ("'before'\nexit 7", 7), ("'before'\ncmd /c 'exit 5'", 5)] {
        let (end, stdout, _) = windows.run(script).await;
        assert_eq!((end, stdout.as_str()), (CommandEnd::Exited(Some(code)), "before"), "{script}");
    }
    let (end, _, stderr) = windows.run("throw '出错了'").await;
    assert_eq!(end, CommandEnd::Exited(Some(1)));
    assert!(stderr.contains("出错了"), "{stderr}");
    assert_eq!(windows.says("$x = '中文 路径 ✓'\nif ($x) {\n  $x\n}\n\n$x.Length").await, "中文 路径 ✓\r\n7");
    assert_eq!(windows.says(&format!("'{}'.Length", "x".repeat(60_000))).await, "60000");
    let secret = r#"it's "a" `b` $c %d% 密"#;
    assert_eq!(windows.says(&format!("[Console]::Out.Write({})", ps_quote(secret).as_str())).await, secret);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/win-app-tests.sh"]
async fn the_probe_script_answers() {
    let windows = Windows::connect().await;
    let probe = windows.manager.agent_probe(windows.line).await.unwrap();
    let target = AgentTarget {
        system: AgentSystem::Windows,
        arch: AgentArch::X86_64,
    };
    assert_eq!((probe.target, probe.init, probe.root), (Some(target), true, RootAccess::Root));
    println!("agent: {:?}", probe.run);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/win-app-tests.sh"]
async fn drives_are_listed_at_the_root() {
    let windows = Windows::connect().await;
    let sftp = windows.manager.sftp(windows.id, Mode::Interactive).await.unwrap();
    let names: Vec<_> = sftp.list("/", 100).await.unwrap().into_iter().map(|entry| entry.name).collect();
    println!("the root lists {names:?}");
    assert!(names.contains(&"C:".to_owned()));
    for path in ["/C:", "/C:/"] {
        let inside: Vec<_> = sftp.list(path, 1000).await.unwrap().into_iter().map(|entry| entry.name).collect();
        assert!(inside.contains(&"Windows".to_owned()), "{path}: {inside:?}");
    }
    println!("realpath of /C:/ is {:?}", sftp.realpath("/C:/").await);
}

async fn in_a_folder<T: Future<Output = ()> + Send + 'static>(windows: Windows, test: impl FnOnce(Arc<Windows>, String) -> T) {
    let windows = Arc::new(windows);
    let sftp = windows.manager.sftp(windows.id, Mode::Interactive).await.unwrap();
    let home = sftp.realpath(".").await.unwrap();
    assert_eq!(windows_path(&home), Some(home.clone()), "the home is no drive path");
    let dir = format!("{home}/rokan-test-{}", random_uuid().unwrap());
    sftp.mkdir(&dir).await.unwrap();
    let tested = tokio::spawn(test(windows.clone(), dir.clone())).await;
    let sftp = windows.manager.sftp(windows.id, Mode::Interactive).await.unwrap();
    remove_tree(&sftp, &dir, true).await.unwrap();
    assert!(sftp.lstat(&dir).await.is_err());
    tested.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/win-app-tests.sh"]
async fn files_round_trip_through_drive_paths() {
    in_a_folder(Windows::connect().await, |windows, dir| async move { windows.round_trip(&dir).await }).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/win-app-tests.sh"]
async fn a_broken_transfer_goes_on_where_it_was() {
    let cut = Cut::start().await;
    let proxy = ProxyConfig {
        kind: ProxyKind::Http,
        host: "127.0.0.1".into(),
        port: cut.port,
        user: None,
    };
    in_a_folder(Windows::connect_through(Some(proxy)).await, |windows, dir| async move {
        windows.resume_both_ways(&cut, &dir).await
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/win-app-tests.sh"]
async fn a_pause_ends_the_hash_there() {
    in_a_folder(
        Windows::connect().await,
        |windows, dir| async move { windows.a_pause_ends_the_hash(&dir).await },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/win-app-tests.sh"]
async fn a_shell_without_integration_opens() {
    let windows = Windows::connect().await;
    let (tx, outbound) = outbound_channel(1024);
    let terminal = Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(|_| {}));
    let opening = windows
        .manager
        .open_terminal(windows.id, Uuid::from_u128(2), terminal.clone(), outbound, Box::new(|_| {}));
    let _ssh = timeout(WAIT, opening).await.unwrap().unwrap();
    assert!(terminal.line("echo rokan-live"));
    let echoed = async {
        while !rows(&terminal).iter().any(|row| row == "rokan-live") {
            sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(WAIT, echoed).await.expect("the shell printed nothing");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "installs and removes the agent; needs ROKAN_REAL_WIN_INSTALL=1 with scripts/win-app-tests.sh"]
async fn the_agent_installs_answers_updates_and_uninstalls() {
    let agent = std::fs::read(setting("AGENT")).expect("read the agent");
    let windows = Arc::new(Windows::connect().await);
    assert_eq!(windows.says(LEFT).await, NOTHING, "the agent is on this machine already, nothing was changed");
    let testing = windows.clone();
    let tested = tokio::spawn(async move { testing.agent_rounds(agent).await }).await;
    let removed = windows.manager.agent_uninstall(windows.line, None).await;
    let left = windows.says(LEFT).await;
    tested.unwrap();
    removed.expect("uninstall");
    assert_eq!(left, NOTHING);
    assert_eq!(windows.agent_run(None).await, AgentRun::Absent);
}
