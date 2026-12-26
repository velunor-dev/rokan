//! Keep the original enclosure filename across redirects. The client's transport
//! enforces HTTPS or a single loopback socket for the entire redirect chain.
//! A single updater owns the directory. Unlink stale partials before exclusive
//! creation so an interrupted download cannot block retries or redirect writes.

use crate::{
    Cancel, FeedItem,
    UpdateError::{self, Cancelled, Feed, Length, Network, Signature},
};
use ed25519_dalek::VerifyingKey;
use rokan_https::{Client, HttpError};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

impl From<io::Error> for UpdateError {
    fn from(_: io::Error) -> Self {
        Self::File
    }
}

pub fn download(client: &Client, item: &FeedItem, key: &[u8; 32], dir: &Path, progress: &dyn Fn(u64, u64), cancel: &Cancel) -> Result<PathBuf, UpdateError> {
    let path = item.url.split('?').next().unwrap();
    let (_, name) = path.rsplit_once('/').ok_or(Feed)?;
    if name.is_empty() || name.ends_with('.') || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) {
        return Err(Feed);
    }
    let target = dir.join(name);
    let part = dir.join(format!("{name}.part"));
    fs::create_dir_all(dir)?;
    if let Err(error) = fs::remove_file(&part)
        && error.kind() != io::ErrorKind::NotFound
    {
        return Err(error.into());
    }
    let mut file = fs::File::create_new(&part)?;
    let result = receive(client, item, key, &mut file, progress, cancel);
    drop(file);
    if let Err(error) = result.and_then(|()| fs::rename(&part, &target).map_err(UpdateError::from)) {
        fs::remove_file(part)?;
        return Err(error);
    }
    Ok(target)
}

fn receive(client: &Client, item: &FeedItem, key: &[u8; 32], file: &mut fs::File, progress: &dyn Fn(u64, u64), cancel: &Cancel) -> Result<(), UpdateError> {
    let key = VerifyingKey::from_bytes(key).map_err(|_| Signature)?;
    if key.is_weak() {
        return Err(Signature);
    }
    let mut verifier = key
        .verify_stream(&ed25519_dalek::Signature::from_bytes(&item.signature))
        .map_err(|_| Signature)?;
    let limit = usize::try_from(item.length).map_err(|_| Length)?;
    let mut url = item.url.clone();
    let mut done = 0;
    for _ in 0..=5 {
        if cancel.is_aborted() {
            return Err(Cancelled);
        }
        let mut write_failed = false;
        let result = client.get_into(&url, limit, cancel, |chunk| {
            file.write_all(chunk).inspect_err(|_| write_failed = true)?;
            verifier.update(chunk);
            done += chunk.len() as u64;
            progress(done, item.length);
            Ok(())
        });
        if cancel.is_aborted() {
            return Err(Cancelled);
        }
        let response = result.map_err(|err| match err {
            _ if write_failed => UpdateError::File,
            HttpError::TooLarge => Length,
            _ => Network,
        })?;
        match response.status {
            301 | 302 | 303 | 307 | 308 => {
                let location = response.header("location").ok_or(Network)?;
                url = if location.starts_with('/') && !location.starts_with("//") {
                    let (scheme, rest) = url.split_once("://").ok_or(Network)?;
                    let host = rest.split('/').next().unwrap();
                    format!("{scheme}://{host}{location}")
                } else {
                    location.to_owned()
                };
            }
            200 if done != item.length => return Err(Length),
            200 => {
                verifier.finalize_and_verify().map_err(|_| Signature)?;
                file.sync_all()?;
                return if cancel.is_aborted() { Err(Cancelled) } else { Ok(()) };
            }
            _ => return Err(Network),
        }
    }
    Err(Network)
}
