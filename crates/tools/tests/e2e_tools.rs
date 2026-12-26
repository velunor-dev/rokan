//! Run only through scripts/e2e.sh --run with e2e_tools, e2e_cli or e2e_secrets.
//! Each case pins the container's per-run host key in a fresh vault. CLI tests keep a
//! worker available for the socket and SSH while waiting for the child process.
//! A FIFO holds the injected shell open until a second, unfiltered channel samples ps.

use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

use rokan_core::access::{DesktopTier, Scope, Tier};
use rokan_core::connections::{AuthRef, ConnectionDraft, SecretChange};
use rokan_core::datadir::DataDir;
use rokan_core::engine::{Engine, EngineError, Stage};
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::platform_secrets::{Platform, SecretDraft};
use rokan_core::ssh::{BoxFuture, ConnectionManager, Endpoint, HostKeyPrompt, KbdRequest, Settings, UserPrompts};
use rokan_core::vault::open::{OpenOutcome, Vault, random_uuid};
use rokan_ssh_testkit::E2eEnv;
use rokan_tools::{ServerHandle, Tools, serve_socket};
use rokan_tools_proto::{
    ErrorCode::{Denied, RemoteError},
    ToolName::{self, *},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tokio::runtime::Handle;
use uuid::Uuid;
use zeroize::Zeroizing;

struct NoPrompts;

impl UserPrompts for NoPrompts {
    fn confirm_new_host_key<'a>(&'a self, _: &'a HostKeyPrompt) -> BoxFuture<'a, bool> {
        panic!("unexpected host key prompt")
    }

    fn password<'a>(&'a self, _: Uuid, _: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>> {
        panic!("unexpected password prompt")
    }

    fn keyboard_interactive<'a>(&'a self, _: Uuid, _: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>> {
        panic!("unexpected keyboard prompt")
    }

    fn banner(&self, _: Uuid, _: Uuid, _: &str) {}
}

struct Fixture {
    tools: Arc<Tools>,
    secret: Zeroizing<String>,
    dir: TempDir,
}

impl Fixture {
    async fn new(tier: Tier, value: Option<&str>) -> Self {
        let env = E2eEnv::from_env().expect("requires scripts/e2e.sh");
        let dir = tempfile::tempdir().unwrap();
        let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(dir.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
            panic!("fresh vault not ready")
        };
        let endpoint = Endpoint {
            host: env.host.clone(),
            port: env.port,
        };
        vault.trust_host_key_if_unknown(&endpoint, &env.host_key).unwrap();
        let draft = ConnectionDraft {
            name: "web".into(),
            host: env.host,
            port: env.port,
            user: "pw".into(),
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
        };
        let password = SecretChange::Set(Zeroizing::new("rokan-test-pw".into()));
        let id = vault.save_connection(None, draft, None, password, SecretChange::Keep).unwrap().id;
        let mut grants = Vec::new();
        if let Some(value) = value {
            let draft = SecretDraft {
                name: "test".into(),
                platform: Platform::Other,
                note: String::new(),
                vars: vec![("X".into(), Zeroizing::new(value.to_owned()))],
            };
            grants.push(vault.create_platform_secret(&draft).unwrap().id);
        }
        let (_, secret) = vault
            .create_access_key_with_secrets("test", tier, DesktopTier::None, Scope::Connections(vec![id]), None, &grants)
            .unwrap();
        let vault = Arc::new(Mutex::new(vault));
        let runtime = Handle::current();
        let engine = Engine::new(dir.path().to_owned(), runtime.clone());
        let manager = ConnectionManager::new(vault.clone(), runtime.clone(), dir.path().to_owned(), Arc::new(NoPrompts), Settings::default());
        engine
            .transition::<_, EngineError>(|_| None, move |_| (Stage::Ready(vault, manager), Ok(())))
            .await
            .unwrap();
        Self {
            tools: Tools::new(engine, runtime),
            secret,
            dir,
        }
    }

    async fn socket(&self) -> ServerHandle {
        serve_socket(self.tools.clone(), self.dir.path().join("tools.sock")).await.unwrap()
    }

    fn cli(&self, server: &ServerHandle, args: &[&str]) -> Output {
        Command::new(std::env::var_os("ROKAN_E2E_CLI").expect("requires scripts/e2e.sh"))
            .env_clear()
            .env("ROKAN_KEY", self.secret.as_str())
            .env("ROKAN_SOCKET", server.path().unwrap())
            .args(args)
            .output()
            .unwrap()
    }

    async fn call(&self, tool: ToolName, args: Value) -> Value {
        self.tools.call(&self.secret, tool, args).await.unwrap_or_else(|e| panic!("{tool:?}: {e:?}"))
    }
}

#[tokio::test]
#[ignore = "requires scripts/e2e.sh --run e2e_tools"]
async fn e2e_tools_read_only_key() {
    let f = Fixture::new(Tier::ReadOnly, None).await;
    let hosts = f.call(Hosts, json!({})).await;
    assert_eq!(hosts[0]["name"], "web");
    let target = json!({"connection":"web"});
    let stats = f.call(Stats, target.clone()).await;
    assert!(stats["memory"]["total"].as_u64().unwrap() > 0);
    let entries = f.call(Ls, json!({"connection":"web","path":"/etc"})).await;
    assert!(entries.as_array().unwrap().iter().any(|e| e["name"] == "motd" && e["kind"] == "file"));
    let motd = f.call(Cat, json!({"connection":"web","path":"/etc/motd"})).await;
    assert_eq!(motd, json!({"content":"rokan-e2e-motd\n","encoding":"text","truncated":false}));
    let containers = f.call(Containers, target.clone()).await;
    assert_eq!(containers[0]["name"], "app-web");
    assert_eq!(containers[0]["state"], "running");
    for (tool, args) in [
        (Exec, json!({"connection":"web","command":"printf denied"})),
        (Put, json!({"connection":"web","path":"denied.txt","encoding":"text","content":"denied"})),
    ] {
        assert_eq!(f.tools.call(&f.secret, tool, args).await.unwrap_err().code, Denied, "{tool:?}");
    }
    let units = f.call(Services, target).await;
    assert_eq!(units[0]["unit"], "ssh.service");
    assert_eq!(units[0]["sub"], "running");
    let logs = f.call(ServiceLogs, json!({"connection":"web","unit":"ssh.service","lines":1})).await;
    assert_eq!(logs, json!({"text":"2026-12-13T09:00:01+0000 web sshd[42]: Ready\n","truncated":false}));
}

#[tokio::test]
#[ignore = "requires scripts/e2e.sh --run e2e_tools"]
async fn e2e_tools_full_key_exec_put() {
    let f = Fixture::new(Tier::Full, None).await;
    let content = "Rokan ✓\n";
    let put = f
        .call(Put, json!({"connection":"web","path":"upload.txt","encoding":"text","content":content}))
        .await;
    assert_eq!(put["bytes"], content.len());
    let result = f.call(Exec, json!({"connection":"web","command":"cat upload.txt"})).await;
    assert_eq!(result["exit_code"], 0);
    assert_eq!(result["stdout"], content);
    assert_eq!(result["stderr"], "");

    let run = async |command: &str| f.call(Exec, json!({"connection":"web","command":command})).await["stdout"].clone();
    run("umask 022; mkdir kept; cd kept; echo old > run.sh; chmod 775 run.sh; ln -s run.sh link; ln -s later dangling; mkfifo pipe").await;
    for name in ["run.sh", "link", "dangling"] {
        let args = json!({"connection":"web","path":format!("kept/{name}"),"encoding":"text","content":name});
        f.call(Put, args).await;
    }
    let shown = run("cd kept; stat -c '%a %F' run.sh link later dangling; cat run.sh later").await;
    assert_eq!(shown, "775 regular file\n777 symbolic link\n644 regular file\n777 symbolic link\nlinkdangling");
    let pipe = f.tools.call(&f.secret, Cat, json!({"connection":"web","path":"kept/pipe"})).await;
    assert_eq!(pipe.unwrap_err().code, RemoteError);
    let version = f.call(Cat, json!({"connection":"web","path":"/proc/version"})).await;
    assert!(version["content"].as_str().unwrap().starts_with("Linux"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires scripts/e2e.sh --run e2e_cli"]
async fn e2e_cli_against_socket() {
    let f = Fixture::new(Tier::Full, None).await;
    let server = f.socket().await;
    let run = |args: &[&str]| f.cli(&server, args);
    let command = "printf out; printf err >&2; exit 23";
    let output = run(&["exec", "web", "--", command]);
    assert_eq!(output.status.code(), Some(23), "{output:?}");
    assert_eq!(output.stdout, b"out");
    assert_eq!(output.stderr, b"err");
    let output = run(&["--json", "exec", "web", "--", command]);
    assert_eq!(output.status.code(), Some(23), "{output:?}");
    assert!(output.stderr.is_empty());
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["exit_code"], 23);
    assert_eq!(result["stdout"], "out");
    assert_eq!(result["stderr"], "err");
    let output = run(&["--json", "services", "web"]);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    let services: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(services[0]["unit"], "ssh.service");
    assert_eq!(services[0]["active"], "active");
}

#[tokio::test]
#[ignore = "requires scripts/e2e.sh --run e2e_secrets"]
async fn e2e_secrets_exec_injects_and_masks() {
    let value = Zeroizing::new(random_uuid().unwrap().to_string());
    let f = Fixture::new(Tier::Full, Some(&value)).await;
    let command = r#"printf %s "$X" | wc -c
echo $X
mkfifo sampled && read -r done < sampled"#;
    let inspect = r#"until [ -p sampled ]; do sleep 0.05; done
COLUMNS=65536 ps -eo args
status=$?
echo done > sampled
exit "$status""#;
    let (result, ps) = tokio::join!(
        f.call(Exec, json!({"connection":"web","secrets":["test"],"command":command,"timeout_secs":15})),
        f.call(Exec, json!({"connection":"web","command":inspect,"timeout_secs":15})),
    );
    assert_eq!(ps["exit_code"], 0);
    assert_eq!(ps["stdout_truncated"], false);
    let args = ps["stdout"].as_str().unwrap();
    assert!(args.contains("ps -eo args"));
    assert!(!args.contains(value.as_str()));
    assert_eq!(result["exit_code"], 0);
    assert!(result["stdout"] == format!("{}\n***\n", value.len()));
    assert!(result["stderr"] == "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires scripts/e2e.sh --run e2e_secrets"]
async fn e2e_secrets_cli_run() {
    let value = Zeroizing::new(random_uuid().unwrap().to_string());
    let f = Fixture::new(Tier::ReadOnly, Some(&value)).await;
    let server = f.socket().await;
    let command = r#"[ -z "${ROKAN_KEY+x}" ] && printf %s "$X" | /usr/bin/shasum -a 256"#;
    let output = f.cli(&server, &["run", "test", "--", "/bin/sh", "-c", command]);
    assert!(output.status.success());
    let digest = hex::encode(Sha256::digest(value.as_bytes()));
    assert!(output.stdout == format!("{digest}  -\n").as_bytes());
    assert!(output.stderr.is_empty());
}
