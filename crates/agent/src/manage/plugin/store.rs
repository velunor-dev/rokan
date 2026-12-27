//! `root/<id>/<version>-<the package SHA-256>/` holds one unpacked package, named
//! by its content (the whole hash: a shorter prefix can be made to collide), and `root/<id>/.new-<that name>/` is its
//! staging directory; `data/<id>/` holds
//! `state.json`, `output` (the last task's output) and `data/` (the plugin's own data); `data/.incoming` is the upload
//! copy (a leading dot, so that no plugin id can name it). `current` and `target` each name their own directory, even
//! for a same-version reinstall, so admitting another package never touches the files of a release the state names.
//! The current version is only what `state.json` says; it changes only by atomic write. It records a release without
//! its manifest, which is read from the directory, and `adopted` only once the first package step has run.
//! Names come from a package the vendored reader accepted or from disk (directory names and `state.json`, which root
//! can edit). A path is built only from values that pass the core's rules (`manifest::plugin_id`,
//! `manifest::version`) and 64 lower-case hex digits, so none holds `/` or starts with `.`.
//! `check` holds the rules of a stored state, on `load` and on `save` alike: format 1; id, versions and `added` names
//! by the core's rules; SHA-256 values 64 lower-case hex; `files` keys only `server.js` and `ui.js`; installing states
//! have a target, updating states a current and a target, installed a current and no target, uninstalling states the
//! uninstall options and a release; every «…ing» and «…failed» state has a step, a «…failed» one a failure at that
//! step, others none, and that step is one of the state's task (install, update or uninstall) and not one its
//! uninstall options leave out, and not `Repository` without a `source_version`; a release that has `server.js` was
//! confirmed (`scripts_ok`); `damaged` is never stored. `save` also refuses what `load` would (over 1 MiB)
//! and cuts failure messages to 2048 bytes first.
//! `load` is the one way to obtain a registration: the state passes `check` and every release it names has its
//! checked directory and a valid manifest of that id and version. A registration that fails is damaged everywhere:
//! listed as `damaged` with a one-line reason of at most 200 bytes, refused by admission and by every request but a
//! forced uninstall, and left alone by `recover`.
//! An «…ing» state on disk without a task (the end of its task could not be saved) is what `recover` would find after a
//! crash, and is treated alike: `take`, how a request that holds the plugin loads it, makes it «…failed», interrupted.
//! `list` shows it the same way and writes nothing. Whether a task works on the plugin is asked of the job slot, not
//! of the plugin's hold, which a query or another request may have; without one the state is read again while no task
//! can begin, so a task that has just begun or ended is not mistaken for an orphan.
//! Admission is two calls, so that the caller can hold the plugin once the package names it: `receive` copies the
//! upload, opened as `upgrade::source` opens an agent upgrade, into `.incoming` (exclusive creation, so one admission
//! at a time; a copy older than 600 s is reclaimed as `rokan-agent.new` is), reads only the copy and removes it;
//! `register` checks the package against the host and the registration, unpacks it and returns the state to save. A
//! refused package leaves nothing behind. A package the registration already names is unpacked again only when its
//! directory is not `intact` (the same paths, bytes, modes and owner), so what runs is what was sent and confirmed: the
//! fresh directory and the changed one swap names in one step, and the changed one is what the task (`settle`) or
//! `recover` then finds under the staging name. A directory of its name that nothing names is an orphan and is
//! replaced. The package is unpacked into its staging directory (directories by `mkdir`, files by exclusive creation
//! without following links, modes exactly 0755, 0644 or 0755, owner the agent: root) and renamed to its final name. The
//! caller saves the state and starts the task; until the task runs, `Change::undo` puts back what there was: the
//! previous state is written back (or the new one removed) first, and only then is what this admission created removed,
//! so a committed state never names a missing directory. That is also why a replaced target is deleted by the task
//! (`settle`), not here. A failed save can have replaced the file or not: `undo` writes only if it has.
//! shortcut: a file system that cannot swap two names (`RENAME_EXCHANGE`) refuses to repair a changed release; the
//! plugin then has to be uninstalled first. Move the changed one aside in two steps if such hosts turn up.
//! shortcut: a file system mounted inside a release directory is not noticed, and `delete` would empty it; check for
//! mounts once something in the plugin system creates one.
//! `delete` is the only recursive deletion: it checks the directory and every level above it first. A release directory
//! is deleted only after renaming it to its staging name: a final name always holds a complete package, and an
//! interrupted deletion leaves a staging directory; one that fails the check stops whatever wanted it gone. The check
//! wants the directory and every level above it owned by root, not writable by group or others and no link. Every
//! script is loaded from a directory that passed it (`release_dir`) and runs in the plugin's data directory. `prune`
//! logs and keeps a directory that fails.
//! `recover` first puts back the package source that a task was changing when the agent ended (`source::rollback`).
//! It is idempotent and safe to interrupt at any point: it changes a state only from «…ing» to «…failed», one
//! atomic write that keeps `current` and `target`, so the directories each state names are the same before, during
//! and after a run; it deletes only staging directories and release directories that the state does not name, each
//! checked before it is deleted, and only beside a registration that passes the check. It does nothing unless the
//! data directory's chain checks, and deletes nothing for an id without a registration: a data directory that failed
//! to mount looks exactly like one without states. Each deletion is a removal of something nothing refers to, so a
//! run cut short leaves only more of the same for the next one, and a second run finds nothing to do. `recover` also
//! removes a leftover upload copy, as no admission runs yet when the agent starts. An orphan left by a crash before a
//! plugin's first state write stays until that id is registered again. `unregister` deletes the data (only if asked)
//! and the kept output while the state still names the plugin, then `state.json`, then the releases. Removing the state
//! is the commit: a failure after it is logged and leaves only directories that nothing names.
//! One directory entry that cannot be read is logged and skipped; it fails neither `list` nor `recover`.
//! `list` never waits for a plugin: it reads a state and then the directories it names, and a task can switch
//! releases and delete the old directory in between, so an entry that fails is read once more before it is shown as
//! damaged. Failed states carry the kept output, unless the reply would then exceed `REPLY_LIMIT`: then none does.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rokan_collect::manage::{ManageError, ManageReply};
use rokan_collect::plugins::{
    InstalledPlugin, PluginCause, PluginFailure, PluginFault, PluginOption, PluginRefusal, PluginRelease, PluginSource, PluginState, PluginStep,
    PluginUnsupported, UninstallOptions,
};
use rokan_plugin_core::manifest::{self, Manifest};
use rokan_plugin_core::package::{self, Package};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Plugins, run, source};
use crate::access::Caller;
use crate::exec::{self, Program};
use crate::manage::job::KEEP as MAX_OUTPUT;
use crate::manage::{Manager, file_error, files};

const FORMAT: u32 = 1;
const INCOMING: &str = ".incoming";
const STAGING: &str = ".new-";
const STALE: Duration = Duration::from_secs(600);
const MAX_STATE: usize = 1 << 20;
const MAX_MESSAGE: usize = 2048;
const MAX_REASON: usize = 200;
const SCRIPTS: [&str; 2] = ["server.js", "ui.js"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredRelease {
    pub version: String,
    pub source: PluginSource,
    pub sha256: String,
    pub files: BTreeMap<String, String>,
    pub scripts_ok: bool,
    #[serde(default)]
    pub source_version: Option<String>,
}

impl StoredRelease {
    pub(crate) fn runs_scripts(&self) -> bool {
        self.scripts_ok && self.files.contains_key("server.js")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stored {
    pub format: u32,
    pub id: String,
    pub current: Option<StoredRelease>,
    pub target: Option<StoredRelease>,
    pub state: PluginState,
    pub step: Option<PluginStep>,
    pub failure: Option<PluginFailure>,
    pub adopted: Option<bool>,
    pub added: Vec<String>,
    pub uninstall: Option<UninstallOptions>,
}

pub(crate) struct Release {
    pub scripts: bool,
    pub source_version: Option<String>,
    pub dir: PathBuf,
    pub text: String,
    pub manifest: Manifest,
}

pub(crate) struct Registration {
    pub stored: Stored,
    pub current: Option<Release>,
    pub target: Option<Release>,
}

pub(crate) struct Admitted {
    pub stored: Stored,
    pub update: bool,
    pub change: Change,
}

pub(crate) struct Change {
    id: String,
    previous: Option<Stored>,
    unpacked: Option<String>,
    repaired: Option<String>,
    fresh_base: bool,
    fresh_data: bool,
}

impl Change {
    pub(crate) fn of(previous: &Stored) -> Self {
        Self {
            id: previous.id.clone(),
            previous: Some(previous.clone()),
            unpacked: None,
            repaired: None,
            fresh_base: false,
            fresh_data: false,
        }
    }

    pub(crate) fn replaced(&self, next: &Stored) -> Option<StoredRelease> {
        let target = self.previous.as_ref()?.target.clone()?;
        (next.target.as_ref() != Some(&target)).then_some(target)
    }

    pub(crate) fn undo(&self, p: &Plugins) {
        let (base, data) = (p.root.join(&self.id), p.data.join(&self.id));
        let undone = match &self.previous {
            Some(previous) if state(p, &self.id).is_ok_and(|s| s.as_ref() == Some(previous)) => Ok(()),
            Some(previous) => save(p, previous).map_err(reason),
            None => missing(fs::remove_file(data.join("state.json"))).map_err(|e| e.to_string()),
        }
        .and_then(|()| {
            (|| {
                if let Some(name) = &self.unpacked {
                    discard(&base, name)?;
                }
                if let Some(name) = &self.repaired {
                    let staging = base.join(format!("{STAGING}{name}"));
                    files::exchange(&staging, &base.join(name))?;
                    delete(&staging)?;
                }
                if self.fresh_data {
                    delete(&data)?;
                }
                if self.fresh_base {
                    fs::remove_dir(&base)?;
                }
                Ok::<_, io::Error>(())
            })()
            .map_err(|e| e.to_string())
        });
        if let Err(e) = undone {
            crate::log(format_args!("rokan-agent: plugin {}: undoing the request: {e}", self.id));
        }
    }
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn dir_name(version: &str, sha256: &str) -> Option<String> {
    (manifest::version(version) && hex(sha256, 64)).then(|| format!("{version}-{sha256}"))
}

fn is_release(name: &str) -> bool {
    name.rsplit_once('-')
        .is_some_and(|(version, sha256)| manifest::version(version) && hex(sha256, 64))
}

fn named(s: &Stored) -> Vec<String> {
    [&s.current, &s.target]
        .into_iter()
        .flatten()
        .filter_map(|r| dir_name(&r.version, &r.sha256))
        .collect()
}

fn read(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    let mut bytes = Vec::new();
    if !file.metadata()?.is_file() || file.take(max as u64 + 1).read_to_end(&mut bytes)? > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("not a regular file of at most {max} bytes")));
    }
    Ok(bytes)
}

fn open_dir(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_NOCTTY)
        .open(path)
}

fn missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn delete(dir: &Path) -> io::Result<()> {
    missing(files::walk(dir, None).and_then(|_| fs::remove_dir_all(dir)))
}

pub(crate) fn reason(e: ManageError) -> String {
    match e {
        ManageError::Failed { message } => message,
        e => e.word().into(),
    }
}

fn exists(path: &Path) -> Result<bool, ManageError> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(file_error(e)),
    }
}

fn dirs(dir: &Path) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut names = Vec::new();
    for entry in entries {
        #[cfg(test)]
        let entry = entry.and_then(|e| match e.file_name().to_string_lossy().ends_with(".fail-entry") {
            true => Err(io::Error::from_raw_os_error(libc::EIO)),
            false => Ok(e),
        });
        match entry.and_then(|e| Ok((e.file_type()?.is_dir(), e.file_name()))) {
            Ok((true, name)) => match name.into_string() {
                Ok(name) => names.push(name),
                Err(name) => crate::log(format_args!("rokan-agent: plugins: skipped {}: not UTF-8", dir.join(name).display())),
            },
            Ok((false, _)) => {}
            Err(e) => crate::log(format_args!("rokan-agent: plugins: skipped an entry of {}: {e}", dir.display())),
        }
    }
    names.sort();
    Ok(names)
}

fn ids(dir: &Path) -> io::Result<Vec<String>> {
    let mut ids = dirs(dir)?;
    ids.retain(|id| {
        manifest::plugin_id(id) || {
            crate::log(format_args!("rokan-agent: plugins: skipped {}: not a plugin id", dir.join(id).display()));
            false
        }
    });
    Ok(ids)
}

fn too_long(cause: &PluginCause) -> bool {
    matches!(cause, PluginCause::Script { message, .. } | PluginCause::Service { message, .. } | PluginCause::System { message } if message.len() > MAX_MESSAGE)
}

fn check(s: &Stored) -> Result<(), &'static str> {
    use PluginState::*;
    if s.format != FORMAT {
        return Err("unknown format");
    }
    if !manifest::plugin_id(&s.id) {
        return Err("not a plugin id");
    }
    let release = |r: &StoredRelease| {
        dir_name(&r.version, &r.sha256).is_some()
            && r.files.iter().all(|(name, sha)| SCRIPTS.contains(&name.as_str()) && hex(sha, 64))
            && (r.scripts_ok || !r.files.contains_key("server.js"))
            && r.source_version
                .as_ref()
                .is_none_or(|v| (1..=16).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
    };
    if ![&s.current, &s.target].into_iter().flatten().all(release) {
        return Err("a release is not valid");
    }
    if !s.added.iter().all(|name| manifest::package(name)) {
        return Err("a package name is not valid");
    }
    if s.failure.as_ref().is_some_and(|f| too_long(&f.cause)) {
        return Err("the failure message is too long");
    }
    let releases = match s.state {
        Installing | InstallFailed => s.target.is_some(),
        Updating | UpdateFailed => s.current.is_some() && s.target.is_some(),
        Installed => s.current.is_some() && s.target.is_none(),
        Uninstalling | UninstallFailed => s.current.is_some() || s.target.is_some(),
        Damaged => return Err("damaged is not a stored state"),
    };
    let failed = matches!(s.state, InstallFailed | UpdateFailed | UninstallFailed);
    let fits = releases
        && s.uninstall.is_some() == matches!(s.state, Uninstalling | UninstallFailed)
        && s.step.is_some() == (failed || matches!(s.state, Installing | Updating | Uninstalling))
        && match &s.failure {
            None => !failed,
            Some(f) => failed && Some(f.step) == s.step,
        };
    if !fits {
        return Err("the fields do not fit the state");
    }
    if s.step.is_some_and(|step| !super::task::steps(s.state).contains(&step)) {
        return Err("the step does not fit the state");
    }
    if s.step == Some(PluginStep::Repository) && s.target.as_ref().is_none_or(|r| r.source_version.is_none()) {
        return Err("the step does not fit the release");
    }
    if s.uninstall
        .is_some_and(|o| s.step == Some(PluginStep::StopServices) && !o.stop_services || s.step == Some(PluginStep::RemovePackages) && !o.remove_packages)
    {
        return Err("the step contradicts the uninstall options");
    }
    Ok(())
}

fn state(p: &Plugins, id: &str) -> Result<Option<Stored>, String> {
    let dir = p.data.join(id);
    match files::walk(&dir, None) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("data directory: {e}")),
        Ok(_) => {}
    }
    let bytes = match read(&dir.join("state.json"), MAX_STATE) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        bytes => bytes.map_err(|e| format!("state.json: {e}"))?,
    };
    let stored: Stored = serde_json::from_slice(&bytes).map_err(|e| format!("state.json: {e}"))?;
    if stored.id != id {
        return Err("state.json: it names another plugin".into());
    }
    check(&stored).map_err(|reason| format!("state.json: {reason}"))?;
    Ok(Some(stored))
}

fn registration(p: &Plugins, id: &str) -> Result<Option<Registration>, String> {
    let Some(stored) = state(p, id)? else { return Ok(None) };
    let check = |r: &Option<StoredRelease>| r.as_ref().map(|r| release(p, id, r)).transpose();
    Ok(Some(Registration {
        current: check(&stored.current)?,
        target: check(&stored.target)?,
        stored,
    }))
}

pub(crate) fn load(p: &Plugins, id: &str) -> Result<Option<Registration>, ManageError> {
    if !manifest::plugin_id(id) {
        return Err(ManageError::Invalid);
    }
    registration(p, id).map_err(|_| {
        fault(PluginFault::State {
            state: Some(PluginState::Damaged),
        })
    })
}

pub(crate) fn take(p: &Plugins, id: &str) -> Result<Option<Registration>, ManageError> {
    let mut registration = load(p, id)?;
    if let Some(s) = registration.as_mut().map(|r| &mut r.stored)
        && interrupt(s)
        && let Err(e) = save(p, s)
    {
        crate::log(format_args!("rokan-agent: plugin {id}: saving the interrupted state: {}", reason(e)));
    }
    Ok(registration)
}

pub(crate) fn on_disk(p: &Plugins, id: &str) -> Option<PluginState> {
    registration(p, id).map_or(Some(PluginState::Damaged), |r| r.map(|r| r.stored.state))
}

fn one_line(text: &str) -> String {
    let mut line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if line.len() > MAX_REASON {
        line.truncate(line.floor_char_boundary(MAX_REASON - '…'.len_utf8()));
        line.push('…');
    }
    line
}

pub(crate) fn cut(failure: &mut PluginFailure) {
    if let PluginCause::Script { message, .. } | PluginCause::Service { message, .. } | PluginCause::System { message } = &mut failure.cause {
        cut_message(message);
    }
}

pub(crate) fn cut_message(message: &mut String) {
    if message.len() > MAX_MESSAGE {
        message.truncate(message.floor_char_boundary(MAX_MESSAGE - '…'.len_utf8()));
        message.push('…');
    }
}

pub(crate) fn save(p: &Plugins, s: &Stored) -> Result<(), ManageError> {
    let mut s = s.clone();
    if let Some(failure) = &mut s.failure {
        cut(failure);
    }
    let json = serde_json::to_vec(&s).map_err(|_| ManageError::Invalid)?;
    if let Err(reason) = check(&s).and_then(|()| (json.len() <= MAX_STATE).then_some(()).ok_or("larger than 1 MiB")) {
        return Err(ManageError::Failed {
            message: format!("the plugin state is not valid: {reason}"),
        });
    }
    let dir = p.data.join(&s.id);
    files::walk(&dir, Some(0o700)).map_err(file_error)?;
    files::atomic_write(&dir.join("state.json"), &json, None).map_err(file_error)
}

pub(crate) fn release_dir(p: &Plugins, id: &str, r: &StoredRelease) -> Result<PathBuf, ManageError> {
    let name = dir_name(&r.version, &r.sha256)
        .filter(|_| manifest::plugin_id(id))
        .ok_or(ManageError::Invalid)?;
    let dir = p.root.join(id).join(name);
    files::walk(&dir, None).map_err(file_error)?;
    Ok(dir)
}

pub(crate) fn release(p: &Plugins, id: &str, r: &StoredRelease) -> Result<Release, String> {
    let dir = release_dir(p, id, r).map_err(|e| format!("{}: package directory: {}", r.version, reason(e)))?;
    let bytes = read(&dir.join("plugin.json"), package::MAX_MANIFEST).map_err(|e| format!("{}: plugin.json: {e}", r.version))?;
    let damaged = || format!("{}: plugin.json is damaged", r.version);
    let manifest = Manifest::from_json(&bytes)
        .ok()
        .filter(|m| m.validate().is_empty() && m.id == id && m.version == r.version)
        .ok_or_else(damaged)?;
    let text = String::from_utf8(bytes).map_err(|_| damaged())?;
    Ok(Release {
        scripts: r.runs_scripts(),
        source_version: r.source_version.clone(),
        dir,
        text,
        manifest,
    })
}

fn entry(p: &Plugins, id: &str) -> Result<Option<InstalledPlugin>, String> {
    let mut found = registration(p, id)?;
    if found.as_ref().is_some_and(|r| interrupt(&mut r.stored.clone())) {
        p.job.with_subject(|subject| {
            if !subject.is_some_and(|s| s.lifecycle && s.id == id) {
                found = registration(p, id)?;
                found.as_mut().map(|r| interrupt(&mut r.stored));
            }
            Ok::<_, String>(())
        })?;
    }
    let Some(Registration { stored: s, current, target }) = found else {
        return Ok(None);
    };
    let shown = |r: &Option<StoredRelease>, loaded: Option<Release>| {
        r.as_ref().zip(loaded).map(|(r, loaded)| PluginRelease {
            version: r.version.clone(),
            source: r.source,
            sha256: r.sha256.clone(),
            manifest: loaded.text,
            files: r.files.clone(),
            scripts_ok: r.scripts_ok,
            source_version: r.source_version.clone(),
        })
    };
    let failed = matches!(s.state, PluginState::InstallFailed | PluginState::UpdateFailed | PluginState::UninstallFailed);
    let output = failed
        .then(|| read(&p.data.join(id).join("output"), MAX_OUTPUT).ok())
        .flatten()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    Ok(Some(InstalledPlugin {
        current: shown(&s.current, current),
        target: shown(&s.target, target),
        id: s.id,
        state: s.state,
        step: s.step,
        failure: s.failure,
        adopted: s.adopted.unwrap_or(false),
        added: s.added,
        uninstall: s.uninstall,
        output,
    }))
}

pub(crate) fn list(p: &Plugins) -> Result<Vec<InstalledPlugin>, ManageError> {
    let mut list = Vec::new();
    for id in ids(&p.data).map_err(file_error)? {
        match entry(p, &id).or_else(|_| entry(p, &id)) {
            Ok(None) => {}
            Ok(Some(plugin)) => list.push(plugin),
            Err(reason) => list.push(InstalledPlugin {
                id,
                current: None,
                target: None,
                state: PluginState::Damaged,
                step: None,
                failure: None,
                adopted: false,
                added: Vec::new(),
                uninstall: None,
                output: Some(one_line(&reason)),
            }),
        }
    }
    if (ManageReply::Data { data: &list, truncated: false }).encode().is_err() {
        list.iter_mut()
            .filter(|plugin| plugin.state != PluginState::Damaged)
            .for_each(|plugin| plugin.output = None);
    }
    Ok(list)
}

fn fault(fault: PluginFault) -> ManageError {
    ManageError::Plugin { fault }
}

pub(crate) fn for_hosts(m: &Manifest) -> Result<(), PluginFault> {
    if m.is_local() {
        return Err(PluginFault::Package {
            message: "this plugin runs on the user's computer and cannot be installed on a host".into(),
        });
    }
    Ok(())
}

pub(crate) fn unsupported(manager: &Manager, m: &Manifest) -> Option<PluginUnsupported> {
    if rokan_collect::version(&m.agent) > rokan_collect::version(crate::VERSION) {
        return Some(PluginUnsupported::AgentVersion { needs: m.agent.clone() });
    }
    if !Program::Systemctl.installed(&manager.limits) {
        return Some(PluginUnsupported::Systemd);
    }
    if !run::package_manager(manager).is_some_and(|name| m.managers().contains(&name)) {
        return Some(PluginUnsupported::PackageManager);
    }
    if m.requires.iter().any(|r| r == "docker") {
        let limits = exec::Limits {
            timeout: Duration::from_secs(5),
            ..manager.limits.clone()
        };
        if !exec::run(Program::Docker, &["compose".as_ref(), "version".as_ref()], limits).is_ok_and(|out| out.status.success()) {
            return Some(PluginUnsupported::Docker);
        }
    }
    None
}

fn refusal(manager: &Manager, m: &Manifest, stored: Option<&Stored>, source: PluginSource, scripts: bool) -> Result<(), PluginFault> {
    if let Some(state @ PluginState::UninstallFailed) = stored.map(|s| s.state) {
        return Err(PluginFault::State { state: Some(state) });
    }
    for_hosts(m)?;
    if let Some(reason) = unsupported(manager, m) {
        return Err(PluginFault::Unsupported { reason });
    }
    if let Some(r) = stored.and_then(|s| s.current.as_ref().or(s.target.as_ref())) {
        if rokan_collect::version(&m.version) < rokan_collect::version(&r.version) {
            return Err(PluginFault::Older { installed: r.version.clone() });
        }
        if r.source == PluginSource::Official && source == PluginSource::File {
            return Err(PluginFault::Official);
        }
    }
    if scripts {
        return Err(PluginFault::ScriptsNotConfirmed);
    }
    Ok(())
}

pub(in crate::manage) fn copy(upload: impl Read, path: &Path) -> io::Result<Vec<u8>> {
    let mut copy = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NOCTTY)
        .mode(0o600)
        .open(path)?;
    io::copy(&mut upload.take(package::MAX_ARCHIVE + 1), &mut copy)?;
    copy.rewind()?;
    let mut bytes = Vec::new();
    copy.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn chosen(manager: &Manager, package: &Package, installed: Option<&StoredRelease>, asked: Option<&str>) -> Result<Option<String>, ManageError> {
    let m = &package.manifest;
    let source = run::package_manager(manager).and_then(|name| m.repository(name));
    let refused = |refusal| Err(fault(PluginFault::Refused { refusal }));
    if let Some(r) = installed {
        return match &r.source_version {
            Some(_) if source.is_none() => refused(PluginRefusal::Release),
            version => Ok(version.clone()),
        };
    }
    let key = source.and_then(|source| package.files.iter().find(|f| f.path == source.key));
    let options = source::options(manager, m, key.map_or(&[], |f| &f.data))?;
    match options.into_iter().find(|option| option.source_version.as_deref() == asked) {
        None => refused(PluginRefusal::Release),
        Some(PluginOption { refusal: Some(refusal), .. }) => refused(refusal),
        Some(option) => Ok(option.source_version),
    }
}

pub(crate) fn receive(manager: &Manager, caller: &Caller, path: &str, sha256: &str) -> Result<Package, ManageError> {
    let p = &manager.plugins;
    let upload = crate::upgrade::source(Path::new(path), caller.uid, package::MAX_ARCHIVE).map_err(|_| ManageError::Invalid)?;
    files::walk(&p.data, Some(0o700)).map_err(file_error)?;
    let incoming = p.data.join(INCOMING);
    if let Ok(meta) = incoming.symlink_metadata()
        && meta.is_file()
        && meta.modified().ok().and_then(|time| time.elapsed().ok()).is_some_and(|age| age > STALE)
    {
        fs::remove_file(&incoming).map_err(file_error)?;
    }
    let result = match copy(upload, &incoming) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(ManageError::Busy),
        Err(e) => Err(file_error(e)),
        Ok(bytes) if hex::encode(Sha256::digest(&bytes)) != sha256 => Err(fault(PluginFault::Package {
            message: "the uploaded file does not match its SHA-256".into(),
        })),
        Ok(bytes) => package::read(&bytes).map_err(|message| fault(PluginFault::Package { message })),
    };
    if let Err(e) = missing(fs::remove_file(&incoming)) {
        crate::log(format_args!("rokan-agent: plugin upload copy: {e}"));
    }
    result
}

pub(crate) fn register(
    manager: &Manager,
    package: Package,
    sha256: &str,
    source: PluginSource,
    scripts_ok: bool,
    expected_sha256: Option<&str>,
    source_version: Option<&str>,
) -> Result<Admitted, ManageError> {
    let p = &manager.plugins;
    let m = &package.manifest;
    let previous = take(p, &m.id)?.map(|r| r.stored);
    let expected = previous.as_ref().and_then(|s| s.current.as_ref().or(s.target.as_ref()));
    let other = source_version.is_some() && expected.is_some_and(|r| r.source_version.as_deref() != source_version);
    if expected.map(|r| r.sha256.as_str()) != expected_sha256 || other {
        return Err(fault(PluginFault::State {
            state: previous.as_ref().map(|s| s.state),
        }));
    }
    let scripts = package.files.iter().any(|f| f.path == "server.js") && !scripts_ok;
    refusal(manager, m, previous.as_ref(), source, scripts).map_err(fault)?;
    let source_version = chosen(manager, &package, expected, source_version)?;
    let (id, version) = (m.id.clone(), m.version.clone());
    let name = dir_name(&version, sha256).ok_or(ManageError::Invalid)?;
    let (base, data) = (p.root.join(&id), p.data.join(&id));
    let (fresh_base, fresh_data) = (!exists(&base)?, !exists(&data)?);
    files::walk(&base, Some(0o755)).map_err(file_error)?;
    let dir = base.join(&name);
    let known = previous.as_ref().is_some_and(|s| named(s).contains(&name));
    let repaired = known && !intact(&dir, &package).unwrap_or(false);
    if !known || repaired {
        let staging = base.join(format!("{STAGING}{name}"));
        let staged = if known { delete(&staging) } else { discard(&base, &name) }
            .and_then(|()| unpack(&staging, &package))
            .and_then(|()| if known { files::exchange(&staging, &dir) } else { fs::rename(&staging, &dir) });
        if let Err(error) = staged {
            let undone = delete(&staging).and_then(|()| if fresh_base { fs::remove_dir(&base) } else { Ok(()) });
            if let Err(e) = undone {
                crate::log(format_args!("rokan-agent: plugin {id} {version}: undoing the unpack: {e}"));
            }
            return Err(file_error(error));
        }
    }
    let update = previous.as_ref().and_then(|s| s.current.as_ref()).is_some_and(|c| c.version != version);
    let change = Change {
        id: id.clone(),
        previous: previous.clone(),
        unpacked: (!known).then(|| name.clone()),
        repaired: repaired.then_some(name),
        fresh_base,
        fresh_data,
    };
    let mut s = previous.unwrap_or_else(|| Stored {
        format: FORMAT,
        id: id.clone(),
        current: None,
        target: None,
        state: PluginState::Installing,
        step: None,
        failure: None,
        adopted: None,
        added: Vec::new(),
        uninstall: None,
    });
    s.target = Some(StoredRelease {
        version: version.clone(),
        source,
        sha256: sha256.into(),
        files: SCRIPTS
            .into_iter()
            .filter_map(|name| package.files.iter().find(|f| f.path == name))
            .map(|f| (f.path.clone(), hex::encode(Sha256::digest(&f.data))))
            .collect(),
        scripts_ok,
        source_version,
    });
    s.state = if update { PluginState::Updating } else { PluginState::Installing };
    s.step = Some(PluginStep::Prepare);
    s.failure = None;
    s.uninstall = None;
    let synced = files::sync_parent(&dir).and_then(|()| files::walk(&data.join("data"), Some(0o700)));
    if let Err(error) = synced {
        change.undo(p);
        return Err(file_error(error));
    }
    Ok(Admitted { stored: s, update, change })
}

pub(crate) fn settle(p: &Plugins, s: &Stored) {
    let dir = p.data.join(&s.id);
    let cleared = files::walk(&dir, None).and_then(|_| missing(fs::remove_file(dir.join("output"))));
    if let Err(e) = cleared.and_then(|()| prune_releases(p, s)) {
        crate::log(format_args!("rokan-agent: plugin {}: clearing what the last task left: {e}", s.id));
    }
}

pub(crate) fn prune_releases(p: &Plugins, s: &Stored) -> io::Result<()> {
    let base = p.root.join(&s.id);
    files::walk(&base, None)?;
    prune(&base, &named(s))
}

pub(crate) fn data_dir(p: &Plugins, id: &str) -> io::Result<PathBuf> {
    let dir = p.data.join(id).join("data");
    files::walk(&dir, Some(0o700))?;
    Ok(dir)
}

pub(crate) fn keep_output(p: &Plugins, id: &str, output: &[u8]) -> io::Result<()> {
    let dir = p.data.join(id);
    files::walk(&dir, None)?;
    files::atomic_write(&dir.join("output"), output, None)
}

pub(crate) fn unregister(p: &Plugins, id: &str, remove_data: bool) -> io::Result<()> {
    let data = p.data.join(id);
    files::walk(&data, None)?;
    if remove_data {
        delete(&data.join("data"))?;
    }
    missing(fs::remove_file(data.join("output")))?;
    let state = data.join("state.json");
    missing(fs::remove_file(&state))?;
    files::sync_parent(&state)?;
    let base = p.root.join(id);
    let leftovers = (|| {
        if exists(&base).map_err(|_| io::Error::other("cannot read the package directory"))? {
            files::walk(&base, None)?;
            prune(&base, &[])?;
            fs::remove_dir(&base)?;
        }
        if remove_data {
            fs::remove_dir(&data)?;
        }
        Ok::<_, io::Error>(())
    })();
    if let Err(e) = leftovers {
        crate::log(format_args!("rokan-agent: plugin {id}: removing what is left: {e}"));
    }
    Ok(())
}

pub(in crate::manage) fn make_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(path)?;
    open_dir(path)?.set_permissions(fs::Permissions::from_mode(0o755))
}

pub(in crate::manage) fn write_file(path: &Path, executable: bool, data: &[u8]) -> io::Result<()> {
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NOCTTY)
        .mode(0o600)
        .open(path)?;
    file.write_all(data)?;
    file.set_permissions(fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 }))?;
    file.sync_all()
}

fn unpack(dir: &Path, package: &Package) -> io::Result<()> {
    make_dir(dir)?;
    let mut made = BTreeSet::from([PathBuf::new()]);
    write_file(&dir.join("plugin.json"), false, &package.manifest_json)?;
    for entry in &package.files {
        let parents: Vec<&Path> = Path::new(&entry.path).ancestors().skip(1).collect();
        for parent in parents.into_iter().rev() {
            if made.insert(parent.to_path_buf()) {
                make_dir(&dir.join(parent))?;
            }
        }
        write_file(&dir.join(&entry.path), entry.executable, &entry.data)?;
    }
    for made in made.iter().rev() {
        open_dir(&dir.join(made))?.sync_all()?;
    }
    Ok(())
}

fn intact(dir: &Path, package: &Package) -> io::Result<bool> {
    let files = package.files.iter().map(|f| (Path::new(&f.path), (f.executable, &f.data)));
    let mut files: BTreeMap<&Path, _> = files.chain([(Path::new("plugin.json"), (false, &package.manifest_json))]).collect();
    let folders: BTreeSet<&Path> = files.keys().flat_map(|path| path.ancestors().skip(1)).collect();
    let same = |meta: &fs::Metadata, mode| meta.mode() & 0o7777 == mode && meta.uid() == unsafe { libc::geteuid() };
    let mut open = vec![PathBuf::new()];
    while let Some(folder) = open.pop() {
        let path = dir.join(&folder);
        if !same(&path.symlink_metadata()?, 0o755) {
            return Ok(false);
        }
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let (path, meta) = (folder.join(entry.file_name()), entry.metadata()?);
            if meta.is_dir() {
                if !folders.contains(path.as_path()) {
                    return Ok(false);
                }
                open.push(path);
                continue;
            }
            let Some((executable, data)) = files.remove(path.as_path()) else {
                return Ok(false);
            };
            if !same(&meta, if executable { 0o755 } else { 0o644 }) || read(&entry.path(), data.len())? != *data {
                return Ok(false);
            }
        }
    }
    Ok(files.is_empty())
}

fn discard(base: &Path, name: &str) -> io::Result<()> {
    let (dir, staging) = (base.join(name), base.join(format!("{STAGING}{name}")));
    delete(&staging)?;
    missing(files::walk(&dir, None).and_then(|_| fs::rename(&dir, &staging)))?;
    delete(&staging)
}

fn prune(base: &Path, keep: &[String]) -> io::Result<()> {
    for name in dirs(base)? {
        let deleted = if name.strip_prefix(STAGING).is_some_and(is_release) {
            delete(&base.join(&name))
        } else if is_release(&name) && !keep.contains(&name) {
            discard(base, &name)
        } else {
            continue;
        };
        if let Err(e) = deleted {
            crate::log(format_args!("rokan-agent: plugins: kept {}: {e}", base.join(&name).display()));
        }
    }
    Ok(())
}

pub(crate) fn fail(s: &mut Stored, failure: PluginFailure) -> bool {
    s.state = match s.state {
        PluginState::Installing => PluginState::InstallFailed,
        PluginState::Updating => PluginState::UpdateFailed,
        PluginState::Uninstalling => PluginState::UninstallFailed,
        _ => return false,
    };
    s.step = Some(failure.step);
    s.failure = Some(failure);
    true
}

fn interrupt(s: &mut Stored) -> bool {
    let cause = PluginCause::Interrupted;
    s.step.is_some_and(|step| fail(s, PluginFailure { step, cause }))
}

pub(crate) fn recover(manager: &Manager) {
    let p = &manager.plugins;
    let log = |what: &str, error: &dyn std::fmt::Display| crate::log(format_args!("rokan-agent: plugin recovery: {what}: {error}"));
    match files::walk(&p.data, None) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return,
        Err(e) => return log("data directory, nothing is changed", &e),
        Ok(_) => {}
    }
    if let Err(e) = missing(fs::remove_file(p.data.join(INCOMING))) {
        log("upload copy", &e);
    }
    for id in ids(&p.data).unwrap_or_else(|e| {
        log("plugin states", &e);
        Vec::new()
    }) {
        match registration(p, &id) {
            Ok(Some(Registration { stored: mut s, .. })) => {
                if matches!(s.state, PluginState::Installing | PluginState::Updating) && s.step == Some(PluginStep::Repository) {
                    source::rollback(manager, &s, &mut |line| log(&id, &line));
                }
                if interrupt(&mut s)
                    && let Err(e) = save(p, &s)
                {
                    log(&id, &reason(e));
                }
            }
            Ok(None) => {}
            Err(reason) => log(&id, &reason),
        }
    }
    let ids = ids(&p.root).unwrap_or_else(|e| {
        log("package directories", &e);
        Vec::new()
    });
    for id in ids {
        let base = p.root.join(&id);
        let result = match registration(p, &id) {
            Ok(Some(r)) => files::walk(&base, None).and_then(|_| prune(&base, &named(&r.stored))),
            Ok(None) => Err(io::Error::other("no registration, nothing is deleted")),
            Err(_) => Err(io::Error::other("the registration is damaged, nothing is deleted")),
        };
        if let Err(e) = result {
            log(&id, &e);
        }
    }
}
