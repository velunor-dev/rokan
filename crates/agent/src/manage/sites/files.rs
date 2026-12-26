//! Only the resolved path of a scanned configuration may be edited. Never expose
//! internal state through an include. Read the opened descriptor without newline
//! conversion and hold the write lock from the digest check through publication.

use super::apply::{self, Edit, Kind, digest, root};
use crate::manage::{
    Manager, Operation, Reply, file_error,
    files::{dir_mode, timestamp, trusted},
    nginx,
};
use rokan_collect::manage::{ManageError, ManageReply};
use rokan_collect::sites::{FileBackup, FileChange, SiteApplied, SiteFile};
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
const LIMIT: usize = 256 * 1024;

fn load(manager: &Manager, path: &Path) -> Result<(SiteFile, Metadata), ManageError> {
    let scan = nginx::scan(manager);
    let base = manager.etc.join("nginx").canonicalize().map_err(file_error)?;
    if path.file_name().is_some_and(|n| n == super::STATS_FILE)
        || !scan.files.iter().any(|file| file == path)
        || !path.starts_with(&base)
        || path.starts_with(base.join("rokan"))
    {
        return Err(ManageError::NotFound);
    }
    if let Some(name) = path
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("rokan-"))
        .and_then(|s| s.strip_suffix(".conf"))
        && root(manager).join("sites").join(format!("{name}.json")).try_exists().map_err(file_error)?
    {
        return Err(ManageError::NotFound);
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|_| ManageError::NotFound)?;
    let meta = file.metadata().map_err(file_error)?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(ManageError::NotFound);
    }
    let mut bytes = Vec::new();
    file.take((LIMIT + 1) as u64).read_to_end(&mut bytes).map_err(file_error)?;
    if bytes.len() > LIMIT {
        return Err(ManageError::Invalid);
    }
    let content = String::from_utf8(bytes).map_err(|_| ManageError::Invalid)?;
    let sites = scan
        .servers
        .into_iter()
        .filter(|s| s.file == path)
        .map(|s| {
            s.names
                .into_iter()
                .next()
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| format!("{}:{}", s.file.display(), s.line))
        })
        .collect();
    let path = path.display().to_string();
    let mut backups = Vec::new();
    let dir = history(manager, &path);
    match trusted(&dir).and_then(|_| fs::read_dir(dir)) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(file_error)?;
                let id = entry.file_name().to_string_lossy().into_owned();
                if let Ok(ns) = id.parse::<u64>()
                    && entry.file_type().map_err(file_error)?.is_file()
                {
                    backups.push(FileBackup { id, at: ns / 1_000_000_000 });
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(file_error(e)),
    }
    backups.sort_by(|a, b| b.id.cmp(&a.id));
    Ok((
        SiteFile {
            path,
            digest: digest(content.as_bytes()),
            content,
            sites,
            backups,
        },
        meta,
    ))
}

fn history(manager: &Manager, path: &str) -> PathBuf {
    root(manager).join("history/files").join(digest(path.as_bytes()))
}

pub(crate) fn read(op: &mut Operation<'_>, path: &str) -> Reply {
    let (data, _) = load(op.manager, Path::new(path))?;
    ManageReply::Data { data, truncated: false }.encode()
}

pub(crate) fn write(op: &mut Operation<'_>, path: &str, expected: &str, change: FileChange) -> Reply {
    let manager = op.manager;
    let _guard = apply::lock(manager)?;
    let (old, meta) = load(manager, Path::new(path))?;
    if old.digest != expected {
        return Err(ManageError::Conflict);
    }
    let dir = history(manager, path);
    let content = match change {
        FileChange::Save { content } => content,
        FileChange::Restore { backup } => {
            if !old.backups.iter().any(|b| b.id == backup) {
                return Err(ManageError::NotFound);
            }
            fs::read_to_string(dir.join(backup)).map_err(file_error)?
        }
    };
    if content.len() > LIMIT {
        return Err(ManageError::Invalid);
    }
    let edit = Edit::Write {
        path: path.into(),
        content: content.into_bytes(),
        mode: meta.mode() & 0o7777,
        owner: Some((meta.uid(), meta.gid())),
        exclusive: false,
    };
    let mut metadata = vec![Edit::write(dir.join(timestamp().to_string()), old.content.into_bytes())];
    metadata.extend(old.backups.iter().skip(4).map(|b| Edit::Remove { path: dir.join(&b.id) }));
    dir_mode(&root(manager), 0o755, None).map_err(file_error)?;
    dir_mode(&dir, 0o700, None).map_err(file_error)?;
    let outcome = apply::locked(manager, Kind::Text, vec![edit], &[], metadata, || Ok(()))?;
    ManageReply::Data {
        data: SiteApplied {
            outcome,
            revision: None,
            ban_pending: false,
            ban_error: None,
            added_self: None,
        },
        truncated: false,
    }
    .encode()
}
