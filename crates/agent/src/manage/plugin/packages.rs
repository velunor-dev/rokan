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
//! `apt-get install` refuses removals and treats dotted names literally.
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
use crate::manage::packages::{APT_INSTALL, Commands};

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

fn select<'a>(manager: &Manager, installer: Installer, names: &[&'a str], present: bool, output: &Output) -> Result<Vec<&'a str>, InstallFailure> {
    let mut selected = Vec::new();
    for name in names {
        if installed(manager, installer, name, output)? == present {
            selected.push(*name);
        }
    }
    Ok(selected)
}

fn saved(save: &mut dyn FnMut(&Stored) -> Result<(), ManageError>, stored: &Stored, output: &Output) -> Result<(), InstallFailure> {
    save(stored).map_err(|e| {
        output.append(format!("Saving the plugin state failed: {}\n", e.word()).as_bytes());
        InstallFailure::Other
    })
}

pub(crate) fn install(
    manager: &Manager,
    installer: Installer,
    names: &[String],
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
        cmd.apt_update()?;
        missing = select(manager, installer, &missing, false, output)?;
        if missing.is_empty() {
            return Ok(true);
        }
    }
    args.extend(&missing);
    if output.cancelled() {
        return Ok(false);
    }
    let ran = cmd.execute(program, &args);
    let recorded = select(manager, installer, &missing, true, output).and_then(|now| {
        for name in now {
            if !stored.added.iter().any(|added| added == name) {
                stored.added.push(name.into());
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
