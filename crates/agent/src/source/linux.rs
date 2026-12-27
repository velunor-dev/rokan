//! The readings are shared with the app. nvidia-smi runs with the agent's own limits.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rokan_collect::encode_filesystems;
use rokan_host::linux::{NVIDIA_ARGS, TEXT_LIMIT, filesystems};
pub(crate) use rokan_host::linux::{Source, reading, signal, text};

use crate::exec::{self, Program};

pub(crate) fn open(proc: PathBuf, limits: exec::Limits<'static>) -> Source {
    Source::new(proc, Box::new(move || nvidia(&limits)))
}

fn nvidia(limits: &exec::Limits<'_>) -> String {
    let limits = exec::Limits {
        timeout: Duration::from_secs(2),
        bytes: TEXT_LIMIT as usize,
        ..limits.clone()
    };
    match exec::run(Program::NvidiaSmi, &NVIDIA_ARGS.map(OsStr::new), limits) {
        Ok(output) if output.status.success() && !output.truncated => String::from_utf8_lossy(&output.stdout).into_owned(),
        _ => String::new(),
    }
}

pub(crate) fn disks(proc: &Path) -> Vec<u8> {
    encode_filesystems(&filesystems(proc)).into_bytes()
}
