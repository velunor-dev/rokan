//! Unsupported platforms return empty readings and an unknown signal result.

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

#[cfg(not(any(target_os = "macos", windows)))]
pub use unsupported::*;

#[cfg(not(any(target_os = "macos", windows)))]
mod unsupported {
    use rokan_collect::{Filesystem, Info, Listing, Raw, Reading, Signal, Signalled, System, Target};

    pub fn reading() -> Reading {
        rokan_collect::reading(&Raw::from([None; 6]))
    }

    pub fn filesystems() -> Vec<Filesystem> {
        Vec::new()
    }

    pub fn listing() -> Listing {
        Listing {
            boot: String::new(),
            uptime_ms: 0,
            space: None,
            processes: Vec::new(),
        }
    }

    pub fn signal(_: &Target, _: Signal) -> Signalled {
        Signalled::Unknown
    }

    pub fn system() -> System {
        System::default()
    }

    pub fn info() -> Info {
        rokan_collect::info("")
    }
}

#[cfg(any(windows, test))]
mod windows;
#[cfg(windows)]
pub use windows::native::{filesystems, info, listing, reading, signal, system};
