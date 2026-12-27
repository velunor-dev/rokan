//! Readings and processes of this machine. What cannot be read stays empty.

mod limited;
pub use limited::{Late, Limited};

pub struct ArmCpu {
    pub version: &'static str,
    pub cores: Option<(u32, u32)>,
}

#[cfg(target_os = "macos")]
mod iokit;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::{arm_cpu, filesystems, info, listing, reading, signal, system};

#[cfg(unix)]
pub mod linux;
#[cfg(target_os = "linux")]
pub use linux::native::{filesystems, info, listing, reading, signal, system};

#[cfg(any(windows, test))]
mod windows;
#[cfg(windows)]
pub use windows::native::{filesystems, info, listing, reading, signal, system};
