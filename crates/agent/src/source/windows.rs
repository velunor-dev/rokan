//! Readings of this machine. Windows has no load average, and rokan-host has no reading or model of graphics cards there.
//! Every process is in state R and its `uid` is the last part of the account's SID. Swap is the commit limit less the
//! physical memory. Disk traffic is counted per physical drive, not per volume. The agent runs as the system account,
//! so it does not see the network drives a user has mapped.

use std::path::Path;

use rokan_collect::{Reading, encode_filesystems};

pub(crate) fn reading(_: &Path) -> Reading {
    rokan_host::reading()
}

pub(crate) fn disks() -> Vec<u8> {
    encode_filesystems(&rokan_host::filesystems()).into_bytes()
}
