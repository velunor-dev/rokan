//! Source::reading and Source::info share a live probe. The history sampler uses
//! reading alone so a history beat never launches an external program.

#[cfg(unix)]
mod linux;
#[cfg(unix)]
pub(crate) use linux::{signal, text};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub(crate) use linux::{Source, disks, open, reading};
#[cfg(target_os = "macos")]
pub(crate) use mac::{Source, disks, open, reading};
#[cfg(windows)]
pub(crate) use windows::{disks, reading};

#[cfg(target_os = "macos")]
#[test]
fn mac_source_reads_this_machine() {
    let now = reading(std::path::Path::new(""));
    assert!(!now.cpu.unwrap().cores.is_empty());
    assert!(now.memory.unwrap().total > 0);
}
