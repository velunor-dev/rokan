//! Installation, update and removal. The new version does the work itself, from a copy in the program folder named
//! rokan-agent.<random>.exe, for the app's script and for `agent.upgrade` alike.
//!
//! rokan-agent.exe is a complete program at every moment: the copy takes its place in one rename, which the disk has
//! before the call returns. A program that runs may be renamed but not replaced, so the old service's process has to
//! be gone first, not only its service stopped. `connect` runs the same file and ends when its pipe closes, hence the
//! retries. The old program stays under a second name until the new one has answered. If anything fails after that
//! everything is put back, and the copy is again where its caller left it. Each step of that is tried even when the one
//! before it failed. A power cut between the two renames of that leaves the old program under its second name and an
//! untouched data folder. The next installation puts it back first.
//!
//! A program that is asked for its version gets as long and as many bytes as on Linux, because an upload may be any
//! program. One that is ended has a reader left behind only while something it started holds the pipe. An uploaded one
//! is copied beside the installed one first, which is where it may be run from. A copy that is gone right after it was
//! written was removed by something else, so the word is `blocked`.
//!
//! install.lock admits one installer at a time. Windows deletes it with its last handle, also when the installer is
//! ended. The service that starts under an installer leaves its files alone. A service of the agent's name with another
//! program is somebody else's. A service that is starting takes no control yet, so a stop is sent again. An agent in
//! the foreground may hold the pipe and answer as the new version, but then the service does not come to run, so
//! success takes a service that runs and an answer with the new version.
//!
//! The last line on standard error of a failure is `rokan-agent: <word>`. Words, not messages, reach the app.
//!
//! Status and ends of services are asked for every 100 ms, by an installer that lives for seconds.
//!
//! The buffers handed to the service manager and the registry are locals that outlive the calls, and handles are
//! owned. The shell gets its texts the same way.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::{Child, Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::mpsc;
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use rokan_collect::{Request, Upgrade, decode_status, newer};
use rokan_winsec::wide_path;
use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::{SEE_MASK_NO_CONSOLE, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows_sys::core::w;

use super::pipe::{Stream, administrator};
use super::service::{PIPE_TAKEN, restart_after_failure};
use super::services::{Handle, configuration, text};
use super::{Layout, folders, wide};
use crate::{VERSION, remaining};

const OLDEST_WINDOWS: [u64; 3] = [10, 0, 17_763];
const PROGRAM_LIMIT: u64 = 64 << 20;
const PAUSE: Duration = Duration::from_millis(100);
const RELEASE_WAIT: Duration = Duration::from_secs(5);
const VERSION_WAIT: Duration = Duration::from_secs(5);
const VERSION_LIMIT: u64 = 128;
const ANSWER_WAIT: Duration = Duration::from_secs(1);
const START_WAIT: Duration = Duration::from_secs(15);
const STOP_WAIT: Duration = Duration::from_secs(30);
const STALE: Duration = Duration::from_secs(600);
const UNINSTALL_KEYS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const SERVICE_ACCESS: u32 = SERVICE_QUERY_CONFIG | SERVICE_CHANGE_CONFIG | SERVICE_QUERY_STATUS | SERVICE_START | SERVICE_STOP | DELETE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fault {
    Root,
    System,
    Older,
    Busy,
    Foreign,
    File,
    Blocked,
    Pipe,
    Start,
    Stop,
    Remove,
}

impl Fault {
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::System => "system",
            Self::Older => "older",
            Self::Busy => "busy",
            Self::Foreign => "foreign",
            Self::File => "file",
            Self::Blocked => "blocked",
            Self::Pipe => "pipe",
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Remove => "remove",
        }
    }
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Self {
        crate::log(format_args!("rokan-agent: {error}"));
        if blocked(&error) { Self::Blocked } else { Self::File }
    }
}

fn is(error: &io::Error, codes: &[u32]) -> bool {
    error.raw_os_error().is_some_and(|code| codes.contains(&(code as u32)))
}

fn blocked(error: &io::Error) -> bool {
    is(error, &[ERROR_VIRUS_INFECTED, ERROR_VIRUS_DELETED])
}

pub(super) fn install(layout: &Layout) -> Result<(), Fault> {
    if !administrator(None)? {
        return Err(Fault::Root);
    }
    if rokan_collect::version(&rokan_host::system().kernel).is_none_or(|version| version < OLDEST_WINDOWS) {
        return Err(Fault::System);
    }
    let own = std::env::current_exe()?;
    let program = layout.program();
    if own.parent() != Some(&layout.programs) || own == program {
        crate::log(format_args!("rokan-agent: install runs from a copy in {}", layout.programs.display()));
        return Err(Fault::File);
    }
    folders::programs(layout)?;
    let _lock = lock(layout)?;
    let old = layout.old_program();
    if !program.exists() && old.exists() {
        rename(&old, &program)?;
    }
    folders::data(layout)?;
    let manager = Handle::manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
    let service = open(&manager, layout)?;
    let installed = version(&program).ok();
    if installed.as_deref().is_some_and(|installed| newer(installed, VERSION)) {
        return Err(Fault::Older);
    }
    let mut work = Work {
        layout,
        manager: &manager,
        own,
        installed,
        before: None,
        service,
        linked: false,
        moved: false,
    };
    let result = work.replace();
    if result.is_err() {
        work.undo();
    }
    result
}

struct Before {
    running: bool,
    start: SERVICE_START_TYPE,
    image: String,
}

struct Work<'a> {
    layout: &'a Layout,
    manager: &'a Handle,
    own: PathBuf,
    installed: Option<String>,
    before: Option<Before>,
    service: Option<Handle>,
    linked: bool,
    moved: bool,
}

impl Work<'_> {
    fn replace(&mut self) -> Result<(), Fault> {
        let program = self.layout.program();
        if let Some(service) = &self.service {
            let (start, image) = configuration(service, |found| (found.dwStartType, unsafe { text(found.lpBinaryPathName) }))?;
            let running = status(service)?.dwCurrentState != SERVICE_STOPPED;
            self.before = Some(Before { running, start, image });
            restart_after_failure(service, false)?;
            stop(service)?;
        }
        if program.exists() {
            let old = self.layout.old_program();
            remove_file(&old)?;
            fs::hard_link(&program, old)?;
            self.linked = true;
        }
        rename(&self.own, &program)?;
        self.moved = true;
        self.register()?;
        let service = self.service.as_ref().ok_or(Fault::Start)?;
        start(service)?;
        answers(self.layout, service)?;
        let _ = fs::remove_file(self.layout.old_program());
        Ok(())
    }

    fn register(&mut self) -> Result<(), Fault> {
        let image = image_path(self.layout);
        match &self.service {
            Some(service) => configure(service, SERVICE_AUTO_START, &image)?,
            None => {
                let (name, title, image) = (wide(&self.layout.name), wide(self.layout.title()), wide(&image));
                let created = Handle::new(unsafe {
                    CreateServiceW(
                        self.manager.raw(),
                        name.as_ptr(),
                        title.as_ptr(),
                        SERVICE_ACCESS,
                        SERVICE_WIN32_OWN_PROCESS,
                        SERVICE_AUTO_START,
                        SERVICE_ERROR_NORMAL,
                        image.as_ptr(),
                        null(),
                        null_mut(),
                        null(),
                        null(),
                        null(),
                    )
                });
                self.service = Some(created.map_err(|error| match error {
                    error if is(&error, &[ERROR_SERVICE_MARKED_FOR_DELETE]) => Fault::Busy,
                    error => error.into(),
                })?);
            }
        }
        list_program(self.layout, VERSION)?;
        Ok(())
    }

    fn undo(&mut self) {
        let program = self.layout.program();
        let mut faults = Vec::new();
        if self.moved {
            faults.extend(self.service.as_ref().and_then(|service| stop(service).err()));
            faults.extend(rename(&program, &self.own).err());
        }
        if self.linked {
            faults.extend(rename(&self.layout.old_program(), &program).err());
        }
        match (&self.before, &self.service) {
            (Some(before), Some(service)) => {
                faults.extend(configure(service, before.start, &before.image).err().map(Fault::from));
                faults.extend(restart_after_failure(service, true).err().map(Fault::from));
                if let (true, Some(version)) = (self.moved, &self.installed) {
                    faults.extend(list_program(self.layout, version).err().map(Fault::from));
                }
                if before.running {
                    faults.extend(start(service).err());
                }
            }
            (None, Some(service)) if self.moved => {
                if unsafe { DeleteService(service.raw()) } == 0 {
                    faults.push(io::Error::last_os_error().into());
                }
                faults.extend(unlist_program(self.layout).err().map(Fault::from));
            }
            _ => {}
        }
        for fault in faults {
            crate::log(format_args!("rokan-agent: restoring the agent: {}", fault.word()));
        }
    }
}

pub(super) fn uninstall(layout: &Layout, keep_data: bool) -> Result<(), Fault> {
    if !administrator(None)? {
        return elevate(keep_data);
    }
    folders::check(layout)?;
    let lock = if layout.programs.exists() { Some(lock(layout)?) } else { None };
    if let Some(service) = open(&Handle::manager(SC_MANAGER_CONNECT)?, layout)? {
        restart_after_failure(&service, false)?;
        if let Err(fault) = stop(&service) {
            let _ = restart_after_failure(&service, true);
            return Err(fault);
        }
        if unsafe { DeleteService(service.raw()) } == 0 && !is(&io::Error::last_os_error(), &[ERROR_SERVICE_MARKED_FOR_DELETE]) {
            return Err(Fault::Remove);
        }
    }
    let removed = |result: io::Result<()>| {
        result.map_err(|error| {
            crate::log(format_args!("rokan-agent: {error}"));
            Fault::Remove
        })
    };
    removed(unlist_program(layout))?;
    if !keep_data {
        removed(remove_folder(&layout.data))?;
        if let Some(parent) = layout.shared_parent() {
            let _ = fs::remove_dir(parent);
        }
    }
    let own = std::env::current_exe()?;
    if own.starts_with(&layout.programs) {
        let aside = PathBuf::from(format!(r"C:\Windows\Temp\rokan-agent-{}.exe", random()?));
        removed(fs::rename(own, &aside))?;
        unsafe { MoveFileExW(wide_path(&aside)?.as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
    }
    drop(lock);
    removed(remove_folder(&layout.programs))
}

fn elevate(keep_data: bool) -> Result<(), Fault> {
    let program = wide_path(&std::env::current_exe()?)?;
    let mut words = std::env::args().skip(1).collect::<Vec<_>>();
    words.retain(|word| word != KEEP_DATA);
    if keep_data {
        words.insert(1, KEEP_DATA.into());
    }
    let words = wide(&words.join(" "));
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NO_CONSOLE,
        lpVerb: w!("runas"),
        lpFile: program.as_ptr(),
        lpParameters: words.as_ptr(),
        nShow: SW_HIDE,
        ..unsafe { std::mem::zeroed() }
    };
    if unsafe { ShellExecuteExW(&mut request) } == 0 || request.hProcess.is_null() {
        return Err(Fault::Root);
    }
    let mut code = 1;
    unsafe {
        let process = OwnedHandle::from_raw_handle(request.hProcess);
        WaitForSingleObject(process.as_raw_handle(), INFINITE);
        GetExitCodeProcess(process.as_raw_handle(), &mut code);
    }
    if code == 0 { Ok(()) } else { Err(Fault::Remove) }
}

pub(super) const KEEP_DATA: &str = "--keep-data";

pub(super) fn stage(layout: &Layout, body: &[u8]) -> Result<PathBuf, &'static str> {
    let upload = Upgrade::decode(body).ok_or("file")?;
    let path = Path::new(&upload.path);
    let on_disk = matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)));
    if !path.is_absolute() || !on_disk {
        return Err("file");
    }
    let source = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|error| word(&error, "file"))?;
    let metadata = source.metadata().map_err(|_| "file")?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || metadata.len() > PROGRAM_LIMIT {
        return Err("file");
    }
    drop(lock(layout).map_err(Fault::word)?);
    let copy = layout.programs.join(format!("rokan-agent.{}.exe", random().map_err(|_| "file")?));
    let checked = check(layout, source, &copy, &upload.sha256);
    if checked.is_err() {
        let _ = fs::remove_file(&copy);
    }
    checked.map(|()| copy)
}

fn check(layout: &Layout, source: File, copy: &Path, sum: &str) -> Result<(), &'static str> {
    let mut file = File::options().write(true).create_new(true).open(copy).map_err(|error| word(&error, "file"))?;
    let length = io::copy(&mut source.take(PROGRAM_LIMIT + 1), &mut file).map_err(|error| word(&error, "file"))?;
    file.sync_all().map_err(|error| word(&error, "file"))?;
    drop(file);
    if length > PROGRAM_LIMIT {
        return Err("file");
    }
    if checksum(copy).map_err(|error| gone(&error, "file"))? != sum {
        return Err("sum");
    }
    let next = version(copy).map_err(|error| gone(&error, "exec"))?;
    if rokan_collect::version(&next).is_none() {
        return Err("exec");
    }
    let same = checksum(&layout.program()).is_ok_and(|installed| installed == sum);
    if newer(VERSION, &next) || same { Err("older") } else { Ok(()) }
}

fn word(error: &io::Error, other: &'static str) -> &'static str {
    if blocked(error) { "blocked" } else { other }
}

fn gone(error: &io::Error, other: &'static str) -> &'static str {
    if error.kind() == ErrorKind::NotFound { "blocked" } else { word(error, other) }
}

pub(super) fn hand_over(layout: &Layout, copy: &Path) -> io::Result<Child> {
    let mut command = Command::new(copy);
    command.arg("install").args(layout.argument());
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit());
    command.creation_flags(CREATE_NO_WINDOW).spawn()
}

pub(super) fn started(layout: &Layout) -> io::Result<()> {
    if let Ok(Some(service)) = open(&Handle::manager(SC_MANAGER_CONNECT)?, layout) {
        restart_after_failure(&service, true)?;
    }
    let Ok(_lock) = lock(layout) else { return Ok(()) };
    for entry in fs::read_dir(&layout.programs)? {
        let entry = entry?;
        let (name, path) = (entry.file_name(), entry.path());
        let name = name.to_string_lossy();
        let copy = name.starts_with("rokan-agent.") && name.ends_with(".exe") && path != layout.program();
        let stale = || entry.metadata()?.created().map(|at| at.elapsed().is_ok_and(|age| age > STALE));
        if path == layout.old_program() || copy && stale()? {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn lock(layout: &Layout) -> Result<File, Fault> {
    let lock = File::options()
        .access_mode(GENERIC_WRITE | DELETE)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(layout.programs.join("install.lock"));
    lock.map_err(|error| match error {
        error if is(&error, &[ERROR_SHARING_VIOLATION, ERROR_ACCESS_DENIED, ERROR_DELETE_PENDING]) => Fault::Busy,
        error => error.into(),
    })
}

fn open(manager: &Handle, layout: &Layout) -> Result<Option<Handle>, Fault> {
    let name = wide(&layout.name);
    match Handle::new(unsafe { OpenServiceW(manager.raw(), name.as_ptr(), SERVICE_ACCESS) }) {
        Ok(service) => {
            let image = configuration(&service, |found| unsafe { text(found.lpBinaryPathName) })?;
            if ours(&image, &layout.program()) {
                Ok(Some(service))
            } else {
                Err(Fault::Foreign)
            }
        }
        Err(error) if is(&error, &[ERROR_SERVICE_DOES_NOT_EXIST]) => Ok(None),
        Err(error) if is(&error, &[ERROR_SERVICE_MARKED_FOR_DELETE]) => Err(Fault::Busy),
        Err(error) => Err(error.into()),
    }
}

fn image_path(layout: &Layout) -> String {
    let argument = layout.argument().map(|name| format!(" {name}")).unwrap_or_default();
    format!("\"{}\" run{argument}", layout.program().display())
}

fn ours(image: &str, program: &Path) -> bool {
    let quoted = image.strip_prefix('"').and_then(|rest| rest.split_once('"'));
    quoted.is_some_and(|(path, _)| path.eq_ignore_ascii_case(&program.to_string_lossy()))
}

fn configure(service: &Handle, start: SERVICE_START_TYPE, image: &str) -> io::Result<()> {
    let image = wide(image);
    let changed = unsafe {
        ChangeServiceConfigW(
            service.raw(),
            SERVICE_WIN32_OWN_PROCESS,
            start,
            SERVICE_ERROR_NORMAL,
            image.as_ptr(),
            null(),
            null_mut(),
            null(),
            w!("LocalSystem"),
            null(),
            null(),
        )
    };
    if changed == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn status(service: &Handle) -> io::Result<SERVICE_STATUS_PROCESS> {
    let mut status: SERVICE_STATUS_PROCESS = unsafe { std::mem::zeroed() };
    let mut needed = 0;
    let size = size_of_val(&status) as u32;
    if unsafe { QueryServiceStatusEx(service.raw(), SC_STATUS_PROCESS_INFO, (&raw mut status).cast(), size, &mut needed) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(status)
}

fn stop(service: &Handle) -> Result<(), Fault> {
    let deadline = Instant::now() + STOP_WAIT;
    let mut process: Option<OwnedHandle> = None;
    loop {
        let now = status(service)?;
        if process.is_none() && now.dwProcessId != 0 {
            let opened = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, now.dwProcessId) };
            process = (!opened.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(opened) });
        }
        let ended = process
            .as_ref()
            .is_none_or(|process| unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } == WAIT_OBJECT_0);
        if now.dwCurrentState == SERVICE_STOPPED && ended {
            return Ok(());
        }
        if now.dwCurrentState != SERVICE_STOPPED && now.dwCurrentState != SERVICE_STOP_PENDING {
            let mut answer: SERVICE_STATUS = unsafe { std::mem::zeroed() };
            unsafe { ControlService(service.raw(), SERVICE_CONTROL_STOP, &mut answer) };
        }
        remaining(deadline).ok_or(Fault::Stop)?;
        sleep(PAUSE);
    }
}

fn start(service: &Handle) -> Result<(), Fault> {
    if unsafe { StartServiceW(service.raw(), 0, null()) } != 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if is(&error, &[ERROR_SERVICE_ALREADY_RUNNING]) {
        return Ok(());
    }
    crate::log(format_args!("rokan-agent: start: {error}"));
    Err(if gone(&error, "") == "blocked" { Fault::Blocked } else { Fault::Start })
}

fn answers(layout: &Layout, service: &Handle) -> Result<(), Fault> {
    let deadline = Instant::now() + START_WAIT;
    loop {
        let now = status(service)?;
        if now.dwCurrentState == SERVICE_STOPPED {
            let taken = now.dwWin32ExitCode == ERROR_SERVICE_SPECIFIC_ERROR && now.dwServiceSpecificExitCode == PIPE_TAKEN;
            return Err(if taken { Fault::Pipe } else { Fault::Start });
        }
        let limit = deadline.min(Instant::now() + ANSWER_WAIT);
        let reply = Stream::connect(&layout.pipe()).and_then(|stream| crate::ask(stream, Request::Status, limit));
        if now.dwCurrentState == SERVICE_RUNNING
            && let Ok(Some(body)) = reply
            && std::str::from_utf8(&body)
                .ok()
                .and_then(decode_status)
                .is_some_and(|status| status.version == VERSION)
        {
            return Ok(());
        }
        remaining(deadline).ok_or(Fault::Start)?;
        sleep(PAUSE);
    }
}

pub(super) fn rename(from: &Path, to: &Path) -> Result<(), Fault> {
    let deadline = Instant::now() + RELEASE_WAIT;
    let (from, to) = (wide_path(from)?, wide_path(to)?);
    loop {
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) } != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if !is(&error, &[ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION]) {
            return Err(error.into());
        }
        remaining(deadline).ok_or(Fault::Busy)?;
        sleep(PAUSE);
    }
}

pub(crate) fn save(path: &Path, content: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut file = File::create(&new)?;
    file.write_all(content)?;
    file.sync_all()?;
    drop(file);
    rename(&new, path).map_err(|fault| io::Error::other(fault.word()))
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn remove_folder(path: &Path) -> io::Result<()> {
    let deadline = Instant::now() + RELEASE_WAIT;
    loop {
        match fs::remove_dir_all(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) if remaining(deadline).is_none() => return Err(error),
            Err(_) => sleep(PAUSE),
            Ok(()) => return Ok(()),
        }
    }
}

fn version(program: &Path) -> io::Result<String> {
    let mut child = Command::new(program)
        .arg("version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let text = told(&mut child, Instant::now() + VERSION_WAIT);
    if text.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    text
}

fn told(child: &mut Child, deadline: Instant) -> io::Result<String> {
    let output = child.stdout.take().ok_or(ErrorKind::BrokenPipe)?;
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let _ = sender.send(output.take(VERSION_LIMIT + 1).read_to_end(&mut bytes).map(|_| bytes));
    })?;
    let bytes = receiver
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| ErrorKind::TimedOut)??;
    if bytes.len() as u64 > VERSION_LIMIT {
        return Err(ErrorKind::InvalidData.into());
    }
    let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
    if unsafe { WaitForSingleObject(child.as_raw_handle(), left) } != WAIT_OBJECT_0 {
        return Err(ErrorKind::TimedOut.into());
    }
    if !child.wait()?.success() {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(String::from_utf8_lossy(&bytes).trim_end().to_owned())
}

fn checksum(path: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut Hashing(&mut hash))?;
    Ok(hex::encode(hash.finalize()))
}

struct Hashing<'a>(&'a mut Sha256);

impl Write for Hashing<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn random() -> io::Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(hex::encode(bytes))
}

fn list_program(layout: &Layout, version: &str) -> io::Result<()> {
    let mut key = null_mut();
    let path = wide(&format!(r"{UNINSTALL_KEYS}\{}", layout.name));
    succeeded(unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            path.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
        )
    })?;
    let program = layout.program();
    let quoted = format!("\"{}\"", program.display());
    let argument = layout.argument().map(|name| format!(" {name}")).unwrap_or_default();
    let texts = [
        ("DisplayName", layout.title().to_owned()),
        ("DisplayVersion", version.to_owned()),
        ("Publisher", "Rokan".to_owned()),
        ("DisplayIcon", program.display().to_string()),
        ("UninstallString", format!("{quoted} uninstall{argument}")),
    ];
    let size = program.metadata().map_or(0, |metadata| metadata.len().div_ceil(1024) as u32);
    let numbers = [("EstimatedSize", size), ("NoModify", 1), ("NoRepair", 1)];
    let set = |name: &str, kind, bytes: &[u8]| succeeded(unsafe { RegSetValueExW(key, wide(name).as_ptr(), 0, kind, bytes.as_ptr(), bytes.len() as u32) });
    let result = texts
        .iter()
        .try_for_each(|(name, text)| {
            let bytes: Vec<u8> = wide(text).into_iter().flat_map(u16::to_le_bytes).collect();
            set(name, REG_SZ, &bytes)
        })
        .and_then(|()| numbers.iter().try_for_each(|(name, number)| set(name, REG_DWORD, &number.to_le_bytes())));
    unsafe { RegCloseKey(key) };
    result
}

fn unlist_program(layout: &Layout) -> io::Result<()> {
    let path = wide(&format!(r"{UNINSTALL_KEYS}\{}", layout.name));
    match unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, path.as_ptr()) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        status => succeeded(status),
    }
}

fn succeeded(status: WIN32_ERROR) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fault_words_are_lowercase_letters() {
        let faults = [
            Fault::Root,
            Fault::System,
            Fault::Older,
            Fault::Busy,
            Fault::Foreign,
            Fault::File,
            Fault::Blocked,
            Fault::Pipe,
            Fault::Start,
            Fault::Stop,
            Fault::Remove,
        ];
        for fault in faults {
            assert_eq!(fault.word(), format!("{fault:?}").to_lowercase());
        }
    }

    #[test]
    fn errors_of_antivirus_software_are_blocked() {
        for (code, fault, word) in [
            (225, Fault::Blocked, "blocked"),
            (226, Fault::Blocked, "blocked"),
            (112, Fault::File, "exec"),
            (2, Fault::File, "blocked"),
        ] {
            let error = || io::Error::from_raw_os_error(code);
            assert_eq!(Fault::from(error()), fault, "{code}");
            assert_eq!(gone(&error(), "exec"), word, "{code}");
        }
    }

    #[test]
    fn a_quoted_image_path_is_recognized_as_ours() {
        let layout = Layout::system();
        assert_eq!(image_path(&layout), r#""C:\Program Files\Rokan Agent\rokan-agent.exe" run"#);
        for (image, expected) in [
            (r#""C:\Program Files\Rokan Agent\rokan-agent.exe" run"#, true),
            (r#""c:\program files\rokan agent\ROKAN-AGENT.EXE" run"#, true),
            (r"C:\Program Files\Rokan Agent\rokan-agent.exe run", false),
            (r#""C:\Program Files\Rokan Agent\rokan-agent.exe.exe" run"#, false),
            (r#""C:\Tools\rokan-agent.exe" run"#, false),
            ("", false),
        ] {
            assert_eq!(ours(image, &layout.program()), expected, "{image}");
        }
    }
}
