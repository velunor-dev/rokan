// Modified by the Rokan project; see UPSTREAM.md.
//! Start the closer before transferring ownership. If thread creation fails,
//! ordinary field drop order still releases the reader before ClosePseudoConsole.
use std::ffi::OsStr;
use std::io::{self, Result};
use std::iter::once;
use std::os::windows::ffi::OsStrExt;
use std::sync::Arc;

use crate::event::{OnResize, WindowSize};
use crate::tty::cmdline::command_line;
use crate::tty::windows::child::ChildExitWatcher;
use crate::tty::{ChildEvent, EventedPty, EventedReadWrite, Options, Shell};

mod blocking;
mod child;
mod conpty;

use blocking::{UnblockedReader, UnblockedWriter};
use conpty::Conpty as Backend;
use miow::pipe::{AnonRead, AnonWrite};
use polling::{Event, Poller};

pub const PTY_CHILD_EVENT_TOKEN: usize = 1;
pub const PTY_READ_WRITE_TOKEN: usize = 2;

type ReadPipe = UnblockedReader<AnonRead>;
type WritePipe = UnblockedWriter<AnonWrite>;

pub struct Pty {
    conout: ReadPipe,
    backend: Option<Backend>,
    conin: WritePipe,
    child_watcher: ChildExitWatcher,
}

pub fn new(config: &Options, window_size: WindowSize, _window_id: u64) -> Result<Pty> {
    conpty::new(config, window_size)
}

impl Pty {
    fn new(backend: impl Into<Backend>, conout: impl Into<ReadPipe>, conin: impl Into<WritePipe>, child_watcher: ChildExitWatcher) -> Self {
        Self {
            backend: Some(backend.into()),
            conout: conout.into(),
            conin: conin.into(),
            child_watcher,
        }
    }

    pub fn resize(&self, size: WindowSize) -> Result<()> {
        self.backend.as_ref().ok_or(io::ErrorKind::BrokenPipe)?.resize(size)
    }

    pub(crate) fn close_console(&mut self) -> Result<()> {
        let (send, receive) = std::sync::mpsc::channel();
        crate::thread::spawn_named("rokan-conpty-close", move || drop(receive.recv()))?;
        send.send(self.backend.take()).map_err(|_| io::ErrorKind::BrokenPipe.into())
    }

    pub(crate) fn deregister_pipes(&self) {
        self.conin.deregister();
        self.conout.deregister();
    }

    pub fn child_watcher(&self) -> &ChildExitWatcher {
        &self.child_watcher
    }
}

fn with_key(mut event: Event, key: usize) -> Event {
    event.key = key;
    event
}

impl EventedReadWrite for Pty {
    type Reader = ReadPipe;
    type Writer = WritePipe;

    #[inline]
    unsafe fn register(&mut self, poll: &Arc<Poller>, interest: polling::Event, poll_opts: polling::PollMode) -> io::Result<()> {
        self.child_watcher.register(poll, Event::readable(PTY_CHILD_EVENT_TOKEN))?;
        self.reregister(poll, interest, poll_opts)
    }

    #[inline]
    fn reregister(&mut self, poll: &Arc<Poller>, interest: polling::Event, poll_opts: polling::PollMode) -> io::Result<()> {
        self.conin.register(poll, with_key(interest, PTY_READ_WRITE_TOKEN), poll_opts);
        self.conout.register(poll, with_key(interest, PTY_READ_WRITE_TOKEN), poll_opts);

        Ok(())
    }

    #[inline]
    fn deregister(&mut self, _poll: &Arc<Poller>) -> io::Result<()> {
        self.deregister_pipes();
        self.child_watcher.deregister()
    }

    #[inline]
    fn reader(&mut self) -> &mut Self::Reader {
        &mut self.conout
    }

    #[inline]
    fn writer(&mut self) -> &mut Self::Writer {
        &mut self.conin
    }
}

impl EventedPty for Pty {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.child_watcher.next_event()
    }
}

impl OnResize for Pty {
    fn on_resize(&mut self, window_size: WindowSize) {
        if let Err(err) = self.resize(window_size) {
            log::error!("PTY resize failed: {err}");
        }
    }
}

fn cmdline(config: &Options) -> String {
    let default_shell = Shell::new("powershell".to_owned(), Vec::new());
    let shell = config.shell.as_ref().unwrap_or(&default_shell);

    if config.escape_args {
        return command_line(&shell.program, &shell.args);
    }
    let mut cmd = command_line(&shell.program, &[]);
    for arg in &shell.args {
        cmd.push(' ');
        cmd.push_str(arg);
    }
    cmd
}

/// Converts the string slice into a Windows-standard representation for "W"-
/// suffixed function variants, which accept UTF-16 encoded string values.
pub fn win32_string<S: AsRef<OsStr> + ?Sized>(value: &S) -> Vec<u16> {
    OsStr::new(value).encode_wide().chain(once(0)).collect()
}

#[cfg(test)]
mod test {
    use crate::tty::windows::cmdline;
    use crate::tty::{Options, Shell};

    #[test]
    fn test_cmdline() {
        let mut options = Options {
            shell: Some(Shell {
                program: "echo".to_string(),
                args: vec!["hello world".to_string()],
            }),
            working_directory: None,
            drain_on_exit: true,
            env: Default::default(),
            escape_args: false,
        };
        assert_eq!(cmdline(&options), "echo hello world");

        options.escape_args = true;
        assert_eq!(cmdline(&options), "echo \"hello world\"");
    }
}
