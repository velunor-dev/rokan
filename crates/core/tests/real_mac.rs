//! Opt-in destructive round trip for a dedicated Mac account. Uninstall removes the whole agent directory.
//! A second manager forces a fresh SSH transport. The kept-session list exposes no process names, so
//! compare the shell's process group with its PTY foreground group and read its name from the agent.
//! ManageSnapshot lives in rokan-app. Its Mac flag comes from the same probe used here with both manage requests.

mod common;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{NoPrompts, fast_reconnect, open_for_line, rows, sum};
use rokan_collect::manage::{CronList, CronSource, LogFile, ManageReply, ManageRequest};
use rokan_core::connections::{AuthRef, ConnectionDraft, ConnectionOptions};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{
    AgentArch, AgentRun, AgentSystem, Collector, CommandEnd, ConnectionManager, ExecSpec, Keeping, Line, Mode, Open, RootAccess, SessionEvent, Signal,
    Signalled, Source, SshTerminal, StreamEvent,
};
use rokan_core::vault::open::{OpenOutcome, Vault, random_uuid};
use rokan_term::palette::Palette;
use rokan_term::session::{TermSize, Terminal, outbound_channel};
use serde::de::DeserializeOwned;
use tokio::runtime::Handle;
use tokio::time::{sleep, timeout};
use uuid::Uuid;
use zeroize::Zeroizing;

const WAIT: Duration = Duration::from_secs(30);
const SIZE: TermSize = TermSize {
    cols: 100,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};

fn setting(name: &str) -> String {
    let key = format!("ROKAN_REAL_MAC_{name}");
    std::env::var(&key)
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| panic!("step 1: missing {key}"))
}

fn profile(dir: &Path) -> (Arc<Mutex<Vault>>, Uuid) {
    let data = DataDir::open(dir).expect("step 1: temporary data directory");
    let OpenOutcome::Ready(vault) = Vault::open(data, Arc::new(MemoryKeyStore::new())).expect("step 1: temporary vault") else {
        panic!("step 1: temporary vault not ready");
    };
    let key = Zeroizing::new(std::fs::read_to_string(setting("KEY")).expect("step 1: read ROKAN_REAL_MAC_KEY"));
    let key = vault.import_private_key("real-mac", &key, None).expect("step 1: import unencrypted SSH key");
    let known = std::fs::canonicalize(setting("KNOWN_HOSTS")).expect("step 1: locate known_hosts");
    let connection = vault
        .create_connection(ConnectionDraft {
            name: "real-mac".into(),
            host: setting("HOST"),
            port: 22,
            user: setting("USER"),
            auth: vec![AuthRef::Key(key.id)],
            jump: vec![],
            proxy: None,
            known_hosts: Some(vec![known]),
            group: None,
            notes: String::new(),
            incomplete: vec![],
            tags: vec![],
            favorite: false,
            options: ConnectionOptions {
                keep: true,
                ..Default::default()
            },
        })
        .expect("step 1: create SSH profile");
    (Arc::new(Mutex::new(vault)), connection.id)
}

struct Mac {
    manager: Arc<ConnectionManager>,
    id: Uuid,
    line: Line,
    ssh: SshTerminal,
}

impl Mac {
    async fn connect(step: u8, vault: &Arc<Mutex<Vault>>, home: &Path, id: Uuid) -> Self {
        let manager = ConnectionManager::new(vault.clone(), Handle::current(), home.to_owned(), Arc::new(NoPrompts), fast_reconnect());
        tokio::spawn(async move {
            let line = Arc::default();
            let ssh = open_for_line(&manager, id, Uuid::from_u128(1), (SIZE, 100), &line, WAIT).await;
            let line = line.lock().unwrap().expect("SSH terminal did not announce a line");
            Self { manager, id, line, ssh }
        })
        .await
        .unwrap_or_else(|error| panic!("step {step}: open SSH terminal: {error}"))
    }

    async fn check(&self, step: u8, what: &str, script: &str) -> String {
        let (_cancel, stopped) = tokio::sync::watch::channel(false);
        let result = self
            .manager
            .exec(ExecSpec {
                connection: self.id,
                route: self.ssh.shell().unwrap_or_else(|| panic!("step {step}: no SSH route")).route,
                mode: Mode::NonInteractive,
                script: script.into(),
                stdin_tail: None,
                timeout: Some(WAIT),
                stdout_limit: 4096,
                stderr_limit: 4096,
                follow: false,
                stopped,
            })
            .await
            .unwrap_or_else(|error| panic!("step {step}: {what}: {error:?}"));
        assert_eq!(result.end, CommandEnd::Exited(Some(0)), "step {step}: {what}");
        assert!(!result.stdout_truncated, "step {step}: truncated {what}");
        String::from_utf8(result.stdout).unwrap_or_else(|error| panic!("step {step}: {what}: {error}"))
    }

    async fn collector(&self, step: u8) -> Collector {
        let collector = self
            .manager
            .collector(self.line)
            .await
            .unwrap_or_else(|e| panic!("step {step}: collector: {e:?}"));
        assert_eq!(collector.source(), Source::Agent, "step {step}: agent unavailable");
        assert_eq!(collector.agent_protocol(), Some(rokan_collect::PROTOCOL), "step {step}: wrong agent protocol");
        collector
    }

    async fn readings(&self) {
        let collector = self.collector(4).await;
        let reading = collector.sample().await.expect("step 4: sample");
        let cpu = reading.cpu.expect("step 4: missing CPU").all.total;
        let memory = reading.memory.expect("step 4: missing memory").total;
        let disks = collector.disks().await.expect("step 4: disks").expect("step 4: missing disks");
        assert!(
            cpu > 0 && memory > 0 && disks.iter().any(|d| d.total > 0),
            "step 4: empty CPU, memory or disk reading"
        );

        let script = r#"/bin/sleep 60 & child=$!
printf '\nrokan-sleep %s %s\n' "$$" "$child"
wait "$child"
test "$?" -eq 143"#;
        let route = self.ssh.shell().expect("step 4: no SSH route").route;
        let mut command = self
            .manager
            .stream_command(self.id, route, script.into(), None)
            .await
            .expect("step 4: start sleep");
        let mut output = Vec::new();
        let (parent, pid) = loop {
            match command.events().recv().await {
                Some(StreamEvent::Stdout(bytes)) => output.extend_from_slice(&bytes),
                Some(StreamEvent::Stderr(_)) => continue,
                _ => panic!("step 4: sleep ended before reporting its PID"),
            }
            assert!(output.len() <= 4096, "step 4: missing sleep marker");
            if let Some(line) = String::from_utf8_lossy(&output)
                .split_terminator('\n')
                .find_map(|s| s.strip_prefix("rokan-sleep "))
                && output.ends_with(b"\n")
            {
                let (parent, pid) = line.split_once(' ').expect("step 4: malformed sleep marker");
                break (
                    parent.parse::<u32>().expect("step 4: invalid parent PID"),
                    pid.parse::<u32>().expect("step 4: invalid sleep PID"),
                );
            }
        };
        let listing = loop {
            let listing = collector.processes().await.expect("step 4: processes");
            if listing.processes.iter().any(|p| p.pid == pid && p.parent == parent && p.name == "sleep") {
                break listing;
            }
            sleep(Duration::from_millis(50)).await;
        };
        assert!(
            listing.processes.iter().any(|p| p.pid == 1 && p.name == "launchd"),
            "step 4: missing PID 1 launchd"
        );
        let target = listing.target(pid).expect("step 4: missing process identity");
        let sent = collector.signal(&target, Signal::Term).await.expect("step 4: SIGTERM");
        assert_eq!(sent, Signalled::Sent, "step 4: SIGTERM rejected");
        loop {
            match command.events().recv().await {
                Some(StreamEvent::Exit(Some(0))) => break,
                Some(StreamEvent::Stdout(_) | StreamEvent::Stderr(_)) => {}
                other => panic!("step 4: wait did not confirm SIGTERM: {other:?}"),
            }
        }
        println!(
            "step 4 ok: cpu={cpu} memory={memory} disks={} processes={} sleep={pid} terminated",
            disks.len(),
            listing.processes.len()
        );
    }

    async fn kept(&self, session: Uuid, open: Open) -> (SshTerminal, Arc<Terminal>) {
        let (tx, outbound) = outbound_channel(4096);
        let term = Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(|_| {}));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let events = Box::new(move |event| {
            if let SessionEvent::Keeping(state) = event {
                let _ = tx.send(state);
            }
        });
        let ssh = self
            .manager
            .open_kept_terminal(self.id, session, open, term.clone(), outbound, events)
            .await
            .unwrap_or_else(|e| panic!("step 5: {open:?} kept terminal: {e:?}"));
        assert_eq!(rx.try_recv(), Ok(Keeping::On), "step 5: {open:?} fell back to a plain shell");
        (ssh, term)
    }

    async fn resume(&self, session: Uuid, pid: u32) {
        loop {
            let list = self
                .manager
                .kept_of(self.id)
                .await
                .expect("step 5: session list")
                .expect("step 5: keep is disabled");
            let kept = list.iter().find(|k| k.session == session).expect("step 5: session lost on disconnect");
            if kept.attached == 0 {
                break;
            }
            sleep(Duration::from_millis(100)).await;
        }
        let (ssh, term) = self.kept(session, Open::Attach).await;
        assert_eq!(marker(&term, "rokan-keep-").await, pid, "step 5: replayed a different shell");
        assert!(term.line("echo rokan-live-$$"), "step 5: write after attach");
        assert_eq!(marker(&term, "rokan-live-").await, pid, "step 5: shell changed on reattach");
        let script = format!("/bin/ps -p {pid} -o pgid= -o tpgid=");
        let groups = self.check(5, "read PTY foreground group", &script).await;
        let mut fields = groups.lines().last().unwrap_or_default().split_whitespace();
        let pgid = fields.next().and_then(|s| s.parse::<u32>().ok()).expect("step 5: missing process group");
        assert!(
            pgid > 1 && fields.next().and_then(|s| s.parse().ok()) == Some(pgid),
            "step 5: shell is not in foreground"
        );
        let listing = self.collector(5).await.processes().await.expect("step 5: foreground process list");
        let shell = listing
            .processes
            .iter()
            .find(|p| p.pid == pid && !p.name.is_empty())
            .expect("step 5: missing foreground name");
        drop(ssh);
        self.manager.end_kept(self.line, session).await.expect("step 5: end test session");
        println!("step 5 ok: reattached rokan-keep-{pid} foreground={}", shell.name);
    }

    async fn manage<T: DeserializeOwned>(&self, request: ManageRequest) -> T {
        let bytes = self
            .manager
            .manage(self.line, request.clone(), None)
            .await
            .unwrap_or_else(|e| panic!("step 6: {request:?}: {e:?}"));
        match ManageReply::decode(&bytes).expect("step 6: decode management reply") {
            ManageReply::Data { data, .. } => data,
            ManageReply::Error(error) => panic!("step 6: {request:?}: {error:?}"),
        }
    }
}

async fn marker(term: &Terminal, prefix: &str) -> u32 {
    loop {
        if let Some(pid) = rows(term).iter().find_map(|s| s.trim().strip_prefix(prefix)?.parse::<u32>().ok()) {
            return pid;
        }
        sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a dedicated Mac account and ROKAN_REAL_MAC_*"]
async fn real_mac() {
    let dir = tempfile::tempdir().expect("step 1: temporary directory");
    let (vault, id) = profile(dir.path());
    let agent = std::fs::read(setting("AGENT")).expect("step 1: read ROKAN_REAL_MAC_AGENT");
    let digest = sum(&agent);
    let mac = Mac::connect(1, &vault, dir.path(), id).await;
    let before = mac.manager.agent_probe(mac.line).await.expect("step 1: probe");
    let target = before.target.expect("step 1: unsupported target");
    assert_eq!(target.system, AgentSystem::Mac, "step 1: expected Darwin");
    let arch = mac.check(1, "uname -m", "uname -m").await;
    let arch = match arch.lines().last() {
        Some("arm64" | "aarch64") => AgentArch::Aarch64,
        Some("x86_64") => AgentArch::X86_64,
        _ => panic!("step 1: unknown Mac architecture"),
    };
    assert_eq!(target.arch, arch, "step 1: architecture mismatch");
    assert!(before.sum.is_none(), "step 1: refusing to overwrite an existing agent");
    mac.check(
        1,
        "refusing to remove existing agent data",
        r#"test ! -e "$HOME/.local/share/rokan-agent" && test ! -e /opt/rokan-agent && test ! -e /Library/LaunchDaemons/dev.rokan.agent.plist"#,
    )
    .await;
    println!("step 1 ok: darwin {arch:?}");

    assert!(matches!(before.root, RootAccess::Root | RootAccess::Sudo));
    mac.manager.agent_install(mac.line, agent, None).await.expect("step 2: install agent");
    mac.check(2, "launchd service", "launchctl print system/dev.rokan.agent").await;
    let probe = mac.manager.agent_probe(mac.line).await.expect("step 3: probe after install");
    assert_eq!(probe.target, Some(target), "step 3: host changed");
    assert_eq!(probe.sum, Some(digest), "step 3: installed binary mismatch");
    assert!(matches!(probe.run, AgentRun::Running { .. }), "step 3: agent not running");
    timeout(WAIT, mac.readings()).await.expect("step 4: timed out collecting or waiting for sleep");
    let session = random_uuid().expect("step 5: session UUID");
    let (ssh, term) = timeout(WAIT, mac.kept(session, Open::New)).await.expect("step 5: open timed out");
    assert!(term.line("echo rokan-keep-$$"), "step 5: write marker");
    let pid = timeout(WAIT, marker(&term, "rokan-keep-")).await.expect("step 5: missing shell PID");
    drop((ssh, term, mac));
    let mac = Mac::connect(5, &vault, dir.path(), id).await;
    timeout(WAIT, mac.resume(session, pid)).await.expect("step 5: detach or reattach timed out");

    let probe = mac.manager.agent_probe(mac.line).await.expect("step 6: management host probe");
    let system = probe.target.expect("step 6: unknown system").system;
    assert_eq!(system, AgentSystem::Mac, "step 6: management host is not a Mac");
    let cron: CronList = mac.manage(ManageRequest::CronList).await;
    let user = cron.groups.iter().find(|g| g.source == CronSource::User).expect("step 6: missing user crontab");
    assert!(user.error.is_none(), "step 6: user crontab: {:?}", user.error);
    assert!(cron.timers.is_empty(), "step 6: unexpected systemd timers");
    let logs: Vec<LogFile> = mac.manage(ManageRequest::LogList).await;
    println!("step 6 ok: system={system:?} user jobs={} /var/log files={}", user.entries.len(), logs.len());

    mac.manager.agent_uninstall(mac.line, None).await.expect("step 7: uninstall agent");
    let after = mac.manager.agent_probe(mac.line).await.expect("step 7: probe after uninstall");
    assert_eq!(after.target, Some(target), "step 7: host changed");
    assert_eq!(after.run, AgentRun::Absent);
    mac.check(
        7,
        "agent leftovers",
        r#"test ! -e /opt/rokan-agent && test ! -e /Library/LaunchDaemons/dev.rokan.agent.plist && test ! -e "$HOME/.local/share/rokan-agent""#,
    )
    .await;
}
