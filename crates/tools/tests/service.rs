//! All remote commands are answered by the in-process server. SFTP stays in a temporary tree.

use std::fs;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use rokan_core::access::{AccessKey, DesktopTier, Scope, Tier};
use rokan_core::audit::{CallResult, CallRow};
use rokan_core::connections::{AuthRef, ConnectionDraft, SecretChange};
use rokan_core::datadir::DataDir;
use rokan_core::engine::{Engine, EngineError, Stage};
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::platform_secrets::{Platform, SecretDraft};
use rokan_core::ssh::{BoxFuture, ConnectionManager, Endpoint, HostKeyPrompt, KbdRequest, Settings, UserPrompts};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh_testkit::{ExecAnswers, Output, ServerConfig, SftpConfig, TestServer};
use rokan_tools::Tools;
use rokan_tools_proto::{
    ErrorCode::*,
    ToolError,
    ToolName::{self, *},
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::runtime::Handle;
use tokio::time::{sleep, timeout};
use uuid::Uuid;
use zeroize::Zeroizing;

struct NoPrompts;

impl UserPrompts for NoPrompts {
    fn confirm_new_host_key<'a>(&'a self, _: &'a HostKeyPrompt) -> BoxFuture<'a, bool> {
        panic!("unexpected host prompt")
    }

    fn password<'a>(&'a self, _: Uuid, _: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>> {
        panic!("unexpected password prompt")
    }

    fn keyboard_interactive<'a>(&'a self, _: Uuid, _: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>> {
        panic!("unexpected keyboard prompt")
    }

    fn banner(&self, _: Uuid, _: Uuid, _: &str) {}
}

struct Env {
    tools: Arc<Tools>,
    engine: Arc<Engine>,
    vault: Arc<Mutex<Vault>>,
    server: TestServer,
    answers: ExecAnswers,
    remote: TempDir,
    _local: TempDir,
    id: Uuid,
    key: AccessKey,
    secret: Zeroizing<String>,
    windows: bool,
}

fn draft(name: &str, port: u16) -> ConnectionDraft {
    ConnectionDraft {
        name: name.into(),
        host: "127.0.0.1".into(),
        port,
        user: "u".into(),
        auth: vec![AuthRef::Password],
        jump: vec![],
        proxy: None,
        known_hosts: None,
        group: None,
        notes: String::new(),
        incomplete: vec![],
        tags: vec![],
        favorite: false,
        options: Default::default(),
    }
}

async fn env() -> Env {
    fixture(true, true).await
}

async fn fixture(trusted: bool, password: bool) -> Env {
    with_gate(trusted, password, None, false).await
}

async fn with_gate(trusted: bool, password: bool, open_gate: Option<tokio::sync::watch::Receiver<bool>>, hold_exec: bool) -> Env {
    let config = ServerConfig {
        open_gate,
        hold_exec,
        ..Default::default()
    };
    serving(trusted, password, config).await
}

async fn windows() -> Env {
    serving(true, true, windows_server()).await
}

fn windows_server() -> ServerConfig {
    ServerConfig {
        server_id: Some("SSH-2.0-OpenSSH_for_Windows_9.5".into()),
        connect_command: Some(r#"cmd /c "C:\Program Files\Rokan Agent\rokan-agent.exe" connect"#.into()),
        ..Default::default()
    }
}

async fn serving(trusted: bool, password: bool, config: ServerConfig) -> Env {
    let local = tempfile::tempdir().unwrap();
    let remote = tempfile::tempdir().unwrap();
    let answers = ExecAnswers::new();
    let mut sftp = SftpConfig::new(remote.path().to_owned());
    sftp.proc = Some(remote.path().join("proc"));
    sftp.sys = Some(remote.path().join("sys"));
    sftp.mount = config.server_id.as_ref().map(|_| "/C:".into());
    let config = ServerConfig {
        sftp: Some(sftp),
        exec_answers: config.exec_home.is_none().then(|| answers.clone()),
        streamlocal_root: config.server_id.as_ref().map(|_| remote.path().to_owned()),
        ..config
    };
    let public = config.host_key.public_key().clone();
    let windows = config.server_id.is_some();
    let server = TestServer::start(config).await;
    let dir = DataDir::open(local.path()).unwrap();
    let OpenOutcome::Ready(v) = Vault::open(dir, Arc::new(MemoryKeyStore::new())).unwrap() else {
        panic!("vault not ready")
    };
    let change = if password {
        SecretChange::Set(Zeroizing::new(server.exec_password().unwrap().to_owned()))
    } else {
        SecretChange::Keep
    };
    let id = v
        .save_connection(None, draft("web", server.port()), None, change, SecretChange::Keep)
        .unwrap()
        .id;
    if trusted {
        v.trust_host_key_if_unknown(
            &Endpoint {
                host: "127.0.0.1".into(),
                port: server.port(),
            },
            &public,
        )
        .unwrap();
    }
    let (key, secret) = v
        .create_access_key("full", Tier::Full, DesktopTier::None, Scope::Connections(vec![id]), None)
        .unwrap();
    let vault = Arc::new(Mutex::new(v));
    let runtime = Handle::current();
    let engine = Engine::new(local.path().to_owned(), runtime.clone());
    let manager = ConnectionManager::new(
        vault.clone(),
        runtime.clone(),
        local.path().to_owned(),
        Arc::new(NoPrompts),
        Settings::default(),
    );
    let state = Stage::Ready(vault.clone(), manager);
    engine.transition::<_, EngineError>(|_| None, move |_| (state, Ok(()))).await.unwrap();
    Env {
        tools: Tools::new(engine.clone(), runtime),
        engine,
        vault,
        server,
        answers,
        remote,
        _local: local,
        id,
        key,
        secret,
        windows,
    }
}

impl Env {
    fn platform_secret(&self, name: &str, vars: &[(&str, &str)]) -> Uuid {
        self.v()
            .create_platform_secret(&SecretDraft {
                name: name.into(),
                platform: Platform::Aws,
                note: "test".into(),
                vars: vars.iter().map(|&(k, v)| (k.into(), Zeroizing::new(v.into()))).collect(),
            })
            .unwrap()
            .id
    }

    fn grant(&self, ids: &[Uuid]) {
        self.v().set_key_secrets(self.key.id, ids).unwrap();
    }

    fn v(&self) -> MutexGuard<'_, Vault> {
        self.vault.lock().unwrap()
    }
    fn rows(&self) -> Vec<CallRow> {
        self.v().list_calls(Default::default()).unwrap()
    }
    async fn call(&self, tool: ToolName, args: Value) -> Result<Value, ToolError> {
        self.tools.call(&self.secret, tool, args).await
    }
    fn named(&self) {
        if self.windows {
            self.answers.push("Windows_NT$PSHOME\r\n");
        }
    }
    async fn started(&self, n: usize) {
        timeout(Duration::from_secs(6), async {
            while self.answers.requests().iter().filter(|(_, input)| !input.is_empty()).count() < n {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
    fn spawn(&self, tool: ToolName) -> tokio::task::JoinHandle<Result<Value, ToolError>> {
        let tools = self.tools.clone();
        let key = self.secret.clone();
        tokio::spawn(async move {
            let args = if tool == Exec {
                json!({"connection":"web","command":"test"})
            } else {
                json!({"connection":"web"})
            };
            tools.call(&key, tool, args).await
        })
    }
}

fn refusing(e: &Env, write: &str) {
    let store = rusqlite::Connection::open(e._local.path().join(rokan_core::datadir::DB_FILE)).unwrap();
    store
        .execute_batch(&format!("CREATE TRIGGER full BEFORE {write} BEGIN SELECT RAISE(FAIL, 'full'); END"))
        .unwrap();
}

#[tokio::test]
async fn tier_matrix() {
    let e = env().await;
    let (_, read) = e
        .v()
        .create_access_key("read", Tier::ReadOnly, DesktopTier::None, e.key.scope.clone(), None)
        .unwrap();
    for (key, full) in [(&read, false), (&e.secret, true)] {
        let list = e.tools.list(key).await.unwrap();
        assert_eq!(list.len(), if full { 15 } else { 11 });
        for tool in [
            Hosts,
            Stats,
            Ls,
            Cat,
            Services,
            ServiceLogs,
            Containers,
            ContainerLogs,
            Secrets,
            SecretEnv,
            Exec,
            Job,
            Put,
            Upload,
            Download,
        ] {
            let allowed = full || !matches!(tool, Exec | Job | Put | Upload);
            assert_eq!(list.iter().any(|info| info.name == tool), allowed);
            let result = e.tools.call(key, tool, json!({})).await;
            if tool == Hosts {
                assert_eq!(result.unwrap()[0]["name"], "web")
            } else if tool == Secrets || tool == Job && allowed {
                assert_eq!(result.unwrap(), json!([]));
            } else {
                assert_eq!(result.unwrap_err().code, if allowed { InvalidArguments } else { Denied }, "{tool:?}");
            }
        }
    }
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test]
async fn scope_and_pause_enforced_per_call() {
    let e = env().await;
    let other = e.v().create_connection(draft("off", e.server.port())).unwrap().id;
    for target in ["off".to_owned(), other.to_string(), "WEB".to_owned()] {
        assert_eq!(e.call(Stats, json!({"connection":target})).await.unwrap_err().code, UnknownConnection);
    }
    let mut d = draft("web", e.server.port());
    d.user = "new".into();
    e.v().update_connection(e.id, d).unwrap();
    assert_eq!(e.call(Stats, json!({"connection":e.id})).await.unwrap_err().code, Denied);
    assert_eq!(e.call(Hosts, json!({})).await.unwrap(), json!([]));
    assert_eq!(e.server.accepted_connections(), 0);
    e.v().confirm_pause(e.key.id, e.id).unwrap();
    assert_eq!(e.call(Hosts, json!({})).await.unwrap()[0]["id"], json!(e.id));
    e.v()
        .update_access_key(e.key.id, "changed", Tier::ReadOnly, DesktopTier::None, e.key.scope.clone(), None)
        .unwrap();
    assert_eq!(e.call(Exec, json!({"connection":"web","command":"true"})).await.unwrap_err().code, Denied);
}

#[tokio::test]
async fn group_change_applies_at_call_time() {
    let e = env().await;
    let parent = e.v().create_group(None, "parent").unwrap();
    let child = e.v().create_group(Some(parent.id), "child").unwrap();
    let (_, key) = e
        .v()
        .create_access_key("group", Tier::ReadOnly, DesktopTier::None, Scope::Groups(vec![parent.id]), None)
        .unwrap();
    let list = || e.tools.call(&key, Hosts, json!({}));
    assert_eq!(list().await.unwrap(), json!([]));
    let mut d = draft("web", e.server.port());
    d.group = Some(child.id);
    e.v().update_connection(e.id, d).unwrap();
    assert_eq!(list().await.unwrap()[0]["id"], json!(e.id));
    e.v().move_group(child.id, None).unwrap();
    assert_eq!(list().await.unwrap(), json!([]));
}

#[tokio::test]
async fn resolve_ignores_out_of_scope_duplicates() {
    let e = env().await;
    e.v().create_connection(draft("web", e.server.port())).unwrap();
    e.answers.push("ok");
    let result = e.call(Exec, json!({"connection":"web","command":"example"})).await.unwrap();
    assert_eq!(result["stdout"], "ok");
    assert_eq!(e.rows()[0].connection_id, Some(e.id));
}

#[tokio::test]
async fn ambiguous_name_lists_candidates() {
    let e = env().await;
    let other = e.v().create_connection(draft("web", e.server.port())).unwrap();
    e.v().create_connection(draft("web", e.server.port())).unwrap();
    e.v()
        .update_access_key(e.key.id, "both", Tier::Full, DesktopTier::None, Scope::Connections(vec![e.id, other.id]), None)
        .unwrap();
    let err = e.call(Stats, json!({"connection":"web"})).await.unwrap_err();
    assert_eq!(err.code, AmbiguousConnection);
    assert_eq!(err.candidates.len(), 2);
    for id in [other.id, e.id] {
        assert!(err.candidates.iter().any(|c| c.id == id.to_string() && c.name == "web"));
    }
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test]
async fn locked_and_unavailable_states() {
    let e = env().await;
    let dir = tempfile::tempdir().unwrap();
    let runtime = Handle::current();
    let engine = Engine::new(dir.path().into(), runtime.clone());
    let tools = Tools::new(engine.clone(), runtime);
    assert_eq!(tools.call("bad", Hosts, json!({})).await.unwrap_err().code, Unavailable);
    let locked = Stage::Locked(DataDir::open(dir.path()).unwrap());
    engine.transition::<_, EngineError>(|_| None, move |_| (locked, Ok(()))).await.unwrap();
    assert_eq!(tools.call("bad", Hosts, json!({})).await.unwrap_err().code, Locked);
    e.engine.ready().unwrap().manager.lock_vault();
    assert_eq!(e.tools.call("bad", Hosts, json!({})).await.unwrap_err().code, InvalidKey);
    assert_eq!(e.call(Hosts, json!({})).await.unwrap_err().code, Locked);
    let row = &e.rows()[0];
    assert_eq!(
        (row.key_id, row.result, row.error.as_deref()),
        (Some(e.key.id), CallResult::Denied, Some("locked"))
    );
    let n = e.rows().len();
    e.engine.release();
    assert_eq!(e.call(Hosts, json!({})).await.unwrap_err().code, Unavailable);
    assert_eq!(e.rows().len(), n);
}

#[tokio::test]
async fn concurrency_cap_returns_busy() {
    let e = env().await;
    let release: Vec<_> = (0..4).map(|_| e.answers.hold("")).collect();
    let tasks: Vec<_> = (0..4).map(|_| e.spawn(Exec)).collect();
    e.started(4).await;
    assert_eq!(e.call(Hosts, json!({})).await.unwrap_err().code, Busy);
    let (_, other) = e
        .v()
        .create_access_key("other", Tier::Full, DesktopTier::None, e.key.scope.clone(), None)
        .unwrap();
    assert!(e.tools.call(&other, Hosts, json!({})).await.is_ok());
    for go in release {
        go();
    }
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    assert!(e.call(Hosts, json!({})).await.is_ok());
}

async fn cancelled(task: tokio::task::JoinHandle<Result<Value, ToolError>>) -> ToolError {
    timeout(Duration::from_secs(5), task).await.unwrap().unwrap().unwrap_err()
}

#[tokio::test]
async fn lock_cancels_inflight_and_records() {
    for e in [env().await, windows().await] {
        e.named();
        let _release = e.answers.hold("");
        let task = e.spawn(Exec);
        e.started(1).await;
        e.engine.ready().unwrap().manager.lock_vault();
        assert_eq!(cancelled(task).await.code, RemoteStateUnknown);
        let row = &e.rows()[0];
        assert_eq!(
            (row.result, row.error.as_deref()),
            (CallResult::RemoteStateUnknown, Some("remote_state_unknown"))
        );
    }
}

#[tokio::test]
async fn revoke_cancels_inflight() {
    let e = env().await;
    let _release = e.answers.hold("");
    let task = e.spawn(Services);
    e.started(1).await;
    e.v().revoke_access_key(e.key.id).unwrap();
    e.tools.revoked(e.key.id);
    assert_eq!(cancelled(task).await.code, Cancelled);
    assert_eq!(e.rows()[0].result, CallResult::Cancelled);
    assert_eq!(e.call(Hosts, json!({})).await.unwrap_err().code, InvalidKey);
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

#[tokio::test]
async fn expiry_during_call_cancels() {
    let e = env().await;
    let now = unix_now();
    e.v()
        .update_access_key(e.key.id, "expiring", Tier::Full, DesktopTier::None, e.key.scope.clone(), Some(now + 2))
        .unwrap();
    let _release = e.answers.hold("");
    let task = e.spawn(Services);
    e.started(1).await;
    assert_eq!(cancelled(task).await.code, Cancelled);
    assert_eq!(e.rows()[0].result, CallResult::Cancelled);
    assert_eq!(e.call(Hosts, json!({})).await.unwrap_err().code, InvalidKey);
}

#[tokio::test]
async fn exec_truncates_on_char_boundary() {
    let e = env().await;
    let prefix = "a".repeat(1024 * 1024 - 2);
    e.answers.push(format!("{prefix}界"));
    let value = e.call(Exec, json!({"connection":"web","command":"test"})).await.unwrap();
    assert_eq!(value["stdout_truncated"], true);
    assert_eq!(value["stderr_truncated"], false);
    assert!(value["stdout"] == prefix);
}

#[tokio::test]
async fn cat_binary_is_base64() {
    let e = env().await;
    fs::write(e.remote.path().join("binary"), [0, 255, 1]).unwrap();
    let value = e.call(Cat, json!({"connection":"web","path":"binary"})).await.unwrap();
    assert_eq!(value, json!({"content":"AP8B","encoding":"base64","truncated":false}));
    let entries = e.call(Ls, json!({"connection":"web","path":"."})).await.unwrap();
    assert_eq!(entries[0]["name"], "binary");
    assert_eq!(entries[0]["size"], 3);
    assert_eq!(entries[0]["kind"], "file");
}

#[tokio::test]
async fn put_cancelled_after_rename_sent_is_unknown() {
    let e = env().await;
    e.server.sftp().stall("posix-rename", 1);
    let put = e.call(Put, json!({"connection":"web","path":"data","encoding":"text","content":"new"}));
    let revoke = async {
        while !e.server.sftp().ops().iter().any(|op| op.starts_with("posix-rename ")) {
            sleep(Duration::from_millis(5)).await;
        }
        e.v().revoke_access_key(e.key.id).unwrap();
        e.tools.revoked(e.key.id);
    };
    let (result, ()) = timeout(Duration::from_secs(5), async { tokio::join!(put, revoke) }).await.unwrap();
    assert_eq!(result.unwrap_err().code, RemoteStateUnknown);
    assert_eq!(e.rows()[0].result, CallResult::RemoteStateUnknown);
}

#[tokio::test]
async fn put_is_atomic_and_capped() {
    let e = env().await;
    let file = e.remote.path().join("data");
    fs::write(&file, "before").unwrap();
    let put = |content: &str| e.call(Put, json!({"connection":"web","path":"data","encoding":"text","content":content}));
    assert_eq!(put(&"x".repeat(8 * 1024 * 1024 + 1)).await.unwrap_err().code, TooLarge);
    assert_eq!(e.server.accepted_connections(), 0);
    e.server.sftp().fail("write", 1);
    assert_eq!(put("failed").await.unwrap_err().code, RemoteError);
    assert_eq!(fs::read(&file).unwrap(), b"before");
    assert_eq!(fs::read_dir(e.remote.path()).unwrap().count(), 1);
    let value = e
        .call(Put, json!({"connection":"web","path":"data","content":"YWJj","encoding":"base64"}))
        .await
        .unwrap();
    assert_eq!(value, json!({"bytes":3}));
    assert_eq!(fs::read(file).unwrap(), b"abc");
    assert!(e.server.sftp().ops().iter().any(|op| op.starts_with("posix-rename ")));
    let id = e.rows()[0].id;
    let args: Value = serde_json::from_str(&e.v().call_args(id).unwrap()).unwrap();
    assert_eq!(
        args,
        json!({"path":"data","encoding":"base64","bytes":3,"sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"})
    );
}

#[tokio::test]
async fn unattended_needs_login_error() {
    let e = fixture(true, false).await;
    assert_eq!(e.call(Services, json!({"connection":"web"})).await.unwrap_err().code, NeedsInteractiveLogin);
    assert!(e.answers.requests().is_empty());
}

#[tokio::test]
async fn untrusted_host_key_error() {
    let e = fixture(false, true).await;
    assert_eq!(e.call(Services, json!({"connection":"web"})).await.unwrap_err().code, HostKeyUntrusted);
    assert!(e.answers.requests().is_empty());
}

#[tokio::test]
async fn calls_recorded_without_output() {
    let e = env().await;
    let args = json!({"connection":e.id,"command":"example\nsecond line","timeout_secs":21});
    e.answers.later()(b"output only".to_vec(), 23);
    let out = e.call(Exec, args.clone()).await.unwrap();
    assert_eq!(out["exit_code"], 23);
    let row = &e.rows()[0];
    assert_eq!(
        (row.tool.as_str(), row.key_id, row.connection_id, row.result, row.exit_code, row.out_bytes),
        ("exec", Some(e.key.id), Some(e.id), CallResult::Completed, Some(23), 11)
    );
    assert_eq!(serde_json::from_str::<Value>(&e.v().call_args(row.id).unwrap()).unwrap(), args);
    assert!(!format!("{row:?}").contains("output only"));
}

#[tokio::test]
async fn stats_without_a_terminal() {
    let e = env().await;
    let proc = e.remote.path().join("proc");
    fs::create_dir(&proc).unwrap();
    fs::write(proc.join("uptime"), "123.00 4.00\n").unwrap();
    fs::write(proc.join("loadavg"), "0.5 1.0 2.0 1/100 3\n").unwrap();
    let value = e.call(Stats, json!({"connection":"web"})).await.unwrap();
    assert_eq!(value["uptime"], 123);
    assert_eq!(value["load"], json!([0.5, 1.0, 2.0]));
    for key in ["cpu", "memory", "network", "disks"] {
        assert!(value.get(key).is_some());
    }
    assert_eq!(e.server.accepted_connections(), 1);
}

#[tokio::test]
async fn services_containers_and_log_tails() {
    let e = env().await;
    e.answers
        .push("\n==> services <==\nsshd.service loaded active running OpenSSH server\n==> end <==\n");
    let hosts = json!({"connection":"web"});
    assert_eq!(
        e.call(Services, hosts.clone()).await.unwrap(),
        json!([{"unit":"sshd.service","load":"loaded","active":"active","sub":"running","description":"OpenSSH server"}])
    );
    e.answers.push("journal");
    assert_eq!(
        e.call(ServiceLogs, json!({"connection":"web","unit":"sshd.service"})).await.unwrap(),
        json!({"text":"journal","truncated":false})
    );
    e.answers
        .push("{\"Client\":{\"Version\":\"27.3.0\"},\"Server\":{\"Version\":\"27.3.1\"}}\n2.29.7\n");
    e.answers.push("\n==> ps <==\n\n==> stats <==\n\n==> compose <==\n[]\n==> end <==\n");
    assert_eq!(e.call(Containers, hosts).await.unwrap(), json!([]));
    let requests = e.answers.requests();
    let script = String::from_utf8_lossy(&requests.last().unwrap().1);
    assert!(
        script.contains(" ps ") && !script.contains(" stats ") && !script.contains("compose ls"),
        "{script}"
    );
    e.answers.push("container");
    assert_eq!(
        e.call(ContainerLogs, json!({"connection":"web","container":"api","lines":5000})).await.unwrap(),
        json!({"text":"container","truncated":false})
    );
}

#[tokio::test]
async fn invalid_arguments_never_dial() {
    let e = env().await;
    for (tool, args) in [
        (Exec, json!({"connection":"web","command":"test","timeout_secs":601})),
        (Exec, json!({"connection":"web","command":"test","timeout_secs":0})),
        (ServiceLogs, json!({"connection":"web","unit":"web.service","lines":0})),
        (ContainerLogs, json!({"connection":"web","container":"api","lines":5001})),
        (Stats, json!({"connection":"web","extra":1})),
        (Put, json!({"connection":"web","content":"secret!","encoding":"base64","path":"data"})),
    ] {
        assert_eq!(e.call(tool, args).await.unwrap_err().code, InvalidArguments);
    }
    let id = e.rows()[0].id;
    assert!(!e.v().call_args(id).unwrap().contains("secret!"));
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test]
async fn exec_timeout_tells_whether_the_command_was_sent() {
    let (_gate, wait) = tokio::sync::watch::channel(false);
    let unsent = with_gate(true, true, Some(wait), false).await;
    for (e, code, result) in [
        (env().await, RemoteStateUnknown, CallResult::RemoteStateUnknown),
        (windows().await, RemoteStateUnknown, CallResult::RemoteStateUnknown),
        (unsent, Timeout, CallResult::TimedOut),
    ] {
        e.named();
        let _release = e.answers.hold("");
        let args = json!({"connection":"web","command":"test","timeout_secs":1});
        let error = e.call(Exec, args).await.unwrap_err();
        assert_eq!((error.code, e.rows()[0].result), (code, result));
        assert_eq!(error.message.contains("may still be running"), code == RemoteStateUnknown);
    }
}

#[tokio::test]
async fn cat_keeps_a_bounded_prefix() {
    let e = env().await;
    let prefix = "a".repeat(8 * 1024 * 1024 - 1);
    fs::write(e.remote.path().join("large"), format!("{prefix}界")).unwrap();
    let result = e.call(Cat, json!({"connection":"web","path":"large"})).await.unwrap();
    assert_eq!(result["encoding"], "text");
    assert_eq!(result["truncated"], true);
    assert!(result["content"] == prefix);
}

#[tokio::test]
async fn denied_exec_includes_effective_timeout() {
    let e = env().await;
    let (_, read) = e
        .v()
        .create_access_key("read", Tier::ReadOnly, DesktopTier::None, e.key.scope.clone(), None)
        .unwrap();
    let err = e.tools.call(&read, Exec, json!({"connection":"web","command":"test"})).await.unwrap_err();
    assert_eq!(err.code, Denied);
    let row = &e.rows()[0];
    let args: Value = serde_json::from_str(&e.v().call_args(row.id).unwrap()).unwrap();
    assert_eq!(args, json!({"connection":"web","command":"test","timeout_secs":45}));
}

#[tokio::test]
async fn uuid_shaped_names_still_match_in_scope() {
    let e = env().await;
    let other = e.v().create_connection(draft("other", e.server.port())).unwrap().id;
    e.v().update_connection(e.id, draft(&other.to_string(), e.server.port())).unwrap();
    e.answers.push("matched");
    let value = e.call(Exec, json!({"connection":other,"command":"test"})).await.unwrap();
    assert_eq!(value["stdout"], "matched");
    assert_eq!(e.rows()[0].connection_id, Some(e.id));
}

#[tokio::test]
async fn revoke_before_script_write_is_cancelled() {
    let (_gate, wait) = tokio::sync::watch::channel(false);
    let e = with_gate(true, true, Some(wait), false).await;
    let task = e.spawn(Exec);
    timeout(Duration::from_secs(5), async {
        while e.server.session_opens() == 0 {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    e.v().revoke_access_key(e.key.id).unwrap();
    e.tools.revoked(e.key.id);
    assert_eq!(cancelled(task).await.code, Cancelled);
    assert_eq!(e.rows()[0].result, CallResult::Cancelled);
    assert!(e.answers.requests().is_empty());
}

#[cfg(unix)]
#[path = "transport/desktop.rs"]
mod desktop;
#[path = "transport/files.rs"]
mod files;
#[path = "transport/jobs.rs"]
mod jobs;
#[path = "transport/mcp.rs"]
mod mcp;
#[cfg(target_os = "macos")]
#[path = "transport/real.rs"]
mod real;
#[cfg(unix)]
#[path = "transport/socket.rs"]
mod socket;

#[tokio::test]
async fn ls_preserves_addressability_for_lossy_duplicates() {
    let e = env().await;
    let dir = e.remote.path().to_str().unwrap();
    fs::write(e.remote.path().join("x�"), b"ok").unwrap();
    e.server.sftp().extra_name(dir, b"x\xff");
    let entries = e.call(Ls, json!({"connection":"web","path":dir})).await.unwrap();
    for flag in [true, false] {
        assert!(
            entries.as_array().unwrap().iter().any(|v| v["name"] == "x�" && v["addressable"] == flag),
            "{entries}"
        );
    }
}

#[tokio::test]
async fn resolve_skips_paused_names_before_ambiguity() {
    let e = env().await;
    let other = e.v().create_connection(draft("web", e.server.port())).unwrap();
    e.v()
        .update_access_key(e.key.id, "both", Tier::Full, DesktopTier::None, Scope::Connections(vec![e.id, other.id]), None)
        .unwrap();
    let mut d = draft("web", e.server.port());
    d.user = "changed".into();
    e.v().update_connection(other.id, d.clone()).unwrap();
    e.answers.push("ok");
    e.call(Exec, json!({"connection":"web","command":"example"})).await.unwrap();
    assert_eq!(e.rows()[0].connection_id, Some(e.id));
    e.v().update_connection(e.id, d).unwrap();
    assert_eq!(e.call(Stats, json!({"connection":"web"})).await.unwrap_err().code, Denied);
}

#[tokio::test]
async fn audit_caps_escaped_arguments_without_changing_execution() {
    let e = env().await;
    let cmd = "界\n\"".repeat(6000);
    e.answers.push("ok");
    e.call(Exec, json!({"connection":"web","command":cmd})).await.unwrap();
    assert!(e.answers.requests()[0].1.starts_with(cmd.as_bytes()));
    e.call(Stats, json!({"connection":cmd})).await.unwrap_err();
    assert_eq!(e.rows().len(), 2);
    for row in e.rows() {
        let args = e.v().call_args(row.id).unwrap();
        assert!(args.len() <= 16 * 1024);
        let value: Value = serde_json::from_str(&args).unwrap();
        assert_eq!(value["truncated"], true);
        assert!(value["preview"].as_str().unwrap().contains("界"));
    }
}

#[tokio::test]
async fn validate_accepts_string_arrays_and_rejects_bad_items() {
    let e = env().await;
    let valid = format!("0-{}", "a".repeat(61));
    let id = e.platform_secret(&valid, &[("X", "test")]);
    e.grant(&[id]);
    let call = |names: Value| e.call(SecretEnv, json!({"names":names,"command":"test"}));
    for bad in [
        json!("a"),
        json!([]),
        json!([1]),
        json!(["ok", null]),
        json!([""]),
        json!(["-a"]),
        json!(["a_"]),
        json!(["A"]),
        json!(["a".repeat(64)]),
        json!(vec!["a"; 17]),
    ] {
        assert_eq!(call(bad).await.unwrap_err().code, InvalidArguments);
    }
    assert_eq!(call(json!(vec!["missing"; 16])).await.unwrap_err().code, Denied);
    assert!(call(json!([valid])).await.is_ok());
    assert_eq!(
        e.call(Exec, json!({"connection":"web","command":"test","secrets":["bad name"]}))
            .await
            .unwrap_err()
            .code,
        InvalidArguments
    );
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test]
async fn secrets_lists_only_granted_and_works_while_locked() {
    let e = env().await;
    let id = e.platform_secret("cloud", &[("Z", "hidden"), ("A", "private")]);
    e.platform_secret("other", &[("B", "another")]);
    let (k, read) = e
        .v()
        .create_access_key("read", Tier::ReadOnly, DesktopTier::None, Scope::Connections(vec![]), None)
        .unwrap();
    e.v().set_key_secrets(k.id, &[id]).unwrap();
    e.engine.ready().unwrap().manager.lock_vault();
    assert_eq!(
        e.tools.call(&read, Secrets, json!({})).await.unwrap(),
        json!([{"name":"cloud","platform":"aws","note":"test","vars":["Z","A"]}])
    );
    assert_eq!(e.call(Secrets, json!({})).await.unwrap(), json!([]));
    assert!(e.rows().iter().all(|r| r.connection_id.is_none()));
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test]
async fn secret_env_unknown_and_ungranted_are_both_denied_and_recorded() {
    let e = env().await;
    let known = e.platform_secret("known", &[("X", "marker")]);
    let granted = e.platform_secret("ok", &[("Y", "allowed")]);
    e.grant(&[granted]);
    let call = |name: &str| e.call(SecretEnv, json!({"names":["ok",name],"command":"test"}));
    let denied = call("known").await.unwrap_err();
    assert_eq!(denied.code, Denied);
    assert_eq!(call("unknown").await.unwrap_err(), denied);
    let rows = e.rows();
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(
            (row.tool.as_str(), row.connection_id, row.result, row.error.as_deref()),
            ("secret_env", None, CallResult::Denied, Some("denied"))
        );
    }
    assert!(e.v().list_platform_secrets().unwrap().iter().all(|s| s.last_used_at.is_none()));
    assert!(e.v().keys_using_secret(known).unwrap().is_empty());
}

#[tokio::test]
async fn secret_env_locked_after_grant_check() {
    let e = env().await;
    e.grant(&[e.platform_secret("ok", &[("X", "marker")])]);
    e.engine.ready().unwrap().manager.lock_vault();
    for (name, expected) in [("ok", Locked), ("unknown", Denied)] {
        assert_eq!(e.call(SecretEnv, json!({"names":[name],"command":"test"})).await.unwrap_err().code, expected);
        assert_eq!(
            e.call(Exec, json!({"connection":"web","secrets":[name],"command":"test"}))
                .await
                .unwrap_err()
                .code,
            expected
        );
    }
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test]
async fn revoking_grant_denies_next_call() {
    let e = env().await;
    let id = e.platform_secret("cloud", &[("Z", "first"), ("A", "second")]);
    e.grant(&[id]);
    let args = json!({"names":["cloud"],"command":"test"});
    assert!(e.call(SecretEnv, args.clone()).await.unwrap() == json!({"vars":[{"name":"Z","value":"first"},{"name":"A","value":"second"}]}));
    e.grant(&[]);
    assert_eq!(e.call(SecretEnv, args).await.unwrap_err().code, Denied);
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test]
async fn exec_with_secrets_requires_every_name_granted() {
    let e = env().await;
    e.grant(&[e.platform_secret("ok", &[("X", "allowed")])]);
    e.platform_secret("other", &[("Y", "hidden")]);
    for name in ["other", "unknown"] {
        let args = json!({"connection":"web","command":"test","secrets":["ok",name]});
        assert_eq!(e.call(Exec, args).await.unwrap_err().code, Denied);
        assert_eq!(e.rows()[0].result, CallResult::Denied);
    }
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test]
async fn exec_secret_prefix_escapes_quotes() {
    let e = env().await;
    e.grant(&[e.platform_secret("ok", &[("X", "a'b"), ("Y", "$HOME\nline")])]);
    e.answers.push("ok");
    e.call(Exec, json!({"connection":"web","command":"test","secrets":["ok"]})).await.unwrap();
    let requests = e.answers.requests();
    let (command, script) = &requests[0];
    assert_eq!(command, rokan_core::collect::COMMAND.as_bytes());
    assert!(script == b"export X='a'\\''b'\nexport Y='$HOME\nline'\ntest");
}

#[tokio::test]
async fn exec_on_linux_sends_the_same_bytes() {
    let e = env().await;
    e.call(Exec, json!({"connection":"web","command":"echo 'a' \"$b\"\n"})).await.unwrap();
    let sent = (rokan_core::collect::COMMAND.as_bytes().to_vec(), b"echo 'a' \"$b\"\n".to_vec());
    assert_eq!(e.answers.requests(), [sent]);
}

#[tokio::test]
async fn secrets_reach_powershell_quoted() {
    let e = windows().await;
    e.grant(&[e.platform_secret("ok", &[("X", "a'b\u{2019}c$d\ne"), ("Y", "plain")])]);
    e.named();
    e.call(Exec, json!({"connection":"web","command":"$env:X","secrets":["ok"]})).await.unwrap();
    let requests = e.answers.requests();
    assert_eq!(requests.len(), 2);
    let (command, script) = &requests[1];
    assert!(command.starts_with(b"powershell -NoProfile "));
    let script = String::from_utf8(STANDARD.decode(script.strip_suffix(b"\n.\n").unwrap()).unwrap()).unwrap();
    assert_eq!(script, "$env:X='a''b\u{2019}\u{2019}c$d\ne'\n$env:Y='plain'\n$env:X");
}

#[tokio::test]
async fn secrets_are_masked_in_windows_output() {
    let e = windows().await;
    e.grant(&[e.platform_secret("ok", &[("X", "pa'ss\u{2019}word")])]);
    e.named();
    e.answers.push("[pa'ss\u{2019}word]\r\n");
    let result = e.call(Exec, json!({"connection":"web","command":"$env:X","secrets":["ok"]})).await.unwrap();
    assert_eq!(result["stdout"], "[***]\r\n");
}

#[tokio::test]
async fn logs_and_containers_are_unsupported_on_windows() {
    let e = windows().await;
    for (tool, args) in [
        (ServiceLogs, json!({"connection":"web","unit":"a.service"})),
        (Containers, json!({"connection":"web"})),
        (ContainerLogs, json!({"connection":"web","container":"api"})),
    ] {
        let failed = e.call(tool, args).await.unwrap_err();
        assert_eq!((failed.code, failed.message.as_str()), (Unsupported, "This tool is not supported on Windows."));
    }
    assert!(e.server.commands().is_empty());
}

#[tokio::test]
async fn exec_output_masks_values_longest_first() {
    let e = with_gate(true, true, None, true).await;
    e.grant(&[
        e.platform_secret("one", &[("X", "abcd"), ("Y", "xyz")]),
        e.platform_secret("two", &[("Z", "abcdef")]),
    ]);
    let prefix = ".".repeat(1024 * 1024 - 4);
    let output = async {
        while e.server.inputs().first().is_none_or(Vec::is_empty) {
            sleep(Duration::from_millis(5)).await;
        }
        e.server.output(0, Output::Stdout(format!("{prefix}abcdef!").into_bytes())).await;
        e.server.output(0, Output::Stderr(b"abcd abcdef xyz".to_vec())).await;
        e.server.output(0, Output::Exit(0)).await;
        e.server.output(0, Output::End).await;
    };
    let call = e.call(Exec, json!({"connection":"web","command":"test","secrets":["one","two"]}));
    tokio::pin!(call);
    let result = timeout(Duration::from_secs(6), async {
        tokio::select! {
            result = &mut call => result,
            _ = output => call.await,
        }
    })
    .await
    .unwrap()
    .unwrap();
    assert!(result["stdout"] == format!("{prefix}***!"));
    assert_eq!(result["stdout_truncated"], false);
    assert_eq!(result["stderr"], "*** *** xyz");
}

#[tokio::test]
async fn audit_never_contains_values() {
    let e = env().await;
    let marker = "private-value-scan-marker";
    e.grant(&[e.platform_secret("cloud", &[("TOKEN", marker)])]);
    let local = json!({"command":"client sync","names":["cloud"]});
    let remote = json!({"command":"client push","secrets":["cloud"],"connection":"web","timeout_secs":45});
    e.call(SecretEnv, local.clone()).await.unwrap();
    e.answers.push(marker);
    e.call(Exec, remote.clone()).await.unwrap();
    let rows = e.rows();
    assert_eq!(rows.len(), 2);
    for (row, expected) in rows.iter().zip([remote, local]) {
        let args = e.v().call_args(row.id).unwrap();
        assert!(!args.contains(marker) && !args.contains("export") && !format!("{row:?}").contains(marker));
        assert_eq!(serde_json::from_str::<Value>(&args).unwrap(), expected);
    }
    assert_eq!(rows[0].connection_id, Some(e.id));
    assert_eq!(rows[1].connection_id, None);
}

#[tokio::test]
async fn use_updates_last_used_at() {
    let e = env().await;
    let a = e.platform_secret("one", &[("A", "local")]);
    let b = e.platform_secret("two", &[("B", "remote")]);
    e.grant(&[a, b]);
    e.call(Secrets, json!({})).await.unwrap();
    assert!(e.v().list_platform_secrets().unwrap().iter().all(|s| s.last_used_at.is_none()));
    e.call(SecretEnv, json!({"names":["one"],"command":"test"})).await.unwrap();
    let secrets = e.v().list_platform_secrets().unwrap();
    assert_eq!(secrets[0].last_used_at, Some(e.rows()[0].at));
    assert_eq!(secrets[1].last_used_at, None);
    e.answers.push("ok");
    e.call(Exec, json!({"connection":"web","command":"test","secrets":["one","two"]}))
        .await
        .unwrap();
    let at = e.rows()[0].at;
    assert!(e.v().list_platform_secrets().unwrap().iter().all(|s| s.last_used_at == Some(at)));
}

#[tokio::test]
async fn audit_preserves_secret_names_in_long_commands() {
    let e = env().await;
    e.grant(&[e.platform_secret("one", &[("A", "first")]), e.platform_secret("two", &[("B", "second")])]);
    let command = "λ\n\"".repeat(6000);
    let names = json!(["two", "one"]);
    e.call(SecretEnv, json!({"command":command,"names":names})).await.unwrap();
    e.answers.push("ok");
    e.call(Exec, json!({"command":command,"secrets":names,"connection":"web"})).await.unwrap();
    let rows = e.rows();
    assert_eq!(rows.len(), 2);
    for row in rows {
        let raw = e.v().call_args(row.id).unwrap();
        assert!(raw.len() <= 16 * 1024);
        let args: Value = serde_json::from_str(&raw).unwrap();
        let field = if row.tool == "exec" { "secrets" } else { "names" };
        assert_eq!(args[field], names);
        assert_eq!(args["truncated"], true);
        let preview = args["command"].as_str().unwrap();
        assert!(!preview.is_empty() && command.starts_with(preview));
    }
}

async fn drive() -> Env {
    let e = windows().await;
    fs::create_dir(e.remote.path().join("docs")).unwrap();
    fs::write(e.remote.path().join("a"), "hello").unwrap();
    e
}

#[tokio::test]
async fn windows_paths_reach_sftp() {
    let e = drive().await;
    let list = e.call(Ls, json!({"connection":"web","path":"C:\\"})).await.unwrap();
    assert_eq!(list.as_array().unwrap().len(), 2);
    let read = e.call(Cat, json!({"connection":"web","path":"C:/a"})).await.unwrap();
    assert_eq!(read["content"], "hello");
    let put = |path: &str| e.call(Put, json!({"connection":"web","path":path,"encoding":"text","content":"new"}));
    put(r"docs\a").await.unwrap();
    assert_eq!(fs::read(e.remote.path().join("docs/a")).unwrap(), b"new");
    for path in ["docs/a:b", r"C:\a:b", "C:a"] {
        assert_eq!(put(path).await.unwrap_err().code, InvalidArguments, "{path}");
    }
    assert_eq!(fs::read_dir(e.remote.path().join("docs")).unwrap().count(), 1);
}

#[tokio::test]
async fn linux_backslashes_stay() {
    let e = env().await;
    for name in [r"a\b", r"C:\a"] {
        let args = json!({"connection":"web","path":name,"encoding":"text","content":name});
        e.call(Put, args).await.unwrap();
        assert_eq!(fs::read(e.remote.path().join(name)).unwrap(), name.as_bytes());
        let read = e.call(Cat, json!({"connection":"web","path":name})).await.unwrap();
        assert_eq!(read["content"], name);
    }
}

#[tokio::test]
async fn hosts_name_their_system() {
    let e = env().await;
    let endpoint = Endpoint {
        host: "127.0.0.1".into(),
        port: e.server.port(),
    };
    for (os, system) in [
        (None, "unknown"),
        (Some(""), "unknown"),
        (Some("Windows 11 Pro"), "windows"),
        (Some("macOS 27.3"), "macos"),
        (Some("Debian GNU/Linux 13"), "linux"),
    ] {
        if let Some(os) = os {
            let info = rokan_core::collect::Info {
                os: os.into(),
                ..rokan_core::ssh::windows_info()
            };
            e.v().save_host_info(e.id, Some(&endpoint), &info).unwrap().unwrap();
        }
        assert_eq!(e.call(Hosts, json!({})).await.unwrap()[0]["system"], system, "{os:?}");
    }
}

#[tokio::test]
async fn windows_stats_and_services_need_the_agent() {
    let e = windows().await;
    for tool in [Stats, Services] {
        assert_eq!(e.call(tool, json!({"connection":"web"})).await.unwrap_err().code, NeedsAgent, "{tool:?}");
    }
    assert!(e.answers.requests().is_empty());
}
