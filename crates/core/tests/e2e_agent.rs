//! Lifecycle tests share one disposable systemd host. The panel uses the ordinary sshd fixture.

#[path = "e2e_agent/arch.rs"]
mod arch;
mod common;
#[path = "e2e_agent/issue.rs"]
mod issue;
#[path = "e2e_agent/nginx_repo.rs"]
mod nginx_repo;
#[path = "e2e_agent/panel.rs"]
mod panel;
#[path = "e2e_agent/route.rs"]
mod route;
#[path = "e2e_agent/security.rs"]
mod security;
#[path = "e2e_agent/sites.rs"]
mod sites;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{NoPrompts, artefact, open_for_line, sum};
use rokan_agent::{CAPACITY, Ring, STEP};
use rokan_collect::{Point, Summary};
use rokan_core::connections::{AuthRef, ConnectionDraft, ConnectionOptions};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{
    AgentError, AgentFailure, AgentProbe, AgentRun, AgentTarget, Collector, ConnectionManager, Line, ManageFault, Open, Past, RootAccess, Settings, Source,
    SshTerminal,
};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh::Endpoint;
use rokan_ssh::transport::Timeouts;
use rokan_ssh_testkit::E2eEnv;
use rokan_term::palette::Palette;
use rokan_term::session::{TermSize, Terminal, outbound_channel};
use tokio::runtime::Handle;
use tokio::time::timeout;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(120);
const SIZE: TermSize = TermSize {
    cols: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};
const MEMORY_LIMIT_KB: u64 = 10_240;
use rokan_collect::manage::{ManageRequest, Scope};
use zeroize::Zeroizing;

const PROGRAM: &str = "/opt/rokan-agent/bin/rokan-agent";
const UNIT: &str = "/etc/systemd/system/rokan-agent.service";
const PASSWORD: &str = "fixture-only";

static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct Env {
    _data: tempfile::TempDir,
    _home: tempfile::TempDir,
    e2e: E2eEnv,
    user: &'static str,
    manager: Arc<ConnectionManager>,
    id: Uuid,
    line: Arc<Mutex<Option<Line>>>,
}

fn env(user: &'static str, systemd: bool) -> Env {
    let mut e2e = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    if systemd {
        e2e.port = std::env::var("ROKAN_E2E_SYSTEMD_PORT").unwrap().parse().unwrap();
        e2e.container = std::env::var("ROKAN_E2E_SYSTEMD_CONTAINER").unwrap();
        e2e.host_key = ssh_key::PublicKey::from_openssh(&std::env::var("ROKAN_E2E_SYSTEMD_HOST_KEY").unwrap()).unwrap();
    }
    let data = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(data.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
        panic!("fresh vault not ready");
    };
    let key = vault.import_private_key("e2e", &std::fs::read_to_string(&e2e.user_key).unwrap(), None).unwrap();
    let id = vault
        .create_connection(ConnectionDraft {
            name: user.to_owned(),
            host: e2e.host.clone(),
            port: e2e.port,
            user: user.to_owned(),
            auth: vec![AuthRef::Key(key.id)],
            jump: vec![],
            proxy: None,
            known_hosts: None,
            group: None,
            notes: String::new(),
            incomplete: vec![],
            tags: vec![],
            favorite: false,
            options: ConnectionOptions {
                keep: systemd,
                ..Default::default()
            },
        })
        .unwrap()
        .id;
    let endpoint = Endpoint {
        host: Endpoint::parse_host(&e2e.host).unwrap(),
        port: e2e.port,
    };
    vault.trust_host_key_if_unknown(&endpoint, &e2e.host_key).unwrap();
    let settings = Settings {
        timeouts: Timeouts {
            idle: Duration::from_secs(2),
            ..Timeouts::default()
        },
        ..Settings::default()
    };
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
        e2e,
        user,
        manager,
        id,
        line: Arc::default(),
    }
}

impl Env {
    async fn terminal(&self, session: u128) -> SshTerminal {
        open_for_line(&self.manager, self.id, Uuid::from_u128(session), (SIZE, 1000), &self.line, WAIT).await
    }

    fn line(&self) -> Line {
        self.line.lock().unwrap().expect("no terminal announced its line")
    }

    async fn collector(&self) -> Collector {
        timeout(WAIT, self.manager.collector(self.line())).await.unwrap().unwrap()
    }

    async fn probe(&self) -> AgentProbe {
        timeout(WAIT, self.manager.agent_probe(self.line())).await.unwrap().unwrap()
    }

    fn docker(&self, user: &str, script: &str, stdin: &[u8]) -> String {
        common::docker(&self.e2e.container, user, script, stdin)
    }

    fn root(&self, script: &str) -> String {
        self.docker("root", script, b"")
    }

    fn crontab(&self) -> String {
        self.docker(self.user, "crontab -l", b"")
    }

    fn clock(&self) -> u64 {
        self.root("date +%s").trim().parse().unwrap()
    }

    fn target(&self) -> AgentTarget {
        common::container_target(&self.e2e.container)
    }

    fn clean(&self) {
        self.root(&format!(
            "systemctl disable --now rokan-agent 2>/dev/null || :; rm -rf /opt/rokan-agent {UNIT}; systemctl daemon-reload"
        ));
    }

    fn password(&self) -> Option<Zeroizing<String>> {
        (self.user == "withpass").then(|| Zeroizing::new(PASSWORD.into()))
    }

    async fn install(&self, binary: Vec<u8>) {
        timeout(WAIT, self.manager.agent_install(self.line(), binary, self.password()))
            .await
            .unwrap()
            .unwrap();
    }

    async fn uninstall(&self) {
        self.manager.agent_uninstall(self.line(), self.password()).await.unwrap();
    }

    async fn sampling(&self) {
        let collector = self.collector().await;
        assert_eq!(collector.source(), Source::Agent);
        assert!(collector.sample().await.unwrap().cpu.is_some());
    }
}

async fn fresh(user: &'static str) -> (Env, SshTerminal) {
    let env = env(user, true);
    env.clean();
    let terminal = env.terminal(1).await;
    (env, terminal)
}

async fn past(collector: &Collector) -> Past {
    timeout(WAIT, collector.past(0))
        .await
        .unwrap()
        .unwrap()
        .expect("no history from an agent source")
}

fn failed<T: std::fmt::Debug>(result: Result<T, AgentError>) -> AgentFailure {
    match result {
        Err(AgentError::Failed(failure)) => failure,
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn install_as_root_nopass_and_withpass() {
    let _turn = TURN.lock().await;
    for (user, access) in [("root", RootAccess::Root), ("nopass", RootAccess::Sudo), ("withpass", RootAccess::Password)] {
        let (env, _terminal) = fresh(user).await;
        let probe = env.probe().await;
        assert_eq!(probe.run, AgentRun::Absent);
        assert!(probe.init);
        assert_eq!(probe.root, access);
        let binary = artefact(env.target());
        let digest = sum(&binary);
        env.install(binary).await;
        env.root("systemctl is-active --quiet rokan-agent && systemctl is-enabled --quiet rokan-agent");
        if user != "root" {
            env.root(&format!("grep -Fx \"$(id -u {user}) {user} admin\" /opt/rokan-agent/users"));
        }
        assert_eq!(env.probe().await.sum, Some(digest));
        env.sampling().await;
        env.uninstall().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn account_of_a_directory_service_is_admitted() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("directory").await;
    env.root("! grep -q '^directory:' /etc/passwd");
    env.install(artefact(env.target())).await;
    env.root("grep -Fx '20001 directory admin' /opt/rokan-agent/users");
    assert!(matches!(env.probe().await.run, AgentRun::Running { .. }));
    env.sampling().await;
    env.root("echo '20001 former admin' > /opt/rokan-agent/users");
    assert_eq!(env.probe().await.run, AgentRun::Denied);
    env.uninstall().await;
}

async fn refused(user: &'static str, password: Option<&str>, reason: AgentFailure) {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh(user).await;
    if user == "ttyuser" {
        assert_eq!(env.probe().await.root, RootAccess::Password);
        assert!(password.is_some());
    }
    let attempt = env
        .manager
        .agent_install(env.line(), artefact(env.target()), password.map(|p| Zeroizing::new(p.into())))
        .await;
    assert_eq!(failed(attempt), reason);
    env.root(&format!("test ! -e /opt/rokan-agent && test ! -e {UNIT}"));
    env.docker(user, "test -z \"$(find \"$HOME\" -name '.rokan-agent.new.*')\"", b"");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn install_without_sudo_reports_root() {
    refused("plain", None, AgentFailure::Root).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn install_reports_wrong_password() {
    refused("withpass", Some("wrong"), AgentFailure::Password).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn install_reports_not_sudoer() {
    refused("plain", Some(PASSWORD), AgentFailure::Sudoer).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn install_reports_requiretty() {
    refused("ttyuser", Some(PASSWORD), AgentFailure::Tty).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn second_account_authorizes_without_replacing() {
    let _turn = TURN.lock().await;
    let (first, _one) = fresh("nopass").await;
    let binary = artefact(first.target());
    first.install(binary.clone()).await;
    let identity = || first.root("stat -c %i /opt/rokan-agent/bin/rokan-agent; systemctl show -p MainPID --value rokan-agent");
    let before = identity();
    let second = env("withpass", true);
    let _two = second.terminal(2).await;
    assert_eq!(second.probe().await.run, AgentRun::Denied);
    second.install(binary).await;
    assert_eq!(identity(), before);
    assert_eq!(second.probe().await.others, 1);
    assert_eq!(first.root("cat /opt/rokan-agent/users").lines().count(), 2);
    first.sampling().await;
    second.sampling().await;
    let plain = env("plain", true);
    let _three = plain.terminal(3).await;
    assert_eq!(
        plain
            .manager
            .manage(plain.line(), ManageRequest::ServiceList { scope: Scope::System }, None)
            .await,
        Err(ManageFault::Denied)
    );
    first.uninstall().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn installer_never_downgrades() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("nopass").await;
    let binary = artefact(env.target());
    env.install(binary.clone()).await;
    env.root(&format!("mv {PROGRAM} {PROGRAM}.real; printf '%s\\n' '#!/bin/sh' 'if [ \"$1\" = version ]; then echo 99.0.0; else exec {PROGRAM}.real \"$@\"; fi' > {PROGRAM}; chmod 755 {PROGRAM}"));
    let newer = env.probe().await;
    assert_eq!(newer.version.as_deref(), Some("99.0.0"));
    env.install(binary).await;
    assert_eq!(env.probe().await.sum, newer.sum);
    env.uninstall().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn foreign_unit_is_not_overwritten() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("nopass").await;
    env.root(&format!("echo foreign > {UNIT}"));
    assert_eq!(
        failed(env.manager.agent_install(env.line(), artefact(env.target()), None).await),
        AgentFailure::Foreign
    );
    assert_eq!(env.root(&format!("cat {UNIT}")), "foreign\n");
    env.clean();
}

async fn kept(env: &Env) -> SshTerminal {
    let session = Uuid::from_u128(42);
    let (tx, outbound) = outbound_channel(1024);
    let terminal = Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(|_| {}));
    let _kept = timeout(
        WAIT,
        env.manager.open_kept_terminal(env.id, session, Open::New, terminal, outbound, Box::new(|_| {})),
    )
    .await
    .unwrap()
    .unwrap();
    let before = env.manager.kept_of(env.id).await.unwrap().unwrap();
    assert!(before.iter().any(|k| k.session == session && k.attached == 1));
    _kept
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn upgrade_through_agent_needs_no_sudo() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("withpass").await;
    let binary = artefact(env.target());
    let mut old = binary.clone();
    let version = rokan_collect::AGENT_VERSION.as_bytes();
    for offset in binary.windows(version.len()).enumerate().filter_map(|(i, v)| (v == version).then_some(i)) {
        old[offset..offset + version.len()].copy_from_slice(b"0.0.1");
    }
    env.install(old).await;
    assert_eq!(env.probe().await.version.as_deref(), Some("0.0.1"));
    let _kept = kept(&env).await;
    let before = env.manager.kept_of(env.id).await.unwrap().unwrap();
    let digest = sum(&binary);
    env.manager.agent_upgrade(env.line(), binary).await.unwrap();
    assert_eq!(env.probe().await.sum, Some(digest));
    env.sampling().await;
    assert_eq!(env.manager.kept_of(env.id).await.unwrap().unwrap(), before);
    env.uninstall().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn uninstall_keeps_sessions_when_root_is_refused() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("withpass").await;
    env.install(artefact(env.target())).await;
    let _kept = kept(&env).await;
    let before = env.manager.kept_of(env.id).await.unwrap().unwrap();
    assert_eq!(
        failed(env.manager.agent_uninstall(env.line(), Some(Zeroizing::new("wrong".into()))).await),
        AgentFailure::Password
    );
    assert_eq!(env.manager.kept_of(env.id).await.unwrap().unwrap(), before);
    env.sampling().await;
    env.uninstall().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn shell_preflight_refusal_preserves_sessions() {
    let _turn = TURN.lock().await;
    let (owner, _one) = fresh("root").await;
    owner.install(artefact(owner.target())).await;
    let user = env("limited", true);
    let _two = user.terminal(2).await;
    let _kept = kept(&user).await;
    let before = user.manager.kept_of(user.id).await.unwrap().unwrap();
    assert!(user.manager.agent_uninstall(user.line(), None).await.is_err());
    assert_eq!(user.manager.kept_of(user.id).await.unwrap().unwrap(), before);
    owner.sampling().await;
    user.manager.end_kept(user.line(), Uuid::from_u128(42)).await.unwrap();
    owner.uninstall().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn upgrade_detects_a_program_that_exits_after_version() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("root").await;
    env.install(artefact(env.target())).await;
    let broken = b"#!/bin/sh\ncase $1 in version) echo 99.0.0;; run) touch /run/rokan-run-attempted; exit 1;; *) exit 1;; esac\n";
    assert_eq!(failed(env.manager.agent_upgrade(env.line(), broken.to_vec()).await), AgentFailure::Start);
    env.root("test -e /run/rokan-run-attempted");
    assert_eq!(env.probe().await.run, AgentRun::Stopped);
    env.clean();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn failed_replacement_starts_the_old_agent_again() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("root").await;
    env.install(artefact(env.target())).await;
    let mut build = artefact(env.target());
    for (tool, fails, reason) in [
        ("sync", "*rokan-agent.new", AgentFailure::Upload),
        ("mv", "*/bin/rokan-agent", AgentFailure::Start),
        ("mv", "*/rokan-agent.service", AgentFailure::Start),
        ("mv", "*/rokan-agent/users", AgentFailure::Start),
    ] {
        build.push(0);
        env.root(&format!(
            "printf '%s\\n' '#!/bin/sh' 'case \"$*\" in {fails}) exit 1 ;; esac' 'exec /usr/bin/{tool} \"$@\"' > /usr/sbin/{tool}; chmod 755 /usr/sbin/{tool}"
        ));
        let result = env.manager.agent_install(env.line(), build.clone(), None).await;
        let up = env.root(&format!(
            "rm /usr/sbin/{tool}; for i in $(seq 40); do {PROGRAM} status >/dev/null 2>&1 && echo up && break; sleep .05; done"
        ));
        assert_eq!((failed(result), up.trim()), (reason, "up"), "{tool} {fails}");
    }
    env.uninstall().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn refused_stop_leaves_the_service_and_agent_intact() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("root").await;
    env.install(artefact(env.target())).await;
    env.root(&format!("sed -i '/^\\[Unit\\]/a RefuseManualStop=yes' {UNIT}; systemctl daemon-reload"));
    let result = env.manager.agent_uninstall(env.line(), None).await;
    env.root(&format!(
        "test -f {PROGRAM} && test -f {UNIT} && sed -i '/^RefuseManualStop=/d' {UNIT} && systemctl daemon-reload"
    ));
    assert_eq!(failed(result), AgentFailure::Stop);
    env.sampling().await;
    env.uninstall().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn missing_unit_still_stops_service() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("root").await;
    env.install(artefact(env.target())).await;
    let pid = env.root("systemctl show -p MainPID --value rokan-agent");
    env.root(&format!("rm {UNIT}"));
    env.uninstall().await;
    env.root(&format!("! kill -0 {} 2>/dev/null", pid.trim()));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn uninstall_removes_everything() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("withpass").await;
    env.install(artefact(env.target())).await;
    let _kept = kept(&env).await;
    env.uninstall().await;
    env.root(&format!("test ! -e /opt/rokan-agent && test ! -e {UNIT} && test ! -e /home/withpass/.local/share/rokan-agent && test \"$(systemctl show -p LoadState --value rokan-agent)\" = not-found"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn agent_stays_small_after_a_full_day() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("nopass").await;
    env.install(artefact(env.target())).await;
    env.root("systemctl stop rokan-agent");
    let now = env.clock();
    let made = tempfile::tempdir().unwrap();
    let path = made.path().join("history");
    {
        let ring = Ring::open(&path, now).unwrap();
        let last = now - now % STEP;
        for slot in 0..CAPACITY {
            let summary = Summary {
                cpu: Some(250),
                memory: Some(500),
                swap: Some(0),
                load: Some(42),
                rx: Some(1000 + slot),
                tx: Some(2000),
                read: Some(3000),
                written: Some(4000),
            };
            ring.write(&Point {
                at: last - slot * STEP,
                summary,
            })
            .unwrap();
        }
    }
    env.docker("root", "cat > /opt/rokan-agent/data/history", &std::fs::read(&path).unwrap());
    env.root("systemctl start rokan-agent");
    env.install(artefact(env.target())).await;

    let collector = env.collector().await;
    assert_eq!(collector.source(), Source::Agent);
    let day = past(&collector).await;
    assert!(day.points.len() >= 8600, "{} points", day.points.len());
    assert_eq!(day.epoch, now);
    let status = env.root(&format!(
        "grep -E '^(VmHWM|VmRSS):' /proc/{}/status",
        env.root("systemctl show -p MainPID --value rokan-agent").trim()
    ));
    println!("rokan-agent after a full day of history:\n{status}");
    for line in status.lines() {
        let kb: u64 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
        assert!(kb <= MEMORY_LIMIT_KB, "{line}");
    }
    assert_eq!(status.lines().count(), 2, "{status}");
    env.uninstall().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn probe_does_not_execute_an_untrusted_program() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("root").await;
    env.root(&format!("install -d -o plain /opt/rokan-agent; mkdir /opt/rokan-agent/bin; printf '%s\\n' '#!/bin/sh' 'touch /run/rokan-untrusted' 'echo 0.1.0' > {PROGRAM}; chmod 755 {PROGRAM}"));
    let probe = env.manager.agent_probe(env.line()).await;
    env.root("test ! -e /run/rokan-untrusted");
    let probe = probe.unwrap();
    assert!(probe.foreign);
    assert_eq!(probe.run, AgentRun::Absent);
    assert!(env.manager.kept_of(env.id).await.unwrap().unwrap().is_empty());
    env.root("test ! -e /run/rokan-untrusted");
    env.clean();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn install_refuses_an_untrusted_directory() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("nopass").await;
    env.root("install -d -o plain /opt/rokan-agent");
    let result = env.manager.agent_install(env.line(), artefact(env.target()), None).await;
    assert_eq!(failed(result), AgentFailure::Foreign);
    env.root(&format!("test ! -e {PROGRAM} && test ! -e {UNIT}"));
    env.clean();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn uninstall_stops_if_sessions_cannot_be_inspected() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("nopass").await;
    env.install(artefact(env.target())).await;
    let _kept = kept(&env).await;
    env.root("chmod 000 /home/nopass/.local/share/rokan-agent/sessions");
    let result = env.manager.agent_uninstall(env.line(), None).await;
    env.root("chmod 700 /home/nopass/.local/share/rokan-agent/sessions");
    assert_eq!(failed(result), AgentFailure::Stop);
    env.sampling().await;
    assert!(!env.manager.kept_of(env.id).await.unwrap().unwrap().is_empty());
    env.uninstall().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn install_requires_an_init_system() {
    let _turn = TURN.lock().await;
    let env = env("root", false);
    let _terminal = env.terminal(1).await;
    let before = env.probe().await;
    assert!(!before.init);
    let result = env.manager.agent_install(env.line(), artefact(env.target()), None).await;
    assert_eq!(failed(result), AgentFailure::NoInit);
    assert_eq!(env.probe().await, before);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh with systemd"]
async fn install_respects_an_upgrade_in_progress() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("nopass").await;
    env.install(artefact(env.target())).await;
    env.root(&format!("echo busy > {PROGRAM}.new"));
    let result = env.manager.agent_install(env.line(), artefact(env.target()), None).await;
    assert_eq!(failed(result), AgentFailure::Upload);
    assert_eq!(env.root(&format!("cat {PROGRAM}.new")), "busy\n");
    env.root(&format!("touch -d '11 minutes ago' {PROGRAM}.new"));
    env.install(artefact(env.target())).await;
    env.root(&format!("test ! -e {PROGRAM}.new"));
    env.uninstall().await;
}
