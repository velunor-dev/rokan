//! The terminal page: `grid` turns a frame row into runs and background spans, `keys` maps GPUI
//! keystrokes to the core's key events. Neither depends on a window.

mod banners;
pub(crate) mod clipboard;
pub(crate) mod command_bar;
mod commands;
mod drop_banner;
mod drops;
pub mod element;
pub mod grid;
mod history;
pub mod keys;
mod links;
mod login_failure;
mod mouse;
pub mod page;
mod pane_header;
pub(crate) use pane_header::dot as session_dot;
mod pane_tree;
pub mod search;
mod split_menu;
mod sync;
mod tab_bar;
mod toolbar;
pub mod view;
