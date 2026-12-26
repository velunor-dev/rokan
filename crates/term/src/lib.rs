// Modified by the Rokan project; see UPSTREAM.md.
//! Rokan terminal emulation.
//!
//! `event`, `grid`, `index`, `selection`, `sync`, `term`, `thread`, `tty` and `vi_mode` are vendored
//! from alacritty_terminal 0.26.0 (see UPSTREAM.md). The default `local-pty` feature enables
//! `tty` and `pty` for local PTYs.

#![warn(rust_2018_idioms, future_incompatible)]

#[cfg(feature = "corpus")]
pub mod corpus;
pub mod event;
pub mod ffi;
pub mod frame;
pub mod grid;
pub(crate) mod hint;
pub mod index;
pub mod input;
pub mod interact;
pub mod palette;
#[cfg(feature = "local-pty")]
pub mod pty;
#[allow(clippy::collapsible_if)]
pub mod selection;
pub mod session;
pub mod sync;
#[allow(clippy::collapsible_if, clippy::manual_is_multiple_of)]
pub mod term;
pub mod thread;
#[cfg(feature = "local-pty")]
#[allow(clippy::question_mark)]
pub mod tty;
pub mod vi_mode;

pub use crate::grid::Grid;
pub use crate::term::Term;
pub use vte;
