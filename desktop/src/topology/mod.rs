//! The forwards between hosts as a graph, the third mode of the overview. The core decides which hosts and lines there are,
//! words them and places them; what is here measures the texts, draws, and holds the focus, the scroll positions, the
//! point under the pointer and a drag under way.
use crate::{
    bridge::Store,
    icons::{icon, logo},
    overview::note_bar,
    route::spoken,
    theme::{Theme, ThemeColorName::*},
    ui,
};
use gpui_kit::{App, Context, Div, Entity, Hsla, Pixels, Point, SharedString, Window, canvas, div, point, prelude::*, px, size};
use rokan_app::{app::ModelId, icons::Icon as Glyph, tunnels::*};
use std::{rc::Rc, sync::Arc};

mod drag;
mod face;
pub(crate) mod inspector;
mod lines;
pub(crate) mod shot;
pub(crate) mod view;

pub(crate) use face::{Edge, face, outline};

#[cfg(test)]
mod tests;
