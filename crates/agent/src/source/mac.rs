//! An empty proc path selects native collection. An explicit path keeps the Linux
//! fixtures usable by both unit tests and tests that launch the agent executable.

use std::path::{Path, PathBuf};

use rokan_collect::{Info, Reading, encode_filesystems};

use super::linux;
use crate::exec;

pub(crate) struct Source(Option<linux::Source>);

impl Source {
    pub(crate) fn new(proc: PathBuf, limits: exec::Limits<'static>) -> Self {
        Self((!proc.as_os_str().is_empty()).then(|| linux::Source::new(proc, limits)))
    }

    pub(crate) fn reading(&self) -> Reading {
        self.0.as_ref().map_or_else(rokan_host::reading, linux::Source::reading)
    }

    pub(crate) fn info(&self) -> Result<Info, &'static str> {
        self.0.as_ref().map_or_else(|| Ok(rokan_host::info()), linux::Source::info)
    }
}

pub(crate) fn reading(proc: &Path) -> Reading {
    if proc.as_os_str().is_empty() {
        rokan_host::reading()
    } else {
        linux::reading(proc)
    }
}

pub(crate) fn disks(proc: &Path) -> Vec<u8> {
    if proc.as_os_str().is_empty() {
        encode_filesystems(&rokan_host::filesystems()).into_bytes()
    } else {
        linux::disks(proc)
    }
}
