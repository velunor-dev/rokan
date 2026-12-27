//! The item in the default keyring of the Secret Service (GNOME Keyring, KWallet), found by its service and user.
//!
//! A locked keyring is unlocked before the search, because a service may list nothing from a locked one, and a missing
//! item would then look like a lost root. The service shows its own prompt and the call waits for the answer.
//! Only a bus that cannot be reached, or one that neither runs nor can start the service, counts as absent. Any other
//! failure is an error, so that a passing fault never leads to a second root in a file.
//! Never format a service error: it can carry item bytes. Only the names of D-Bus errors are passed on.
//! These calls block on D-Bus. Never make them from an async task.
//! Every step has its own time limit, because the library limits neither the handshake with the bus nor a property
//! read. A step that may show a prompt waits as long as the user takes, and ends once the bus reports another owner of
//! the service's name, or none.
//! shortcut: the service has no compare-and-replace, so create and replace read then write under an in-process lock
//! and rely on the data-directory lock across processes. Use a system-wide lock for multiple instances.

use super::{KeyStore, KeyStoreError, PoisonError, REPLACE};
use oo7::Secret;
use oo7::dbus::{Collection, Error, Item, Service, ServiceError};
use oo7::zbus::connection::Builder;
use oo7::zbus::fdo::{self, DBusProxy};
use oo7::zbus::names::{OwnedBusName, WellKnownName};
use oo7::zbus::{self, Connection};
use std::io::ErrorKind;
use std::time::Duration;

const NAME: &str = "org.freedesktop.secrets";
const REPLY: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 30 });
const WATCH: Duration = Duration::from_secs(1);

pub struct SystemKeyStore {
    service: String,
    user: String,
}

struct Keyring {
    bus: Connection,
    service: Service,
}

pub fn secret_service_present() -> Result<bool, KeyStoreError> {
    run(async {
        let Some(bus) = connect().await? else { return Ok(false) };
        let proxy = answered(DBusProxy::new(&bus)).await?;
        let known = |names: Vec<OwnedBusName>| names.iter().any(|name| name.as_str() == NAME);
        Ok(known(answered(proxy.list_names()).await?) || known(answered(proxy.list_activatable_names()).await?))
    })
}

fn run<T>(work: impl Future<Output = Result<T, KeyStoreError>>) -> Result<T, KeyStoreError> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    runtime.map_err(|e| KeyStoreError::Unavailable(e.kind().to_string()))?.block_on(work)
}

async fn answered<T, E: Into<Error>>(step: impl Future<Output = Result<T, E>>) -> Result<T, KeyStoreError> {
    match tokio::time::timeout(REPLY, step).await {
        Ok(result) => result.map_err(|e| map_error(e.into())),
        Err(_) => Err(KeyStoreError::Unavailable("no answer from the session bus or the secret service".into())),
    }
}

async fn connect() -> Result<Option<Connection>, KeyStoreError> {
    answered(async {
        match Builder::session().method_timeout(REPLY).build().await {
            Err(e) if no_bus(&e) => Ok(None),
            bus => bus.map(Some),
        }
    })
    .await
}

fn no_bus(e: &zbus::Error) -> bool {
    match e {
        zbus::Error::Address(_) => true,
        zbus::Error::Connection(e, _) => matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused),
        _ => false,
    }
}

impl Keyring {
    async fn prompted<T>(&self, step: impl Future<Output = Result<T, Error>>) -> Result<T, KeyStoreError> {
        let proxy = answered(DBusProxy::new(&self.bus)).await?;
        let owner = || answered(proxy.get_name_owner(WellKnownName::from_static_str_unchecked(NAME).into()));
        let first = owner().await?;
        let gone = async {
            while owner().await? == first {
                tokio::time::sleep(WATCH).await;
            }
            Err(KeyStoreError::Unavailable("the secret service restarted during the call".into()))
        };
        tokio::select! {
            biased;
            done = step => done.map_err(map_error),
            gone = gone => gone,
        }
    }

    async fn unlock(&self, collection: &Collection) -> Result<(), KeyStoreError> {
        if answered(collection.is_locked()).await? {
            self.prompted(collection.unlock(None)).await?;
            if answered(collection.is_locked()).await? {
                return Err(map_error(Error::Dismissed));
            }
        }
        Ok(())
    }
}

impl SystemKeyStore {
    pub fn new(service: &str, user: &str) -> Result<Self, KeyStoreError> {
        Ok(Self {
            service: service.to_owned(),
            user: user.to_owned(),
        })
    }

    fn attributes(&self) -> [(&str, &str); 2] {
        [("service", &self.service), ("user", &self.user)]
    }

    async fn find(&self, keyring: &Keyring) -> Result<Option<Item>, KeyStoreError> {
        let Some(collection) = answered(keyring.service.with_alias(Service::DEFAULT_COLLECTION)).await? else {
            return Ok(None);
        };
        keyring.unlock(&collection).await?;
        let mut items = answered(collection.search_items(&self.attributes())).await?;
        if items.len() > 1 {
            return Err(KeyStoreError::Unavailable("entry matches multiple items".into()));
        }
        let Some(item) = items.pop() else { return Ok(None) };
        if answered(item.is_locked()).await? {
            keyring.prompted(item.unlock(None)).await?;
        }
        Ok(Some(item))
    }

    fn with_item<T>(&self, work: impl AsyncFnOnce(&Keyring, Option<Item>) -> Result<T, KeyStoreError>) -> Result<T, KeyStoreError> {
        run(async {
            let bus = connect().await?.ok_or_else(|| KeyStoreError::Unavailable("no session bus".into()))?;
            let service = answered(Service::new_with_connection(&bus)).await?;
            let keyring = Keyring { bus, service };
            let item = self.find(&keyring).await?;
            work(&keyring, item).await
        })
    }
}

impl KeyStore for SystemKeyStore {
    fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
        self.with_item(async |_, item| match item {
            Some(item) => Ok(Some(answered(item.secret()).await?.as_bytes().to_vec())),
            None => Ok(None),
        })
    }

    fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
        let _serial = REPLACE.lock().unwrap_or_else(PoisonError::into_inner);
        self.with_item(async |keyring, item| {
            if item.is_some() {
                return Err(KeyStoreError::Exists);
            }
            let collection = keyring.prompted(keyring.service.default_collection()).await?;
            keyring.unlock(&collection).await?;
            let label = format!("{}/{}", self.service, self.user);
            let attributes = self.attributes();
            let created = collection.create_item(&label, &attributes, Secret::blob(bytes), false, None);
            keyring.prompted(created).await.map(drop)
        })
    }

    fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError> {
        let _serial = REPLACE.lock().unwrap_or_else(PoisonError::into_inner);
        self.with_item(async |_, item| {
            let item = item.ok_or(KeyStoreError::Changed)?;
            if answered(item.secret()).await?.as_bytes() != expected {
                return Err(KeyStoreError::Changed);
            }
            answered(item.set_secret(Secret::blob(bytes))).await
        })
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        let _serial = REPLACE.lock().unwrap_or_else(PoisonError::into_inner);
        self.with_item(async |keyring, item| match item {
            Some(item) => keyring.prompted(item.delete(None)).await,
            None => Ok(()),
        })
    }
}

fn map_error(e: Error) -> KeyStoreError {
    let unavailable = |m: &str| KeyStoreError::Unavailable(m.to_owned());
    match e {
        Error::Dismissed => KeyStoreError::Rejected("keyring prompt dismissed".into()),
        Error::Service(ServiceError::ZBus(e)) | Error::ZBus(e) => match e {
            zbus::Error::Connection(..) | zbus::Error::Address(_) => unavailable("no session bus"),
            zbus::Error::MethodError(name, ..) => unavailable(name.as_str()),
            zbus::Error::FDO(e) => match *e {
                fdo::Error::AccessDenied(_) => KeyStoreError::Rejected("access denied by the bus".into()),
                fdo::Error::ServiceUnknown(_) | fdo::Error::NameHasNoOwner(_) => unavailable("no secret service"),
                _ => unavailable("secret service call failed"),
            },
            _ => unavailable("secret service call failed"),
        },
        Error::Service(ServiceError::IsLocked(_)) => unavailable("keyring is locked"),
        Error::Service(_) | Error::Deleted | Error::NotFound(_) => unavailable("keyring item changed during the call"),
        _ => unavailable("secret service failure"),
    }
}

/// Only in a container, with a keyring of its own:
/// `dbus-run-session -- sh -c 'printf pw | gnome-keyring-daemon --unlock --components=secrets && timeout 300 cargo test -p rokan-core --lib secret_service -- --ignored --test-threads=1'`
#[cfg(test)]
mod tests {
    use super::*;
    use crate::keystore::tests::follows_the_contract;
    use futures_util::StreamExt;
    use oo7::zbus::wire::{ObjectPath, Variant};
    use oo7::zbus::{MessageStream, block_on};
    use std::collections::HashMap;
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{Receiver, channel};
    use std::thread;

    const ADDRESS: &str = "DBUS_SESSION_BUS_ADDRESS";

    struct Env(Vec<(&'static str, Option<std::ffi::OsString>)>);

    impl Env {
        fn set(values: &[(&'static str, Option<&str>)]) -> Self {
            let old = values.iter().map(|(name, _)| (*name, std::env::var_os(name))).collect();
            for (name, value) in values {
                match value {
                    Some(value) => unsafe { std::env::set_var(name, value) },
                    None => unsafe { std::env::remove_var(name) },
                }
            }
            Self(old)
        }
    }

    impl Drop for Env {
        fn drop(&mut self) {
            for (name, value) in &self.0 {
                match value {
                    Some(value) => unsafe { std::env::set_var(name, value) },
                    None => unsafe { std::env::remove_var(name) },
                }
            }
        }
    }

    struct Bus {
        daemon: Child,
        address: String,
        _dir: tempfile::TempDir,
    }

    impl Bus {
        fn new(service: Option<&str>) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().display();
            if let Some(exec) = service {
                fs::write(
                    dir.path().join(format!("{NAME}.service")),
                    format!("[D-BUS Service]\nName={NAME}\nExec={exec}\n"),
                )
                .unwrap();
            }
            let config = dir.path().join("bus.conf");
            let policy = r#"<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy>"#;
            fs::write(
                &config,
                format!("<busconfig><type>session</type><listen>unix:dir={path}</listen><servicedir>{path}</servicedir>{policy}</busconfig>"),
            )
            .unwrap();
            let mut daemon = Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--print-address"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut address = String::new();
            BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
            Self {
                daemon,
                address: address.trim().to_owned(),
                _dir: dir,
            }
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    fn store() -> SystemKeyStore {
        SystemKeyStore::new("Rokan.test", &uuid::Uuid::from_u128(std::process::id().into()).to_string()).unwrap()
    }

    /// A service with a locked keyring. It never answers `mute`, and leaves the bus once its prompt is shown.
    fn fake_service(bus: &Bus, mute: &'static str) -> Receiver<()> {
        let address = bus.address.clone();
        let (ready, started) = channel();
        let (shown, prompted) = channel();
        thread::spawn(move || {
            block_on(async {
                let bus = Builder::address(address.as_str()).name(NAME).build().await.unwrap();
                let mut calls = MessageStream::from(&bus);
                ready.send(()).unwrap();
                let path = |path: &'static str| ObjectPath::try_from(path).unwrap();
                while let Some(Ok(call)) = calls.next().await {
                    let header = call.header();
                    let sent = match header.member().map(|member| member.as_str()).unwrap_or_default() {
                        member if member == mute => Ok(()),
                        "OpenSession" => match call.body().deserialize::<(&str, Variant<'_>)>().unwrap().0 {
                            "plain" => bus.reply(&header, &(Variant::from(""), path("/session"))).await,
                            _ => bus.reply_error(&header, "org.freedesktop.DBus.Error.NotSupported", &"").await,
                        },
                        "ReadAlias" => bus.reply(&header, &path("/keyring")).await,
                        "GetAll" => bus.reply(&header, &HashMap::from([("Locked", Variant::from(true))])).await,
                        "Get" => bus.reply(&header, &(Variant::from(true),)).await,
                        "Unlock" => bus.reply(&header, &(Vec::<ObjectPath<'_>>::new(), path("/prompt"))).await,
                        "Prompt" => {
                            bus.reply(&header, &()).await.unwrap();
                            shown.send(()).unwrap();
                            return thread::sleep(Duration::from_millis(200));
                        }
                        _ => Ok(()),
                    };
                    sent.unwrap();
                }
            })
        });
        started.recv().unwrap();
        prompted
    }

    fn ends<T: Send + 'static>(call: impl FnOnce() -> T + Send + 'static) -> T {
        let (done, result) = channel();
        thread::spawn(move || done.send(call()));
        result.recv_timeout(REPLY * 5).expect("the call is still waiting")
    }

    fn lock_default() {
        block_on(async {
            let service = Service::new().await.unwrap();
            service.default_collection().await.unwrap().lock(None).await.unwrap();
        });
    }

    #[test]
    #[ignore = "needs an unlocked keyring on a private session bus, and locks it"]
    fn secret_service_follows_the_keystore_contract() {
        assert_eq!(secret_service_present(), Ok(true));
        let store = store();
        assert!(!store.password_only());
        follows_the_contract(&store);
        store.create(b"kept").unwrap();
        let other = SystemKeyStore::new("Rokan.test", "vault-restore").unwrap();
        assert_eq!(other.load(), Ok(None));
        store.delete().unwrap();

        lock_default();
        assert_eq!(secret_service_present(), Ok(true));
        for result in [store.load().map(drop), store.create(b"item"), store.replace(b"item", b"new"), store.delete()] {
            assert!(matches!(result, Err(KeyStoreError::Unavailable(_) | KeyStoreError::Rejected(_))), "{result:?}");
        }
    }

    #[test]
    #[ignore = "changes the session bus address of the process"]
    fn a_failing_service_is_not_absence() {
        let broken = Bus::new(Some("/bin/false"));
        let _env = Env::set(&[(ADDRESS, Some(&broken.address))]);
        assert_eq!(secret_service_present(), Ok(true));
        assert!(matches!(store().load(), Err(KeyStoreError::Unavailable(_))));
    }

    #[test]
    #[ignore = "changes the session bus address of the process"]
    fn no_session_bus_means_absent() {
        let empty = tempfile::tempdir().unwrap();
        let runtime = empty.path().to_str().unwrap();
        let bare = Bus::new(None);
        for address in [None, Some("unix:path=/nonexistent/bus"), Some("disabled:"), Some(bare.address.as_str())] {
            let _env = Env::set(&[(ADDRESS, address), ("XDG_RUNTIME_DIR", Some(runtime))]);
            assert_eq!(secret_service_present(), Ok(false), "{address:?}");
            assert!(matches!(store().load(), Err(KeyStoreError::Unavailable(_))), "{address:?}");
        }
    }

    #[test]
    #[ignore = "changes the session bus address of the process"]
    fn a_silent_bus_is_an_error_and_not_absence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bus");
        let _silent = UnixListener::bind(&path).unwrap();
        let _env = Env::set(&[(ADDRESS, Some(&format!("unix:path={}", path.display())))]);
        assert!(matches!(ends(secret_service_present), Err(KeyStoreError::Unavailable(_))));
        assert!(matches!(ends(|| store().load()), Err(KeyStoreError::Unavailable(_))));
    }

    fn fails_with_a_service_silent_on(mute: &'static str) {
        let bus = Bus::new(None);
        let prompted = fake_service(&bus, mute);
        let _env = Env::set(&[(ADDRESS, Some(&bus.address))]);
        assert_eq!(ends(secret_service_present), Ok(true));
        let loaded = ends(|| store().load());
        assert!(matches!(loaded, Err(KeyStoreError::Unavailable(_))), "{loaded:?}");
        assert_eq!(prompted.try_recv().is_ok(), mute.is_empty(), "{loaded:?}");
    }

    #[test]
    #[ignore = "changes the session bus address of the process"]
    fn a_service_that_ignores_a_call_does_not_hang() {
        fails_with_a_service_silent_on("OpenSession");
    }

    #[test]
    #[ignore = "changes the session bus address of the process"]
    fn a_service_that_ignores_a_property_read_does_not_hang() {
        fails_with_a_service_silent_on("GetAll");
    }

    #[test]
    #[ignore = "changes the session bus address of the process"]
    fn a_service_that_exits_during_its_prompt_does_not_hang() {
        fails_with_a_service_silent_on("");
    }
}
