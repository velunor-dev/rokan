//! Named pipes of the agent: the one that answers requests, and the private one between the service and its helper.
//!
//! Every transfer is overlapped and ends with its data, its timeout or the stop event, whichever comes first. A transfer
//! that has to end is cancelled and waited for, since the system writes to its buffer and OVERLAPPED until then, so both
//! outlive it. That wait is what makes the calls here sound. A reader's end of stream is a broken pipe.
//!
//! The first instance is created with FILE_FLAG_FIRST_PIPE_INSTANCE, so a name someone else holds is an error and not
//! a share in their pipe. From then on the listener always holds a waiting instance: the next one exists before a
//! connection is handed out, or that connection is dropped and its instance waits again.
//!
//! An unelevated administrator's token holds the Administrators group for denying only, so PIPE_SDDL keeps it out. The
//! account of a client is known once something was read from it. A client lets the server identify it and no more,
//! and checks who owns the pipe before sending: ordinary programs cannot create one that belongs to the system or to
//! the Administrators. A thread that cannot stop impersonating must not go on, so the process ends.
//!
//! A connection that was answered is only closed. DisconnectNamedPipe would discard what the client has not read yet.

use std::io::{self, ErrorKind, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rokan_winsec::{Descriptor, Sid, owner, token_sid};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::SE_KERNEL_OBJECT;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::*;
use windows_sys::Win32::System::Threading::*;

use crate::remaining;

const PIPE_SDDL: &str = "O:BAD:P(A;;GA;;;SY)(A;;GRGW;;;BA)";
const CLIENT_ACCESS: u32 = FILE_GENERIC_READ | FILE_GENERIC_WRITE & !FILE_CREATE_PIPE_INSTANCE;
const BUFFER: u32 = 64 << 10;
const BUSY_WAIT: Duration = Duration::from_secs(2);

pub(crate) struct Event(OwnedHandle);

impl Event {
    pub(crate) fn new() -> io::Result<Self> {
        owned(unsafe { CreateEventW(null(), 1, 0, null()) }).map(Self)
    }

    pub(crate) fn set(&self) {
        unsafe { SetEvent(self.0.as_raw_handle()) };
    }

    pub(crate) fn is_set(&self) -> bool {
        self.wait(Duration::ZERO)
    }

    pub(super) fn wait_or_end(&self, process: &impl AsRawHandle) -> bool {
        let handles = [self.0.as_raw_handle(), process.as_raw_handle()];
        unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) == WAIT_OBJECT_0 }
    }

    pub(crate) fn wait(&self, limit: Duration) -> bool {
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), milliseconds(limit)) == WAIT_OBJECT_0 }
    }
}

pub(crate) struct Listener {
    path: Vec<u16>,
    descriptor: String,
    instances: u32,
    waiting: OwnedHandle,
    stop: Arc<Event>,
}

impl Listener {
    pub(crate) fn bind(name: &str, stop: &Arc<Event>) -> io::Result<Self> {
        Self::with_descriptor(name, PIPE_SDDL, PIPE_UNLIMITED_INSTANCES, stop)
    }

    pub(super) fn with_descriptor(name: &str, descriptor: &str, instances: u32, stop: &Arc<Event>) -> io::Result<Self> {
        let path = path(name);
        Ok(Self {
            waiting: instance(&path, descriptor, instances, FILE_FLAG_FIRST_PIPE_INSTANCE)?,
            path,
            descriptor: descriptor.to_owned(),
            instances,
            stop: stop.clone(),
        })
    }

    pub(crate) fn accept(&mut self) -> io::Result<Stream> {
        self.connected(None)?;
        match instance(&self.path, &self.descriptor, self.instances, 0) {
            Ok(next) => Stream::new(std::mem::replace(&mut self.waiting, next), Some(self.stop.clone())),
            Err(error) => {
                unsafe { DisconnectNamedPipe(self.waiting.as_raw_handle()) };
                Err(error)
            }
        }
    }

    pub(super) fn accept_one(self, limit: Duration) -> io::Result<Stream> {
        self.connected(Some(limit))?;
        Stream::new(self.waiting, Some(self.stop))
    }

    fn connected(&self, limit: Option<Duration>) -> io::Result<()> {
        let event = Event::new()?;
        let pipe = self.waiting.as_raw_handle();
        loop {
            let result = transfer(pipe, &event, Some(&self.stop), limit, |overlapped| unsafe {
                ConnectNamedPipe(pipe, overlapped)
            });
            match result.as_ref().map_err(|error| error.raw_os_error().map(|code| code as u32)) {
                Ok(_) | Err(Some(ERROR_PIPE_CONNECTED)) => return Ok(()),
                Err(Some(ERROR_NO_DATA)) => unsafe { DisconnectNamedPipe(pipe) },
                Err(_) => return result.map(drop),
            };
        }
    }
}

pub(crate) struct Caller {
    pub user: Sid,
    pub admin: bool,
}

pub(crate) struct Stream {
    pipe: OwnedHandle,
    event: Event,
    stop: Option<Arc<Event>>,
    read: Option<Duration>,
    write: Option<Duration>,
}

impl Stream {
    fn new(pipe: OwnedHandle, stop: Option<Arc<Event>>) -> io::Result<Self> {
        Ok(Self {
            pipe,
            event: Event::new()?,
            stop,
            read: None,
            write: None,
        })
    }

    pub(crate) fn connect(name: &str) -> io::Result<Self> {
        let path = path(name);
        let deadline = Instant::now() + BUSY_WAIT;
        let pipe = loop {
            let opened = owned(unsafe {
                CreateFileW(
                    path.as_ptr(),
                    CLIENT_ACCESS,
                    0,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    null_mut(),
                )
            });
            match opened {
                Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                    let left = remaining(deadline).ok_or(error)?;
                    unsafe { WaitNamedPipeW(path.as_ptr(), milliseconds(left)) };
                }
                opened => break opened?,
            }
        };
        let stream = Self::new(pipe, None)?;
        let owner = stream.owner()?;
        if !owner.is(WinLocalSystemSid) && !owner.is(WinBuiltinAdministratorsSid) {
            return Err(io::Error::other("another program holds the name of the agent's pipe"));
        }
        Ok(stream)
    }

    pub(super) fn owner(&self) -> io::Result<Sid> {
        owner(&self.pipe, SE_KERNEL_OBJECT)
    }

    pub(crate) fn try_clone(&self) -> io::Result<Self> {
        Self::new(self.pipe.try_clone()?, self.stop.clone())
    }

    pub(crate) fn set_read_timeout(&mut self, limit: Option<Duration>) -> io::Result<()> {
        self.read = limit;
        Ok(())
    }

    pub(crate) fn set_write_timeout(&mut self, limit: Option<Duration>) -> io::Result<()> {
        self.write = limit;
        Ok(())
    }

    pub(crate) fn closed(&self) -> bool {
        unsafe { PeekNamedPipe(self.pipe.as_raw_handle(), null_mut(), 0, null_mut(), null_mut(), null_mut()) == 0 }
    }

    pub(super) fn waiting(&self) -> bool {
        let mut ready = 0;
        let told = unsafe { PeekNamedPipe(self.pipe.as_raw_handle(), null_mut(), 0, null_mut(), &mut ready, null_mut()) };
        told == 0 || ready != 0
    }

    pub(super) fn client_process(&self) -> io::Result<u32> {
        let mut process = 0;
        if unsafe { GetNamedPipeClientProcessId(self.pipe.as_raw_handle(), &mut process) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(process)
    }

    pub(crate) fn caller(&self) -> io::Result<Caller> {
        let mut token = null_mut();
        let opened = unsafe {
            if ImpersonateNamedPipeClient(self.pipe.as_raw_handle()) == 0 {
                return Err(io::Error::last_os_error());
            }
            let opened = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token);
            let error = io::Error::last_os_error();
            if RevertToSelf() == 0 {
                std::process::abort();
            }
            if opened == 0 { Err(error) } else { Ok(OwnedHandle::from_raw_handle(token)) }
        }?;
        Ok(Caller {
            user: token_sid(&opened)?,
            admin: administrator(Some(&opened))?,
        })
    }
}

impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let pipe = self.pipe.as_raw_handle();
        let length = buffer.len().min(BUFFER as usize) as u32;
        let result = transfer(pipe, &self.event, self.stop.as_deref(), self.read, |overlapped| unsafe {
            ReadFile(pipe, buffer.as_mut_ptr(), length, null_mut(), overlapped)
        });
        match result {
            Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(0),
            result => result,
        }
    }
}

impl Write for Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let pipe = self.pipe.as_raw_handle();
        let length = bytes.len().min(BUFFER as usize) as u32;
        transfer(pipe, &self.event, self.stop.as_deref(), self.write, |overlapped| unsafe {
            WriteFile(pipe, bytes.as_ptr(), length, null_mut(), overlapped)
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn administrator(token: Option<&OwnedHandle>) -> io::Result<bool> {
    let mut sid = [0u32; SECURITY_MAX_SID_SIZE.div_ceil(4) as usize];
    let mut length = size_of_val(&sid) as u32;
    let mut member = 0;
    let token = token.map_or(null_mut(), AsRawHandle::as_raw_handle);
    unsafe {
        if CreateWellKnownSid(WinBuiltinAdministratorsSid, null_mut(), sid.as_mut_ptr().cast(), &mut length) == 0
            || CheckTokenMembership(token, sid.as_mut_ptr().cast(), &mut member) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(member != 0)
}

fn transfer(pipe: HANDLE, event: &Event, stop: Option<&Event>, limit: Option<Duration>, start: impl FnOnce(*mut OVERLAPPED) -> BOOL) -> io::Result<usize> {
    let deadline = limit.map(|limit| Instant::now() + limit);
    let mut overlapped = OVERLAPPED {
        hEvent: event.0.as_raw_handle(),
        ..unsafe { std::mem::zeroed() }
    };
    let overlapped = &raw mut overlapped;
    let mut ended = None;
    if start(overlapped) == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
            return Err(error);
        }
        let handles = [event.0.as_raw_handle(), stop.map_or(null_mut(), |stop| stop.0.as_raw_handle())];
        let count = 1 + u32::from(stop.is_some());
        loop {
            let left = deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()));
            let woken = unsafe { WaitForMultipleObjects(count, handles.as_ptr(), 0, left.map_or(INFINITE, milliseconds)) };
            match woken {
                WAIT_OBJECT_0 => break,
                WAIT_TIMEOUT if left.is_some_and(|left| !left.is_zero()) => continue,
                WAIT_TIMEOUT => ended = Some(ErrorKind::TimedOut),
                _ => ended = Some(ErrorKind::ConnectionAborted),
            }
            unsafe { CancelIoEx(pipe, overlapped) };
            break;
        }
    }
    let mut moved = 0;
    if unsafe { GetOverlappedResult(pipe, overlapped, &mut moved, 1) } == 0 {
        let error = io::Error::last_os_error();
        return Err(match ended {
            Some(kind) if error.raw_os_error() == Some(ERROR_OPERATION_ABORTED as i32) => kind.into(),
            _ => error,
        });
    }
    Ok(moved as usize)
}

fn instance(path: &[u16], descriptor: &str, instances: u32, flags: u32) -> io::Result<OwnedHandle> {
    let descriptor = Descriptor::parse(descriptor)?;
    owned(unsafe {
        CreateNamedPipeW(
            path.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | flags,
            PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            instances,
            BUFFER,
            BUFFER,
            0,
            &descriptor.attributes(),
        )
    })
}

fn path(name: &str) -> Vec<u16> {
    super::wide(&format!(r"\\.\pipe\{name}"))
}

pub(super) fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn milliseconds(limit: Duration) -> u32 {
    limit.as_nanos().div_ceil(1_000_000).min(u128::from(INFINITE - 1)) as u32
}

#[cfg(test)]
mod tests {
    use std::thread;

    use rokan_winsec::current_user;
    use windows_sys::core::w;

    use super::super::Layout;
    use super::super::session::restricted;
    use super::*;

    const WAIT: Duration = Duration::from_secs(5);
    const SOON: Duration = Duration::from_millis(100);

    fn listen(name: &str) -> (Listener, Arc<Event>) {
        let stop = Arc::new(Event::new().unwrap());
        (Listener::bind(name, &stop).unwrap(), stop)
    }

    fn pair(name: &str) -> (Stream, Stream, Arc<Event>) {
        let (mut listener, stop) = listen(name);
        let mut client = Stream::connect(name).unwrap();
        let mut server = listener.accept().unwrap();
        client.set_read_timeout(Some(WAIT)).unwrap();
        server.set_read_timeout(Some(WAIT)).unwrap();
        (server, client, stop)
    }

    fn plain() -> OwnedHandle {
        let mut own = null_mut();
        let access = TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY;
        assert_ne!(unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut own) }, 0);
        restricted(&owned(own).unwrap()).unwrap()
    }

    #[test]
    fn a_read_times_out_and_the_stream_still_works() {
        let (mut server, mut client, _) = pair("rokan-agent-test-timeout");
        let mut buffer = [0; 8];
        server.set_read_timeout(Some(SOON)).unwrap();
        let asked = Instant::now();
        assert_eq!(server.read(&mut buffer).unwrap_err().kind(), ErrorKind::TimedOut);
        assert!((SOON..WAIT).contains(&asked.elapsed()));
        client.write_all(b"after").unwrap();
        assert_eq!(server.read(&mut buffer).unwrap(), 5);
        assert_eq!(&buffer[..5], b"after");
        server.write_all(b"reply").unwrap();
        assert_eq!(client.read(&mut buffer).unwrap(), 5);
        assert!(!server.closed());
        drop(client);
        assert!(server.closed());
        assert_eq!(server.read(&mut buffer).unwrap(), 0);
    }

    #[test]
    fn a_waiting_read_ends_when_the_agent_stops() {
        let (mut listener, stop) = listen("rokan-agent-test-stop");
        let _client = Stream::connect("rokan-agent-test-stop").unwrap();
        let mut server = listener.accept().unwrap();
        let started = Instant::now();
        let reader = thread::spawn(move || server.read(&mut [0; 8]).unwrap_err().kind());
        let listener = thread::spawn(move || listener.accept().map(drop).unwrap_err().kind());
        thread::sleep(SOON);
        stop.set();
        assert_eq!(reader.join().unwrap(), ErrorKind::ConnectionAborted);
        assert_eq!(listener.join().unwrap(), ErrorKind::ConnectionAborted);
        assert!(started.elapsed() < WAIT);
    }

    #[test]
    fn a_second_server_of_the_name_is_refused() {
        let (listener, stop) = listen("rokan-agent-test-second");
        assert!(Listener::bind("rokan-agent-test-second", &stop).is_err());
        drop(listener);
        assert!(Listener::bind("rokan-agent-test-second", &stop).is_ok());
    }

    #[test]
    fn an_ordinary_program_cannot_take_the_name_of_the_agent() {
        let plain = plain();
        let layout = Layout::named("rokan-agent-test-taken");
        let stop = Arc::new(Event::new().unwrap());
        let taken = [&layout.name, &layout.pipe()].map(|name| {
            assert_ne!(unsafe { ImpersonateLoggedOnUser(plain.as_raw_handle()) }, 0);
            let taken = Listener::with_descriptor(name, "D:P(A;;GA;;;WD)", 1, &stop).map(drop);
            assert_ne!(unsafe { RevertToSelf() }, 0);
            taken.map_err(|error| error.kind())
        });
        assert_eq!(taken, [Ok(()), Err(ErrorKind::PermissionDenied)]);
        Listener::bind(&layout.pipe(), &stop).unwrap();
    }

    #[test]
    fn a_reply_survives_the_end_of_the_server() {
        let (mut server, mut client, _) = pair("rokan-agent-test-reply");
        let reply: Vec<u8> = (0..60 << 10).map(|at: u32| at as u8).collect();
        server.write_all(&reply).unwrap();
        drop(server);
        let mut read = Vec::new();
        client.read_to_end(&mut read).unwrap();
        assert!(read == reply, "{} of {} bytes", read.len(), reply.len());
    }

    #[test]
    fn a_foreign_pipe_gets_no_request() {
        let stop = Arc::new(Event::new().unwrap());
        let descriptor = format!("O:{}D:P(A;;GA;;;WD)", current_user().unwrap().to_string_sid().unwrap());
        let foreign = Listener::with_descriptor("rokan-agent-test-foreign", &descriptor, 1, &stop).unwrap();
        let received = thread::spawn(move || {
            let mut stream = foreign.accept_one(WAIT).unwrap();
            stream.set_read_timeout(Some(WAIT)).unwrap();
            stream.read(&mut [0; 8]).unwrap()
        });
        thread::sleep(SOON);
        assert!(Stream::connect("rokan-agent-test-foreign").is_err());
        assert_eq!(received.join().unwrap(), 0);
    }

    #[test]
    fn a_caller_is_known_by_its_account() {
        let (mut server, mut client, _) = pair("rokan-agent-test-caller");
        client.write_all(b"x").unwrap();
        server.read_exact(&mut [0]).unwrap();
        let caller = server.caller().unwrap();
        assert!(caller.admin);
        assert!(caller.user == current_user().unwrap());
    }

    #[test]
    fn a_caller_without_the_administrators_group_is_denied() {
        let (_listener, _stop) = listen(&Layout::named("rokan-agent-test-plain").pipe());
        let program = std::env::current_exe().unwrap().with_file_name("rokan-agent.exe");
        let mut line = super::super::wide(&format!("\"{}\" status rokan-agent-test-plain", program.display()));
        let mut code = 0;
        unsafe {
            let plain = plain();
            let startup = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                ..std::mem::zeroed()
            };
            let mut process: PROCESS_INFORMATION = std::mem::zeroed();
            let folder = w!(r"C:\Windows");
            let started = CreateProcessAsUserW(
                plain.as_raw_handle(),
                null(),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_NO_WINDOW,
                null(),
                folder,
                &startup,
                &mut process,
            );
            assert_ne!(started, 0, "{}", io::Error::last_os_error());
            let _thread = owned(process.hThread).unwrap();
            let process = owned(process.hProcess).unwrap();
            assert_eq!(WaitForSingleObject(process.as_raw_handle(), 10_000), WAIT_OBJECT_0);
            GetExitCodeProcess(process.as_raw_handle(), &mut code);
        }
        assert_eq!(code, 3);
    }
}
