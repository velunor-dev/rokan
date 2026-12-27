//! Mirror Updates.swift. Only the signed download is launched. The installed setup.exe
//! distinguishes an installation from a portable build; update/linux.rs says how Linux does it. A single owner
//! serializes downloads.
//! Mock recording runs an immediate check and uses the same relaunch gate as the About button.
//! `newer` is the last newer version found. It outlives a check or a failure, which carry no version, so the top bar
//! button stays while either is on screen; only a check that finds nothing newer clears it.
//! Before a download the installers of other versions are deleted. One that is still running stays until the next time.
//! A request ends when the server stays silent for a minute, however long the whole download takes.
use crate::{overview::arg, settings::SettingsView};
use gpui_kit::{App, Context, Window};
use rokan_app::{
    i18n::{current_language, t},
    update::{HiddenUpdate, UpdateButton, UpdateStage, update_button},
};
use rokan_update::{FeedItem, UpdateError};
#[cfg(any(feature = "e2e", all(test, unix)))]
use std::io::Write;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[cfg(target_os = "linux")]
mod linux;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

trait Backend: Send + Sync {
    fn check(&self) -> Result<Option<FeedItem>, UpdateError>;
    fn download(&self, item: &FeedItem, progress: &dyn Fn(u64, u64)) -> Result<PathBuf, UpdateError>;
    fn install(&self, path: &Path, relaunch: bool) -> std::io::Result<()>;
    /// What the user runs to update when the system's package manager does it. Then nothing is downloaded here.
    fn command(&self) -> Option<&str> {
        None
    }
}

#[cfg(any(windows, target_os = "linux", test))]
mod source {
    use super::*;
    #[cfg(any(windows, test))]
    use crate::launch;
    #[cfg(windows)]
    use crate::os::installation::{install_dir, local_data};
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use rokan_https::{Client, Method, Request};

    pub(super) struct Source {
        key: [u8; 32],
        feed: String,
        client: Client,
    }

    impl Source {
        #[cfg(any(windows, target_os = "linux"))]
        pub(super) fn embedded() -> Option<Self> {
            Self::new(option_env!("ROKAN_ED_PUBLIC_KEY")?, option_env!("ROKAN_FEED_URL")?, true)
        }

        pub(super) fn new(key: &str, feed: &str, installed: bool) -> Option<Self> {
            if !installed {
                return None;
            }
            let key = STANDARD.decode(key).ok()?.try_into().ok()?;
            let (scheme, rest) = feed.split_once("://")?;
            let authority = rest.split('/').next()?;
            let client = match scheme {
                "https" if !authority.is_empty() => Client::new(webpki_roots::TLS_SERVER_ROOTS.iter().cloned().collect(), Duration::from_secs(60)),
                "http" => {
                    let (host, port) = authority.split_once(':').unwrap_or((authority, "80"));
                    if !matches!(host, "localhost" | "127.0.0.1") {
                        return None;
                    }
                    Client::plain_local(port.parse().ok()?)
                }
                _ => return None,
            };
            Some(Self {
                key,
                feed: feed.into(),
                client: client.idle(),
            })
        }

        pub(super) fn latest(&self, system: &str) -> Result<Option<FeedItem>, UpdateError> {
            let response = self
                .client
                .request(Request {
                    method: Method::Get,
                    url: &self.feed,
                    headers: &[],
                    body: &[],
                })
                .map_err(|_| UpdateError::Network)?;
            if response.status != 200 {
                return Err(UpdateError::Network);
            }
            let xml = rokan_update::verify_feed(&response.body, &self.key)?;
            let items = rokan_update::parse_feed(xml)?;
            let os = cfg!(target_os = "linux").then(|| format!("linux-{}", std::env::consts::ARCH));
            Ok(rokan_update::newest(&items, &VERSION.parse()?, system, os.as_deref()).cloned())
        }

        #[cfg(any(windows, target_os = "linux"))]
        pub(super) fn fetch(&self, item: &FeedItem, dir: &Path, progress: &dyn Fn(u64, u64)) -> Result<PathBuf, UpdateError> {
            remove_old_installers(dir, &item.url);
            rokan_update::download(&self.client, item, &self.key, dir, progress, &Default::default())
        }
    }

    #[cfg(windows)]
    pub(super) fn installed() -> Result<Arc<dyn Backend>, &'static str> {
        let source = Source::embedded().ok_or(rokan_app::update::update_reason(false, false))?;
        let installed = || {
            let dir = install_dir(&local_data().ok()?);
            let exe = std::env::current_exe().ok()?;
            Some(exe.parent()?.canonicalize().ok()? == dir.canonicalize().ok()? && dir.join("setup.exe").is_file())
        };
        if installed() != Some(true) {
            return Err(rokan_app::update::update_reason(true, false));
        }
        Ok(Arc::new(source))
    }

    #[cfg(any(windows, test))]
    pub(super) fn installer(path: &Path, relaunch: bool) -> std::process::Command {
        let mut setup = std::process::Command::new(path);
        setup.args([launch::UPDATE, launch::WAIT]).arg(std::process::id().to_string());
        if relaunch {
            setup.arg(launch::RELAUNCH);
        }
        setup
    }

    pub(super) fn remove_old_installers(dir: &Path, url: &str) {
        for file in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            let name = name.strip_suffix(".part").unwrap_or(&name);
            if name.starts_with("Rokan-") && (name.ends_with("-setup.exe") || name.ends_with(".tar.gz")) && !url.ends_with(name) {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }

    #[cfg(windows)]
    impl Backend for Source {
        fn check(&self) -> Result<Option<FeedItem>, UpdateError> {
            use windows_sys::{Wdk::System::SystemServices::RtlGetVersion, Win32::System::SystemInformation::OSVERSIONINFOW};
            let mut v: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
            v.dwOSVersionInfoSize = size_of::<OSVERSIONINFOW>() as u32;
            if unsafe { RtlGetVersion(&mut v) } != 0 {
                return Err(UpdateError::Version);
            }
            self.latest(&format!("{}.{}.{}", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber))
        }

        fn download(&self, item: &FeedItem, progress: &dyn Fn(u64, u64)) -> Result<PathBuf, UpdateError> {
            let dir = local_data()
                .map_err(|_| UpdateError::File)?
                .join(if cfg!(debug_assertions) { "Rokan Dev" } else { "Rokan" })
                .join("updates");
            self.fetch(item, &dir, progress)
        }

        fn install(&self, path: &Path, relaunch: bool) -> std::io::Result<()> {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
            installer(path, relaunch)
                .creation_flags(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB | CREATE_NEW_PROCESS_GROUP)
                .spawn()?;
            Ok(())
        }
    }
}

#[derive(Default)]
pub enum State {
    #[default]
    Unsupported,
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
        notes: String,
    },
    Downloading {
        done: u64,
        total: u64,
    },
    Ready {
        version: String,
        path: PathBuf,
    },
    Failed(&'static str),
}

#[derive(Default)]
pub struct Updates {
    pub state: State,
    pub unsupported_reason: Option<&'static str>,
    backend: Option<Arc<dyn Backend>>,
    item: Option<Arc<FeedItem>>,
    download_error: Option<&'static str>,
    setup_error: Option<String>,
    newer: Option<String>,
    #[cfg(feature = "e2e")]
    record: Option<PathBuf>,
    pub relaunch: bool,
    pub waiting_for_import: bool,
}

impl Updates {
    fn new(backend: Option<Arc<dyn Backend>>, _record: Option<PathBuf>) -> Self {
        let state = if backend.is_some() { State::Idle } else { State::Unsupported };
        Self {
            state,
            backend,
            #[cfg(feature = "e2e")]
            record: _record,
            ..Default::default()
        }
    }

    #[cfg(feature = "e2e")]
    fn note(&self, line: std::fmt::Arguments<'_>) {
        if let Some(path) = &self.record {
            let result = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut f| writeln!(f, "{line}"));
            if let Err(error) = result {
                eprintln!("update record: {error}");
            }
        }
    }

    pub fn error(&self) -> Option<String> {
        match self.state {
            State::Failed(id) => Some(match &self.setup_error {
                Some(said) => format!("{}\n{said}", t(id)),
                None => t(id),
            }),
            _ => self.download_error.map(t),
        }
    }

    pub fn preview(&mut self, downloading: bool) {
        self.item = Some(Arc::new(FeedItem {
            version: "0.1.1".parse().unwrap(),
            os: None,
            url: String::new(),
            length: 32 * 1024 * 1024,
            signature: [0; 64],
            minimum_system: None,
            published: None,
            notes: vec![
                ("en".into(), "# Rokan 0.1.1\n\n- Windows updates\n- Tray and notifications".into()),
                ("zh-Hans".into(), "# Rokan 0.1.1\n\n- Windows 应用内更新\n- 托盘和系统通知".into()),
            ],
        }));
        if downloading {
            self.state = State::Downloading {
                done: 12 * 1024 * 1024,
                total: 32 * 1024 * 1024,
            };
        } else {
            self.available();
        }
    }

    pub fn version(&self) -> Option<String> {
        match &self.state {
            State::Available { version, .. } | State::Ready { version, .. } => Some(version.clone()),
            State::Downloading { .. } => self.item.as_ref().map(|item| item.version.to_string()),
            _ => None,
        }
    }

    pub fn button(&self, hidden: Option<HiddenUpdate>) -> Option<UpdateButton> {
        let stage = match self.state {
            State::Unsupported | State::Idle | State::UpToDate => return None,
            State::Available { .. } if self.download_error.is_some() => UpdateStage::Failed,
            State::Available { .. } => UpdateStage::Available,
            State::Checking => UpdateStage::Checking,
            State::Downloading { done, total } => UpdateStage::Downloading {
                percent: done.saturating_mul(100).checked_div(total).map(|percent| percent as u32),
            },
            State::Ready { .. } => UpdateStage::Ready,
            State::Failed(_) => UpdateStage::Failed,
        };
        update_button(stage, self.version().or_else(|| self.newer.clone()), hidden)
    }

    pub(crate) fn action(&self) -> Option<(String, bool)> {
        let label = match self.state {
            State::Unsupported => return None,
            State::Available { .. } | State::Downloading { .. } => arg("ui-update-to", "version", self.version().unwrap_or_default()),
            State::Ready { .. } => t("ui-update-install"),
            _ => t("ui-update-check"),
        };
        let running = matches!(self.state, State::Checking | State::Downloading { .. });
        Some((label, self.waiting_for_import || running))
    }

    /// Shown instead of the button once there is an update that the system installs.
    pub(crate) fn command(&self) -> Option<&str> {
        let backend = self.backend.as_ref().filter(|_| matches!(self.state, State::Available { .. }))?;
        backend.command()
    }

    pub(crate) fn downloads(&self) -> bool {
        self.action().is_some() && self.backend.as_ref().is_none_or(|b| b.command().is_none())
    }

    pub fn notes(&self) -> Option<&str> {
        if let Some(item) = &self.item {
            let lang = current_language();
            return [lang.as_str(), "en"]
                .into_iter()
                .find_map(|tag| item.notes.iter().find(|(key, _)| key == tag).map(|(_, text)| text.as_str()));
        }
        if let State::Available { notes, .. } = &self.state {
            Some(notes)
        } else {
            None
        }
    }

    fn available(&mut self) {
        let item = self.item.as_ref().unwrap();
        self.newer = Some(item.version.to_string());
        self.state = State::Available {
            version: item.version.to_string(),
            notes: self.notes().unwrap_or_default().into(),
        };
    }

    fn failed(&mut self, error: UpdateError) {
        #[cfg(feature = "e2e")]
        self.note(format_args!("cycle 1 {error:?}"));
        let id = match error {
            UpdateError::Signature => "ui-package-signature",
            UpdateError::Length => "error-file-mismatch",
            UpdateError::File => "error-file-local",
            _ => "ui-package-update-error",
        };
        if matches!(self.state, State::Downloading { .. }) {
            self.available();
            self.download_error = Some(id);
        } else {
            self.state = State::Failed(id);
            self.item = None;
        }
    }

    /// What the package's own installer said when it refused, shown on the About page below the failure.
    pub(crate) fn explained(&self) -> bool {
        self.setup_error.is_some()
    }

    pub fn install(&mut self, relaunch: bool) -> bool {
        let State::Ready { path, .. } = &self.state else {
            return true;
        };
        if let Err(error) = self.backend.as_ref().unwrap().install(path, relaunch) {
            #[cfg(feature = "e2e")]
            self.note(format_args!("cycle {} {error}", error.raw_os_error().unwrap_or(1)));
            self.setup_error = error.get_ref().map(|said| said.to_string());
            self.state = State::Failed("ui-package-update-error");
            self.item = None;
            return false;
        }
        #[cfg(feature = "e2e")]
        self.note(format_args!("cycle 0 "));
        true
    }
}

/// Opens the About page.
pub(crate) fn show(w: &mut Window, cx: &mut App) {
    let Some(shell) = crate::sheet::root(w, cx) else { return };
    shell.update(cx, |s, cx| {
        s.settings.update(cx, |s, cx| s.select("about", cx));
        s.show(Some(rokan_app::app::AppPage::Settings), w, cx);
    })
}

impl SettingsView {
    pub(crate) fn init_updates(&mut self, real: bool, cx: &mut Context<Self>) {
        #[cfg(not(feature = "e2e"))]
        let record: Option<PathBuf> = None;
        #[cfg(feature = "e2e")]
        let record = if real {
            None
        } else {
            std::env::var_os("ROKAN_UPDATE_TEST_RECORD").map(PathBuf::from)
        };
        if !real && record.is_none() {
            return;
        }
        #[cfg(target_os = "linux")]
        use linux::installed;
        #[cfg(windows)]
        use source::installed;
        #[cfg(any(windows, target_os = "linux"))]
        let backend = match installed() {
            Ok(source) => Some(source),
            Err(reason) => {
                self.updates.unsupported_reason = Some(reason);
                return;
            }
        };
        #[cfg(target_os = "macos")]
        let backend = None;
        self.updates = Updates::new(backend, record);
        self.start_updates(cx);
    }

    fn start_updates(&mut self, cx: &mut Context<Self>) {
        if self.updates.backend.is_none() {
            #[cfg(feature = "e2e")]
            self.updates.note(format_args!("launched {VERSION} unsupported"));
            return;
        }
        #[cfg(feature = "e2e")]
        self.updates.note(format_args!("launched {VERSION} idle"));
        #[cfg(feature = "e2e")]
        if self.updates.record.is_some() {
            self.check_updates(cx);
            return;
        }
        cx.spawn(async move |view, cx| {
            let mut delay = Duration::from_secs(60);
            loop {
                cx.background_executor().timer(delay).await;
                if view.update(cx, |s, cx| s.check_updates(cx)).is_err() {
                    break;
                }
                delay = Duration::from_secs(rokan_app::update::update_interval());
            }
        })
        .detach();
    }

    pub(crate) fn advance_update(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match self.updates.state {
            State::Available { .. } if self.updates.command().is_some() => w.defer(cx, show),
            State::Available { .. } => self.download_update(cx),
            State::Ready { .. } => w.defer(cx, crate::quit::relaunch),
            _ => self.check_updates(cx),
        }
    }

    pub(crate) fn check_updates(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.updates.state, State::Idle | State::UpToDate | State::Failed(_) | State::Available { .. }) {
            return;
        }
        let Some(backend) = self.updates.backend.clone() else {
            return;
        };
        self.updates.state = State::Checking;
        self.updates.download_error = None;
        self.updates.setup_error = None;
        self.updates.item = None;
        cx.notify();
        let work = cx.background_executor().spawn(async move { backend.check() });
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |s, cx| {
                match result {
                    Ok(Some(item)) => {
                        s.updates.item = Some(Arc::new(item));
                        s.updates.available();
                        let auto = s.store.read(cx).settings().update_auto_download;
                        #[cfg(feature = "e2e")]
                        let auto = auto || s.updates.record.is_some();
                        if auto && s.updates.downloads() {
                            s.download_update(cx);
                        }
                    }
                    Ok(None) => {
                        s.updates.state = State::UpToDate;
                        s.updates.newer = None;
                        #[cfg(feature = "e2e")]
                        s.updates.note(format_args!("cycle 0 "));
                    }
                    Err(error) => s.updates.failed(error),
                }
                cx.notify()
            });
        })
        .detach();
    }

    pub(crate) fn download_update(&mut self, cx: &mut Context<Self>) {
        use futures::{StreamExt as _, channel::mpsc};
        use std::cell::Cell;
        let State::Available { version, .. } = &self.updates.state else { return };
        let version = version.clone();
        let (Some(item), Some(backend)) = (self.updates.item.clone(), self.updates.backend.clone()) else {
            return;
        };
        self.updates.state = State::Downloading { done: 0, total: item.length };
        self.updates.download_error = None;
        cx.notify();
        let (tx, mut rx) = mpsc::unbounded();
        let work = cx.background_executor().spawn(async move {
            let last = Cell::new(0);
            backend.download(&item, &|done, total| {
                let percent = done.saturating_mul(100) / total;
                if last.replace(percent) != percent {
                    let _ = tx.unbounded_send((done, total));
                }
            })
        });
        cx.spawn(async move |view, cx| {
            while let Some((done, total)) = rx.next().await {
                if view
                    .update(cx, |s, cx| {
                        s.updates.state = State::Downloading { done, total };
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = work.await;
            let _ = view.update(cx, |s, cx| {
                match result {
                    Ok(path) => {
                        #[cfg(feature = "e2e")]
                        s.updates.note(format_args!("ready {version}"));
                        s.updates.state = State::Ready { version, path };
                        #[cfg(feature = "e2e")]
                        if s.updates.record.is_some() {
                            cx.defer(|cx| crate::main_window::with(cx, crate::quit::relaunch));
                        }
                    }
                    Err(error) => s.updates.failed(error),
                }
                cx.notify()
            });
        })
        .detach();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::source::Source;
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{live, open, shutdown},
    };
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use gpui_kit::{Entity, TestAppContext, VisualTestContext, test::TestWindowExt as _};
    use rokan_app::backend::mock::MockScenario;
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
    };

    #[derive(Default)]
    struct Fake {
        checks: AtomicUsize,
        installs: Mutex<Vec<bool>>,
        download_error: bool,
        spawn_error: bool,
        setup_error: Option<&'static str>,
        current: bool,
        command: Option<&'static str>,
    }

    impl Backend for Fake {
        fn check(&self) -> Result<Option<FeedItem>, UpdateError> {
            self.checks.fetch_add(1, SeqCst);
            Ok((!self.current).then_some(FeedItem {
                version: "9.0.0".parse().unwrap(),
                os: None,
                url: "https://example.org/setup.exe".into(),
                length: 100,
                signature: [0; 64],
                minimum_system: None,
                published: None,
                notes: vec![("en".into(), "# Notes".into())],
            }))
        }
        fn download(&self, _: &FeedItem, progress: &dyn Fn(u64, u64)) -> Result<PathBuf, UpdateError> {
            progress(50, 100);
            if self.download_error {
                Err(UpdateError::Signature)
            } else {
                Ok("setup.exe".into())
            }
        }
        fn install(&self, path: &Path, relaunch: bool) -> std::io::Result<()> {
            assert_eq!(path, Path::new("setup.exe"));
            self.installs.lock().unwrap().push(relaunch);
            if let Some(said) = self.setup_error {
                Err(std::io::Error::other(said))
            } else if self.spawn_error {
                Err(std::io::ErrorKind::PermissionDenied.into())
            } else {
                Ok(())
            }
        }
        fn command(&self) -> Option<&str> {
            self.command
        }
    }

    #[cfg(unix)]
    pub(crate) fn keys() -> ([u8; 32], String) {
        use std::io::Read;
        let mut seed = [0; 32];
        std::fs::File::open("/dev/urandom").unwrap().read_exact(&mut seed).unwrap();
        (seed, rokan_update::public_key(&seed))
    }

    #[cfg(unix)]
    pub(crate) fn reply(body: &[u8]) -> Vec<u8> {
        [format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes(), body].concat()
    }

    /// Answers one connection with each reply, whatever it asks for.
    #[cfg(unix)]
    pub(crate) fn serve(replies: impl FnOnce(&str) -> Vec<Vec<u8>>) -> (String, std::thread::JoinHandle<()>) {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let replies = replies(&base);
        let server = std::thread::spawn(move || {
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                for line in BufReader::new(&stream).lines() {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                let _ = stream.write_all(&reply); // a client that refuses the length hangs up early
            }
        });
        (base, server)
    }

    #[test]
    fn installer_waits_for_this_process_and_only_relaunches_on_request() {
        let pid = std::process::id().to_string();
        for relaunch in [false, true] {
            let command = source::installer(Path::new("setup.exe"), relaunch);
            let expected = ["--update", "--wait", &pid, "--relaunch"];
            assert_eq!(command.get_program(), "setup.exe");
            assert!(command.get_args().eq(expected.into_iter().take(if relaunch { 4 } else { 3 })));
        }
    }

    #[test]
    fn unsupported_without_key_feed_or_install_dir() {
        let key = STANDARD.encode([0; 32]);
        let feed = "https://rokan.dev/releases/windows/appcast.xml";
        for (key, url, installed) in [
            ("", feed, true),
            ("bad", feed, true),
            (&*key, "", true),
            (&key, feed, false),
            (&key, "http://example.org/feed", true),
        ] {
            assert!(Source::new(key, url, installed).is_none());
        }
        for url in [feed, "http://localhost:8080/feed", "http://127.0.0.1:8080/feed"] {
            assert!(Source::new(&key, url, true).is_some());
        }
    }

    #[test]
    fn a_download_leaves_no_older_installer() {
        let dir = std::env::temp_dir().join(format!("rokan-installers-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let kept = ["Rokan-0.1.2-setup.exe", "Rokan-0.1.2-setup.exe.part", "other-setup.exe", "setup.log"];
        let old = [
            "Rokan-0.1.0-setup.exe",
            "Rokan-0.1.1-setup.exe",
            "Rokan-0.1.1-setup.exe.part",
            "Rokan-0.1.1-linux-x86_64.tar.gz",
        ];
        for name in kept.iter().chain(&old) {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        std::fs::create_dir(dir.join("Rokan-0.0.9-setup.exe")).unwrap();
        source::remove_old_installers(&dir, "https://example.org/v0.1.2/Rokan-0.1.2-setup.exe");
        source::remove_old_installers(&dir.join("missing"), "");
        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(left, [&["Rokan-0.0.9-setup.exe"], &kept[..]].concat());
    }

    #[cfg(unix)]
    #[test]
    fn loopback_feed_requires_valid_signature_before_parsing() {
        let (seed, key) = keys();
        let signed = rokan_update::sign_feed(&seed, b"<rss><channel/></rss>");
        let mut tampered = signed.clone();
        tampered[0] ^= 1;
        let (base, server) = serve(|_| vec![reply(&signed), reply(&tampered)]);
        let source = Source::new(&key, &format!("{base}/feed"), true).unwrap();
        assert!(source.latest("10.0.17763").unwrap().is_none());
        assert!(matches!(source.latest("10.0.17763"), Err(UpdateError::Signature)));
        server.join().unwrap();
    }

    fn fixture(cx: &mut TestAppContext, fake: Fake) -> (Entity<crate::bridge::Store>, Entity<SettingsView>, Arc<Fake>, &mut VisualTestContext) {
        let (store, shell, cx) = open(cx, MockScenario::Populated { connections: 0, groups: 0 });
        let view = shell.read_with(cx, |s, _| s.settings.clone());
        let backend = Arc::new(fake);
        view.update(cx, |s, _| s.updates = Updates::new(Some(backend.clone()), None));
        (store, view, backend, cx)
    }

    #[gpui_kit::test]
    fn checks_one_minute_after_start_then_every_six_hours(cx: &mut TestAppContext) {
        let (store, view, fake, cx) = fixture(
            cx,
            Fake {
                current: true,
                ..Default::default()
            },
        );
        view.update(cx, |s, cx| s.start_updates(cx));
        cx.run_until_parked();
        for (seconds, checks) in [(59, 0), (1, 1), (21599, 1), (1, 2), (21600, 3)] {
            cx.executor().advance_clock(Duration::from_secs(seconds));
            cx.run_until_parked();
            assert_eq!(fake.checks.load(SeqCst), checks);
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn manual_check_while_checking_is_ignored(cx: &mut TestAppContext) {
        let (store, view, fake, cx) = fixture(cx, Fake::default());
        view.update(cx, |s, cx| {
            s.check_updates(cx);
            s.check_updates(cx);
            assert!(matches!(s.updates.state, State::Checking));
        });
        cx.run_until_parked();
        assert_eq!(fake.checks.load(SeqCst), 1);
        view.read_with(cx, |s, _| {
            assert!(matches!(&s.updates.state, State::Available { notes, .. } if notes == "# Notes"))
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn auto_download_setting_starts_download_when_available(cx: &mut TestAppContext) {
        let (store, view, _, cx) = fixture(cx, Fake::default());
        let model = store.read_with(cx, |s, _| s.core().settings());
        futures::executor::block_on(model.set_update_auto_download(true)).unwrap();
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.settings().update_auto_download));
        view.update(cx, |s, cx| s.check_updates(cx));
        cx.run_until_parked();
        view.read_with(cx, |s, _| assert!(matches!(s.updates.state, State::Ready { .. })));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_system_package_shows_the_command_instead_of_downloading(cx: &mut TestAppContext) {
        const COMMAND: &str = "sudo dnf upgrade --refresh rokan";
        let (store, view, _, cx) = fixture(
            cx,
            Fake {
                command: Some(COMMAND),
                ..Default::default()
            },
        );
        let model = store.read_with(cx, |s, _| s.core().settings());
        futures::executor::block_on(model.set_update_auto_download(true)).unwrap();
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.settings().update_auto_download));
        view.update(cx, |s, cx| s.check_updates(cx));
        settle(cx);
        view.read_with(cx, |s, _| assert!(matches!(s.updates.state, State::Available { .. })));
        cx.update(|w, cx| w.click("update", cx));
        settle(cx);
        assert_eq!(store.read_with(cx, |s, _| s.boot().page), rokan_app::app::AppPage::Settings);
        assert!(shown(cx, "about-notes-new") && !shown(cx, "about-update"));
        assert!(cx.update(|w, _| w.try_find(t("ui-update-auto-download")).is_none()));
        cx.update(|w, cx| w.click("about-update-command", cx));
        cx.run_until_parked();
        assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()).as_deref(), Some(COMMAND));
        view.read_with(cx, |s, _| assert!(matches!(s.updates.state, State::Available { .. })));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn failed_download_returns_to_available_with_message(cx: &mut TestAppContext) {
        let (store, view, _, cx) = fixture(
            cx,
            Fake {
                download_error: true,
                ..Default::default()
            },
        );
        view.update(cx, |s, cx| s.check_updates(cx));
        cx.run_until_parked();
        view.update(cx, |s, cx| s.download_update(cx));
        cx.run_until_parked();
        view.read_with(cx, |s, _| {
            assert!(matches!(s.updates.state, State::Available { .. }));
            assert!(s.updates.error().is_some());
        });
        shutdown(&store, cx);
    }

    fn ready(view: &Entity<SettingsView>, cx: &mut VisualTestContext) {
        view.update(cx, |s, _| {
            s.updates.state = State::Ready {
                version: "9.0.0".into(),
                path: "setup.exe".into(),
            }
        });
    }

    fn shown(cx: &mut VisualTestContext, id: &'static str) -> bool {
        draw(cx);
        cx.update(|w, _| w.try_find(id).is_some())
    }

    fn settle(cx: &mut VisualTestContext) {
        for _ in 0..2 {
            draw(cx);
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.update(|w, cx| w.simulate_next_frame(cx));
        }
        draw(cx);
    }

    #[gpui_kit::test]
    fn the_top_bar_button_follows_the_update(cx: &mut TestAppContext) {
        let (store, view, fake, cx) = fixture(cx, Fake::default());
        assert!(!shown(cx, "update"));
        view.update(cx, |s, cx| s.check_updates(cx));
        settle(cx);
        cx.update(|w, cx| w.click("update", cx));
        cx.run_until_parked();
        view.update(cx, |s, cx| {
            assert!(matches!(s.updates.state, State::Ready { .. }));
            s.updates.state = State::Downloading { done: 42, total: 100 };
            cx.notify();
        });
        draw(cx);
        cx.update(|w, _| {
            let button = w.find("update");
            assert_eq!((button.label(), button.disabled()), (Some(t("ui-update-button").as_str()), Some(true)));
        });
        cx.simulate_accessibility_activation();
        let node = |cx: &mut VisualTestContext, name: &str| {
            draw(cx);
            cx.update(|w, _| crate::ui::aria(w, &t(name)))
        };
        let node_of = node(cx, "ui-update-button");
        assert_eq!(node_of["value"], "42%");
        assert!(node_of["description"].as_str().unwrap().contains("9.0.0"), "{node_of}");
        ready(&view, cx);
        view.update(cx, |_, cx| cx.notify());
        settle(cx);
        let node_of = node(cx, "ui-update-install");
        assert!(node_of["value"].is_null() && node_of["description"].is_null(), "{node_of}");
        cx.update(|w, cx| w.click("update", cx));
        cx.run_until_parked();
        assert_eq!(*fake.installs.lock().unwrap(), [true]);
        assert!(cx.windows().is_empty());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_cloud_upgrade_offers_the_same_step_as_the_about_page(cx: &mut TestAppContext) {
        let (store, view, fake, cx) = fixture(cx, Fake::default());
        cx.update(|w, cx| {
            let shell = crate::sheet::root(w, cx).unwrap();
            crate::cloud::shot::prepare(crate::shot::ShotPage::AccountSignedIn, shell, w, cx);
            let cloud = store.read(cx).features.cloud.clone();
            cloud.update(cx, |c, _| {
                c.snapshot.upgrade_required = true;
                c.snapshot = rokan_app::cloud::preview_cloud(c.snapshot.clone());
            });
        });
        for (state, label, disabled) in [
            (State::Idle, "ui-update-check", None),
            (State::Checking, "ui-update-check", Some(true)),
            (
                State::Ready {
                    version: "9.0.0".into(),
                    path: "setup.exe".into(),
                },
                "ui-update-install",
                None,
            ),
        ] {
            view.update(cx, |s, cx| {
                s.updates.state = state;
                cx.notify()
            });
            settle(cx);
            cx.update(|w, _| {
                let button = w.find("cloud-help");
                assert_eq!((button.label(), button.disabled()), (Some(t(label).as_str()), disabled));
            });
        }
        cx.update(|w, cx| w.click("cloud-help", cx));
        cx.run_until_parked();
        assert_eq!(*fake.installs.lock().unwrap(), [true]);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_button_outlives_a_failure_and_leaves_when_nothing_is_newer(cx: &mut TestAppContext) {
        let (store, view, _, cx) = fixture(
            cx,
            Fake {
                download_error: true,
                ..Default::default()
            },
        );
        let help = |cx: &mut VisualTestContext| view.read_with(cx, |s, _| s.updates.button(None).map(|b| b.help));
        view.update(cx, |s, cx| s.check_updates(cx));
        cx.run_until_parked();
        view.update(cx, |s, cx| s.download_update(cx));
        cx.run_until_parked();
        let failed = rokan_app::i18n::label_args("ui-update-failed".into(), [("version".into(), "9.0.0".into())].into());
        assert_eq!(help(cx), Some(failed.clone()));
        view.update(cx, |s, cx| {
            s.updates.state = State::Checking;
            s.updates.failed(UpdateError::Network);
            cx.notify();
        });
        settle(cx);
        assert!(shown(cx, "update"));
        assert_eq!(help(cx), Some(failed));
        let current = Arc::new(Fake {
            current: true,
            ..Default::default()
        });
        view.update_in(cx, |s, w, cx| {
            s.updates.backend = Some(current);
            s.advance_update(w, cx);
        });
        settle(cx);
        assert!(!shown(cx, "update"));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn hiding_the_button_says_so_and_keeps_the_update_in_settings(cx: &mut TestAppContext) {
        let (store, view, _, cx) = fixture(cx, Fake::default());
        view.update(cx, |s, cx| s.check_updates(cx));
        settle(cx);
        let focused = |cx: &mut VisualTestContext, id: &'static str| cx.update(|w, _| w.find(id).focused() == Some(true));
        for _ in 0..40 {
            if focused(cx, "update") {
                break;
            }
            cx.update(|w, cx| w.press("tab", cx));
            draw(cx);
        }
        assert!(focused(cx, "update"));
        cx.update(|w, cx| w.press("tab", cx));
        draw(cx);
        assert!(focused(cx, "update-hide"));
        cx.update(|w, cx| w.press("enter", cx));
        crate::bridge::poll_until(|| {
            draw(cx);
            cx.debug_bounds("toast").is_some()
        });
        settle(cx);
        assert!(store.read_with(cx, |s, _| s.settings().update_hidden.is_some()));
        assert!(!shown(cx, "update"));
        view.read_with(cx, |s, _| assert!(matches!(s.updates.state, State::Available { .. })));
        view.update(cx, |s, cx| {
            let mut item = (**s.updates.item.as_ref().unwrap()).clone();
            item.version = "9.0.1".parse().unwrap();
            s.updates.item = Some(Arc::new(item));
            s.updates.available();
            cx.notify();
        });
        settle(cx);
        assert!(shown(cx, "update"));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_message_waits_for_the_saved_setting(cx: &mut TestAppContext) {
        use rokan_app::backend::mock::method::SAVE_SETTINGS;
        let (store, view, _, cx) = fixture(cx, Fake::default());
        let core = store.read_with(cx, |s, _| s.core().clone());
        view.update(cx, |s, cx| s.check_updates(cx));
        settle(cx);
        assert!(core.mock_hold(SAVE_SETTINGS.into()));
        core.mock_fail_next(SAVE_SETTINGS.into());
        cx.update(|w, cx| w.click("update-hide", cx));
        settle(cx);
        assert!(cx.debug_bounds("toast").is_none(), "the message came before the setting was saved");
        assert!(core.mock_release(SAVE_SETTINGS.into()));
        crate::bridge::poll_until(|| {
            draw(cx);
            cx.debug_bounds("toast").is_some()
        });
        cx.simulate_accessibility_activation();
        draw(cx);
        cx.update(|w, _| {
            let tree = w.debug_a11y_tree_json().unwrap();
            assert!(tree.contains("\"Status\"") && !tree.contains(&t("ui-update-hidden")), "{tree}");
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_top_bar_looks_again_when_the_window_becomes_active(cx: &mut TestAppContext) {
        let (store, view, _, cx) = fixture(cx, Fake::default());
        cx.update(|w, _| w.activate_window());
        settle(cx);
        cx.deactivate_window();
        cx.run_until_parked();
        view.update(cx, |s, _| s.updates.preview(false));
        cx.run_until_parked();
        assert!(cx.debug_bounds("update-slot").is_none());
        cx.update(|w, _| w.activate_window());
        cx.run_until_parked();
        assert!(cx.debug_bounds("update-slot").is_some());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_overflow_menu_closes_when_the_button_changes_its_entries(cx: &mut TestAppContext) {
        use gpui_kit::VisualContext as _;
        let (store, view, _, cx) = fixture(cx, Fake::default());
        cx.update(|w, _| w.activate_window());
        let tiling = gpui_kit::Tiling::tiled(); // caption buttons on every platform, and no frame
        cx.simulate_window_decorations_change(cx.window_handle(), gpui_kit::Decorations::Client { tiling });
        cx.simulate_resize(gpui_kit::size(gpui_kit::px(1036.), gpui_kit::px(640.)));
        settle(cx);
        cx.update(|w, cx| w.click("nav-more", cx));
        settle(cx);
        let items = |cx: &mut VisualTestContext| {
            cx.simulate_accessibility_activation();
            draw(cx);
            cx.update(|w, _| {
                let tree: serde_json::Value = serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap();
                let nodes = tree["nodes"].as_object().unwrap().values();
                nodes.filter(|n| n["aria"]["role"].as_str().is_some_and(|r| r.starts_with("MenuItem"))).count()
            })
        };
        assert!(items(cx) > 0);
        view.update(cx, |s, cx| s.check_updates(cx));
        settle(cx);
        assert_eq!(items(cx), 0);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_button_opens_smoothly_and_fits_the_narrowest_window(cx: &mut TestAppContext) {
        let (store, view, _, cx) = fixture(cx, Fake::default());
        let minimum = store.read_with(cx, |s, _| s.theme().metrics.min_window_width);
        let edges = |cx: &mut VisualTestContext| {
            draw(cx);
            cx.update(|w, _| {
                let at = |id: &'static str| w.find(id).bounds();
                (at("global-search").right(), at("update"), at("new-local").left(), at("title-menu").right())
            })
        };
        cx.update(|w, _| w.activate_window());
        cx.simulate_resize(gpui_kit::size(gpui_kit::px(1800.), gpui_kit::px(900.)));
        draw(cx);
        view.update(cx, |s, cx| s.check_updates(cx));
        draw(cx);
        cx.executor().advance_clock(Duration::from_millis(60));
        draw(cx);
        let slot = cx.debug_bounds("update-slot").unwrap().size.width;
        settle(cx);
        let full = cx.debug_bounds("update-slot").unwrap().size.width;
        assert!(slot < full, "{slot:?} {full:?}");
        let wide = edges(cx).1.size.width;
        cx.simulate_resize(gpui_kit::size(gpui_kit::px(minimum), gpui_kit::px(640.)));
        settle(cx);
        let (search, update, local, end) = edges(cx);
        assert!(search <= update.left() && update.right() <= local, "{search:?} {update:?} {local:?}");
        assert!(update.size.width < wide && end <= gpui_kit::px(minimum));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn reduced_motion_opens_the_button_at_its_full_width(cx: &mut TestAppContext) {
        let (store, view, _, cx) = fixture(cx, Fake::default());
        cx.update(|_, cx| gpui_kit::base::set_reduce_motion_preference(gpui_kit::base::ReduceMotionPreference::Reduce, cx));
        view.update(cx, |s, cx| s.check_updates(cx));
        draw(cx);
        draw(cx);
        let first = cx.debug_bounds("update-slot").unwrap().size.width;
        settle(cx);
        assert_eq!(first, cx.debug_bounds("update-slot").unwrap().size.width);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn ready_install_goes_through_relaunch_gate(cx: &mut TestAppContext) {
        let (store, shell, cx) = live(cx);
        let fake = Arc::new(Fake::default());
        let view = shell.read_with(cx, |s, _| s.settings.clone());
        view.update(cx, |s, _| s.updates = Updates::new(Some(fake.clone()), None));
        ready(&view, cx);
        for button in ["dialog-cancel", "dialog-confirm"] {
            cx.update(|w, cx| {
                crate::quit::relaunch(w, cx);
                assert!(shell.read(cx).quit.is_some());
                crate::quit::request(w, cx);
                crate::quit::relaunch(w, cx);
            });
            assert!(fake.installs.lock().unwrap().is_empty());
            draw(cx);
            cx.update(|w, cx| w.click(button, cx));
            cx.run_until_parked();
            assert_eq!(cx.windows().is_empty(), button == "dialog-confirm");
        }
        assert_eq!(*fake.installs.lock().unwrap(), [true]);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn hiding_a_busy_window_does_not_install_an_update(cx: &mut TestAppContext) {
        let (store, view, fake, cx) = fixture(cx, Fake::default());
        ready(&view, cx);
        let core = store.read_with(cx, |s, _| s.core().clone());
        core.sessions().open_local();
        cx.update(|w, cx| crate::shell::close_with_tray(true, w, cx));
        assert!(!core.tray().state().quit_pending);
        assert!(!cx.windows().is_empty());
        assert!(fake.installs.lock().unwrap().is_empty());
        view.read_with(cx, |s, _| assert!(matches!(s.updates.state, State::Ready { .. })));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn ready_install_waits_for_import_before_counting_work(cx: &mut TestAppContext) {
        use rokan_app::backend::{SourceKind, mock::method::READ_IMPORT};
        for relaunch in [false, true] {
            let (store, view, fake, cx) = fixture(cx, Fake::default());
            ready(&view, cx);
            let core = store.read_with(cx, |s, _| s.core().clone());
            let import = core.import();
            assert!(core.mock_hold(READ_IMPORT.into()));
            let reading = import.begin_read(SourceKind::Json, Some("mock".into())).unwrap().unwrap();
            import.dismiss(import.state().form);
            let request = if relaunch { crate::quit::relaunch } else { crate::quit::request };
            cx.update(request);
            cx.run_until_parked();
            let waited = import.busy()
                && !cx.windows().is_empty()
                && fake.installs.lock().unwrap().is_empty()
                && view.read_with(cx, |s, _| matches!(s.updates.state, State::Ready { .. }));
            if waited {
                cx.update(request);
                cx.update(if relaunch { crate::quit::request } else { crate::quit::relaunch });
                core.sessions().open_local();
            }
            assert!(core.mock_release(READ_IMPORT.into()));
            futures::executor::block_on(reading.finish()).unwrap();
            assert!(waited, "relaunch={relaunch}");
            draw(cx);
            cx.update(|w, cx| {
                let root = crate::sheet::root(w, cx).unwrap();
                let title = if relaunch { "ui-update-relaunch-title" } else { "ui-quit-busy-title" };
                assert_eq!(root.read(cx).quit.as_ref().unwrap().0.title, t(title));
                w.click("dialog-confirm", cx);
            });
            cx.run_until_parked();
            assert_eq!(*fake.installs.lock().unwrap(), [relaunch]);
            assert!(cx.windows().is_empty());
            shutdown(&store, cx);
        }
    }

    #[gpui_kit::test]
    fn ready_update_installs_on_normal_quit(cx: &mut TestAppContext) {
        let (store, view, fake, cx) = fixture(cx, Fake::default());
        ready(&view, cx);
        cx.update(crate::quit::request);
        cx.run_until_parked();
        assert_eq!(*fake.installs.lock().unwrap(), [false]);
        assert!(cx.windows().is_empty());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn failed_spawn_keeps_window_open_and_restores_quit_confirmation(cx: &mut TestAppContext) {
        let (store, view, _, cx) = fixture(
            cx,
            Fake {
                spawn_error: true,
                ..Default::default()
            },
        );
        ready(&view, cx);
        cx.update(crate::quit::relaunch);
        assert!(!cx.windows().is_empty());
        view.read_with(cx, |s, _| assert!(matches!(s.updates.state, State::Failed(_))));
        let core = store.read_with(cx, |s, _| s.core().clone());
        core.sessions().open_local();
        cx.update(crate::quit::request);
        assert!(core.tray().state().quit_pending);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn what_a_refusing_installer_said_is_shown_until_the_next_check(cx: &mut TestAppContext) {
        const SAID: &str = "Rokan is installed as a system package in /opt/rokan. Update it with:\n  sudo dnf upgrade --refresh rokan";
        for request in [crate::quit::request, crate::quit::relaunch] {
            let (store, view, _, cx) = fixture(
                cx,
                Fake {
                    setup_error: Some(SAID),
                    ..Default::default()
                },
            );
            ready(&view, cx);
            cx.update(request);
            settle(cx);
            assert_eq!(store.read_with(cx, |s, _| s.boot().page), rokan_app::app::AppPage::Settings);
            assert!(cx.debug_bounds("ui-about-software-error").is_some());
            let error = view.read_with(cx, |s, _| s.updates.error());
            assert_eq!(error, Some(format!("{}\n{SAID}", t("ui-package-update-error"))));
            view.update(cx, |s, cx| s.check_updates(cx));
            cx.run_until_parked();
            view.read_with(cx, |s, _| {
                assert!(matches!(s.updates.state, State::Available { .. }) && s.updates.error().is_none())
            });
            shutdown(&store, cx);
        }
    }

    #[gpui_kit::test]
    fn test_record_requires_e2e_feature(cx: &mut TestAppContext) {
        let (store, view, fake, cx) = fixture(cx, Fake::default());
        let path = std::env::temp_dir().join(format!("rokan-update-{}.log", std::process::id()));
        std::fs::write(&path, "previous\n").unwrap();
        view.update(cx, |s, cx| {
            s.updates = Updates::new(Some(fake.clone()), Some(path.clone()));
            s.start_updates(cx);
        });
        cx.run_until_parked();
        let lines = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        if !cfg!(feature = "e2e") {
            assert_eq!(lines, "previous\n");
            assert_eq!(fake.checks.load(SeqCst), 0);
            assert!(fake.installs.lock().unwrap().is_empty());
            shutdown(&store, cx);
            return;
        }
        assert_eq!(lines, format!("previous\nlaunched {VERSION} idle\nready 9.0.0\ncycle 0 \n"));
        assert_eq!(*fake.installs.lock().unwrap(), [true]);
        shutdown(&store, cx);
    }
}
