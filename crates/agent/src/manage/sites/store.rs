//! Store complete settings (including only hashed credentials) and rendered
//! snapshots. Version IDs are selected from the on-disk inventory. Settings and
//! history files are journaled together with the nginx files they describe.

use super::{
    Manager,
    apply::{Edit, root},
    file_error,
};
use crate::manage::files::{dir_mode, timestamp, trusted, under_parent};
use rokan_collect::{manage::ManageError, sites::*};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(super) fn settings(manager: &Manager, name: &str) -> PathBuf {
    root(manager).join("sites").join(format!("{name}.json"))
}
pub(in crate::manage) fn file(site: &StoredSite) -> PathBuf {
    Path::new(&site.directory).join(format!("rokan-{}.conf", site.settings.name))
}
pub(super) fn history(manager: &Manager, name: &str) -> PathBuf {
    root(manager).join("history/sites").join(name)
}

pub(super) fn read(manager: &Manager, name: &str) -> Result<StoredSite, ManageError> {
    if !valid_name(name) {
        return Err(ManageError::Invalid);
    }
    let path = settings(manager, name);
    trusted(path.parent().unwrap()).map_err(file_error)?;
    if !path.symlink_metadata().map_err(file_error)?.is_file() {
        return Err(ManageError::Invalid);
    }
    let stored = StoredSite::decode(&fs::read(path).map_err(file_error)?)?;
    let dir = Path::new(&stored.directory);
    let base = manager.etc.join("nginx");
    if stored.settings.name != name || !(dir == base.join("conf.d") || dir == base.join("sites-enabled")) {
        return Err(ManageError::Invalid);
    }
    Ok(stored)
}

pub(crate) fn all(manager: &Manager) -> Result<Vec<StoredSite>, ManageError> {
    let dir = root(manager).join("sites");
    let entries = match trusted(&dir).and_then(|_| fs::read_dir(dir)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(file_error(e)),
    };
    let mut sites = Vec::new();
    for entry in entries {
        let path = entry.map_err(file_error)?.path();
        if path.extension().is_some_and(|e| e == "json") {
            sites.push(read(manager, path.file_stem().and_then(|s| s.to_str()).ok_or(ManageError::Invalid)?)?);
        }
    }
    Ok(sites)
}

const ACTIONS: [(&str, SiteAction); 6] = [
    ("created", SiteAction::Created),
    ("saved", SiteAction::Saved),
    ("enabled", SiteAction::Enabled),
    ("disabled", SiteAction::Disabled),
    ("restored", SiteAction::Restored),
    ("overwritten", SiteAction::Overwritten),
];

pub(super) fn versions(manager: &Manager, name: &str) -> Result<Vec<SiteVersion>, ManageError> {
    let dir = history(manager, name);
    let entries = match trusted(&dir).and_then(|_| fs::read_dir(dir)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(file_error(e)),
    };
    let mut versions = Vec::new();
    for entry in entries {
        let entry = entry.map_err(file_error)?;
        if !entry.file_type().map_err(file_error)?.is_dir() || !entry.path().join("settings.json").is_file() {
            continue;
        }
        let id = entry.file_name().to_string_lossy().into_owned();
        let Some((stamp, word)) = id.split_once('-') else {
            continue;
        };
        let Some((_, action)) = ACTIONS.iter().find(|(k, _)| *k == word) else {
            continue;
        };
        let Ok(ns) = stamp.parse::<u64>() else {
            continue;
        };
        versions.push(SiteVersion {
            id,
            at: ns / 1_000_000_000,
            action: *action,
        });
    }
    versions.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(versions)
}

pub(super) fn snapshot(manager: &Manager, stored: &StoredSite, action: SiteAction, config: Vec<u8>) -> Result<Vec<Edit>, ManageError> {
    let name = &stored.settings.name;
    let word = ACTIONS.iter().find(|(_, a)| *a == action).unwrap().0;
    let dir = history(manager, name).join(format!("{}-{word}", timestamp()));
    dir_mode(&root(manager).join("sites"), 0o700, None).map_err(file_error)?;
    dir_mode(&dir, 0o700, None).map_err(file_error)?;
    let bytes = stored.encode()?;
    let mut edits = vec![
        Edit::write(dir.join("config"), config),
        Edit::write(dir.join("settings.json"), bytes.clone()),
        Edit::write(settings(manager, name), bytes),
    ];
    for version in versions(manager, name)?.into_iter().skip(4) {
        let old = history(manager, name).join(version.id);
        for file in ["settings.json", "config"] {
            edits.push(Edit::Remove { path: old.join(file) });
        }
    }
    Ok(edits)
}

pub(super) fn prune(manager: &Manager, name: &str) {
    if super::apply::pending(manager) {
        return;
    }
    let dir = history(manager, name);
    if let Ok(entries) = trusted(&dir).and_then(|_| fs::read_dir(dir)) {
        for entry in entries.flatten() {
            let _ = under_parent(&entry.path(), |p| fs::remove_dir(p));
        }
    }
}
