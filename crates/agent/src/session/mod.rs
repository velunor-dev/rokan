//! Kept terminal commands on Linux and macOS. Each PTY belongs to an independent holder that
//! survives SSH disconnects and sampler upgrades. A holder crash or logind's KillUserProcesses
//! can still lose the session. There is no per-account memory cap.
//!
//! Use rokan_collect::session for names and framing. Check the socket peer's uid before
//! bridging. Keep attach frame-agnostic so an upgraded agent can join an old holder. A `new`
//! header means this attach launched the holder. See host.rs for which RUN wins.
//!
//! Strip trailing slashes before O_NOFOLLOW so a final symlink cannot be followed. Pin both
//! private directories by descriptor and work relative to sessions/ to avoid path substitution
//! and Unix socket path limits. Serialize binding, stale socket removal and retirement with the
//! directory lock. After acquiring it, reject an unlinked lock or a detached directory. A full
//! backlog means live, never stale. List releases the lock before reading HELLO and reports
//! zeros for busy or silent holders.
//!
//! Require an EXIT with a code to confirm END. End-all holds the lock through the replies to
//! exclude new sessions. A busy holder can exhaust the deadline. Accepted ENDs cannot be
//! rolled back. Detach sessions/ before unlinking through the pinned descriptors so a
//! replacement is untouched. Retry removal because a late admit can recreate the lock before
//! noticing detachment. On macOS setting a read timeout after peer close can fail with EINVAL
//! when reading no longer blocks.
//!
//! `unsafe` here, and what each relies on: `getuid` takes nothing; `fchdir`, `mkdirat`, `openat`,
//! `renameat`, `unlinkat` and `flock` use owned descriptors. Paths are NUL-terminated literals
//! or `CString`s. Take ownership of the result of `openat` just once with `OwnedFd::from_raw_fd`.
//! `dial` checks length and NUL before copying the path into a zeroed `sockaddr_un`. It owns
//! the socket descriptor once, uses it for `fcntl` and passes the address and length to
//! `connect`. See access.rs for peer credentials and host.rs for holder safety.

#![cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]

pub mod buffer;
mod host;
pub mod modes;

use std::ffi::{CStr, CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::access::peer;
use rokan_collect::session::{self as wire, Decoder, Hello, Listed, Opened};

const END_WAIT: Duration = Duration::from_secs(15);
const ATTACH_WAIT: Duration = Duration::from_secs(5);
const HOST_WAIT: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_millis(100);
const HELLO_WAIT: Duration = Duration::from_secs(1);
const LIST_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(10);

struct Pinned {
    root: File,
    sessions: File,
}

enum Dial {
    Open(UnixStream),
    Stale,
    Busy,
}

pub fn host(directory: &Path, name: &str) -> io::Result<()> {
    named(name)?;
    let pinned = enter(directory, true)?.ok_or_else(|| io::Error::other("no session directory"))?;
    host::start(name, pinned)
}

pub fn attach(directory: &Path, name: &str, new: bool) -> io::Result<()> {
    named(name)?;
    if enter(directory, new)?.is_none() {
        return header(name, Opened::Gone);
    }
    let path = socket(Path::new(""), name);
    let deadline = Instant::now() + ATTACH_WAIT;
    let mut started = false;
    let stream = loop {
        match dial(&path, deadline)? {
            Dial::Open(stream) => break stream,
            Dial::Busy => return Err(io::Error::other("the session does not accept connections")),
            Dial::Stale if !new => return header(name, Opened::Gone),
            Dial::Stale => {}
        }
        if crate::remaining(deadline).is_none() {
            return Err(io::Error::other("the session did not start"));
        }
        started = std::process::Command::new(std::env::current_exe()?)
            .args(["session".as_ref(), "host".as_ref(), directory.as_os_str(), name.as_ref()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?
            .success();
        if !started {
            std::thread::sleep(RETRY);
        }
    };
    if peer(&stream) != Some(uid()) {
        return Err(io::Error::other("the session's socket is not the user's"));
    }
    header(name, if started { Opened::New } else { Opened::Old })?;
    crate::bridge(stream)
}

pub fn list(directory: &Path) -> io::Result<()> {
    let Some(pinned) = enter(directory, false)? else {
        return Ok(());
    };
    let mut stdout = io::stdout().lock();
    for listed in listing(Path::new(""), &pinned, uid(), peer)? {
        stdout.write_all(wire::line(&listed).as_bytes())?;
    }
    stdout.flush()
}

pub fn end(directory: &Path, name: Option<&str>) -> io::Result<()> {
    if let Some(name) = name {
        named(name)?;
    }
    let Some(pinned) = enter(directory, false)? else {
        return match name {
            Some(_) => Err(io::Error::other("no such session")),
            None => Ok(()),
        };
    };
    match name {
        Some(name) => end_one(Path::new(""), name, uid(), peer),
        None => end_all(Path::new(""), &pinned, uid(), peer),
    }
}

fn named(name: &str) -> io::Result<()> {
    if wire::name(name) {
        Ok(())
    } else {
        Err(io::Error::other("a session name is 32 lowercase hex digits"))
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn unsupported() -> io::Error {
    io::Error::other("kept sessions are supported on Linux and macOS only")
}

fn uid() -> u32 {
    unsafe { libc::getuid() }
}

fn header(name: &str, opened: Opened) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(wire::header(name, opened).as_bytes())?;
    stdout.flush()
}

fn socket(at: &Path, name: &str) -> PathBuf {
    at.join(format!("{name}.sock"))
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn enter(directory: &Path, create: bool) -> io::Result<Option<Pinned>> {
    let Some(pinned) = pin(directory, uid(), create)? else {
        return Ok(None);
    };
    if unsafe { libc::fchdir(pinned.sessions.as_raw_fd()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(pinned))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn enter(_: &Path, _: bool) -> io::Result<Option<Pinned>> {
    Err(unsupported())
}

fn pin(directory: &Path, uid: u32, create: bool) -> io::Result<Option<Pinned>> {
    if !directory.is_absolute() {
        return Err(io::Error::other("the session directory must be an absolute path"));
    }
    let bytes = directory.as_os_str().as_bytes();
    let end = bytes.iter().rposition(|&byte| byte != b'/').map_or(1, |at| at + 1);
    let directory = Path::new(OsStr::from_bytes(bytes.get(..end).unwrap_or(bytes)));
    if create {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(directory)?;
    }
    let root = match OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(directory) {
        Err(error) if error.kind() == ErrorKind::NotFound && !create => return Ok(None),
        root => root?,
    };
    private(&root, uid)?;
    if create && unsafe { libc::mkdirat(root.as_raw_fd(), c"sessions".as_ptr(), 0o700) } != 0 {
        let error = io::Error::last_os_error();
        if error.kind() != ErrorKind::AlreadyExists {
            return Err(error);
        }
    }
    let sessions = match child(&root, c"sessions") {
        Err(error) if error.kind() == ErrorKind::NotFound && !create => return Ok(None),
        sessions => sessions?,
    };
    private(&sessions, uid)?;
    Ok(Some(Pinned { root, sessions }))
}

fn child(root: &File, name: &CStr) -> io::Result<File> {
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let fd = unsafe { libc::openat(root.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
}

fn private(directory: &File, uid: u32) -> io::Result<()> {
    let metadata = directory.metadata()?;
    if metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o077 == 0 {
        Ok(())
    } else {
        Err(io::Error::other("the session directory must be the user's own and closed to group and others"))
    }
}

fn current(pinned: &Pinned) -> io::Result<bool> {
    let held = pinned.sessions.metadata()?;
    Ok(child(&pinned.root, c"sessions")
        .and_then(|now| now.metadata())
        .is_ok_and(|now| (now.dev(), now.ino()) == (held.dev(), held.ino())))
}

fn admit(at: &Path, pinned: &Pinned, deadline: Instant) -> io::Result<Option<File>> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(at.join("lock"))?;
    while unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let error = io::Error::last_os_error();
        match error.kind() {
            ErrorKind::Interrupted => {}
            ErrorKind::WouldBlock if crate::remaining(deadline).is_some() => std::thread::sleep(POLL),
            ErrorKind::WouldBlock => return Err(io::Error::other("the session directory is busy")),
            _ => return Err(error),
        }
    }
    if lock.metadata()?.nlink() == 0 || !current(pinned)? {
        return Ok(None);
    }
    Ok(Some(lock))
}

fn dial(path: &Path, deadline: Instant) -> io::Result<Dial> {
    let bytes = path.as_os_str().as_bytes();
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.len() >= address.sun_path.len() || bytes.contains(&0) {
        return Err(io::Error::new(ErrorKind::InvalidInput, "the socket path is too long"));
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (to, from) in address.sun_path.iter_mut().zip(bytes) {
        *to = libc::c_char::from_ne_bytes([*from]);
    }
    let length = (std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1) as libc::socklen_t;
    loop {
        let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let socket = unsafe { OwnedFd::from_raw_fd(fd) };
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0
            || flags < 0
            || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
        {
            return Err(io::Error::last_os_error());
        }
        if unsafe { libc::connect(fd, (&raw const address).cast(), length) } == 0 {
            let stream = UnixStream::from(socket);
            stream.set_nonblocking(false)?;
            return Ok(Dial::Open(stream));
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ECONNREFUSED | libc::ENOENT) => return Ok(Dial::Stale),
            Some(libc::EAGAIN) if crate::remaining(deadline).is_some() => std::thread::sleep(POLL),
            Some(libc::EAGAIN) => return Ok(Dial::Busy),
            _ => return Err(error),
        }
    }
}

fn names(at: &Path) -> io::Result<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(at.join("."))?
        .filter_map(|entry| {
            let file = entry.ok()?.file_name();
            let name = file.to_str()?.strip_suffix(".sock")?;
            wire::name(name).then(|| name.to_owned())
        })
        .collect();
    names.sort();
    Ok(names)
}

fn listing(at: &Path, pinned: &Pinned, uid: u32, peer: impl Fn(&UnixStream) -> Option<u32>) -> io::Result<Vec<Listed>> {
    let deadline = Instant::now() + LIST_WAIT;
    let Some(lock) = admit(at, pinned, deadline)? else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for name in names(at)? {
        let path = socket(at, &name);
        match dial(&path, deadline.min(Instant::now() + HELLO_WAIT)) {
            Ok(Dial::Open(stream)) => found.push((name, Some(stream))),
            Ok(Dial::Busy) => found.push((name, None)),
            Ok(Dial::Stale) => {
                let _ = fs::remove_file(path);
            }
            Err(_) => {}
        }
    }
    drop(lock);
    let mut listed = Vec::new();
    for (name, stream) in found {
        let hello = match &stream {
            Some(stream) if peer(stream) != Some(uid) => continue,
            Some(stream) => hello(stream, deadline),
            None => None,
        };
        listed.push(Listed {
            name,
            created: hello.map_or(0, |hello| hello.created),
            attached: hello.map_or(0, |hello| hello.attached),
        });
    }
    Ok(listed)
}

fn timeout(stream: &UnixStream, wait: Duration) -> io::Result<()> {
    match stream.set_read_timeout(Some(wait)) {
        Err(error) if error.kind() != ErrorKind::InvalidInput => Err(error),
        _ => Ok(()),
    }
}

fn hello(mut stream: &UnixStream, deadline: Instant) -> Option<Hello> {
    let until = Instant::now() + crate::remaining(deadline)?.min(HELLO_WAIT);
    let (mut decoder, mut chunk) = (Decoder::default(), [0; 64]);
    loop {
        match decoder.frame() {
            Ok(Some((wire::HELLO, payload))) => return Hello::parse(&payload),
            Ok(None) => {}
            _ => return None,
        }
        timeout(stream, crate::remaining(until)?).ok()?;
        match stream.read(&mut chunk) {
            Ok(0) => return None,
            Ok(read) => decoder.push(&chunk[..read]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

fn ask_end(mut stream: UnixStream, uid: u32, peer: &impl Fn(&UnixStream) -> Option<u32>, deadline: Instant) -> io::Result<UnixStream> {
    if peer(&stream) != Some(uid) {
        return Err(io::Error::other("a session's socket is not the user's"));
    }
    stream.set_write_timeout(Some(crate::remaining(deadline).ok_or(ErrorKind::TimedOut)?))?;
    let mut frame = Vec::new();
    wire::encode(wire::END, &[], &mut frame);
    stream.write_all(&frame)?;
    Ok(stream)
}

fn exited(mut stream: &UnixStream, deadline: Instant) -> io::Result<()> {
    let (mut decoder, mut chunk) = (Decoder::default(), [0; 4096]);
    loop {
        loop {
            match decoder.frame() {
                Ok(Some((wire::EXIT, payload))) => {
                    return wire::exit(&payload)
                        .map(drop)
                        .ok_or_else(|| io::Error::other("the session's exit is malformed"));
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => return Err(io::Error::other("the session sent a frame over the limit")),
            }
        }
        let late = || io::Error::other("the session did not end in time");
        timeout(stream, crate::remaining(deadline).ok_or_else(late)?)?;
        match stream.read(&mut chunk) {
            Ok(0) => return Err(io::Error::other("the session closed without ending")),
            Ok(read) => decoder.push(&chunk[..read]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Err(late()),
            Err(error) => return Err(error),
        }
    }
}

fn end_one(at: &Path, name: &str, uid: u32, peer: impl Fn(&UnixStream) -> Option<u32>) -> io::Result<()> {
    let deadline = Instant::now() + END_WAIT;
    match dial(&socket(at, name), deadline)? {
        Dial::Open(stream) => exited(&ask_end(stream, uid, &peer, deadline)?, deadline),
        Dial::Stale => Err(io::Error::other("no such session")),
        Dial::Busy => Err(io::Error::other("the session does not accept connections")),
    }
}

fn end_all(at: &Path, pinned: &Pinned, uid: u32, peer: impl Fn(&UnixStream) -> Option<u32>) -> io::Result<()> {
    let deadline = Instant::now() + END_WAIT;
    let Some(lock) = admit(at, pinned, deadline)? else {
        return Ok(());
    };
    let mut ending = Vec::new();
    for name in names(at)? {
        match dial(&socket(at, &name), deadline)? {
            Dial::Open(stream) => ending.push(ask_end(stream, uid, &peer, deadline)?),
            Dial::Stale => {}
            Dial::Busy => return Err(io::Error::other("a session does not accept connections")),
        }
    }
    for stream in &ending {
        exited(stream, deadline)?;
    }
    let entries = fs::read_dir(at.join("."))?
        .map(|entry| CString::new(entry?.file_name().into_vec()).map_err(io::Error::other))
        .collect::<io::Result<Vec<CString>>>()?;
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let detached = CString::new(format!(".sessions.{}.{nanos}", std::process::id())).map_err(io::Error::other)?;
    let root = pinned.root.as_raw_fd();
    if unsafe { libc::renameat(root, c"sessions".as_ptr(), root, detached.as_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    for entry in entries {
        if unsafe { libc::unlinkat(pinned.sessions.as_raw_fd(), entry.as_ptr(), 0) } != 0 {
            let error = io::Error::last_os_error();
            if error.kind() != ErrorKind::NotFound {
                return Err(error);
            }
        }
    }
    while unsafe { libc::unlinkat(root, detached.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
        let error = io::Error::last_os_error();
        if error.kind() != ErrorKind::DirectoryNotEmpty || crate::remaining(deadline).is_none() {
            return Err(error);
        }
        if unsafe { libc::unlinkat(pinned.sessions.as_raw_fd(), c"lock".as_ptr(), 0) } != 0 {
            let error = io::Error::last_os_error();
            if error.kind() != ErrorKind::NotFound {
                return Err(error);
            }
        }
    }
    drop(lock);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::os::unix::net::UnixListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::{self, JoinHandle};

    use super::*;

    const NAME: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_peer_is_checked() {
        let dir = directory();
        let path = socket(dir.path(), NAME);
        let listener = UnixListener::bind(&path).unwrap();
        let Dial::Open(client) = dial(&path, Instant::now()).unwrap() else { panic!() };
        let (mut server, _) = listener.accept().unwrap();
        assert_eq!(peer(&server), Some(uid()));
        assert_eq!(peer(&client), Some(uid()));
        assert!(ask_end(client, uid() ^ 1, &peer, Instant::now() + END_WAIT).is_err());
        assert_eq!(server.read(&mut [0]).unwrap(), 0);
    }

    pub(super) fn directory() -> tempfile::TempDir {
        let directory = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        directory
    }

    fn made(path: &Path, mode: u32) -> PathBuf {
        fs::create_dir(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        path.to_owned()
    }

    fn holder(listener: UnixListener, created: u64, answer: bool) -> JoinHandle<()> {
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut frames = Vec::new();
            let hello = Hello {
                protocol: wire::PROTOCOL,
                created,
                attached: 2,
            };
            wire::encode(wire::HELLO, &hello.payload(), &mut frames);
            stream.write_all(&frames).unwrap();
            let mut end = [0; 5];
            if stream.read_exact(&mut end).is_ok() && answer {
                assert_eq!(end, [wire::END, 0, 0, 0, 0]);
                frames.clear();
                wire::encode(wire::EXIT, &0i32.to_be_bytes(), &mut frames);
                stream.write_all(&frames).unwrap();
            }
        })
    }

    #[test]
    fn a_directory_that_is_a_link_or_open_to_others_or_not_ours_is_refused() {
        let me = uid();
        let base = directory();
        let good = made(&base.path().join("good"), 0o700);
        assert!(pin(&good, me, false).unwrap().is_none());
        assert!(pin(&good, me, true).unwrap().is_some());
        assert_eq!(fs::metadata(good.join("sessions")).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(pin(&good, me, false).unwrap().is_some());
        assert!(pin(&good, me + 1, false).is_err());
        assert!(pin(&base.path().join("missing"), me, false).unwrap().is_none());

        let link = base.path().join("link");
        symlink(&good, &link).unwrap();
        let open = made(&base.path().join("open"), 0o750);
        let slashed = base.path().join("link/");
        let doubled = PathBuf::from(format!("{}//", link.display()));
        assert!(pin(&PathBuf::from(format!("{}/", good.display())), me, false).unwrap().is_some());
        assert!(pin(Path::new("good"), me, false).is_err());
        for refused in [&link, &open, &slashed, &doubled] {
            assert!(pin(refused, me, false).is_err());
            assert!(pin(refused, me, true).is_err());
        }
        assert!(!open.join("sessions").exists());

        let inner = made(&base.path().join("inner"), 0o700);
        symlink(good.join("sessions"), inner.join("sessions")).unwrap();
        let wide = made(&base.path().join("wide"), 0o700);
        made(&wide.join("sessions"), 0o770);
        for refused in [&inner, &wide] {
            assert!(pin(refused, me, false).is_err());
            assert!(pin(refused, me, true).is_err());
        }
    }

    #[test]
    fn a_refused_socket_is_removed_under_the_lock_and_a_live_one_is_not() {
        let me = uid();
        let base = directory();
        let pinned = pin(base.path(), me, true).unwrap().unwrap();
        let at = base.path().join("sessions");
        let live = holder(UnixListener::bind(socket(&at, NAME)).unwrap(), 7, false);
        drop(UnixListener::bind(socket(&at, OTHER)).unwrap());
        let lock = admit(&at, &pinned, Instant::now()).unwrap().unwrap();
        let lister = {
            let (at, root) = (at.clone(), base.path().to_owned());
            thread::spawn(move || listing(&at, &pin(&root, me, false).unwrap().unwrap(), me, |_| Some(me)))
        };
        thread::sleep(Duration::from_millis(300));
        assert!(socket(&at, OTHER).exists());
        drop(lock);
        let listed = lister.join().unwrap().unwrap();
        let expected = Listed {
            name: NAME.to_owned(),
            created: 7,
            attached: 2,
        };
        assert_eq!(listed, [expected]);
        assert!(!socket(&at, OTHER).exists() && socket(&at, NAME).exists());
        live.join().unwrap();
    }

    fn later() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    #[test]
    fn a_lock_whose_link_count_is_zero_or_whose_directory_moved_refuses_to_start() {
        let me = uid();
        let base = directory();
        let pinned = pin(base.path(), me, true).unwrap().unwrap();
        let at = base.path().join("sessions");
        let held = admit(&at, &pinned, later()).unwrap().unwrap();
        let waiter = {
            let (at, root) = (at.clone(), base.path().to_owned());
            thread::spawn(move || admit(&at, &pin(&root, me, false).unwrap().unwrap(), later()).map(|lock| lock.is_none()))
        };
        thread::sleep(Duration::from_millis(300));
        fs::remove_file(at.join("lock")).unwrap();
        drop(held);
        assert!(waiter.join().unwrap().unwrap());
        assert!(admit(&at, &pinned, later()).unwrap().is_some());

        fs::rename(&at, base.path().join("moved")).unwrap();
        made(&at, 0o700);
        let moved = base.path().join("moved");
        assert!(admit(&moved, &pinned, later()).unwrap().is_none());
        assert!(admit(&at, &pin(base.path(), me, false).unwrap().unwrap(), later()).unwrap().is_some());
    }

    #[test]
    fn taking_the_lock_gives_up_at_its_deadline() {
        let me = uid();
        let base = directory();
        let pinned = pin(base.path(), me, true).unwrap().unwrap();
        let at = base.path().join("sessions");
        let _held = admit(&at, &pinned, later()).unwrap().unwrap();
        let other = pin(base.path(), me, false).unwrap().unwrap();
        let begun = Instant::now();
        assert!(admit(&at, &other, begun + Duration::from_millis(200)).is_err());
        assert!(begun.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn session_starts_without_program_file_in_its_directory() {
        let base = directory();
        let pinned = pin(base.path(), uid(), true).unwrap().unwrap();
        let at = base.path().join("sessions");
        assert!(admit(&at, &pinned, later()).unwrap().is_some());
    }

    #[test]
    fn first_session_creates_private_directories() {
        let base = directory();
        let root = base.path().join(".local/share/rokan-agent");
        let pinned = pin(&root, uid(), true).unwrap().unwrap();
        for dir in [&pinned.root, &pinned.sessions] {
            assert_eq!(dir.metadata().unwrap().mode() & 0o777, 0o700);
        }
    }

    #[test]
    fn an_exit_that_does_not_carry_a_code_is_not_an_end() {
        let base = directory();
        for (payload, ended) in [(&[0, 0, 0, 3][..], true), (&[0, 0][..], false), (&[][..], false)] {
            let listener = UnixListener::bind(socket(base.path(), NAME)).unwrap();
            let payload = payload.to_vec();
            let peer = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut end = [0; 5];
                stream.read_exact(&mut end).unwrap();
                let mut frame = Vec::new();
                wire::encode(wire::EXIT, &payload, &mut frame);
                stream.write_all(&frame).unwrap();
            });
            let me = uid();
            assert_eq!(end_one(base.path(), NAME, me, |_| Some(me)).is_ok(), ended);
            peer.join().unwrap();
            remove(&socket(base.path(), NAME)).unwrap();
        }
    }

    #[test]
    fn a_bad_name_is_refused_before_any_file_is_touched() {
        let base = directory();
        let upper = NAME.to_uppercase();
        let long = format!("{NAME}0");
        let names = ["", "0123", &upper, &long, "../456789abcdef0123456789abcdef", "0123456789abcdef0123456789abcdeg"];
        for name in names {
            let results = [
                host(base.path(), name),
                attach(base.path(), name, true),
                attach(base.path(), name, false),
                end(base.path(), Some(name)),
            ];
            for result in results {
                let error = result.unwrap_err();
                assert!(error.to_string().contains("session name"), "{error}");
            }
        }
        assert_eq!(fs::read_dir(base.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_listing_shows_a_session_that_did_not_say_hello() {
        let me = uid();
        let base = directory();
        let pinned = pin(base.path(), me, true).unwrap().unwrap();
        let at = base.path().join("sessions");
        let _silent = UnixListener::bind(socket(&at, NAME)).unwrap();
        let speaking = holder(UnixListener::bind(socket(&at, OTHER)).unwrap(), 9, false);
        let listed = listing(&at, &pinned, me, |_| Some(me)).unwrap();
        let expected = [
            Listed {
                name: NAME.to_owned(),
                created: 0,
                attached: 0,
            },
            Listed {
                name: OTHER.to_owned(),
                created: 9,
                attached: 2,
            },
        ];
        assert_eq!(listed, expected);
        speaking.join().unwrap();
        assert!(listing(&at, &pinned, me, |_| Some(me + 1)).unwrap().is_empty());
    }

    #[test]
    fn ending_all_removes_the_directory_only_when_every_session_answered() {
        let me = uid();
        let base = directory();
        let pinned = pin(base.path(), me, true).unwrap().unwrap();
        let at = base.path().join("sessions");
        let answering = holder(UnixListener::bind(socket(&at, NAME)).unwrap(), 1, true);
        let silent = holder(UnixListener::bind(socket(&at, OTHER)).unwrap(), 1, false);
        assert!(end_all(&at, &pinned, me, |_| Some(me)).is_err());
        answering.join().unwrap();
        silent.join().unwrap();
        assert!(at.join("lock").exists());

        remove(&socket(&at, NAME)).unwrap();
        remove(&socket(&at, OTHER)).unwrap();
        let answering = [NAME, OTHER].map(|name| holder(UnixListener::bind(socket(&at, name)).unwrap(), 1, true));
        drop(UnixListener::bind(socket(&at, "00000000000000000000000000000000")).unwrap());
        end_all(&at, &pinned, me, |_| Some(me)).unwrap();
        for holder in answering {
            holder.join().unwrap();
        }
        assert!(!at.exists());
        assert_eq!(fs::read_dir(base.path()).unwrap().count(), 0);
        assert!(pin(base.path(), me, false).unwrap().is_none());
    }

    #[test]
    fn ending_all_removes_the_directory_while_a_late_admit_recreates_the_lock() {
        let me = uid();
        for _ in 0..100 {
            let base = directory();
            let pinned = pin(base.path(), me, true).unwrap().unwrap();
            let late = pin(base.path(), me, false).unwrap().unwrap();
            let done = Arc::new(AtomicBool::new(false));
            let admitting = thread::spawn({
                let done = done.clone();
                move || {
                    let flags = libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_CLOEXEC;
                    while !done.load(Ordering::SeqCst) {
                        let fd = unsafe { libc::openat(late.sessions.as_raw_fd(), c"lock".as_ptr(), flags, 0o600) };
                        if fd >= 0 {
                            drop(unsafe { OwnedFd::from_raw_fd(fd) });
                        }
                    }
                }
            });
            let ended = end_all(&base.path().join("sessions"), &pinned, me, |_| Some(me));
            done.store(true, Ordering::SeqCst);
            admitting.join().unwrap();
            ended.unwrap();
            assert_eq!(fs::read_dir(base.path()).unwrap().count(), 0);
        }
    }
}
