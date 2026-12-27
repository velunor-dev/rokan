//! A single local byte pipe lives until Guard drops. The token user owns it and is the
//! only entry in its ACL. Check the server owner before forwarding arguments or focus.
//! Cancel again if shutdown raced the worker between its stop check and a blocking call.
//! A Windows command line is at most 32767 UTF-16 units, each at most six JSON bytes.
//!
//! On Unix the holder of an flock is the first instance, so a socket file found under the lock is stale. Each side
//! checks that the other runs as the same user. The receiver answers with a byte once it has the arguments; a sender
//! that gets none, as when the first instance is on its way out, claims again. The lock is released explicitly, as a
//! child between fork and exec still holds the descriptor. The worker blocks in `accept` until the process ends.

const LIMIT: usize = 6 * 32768;

fn packet(reader: impl std::io::Read) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    reader.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

#[cfg(test)]
#[test]
fn pipe_packet_checks_the_entire_message() {
    for size in [LIMIT, LIMIT + 1] {
        let mut bytes = vec![b' '; size];
        bytes[..2].copy_from_slice(b"[]");
        assert_eq!(packet(&bytes[..]).is_ok(), size == LIMIT);
    }
}

pub enum Claim {
    First(Guard),
    Forwarded,
}

#[cfg(unix)]
pub use unix::{Guard, claim};
#[cfg(windows)]
pub use windows::{Guard, claim};

#[cfg(unix)]
mod unix {
    use super::{Claim, packet};
    use std::fs::{self, DirBuilder, File, Permissions, TryLockError};
    use std::io::{self, ErrorKind, Read, Write};
    use std::net::Shutdown;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    const PATIENCE: Duration = Duration::from_secs(5);

    pub struct Guard {
        path: PathBuf,
        lock: File,
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
            let _ = self.lock.unlock();
        }
    }

    pub fn claim(on_args: impl FnMut(Vec<String>) + Send + 'static) -> io::Result<Claim> {
        let dir = |name| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
        let data = dir("XDG_DATA_HOME").unwrap_or_else(|| crate::os::home().join(".local/share"));
        let args: Vec<_> = std::env::args().skip(1).collect();
        start(&socket(dir("XDG_RUNTIME_DIR"), &data), &args, on_args)
    }

    /// The runtime directory of another user, which `su` leaves in the environment, does not count.
    pub(super) fn socket(runtime: Option<PathBuf>, data: &Path) -> PathBuf {
        let name = if cfg!(debug_assertions) { "rokan-dev" } else { "rokan" };
        runtime
            .filter(|dir| fs::metadata(dir).is_ok_and(|dir| dir.is_dir() && dir.uid() == me()))
            .unwrap_or_else(|| data.join(name))
            .join(format!("{name}.sock"))
    }

    pub(super) fn start(path: &Path, args: &[String], mut on_args: impl FnMut(Vec<String>) + Send + 'static) -> io::Result<Claim> {
        DirBuilder::new().recursive(true).mode(0o700).create(path.parent().unwrap())?;
        let lock = File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(path.with_extension("sock.lock"))?;
        let deadline = Instant::now() + PATIENCE;
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(TryLockError::Error(e)) => return Err(e),
                Err(TryLockError::WouldBlock) => {}
            }
            match forward(path, args) {
                Ok(()) => return Ok(Claim::Forwarded),
                Err(e) if e.kind() == ErrorKind::PermissionDenied || Instant::now() >= deadline => return Err(e),
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        match fs::remove_file(path) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let listener = UnixListener::bind(path)?;
        let guard = Guard { path: path.to_owned(), lock };
        fs::set_permissions(path, Permissions::from_mode(0o600))?;
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let Ok(mut client) = client else {
                    std::thread::sleep(Duration::from_secs(1)); // out of descriptors
                    continue;
                };
                if let Ok(args) = receive(&client) {
                    on_args(args);
                    let _ = client.write_all(&[1]);
                }
            }
        });
        Ok(Claim::First(guard))
    }

    fn receive(client: &UnixStream) -> io::Result<Vec<String>> {
        check(client)?;
        client.set_read_timeout(Some(Duration::from_secs(1)))?;
        Ok(serde_json::from_slice(&packet(client)?)?)
    }

    fn forward(path: &Path, args: &[String]) -> io::Result<()> {
        let mut first = UnixStream::connect(path)?;
        check(&first)?;
        first.set_read_timeout(Some(PATIENCE))?;
        first.write_all(&serde_json::to_vec(args)?)?;
        first.shutdown(Shutdown::Write)?;
        first.read_exact(&mut [0])
    }

    fn check(peer: &UnixStream) -> io::Result<()> {
        if owner(peer)? == me() {
            Ok(())
        } else {
            Err(ErrorKind::PermissionDenied.into())
        }
    }

    fn me() -> u32 {
        unsafe { libc::geteuid() }
    }

    #[cfg(target_os = "linux")]
    fn owner(peer: &UnixStream) -> io::Result<u32> {
        use std::os::fd::AsRawFd;
        let mut peer_is: libc::ucred = unsafe { std::mem::zeroed() };
        let mut size = size_of::<libc::ucred>() as libc::socklen_t;
        let read = unsafe { libc::getsockopt(peer.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut peer_is).cast(), &mut size) };
        if read == 0 { Ok(peer_is.uid) } else { Err(io::Error::last_os_error()) }
    }

    #[cfg(target_os = "macos")]
    fn owner(peer: &UnixStream) -> io::Result<u32> {
        use std::os::fd::AsRawFd;
        let (mut user, mut group) = (0, 0);
        let read = unsafe { libc::getpeereid(peer.as_raw_fd(), &mut user, &mut group) };
        if read == 0 { Ok(user) } else { Err(io::Error::last_os_error()) }
    }
}

#[cfg(all(test, unix))]
mod unix_tests {
    use super::{Claim, LIMIT, unix::*};
    use std::io::{Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Barrier, mpsc};
    use std::time::Duration;

    const SOON: Duration = Duration::from_secs(5);

    struct Dir(PathBuf);
    impl Dir {
        // Socket paths are short; the per-user temporary directory of macOS takes half of one.
        fn new(name: &str) -> Self {
            let dir = Path::new("/tmp").join(format!("rokan-{name}-{}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn socket(&self) -> PathBuf {
            self.0.join("rokan.sock")
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn first(path: &Path) -> (Guard, mpsc::Receiver<Vec<String>>) {
        let (tx, rx) = mpsc::channel();
        match start(path, &[], move |args| tx.send(args).unwrap()).unwrap() {
            Claim::First(guard) => (guard, rx),
            Claim::Forwarded => panic!("expected the first instance"),
        }
    }

    fn second(path: &Path, args: &[&str]) {
        let args: Vec<_> = args.iter().map(|arg| arg.to_string()).collect();
        assert!(matches!(start(path, &args, |_| unreachable!()).unwrap(), Claim::Forwarded));
    }

    #[test]
    fn second_claim_forwards_its_arguments() {
        let dir = Dir::new("forward");
        let (guard, received) = first(&dir.socket());
        assert_eq!(std::fs::metadata(dir.socket()).unwrap().permissions().mode() & 0o777, 0o600);
        for args in [&["rokan://login?code=1"][..], &[]] {
            second(&dir.socket(), args);
            assert_eq!(received.recv_timeout(SOON).unwrap(), args);
        }
        drop(guard);
        first(&dir.socket());
    }

    #[test]
    fn a_stale_socket_is_taken_over() {
        let dir = Dir::new("stale");
        drop(UnixListener::bind(dir.socket()).unwrap());
        assert!(dir.socket().exists() && UnixStream::connect(dir.socket()).is_err());
        let (_guard, received) = first(&dir.socket());
        second(&dir.socket(), &["--hidden"]);
        assert_eq!(received.recv_timeout(SOON).unwrap(), ["--hidden"]);
    }

    #[test]
    fn claim_without_a_runtime_dir() {
        let dir = Dir::new("data");
        let data = dir.0.join("share");
        for runtime in [None, Some(dir.0.join("missing"))] {
            let path = socket(runtime, &data);
            assert_eq!(path.parent().unwrap().parent(), Some(&*data));
            let (_guard, received) = first(&path);
            assert_eq!(std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
            second(&path, &[]);
            assert!(received.recv_timeout(SOON).unwrap().is_empty());
        }
        assert_eq!(socket(Some(dir.0.clone()), &data).parent(), Some(&*dir.0));
    }

    #[test]
    fn two_claims_at_once_leave_one_first() {
        let dir = Dir::new("race");
        for _ in 0..20 {
            let barrier = Arc::new(Barrier::new(2));
            let claims: Vec<_> = (0..2)
                .map(|_| {
                    let (barrier, path) = (barrier.clone(), dir.socket());
                    std::thread::spawn(move || {
                        barrier.wait();
                        start(&path, &[], |_| {}).unwrap()
                    })
                })
                .collect();
            let claims: Vec<_> = claims.into_iter().map(|claim| claim.join().unwrap()).collect();
            assert_eq!(claims.iter().filter(|claim| matches!(claim, Claim::First(_))).count(), 1);
        }
    }

    #[test]
    fn an_oversized_message_is_dropped() {
        let dir = Dir::new("oversized");
        let (_guard, received) = first(&dir.socket());
        let mut message = vec![b' '; LIMIT + 1];
        message[..2].copy_from_slice(b"[]");
        let mut client = UnixStream::connect(dir.socket()).unwrap();
        let _ = client.write_all(&message);
        let _ = client.shutdown(std::net::Shutdown::Write);
        assert!(!matches!(client.read(&mut [0]), Ok(1)));
        let _stalled = UnixStream::connect(dir.socket()).unwrap();
        second(&dir.socket(), &["--quit"]);
        assert_eq!(received.recv_timeout(SOON).unwrap(), ["--quit"]);
        assert!(received.try_recv().is_err());
    }
}

#[cfg(windows)]
mod windows {
    use super::{Claim, LIMIT, packet};
    use rokan_winsec::{OwnerOnly, Sid, current_user};
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::ptr::null_mut;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
    use windows_sys::Win32::Security::*;
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::IO::CancelSynchronousIo;
    use windows_sys::Win32::System::Pipes::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

    fn name(sid: &Sid) -> io::Result<String> {
        let prefix = if cfg!(debug_assertions) { "rokan-dev-" } else { "rokan-" };
        Ok(format!("{prefix}{}", sid.to_string_sid()?))
    }

    #[cfg(test)]
    pub(super) fn test_name() -> String {
        name(&current_user().unwrap()).unwrap()
    }

    pub struct Guard {
        stop: Arc<AtomicBool>,
        worker: Option<JoinHandle<()>>,
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            let worker = self.worker.take().unwrap();
            while !worker.is_finished() {
                unsafe { CancelSynchronousIo(worker.as_raw_handle()) };
                thread::sleep(Duration::from_millis(1));
            }
            let _ = worker.join();
        }
    }

    pub fn claim(on_args: impl FnMut(Vec<String>) + Send + 'static) -> io::Result<Claim> {
        let sid = current_user()?;
        start(&sid, &name(&sid)?, on_args)
    }

    pub(super) fn start(sid: &Sid, name: &str, mut on_args: impl FnMut(Vec<String>) + Send + 'static) -> io::Result<Claim> {
        let path = format!(r"\\.\pipe\{name}");
        let wide: Vec<_> = path.encode_utf16().chain([0]).collect();
        let owner = OwnerOnly::new(sid, FILE_GENERIC_READ | FILE_GENERIC_WRITE)?;
        let security = owner.attributes();
        let deadline = Instant::now() + Duration::from_secs(5);
        let handle = loop {
            let handle = unsafe {
                CreateNamedPipeW(
                    wide.as_ptr(),
                    PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                    PIPE_REJECT_REMOTE_CLIENTS,
                    1,
                    0,
                    (LIMIT + 1) as u32,
                    0,
                    &security,
                )
            };
            if handle != INVALID_HANDLE_VALUE {
                break handle;
            }
            let error = io::Error::last_os_error();
            let result = if error.kind() == io::ErrorKind::PermissionDenied {
                forward(&path, sid.as_psid())
            } else {
                Err(error)
            };
            match result {
                Ok(()) => return Ok(Claim::Forwarded),
                Err(e)
                    if matches!(
                        e.raw_os_error().map(|v| v as u32),
                        Some(ERROR_FILE_NOT_FOUND | ERROR_PIPE_BUSY | ERROR_NO_DATA | ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_SEM_TIMEOUT)
                    ) || e.kind() == io::ErrorKind::WriteZero =>
                {
                    if Instant::now() >= deadline {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(e),
            }
        };
        let mut pipe = unsafe { File::from_raw_handle(handle) };
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let worker = thread::spawn(move || {
            let handle = pipe.as_raw_handle();
            while !stopping.load(Ordering::Acquire) {
                let connected = unsafe { ConnectNamedPipe(handle, null_mut()) != 0 || matches!(GetLastError(), ERROR_PIPE_CONNECTED | ERROR_NO_DATA) };
                if !connected {
                    break;
                }
                let message = packet(Receiver {
                    pipe: &mut pipe,
                    deadline: Instant::now() + Duration::from_secs(1),
                    stop: &stopping,
                });
                unsafe { DisconnectNamedPipe(handle) };
                if let Ok(bytes) = message
                    && let Ok(args) = serde_json::from_slice(&bytes)
                {
                    on_args(args);
                }
            }
        });
        Ok(Claim::First(Guard { stop, worker: Some(worker) }))
    }

    fn forward(path: &str, sid: PSID) -> io::Result<()> {
        let mut client = OpenOptions::new().write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(path)?;
        let pipe = client.as_raw_handle();
        let (mut owner, mut descriptor) = (null_mut(), null_mut());
        unsafe {
            let status = GetSecurityInfo(
                pipe,
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            if status != ERROR_SUCCESS {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            let same = !owner.is_null() && EqualSid(sid, owner) != 0;
            LocalFree(descriptor);
            if !same {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let mut pid = 0;
            if GetNamedPipeServerProcessId(pipe, &mut pid) != 0 {
                AllowSetForegroundWindow(pid);
            }
        }
        if unsafe { SetNamedPipeHandleState(pipe, &PIPE_NOWAIT, null_mut(), null_mut()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        client.write_all(&serde_json::to_vec(&std::env::args().skip(1).collect::<Vec<_>>())?)
    }

    struct Receiver<'a> {
        pipe: &'a mut File,
        deadline: Instant,
        stop: &'a AtomicBool,
    }

    impl Read for Receiver<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            while !self.stop.load(Ordering::Acquire) && Instant::now() < self.deadline {
                let mut available = 0;
                if unsafe { PeekNamedPipe(self.pipe.as_raw_handle(), null_mut(), 0, null_mut(), &mut available, null_mut()) } == 0 {
                    let error = io::Error::last_os_error();
                    return if error.kind() == io::ErrorKind::BrokenPipe { Ok(0) } else { Err(error) };
                }
                if available > 0 {
                    return self.pipe.read(buf);
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(io::ErrorKind::TimedOut.into())
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::{Claim, LIMIT, windows};
    use std::{sync::mpsc, time::Duration};

    fn connect(name: &str) -> std::fs::File {
        std::fs::OpenOptions::new().write(true).open(format!(r"\\.\pipe\{name}")).unwrap()
    }

    fn claim(name: &str, callback: impl FnMut(Vec<String>) + Send + 'static) -> Claim {
        windows::start(&rokan_winsec::current_user().unwrap(), name, callback).unwrap()
    }

    #[test]
    fn pipe_names_use_token_sid() {
        let name = windows::test_name();
        assert!(name.starts_with("rokan-dev-S-1-") || name.starts_with("rokan-S-1-"));
        assert_eq!(name.starts_with("rokan-dev-"), cfg!(debug_assertions));
    }

    #[test]
    fn simultaneous_claims_elect_one_server() {
        let name = format!("concurrent-{}", std::process::id());
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let handles = (0..4)
            .map(|_| {
                let barrier = barrier.clone();
                let name = name.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    claim(&name, |_| {})
                })
            })
            .collect::<Vec<_>>();
        let claims = handles.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>();
        assert_eq!(claims.iter().filter(|c| matches!(c, Claim::First(_))).count(), 1);
    }

    #[test]
    fn stalled_and_oversized_clients_do_not_block_activation() {
        use std::io::Write;
        let name = format!("timeout-{}", std::process::id());
        let (tx, rx) = mpsc::channel();
        let Claim::First(_guard) = claim(&name, move |args| tx.send(args).unwrap()) else {
            panic!()
        };
        let mut too_long = connect(&name);
        let mut bytes = vec![b' '; LIMIT + 1];
        bytes[..2].copy_from_slice(b"[]");
        too_long.write_all(&bytes).unwrap();
        drop(too_long);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        let _stalled = connect(&name);
        assert!(matches!(claim(&name, |_| {}), Claim::Forwarded));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), std::env::args().skip(1).collect::<Vec<_>>());
    }

    #[test]
    fn second_instance_forwards_args() {
        let name = format!("rokan-forward-{}", std::process::id());
        let (tx, rx) = mpsc::channel();
        let Claim::First(_guard) = claim(&name, move |args| tx.send(args).unwrap()) else {
            panic!("expected first instance")
        };
        assert!(matches!(claim(&name, |_| unreachable!()), Claim::Forwarded));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), std::env::args().skip(1).collect::<Vec<_>>());
    }

    #[test]
    fn takeover_while_first_process_exits() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};

        const CHILD: &str = "ROKAN_PIPE_TEST_SERVER";
        if let Ok(name) = std::env::var(CHILD) {
            let Claim::First(guard) = claim(&name, |_| {}) else {
                panic!("expected first instance")
            };
            let _busy = connect(&name);
            println!("pipe busy");
            std::io::Write::flush(&mut std::io::stdout()).unwrap();
            std::io::stdin().read_line(&mut String::new()).unwrap();
            drop(guard);
            return;
        }
        let name = format!("rokan-handover-{}", std::process::id());
        let mut server = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "os::instance::tests::takeover_while_first_process_exits", "--nocapture"])
            .env(CHILD, &name)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(server.stdout.take().unwrap()).lines();
        assert!(output.any(|line| line.unwrap().contains("pipe busy")));
        let exiting = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            server.wait().unwrap()
        });
        let next = claim(&name, |_| {});
        assert!(exiting.join().unwrap().success());
        assert!(matches!(next, Claim::First(_)));
    }

    #[test]
    fn stale_pipe_is_reclaimed() {
        let name = format!("rokan-reclaim-{}", std::process::id());
        for _ in 0..2 {
            let Claim::First(guard) = claim(&name, |_| {}) else {
                panic!("expected first instance")
            };
            drop(guard);
        }
    }
}
