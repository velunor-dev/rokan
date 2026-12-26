//! Both hosts create independent synthetic vaults. Export only password-wrapped
//! slots belonging to the actual backup. Verify persisted paths before SSH
//! applies local defaults, after the app has released the data lock.
//! New-device restore installs a direct slot on restart. Only the source
//! uses the fixture password. Keep its recovery words in memory.

use super::support::{draft, secret};
use rokan_app::app::{App, Inspected, RecoveryKey};
use rokan_core::connections::{AuthRef, SecretChange};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::KeyStore;
use rokan_core::ssh::policy::native_path;
use rokan_core::vault::backup::{read_bounded, read_header};
use rokan_core::vault::keychain::Unlock;
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_core::vault::password::Params;
use rokan_core::vault::slots::SlotList;
use std::path::Path;
use std::sync::Arc;

type Error = Box<dyn std::error::Error>;

pub const SLOTS: &[u8] = include_bytes!("../fixtures/backup/mac.slots");
pub const PASSWORD: &str = "rokan-fixture-1";
pub const MAC: [&str; 2] = ["/Users/fixture/.ssh/agent.sock", "/Users/fixture/.ssh/known_hosts"];
pub const WIN: [&str; 2] = [r"\\.\pipe\openssh-ssh-agent", r"C:\Users\fixture\.ssh\known_hosts"];

fn open(data: &Path, store: Arc<dyn KeyStore>) -> Result<Vault, Error> {
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(data)?, store)? else {
        return Err("missing fixture root".into());
    };
    Ok(vault)
}

pub fn seed(data: &Path, store: Arc<dyn KeyStore>, [agent, hosts]: [&str; 2]) -> Result<(), Error> {
    let vault = open(data, store)?;
    let chain = vault.keychain();
    chain.protect(&chain.unlock(Unlock::Stored)?, Some((PASSWORD.as_bytes(), Params::calibrate())))?;
    let mut alpha = draft("alpha", "10.0.0.1", 22, vec![AuthRef::Password]);
    alpha.user = "root".into();
    vault.save_connection(None, alpha, None, secret("alpha-secret"), SecretChange::Keep)?;
    let mut beta = draft("beta", "10.0.0.2", 22, vec![AuthRef::AgentPath(agent.into())]);
    beta.known_hosts = Some(vec![hosts.into()]);
    vault.create_connection(beta)?;
    let key = vault.generate_ed25519("fixture")?;
    vault.create_connection(draft("gamma", "10.0.0.3", 22, vec![AuthRef::Key(key.id)]))?;
    Ok(())
}

pub fn write_slots(store: &dyn KeyStore, backup: &Path, sidecar: &Path) -> Result<(), Error> {
    let header = read_header(&read_bounded(backup)?)?;
    let bytes = store.load()?.ok_or("missing fixture slots")?;
    let slots = SlotList::decode(&bytes)?;
    if slots.password_slot().is_none() || slots.vault_id != header.vault_id || slots.root_key_id != header.root_key_id {
        return Err("expected password slots matching the exported vault".into());
    }
    std::fs::write(sidecar, bytes)?;
    Ok(())
}

pub async fn stage(app: &App, path: &Path) -> Result<(), Error> {
    let Inspected::Ready { token, same_root: true, .. } = app.inspect_backup(path.display().to_string(), Some(PASSWORD.into()), None).await? else {
        return Err("fixture password did not open the backup".into());
    };
    app.restore_backup(token).await?;
    Ok(())
}

pub async fn stage_new_device(app: &App, path: &Path, source: RecoveryKey, item: &dyn KeyStore) -> Result<String, Error> {
    if app.recovery_words(None).await?.root_id == source.root_id || item.load()?.is_some() {
        return Err("expected a fresh destination with an independent root".into());
    }
    let path = path.display().to_string();
    if !matches!(app.inspect_backup(path.clone(), Some(PASSWORD.into()), None).await?, Inspected::NeedsWords) {
        return Err("expected recovery words request".into());
    }
    let Inspected::Ready { token, same_root: false, .. } = app.inspect_backup(path, None, Some(source.words)).await? else {
        return Err("expected a different root after recovery inspection".into());
    };
    app.restore_backup(token).await?;
    if item.load()?.is_none() {
        return Err("missing staged restore item".into());
    }
    Ok(source.root_id)
}

pub async fn check_restart(app: &App, root: &str, item: &dyn KeyStore) -> Result<(), Error> {
    if item.load()?.is_some() {
        return Err("restore item still present after restart".into());
    }
    if app.recovery_words(None).await?.root_id != root {
        return Err("restart did not install the source root".into());
    }
    Ok(())
}

pub fn verify(data: &Path, store: Arc<dyn KeyStore>, paths: [&str; 2]) -> Result<(), Error> {
    let mut vault = open(data, store)?;
    let unlocked = vault.keychain().unlock(Unlock::Password(PASSWORD.as_bytes()))?;
    vault.set_key(unlocked.root())?;
    verify_records(&vault, paths)
}

pub fn verify_new_device(data: &Path, store: Arc<dyn KeyStore>) -> Result<(), Error> {
    verify_records(&open(data, store)?, MAC)
}

fn verify_records(vault: &Vault, paths: [&str; 2]) -> Result<(), Error> {
    let mut profiles = vault.list_connections()?;
    profiles.sort_by(|a, b| a.name.cmp(&b.name));
    let [alpha, beta, gamma] = profiles.as_slice() else {
        return Err("unexpected restored host count".into());
    };
    if alpha.name != "alpha"
        || alpha.host != "10.0.0.1"
        || alpha.user != "root"
        || alpha.auth != [AuthRef::Password]
        || !vault.connection_password_matches(alpha.id, "alpha-secret")?
    {
        return Err("restored alpha login mismatch".into());
    }
    let ([AuthRef::AgentPath(agent)], Some([hosts])) = (beta.auth.as_slice(), beta.known_hosts.as_deref()) else {
        return Err("missing restored beta paths".into());
    };
    let restored = [agent.as_path(), hosts.as_path()];
    if beta.name != "beta" || beta.host != "10.0.0.2" || restored != paths.map(Path::new) {
        return Err("restored beta paths changed".into());
    }
    let local = if cfg!(windows) { WIN } else { MAC };
    for path in restored {
        if native_path(path, std::env::consts::OS) != (paths == local) {
            return Err("unexpected restored path policy".into());
        }
    }
    let keys = vault.list_keys()?;
    let [key] = keys.as_slice() else {
        return Err("unexpected restored key count".into());
    };
    if gamma.name != "gamma" || gamma.host != "10.0.0.3" || gamma.auth != [AuthRef::Key(key.id)] || key.algorithm != "ssh-ed25519" {
        return Err("restored gamma key mismatch".into());
    }
    let signing = vault.private_key(key.id)?;
    if signing.public_key().to_openssh()? != key.public_openssh {
        return Err("restored public key mismatch".into());
    }
    let signature = signing.sign("rokan-fixture", Default::default(), b"interop")?;
    signing.public_key().verify("rokan-fixture", b"interop", &signature)?;
    Ok(())
}
