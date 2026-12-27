//! The agent on Windows: a service under the system account that answers over a named pipe (pipe.rs), and commands.
//! `run` is the service. Without a service manager to talk to it does the same work in the foreground and logs to
//! standard error.
//!
//! `install` runs from a copy of the program in the program folder, whose folder and copy are made by the app's script
//! or by `agent.upgrade` (install.rs). It and `uninstall` say what went wrong as `rokan-agent: <word>` in their last
//! line and exit with 1.
//!
//! Every command takes the name of another agent last, which tests use. Such a name starts with rokan-agent- and has
//! only [a-z0-9-], so that it cannot reach the real agent or another program's service.
//!
//! `connect` relays standard input and output. It ends at once with its input, which is how it notices that the SSH
//! session is gone. A pipe cannot be closed in one direction, so a client keeps the input open until it has read the
//! replies. If writing fails the agent has closed the pipe, and what it sent before is still passed on.
//!
//! `desktop` is the helper in the user's session, which only the service starts (desktop.rs, helper.rs). It exits with
//! STOPPED when the user stopped the preview, AI_STOPPED when they stopped AI and AI_ALLOWED when they allowed it again.
//! After the pipe it can get `first` (this logon was not notified yet), `recover` or `unlock` (the helper before it was
//! lost while it operated the desktop, with the mouse or without) and `stopped` (show that AI was stopped).
//!
//! The agent's pipe has a name under ProtectedPrefix\Administrators, where Windows lets only the system and the
//! administrators create one. Under a plain name any program could hold it while the service is down and so keep the
//! service from starting. Opening it is up to the permissions of the pipe. The helper's pipe has a random name.
//!
//! `status` exits with 0, 3 when the agent refuses this account, or 1. Bad usage exits with 2.
//!
//! The calls to GetCurrentProcess and SetProcessWorkingSetSize only concern this process and take no pointers. The
//! memory that is let go of comes back page by page when it is needed again.
//!
//! shortcut: Windows installed on C: only, resolve the known folders when a host differs

mod desk;
mod desktop;
mod folders;
mod helper;
mod install;
mod picture;
mod pipe;
mod serve;
mod service;
mod services;
mod session;
mod text;
mod tray;

use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use rokan_collect::Request;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};

pub(crate) use folders::private_folder;
pub(crate) use install::save;
pub(crate) use pipe::Stream;

use crate::{STATUS_WAIT, copy, log};
use install::{Fault, KEEP_DATA};

const NAME: &str = "rokan-agent";
const STOPPED: i32 = 10;
const AI_STOPPED: i32 = 11;
const AI_ALLOWED: i32 = 12;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub idle: Duration,
    pub line: Duration,
    pub heartbeat: Duration,
    pub reply: Duration,
    pub disks: Duration,
}

const LIMITS: Limits = Limits {
    idle: Duration::from_secs(300),
    line: Duration::from_secs(10),
    heartbeat: Duration::from_secs(60),
    reply: Duration::from_secs(120),
    disks: Duration::from_secs(10),
};

#[derive(Clone)]
struct Layout {
    name: String,
    programs: PathBuf,
    data: PathBuf,
}

impl Layout {
    fn system() -> Self {
        Self {
            name: NAME.into(),
            programs: r"C:\Program Files\Rokan Agent".into(),
            data: r"C:\ProgramData\Rokan\agent".into(),
        }
    }

    fn named(name: &str) -> Self {
        Self {
            name: name.into(),
            programs: Path::new(r"C:\Program Files").join(name),
            data: Path::new(r"C:\ProgramData").join(name),
        }
    }

    fn program(&self) -> PathBuf {
        self.programs.join("rokan-agent.exe")
    }

    fn old_program(&self) -> PathBuf {
        self.programs.join("rokan-agent.old.exe")
    }

    fn shared_parent(&self) -> Option<&Path> {
        self.data.parent().filter(|_| self.argument().is_none())
    }

    fn pipe(&self) -> String {
        format!(r"ProtectedPrefix\Administrators\{}", self.name)
    }

    fn argument(&self) -> Option<&str> {
        (self.name != NAME).then_some(&self.name)
    }

    fn title(&self) -> &str {
        self.argument().unwrap_or("Rokan Agent")
    }
}

pub fn command() -> ExitCode {
    let arguments: Vec<String> = std::env::args_os().skip(1).map(|word| word.to_string_lossy().into_owned()).collect();
    let mut words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let layout = match words.pop_if(|word| other_name(word)) {
        Some(name) => Layout::named(name),
        None => Layout::system(),
    };
    let result = match words[..] {
        ["version"] => writeln!(io::stdout(), "{}", crate::VERSION),
        ["run"] => return service::run(layout),
        ["install"] => return finished(install::install(&layout)),
        ["uninstall"] => return finished(install::uninstall(&layout, false)),
        ["uninstall", KEEP_DATA] => return finished(install::uninstall(&layout, true)),
        ["desktop", pipe, ref orders @ ..] => helper::run(pipe, orders),
        ["connect"] => connect(&layout),
        ["status"] => return status(&layout),
        _ => {
            log(format_args!(
                "usage: rokan-agent version | run [<name>] | connect [<name>] | status [<name>] | install [<name>] | uninstall [--keep-data] [<name>]"
            ));
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            log(format_args!("rokan-agent: {error}"));
            ExitCode::FAILURE
        }
    }
}

fn finished(result: Result<(), Fault>) -> ExitCode {
    let Err(fault) = result else { return ExitCode::SUCCESS };
    log(format_args!("rokan-agent: {}", fault.word()));
    ExitCode::FAILURE
}

fn other_name(word: &str) -> bool {
    word.strip_prefix("rokan-agent-")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
}

fn connect(layout: &Layout) -> io::Result<()> {
    let mut stream = Stream::connect(&layout.pipe())?;
    let mut writer = stream.try_clone()?;
    thread::Builder::new().spawn(move || {
        if copy(&mut io::stdin().lock(), &mut writer).is_ok() {
            std::process::exit(0);
        }
    })?;
    copy(&mut stream, &mut io::stdout().lock())
}

fn status(layout: &Layout) -> ExitCode {
    let deadline = Instant::now() + STATUS_WAIT;
    let reply = Stream::connect(&layout.pipe()).and_then(|stream| crate::ask(stream, Request::Status, deadline));
    match reply {
        Ok(Some(body)) if io::stdout().write_all(&body).is_ok() => ExitCode::SUCCESS,
        Ok(Some(_)) => ExitCode::FAILURE,
        Ok(None) => ExitCode::from(3),
        Err(error) if error.kind() == ErrorKind::PermissionDenied => ExitCode::from(3),
        Err(error) => {
            log(format_args!("rokan-agent: {error}"));
            ExitCode::FAILURE
        }
    }
}

fn release() {
    unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[cfg(test)]
#[test]
fn only_names_of_other_agents_are_taken() {
    assert!(other_name("rokan-agent-test"));
    for word in ["rokan-agent", "rokan-agent-", "rokan-agent-Test", r"rokan-agent-..\x", "eventlog", "run"] {
        assert!(!other_name(word), "{word}");
    }
}
