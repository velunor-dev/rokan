//! Mirrors RokanViews/Manage/ManagePage.swift.
//!
//! Add either associated function inside the section's impl State. Omitted hooks use DefaultHeaders.
//! ```text
//! pub(super) fn toolbar(root: &Entity<Store>, w: &mut Window, cx: &mut App) -> common::ManageToolbar
//! pub(super) fn inspector_header(root: &Entity<Store>, w: &mut Window, cx: &mut App) -> Option<common::InspectorHeader>
//! ```
//! The available page calls toolbar before page. The mounted detail dock calls inspector_header
//! before inspector. Both run on render. Read root.read(cx).features.manage and root.read(cx).theme().
//! Use cached selections and persistent inputs. Never fetch, scan rows, create inputs or subscriptions,
//! start timers or notify during render. Put changes in event handlers or State::sync.
//! The shell owns site tabs, refresh and dock controls. Selected titles may include a dot or icon. A None inspector
//! header uses the section name.
use crate::{
    bridge::Store,
    icons::icon,
    sheet,
    shell::Shell,
    shot::ShotPage,
    theme::{Theme, ThemeColorName::*},
    ui,
};
use gpui_kit::{AnyElement, AnyView, App, Context, Div, Entity, Window, base, div, prelude::*, px};
use rokan_app::{
    app::{AppPage, BootScreen},
    i18n::{Arg, t, tf},
    icons::Icon as Glyph,
    layout::Dock,
    manage::*,
    sessions::SessionTarget,
};
use std::{collections::HashMap, sync::Arc, time::Duration};
#[cfg(test)]
mod tests;

pub use page::page;
use sheets::SheetKey;
use store::ManageStore;
pub mod common;
pub(crate) mod inspector;
pub mod install;
mod page;
mod plugin_form;
mod plugin_page;
mod plugin_sheets;
mod plugin_task;
mod plugins;
pub(crate) mod sheets;
pub mod shot;
pub(crate) mod sidebar;
mod state;
pub mod store;
mod toolbar;

type SectionViews<H, B> = (
    fn(&Entity<Store>, &mut Window, &mut App) -> H,
    fn(&Entity<ManageStore>, &mut Window, &mut App) -> B,
);

#[allow(dead_code, reason = "All sections may supply the same optional hook")]
trait DefaultHeaders {
    fn toolbar(_: &Entity<Store>, _: &mut Window, _: &mut App) -> common::ManageToolbar {
        common::ManageToolbar::default()
    }
    fn inspector_header(_: &Entity<Store>, _: &mut Window, _: &mut App) -> Option<common::InspectorHeader> {
        None
    }
}
impl DefaultHeaders for services::State {}
impl DefaultHeaders for cron::State {}
impl DefaultHeaders for logs::State {}
impl DefaultHeaders for firewall::State {}
impl DefaultHeaders for security::State {}
impl DefaultHeaders for sites::State {}
impl DefaultHeaders for certs::State {}

mod certs;
mod config;
mod cron;
mod cron_sheets;
mod firewall;
mod firewall_sheets;
pub(crate) mod forwards;
mod issue;
use issue::{open_issue_wizard, open_site_order};
mod logs;
mod security;
mod security_sheets;
mod services;
mod site_form;
mod site_sheets;
mod sites;
mod stats;
mod upload;
