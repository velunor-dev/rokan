//! What the desktop and the installer share: the app ID and the arguments they exchange.

pub const APP_ID: &str = if cfg!(debug_assertions) { "dev.rokan.Rokan.Dev" } else { "dev.rokan.Rokan" };

pub const QUIT: &str = "--quit";
#[cfg(any(windows, test))]
pub const UPDATE: &str = "--update";
#[cfg(any(windows, test))]
pub const WAIT: &str = "--wait";
#[cfg(any(windows, test))]
pub const RELAUNCH: &str = "--relaunch";
