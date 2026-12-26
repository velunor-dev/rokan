//! Probe only the systemd service and the fixed executable path. A failed status
//! query cannot establish that a reload is unnecessary. Keep diagnostics bounded
//! and separate from command failures. getpwnam_r borrows the local buffer.

pub(crate) mod parse;
pub(crate) mod pgp;
pub(crate) mod repo;
pub(crate) use parse::{Scan, scan};

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use rokan_collect::manage::ManageError;
use rokan_collect::sites::{IncludeManual, IncludeState, NginxStatus, Selinux, Unmanaged};

use super::{Manager, Program, exec};

pub(crate) struct Probe {
    pub status: NginxStatus,
    pub version: Option<String>,
    pub broken: Option<String>,
}

fn config_test(limits: &exec::Limits<'_>) -> Result<(bool, String), ManageError> {
    let mut out = exec::nginx_test(limits)?;
    out.stderr.extend(out.stdout);
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    Ok((out.status.success(), text))
}

pub(super) fn diagnostic(mut text: String) -> String {
    text.truncate(text.floor_char_boundary(4096));
    text
}

fn command(result: Result<exec::Output, ManageError>) -> Result<exec::Output, ManageError> {
    let out = result.map_err(|error| match error {
        ManageError::Failed { message } => ManageError::SiteCommand { output: diagnostic(message) },
        other => other,
    })?;
    if out.status.success() {
        Ok(out)
    } else {
        Err(ManageError::SiteCommand {
            output: diagnostic(String::from_utf8_lossy(&out.stderr).into_owned()),
        })
    }
}

pub(crate) fn test(limits: &exec::Limits<'_>) -> Result<Result<(), String>, ManageError> {
    let (ok, text) = config_test(limits)?;
    Ok(if ok { Ok(()) } else { Err(diagnostic(text)) })
}

pub(crate) fn probe(manager: &Manager, limits: &exec::Limits<'_>) -> Result<Probe, ManageError> {
    limits.check()?;
    let systemctl = |action: &str| exec::run(Program::Systemctl, &[action.as_ref(), "nginx".as_ref()], limits.clone());
    let service = match systemctl("cat") {
        Ok(out) => out.status.success(),
        Err(ManageError::Unavailable { .. }) => {
            limits.check()?;
            false
        }
        Err(e) => return Err(e),
    };
    let unknown = NginxStatus::Unmanaged {
        reason: Unmanaged::StatusUnknown,
    };
    if !Program::Nginx.installed(limits) {
        let status = if service {
            NginxStatus::Unmanaged { reason: Unmanaged::NoBinary }
        } else {
            let installer = super::packages::installer(limits);
            NginxStatus::Absent { installer }
        };
        return Ok(Probe {
            status,
            version: None,
            broken: None,
        });
    }
    let output = exec::run(Program::Nginx, &["-v".as_ref()], limits.clone())?;
    let version = std::str::from_utf8(&output.stderr)
        .ok()
        .and_then(|s| s.trim().strip_prefix("nginx version: nginx/"))
        .and_then(|s| s.split_whitespace().next())
        .map(str::to_owned);
    let (ok, text) = config_test(limits)?;
    let path = text.lines().rev().find_map(|line| {
        let (_, tail) = line.split_once("configuration file ")?;
        tail.split_once(" test ").or_else(|| tail.split_once(" syntax ")).map(|(path, _)| path)
    });
    let status = if let Some(path) = path
        && manager.etc.join("nginx/nginx.conf") != std::path::Path::new(path)
    {
        NginxStatus::Unmanaged {
            reason: Unmanaged::OtherConfig { path: path.into() },
        }
    } else if !service || (ok && path.is_none()) {
        unknown
    } else {
        match systemctl("is-active") {
            Ok(out) if out.status.success() && out.stdout.trim_ascii() == b"active" => NginxStatus::Running,
            Ok(out) if out.status.code() == Some(3) && matches!(out.stdout.trim_ascii(), b"inactive" | b"failed") => NginxStatus::Stopped,
            Ok(_) | Err(ManageError::Failed { .. }) => unknown,
            Err(e) => return Err(e),
        }
    };
    Ok(Probe {
        status,
        version,
        broken: (!ok).then(|| diagnostic(text)),
    })
}

pub(crate) fn directories<'a>(manager: &Manager, scan: &'a Scan) -> impl Iterator<Item = PathBuf> + 'a {
    let root = manager.etc.join("nginx");
    ["conf.d/*.conf", "sites-enabled/*"]
        .into_iter()
        .map(move |pattern| root.join(pattern))
        .filter(|p| scan.includes.contains(p) && p.parent().is_some_and(|dir| dir.is_dir()))
        .filter_map(|p| p.parent().map(PathBuf::from))
}

pub(super) struct Build {
    user: Option<String>,
    config: Option<PathBuf>,
    pub realip: bool,
}

impl Scan {
    pub(super) fn build(&self, limits: &exec::Limits<'_>) -> Result<&Build, ManageError> {
        self.build
            .get_or_init(|| {
                let out = exec::run(Program::Nginx, &["-V".as_ref()], limits.clone())?;
                let mut build = Build {
                    user: None,
                    config: None,
                    realip: false,
                };
                if out.status.success() {
                    for word in out.stderr.split(u8::is_ascii_whitespace).chain(out.stdout.split(u8::is_ascii_whitespace)) {
                        if let Some(value) = word.strip_prefix(b"--user=") {
                            build.user = std::str::from_utf8(value).ok().map(str::to_owned);
                        }
                        if let Some(value) = word.strip_prefix(b"--conf-path=") {
                            build.config = Some(std::ffi::OsStr::from_bytes(value).into());
                        }
                        build.realip |= word == b"--with-http_realip_module";
                    }
                }
                Ok(build)
            })
            .as_ref()
            .map_err(Clone::clone)
    }
    pub(super) fn include(&self, manager: &Manager, limits: &exec::Limits<'_>) -> IncludeState {
        let root = manager.etc.join("nginx");
        let path = root.join("nginx.conf");
        let line = "include /etc/nginx/conf.d/*.conf;".to_owned();
        if self.build(limits).is_ok_and(|b| {
            b.config
                .as_ref()
                .is_some_and(|p| p != &path && p != std::path::Path::new("/etc/nginx/nginx.conf"))
        }) {
            IncludeState::Manual {
                line,
                reason: IncludeManual::OtherMainConfig,
            }
        } else if ["conf.d/*.conf", "sites-enabled/*"].iter().any(|glob| self.includes.contains(&root.join(glob))) {
            IncludeState::Present
        } else if self.http_close.is_none() || self.read != rokan_collect::manage::NginxRead::Read {
            IncludeState::Manual {
                line,
                reason: IncludeManual::NoHttpBlock,
            }
        } else {
            IncludeState::Needed {
                line,
                path: path.display().to_string(),
            }
        }
    }
}

pub(crate) fn worker_user(scan: &Scan, limits: &exec::Limits<'_>) -> String {
    scan.user
        .clone()
        .or_else(|| scan.build(limits).ok()?.user.clone())
        .unwrap_or_else(|| "nobody".into())
}

pub(crate) fn worker_group(scan: &Scan, limits: &exec::Limits<'_>) -> Option<libc::gid_t> {
    let name = CString::new(scan.group.clone().unwrap_or_else(|| worker_user(scan, limits))).ok()?;
    let mut buf = vec![0; 1024];
    loop {
        let (status, gid) = if scan.group.is_some() {
            let mut group = std::mem::MaybeUninit::uninit();
            let mut result = std::ptr::null_mut();
            let status = unsafe { libc::getgrnam_r(name.as_ptr(), group.as_mut_ptr(), buf.as_mut_ptr(), buf.len(), &mut result) };
            (status, (status == 0 && !result.is_null()).then(|| unsafe { (*result).gr_gid }))
        } else {
            let mut user = std::mem::MaybeUninit::uninit();
            let mut result = std::ptr::null_mut();
            let status = unsafe { libc::getpwnam_r(name.as_ptr(), user.as_mut_ptr(), buf.as_mut_ptr(), buf.len(), &mut result) };
            (status, (status == 0 && !result.is_null()).then(|| unsafe { (*result).pw_gid }))
        };
        if status == libc::ERANGE {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        return gid;
    }
}

pub(crate) fn check_ports(limits: &exec::Limits<'_>, ports: impl Iterator<Item = u16>) -> Result<Vec<u16>, ManageError> {
    let listeners = listeners(limits)?;
    let mut new = Vec::new();
    for port in ports {
        if let Some(names) = listeners.get(&port) {
            if !names.iter().any(|n| n == "nginx") {
                return Err(ManageError::Site {
                    fault: rokan_collect::sites::SiteFault::PortBusy {
                        port,
                        process: names.first().cloned().unwrap_or_default(),
                    },
                });
            }
        } else {
            new.push(port)
        }
    }
    Ok(new)
}

pub(crate) fn listeners(limits: &exec::Limits<'_>) -> Result<BTreeMap<u16, Vec<String>>, ManageError> {
    let output = command(exec::run(Program::Ss, &["-H".as_ref(), "-ltnp".as_ref()], limits.clone()))?;
    if output.truncated {
        return Err(ManageError::Invalid);
    }
    let mut ports = BTreeMap::<u16, Vec<String>>::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let port = line
            .split_ascii_whitespace()
            .nth(3)
            .and_then(|s| s.rsplit_once(':')?.1.parse().ok())
            .ok_or(ManageError::Invalid)?;
        let names = ports.entry(port).or_default();
        for process in line.split("(\"").skip(1) {
            if let Some((name, _)) = process.split_once("\",pid=")
                && !names.iter().any(|n| n == name)
            {
                names.push(name.into());
            }
        }
    }
    Ok(ports)
}

pub(crate) fn selinux(manager: &Manager, proxies: bool) -> Selinux {
    let read = |file: &str| fs::read_to_string(manager.selinux.join(file)).unwrap_or_default();
    if read("enforce").trim() != "1" {
        Selinux::Off
    } else if proxies && read("booleans/httpd_can_network_connect").split_whitespace().next() == Some("0") {
        Selinux::Blocked
    } else {
        Selinux::Allowed
    }
}

pub(crate) fn allow(op: &mut super::Operation<'_>) -> super::Reply {
    let manager = op.manager;
    let _guard = super::sites::apply::lock(manager)?;
    if selinux(manager, scan(manager).servers.iter().any(|s| s.proxy.is_some())) != Selinux::Blocked {
        return Err(ManageError::Invalid);
    }
    command(exec::run(
        Program::Setsebool,
        &["-P".as_ref(), "httpd_can_network_connect".as_ref(), "on".as_ref()],
        op.command_limits()?,
    ))?;
    rokan_collect::manage::ManageReply::Data { data: (), truncated: false }.encode()
}
