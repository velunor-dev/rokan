//! Rokan logic layer.
//!
//! shortcut: secrets passed in through uniffi arrive as `String`; the copies uniffi and the foreign
//! side make before the logic layer moves them into `Zeroizing<String>` cannot be wiped. Move secret
//! parameters to a buffer the foreign side clears once memory scraping is in the threat model.
//!
//! The COM implementation macro expands absolute windows_core paths. Resolve them
//! through the windows crate's existing core re-export.

#[cfg(windows)]
extern crate self as windows_core;
#[cfg(windows)]
use windows::core::{
    AsImpl, ComObject, ComObjectInner, ComObjectInterface, DYNAMIC_CAST_IID, GUID, HRESULT, IInspectable, IInspectable_Vtbl, IUnknown, IUnknownImpl, Interface,
    InterfaceRef, StaticComObject, imp,
};

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();

pub const VERSION: &str = env!("ROKAN_VERSION");

pub mod activity;
pub mod ai;
pub mod app;
pub mod backend;
pub mod background;
#[cfg(test)]
mod backup_tests;
pub mod batch;
pub mod bench;
pub mod calendar;
mod cert_watch;
mod claims;
pub mod cloud;
pub mod commands;
pub mod containers;
pub mod costs;
pub mod deployments;
pub mod desktops;
pub mod diag;
pub mod documents;
pub mod editor;
mod errors;
pub mod files;
pub mod format;
pub mod forwards;
pub mod hosts;
pub mod i18n;
pub mod icon_motion;
pub mod icons;
pub mod import;
pub mod keys;
pub mod latency;
pub mod layout;
pub mod licenses;
#[cfg(test)]
mod lock_tests;
pub mod manage;
pub mod monitor;
pub mod pins;
pub mod plugins;
pub mod processes;
pub mod prompts;
mod recents;
mod rechecks;
#[cfg(test)]
mod revoke_tests;
pub mod route;
pub mod sessions;
pub mod settings;
pub mod shortcuts;
mod sort;
mod talk;
#[cfg(test)]
mod testing;
pub mod text;
pub mod theme;
pub mod transfers;
pub mod tray;
pub mod tunnels;
pub mod update;
pub mod windows_setup;
pub use rokan_core::zone;
