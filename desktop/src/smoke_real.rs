//! Use a missing class to exercise the Notepad fallback without opening the user’s configured text editor.
//! Run before GPUI or the backend starts any threads. Only temporary directories
//! created by this process are removed. The two Rokan Dev credentials are shared
//! across homes, so run this only on a disposable Windows test account.
//! Keep the Unicode home for all probes. Move terminal-wrap to an ASCII path
//! before testing long input to avoid the PSReadLine 2.0.0 cursor bug.
//!
//! A password unlocks an existing vault. Seed the fixture's matching wrapped slots
//! in a fresh data directory after the original relaunch check. Never replace
//! credentials outside the disposable Rokan Dev account. Explicit exports
//! start with a separate Windows vault, independent of the restored Mac slots.
//! Snapshot direct children before opening each terminal to exclude stale parent
//! PIDs. Keep handles to the reported shell and ping across close so their identities
//! survive PID reuse and the nested ping remains covered after its parent exits.

#[path = "../../crates/app/tests/support/backup.rs"]
mod backup;
#[path = "../../crates/app/tests/support/connection.rs"]
mod support;
mod tools;

use crate::{os, smoke_terminal};
use futures::executor::block_on;
use rokan_app::app::{App, BootState, Listener, ModelId, RecoveryKey, SystemInfo};
use rokan_app::settings::LocalShell;
use rokan_core::collect::{Signal, Signalled, sample};
use rokan_core::datadir::{DataDir, DataDirError};
use rokan_core::keystore::{KeyStore, SystemKeyStore};
use rokan_core::local_fs::{rename_durable, sync_dir, sync_file};
use rokan_ssh::auth::{AgentProbe, probe_env_agent};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use std::{env, fs, io, thread};
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Security::Credentials::{CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CredFree, CredReadW};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
};

type Error = Box<dyn std::error::Error>;

struct Changes(mpsc::SyncSender<()>);

impl Listener for Changes {
    fn changed(&self, model: ModelId) {
        if model == ModelId::App {
            let _ = self.0.try_send(());
        }
    }

    fn clipboard(&self, _: String, _: u64, _: String) {}
}

struct Smoke {
    passed: usize,
}

impl Smoke {
    fn step<T>(&mut self, name: &str, detail: &str, check: impl FnOnce() -> Result<T, Error>) -> Result<T, ()> {
        match check() {
            Ok(value) => {
                self.passed += 1;
                let space = if detail.is_empty() { "" } else { " " };
                println!("SMOKE-REAL {name} ok{space}{detail}");
                Ok(value)
            }
            Err(error) => {
                println!("SMOKE-REAL {name} fail {}", error.to_string().replace(['\r', '\n'], " "));
                Err(())
            }
        }
    }

    fn measured(&mut self, name: &str, result: Result<String, Error>) -> Result<(), ()> {
        match result {
            Ok(detail) => self.step(name, &detail, || Ok(())),
            Err(error) => self.step(name, "", || Err(error)),
        }
    }

    fn checks(&mut self, created: &mut Vec<PathBuf>, cli: Option<&Path>, backup_out: Option<PathBuf>) -> Result<(), ()> {
        self.step("port-probe", "", || {
            let host = "127.0.0.1";
            let listener = std::net::TcpListener::bind((host, 0))?;
            let port = listener.local_addr()?.port();
            if !crate::forwards::probe::in_use(host, port) {
                return Err("bound port reported free".into());
            }
            drop(listener);
            if crate::forwards::probe::in_use(host, port) {
                return Err("released port reported busy".into());
            }
            Ok(())
        })?;
        self.step("keystore-clean", "", clean_credentials)?;
        self.step("url-protocol", "", || Ok(os::url_protocol::smoke()?))?;
        self.step("lock-notify", "", || Ok(os::lock_triggers::smoke()?))?;
        self.measured("idle", os::lock_triggers::idle_ms().map(|ms| ms.to_string()).map_err(Into::into))?;
        let profile = os::home();
        self.step("home", &profile.display().to_string(), || {
            if !profile.is_absolute() {
                return Err("missing or relative USERPROFILE".into());
            }
            Ok(())
        })?;
        let user = env::var("USERNAME").unwrap_or_default();
        self.step("user", &user, || {
            if user.is_empty() {
                return Err("missing USERNAME".into());
            }
            Ok(())
        })?;
        let (app, boot, data, home) = self.step("paths", "", || {
            let id = rokan_core::vault::open::random_uuid()?.as_u64_pair().0;
            let temp = env::temp_dir();
            let home = temp.join(format!("rokan-smoke 张 三-{id:016x}"));
            fs::create_dir(&home)?;
            created.push(home.clone());
            let base = if temp.as_os_str().is_ascii() {
                temp
            } else {
                PathBuf::from(env::var("SystemRoot")?).join("Temp")
            };
            let ascii = base.join(format!("rokan-{id:016x}"));
            if !ascii.as_os_str().is_ascii() {
                return Err("terminal-wrap requires an ASCII temporary path".into());
            }
            fs::create_dir(&ascii)?;
            let roaming = home.join("AppData/Roaming");
            let local = home.join("AppData/Local");
            unsafe {
                env::remove_var("ROKAN_SOCKET");
                env::set_var("APPDATA", &roaming);
                env::set_var("LOCALAPPDATA", &local);
                env::set_var("ROKAN_SMOKE_ASCII", &ascii);
            }
            created.push(ascii);
            let home = home.into_os_string().into_string().map_err(|_| "invalid Unicode in temporary home")?;
            let logs = rokan_app::diag::log_default_dir(home.clone(), true);
            if Path::new(&logs) != local.join("Rokan Dev/Logs") {
                return Err(format!("unexpected log path {logs}").into());
            }
            rokan_app::diag::log_install(logs.clone(), "SMOKE-REAL".into())?;
            let (app, boot) = start(home.clone())?;
            let data = roaming.join("Rokan Dev");
            if !data.is_dir() || !Path::new(&logs).is_dir() {
                return Err("missing data or log directory".into());
            }
            Ok((app, boot, data, home))
        })?;
        self.measured("downloads", os::open::downloads().map(|p| p.display().to_string()).map_err(Into::into))?;
        self.step("manage-cert-file", "3 cases", || {
            use rokan_app::{i18n::t, manage::read_upload};
            let read = |path: &Path| read_upload(path.to_string_lossy().into()).map_err(|e| e.to_string());
            let dir = Path::new(&home);
            let file = dir.join("cert-file.pem");
            let data = "A".repeat(1024);
            fs::write(&file, &data)?;
            if read(&file)? != data || read(dir).err() != Some(t("ui-cert-regular")) {
                return Err("unexpected certificate file or directory result".into());
            }
            fs::write(&file, vec![b'A'; 65537])?;
            if read(&file).err() != Some(t("manage-cert-too-large")) {
                return Err("unexpected certificate file size result".into());
            }
            Ok(())
        })?;
        self.step("editor-open", "", || {
            let path = Path::new(&home).join("probe.rokan-unassociated-smoke");
            fs::write(&path, "Rokan")?;
            let mut child = os::open::edit_as(path.to_str().unwrap(), ".rokan-unassociated-smoke")?.ok_or("expected Notepad fallback")?;
            let image = process_image(&child);
            child.kill()?;
            child.wait()?;
            if !image?.to_ascii_lowercase().ends_with(r"\notepad.exe") {
                return Err("unexpected editor".into());
            }
            Ok(())
        })?;
        self.step("boot", "Ready", || ready(boot))?;
        self.step("keystore-entry", "", check_entry)?;
        self.step("datadir-acl", "", || {
            if !rokan_winsec::owner_only_dacl(&data)? {
                return Err("expected a protected current-user DACL".into());
            }
            Ok(())
        })?;
        self.step("password", "", || {
            block_on(app.set_password(None, "smoke-pass-1".into()))?;
            Ok(())
        })?;
        self.step("lock", "", || {
            block_on(app.lock());
            if !app.state().lock.locked {
                return Err("vault did not lock".into());
            }
            match DataDir::open(&data) {
                Err(DataDirError::Locked) => Ok(()),
                Err(error) => Err(error.into()),
                Ok(_) => Err("second open succeeded".into()),
            }
        })?;
        self.step("unlock", "", || unlock(&app, "smoke-pass-1"))?;
        self.step("change-password", "", || {
            block_on(app.set_password(Some("smoke-pass-1".into()), "smoke-pass-2".into()))?;
            Ok(())
        })?;
        let mut terminals = Ok(());
        for (name, probe) in [
            ("terminal", Probe::Shell),
            ("terminal-unicode", Probe::Unicode),
            ("terminal-wrap", Probe::Wrap),
            ("terminal-cmd", Probe::Cmd),
            ("terminal-exit", Probe::Exit),
        ] {
            let mut screen = String::new();
            let result = terminal(&app, probe, &mut screen).map_err(|error| -> Error {
                eprint!("SMOKE-REAL {name} final screen\n{screen}");
                if probe == Probe::Unicode {
                    format!("{} {error}", smoke_terminal::encoding(&screen)).into()
                } else {
                    error
                }
            });
            if self.measured(name, result).is_err() {
                terminals = Err(());
            }
        }
        terminals?;
        match probe_env_agent() {
            AgentProbe::Absent => self.step("agent", "absent", || Ok(())),
            AgentProbe::Listed { via, identities } => self.step("agent", &format!("listed {identities} via {via}"), || Ok(())),
            AgentProbe::Failed(error) => self.step("agent", "", || Err(error.into())),
        }?;
        self.measured("monitor", monitor())?;
        self.measured("info", info())?;
        self.step("kill", "", kill_child)?;
        self.measured("bench", bench(Path::new(&home)))?;
        let host = self.step("finalshell", "", || tools::finalshell(&app, Path::new(&home)))?;
        self.measured("cli", tools::cli(&app, host, cli))?;
        self.measured("mcp", mcp(&app))?;
        self.step("pipe-acl", "", tools::pipe_acl)?;
        self.measured("other-pipe", tools::other_pipe())?;
        self.step("install-cli", "", || tools::install(Path::new(&home)))?;
        self.step("trash", "", || tools::trash(&app, Path::new(&home)))?;
        self.step("durable", "", || durable(&data))?;
        app.shutdown();
        drop(app);
        self.step("relaunch", "", || {
            let (app, boot) = start(home.clone())?;
            ready(boot)?;
            unlock(&app, "smoke-pass-2")?;
            app.shutdown();
            Ok(())
        })?;
        let recovery = self.step("restore", "", || restore(&home, &data))?;
        self.measured("export", export(&home, &data, backup_out))?;
        self.step("restore-new-device", "", || restore_new_device(&home, &data, recovery))?;
        self.step("keystore-delete", "", || {
            clean_credentials()?;
            clean_credentials()?;
            for user in ["vault-slots", "vault-restore"] {
                if SystemKeyStore::new("Rokan Dev", user)?.load()?.is_some() {
                    return Err(format!("{user} still exists").into());
                }
            }
            Ok(())
        })?;
        Ok(())
    }
}

pub(super) fn run(cli: Option<PathBuf>, backup_out: Option<PathBuf>) -> i32 {
    let mut smoke = Smoke { passed: 0 };
    let mut created = Vec::new();
    let checks = smoke.checks(&mut created, cli.as_deref(), backup_out);
    let cleanup = smoke.step("cleanup", "", || {
        let mut result = Ok(());
        for path in created {
            result = result.and(fs::remove_dir_all(path));
        }
        result?;
        Ok(())
    });
    let credentials = smoke.step("keystore-clean", "", clean_credentials);
    println!("SMOKE-REAL done {}", smoke.passed);
    i32::from(checks.is_err() || cleanup.is_err() || credentials.is_err())
}

fn restore(home: &str, data: &Path) -> Result<RecoveryKey, Error> {
    let backup = Path::new(home).join("mac.rokanbackup");
    fs::write(&backup, include_bytes!("../../crates/app/tests/fixtures/backup/mac.rokanbackup"))?;
    fs::rename(data, data.with_file_name("before-restore"))?;
    clean_credentials()?;
    let store = Arc::new(SystemKeyStore::new("Rokan Dev", "vault-slots")?);
    store.create(backup::SLOTS)?;
    let (app, boot) = start(home.into())?;
    ready(boot)?;
    unlock(&app, backup::PASSWORD)?;
    block_on(backup::stage(&app, &backup))?;
    app.shutdown();
    drop(app);

    let (app, boot) = start(home.into())?;
    ready(boot)?;
    unlock(&app, backup::PASSWORD)?;
    let hosts = app.hosts();
    block_on(hosts.reload())?;
    let mut rows = hosts.group_hosts(None, 0, 4).hosts;
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    if hosts.state().total != 3 || rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>() != ["alpha", "beta", "gamma"] {
        return Err("unexpected restored host list".into());
    }
    drop(hosts);
    let recovery = block_on(app.recovery_words(Some(backup::PASSWORD.into())))?;
    app.shutdown();
    drop(app);
    backup::verify(data, store, backup::MAC)?;
    Ok(recovery)
}

fn restore_new_device(home: &str, data: &Path, recovery: RecoveryKey) -> Result<(), Error> {
    fs::rename(data, data.with_file_name("before-new-device"))?;
    clean_credentials()?;
    let item = SystemKeyStore::new("Rokan Dev", "vault-restore")?;
    let (app, boot) = start(home.into())?;
    ready(boot)?;
    let root = block_on(backup::stage_new_device(&app, &Path::new(home).join("mac.rokanbackup"), recovery, &item))?;
    app.shutdown();
    drop(app);

    let (app, boot) = start(home.into())?;
    ready(boot)?;
    block_on(backup::check_restart(&app, &root, &item))?;
    app.shutdown();
    drop(app);
    backup::verify_new_device(data, Arc::new(SystemKeyStore::new("Rokan Dev", "vault-slots")?))
}

fn export(home: &str, data: &Path, backup_out: Option<PathBuf>) -> Result<String, Error> {
    let store = Arc::new(SystemKeyStore::new("Rokan Dev", "vault-slots")?);
    let persistent = backup_out.is_some();
    let path = backup_out.unwrap_or_else(|| Path::new(home).join("win.rokanbackup"));
    let output = path.to_str().ok_or("invalid backup path")?;
    if persistent {
        fs::rename(data, data.with_file_name("before-export"))?;
        clean_credentials()?;
        backup::seed(data, store.clone(), backup::WIN)?;
    }
    let (app, boot) = start(home.into())?;
    ready(boot)?;
    unlock(&app, backup::PASSWORD)?;
    let result = block_on(app.export_backup(output.into(), Some(backup::PASSWORD.into())));
    app.shutdown();
    result?;
    if persistent {
        backup::write_slots(store.as_ref(), &path, Path::new(&format!("{output}.slots")))?;
    }
    Ok(output.into())
}

fn clean_credentials() -> Result<(), Error> {
    let delete = |user: &str| SystemKeyStore::new("Rokan Dev", user)?.delete();
    delete("vault-slots").and(delete("vault-restore"))?;
    Ok(())
}

fn check_entry() -> Result<(), Error> {
    let mut entry = std::ptr::null_mut();
    unsafe {
        if CredReadW(windows_sys::w!("Rokan Dev/vault-slots"), CRED_TYPE_GENERIC, 0, &mut entry) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let valid = (*entry).Type == CRED_TYPE_GENERIC && (*entry).Persist == CRED_PERSIST_LOCAL_MACHINE;
        CredFree(entry.cast());
        if !valid {
            return Err("unexpected credential type or persistence".into());
        }
    }
    Ok(())
}

fn ready(boot: BootState) -> Result<(), Error> {
    if boot != BootState::Ready {
        return Err(format!("unexpected boot state {boot:?}").into());
    }
    Ok(())
}

fn unlock(app: &App, password: &str) -> Result<(), Error> {
    if !app.state().lock.locked {
        return Err("expected a locked vault".into());
    }
    block_on(app.unlock(password.into()));
    if app.state().lock.locked {
        return Err("vault did not unlock".into());
    }
    Ok(())
}

fn start(home: String) -> Result<(Arc<App>, BootState), Error> {
    let (tx, rx) = mpsc::sync_channel(1);
    let app = App::new(true, home, String::new(), Arc::new(Changes(tx)));
    let deadline = Instant::now() + Duration::from_secs(30);
    app.start(SystemInfo {
        locale: os::locale().unwrap_or_else(|| "en-US".into()),
        preferred_scale: 100,
    });
    loop {
        let boot = app.state().boot;
        if boot != BootState::Starting {
            return Ok((app, boot));
        }
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Probe {
    Shell,
    Unicode,
    Wrap,
    Cmd,
    Exit,
}

fn terminal(app: &App, probe: Probe, text: &mut String) -> Result<String, Error> {
    let choice = match probe {
        Probe::Cmd | Probe::Exit => LocalShell::Cmd,
        Probe::Wrap => LocalShell::PowerShell,
        Probe::Shell | Probe::Unicode => LocalShell::Auto,
    };
    block_on(app.settings().set_local_shell(choice))?;
    let mut marker = format!("{:016x}", rokan_core::vault::open::random_uuid()?.as_u64_pair().0);
    let wrap;
    let commands: &[&str] = match probe {
        Probe::Shell => &[
            r"cd \",
            "$a='-n 60 127.0.0.1'",
            "$p=Start-Process ping.exe $a -WindowStyle Hidden -PassThru",
            &format!("'{marker}';$PID;$p.Id"),
        ],
        Probe::Unicode => &[
            r"cd \",
            "$r=$Host.UI.RawUI",
            "'buffer='+$r.BufferSize+' window='+$r.WindowSize",
            "'cp='+[Console]::OutputEncoding.CodePage",
            "'chcp='+(chcp)",
            "[string][char]0x4E2D + [char]0x6587",
        ],
        Probe::Wrap => {
            (wrap, marker) = smoke_terminal::wrap_command(&marker);
            &[r"cd \", "Set-Location -LiteralPath $env:ROKAN_SMOKE_ASCII", wrap.as_str()]
        }
        Probe::Cmd => &[r"cd \", &format!("echo {marker}")],
        Probe::Exit => &[r"cd \", &format!("echo {marker}&exit 0")],
    };
    let sessions = app.sessions();
    let before = direct_children()?;
    let id = sessions.open_local();
    let terminal = sessions.terminal(&id);
    let output = (|| -> Result<_, Error> {
        let term = terminal.as_ref().ok_or("missing local terminal")?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut pending = commands;
        let mut prompt = 0;
        let mut generation = 0;
        let mut seen = 0;
        while Instant::now() < deadline {
            if probe == Probe::Exit && pending.is_empty() {
                let exited = sessions
                    .state()
                    .sessions
                    .iter()
                    .any(|session| session.id == id && matches!(session.status, rokan_app::sessions::SessionStatus::Exited { code: Some(0), .. }));
                if !exited {
                    thread::sleep(Duration::from_millis(25));
                    continue;
                }
            }
            let frame = term.acquire().ok_or("terminal closed before output")?;
            if generation != frame.header().generation {
                generation = frame.header().generation;
                seen += 1;
                smoke_terminal::screen(&frame, text);
                if let Some((command, rest)) = pending.split_first() {
                    if let Some(row) = smoke_terminal::next_prompt(text, prompt) {
                        if probe == Probe::Wrap && rest.is_empty() && !smoke_terminal::at_location(text, &env::var("ROKAN_SMOKE_ASCII")?) {
                            return Err("Set-Location did not reach the ASCII directory".into());
                        }
                        prompt = row;
                        pending = rest;
                        if !term.line(command) {
                            return Err("terminal rejected input".into());
                        }
                    }
                } else if probe == Probe::Wrap {
                    if smoke_terminal::wrapped_output(text, &marker, frame.header().cols.into()) {
                        return Ok((String::new(), Vec::new()));
                    }
                } else if probe == Probe::Unicode {
                    if let Some(sample) = text.lines().map(str::trim).find(|line| *line == "中文") {
                        let grid = text.lines().find(|line| line.starts_with("buffer=")).unwrap_or_default();
                        return Ok((format!("{sample} {} {grid}", smoke_terminal::encoding(text)), Vec::new()));
                    }
                } else if let Some(pids) = smoke_terminal::output(text, &marker, choice, frame.header().cursor.row.into()) {
                    let mut reported = Vec::with_capacity(pids.len());
                    for pid in pids {
                        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) };
                        if handle.is_null() {
                            return Err(io::Error::last_os_error().into());
                        }
                        reported.push((pid, unsafe { OwnedHandle::from_raw_handle(handle) }));
                    }
                    let image = reported.first().map(|(_, process)| process_image(process)).transpose()?.unwrap_or_default();
                    return Ok((image, reported));
                }
            }
            thread::sleep(Duration::from_millis(25));
        }
        let reason = smoke_terminal::timeout(text, seen, generation, term.fed_bytes());
        let status = sessions
            .state()
            .sessions
            .into_iter()
            .find(|session| session.id == id)
            .map(|session| session.status);
        Err(format!("{reason} status={status:?}").into())
    })();
    if let Some(frame) = terminal.and_then(|term| term.acquire()) {
        smoke_terminal::screen(&frame, text);
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    sessions.close_session(id);
    let (image, reported) = output?;
    for (pid, process) in reported {
        let remaining = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
        match unsafe { WaitForSingleObject(process.as_raw_handle(), remaining) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => return Err(format!("reported process {pid} still running after close").into()),
            _ => return Err(io::Error::last_os_error().into()),
        }
    }
    while let Some(pid) = smoke_terminal::new_child(&before, &direct_children()?) {
        if Instant::now() >= deadline {
            return Err(format!("new child process {pid} still running after close").into());
        }
        thread::sleep(Duration::from_millis(25));
    }
    Ok(image)
}

fn process_image(process: &impl AsRawHandle) -> Result<String, Error> {
    unsafe {
        let mut path = vec![0; 32768];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut len) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(String::from_utf16(&path[..len as usize])?)
    }
}

fn direct_children() -> io::Result<Vec<u32>> {
    let mut children = Vec::new();
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = OwnedHandle::from_raw_handle(handle);
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of_val(&entry) as u32;
        if Process32FirstW(snapshot.as_raw_handle(), &mut entry) == 0 {
            return Err(io::Error::last_os_error());
        }
        loop {
            if entry.th32ParentProcessID == std::process::id() {
                children.push(entry.th32ProcessID);
            }
            if Process32NextW(snapshot.as_raw_handle(), &mut entry) == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                    return Ok(children);
                }
                return Err(error);
            }
        }
    }
}

fn monitor() -> Result<String, Error> {
    let first = rokan_host::reading();
    thread::sleep(Duration::from_secs(1));
    let second = rokan_host::reading();
    let stats = sample(Some(&first), &second);
    let cpu = stats.cpu.filter(|n| (0.0..=1.0).contains(n)).ok_or("invalid CPU sample")?;
    let mem = stats.memory.filter(|m| m.total > 0 && m.available <= m.total).ok_or("invalid memory sample")?;
    let net = stats.net.filter(|rows| !rows.is_empty()).ok_or("no network counters")?;
    let io = stats.io.filter(|rows| !rows.is_empty()).ok_or("no disk counters")?;
    let volumes = rokan_host::filesystems();
    let drive = volumes.iter().find(|v| v.path.eq_ignore_ascii_case(r"C:\")).ok_or("missing C drive")?;
    let list = rokan_host::listing();
    let pid = std::process::id();
    list.target(pid).ok_or("missing current process target")?;
    let gib = |bytes: u64| bytes as f64 / (1u64 << 30) as f64;
    Ok(format!(
        "cpu={:.1}% mem={:.2}/{:.2}GiB nets={} rx/tx={}/{}B/s fs={} C={:.1}/{:.1}GiB disks={} read/write={}/{}B/s procs={} pid={pid}",
        cpu * 100.0,
        gib(mem.total - mem.available),
        gib(mem.total),
        net.len(),
        net.iter().map(|n| n.received).sum::<u64>(),
        net.iter().map(|n| n.sent).sum::<u64>(),
        volumes.len(),
        gib(drive.used),
        gib(drive.total),
        io.len(),
        io.iter().map(|d| d.read).sum::<u64>(),
        io.iter().map(|d| d.written).sum::<u64>(),
        list.processes.len()
    ))
}

fn info() -> Result<String, Error> {
    let info = rokan_host::info();
    if info.cpu_model.is_empty() {
        return Err("missing processor model".into());
    }
    Ok(format!(
        "{} cores={}/{} {} kernel={} disks={}",
        info.cpu_model,
        info.cores_physical.unwrap_or_default(),
        info.cores_logical.unwrap_or_default(),
        info.os,
        info.kernel,
        info.disks.len()
    ))
}

fn kill_child() -> Result<(), Error> {
    use std::process::{Command, Stdio};

    let ping = PathBuf::from(env::var_os("SystemRoot").ok_or("missing SystemRoot")?).join("System32/ping.exe");
    let mut child = Command::new(ping).args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn()?;
    let result = (|| -> Result<_, Error> {
        let target = rokan_host::listing().target(child.id()).ok_or("missing ping target")?;
        let sent = rokan_host::signal(&target, Signal::Kill);
        if sent != Signalled::Sent {
            return Err(format!("ping termination returned {sent:?}").into());
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while child.try_wait()?.is_none() {
            if Instant::now() >= deadline {
                return Err("ping still running".into());
            }
            thread::sleep(Duration::from_millis(20));
        }
        Ok(target)
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let target = result?;
    for held in [Some(child), None] {
        let gone = rokan_host::signal(&target, Signal::Kill);
        if gone != Signalled::Gone {
            return Err(format!("after exit got {gone:?}, handle open: {}", held.is_some()).into());
        }
    }
    Ok(())
}

fn bench(home: &Path) -> Result<String, Error> {
    use rokan_bench::{Disk, Item, NetFault, Network, Scale, Spec};
    use std::sync::atomic::{AtomicBool, Ordering};

    let spec = Spec {
        items: vec![Item::Disk, Item::Net],
        dir: home.join("bench"),
    };
    let scale = Scale {
        disk_bytes: 16 << 20,
        random: Duration::from_secs(1),
        net: Duration::from_secs(2),
        net_streams: 1,
        ..Scale::FULL
    };
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let result = rokan_bench::run(&spec, &scale, &cancel, &mut |_| {
        if start.elapsed() >= Duration::from_secs(19) {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    let elapsed = start.elapsed();
    if elapsed >= Duration::from_secs(20) || cancel.load(Ordering::Relaxed) {
        return Err(format!("benchmark exceeded budget after {elapsed:?}").into());
    }
    let result = result.ok_or("benchmark worker failed")?;
    if spec.dir.try_exists()? && fs::read_dir(&spec.dir)?.next().is_some() {
        return Err("benchmark directory not empty".into());
    }
    let Disk::Measured {
        write_mbps,
        read_mbps,
        random_iops,
    } = result.disk
    else {
        return Err(format!("disk {:?}", result.disk).into());
    };
    if ![write_mbps, read_mbps, random_iops].iter().all(|n| n.is_finite() && *n > 0.0) {
        return Err(format!("invalid disk result {:?}", result.disk).into());
    }
    let fault = match result.network {
        Network::Measured {
            down_mbps: None,
            up_mbps: None,
            down_fault,
            up_fault,
            ..
        } => down_fault.or(up_fault),
        Network::Measured { .. } => None,
        Network::Failed(fault) => Some(fault),
        Network::NotRun => return Err("network not run".into()),
    };
    let net = match fault {
        Some(NetFault::Unsupported) => return Err("unsupported network benchmark".into()),
        Some(fault) => format!("{fault:?}").to_ascii_lowercase(),
        None => "measured".into(),
    };
    Ok(format!(
        "disk={write_mbps:.1}/{read_mbps:.1} MB/s iops={random_iops:.0} net={net} elapsed={:.2}s",
        elapsed.as_secs_f64()
    ))
}

fn durable(dir: &Path) -> Result<(), Error> {
    let from = dir.join("source");
    let to = dir.join("target");
    fs::write(&to, b"old")?;
    fs::write(&from, b"new")?;
    sync_file(&from)?;
    sync_dir(dir)?;
    rename_durable(&from, &to)?;
    if fs::read(&to)? != b"new" || from.exists() {
        return Err("replacement failed".into());
    }
    fs::write(&from, b"retry")?;
    thread::scope(|scope| -> io::Result<()> {
        let (ready, opened) = futures::channel::oneshot::channel();
        scope.spawn(|| {
            let file = fs::File::options().read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).open(&to);
            match file {
                Ok(_held) => {
                    let _ = ready.send(Ok(()));
                    thread::sleep(Duration::from_millis(200));
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            }
        });
        block_on(opened).map_err(io::Error::other)??;
        rename_durable(&from, &to)
    })?;
    if fs::read(to)? != b"retry" || from.exists() {
        return Err("replacement after sharing conflict failed".into());
    }
    Ok(())
}

fn mcp(app: &App) -> Result<String, Error> {
    use std::{
        io::{BufRead, BufReader, Write},
        net::{Ipv4Addr, TcpListener, TcpStream},
    };
    let addr = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?;
    let ai = app.ai();
    let check = (|| -> Result<(), Error> {
        block_on(ai.configure_mcp(true, addr.port()).wait())?;
        let server = ai.servers();
        if !server.mcp_listening || server.mcp_address != format!("http://{addr}/mcp") {
            return Err("MCP did not start on the requested loopback address".into());
        }
        let timeout = Duration::from_secs(5);
        let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        write!(stream, "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
        let mut status = String::new();
        BufReader::new(stream).read_line(&mut status)?;
        if status.split_whitespace().nth(1) != Some("401") {
            return Err(format!("expected HTTP 401, got {status}").into());
        }
        Ok(())
    })();
    block_on(ai.configure_mcp(false, addr.port()).wait())?;
    check?;
    if ai.servers().mcp_listening {
        return Err("MCP still listening".into());
    }
    Ok(addr.port().to_string())
}
