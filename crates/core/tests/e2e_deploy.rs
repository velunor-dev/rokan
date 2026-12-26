//! Key deployment and revocation in the jump container via scripts/e2e.sh.
//! Serialize steps because they reset shared accounts. Restore the MFA login key
//! after reset. Stop interrupted remote writers before releasing the fixture lock
//! so a late append cannot race the resume. Compare tagged lines against records.

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rokan_core::connections::{AuthRef, ConnectionDraft, Deployment, Found, RevokeStatus, SecretChange, ServerCheck, VerifyStatus, WriteStatus};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{ConnectionManager, Guard, HostKeyPrompt, ManagerError, Settings, UserPrompts};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh::auth::{AuthError, KbdRequest};
use rokan_ssh::transport::ConnectError;
use rokan_ssh::{BoxFuture, Endpoint};
use rokan_ssh_testkit::{E2eEnv, Relay};
use tokio::runtime::Handle;
use tokio::time::{sleep, timeout};
use uuid::Uuid;
use zeroize::Zeroizing;

const PASSWORD: &str = "rokan-test-pw";
const WAIT: Duration = Duration::from_secs(60);
const SCRIPT_WAITING: &str =
    r#"for p in $(find /proc -maxdepth 1 -user deploy -name '[0-9]*'); do grep -qx sleep "$p/comm" 2>/dev/null && exit 0; done; exit 1"#;
const KILL_SCRIPT: &str = r#"left=0; for p in $(find /proc -maxdepth 1 -user deploy -name '[0-9]*'); do
    if grep -qxE 'sh|sleep' "$p/comm" 2>/dev/null; then kill -9 "${p#/proc/}" 2>/dev/null; left=1; fi
done; exit "$left""#;

#[derive(Default)]
struct Prompts {
    kbd: AtomicUsize,
}

impl UserPrompts for Prompts {
    fn confirm_new_host_key<'a>(&'a self, _prompt: &'a HostKeyPrompt) -> BoxFuture<'a, bool> {
        panic!("unexpected host key prompt")
    }

    fn password<'a>(&'a self, _connection: Uuid, _user: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>> {
        panic!("unexpected password prompt")
    }

    fn keyboard_interactive<'a>(&'a self, _connection: Uuid, request: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>> {
        self.kbd.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { Some(request.prompts.iter().map(|_| Zeroizing::new(PASSWORD.to_owned())).collect()) })
    }

    fn banner(&self, _connection: Uuid, _hop: Uuid, _text: &str) {}
}

struct Suite {
    env: E2eEnv,
    vault: Arc<Mutex<Vault>>,
    manager: Arc<ConnectionManager>,
    prompts: Arc<Prompts>,
    _data: tempfile::TempDir,
    _home: tempfile::TempDir,
}

impl Suite {
    fn start() -> Suite {
        let env = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
        let data = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(data.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
            panic!("fresh vault not ready");
        };
        let vault = Arc::new(Mutex::new(vault));
        let prompts = Arc::new(Prompts::default());
        let manager = ConnectionManager::new(vault.clone(), Handle::current(), home.path().to_owned(), prompts.clone(), Settings::default());
        Suite {
            env,
            vault,
            manager,
            prompts,
            _data: data,
            _home: home,
        }
    }

    fn vault(&self) -> std::sync::MutexGuard<'_, Vault> {
        self.vault.lock().unwrap()
    }

    fn draft(&self, port: u16, user: &str, auth: Vec<AuthRef>) -> ConnectionDraft {
        ConnectionDraft {
            name: user.to_owned(),
            host: self.env.host.clone(),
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
        }
    }

    fn connection(&self, port: u16, user: &str, auth: Vec<AuthRef>) -> Uuid {
        let vault = self.vault();
        let endpoint = Endpoint {
            host: self.env.host.clone(),
            port,
        };
        vault.trust_host_key_if_unknown(&endpoint, &self.env.host_key).unwrap();
        let password = SecretChange::Set(Zeroizing::new(PASSWORD.to_owned()));
        vault
            .save_connection(None, self.draft(port, user, auth), None, password, SecretChange::Keep)
            .unwrap()
            .id
    }

    async fn revoke(&self, record: &Deployment) -> Deployment {
        let revoking = self.manager.revoke(record.connection, record.id, record.clone(), Guard::Probe);
        timeout(WAIT, revoking).await.unwrap().unwrap()
    }

    async fn login(&self, user: &str, auth: Vec<AuthRef>) -> Result<(), ManagerError> {
        let draft = self.draft(self.env.port, user, auth);
        let password = SecretChange::Set(Zeroizing::new(PASSWORD.to_owned()));
        let trial = self.manager.test_connection(Uuid::nil(), None, draft, password, SecretChange::Keep);
        timeout(WAIT, trial).await.unwrap().map(drop)
    }

    async fn deploy(&self, connection: Uuid, key: Uuid) -> Deployment {
        timeout(WAIT, self.manager.deploy_public_key(connection, key)).await.unwrap().unwrap()
    }

    fn records(&self, connection: Uuid) -> Vec<Deployment> {
        self.vault().deployments_for_connection(connection).unwrap()
    }

    fn exec(&self, user: &str, script: &str) -> (bool, String) {
        let output = Command::new("docker")
            .args(["exec", "-u", user, &self.env.container, "sh", "-c", script])
            .output()
            .unwrap();
        (output.status.success(), String::from_utf8(output.stdout).unwrap())
    }

    fn run(&self, user: &str, script: &str) -> String {
        let (ok, stdout) = self.exec(user, script);
        assert!(ok, "docker exec as {user} failed: {script}");
        stdout
    }

    fn reset(&self, user: &str) {
        self.run("root", &format!("rm -rf /home/{user}/.ssh"));
    }

    fn authorized(&self, user: &str) -> String {
        self.run("root", &format!("cat /home/{user}/.ssh/authorized_keys"))
    }

    async fn until(&self, user: &str, script: &str) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !self.exec(user, script).0 {
            assert!(Instant::now() < deadline, "timed out waiting for: {script}");
            sleep(Duration::from_millis(100)).await;
        }
    }
}

fn line_of(public_openssh: &str) -> String {
    let mut fields = public_openssh.split(' ');
    format!("{} {} rokan", fields.next().unwrap(), fields.next().unwrap())
}

fn tagged(record: &Deployment, public_openssh: &str) -> String {
    let line = record.line.clone().unwrap();
    let tag = line.strip_prefix(&line_of(public_openssh)).and_then(|rest| rest.strip_prefix('-')).unwrap();
    assert!(
        tag.len() == 8 && tag.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "{line}"
    );
    line
}

fn commented(line: &str) -> String {
    format!("{:<1$}", "#", line.len())
}

fn revoked(server: ServerCheck) -> Option<RevokeStatus> {
    Some(RevokeStatus::Revoked {
        found: Found::Line,
        manual: false,
        server,
    })
}

fn check(record: &Deployment, write: WriteStatus, verify: VerifyStatus) {
    assert_eq!((record.write, record.verify), (write, verify), "{record:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_deploy_suite() {
    let suite = Suite::start();
    let user_key = suite
        .vault()
        .import_private_key("e2e", &std::fs::read_to_string(&suite.env.user_key).unwrap(), None)
        .unwrap();
    let key = suite.vault().generate_ed25519("deploy").unwrap();
    let second = suite.vault().generate_ed25519("mfa").unwrap();
    let legacy = line_of(&key.public_openssh);

    let deploy = suite.connection(suite.env.port, "deploy", vec![AuthRef::Password]);
    let before = suite.vault().get_connection(deploy).unwrap().unwrap();
    suite.reset("deploy");
    let first = suite.deploy(deploy, key.id).await;
    check(&first, WriteStatus::Written, VerifyStatus::Verified);
    assert_eq!((first.key, first.user.as_str(), first.revision), (key.id, "deploy", before.revision));
    assert_eq!(suite.records(deploy), std::slice::from_ref(&first));
    let after = suite.vault().get_connection(deploy).unwrap().unwrap();
    assert_eq!(after.auth, [AuthRef::Key(key.id), AuthRef::Password]);
    assert_eq!(after.revision, before.revision + 1);
    let line = tagged(&first, &key.public_openssh);
    assert_eq!(suite.authorized("deploy"), format!("{line}\n"));
    let modes = suite.run("root", "stat -c %a /home/deploy/.ssh /home/deploy/.ssh/authorized_keys");
    assert_eq!(modes, "700\n600\n");

    let again = suite.deploy(deploy, key.id).await;
    check(&again, WriteStatus::AlreadyPresent, VerifyStatus::Verified);
    assert_ne!(again.id, first.id);
    assert_eq!(again.line.as_ref(), Some(&line));
    assert_eq!(suite.authorized("deploy"), format!("{line}\n"));

    suite.reset("deploy");
    suite.run(
        "deploy",
        &format!("umask 077 && mkdir /home/deploy/.ssh && printf '%s\\n' 'from=\"*\" {legacy}' > /home/deploy/.ssh/authorized_keys"),
    );
    let restricted = suite.deploy(deploy, key.id).await;
    check(&restricted, WriteStatus::AlreadyPresentRestricted, VerifyStatus::Verified);
    assert_eq!(restricted.line, Some(format!("from=\"*\" {legacy}")));
    assert_eq!(suite.authorized("deploy"), format!("from=\"*\" {legacy}\n"));

    let relay = Relay::start(suite.env.port).await;
    let relayed = suite.connection(relay.port(), "deploy", vec![AuthRef::Password]);
    suite.reset("deploy");
    suite.run("deploy", "umask 077 && mkdir -p /home/deploy/.ssh/.rokan-lock");
    let interrupted = tokio::spawn({
        let manager = suite.manager.clone();
        async move { manager.deploy_public_key(relayed, key.id).await }
    });
    suite.until("root", SCRIPT_WAITING).await;
    relay.cut();
    assert!(timeout(WAIT, interrupted).await.unwrap().unwrap().is_err());
    let pending = suite.records(relayed);
    assert_eq!(pending.len(), 1);
    check(&pending[0], WriteStatus::Pending, VerifyStatus::NotRun);
    suite.until("root", KILL_SCRIPT).await;
    suite.run("root", "rmdir /home/deploy/.ssh/.rokan-lock");
    relay.restore();
    let (one, two) = tokio::join!(suite.deploy(relayed, key.id), suite.deploy(relayed, key.id));
    let (resumed, after) = if one.id == pending[0].id { (one, two) } else { (two, one) };
    check(&resumed, WriteStatus::Written, VerifyStatus::Verified);
    assert_eq!(resumed.id, pending[0].id);
    check(&after, WriteStatus::AlreadyPresent, VerifyStatus::Verified);
    let line = tagged(&resumed, &key.public_openssh);
    assert_eq!((pending[0].line.as_ref(), after.line.as_ref()), (Some(&line), Some(&line)));
    let mut records = suite.records(relayed);
    records.sort_by_key(|record| record.id != resumed.id);
    assert_eq!(records, [resumed, after]);
    assert_eq!(
        suite.vault().get_connection(relayed).unwrap().unwrap().auth,
        [AuthRef::Key(key.id), AuthRef::Password]
    );
    assert_eq!(suite.authorized("deploy"), format!("{line}\n"));

    let mfa = suite.connection(suite.env.port, "mfa", vec![AuthRef::Key(user_key.id), AuthRef::KeyboardInteractive]);
    suite.run("root", r#"printf '%s\n' "$ROKAN_AUTHORIZED_KEY" > /home/mfa/.ssh/authorized_keys"#);
    let second_factor = suite.deploy(mfa, second.id).await;
    check(&second_factor, WriteStatus::Written, VerifyStatus::VerifiedSecondFactor);
    assert!(suite.prompts.kbd.load(Ordering::SeqCst) > 0);
    assert!(
        suite
            .authorized("mfa")
            .ends_with(&format!("{}\n", tagged(&second_factor, &second.public_openssh)))
    );
    let profile = suite.vault().get_connection(mfa).unwrap().unwrap();
    assert_eq!(profile.auth, [AuthRef::Key(second.id), AuthRef::Key(user_key.id), AuthRef::KeyboardInteractive]);

    let forced = suite.connection(suite.env.port, "forced", vec![AuthRef::Password]);
    suite.reset("forced");
    let unsupported = suite.deploy(forced, key.id).await;
    check(&unsupported, WriteStatus::Unsupported, VerifyStatus::NotRun);

    revoke_step(&suite).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_deploy_fish_and_ash_login_shells() {
    let suite = Suite::start();
    for user in ["fish", "ash"] {
        let key = suite.vault().generate_ed25519(user).unwrap();
        let connection = suite.connection(suite.env.port, user, vec![AuthRef::Password]);
        suite.reset(user);
        let written = suite.deploy(connection, key.id).await;
        check(&written, WriteStatus::Written, VerifyStatus::Verified);
        check(&suite.deploy(connection, key.id).await, WriteStatus::AlreadyPresent, VerifyStatus::Verified);
        let line = tagged(&written, &key.public_openssh);
        assert_eq!(suite.authorized(user), format!("{line}\n"), "{user}");
        let done = suite.revoke(&written).await;
        assert_eq!(done.revoke, revoked(ServerCheck::Refused), "{user}");
        assert_eq!(suite.authorized(user), format!("{}\n", commented(&line)), "{user}");
        assert!(suite.records(connection).iter().all(|record| record.revoke == done.revoke), "{user}");
    }
}

async fn revoke_step(suite: &Suite) {
    let key = suite.vault().generate_ed25519("revoke").unwrap();
    let other = line_of(&suite.vault().generate_ed25519("other").unwrap().public_openssh);
    let connection = suite.connection(suite.env.port, "deploy", vec![AuthRef::Password]);
    suite.reset("deploy");
    suite.run(
        "deploy",
        &format!("umask 077 && mkdir /home/deploy/.ssh && printf '%s\\n' '{other}' > /home/deploy/.ssh/authorized_keys"),
    );
    let deployed = suite.deploy(connection, key.id).await;
    check(&deployed, WriteStatus::Written, VerifyStatus::Verified);
    let line = tagged(&deployed, &key.public_openssh);
    assert_eq!(suite.authorized("deploy"), format!("{other}\n{line}\n"));
    suite.login("deploy", vec![AuthRef::Key(key.id)]).await.unwrap();

    let done = suite.revoke(&deployed).await;
    assert_eq!(done.revoke, revoked(ServerCheck::Refused));
    assert_eq!((done.write, done.verify), (WriteStatus::Written, VerifyStatus::Verified));
    assert_eq!(suite.records(connection), [done]);
    assert_eq!(suite.authorized("deploy"), format!("{other}\n{}\n", commented(&line)));
    refused(suite.login("deploy", vec![AuthRef::Key(key.id)]).await);
    suite.login("deploy", vec![AuthRef::Password]).await.unwrap();
}

fn refused<T: std::fmt::Debug>(result: Result<T, ManagerError>) {
    assert!(
        matches!(
            result,
            Err(ManagerError::Connect(ConnectError::Auth {
                error: AuthError::Exhausted { .. },
                ..
            }))
        ),
        "{result:?}"
    );
}
