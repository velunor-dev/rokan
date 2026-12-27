//! The official package source of a plugin: which choices a host has (`options`), the files that name the source and
//! hold everything else away from it (`files`), and the step that adds or replaces them (`add`).
//! `options` is the only place that decides. In this order: a choice the plugin or the source does not support; a
//! version whose packages are all here, which is taken over as it is, whoever installed it; packages of another choice,
//! or another version of these; the same source in a file of others; a file of ours that this choice would not write.
//! Installation asks again with the package in hand. A plugin that is on the host
//! keeps the version it was installed with, and nothing here is asked about it again.
//! apt matches the origin of a package by host name alone, so for apt any source on the same host is the same one, over
//! http as well: a second one would fall under our preferences, and apt refuses one address with two keys.
//! On RHEL 10 the system has a `postgresql18-server` too, with other paths and services. So a package from dnf counts as
//! that of the source only when a key of the source has signed it, and `priority=1` puts the source before the system's.
//! apt needs neither: there both lie in the same places.
//! The files are made from the manifest, the key in the package and the system alone and compared byte by byte, so that
//! the old and the new package together say what an update changes. The source comes last in every list: nothing takes
//! packages before the preferences and the key are there, and it goes first when they are removed.
//! `add`, for a plugin that is new to the host, first records whether the software was all there (`adopted`), before it
//! writes anything. Another version, installed since `options` was asked, ends it. If the software was there, it writes no
//! source, now or in a retry, and what is there is not its own to remove. Otherwise it writes the files and refreshes this
//! one source. For a plugin with a current release it replaces the files that
//! still are as that release has them, or as an interrupted attempt left them, keeps and names the others, and adds
//! none to a host that has no source of ours; without a difference between the packages it asks nothing of the network.
//! `rollback` is the way back after any failure, and at the start of the agent after a crash in the step: whatever is as
//! the target has it becomes what the current release has, or is removed when there is none. So the step either ends with
//! a source that was refreshed and verified, or leaves the one from before. A later step that fails keeps the source,
//! which the state records.
//! `replace` keeps that true when another package takes the place of a failed one: its files are recognised only as
//! long as it is unpacked. A crash between the save of that state and this call makes them look like changed ones.
//! `add` answers false when the agent stops before the package manager was started. `remove` leaves the source while one of
//! its packages is on the host, whoever removes them, so that it goes on bringing updates.
//! dnf trusts an imported key until it is erased, so a key that only the old package has is erased.
//! shortcut: a source without signed metadata is not verified before a package of it is installed (dnf checks the
//! package); verify one here if a refused key has to end the task at this step for those too.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rokan_collect::manage::{ManageError, ManageReply};
use rokan_collect::plugins::{PluginFault, PluginOption, PluginOptions, PluginRefusal};
use rokan_collect::sites::{InstallFailure, Installer};
use rokan_plugin_core::manifest::{Manifest, Repository};
use rokan_plugin_core::package::MAX_MANIFEST;

use super::store::{self, Stored, StoredRelease};
use super::{packages as plugin_packages, run};
use crate::exec::Program;
use crate::manage::job::Output;
use crate::manage::nginx::pgp;
use crate::manage::packages::{self, Commands};
use crate::manage::repository::{self, RepoTarget, existing, publish};
use crate::manage::{Manager, Reply, file_error, files as disk};

pub(crate) type File = (PathBuf, Vec<u8>);

fn paths(etc: &Path, id: &str, apt: bool) -> Vec<PathBuf> {
    if apt {
        vec![
            etc.with_file_name(format!("usr/share/keyrings/rokan-{id}.asc")),
            etc.join(format!("apt/preferences.d/rokan-{id}")),
            etc.join(format!("apt/sources.list.d/rokan-{id}.list")),
        ]
    } else {
        vec![
            etc.join(format!("pki/rpm-gpg/RPM-GPG-KEY-rokan-{id}")),
            etc.join(format!("yum.repos.d/rokan-{id}.repo")),
        ]
    }
}

fn release(target: &RepoTarget) -> &str {
    match target {
        RepoTarget::Apt { codename, .. } => codename,
        RepoTarget::Dnf { major, .. } => major,
    }
}

fn target(manager: &Manager) -> Option<RepoTarget> {
    let os = crate::source::text(&manager.etc, "os-release")?;
    let target = repository::target(std::str::from_utf8(&os).ok()?, std::env::consts::ARCH)?;
    let ours = matches!(
        (packages::installer(&manager.limits)?, &target),
        (Installer::Apt, RepoTarget::Apt { .. }) | (Installer::Dnf, RepoTarget::Dnf { .. })
    );
    ours.then_some(target)
}

fn host(url: &str) -> &str {
    let authority = url.split_once("://").map_or("", |(_, rest)| rest).split('/').next().unwrap_or_default();
    authority.rsplit('@').next().unwrap_or_default().split(':').next().unwrap_or_default()
}

pub(crate) fn files(etc: &Path, id: &str, source: &Repository, key: Vec<u8>, version: &str, target: &RepoTarget) -> Vec<File> {
    let fill = |template: &str| Repository::fill(template, version, release(target));
    let take: Vec<String> = source.take.iter().map(|name| fill(name)).collect();
    let url = fill(&source.url);
    let part = |part: &Option<String>| fill(part.as_deref().unwrap_or_default());
    let contents = match target {
        RepoTarget::Apt { .. } => {
            let origin = format!("origin {}", host(&url));
            let pin = source.pin.as_ref().map_or(origin.clone(), |pin| format!("version {}", fill(pin)));
            vec![
                key,
                format!(
                    "Package: *\nPin: {origin}\nPin-Priority: 1\n\nPackage: {}\nPin: {pin}\nPin-Priority: 900\n",
                    take.join(" ")
                )
                .into_bytes(),
                format!(
                    "deb [signed-by=/usr/share/keyrings/rokan-{id}.asc] {url} {} {}\n",
                    part(&source.suite),
                    part(&source.component)
                )
                .into_bytes(),
            ]
        }
        RepoTarget::Dnf { .. } => vec![
            key,
            format!(
                "[rokan-{id}]\nname=rokan-{id}\nbaseurl={url}\nenabled=1\npriority=1\ngpgcheck=1\nrepo_gpgcheck={}\n\
                 gpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-rokan-{id}\nmodule_hotfixes=true\nincludepkgs={}\n",
                u8::from(source.signed_metadata),
                take.join(",")
            )
            .into_bytes(),
        ],
    };
    paths(etc, id, matches!(target, RepoTarget::Apt { .. })).into_iter().zip(contents).collect()
}

fn of(manager: &Manager, id: &str, r: &StoredRelease) -> Result<Vec<File>, String> {
    let Some(version) = &r.source_version else { return Ok(Vec::new()) };
    let loaded = store::release(&manager.plugins, id, r)?;
    let source = run::package_manager(manager).and_then(|name| loaded.manifest.repository(name));
    let (source, target) = source.zip(target(manager)).ok_or("this package has no source for this system")?;
    let key = fs::read(loaded.dir.join(&source.key)).map_err(|e| format!("{}: {e}", source.key))?;
    Ok(files(&manager.etc, id, source, key, version, &target))
}

fn has(path: &Path, bytes: &[u8]) -> io::Result<Option<bool>> {
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        meta => meta?,
    };
    Ok(Some(meta.is_file() && meta.len() == bytes.len() as u64 && fs::read(path)? == bytes))
}

fn delete(path: &Path) -> io::Result<()> {
    disk::under_parent(path, |p| {
        fs::remove_file(p)?;
        disk::sync_parent(p)
    })
}

fn turn(from: &[File], to: &[File]) -> Result<(), String> {
    for ((path, old), (_, new)) in from.iter().zip(to).filter(|(old, new)| old != new) {
        has(path, old)
            .and_then(|same| {
                if same == Some(true) {
                    disk::write_mode(path, new, 0o644, None)
                } else {
                    Ok(())
                }
            })
            .map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    }
    Ok(())
}

pub(crate) fn take(manager: &Manager, m: &Manifest, version: &str) -> Vec<String> {
    let source = run::package_manager(manager).and_then(|name| m.repository(name)).zip(target(manager));
    source.map_or(Vec::new(), |(source, target)| {
        source.take.iter().map(|name| Repository::fill(name, version, release(&target))).collect()
    })
}

struct Present {
    name: String,
    version: String,
    signed: bool,
}

impl Present {
    fn is(&self, version: &str) -> bool {
        self.signed && plugin_packages::fits(&self.version, version)
    }
}

fn present(manager: &Manager, installer: Installer, name: &str, key: &[u8], output: &Output) -> Result<Option<Present>, InstallFailure> {
    let Some(version) = plugin_packages::version(manager, installer, name, output)? else {
        return Ok(None);
    };
    let signed = installer != Installer::Dnf || {
        let known = std::str::from_utf8(key).ok().and_then(|text| pgp::key_ids(text).ok()).unwrap_or_default();
        plugin_packages::signers(manager, name).iter().any(|id| known.contains(id))
    };
    let name = name.into();
    Ok(Some(Present { name, version, signed }))
}

pub(crate) fn options(manager: &Manager, m: &Manifest, key: &[u8]) -> Result<Vec<PluginOption>, ManageError> {
    let mut choices = vec![None];
    choices.extend(m.source_versions().into_iter().map(Some));
    let answer = |judge: &dyn Fn(Option<&str>) -> io::Result<Option<PluginRefusal>>| {
        let options = choices.iter().map(|choice| {
            Ok(PluginOption {
                source_version: choice.map(Into::into),
                refusal: judge(*choice)?,
            })
        });
        options.collect::<io::Result<Vec<_>>>().map_err(file_error)
    };
    if let Some(reason) = store::unsupported(manager, m) {
        return answer(&|_| Ok(Some(PluginRefusal::Unsupported { reason: reason.clone() })));
    }
    let (Some(name), Some(installer)) = (run::package_manager(manager), packages::installer(&manager.limits)) else {
        return Err(ManageError::UNAVAILABLE);
    };
    let etc = &manager.etc;
    let source = m.repository(name).zip(target(manager));
    let mut here: Vec<Present> = Vec::new();
    if !m.sources.is_empty() {
        let mut asked = Vec::new();
        let output = Output::default();
        for package in choices.iter().flat_map(|choice| m.install_packages(name, *choice)) {
            if asked.contains(&package) {
                continue;
            }
            let found = present(manager, installer, &package, key, &output);
            here.extend(found.map_err(|_| ManageError::Failed { message: output.since(0) })?);
            asked.push(package);
        }
    }
    let ours = paths(etc, &m.id, installer == Installer::Apt);
    let list = ours.last().filter(|_| installer != Installer::Pacman);
    let shown = |path: &Path| path.display().to_string();
    answer(&|choice| {
        let offer = match choice {
            None => None,
            Some(version) => match &source {
                Some((s, target)) if s.releases.get(release(target)).is_some_and(|all| all.iter().any(|v| v == version)) => Some((*s, target, version)),
                _ => return Ok(Some(PluginRefusal::Release)),
            },
        };
        let own = m.install_packages(name, choice);
        let right = |p: &Present| own.contains(&p.name) && choice.is_none_or(|version| p.is(version));
        let complete = !own.is_empty() && own.iter().all(|package| here.iter().any(|p| p.name == *package && right(p)));
        if !complete && let Some(other) = here.iter().find(|p| !right(p)) {
            return Ok(Some(PluginRefusal::Installed {
                name: other.name.clone(),
                version: other.version.clone(),
            }));
        }
        let Some((s, target, version)) = offer else {
            let kept = list.filter(|path| path.symlink_metadata().is_ok());
            return Ok(kept.map(|path| PluginRefusal::Kept { path: shown(path) }));
        };
        if complete {
            return Ok(None);
        }
        let url = Repository::fill(&s.url, version, release(target));
        let found = match target {
            RepoTarget::Apt { .. } => existing(etc, true, list.map(PathBuf::as_path), |other| host(other).eq_ignore_ascii_case(host(&url))),
            RepoTarget::Dnf { major, arch } => {
                let plain = |url: &str| {
                    let url = url.replace("$releasever", major).replace("$basearch", arch);
                    url.split_once("://").map(|(_, rest)| rest.trim_end_matches('/').to_ascii_lowercase())
                };
                existing(etc, false, list.map(PathBuf::as_path), |other| {
                    plain(other).is_some_and(|other| Some(other) == plain(&url))
                })
            }
        };
        if let Some(path) = found? {
            return Ok(Some(PluginRefusal::Repository { path: shown(&path) }));
        }
        for (path, bytes) in &files(etc, &m.id, s, key.to_vec(), version, target) {
            if has(path, bytes)? == Some(false) {
                return Ok(Some(PluginRefusal::Kept { path: shown(path) }));
            }
        }
        Ok(None)
    })
}

pub(crate) fn check(manager: &Manager, manifest: &str, keys: &BTreeMap<String, String>) -> Reply {
    let package = |message: String| ManageError::Plugin {
        fault: PluginFault::Package { message },
    };
    if manifest.len() > MAX_MANIFEST {
        return Err(package("plugin.json is too large".into()));
    }
    let m = Manifest::from_json(manifest.as_bytes()).map_err(package)?;
    let errors = m.validate();
    if !errors.is_empty() {
        return Err(package(errors.join("; ")));
    }
    store::for_hosts(&m).map_err(|fault| ManageError::Plugin { fault })?;
    let source = run::package_manager(manager).and_then(|name| m.repository(name));
    let key = match source {
        Some(source) => keys.get(&source.key).ok_or_else(|| package(format!("{}: the key is missing", source.key)))?,
        None => "",
    };
    ManageReply::Data {
        data: PluginOptions {
            options: options(manager, &m, key.as_bytes())?,
        },
        truncated: false,
    }
    .encode()
}

fn refresh(manager: &Manager, installer: Installer, s: &Stored, new: &[File], output: &Output) -> Result<(), InstallFailure> {
    let mut cmd = Commands::new(manager, installer, output);
    let Some((list, _)) = new.last() else { return Ok(()) };
    if installer == Installer::Apt {
        return cmd.apt_update(Some(list));
    }
    cmd.execute(Program::Dnf, &["-y", "makecache", "--refresh", "--repo", &format!("rokan-{}", s.id)])
        .map(drop)
}

fn forget(manager: &Manager, old: &[u8], new: &[u8], output: &Output) -> Result<(), InstallFailure> {
    let keys = |armored: &[u8]| std::str::from_utf8(armored).ok().and_then(|text| pgp::fingerprints(text).ok());
    let (Some(old), Some(new)) = (keys(old), keys(new)) else {
        output.append(b"Cannot read the keys of the package source; the keys rpm has imported stay.\n");
        return Ok(());
    };
    for key in old.iter().filter(|key| !new.contains(key)) {
        let name = format!("gpg-pubkey-{}", hex::encode(&key[16..]));
        if plugin_packages::installed(manager, Installer::Dnf, &name, output)? {
            Commands::new(manager, Installer::Dnf, output).execute(Program::Rpm, &["-e", "--allmatches", &name])?;
            output.append(format!("Removed the replaced key {name}.\n").as_bytes());
        }
    }
    Ok(())
}

pub(crate) fn add(
    manager: &Manager,
    stored: &mut Stored,
    save: &mut dyn FnMut(&Stored) -> Result<(), ManageError>,
    output: &Output,
) -> Result<bool, InstallFailure> {
    let fail = |message: String| {
        output.append(format!("{message}\n").as_bytes());
        InstallFailure::Other
    };
    let Some(target) = stored.target.clone() else { return Ok(true) };
    let new = of(manager, &stored.id, &target).map_err(fail)?;
    let installer = packages::installer(&manager.limits).ok_or(InstallFailure::Other)?;
    let mut old = Vec::new();
    if let Some(current) = &stored.current {
        old = of(manager, &stored.id, current).map_err(fail)?;
        let there = new.last().map_or(Ok(None), |(path, bytes)| has(path, bytes)).map_err(|e| fail(e.to_string()))?;
        if old == new || there.is_none() {
            return Ok(true);
        }
    } else {
        if stored.added.is_empty() {
            let manifest = store::release(&manager.plugins, &stored.id, &target).map_err(fail)?.manifest;
            let name = run::package_manager(manager).unwrap_or_default();
            let version = target.source_version.as_deref();
            let key = new.first().map_or(&[][..], |(_, key)| key);
            let mut complete = true;
            for package in manifest.install_packages(name, version) {
                let found = present(manager, installer, &package, key, output)?;
                if let Some(other) = found.as_ref().filter(|found| !version.is_some_and(|version| found.is(version))) {
                    return Err(fail(format!("{} {} is installed, not the chosen version.", other.name, other.version)));
                }
                complete &= found.is_some();
            }
            stored.adopted = Some(complete);
            plugin_packages::saved(save, stored, output)?;
        }
        if stored.adopted == Some(true) {
            output.append(b"The software is already installed. The package source is not added.\n");
            return Ok(true);
        }
    }
    let ran = (|| {
        if stored.current.is_some() {
            turn(&old, &new).map_err(fail)?;
            let mut ours = false;
            for ((path, bytes), _) in new.iter().zip(&old).filter(|(new, old)| new != old) {
                if has(path, bytes).map_err(|e| fail(e.to_string()))? == Some(true) {
                    ours = true;
                } else {
                    output.append(format!("{} was changed on this host and stays as it is.\n", path.display()).as_bytes());
                }
            }
            if !ours {
                return Ok(true);
            }
        } else {
            publish(&new, output)?;
        }
        if output.cancelled() {
            return Ok(false);
        }
        refresh(manager, installer, stored, &new, output)?;
        if installer == Installer::Dnf
            && let (Some((_, old)), Some((_, new))) = (old.first(), new.first())
        {
            forget(manager, old, new, output)?;
        }
        Ok(true)
    })();
    if ran != Ok(true) {
        rollback(manager, stored, &mut |line| output.append(format!("{line}\n").as_bytes()));
    }
    ran
}

pub(crate) fn rollback(manager: &Manager, s: &Stored, log: &mut dyn FnMut(String)) {
    let Some(target) = &s.target else { return };
    let current = s.current.as_ref().map(|current| of(manager, &s.id, current)).transpose();
    let (new, old) = match of(manager, &s.id, target).and_then(|new| Ok((new, current?))) {
        Ok(files) => files,
        Err(e) => return log(format!("Cannot tell what the package source was: {e}")),
    };
    if let Some(old) = old {
        if let Err(e) = turn(&new, &old) {
            log(e);
        }
    } else if s.adopted == Some(false) {
        for (path, bytes) in new.iter().rev() {
            if let Err(e) = has(path, bytes).and_then(|same| if same == Some(true) { delete(path) } else { Ok(()) }) {
                log(format!("Cannot remove {}: {e}", path.display()));
            }
        }
    }
}

pub(crate) fn replace(manager: &Manager, s: &Stored, replaced: &StoredRelease, log: &mut dyn FnMut(String)) {
    let Some(next) = s.current.as_ref().or(s.target.as_ref()) else { return };
    let turned = of(manager, &s.id, replaced).and_then(|old| turn(&old, &of(manager, &s.id, next)?));
    if let Err(e) = turned {
        log(format!("The package source of {} stays: {e}", replaced.version));
    }
}

pub(crate) fn remove(manager: &Manager, id: &str, r: &StoredRelease, output: &Output) -> Result<(), String> {
    let (Some(version), Some(installer), Some(name)) = (&r.source_version, packages::installer(&manager.limits), run::package_manager(manager)) else {
        return Ok(());
    };
    let manifest = store::release(&manager.plugins, id, r)?.manifest;
    let packages = manifest.install_packages(name, Some(version));
    if packages
        .iter()
        .any(|package| plugin_packages::installed(manager, installer, package, output) != Ok(false))
    {
        output.append(b"The package source stays with the software it brought.\n");
        return Ok(());
    }
    for path in paths(&manager.etc, id, installer == Installer::Apt).iter().rev() {
        match delete(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(format!("{}: {e}", path.display())),
            _ => {}
        }
    }
    Ok(())
}
