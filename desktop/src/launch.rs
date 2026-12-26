//! Arguments exchanged by the desktop and the installer.

pub const QUIT: &str = "--quit";
#[cfg(any(windows, test))]
pub const UPDATE: &str = "--update";
#[cfg(any(windows, test))]
pub const WAIT: &str = "--wait";
#[cfg(any(windows, test))]
pub const RELAUNCH: &str = "--relaunch";
