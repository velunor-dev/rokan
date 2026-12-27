//! Installation is resumable from service state. Never terminate a package
//! manager on timeout or disconnect. Only the viewing stream receives output.
//! Reserve the service lock while publishing the job, then hand it to the worker.
//! Stage fresh jail settings before invoking the installer, which may start
//! fail2ban itself. Never replace local settings on an existing installation.
//! DEBIAN_FRONTEND does not keep dpkg from asking about a changed configuration file, and with nobody to
//! answer it leaves the package unpacked. The default action is taken, and without one the file on the host stays.
//! pacman lists what IgnorePkg holds back as `[ignored]`. No upgrade takes those, so they are not pending.
//! WireGuard is installed when all of its tools are there: wg-quick needs ip, which
//! Debian's package does not ask for, and nft for the rules of our interface. apt would
//! otherwise add a kernel module, or another kernel, to a host with a kernel of its own.

use super::{
    Manager, Operation, Program, Reply, exec,
    job::{Job, Output, View},
    security::fail2ban,
    sites::apply,
};
use crate::serve::lock;
use rokan_collect::{
    manage::{EpelNeed, ManageError, ManageReply, Package, PackageAction, SshLink},
    sites::{InstallChunk, InstallFailure, InstallNote, Installer, PackageVersion},
};
use std::process::Command;
use std::time::Duration;

pub(crate) type Install = Job<InstallChunk>;

pub(crate) fn installer(limits: &exec::Limits<'_>) -> Option<Installer> {
    if Program::AptGet.installed(limits) {
        Some(Installer::Apt)
    } else if Program::Dnf.installed(limits) {
        Some(Installer::Dnf)
    } else if Program::Pacman.installed(limits) {
        Some(Installer::Pacman)
    } else {
        None
    }
}

pub(super) const APT_INSTALL: [&str; 6] = [
    "install",
    "-y",
    "-o",
    "Dpkg::Options::=--force-confdef",
    "-o",
    "Dpkg::Options::=--force-confold",
];
pub(crate) const WIREGUARD: [Program; 4] = [Program::Wg, Program::WgQuick, Program::Ip, Program::Nft];

impl Install {
    pub(crate) fn new() -> Self {
        let mut job = Self::default();
        job.slow = Some(Duration::from_secs(600));
        job
    }
}

pub(crate) fn install(op: &mut Operation<'_>, package: Package, action: PackageAction, link: Option<SshLink>) -> Reply {
    let manager = op.manager;
    let installer = installer(&manager.limits).ok_or(ManageError::UNAVAILABLE)?;
    if (action == PackageAction::InstallWithUpgrade && installer != Installer::Pacman)
        || matches!(
            (package, installer),
            (Package::Ufw, Installer::Dnf) | (Package::Firewalld, Installer::Apt | Installer::Pacman)
        )
    {
        return Err(ManageError::Invalid);
    }
    manager.limits.check()?;
    let worker = manager.clone();
    let started = InstallChunk::Started { installer, package, action };
    let (reservation, _guard) = apply::lock(manager)?;
    let run = move |m: &Manager, output: &Output| {
        let _reservation = reservation;
        let _guard = lock(&m.nginx_write);
        run(m, installer, package, action, link, output)
    };
    match package {
        Package::Nginx | Package::WireGuard => manager.install.start(&manager.limits, started, move |out| run(&worker, out))?,
        Package::Fail2ban { epel } => {
            let _guard = manager.security_write.try_lock().map_err(|_| ManageError::Busy)?;
            if epel && fail2ban::epel(manager) != EpelNeed::Available {
                return Err(ManageError::Invalid);
            }
            manager.install.start(&manager.limits, started, move |out| {
                let _guard = lock(&worker.security_write);
                run(&worker, out)
            })?;
        }
        Package::Ufw | Package::Firewalld => {
            let _guard = manager.firewall_write.try_lock().map_err(|_| ManageError::Busy)?;
            if super::guard::pending(manager) {
                return Err(ManageError::Busy);
            }
            manager.install.start(&manager.limits, started, move |out| {
                let _guard = lock(&worker.firewall_write);
                run(&worker, out)
            })?;
        }
    }
    ManageReply::Data { data: (), truncated: false }.encode()
}

pub(super) fn classify(installer: Installer, output: &str) -> InstallFailure {
    use InstallFailure::*;
    let text = output.to_ascii_lowercase();
    let mut not_found = false;
    for line in text.lines().rev() {
        if installer == Installer::Pacman {
            not_found |= line.split_whitespace().any(|word| word == "404");
        }
        let has = |patterns: &[&str]| patterns.iter().any(|p| line.contains(p));
        match installer {
            Installer::Pacman if line.contains("unable to lock database") => return Locked,
            Installer::Pacman
                if has(&[
                    "invalid or corrupted package (pgp signature)",
                    "unknown trust",
                    "required key missing from keyring",
                    "marginal trust",
                ]) || line.contains("signature from") && line.contains("invalid") =>
            {
                return Signature;
            }
            Installer::Pacman if line.contains("target not found") || line.contains("failed retrieving file") && not_found => return StaleMirror,
            Installer::Pacman if line.starts_with("error:") && !line.contains("failed to commit transaction") => return Other,
            Installer::Apt if line.contains("could not get lock") => return Locked,
            Installer::Apt if has(&["no_pubkey", "expkeysig", "badsig", "signature verification failed"]) => return Signature,
            Installer::Apt if line.contains("unable to locate package") => return StaleMirror,
            Installer::Apt if line.starts_with("e:") && !has(&["is not signed", "some index files failed to download", "failed to fetch", "signatures"]) => {
                return Other;
            }
            Installer::Dnf
                if has(&["gpg check failed", "gpg signature verification error"]) || line.contains("public key for ") && line.contains("is not installed") =>
            {
                return Signature;
            }
            Installer::Dnf if line.starts_with("error:") => return Other,
            _ => {}
        }
    }
    Other
}

fn version(installed: Option<&str>, available: Option<&str>) -> PackageVersion {
    PackageVersion {
        installed: installed.map(str::to_owned),
        available: available.filter(|v| Some(*v) != installed).map(str::to_owned),
    }
}

pub(super) fn parse_apt_policy(text: &str) -> Option<PackageVersion> {
    let value = |prefix: &str| {
        let field = text.lines().find_map(|line| line.trim().strip_prefix(prefix))?.trim();
        if field.is_empty() || field.contains(char::is_whitespace) {
            return None;
        }
        Some((field != "(none)").then_some(field))
    };
    Some(version(value("Installed:")?, value("Candidate:")?))
}

pub(super) fn parse_dnf_list(installed: &str, upgrades: Option<&str>, name: &str) -> Option<PackageVersion> {
    fn row<'a>(text: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
        text.lines().find_map(|line| {
            let mut fields = line.split_whitespace();
            let (pkg, arch) = fields.next()?.split_once('.')?;
            let v = fields.next()?;
            fields.next()?;
            (pkg == name && !arch.is_empty() && arch.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') && fields.next().is_none()).then_some((arch, v))
        })
    }
    let (arch, current) = row(installed, name)?;
    let next = if let Some(text) = upgrades {
        let (target, v) = row(text, name)?;
        if target != arch {
            return None;
        }
        Some(v)
    } else {
        None
    };
    Some(version(Some(current), next))
}

pub(super) fn parse_pacman_qu(text: &str, name: &str) -> Option<PackageVersion> {
    let mut fields = text.split_whitespace();
    if fields.next()? != name {
        return None;
    }
    let from = fields.next()?;
    if fields.next()? != "->" {
        return None;
    }
    let to = fields.next()?;
    (fields.next().is_none() && text.trim().lines().count() == 1).then(|| version(Some(from), Some(to)))
}

pub(super) struct Commands<'a> {
    manager: &'a Manager,
    installer: Installer,
    output: &'a Output,
    code: Option<i32>,
}

impl<'a> Commands<'a> {
    pub(super) fn new(manager: &'a Manager, installer: Installer, output: &'a Output) -> Self {
        Self {
            manager,
            installer,
            output,
            code: Some(0),
        }
    }

    pub(super) fn execute(&mut self, program: Program, args: &[&str]) -> Result<String, InstallFailure> {
        let mut command = Command::new(program.name());
        command.env_clear().env("PATH", &self.manager.limits.path).env("LC_ALL", "C").args(args);
        if matches!(program, Program::AptGet) {
            command.env("DEBIAN_FRONTEND", "noninteractive");
        }
        let offset = self.output.offset();
        self.code = None;
        let (status, _) = self.output.execute(command, None).map_err(|e| {
            self.output.append(e.to_string().as_bytes());
            InstallFailure::Other
        })?;
        let text = self.output.since(offset);
        self.code = status.code();
        if !status.success() {
            return Err(classify(self.installer, &text));
        }
        Ok(text)
    }

    pub(super) fn apt_update(&mut self, source: Option<&std::path::Path>) -> Result<(), InstallFailure> {
        let list = source.map(|path| format!("Dir::Etc::sourcelist={}", path.display()));
        let mut args = vec!["update"];
        if let Some(list) = &list {
            args.extend(["-o", list, "-o", "Dir::Etc::sourceparts=-", "-o", "APT::Get::List-Cleanup=0"]);
        }
        let offset = self.output.offset();
        if let Err(failure) = self.execute(Program::AptGet, &[&args[..], &["--error-on=any"]].concat()) {
            let text = self.output.since(offset).to_ascii_lowercase();
            if !text.contains("--error-on")
                || !["not understood", "unknown option", "unrecognized option", "unsupported option"]
                    .iter()
                    .any(|msg| text.contains(msg))
            {
                return Err(failure);
            }
            self.execute(Program::AptGet, &args)?;
        }
        let text = self.output.since(offset);
        if text.contains("W: Failed to fetch") || text.contains("Some index files failed to download") {
            return Err(classify(self.installer, &text));
        }
        Ok(())
    }

    pub(super) fn query(&mut self, program: Program, args: &[&str]) -> Result<Option<String>, InstallFailure> {
        let args_os: Vec<_> = args.iter().map(std::ffi::OsStr::new).collect();
        self.code = None;
        let result = exec::run(program, &args_os, self.manager.limits.clone()).map_err(|e| {
            self.output.append(e.word().as_bytes());
            InstallFailure::Other
        })?;
        self.output.append(&result.stdout);
        self.output.append(&result.stderr);
        if result.truncated {
            return Err(InstallFailure::Other);
        }
        let stdout = String::from_utf8(result.stdout).map_err(|_| InstallFailure::Other)?;
        let stderr = String::from_utf8_lossy(&result.stderr);
        self.code = result.status.code();
        if self.code == Some(1)
            && ((args.first() == Some(&"-Qu") && stdout.trim().is_empty() && stderr.lines().all(|s| s.trim().is_empty() || s.starts_with("warning:")))
                || (args.contains(&"--upgrades")
                    && stdout
                        .lines()
                        .chain(stderr.lines())
                        .any(|s| s.to_ascii_lowercase().contains("no matching packages to list"))))
        {
            self.code = Some(0);
            return Ok(None);
        }
        if !result.status.success() {
            return Err(classify(self.installer, &format!("{stdout}\n{stderr}")));
        }
        if stdout.trim().is_empty() {
            return Err(InstallFailure::Other);
        }
        Ok(Some(stdout))
    }

    pub(super) fn refuse_partial_upgrade(&mut self) -> Result<(), InstallFailure> {
        let upgrades = self.query(Program::Pacman, &["-Qu"])?;
        if upgrades.is_some_and(|list| list.lines().any(|line| !line.ends_with(" [ignored]"))) {
            self.output.append(b"Pending system upgrades. Refusing partial upgrade.\n");
            return Err(InstallFailure::UpgradeRequired);
        }
        Ok(())
    }

    fn check(&mut self, name: &str) -> Result<PackageVersion, InstallFailure> {
        match self.installer {
            Installer::Apt => {
                self.apt_update(None)?;
                let policy = self.query(Program::AptCache, &["policy", name])?.ok_or(InstallFailure::Other)?;
                parse_apt_policy(&policy).ok_or(InstallFailure::Other)
            }
            Installer::Dnf => {
                let installed = self.query(Program::Dnf, &["-q", "list", "--installed", name])?.ok_or(InstallFailure::Other)?;
                let upgrades = self.query(Program::Dnf, &["-q", "--refresh", "list", "--upgrades", name])?;
                parse_dnf_list(&installed, upgrades.as_deref(), name).ok_or(InstallFailure::Other)
            }
            Installer::Pacman => {
                let db = self.manager.directory.join("pacman-check");
                let error = |e: std::io::Error| {
                    self.output.append(e.to_string().as_bytes());
                    InstallFailure::Other
                };
                if db.try_exists().map_err(error)? {
                    std::fs::remove_dir_all(&db).map_err(error)?;
                }
                std::fs::create_dir(&db).map_err(error)?;
                let result = (|| {
                    std::os::unix::fs::symlink(self.manager.etc.with_file_name("var/lib/pacman/local"), db.join("local")).map_err(error)?;
                    let path = db.to_str().ok_or(InstallFailure::Other)?;
                    self.execute(Program::Pacman, &["-Sy", "--dbpath", path, "--logfile", "/dev/null"])?;
                    match self.query(Program::Pacman, &["-Qu", "--dbpath", path, name])? {
                        None => Ok(version(None, None)),
                        Some(text) => parse_pacman_qu(&text, name).ok_or(InstallFailure::Other),
                    }
                })();
                std::fs::remove_dir_all(db).map_err(error)?;
                result
            }
        }
    }

    fn change(&mut self, package: Package, name: &str, action: PackageAction) -> Result<(), InstallFailure> {
        use Program::*;
        match (self.installer, action) {
            (Installer::Apt, PackageAction::Update) => {
                self.apt_update(None)?;
                self.execute(AptGet, &[&APT_INSTALL[..], &["--only-upgrade", name]].concat())?;
            }
            (Installer::Dnf, PackageAction::Update) => {
                self.execute(Dnf, &["upgrade", "-y", name])?;
            }
            (Installer::Pacman, PackageAction::Update) => {
                self.execute(Pacman, &["-Syu", "--noconfirm"])?;
            }
            (Installer::Apt, _) => {
                if matches!(package, Package::Nginx | Package::WireGuard) {
                    self.apt_update(None)?;
                }
                let mut args = [&APT_INSTALL[..], &[name]].concat();
                if matches!(package, Package::Fail2ban { .. }) {
                    args.extend(["python3-systemd", "nftables"]);
                }
                if package == Package::WireGuard {
                    args.extend(["--no-install-recommends", "nftables", "iproute2"]);
                }
                self.execute(AptGet, &args)?;
            }
            (Installer::Dnf, _) => {
                let mut args = vec!["install", "-y", name];
                if let Package::Fail2ban { epel } = package {
                    if epel {
                        self.execute(Dnf, &["install", "-y", "epel-release"])?;
                    }
                    args.push("nftables");
                }
                if package == Package::WireGuard {
                    args.extend(["nftables", "iproute"]);
                }
                self.execute(Dnf, &args)?;
            }
            (Installer::Pacman, _) => {
                let flag = if action == PackageAction::InstallWithUpgrade { "-Syu" } else { "-S" };
                let mut args = vec![flag, "--needed", "--noconfirm", name];
                if matches!(package, Package::Fail2ban { .. }) {
                    args.extend(["python-systemd", "nftables"]);
                }
                if package == Package::WireGuard {
                    args.extend(["nftables", "iproute2"]);
                }
                self.execute(Pacman, &args)?;
            }
        }
        Ok(())
    }
}

fn run(manager: &Manager, installer: Installer, package: Package, action: PackageAction, link: Option<SshLink>, output: &Output) -> InstallChunk {
    let limits = &manager.limits;
    let (programs, name): (&[Program], _) = match package {
        Package::Nginx => (&[Program::Nginx], "nginx"),
        Package::Fail2ban { .. } => (&[Program::Fail2banClient], "fail2ban"),
        Package::Ufw => (&[Program::Ufw], "ufw"),
        Package::Firewalld => (&[Program::FirewallCmd], "firewalld"),
        Package::WireGuard => (&WIREGUARD, "wireguard-tools"),
    };
    let complete = || programs.iter().all(|program| program.installed(limits));
    let mut cmd = Commands::new(manager, installer, output);
    let existed = complete();
    let fresh_config = !existed
        && package == Package::Nginx
        && manager
            .etc
            .join("nginx/nginx.conf")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    let mut installed = existed;
    let mut enabled = false;
    let mut started = false;
    let mut version = None;
    let mut notes = Vec::new();
    let error = |e: ManageError| {
        output.append(match &e {
            ManageError::Failed { message } | ManageError::ReloadFailed { message } => message.as_bytes(),
            ManageError::SiteCommand { output } | ManageError::Rejected { output } => output.as_bytes(),
            _ => e.word().as_bytes(),
        });
        InstallFailure::Other
    };
    let result = (|| {
        if action == PackageAction::Check {
            let v = cmd.check(name)?;
            installed = installed || v.installed.is_some();
            version = Some(v);
            return Ok(());
        }
        let mut cfg = None;
        if !existed || action == PackageAction::Update {
            if installer == Installer::Pacman && manager.etc.with_file_name("var/lib/pacman/db.lck").exists() {
                output.append(b"unable to lock database\n");
                cmd.code = None;
                return Err(InstallFailure::Locked);
            }
            if installer == Installer::Pacman && action == PackageAction::Install {
                cmd.refuse_partial_upgrade()?;
            }
            let digest = || {
                Program::Nginx
                    .executable(limits)
                    .map(|path| std::fs::read(path).map(|bytes| apply::digest(&bytes)).map_err(super::file_error))
                    .transpose()
                    .map_err(error)
            };
            let previous = digest()?;
            let running = previous.is_some()
                && exec::run(Program::Systemctl, &["is-active".as_ref(), "nginx".as_ref()], limits.clone()).is_ok_and(|r| r.status.success());
            if !existed && matches!(package, Package::Fail2ban { .. }) && action != PackageAction::Update {
                let link = link.as_ref().ok_or(ManageError::Invalid).map_err(error)?;
                cfg = Some(fail2ban::prepare_install(manager, link).map_err(error)?);
            }
            if package == Package::Nginx
                && action == PackageAction::Install
                && installer != Installer::Pacman
                && let super::nginx::repo::Prepared::System(note) = super::nginx::repo::prepare(manager, output)?
            {
                notes.push(note);
            }
            let change = cmd.change(package, name, action);
            let code = cmd.code;
            installed = change.is_ok() || complete();
            if cfg.is_some() && !installed {
                super::security::replace(&manager.etc.join("fail2ban/jail.d/rokan.local"), None).map_err(error)?;
            }
            if previous != digest()? {
                cmd.execute(Program::Nginx, &["-t"])?;
                if running {
                    cmd.execute(Program::Systemctl, &["restart", "nginx"])?;
                    started = package == Package::Nginx;
                }
            }
            cmd.code = code;
            change?;
        }
        if matches!(package, Package::Ufw | Package::Firewalld | Package::WireGuard) {
            return Ok(());
        }
        if package == Package::Nginx && manager.stats_handle.is_some() {
            super::stats::refresh_socket(manager, &super::nginx::scan(manager)).map_err(error)?;
        }
        if action == PackageAction::Update {
            if matches!(package, Package::Fail2ban { .. }) {
                cmd.execute(Program::Systemctl, &["restart", name])?;
                started = true;
            }
            return Ok(());
        }
        let check = |action: &str, expected: &[u8]| {
            existed
                && exec::run(Program::Systemctl, &[action.as_ref(), name.as_ref()], limits.clone())
                    .is_ok_and(|out| out.status.success() && out.stdout.trim_ascii() == expected)
        };
        if !check("is-enabled", b"enabled") {
            cmd.execute(Program::Systemctl, &["enable", name])?;
        }
        enabled = true;
        if !check("is-active", b"active") {
            cmd.execute(Program::Systemctl, &["start", name])?;
        }
        started = true;

        if fresh_config && let Some(backup) = super::sites::include_if_needed(manager, limits).map_err(error)? {
            output.append(format!("nginx.conf backup: {backup}\n").as_bytes());
            notes.push(InstallNote::IncludeAdded { backup });
        }
        if let Some(cfg) = cfg {
            fail2ban::finish_install(manager, &cfg).map_err(error)?;
        }

        Ok(())
    })();
    InstallChunk::Done {
        installed,
        enabled,
        started,
        code: if result.is_err() && cmd.code == Some(0) { None } else { cmd.code },
        failure: result.err(),
        notes,
        version,
    }
}

pub(crate) fn view(op: &mut Operation<'_>) -> Reply {
    op.manager.install.view(op, |view| {
        let (data, truncated) = match view {
            View::Idle => (InstallChunk::Idle, false),
            View::State(chunk) => (chunk.clone(), false),
            View::Slow => (InstallChunk::Slow, false),
            View::Output { text, truncated } => (InstallChunk::Output { text }, truncated),
        };
        ManageReply::Data { data, truncated }.encode().unwrap_or_default()
    })
}
