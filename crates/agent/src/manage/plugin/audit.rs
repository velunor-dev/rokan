//! The plugin audit log has one JSON line per audited task step (install, update, uninstall, force or retry) and one per
//! cancel and action, with when, who asked, the plugin, its version and package SHA-256, the script and its result.
//! `Entry` has no field for arguments or script output, so neither can be written. `event` is install, update,
//! uninstall, retry, cancel, action or force. `script` is the lifecycle function the agent asked for (a plugin without
//! `update` answers it with its `install`, which the core does not report), the name of the action, or for a step
//! without a script `packages`, `services`, `switch` or `remove`. `result` is ok, fail, script, timeout, cancelled,
//! interrupted, args or the word of an `InstallFailure`. A log of 1 MiB or more is renamed to `audit.log.1` (replacing
//! the previous one) before the next line; if that rename fails, the line is still appended. Appends are serialised in
//! the process, so concurrent entries neither race the rotation nor lose a line to it. Root scripts can edit it: it
//! records normal use, it is not evidence. A failure to write is logged and never fails the operation.

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;

use super::Plugins;
use crate::access::Caller;
use crate::manage::files;

const LIMIT: u64 = 1 << 20;

static APPEND: Mutex<()> = Mutex::new(());

pub(crate) struct Entry<'a> {
    pub caller: &'a Caller,
    pub id: &'a str,
    pub version: &'a str,
    pub sha256: &'a str,
    pub event: &'a str,
    pub script: &'a str,
    pub result: &'a str,
}

#[derive(Serialize)]
struct Line<'a> {
    at: u64,
    uid: u32,
    user: &'a str,
    id: &'a str,
    version: &'a str,
    sha256: &'a str,
    event: &'a str,
    script: &'a str,
    result: &'a str,
}

pub(crate) fn append(p: &Plugins, e: &Entry<'_>) {
    let _serial = APPEND.lock().unwrap_or_else(PoisonError::into_inner);
    if let Err(error) = write(p, e) {
        crate::log(format_args!("rokan-agent: plugin audit log: {error}"));
    }
}

fn write(p: &Plugins, e: &Entry<'_>) -> io::Result<()> {
    files::walk(&p.data, Some(0o700))?;
    let log = p.data.join("audit.log");
    if log.symlink_metadata().is_ok_and(|meta| meta.is_file() && meta.len() >= LIMIT)
        && let Err(error) = fs::rename(&log, p.data.join("audit.log.1"))
    {
        crate::log(format_args!("rokan-agent: plugin audit log rotation: {error}"));
    }
    let mut line = serde_json::to_vec(&Line {
        at: crate::now(),
        uid: e.caller.uid,
        user: &e.caller.name,
        id: e.id,
        version: e.version,
        sha256: e.sha256,
        event: e.event,
        script: e.script,
        result: e.result,
    })?;
    line.push(b'\n');
    let mut file = File::options()
        .append(true)
        .create(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .mode(0o600)
        .open(&log)?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    file.write_all(&line)
}
