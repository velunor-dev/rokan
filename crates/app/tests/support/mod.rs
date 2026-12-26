//! Shared real backend fixtures use temporary home and data directories, memory key stores,
//! in-process SSH and bounded waits. No platform credential store or user configuration.

mod connection;
pub use connection::{draft, secret};

use rokan_app::app::{App, BootState, Listener, ModelId, SystemInfo};
use rokan_app::backend::real::{RealBackend, RealConfig};
use rokan_app::backend::{Backend, BoxFuture, OpenState, TerminalLink};
use rokan_core::connections::{ConnectionDraft, ConnectionProfile, SecretChange};
use rokan_core::forwards::{ForwardDraft, ForwardKind};
use rokan_core::import::{ImportChoices, ImportGroup, ImportPreview, KeyChoice, KeyState};
use rokan_core::keystore::{KeyStore, MemoryKeyStore};
use rokan_core::ssh::{Endpoint, FileError, HostKeyPrompt, KbdRequest, TransferEvent, UserPrompts};
use rokan_ssh_testkit::ServerConfig;
use rokan_term::palette::Palette;
use rokan_term::session::{OutboundRx, TermEvent, TermSize, Terminal, outbound_channel};
use ssh_key::PublicKey;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use uuid::Uuid;
use zeroize::Zeroizing;

pub const WAIT: Duration = Duration::from_secs(10);
const SIZE: TermSize = TermSize {
    cols: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};

pub struct NoPrompts;

impl UserPrompts for NoPrompts {
    fn confirm_new_host_key<'a>(&'a self, _: &'a HostKeyPrompt) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }

    fn password<'a>(&'a self, _: Uuid, _: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>> {
        Box::pin(async { None })
    }

    fn keyboard_interactive<'a>(&'a self, _: Uuid, _: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>> {
        Box::pin(async { None })
    }

    fn banner(&self, _: Uuid, _: Uuid, _: &str) {}
}

pub struct Env {
    pub data: TempDir,
    pub home: TempDir,
    pub keystore: Arc<MemoryKeyStore>,
    pub restore_item: Arc<MemoryKeyStore>,
    pub shell_args: Vec<String>,
}

impl Env {
    pub(super) fn new() -> Env {
        Env {
            data: tempfile::tempdir().unwrap(),
            home: tempfile::tempdir().unwrap(),
            keystore: Arc::new(MemoryKeyStore::new()),
            restore_item: Arc::new(MemoryKeyStore::new()),
            shell_args: Vec::new(),
        }
    }

    pub fn config(&self) -> RealConfig {
        let keystore: Arc<dyn KeyStore> = self.keystore.clone();
        RealConfig {
            tools_endpoint: self.data.path().join("tools.sock"),
            data_dir: self.data.path().to_owned(),
            home: self.home.path().to_owned(),
            agents: None,
            keystore: Ok(keystore),
            restore_item: Ok(self.restore_item.clone()),
            local_user: Some("tester".into()),
            shell: "/bin/sh".into(),
            shell_args: self.shell_args.clone(),
        }
    }

    pub fn backend(&self) -> Arc<RealBackend> {
        RealBackend::new(self.config(), Handle::current())
    }

    pub async fn ready(&self) -> Arc<RealBackend> {
        let backend = self.backend();
        backend.lock_data_dir().await.unwrap();
        assert!(matches!(
            backend.open_vault(Arc::new(NoPrompts)).await.unwrap(),
            OpenState::Ready { locked: false, .. }
        ));
        backend
    }
}

pub async fn create(backend: &RealBackend, draft: ConnectionDraft, password: SecretChange) -> ConnectionProfile {
    backend.save_connection(None, draft, None, password, SecretChange::Keep).await.unwrap()
}

pub fn terminal() -> (Arc<Terminal>, OutboundRx, UnboundedReceiver<TermEvent>) {
    let (tx, rx) = outbound_channel(1024);
    let (events, received) = unbounded_channel();
    let terminal = Terminal::new(
        SIZE,
        Palette::default(),
        100,
        tx,
        Box::new(move |event| {
            let _ = events.send(event);
        }),
    );
    (terminal, rx, received)
}

pub fn screen(terminal: &Terminal) -> String {
    let frame = terminal.acquire().unwrap();
    let cols = usize::from(frame.header().cols);
    frame
        .cells()
        .chunks(cols)
        .map(|row| row.iter().map(|cell| char::from_u32(cell.ch).unwrap_or(' ')).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

pub async fn until(what: &str, limit: Duration, done: impl Fn() -> bool) {
    let deadline = Instant::now() + limit;
    while !done() {
        assert!(Instant::now() < deadline, "{what} not reached within {limit:?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

pub async fn close(link: Box<dyn TerminalLink>) {
    let closing = tokio::task::spawn_blocking(move || link.close());
    tokio::time::timeout(Duration::from_secs(5), closing)
        .await
        .expect("close took over 5 s")
        .unwrap();
}

pub fn endpoint(port: u16) -> Endpoint {
    Endpoint {
        host: "127.0.0.1".into(),
        port,
    }
}

pub fn host_key() -> PublicKey {
    ServerConfig::default().host_key.public_key().clone()
}

pub fn write_config(home: &Path, text: &str) -> std::path::PathBuf {
    let dir = home.join(".ssh");
    fs::create_dir_all(&dir).unwrap();
    let config = dir.join("config");
    fs::write(&config, text).unwrap();
    config
}

pub fn choices(preview: &ImportPreview, passphrase: Option<&str>) -> ImportChoices {
    ImportChoices {
        actions: preview.items.iter().map(|item| (item.index, item.default_action)).collect(),
        keys: preview
            .keys
            .iter()
            .filter_map(|key| match &key.state {
                KeyState::Importable { fingerprint, .. } => Some(KeyChoice {
                    path: key.path.clone(),
                    fingerprint: fingerprint.clone(),
                    vault_key: None,
                    import: true,
                    passphrase: passphrase.map(|value| Zeroizing::new(value.into())),
                }),
                _ => None,
            })
            .collect(),
        group: ImportGroup::Keep,
    }
}

pub async fn finished(events: &mut UnboundedReceiver<TransferEvent>) -> Result<(), FileError> {
    let finish = async {
        loop {
            if let TransferEvent::Finished(result) = events.recv().await.expect("events closed before Finished") {
                return result;
            }
        }
    };
    tokio::time::timeout(WAIT, finish).await.expect("no Finished within 10 s")
}

pub fn forward_draft(connection: Uuid, kind: ForwardKind, port: u16, target_port: u16) -> ForwardDraft {
    ForwardDraft {
        connection,
        name: "fwd".into(),
        kind,
        bind: "127.0.0.1".into(),
        port,
        target_host: "127.0.0.1".into(),
        target_port,
        auto_start: false,
    }
}

pub struct Quiet;

impl Listener for Quiet {
    fn changed(&self, _: ModelId) {}

    fn clipboard(&self, _: String, _: u64, _: String) {}
}

pub fn system() -> SystemInfo {
    SystemInfo {
        locale: "en-US".into(),
        preferred_scale: 100,
    }
}

pub async fn booted(backend: Arc<dyn Backend>) -> Arc<App> {
    let app = App::with_backend(backend, Arc::new(Quiet), Handle::current());
    app.start(system());
    until("boot finished", WAIT, || app.state().boot != BootState::Starting).await;
    assert_eq!(app.state().boot, BootState::Ready);
    app
}
