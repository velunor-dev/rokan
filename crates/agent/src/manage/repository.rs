//! Package sources of apt and dnf: which system this is, which file already names an address, and new files.
//! `existing` passes over `own`, the file this agent wrote itself. `publish` never replaces a file: one with the same
//! content stays as it is, any other is a conflict, and a failure withdraws what was written. `Published` holds only the
//! files that were created, so `withdraw` leaves what was there before or was changed since.
use super::{files, job::Output};
use rokan_collect::sites::InstallFailure;
use std::{
    fs::{self, File},
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RepoTarget {
    Apt { distro: &'static str, codename: String },
    Dnf { major: String, arch: String },
}

pub(super) struct Published<'a>(Vec<(&'a Path, &'a [u8], File)>);

pub(crate) fn target(os_release: &str, arch: &str) -> Option<RepoTarget> {
    let field = |key: &str| {
        os_release
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|v| v.trim_matches(['"', '\'']))
            .filter(|s| !s.is_empty())
    };
    match field("ID=")? {
        id @ ("ubuntu" | "debian") => {
            let codename = field("VERSION_CODENAME=")?;
            if !codename.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                return None;
            }
            Some(RepoTarget::Apt {
                distro: if id == "ubuntu" { "ubuntu" } else { "debian" },
                codename: codename.into(),
            })
        }
        "rhel" | "rocky" | "almalinux" | "centos" | "ol" => {
            let major = field("VERSION_ID=")?.split('.').next()?;
            if major.is_empty() || !major.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(RepoTarget::Dnf {
                major: major.into(),
                arch: arch.into(),
            })
        }
        _ => None,
    }
}

fn configured(path: &Path, address: impl Fn(&str) -> bool) -> io::Result<bool> {
    if path.metadata().is_ok_and(|m| !m.is_file()) {
        return Ok(false);
    }
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut uris = false;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default();
        let value = match path.extension().and_then(|e| e.to_str()) {
            Some("repo") => line.split_once('=').filter(|(k, _)| k.trim().eq_ignore_ascii_case("baseurl")).map(|(_, v)| v),
            Some("sources") => {
                if line.starts_with(char::is_whitespace) && uris {
                    Some(line)
                } else {
                    uris = line.split_once(':').is_some_and(|(k, _)| k.eq_ignore_ascii_case("URIs"));
                    uris.then(|| &line[5..])
                }
            }
            _ => line
                .trim()
                .split_once(char::is_whitespace)
                .filter(|(k, _)| matches!(*k, "deb" | "deb-src"))
                .map(|(_, v)| v),
        };
        if value.is_some_and(|v| v.split_whitespace().any(&address)) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn existing(etc: &Path, apt: bool, own: Option<&Path>, address: impl Fn(&str) -> bool) -> io::Result<Option<PathBuf>> {
    let list = etc.join("apt/sources.list");
    if apt && configured(&list, &address)? {
        return Ok(Some(list));
    }
    let dir = etc.join(if apt { "apt/sources.list.d" } else { "yum.repos.d" });
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let path = entry?.path();
        let ext = path.extension().and_then(|s| s.to_str());
        let source = matches!((apt, ext), (true, Some("list" | "sources")) | (false, Some("repo")));
        if source && own != Some(path.as_path()) && configured(&path, &address)? {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// Whether the path is a regular file with this content, or `None` when nothing is there.
pub(super) fn has(path: &Path, bytes: &[u8]) -> io::Result<Option<bool>> {
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        meta => meta?,
    };
    Ok(Some(meta.is_file() && meta.len() == bytes.len() as u64 && fs::read(path)? == bytes))
}

pub(super) fn publish<'a>(outputs: &'a [(PathBuf, Vec<u8>)], output: &Output) -> Result<Published<'a>, InstallFailure> {
    let mut published = Published(Vec::new());
    for (path, bytes) in outputs {
        let result = (|| {
            files::walk(path.parent().ok_or(io::ErrorKind::InvalidInput)?, Some(0o755))?;
            files::under_parent(path, |p| {
                match has(p, bytes)? {
                    Some(true) => return Ok(()),
                    Some(false) => return Err(io::ErrorKind::AlreadyExists.into()),
                    None => (),
                }
                let file = files::publish(p, bytes, 0o644, None, true)?;
                published.0.push((path, bytes, file));
                files::sync_parent(p)
            })
        })();
        if let Err(e) = result {
            output.append(format!("Cannot create {}: {e}\n", path.display()).as_bytes());
            published.withdraw(output);
            return Err(InstallFailure::Other);
        }
    }
    Ok(published)
}

impl Published<'_> {
    pub(super) fn withdraw(self, output: &Output) {
        for (path, bytes, file) in self.0.into_iter().rev() {
            let cleanup = files::under_parent(path, |p| {
                let now = p.symlink_metadata()?;
                let original = file.metadata()?;
                if (now.dev(), now.ino()) == (original.dev(), original.ino()) && fs::read(p)? == *bytes {
                    fs::remove_file(p)?;
                    files::sync_parent(p)?;
                }
                Ok(())
            });
            if let Err(err) = cleanup {
                output.append(format!("Cannot roll back {}: {err}\n", path.display()).as_bytes());
            }
        }
    }
}
