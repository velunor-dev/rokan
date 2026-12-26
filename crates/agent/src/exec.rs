//! Resolve supplementary groups before forking. The pre-exec hook only uses the owned
//! group buffer and sets groups, gid and uid in that order. A failure aborts the spawn.
//! macOS setgroups(2) accepts at most NGROUPS_MAX (16 in sys/syslimits.h). Like initgroups(3),
//! keep the primary gid first and use the full buffer even when getgrouplist(3) reports overflow.
//! The process group is set before exec so timeout and cancellation include grandchildren.
//! A follow checks its caller even without output, so the heartbeat bounds idle waits.
//! Poll both pipes even after the shared byte budget is spent
//! so either writer can finish. Keep the child unreaped until both pipes close: a grandchild
//! can still hold a pipe after the group leader exits. On cancellation kill the group before
//! reaping its leader, while the process group ID cannot have been reused.
//! `feed` writes the input to the pipe before the program starts, so it must fit the
//! pipe's buffer (at least 4 KiB).
//! macOS needs a read interest to report a socket hangup. Leave queued requests for the
//! socket reader and back off if those bytes alone would keep poll ready.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use rokan_collect::REPLY_LIMIT;
use rokan_collect::manage::ManageError;

use crate::access::Caller;
use crate::remaining;

#[derive(Clone, Copy)]
pub enum Program {
    Systemctl,
    Journalctl,
    Crontab,
    NvidiaSmi,
    Ufw,
    FirewallCmd,
    IptablesRestore,
    Nft,
    Ip,
    Wg,
    WgQuick,
    Ss,
    Certbot,
    Nginx,
    Gzip,
    AptGet,
    AptCache,
    Pacman,
    Dnf,
    Fail2banClient,
    Sshd,
    Semanage,
    Setsebool,
    Docker,
    Dpkg,
    DpkgQuery,
    Rpm,
}

impl Program {
    pub(crate) fn installed(self, limits: &Limits<'_>) -> bool {
        self.executable(limits).is_some()
    }

    pub(crate) fn executable(self, limits: &Limits<'_>) -> Option<std::path::PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        std::env::split_paths(&limits.path)
            .map(|dir| dir.join(self.name()))
            .find(|path| path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Systemctl => "systemctl",
            Self::Journalctl => "journalctl",
            Self::Crontab => "crontab",
            Self::NvidiaSmi => "nvidia-smi",
            Self::Ufw => "ufw",
            Self::FirewallCmd => "firewall-cmd",
            Self::IptablesRestore => "iptables-restore",
            Self::Nft => "nft",
            Self::Ip => "ip",
            Self::Wg => "wg",
            Self::WgQuick => "wg-quick",
            Self::Ss => "ss",
            Self::Certbot => "certbot",
            Self::Nginx => "nginx",
            Self::Gzip => "gzip",
            Self::AptCache => "apt-cache",
            Self::Pacman => "pacman",
            Self::AptGet => "apt-get",
            Self::Sshd => "sshd",
            Self::Semanage => "semanage",
            Self::Fail2banClient => "fail2ban-client",
            Self::Dnf => "dnf",
            Self::Setsebool => "setsebool",
            Self::Docker => "docker",
            Self::Dpkg => "dpkg",
            Self::DpkgQuery => "dpkg-query",
            Self::Rpm => "rpm",
        }
    }
}

#[derive(Clone)]
pub struct Limits<'a> {
    pub timeout: Duration,
    pub bytes: usize,
    pub peer: Option<&'a UnixStream>,
    pub(crate) stopping: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) path: OsString,
    pub(crate) user: Option<&'a Caller>,
    pub(crate) drop_privileges: fn(&mut Command, &Caller) -> io::Result<()>,
}

impl Default for Limits<'_> {
    fn default() -> Self {
        #[cfg(target_os = "linux")]
        let path = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/snap/bin";
        #[cfg(target_os = "macos")]
        let path = "/usr/bin:/bin:/usr/sbin:/sbin";
        Self {
            timeout: Duration::from_secs(30),
            bytes: REPLY_LIMIT,
            peer: None,
            stopping: Default::default(),
            path: path.into(),
            user: None,
            drop_privileges,
        }
    }
}

impl Limits<'_> {
    pub(crate) fn check(&self) -> Result<(), ManageError> {
        if self.stopping.load(std::sync::atomic::Ordering::Acquire) {
            return Err(ManageError::UNAVAILABLE);
        }
        Ok(())
    }
}

const MACOS_NGROUPS_MAX: usize = 16;

fn resolved_groups(mut groups: Vec<libc::gid_t>, gid: libc::gid_t, result: i32, count: i32, macos: bool) -> io::Result<Vec<libc::gid_t>> {
    if result < 0 && (!macos || count < MACOS_NGROUPS_MAX as i32) {
        return Err(io::Error::other("cannot resolve supplementary groups"));
    }
    groups.truncate(count as usize);
    if macos {
        groups.retain(|&group| group != gid);
        groups.truncate(MACOS_NGROUPS_MAX - 1);
        groups.insert(0, gid);
    }
    Ok(groups)
}

fn drop_privileges(command: &mut Command, caller: &Caller) -> io::Result<()> {
    let name = std::ffi::CString::new(caller.name.as_str())?;
    let (uid, gid) = (caller.uid, caller.gid);
    let macos = cfg!(target_os = "macos");
    let mut groups = vec![gid; MACOS_NGROUPS_MAX];
    let mut count = groups.len() as libc::c_int;
    let groups = loop {
        let result = unsafe { libc::getgrouplist(name.as_ptr(), gid as _, groups.as_mut_ptr().cast(), &mut count) };
        if macos || result >= 0 || count <= groups.len() as libc::c_int {
            break resolved_groups(groups, gid, result, count, macos)?;
        }
        groups.resize(count as usize, 0);
    };
    unsafe {
        command.pre_exec(move || {
            if libc::setgroups(groups.len() as _, groups.as_ptr()) != 0 || libc::setgid(gid) != 0 || libc::setuid(uid) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(())
}

#[derive(Debug)]
pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: ExitStatus,
    pub truncated: bool,
}

pub fn run(program: Program, args: &[&OsStr], limits: Limits<'_>) -> Result<Output, ManageError> {
    execute(Command::new(program.name()).args(args), &limits, Capture::Once, Stdio::null())
}

fn answer(command: &mut Command, bytes: usize) -> Option<Vec<u8>> {
    let limits = Limits {
        timeout: Duration::from_secs(5),
        bytes,
        ..Limits::default()
    };
    let output = execute(command, &limits, Capture::Once, Stdio::null()).ok()?;
    (output.status.success() && !output.truncated).then_some(output.stdout)
}

pub(crate) fn version(path: &std::path::Path) -> Option<[u64; 3]> {
    let answer = answer(Command::new(path).arg("version"), 128)?;
    rokan_collect::version(std::str::from_utf8(&answer).ok()?.strip_suffix('\n')?)
}

pub(crate) fn getent(uid: libc::uid_t) -> Option<Vec<u8>> {
    answer(Command::new("/usr/bin/getent").args(["passwd", &uid.to_string()]), 4096)
}

pub(crate) fn empty_grep(result: &Output, args: &[&OsStr]) -> bool {
    result.status.code() == Some(1)
        && result.stdout.is_empty()
        && result.stderr.is_empty()
        && !result.truncated
        && args.iter().any(|arg| arg.as_encoded_bytes().starts_with(b"--grep="))
}

pub(crate) fn checked(output: Output) -> Result<Output, ManageError> {
    if output.status.success() {
        Ok(output)
    } else {
        Err(ManageError::Failed {
            message: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

type Push<'a> = dyn FnMut(&[u8]) -> Result<(), ManageError> + 'a;

enum Capture<'a> {
    Once,
    HeadTail,
    Follow(&'a mut Push<'a>),
}

pub(crate) fn nginx_test(limits: &Limits<'_>) -> Result<Output, ManageError> {
    execute(Command::new(Program::Nginx.name()).arg("-t"), limits, Capture::HeadTail, Stdio::null())
}

pub(crate) fn stream(program: Program, args: &[&OsStr], limits: Limits<'_>, push: &mut Push<'_>) -> Result<Output, ManageError> {
    execute(Command::new(program.name()).args(args), &limits, Capture::Follow(push), Stdio::null())
}

pub(crate) fn crontab(input: Option<std::fs::File>, limits: Limits<'_>) -> Result<Vec<u8>, ManageError> {
    let mut command = Command::new(Program::Crontab.name());
    if limits.user.is_none() {
        command.args(["-u", "root"]);
    }
    let read = input.is_none();
    command.arg(if read { "-l" } else { "-" });
    let result = execute(&mut command, &limits, Capture::Once, input.map_or_else(Stdio::null, Stdio::from))?;
    if read
        && result.status.code() == Some(1)
        && result.stdout.is_empty()
        && (result.stderr.starts_with(b"no crontab for ") || result.stderr.starts_with(b"crontab: no crontab for "))
    {
        return Ok(Vec::new());
    }
    let output = checked(result)?;
    if output.truncated {
        return Err(ManageError::Invalid);
    }
    Ok(output.stdout)
}

pub(crate) fn feed(program: Program, args: &[&str], input: &str, limits: &Limits<'_>) -> Result<Output, ManageError> {
    let (stdin, mut pipe) = io::pipe().map_err(failed)?;
    pipe.write_all(input.as_bytes()).map_err(failed)?;
    drop(pipe);
    execute(Command::new(program.name()).args(args), limits, Capture::Once, stdin.into())
}

fn execute(command: &mut Command, limits: &Limits<'_>, capture: Capture<'_>, stdin: Stdio) -> Result<Output, ManageError> {
    let deadline = Instant::now() + limits.timeout;
    limits.check()?;
    command.env_clear().env("PATH", &limits.path).env("LC_ALL", "C");
    if let Some(user) = limits.user {
        command.env("HOME", &user.home);
        #[cfg(target_os = "linux")]
        command.env("XDG_RUNTIME_DIR", format!("/run/user/{}", user.uid));
        if user.uid != unsafe { libc::geteuid() } {
            (limits.drop_privileges)(command, user).map_err(failed)?;
        }
    } else if command.get_program() == Program::AptGet.name() {
        command.env("DEBIAN_FRONTEND", "noninteractive");
    } else if command.get_program() == "wg" {
        command.env("WG_ENDPOINT_RESOLUTION_RETRIES", "2");
    } else if command.get_program() == "systemctl" {
        command.env("TZ", "UTC");
    }
    command.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    remaining(deadline).ok_or(ManageError::Timeout)?;
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            ManageError::UNAVAILABLE
        } else {
            failed(error)
        }
    })?;
    let result = collect(&mut child, limits, deadline, capture);
    if result.is_err() {
        terminate(&mut child)?;
    }
    result
}

fn terminate(child: &mut Child) -> Result<(), ManageError> {
    let pid = child.id() as libc::pid_t;
    if unsafe { libc::killpg(pid, libc::SIGKILL) } < 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ESRCH) {
            crate::log(format_args!("rokan-agent: kill group: {error}"));
        }
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    while child.try_wait().map_err(failed)?.is_none() {
        let left = remaining(deadline).ok_or(ManageError::Timeout)?;
        std::thread::sleep(left.min(Duration::from_millis(10)));
    }
    Ok(())
}

fn failed(error: io::Error) -> ManageError {
    ManageError::Failed { message: error.to_string() }
}

fn collect(child: &mut Child, limits: &Limits<'_>, deadline: Instant, mut capture: Capture<'_>) -> Result<Output, ManageError> {
    let mut stdout = Vec::new();
    let mut out = child.stdout.take().ok_or(ManageError::UNAVAILABLE)?;
    let mut err = child.stderr.take().ok_or(ManageError::UNAVAILABLE)?;
    let watch = |fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let mut fds = [
        watch(out.as_raw_fd()),
        watch(err.as_raw_fd()),
        watch(limits.peer.map_or(-1, AsRawFd::as_raw_fd)),
    ];
    let mut stderr = Vec::new();
    let mut budget = limits.bytes;
    let mut buffer = [0; 8192];
    let mut truncated = false;
    loop {
        limits.check()?;
        let left = if let Capture::Follow(push) = &mut capture {
            push(&[])?;
            Duration::from_millis(100)
        } else {
            remaining(deadline).ok_or(ManageError::Timeout)?
        };
        let mut wait = left.as_millis().clamp(1, 100) as i32;
        if fds[0].fd < 0 && fds[1].fd < 0 {
            if let Some(status) = child.try_wait().map_err(failed)? {
                return Ok(Output {
                    stdout,
                    stderr,
                    status,
                    truncated,
                });
            }
            wait = wait.min(10);
        }
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, wait) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(failed(error));
        }
        if fds[2].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
            return Err(ManageError::UNAVAILABLE);
        }
        if fds[2].revents != 0 && fds[0].revents == 0 && fds[1].revents == 0 {
            std::thread::sleep(left.min(Duration::from_millis(10)));
        }
        let pipes: [(&mut dyn Read, &mut Vec<u8>); 2] = [(&mut out, &mut stdout), (&mut err, &mut stderr)];
        for (index, (fd, (pipe, bytes))) in fds.iter_mut().zip(pipes).enumerate() {
            if fd.revents == 0 {
                continue;
            }
            match pipe.read(&mut buffer) {
                Ok(0) => fd.fd = -1,
                Ok(n) => {
                    if index == 0
                        && let Capture::Follow(push) = &mut capture
                    {
                        push(&buffer[..n])?;
                        continue;
                    }
                    if matches!(capture, Capture::HeadTail) {
                        bytes.extend_from_slice(&buffer[..n]);
                        if bytes.len() > 8192 {
                            bytes.drain(4096..bytes.len() - 4096);
                            truncated = true;
                        }
                        continue;
                    }
                    let keep = n.min(budget);
                    bytes.extend_from_slice(&buffer[..keep]);
                    budget -= keep;
                    truncated |= keep < n;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(failed(error)),
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
