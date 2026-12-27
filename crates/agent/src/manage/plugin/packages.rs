//! The plugin package step shares command spelling and failure classification with `manage::packages`.
//! It never kills a package manager on timeout, disconnect or cancel.
//! «Installed?» asks the package manager (under `LC_ALL=C`, as `exec` runs everything) and has three answers:
//! installed, missing, or cannot tell. apt: the second status letter of each `${db:Status-Abbrev}` record, `i`
//! installed (also held or selected for removal), `n` or `c` missing, each record in the documented form (desired
//! action `u`, `i`, `h`, `r` or `p`, then the status, then a space or `R`), and exit status 1 with only «no packages found»
//! missing; dnf: `rpm -q` exit 0 installed, exit 1 with only «is not installed» missing; pacman: `pacman -Q` exit 0
//! installed, exit 1 with only «was not found» missing. Anything else (a half-installed or unpacked package, a
//! truncated or empty answer, another status, any other message) cannot be told: the step fails with the query's own
//! output and changes nothing, because a package wrongly taken as missing would be recorded as added by the plugin
//! and later removed with it.
//! `added` records what happened: `adopted` is saved before the package manager runs; after it returns, failed or
//! not, the packages it was told to install are asked again and those now installed join `added`, which is saved. For
//! apt those are the ones still missing after the index update, which can take minutes: a package someone else
//! installed meanwhile is not the plugin's. A failed
//! `apt-get update` ends the step before any install command and asks nothing again: whatever appeared meanwhile was
//! not installed by the plugin. A crash
//! during the run records nothing, so those packages stay on the host when the plugin is uninstalled. Updates
//! request installation of missing packages declared by the target release and upgrade nothing.
//! For a version from an official source, what would be installed is asked first and has to be of that version. The
//! system can have a package of the same name, and gets nothing when the source has lost the version or its file is gone.
//! For dnf only our repository is asked, unless the plugin was adopted and has none.
//! apt also installs recommended packages, and one that depends on a declared package (PostgreSQL's `-jit`) would keep it
//! from being removed. So for software from an official source, those that this command brought, that a pattern in `take`
//! names and that depend on a declared package join `added`. One that was there before, or that the user installs later,
//! does not, and the removal is refused as ever.
//! `apt-get install` refuses removals and treats dotted names literally.
//! `version` leaves out the epoch and the suffix of the distribution. `matching` says of each package whether it depends
//! on one of `names`.
//! dnf skips weak dependencies: a recommended subpackage such as valkey-rdma requires the exact version of valkey,
//! so `rpm -e` would refuse to remove the declared package.
//! Removal touches only `added` packages that are installed now, and never takes anything else with it:
//! `dpkg --remove`, `rpm -e` and `pacman -R` refuse when another installed package depends on a named one (the
//! refusal is the step's failure, classified `other`, the package manager's message in the output). dpkg runs with
//! `--no-act` first, because a refused real removal still marks the package for removal in dpkg's selections (status
//! `ri`, which `apt-get dselect-upgrade` would act on); the dry run refuses the same way without that.
//! Once the agent stops, no further command that changes packages begins: `install` and `remove` answer false then.
//! What the last one did is still asked and saved.
//! «Never kills» is about the commands that change packages, and has two limits. The read-only queries (`dpkg-query`,
//! `rpm -q`, `pacman -Q` and `-Qu`) are ended after 30 s, the limit of every command `exec` runs. And when the agent
//! stops it waits for the package manager as long as systemd lets it: `TimeoutStopSec=30min` in the unit
//! (`agent_install.sh`), after which systemd kills both.

use std::ffi::OsStr;

use rokan_collect::manage::ManageError;
use rokan_collect::sites::{InstallFailure, Installer};

use super::store::Stored;
use crate::exec::{self, Program};
use crate::manage::Manager;
use crate::manage::job::Output;
use crate::manage::packages::{APT_INSTALL, Commands, parse_apt_policy};

fn apt_status(stdout: &[u8]) -> Option<bool> {
    if stdout.is_empty() || !stdout.len().is_multiple_of(3) {
        return None;
    }
    let mut installed = false;
    for record in stdout.chunks(3) {
        if !b"uihrp".contains(&record[0]) || !b" R".contains(&record[2]) {
            return None;
        }
        match record[1] {
            b'i' => installed = true,
            b'n' | b'c' => {}
            _ => return None,
        }
    }
    Some(installed)
}

pub(crate) fn installed(manager: &Manager, installer: Installer, name: &str, output: &Output) -> Result<bool, InstallFailure> {
    let (program, args, missing): (_, &[&str], _) = match installer {
        Installer::Apt => (
            Program::DpkgQuery,
            &["-W", "-f=${db:Status-Abbrev}", name],
            format!("dpkg-query: no packages found matching {name}"),
        ),
        Installer::Dnf => (Program::Rpm, &["-q", name], format!("package {name} is not installed")),
        Installer::Pacman => (Program::Pacman, &["-Q", name], format!("error: package '{name}' was not found")),
    };
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    let out = exec::run(program, &args, manager.limits.clone()).map_err(|e| {
        output.append(format!("{} {name}: {}\n", program.name(), e.word()).as_bytes());
        InstallFailure::Other
    })?;
    let only_missing = || {
        let text = [&out.stdout[..], &out.stderr[..]].concat();
        let mut lines = text.split(|&b| b == b'\n').filter(|line| !line.is_empty());
        lines.next() == Some(missing.as_bytes()) && lines.next().is_none()
    };
    let answer = match (out.truncated, out.status.code()) {
        (false, Some(0)) if installer == Installer::Apt => apt_status(&out.stdout),
        (false, Some(0)) => Some(true),
        (false, Some(1)) => only_missing().then_some(false),
        _ => None,
    };
    answer.ok_or_else(|| {
        output.append(&out.stdout);
        output.append(&out.stderr);
        output.append(format!("Cannot tell whether {name} is installed ({}).\n", out.status).as_bytes());
        InstallFailure::Other
    })
}

pub(crate) fn version(manager: &Manager, installer: Installer, name: &str, output: &Output) -> Result<Option<String>, InstallFailure> {
    if !installed(manager, installer, name, output)? {
        return Ok(None);
    }
    let (program, args): (_, &[&str]) = match installer {
        Installer::Apt => (Program::DpkgQuery, &["-W", "-f=${Version}\\n", name]),
        Installer::Dnf => (Program::Rpm, &["-q", "--qf", "%{VERSION}\\n", name]),
        Installer::Pacman => (Program::Pacman, &["-Q", name]),
    };
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    let out = exec::run(program, &args, manager.limits.clone()).ok().filter(|out| out.status.success());
    let text = out.and_then(|out| String::from_utf8(out.stdout).ok()).unwrap_or_default();
    let version = text.lines().next().and_then(|line| line.split_whitespace().last()).map(upstream);
    version.map(|version| Some(version.into())).ok_or_else(|| {
        output.append(format!("Cannot tell the version of {name}.\n").as_bytes());
        InstallFailure::Other
    })
}

pub(crate) fn signers(manager: &Manager, name: &str) -> Vec<String> {
    const FORMAT: &str = "%{RSAHEADER:pgpsig}\\n%{DSAHEADER:pgpsig}\\n%{SIGPGP:pgpsig}\\n%{SIGGPG:pgpsig}\\n";
    let args = ["-q", "--qf", FORMAT, name].map(OsStr::new);
    let out = exec::run(Program::Rpm, &args, manager.limits.clone()).ok().filter(|out| out.status.success());
    let text = out.and_then(|out| String::from_utf8(out.stdout).ok()).unwrap_or_default();
    text.lines()
        .filter_map(|line| Some(line.rsplit_once("Key ID ")?.1.trim().to_lowercase()))
        .collect()
}

fn matching(manager: &Manager, patterns: &[String], names: &[&str], output: &Output) -> Result<Vec<(String, bool)>, InstallFailure> {
    let args: Vec<&OsStr> = ["-W", "-f=${db:Status-Status}\\t${Package}\\t${Depends}\\n"]
        .into_iter()
        .chain(patterns.iter().map(String::as_str))
        .map(OsStr::new)
        .collect();
    let out = exec::run(Program::DpkgQuery, &args, manager.limits.clone()).ok();
    let text = out
        .filter(|out| !out.truncated && matches!(out.status.code(), Some(0 | 1)))
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .ok_or_else(|| {
            output.append(b"Cannot tell which packages of the source are installed.\n");
            InstallFailure::Other
        })?;
    let depends = |text: &str| {
        text.split([',', '|'])
            .filter_map(|one| one.trim().split([' ', '(', ':']).next())
            .any(|name| names.contains(&name))
    };
    let found = text.lines().filter_map(|line| line.strip_prefix("installed\t")?.split_once('\t'));
    Ok(found.map(|(name, list)| (name.into(), depends(list))).collect())
}

fn upstream(version: &str) -> &str {
    let version = version.split_once(':').map_or(version, |(_, version)| version);
    version.split(['-', '+', '~', '^']).next().unwrap_or_default()
}

pub(crate) fn fits(installed: &str, version: &str) -> bool {
    installed
        .strip_prefix(version)
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
}

fn offered(cmd: &mut Commands<'_>, installer: Installer, repo: &[&str], name: &str, version: &str) -> Result<bool, InstallFailure> {
    if installer == Installer::Apt {
        let policy = cmd.query(Program::AptCache, &["policy", name])?.unwrap_or_default();
        let candidate = parse_apt_policy(&policy).and_then(|policy| policy.available);
        return Ok(candidate.is_some_and(|candidate| fits(upstream(&candidate), version)));
    }
    let found = cmd.execute(
        Program::Dnf,
        &[&["-q", "repoquery"], repo, &["--latest-limit", "1", "--qf", "%{version}\\n", name]].concat(),
    )?;
    Ok(found.lines().any(|line| fits(upstream(line.trim()), version)))
}

fn select<'a>(manager: &Manager, installer: Installer, names: &[&'a str], present: bool, output: &Output) -> Result<Vec<&'a str>, InstallFailure> {
    let mut selected = Vec::new();
    for name in names {
        if installed(manager, installer, name, output)? == present {
            selected.push(*name);
        }
    }
    Ok(selected)
}

pub(crate) fn saved(save: &mut dyn FnMut(&Stored) -> Result<(), ManageError>, stored: &Stored, output: &Output) -> Result<(), InstallFailure> {
    save(stored).map_err(|e| {
        output.append(format!("Saving the plugin state failed: {}\n", e.word()).as_bytes());
        InstallFailure::Other
    })
}

pub(crate) fn install(
    manager: &Manager,
    installer: Installer,
    names: &[String],
    source: Option<(&str, &[String])>,
    stored: &mut Stored,
    save: &mut dyn FnMut(&Stored) -> Result<(), ManageError>,
    output: &Output,
) -> Result<bool, InstallFailure> {
    let mut cmd = Commands::new(manager, installer, output);
    if installer == Installer::Pacman {
        if manager.etc.with_file_name("var/lib/pacman/db.lck").exists() {
            output.append(b"unable to lock database\n");
            return Err(InstallFailure::Locked);
        }
        cmd.refuse_partial_upgrade()?;
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut missing = select(manager, installer, &names, false, output)?;
    stored.adopted.get_or_insert(!names.is_empty() && missing.is_empty());
    saved(save, stored, output)?;
    if missing.is_empty() {
        return Ok(true);
    }
    let (program, mut args) = match installer {
        Installer::Apt => (
            Program::AptGet,
            [&APT_INSTALL[..], &["--no-remove", "-o", "APT::Cmd::Pattern-Only=true"]].concat(),
        ),
        Installer::Dnf => (Program::Dnf, vec!["install", "-y", "--setopt=install_weak_deps=False"]),
        Installer::Pacman => (Program::Pacman, vec!["-S", "--needed", "--noconfirm"]),
    };
    if installer == Installer::Apt {
        cmd.apt_update(None)?;
        missing = select(manager, installer, &missing, false, output)?;
        if missing.is_empty() {
            return Ok(true);
        }
    }
    let mut before = Vec::new();
    if let Some((version, take)) = source {
        let id = format!("rokan-{}", stored.id);
        let repo = if stored.adopted == Some(true) { &[][..] } else { &["--repo", &id] };
        for name in &missing {
            if !offered(&mut cmd, installer, repo, name, version)? {
                output.append(format!("No package source has {name} {version}.\n").as_bytes());
                return Err(InstallFailure::Other);
            }
        }
        if installer == Installer::Apt {
            before = matching(manager, take, &names, output)?;
        }
    }
    args.extend(&missing);
    if output.cancelled() {
        return Ok(false);
    }
    let ran = cmd.execute(program, &args);
    let recorded = select(manager, installer, &missing, true, output).and_then(|now| {
        let mut now: Vec<String> = now.into_iter().map(Into::into).collect();
        if let Some((_, take)) = source.filter(|_| installer == Installer::Apt) {
            let after = matching(manager, take, &names, output)?;
            let new = |name: &String| before.iter().all(|(old, _)| old != name);
            now.extend(after.into_iter().filter(|(name, depends)| *depends && new(name)).map(|(name, _)| name));
        }
        for name in now {
            if !stored.added.contains(&name) {
                stored.added.push(name);
            }
        }
        saved(save, stored, output)
    });
    ran.and(recorded).map(|()| true)
}

pub(crate) fn remove(manager: &Manager, installer: Installer, stored: &Stored, output: &Output) -> Result<bool, InstallFailure> {
    let added: Vec<&str> = stored.added.iter().map(String::as_str).collect();
    let present = select(manager, installer, &added, true, output)?;
    if present.is_empty() {
        return Ok(true);
    }
    let mut cmd = Commands::new(manager, installer, output);
    let (program, mut args) = match installer {
        Installer::Apt => {
            cmd.execute(Program::Dpkg, &[&["--no-act", "--remove"][..], &present].concat())?;
            (Program::Dpkg, vec!["--remove"])
        }
        Installer::Dnf => (Program::Rpm, vec!["-e"]),
        Installer::Pacman => (Program::Pacman, vec!["-R", "--noconfirm"]),
    };
    args.extend(present);
    if output.cancelled() {
        return Ok(false);
    }
    cmd.execute(program, &args).map(|_| true)
}
