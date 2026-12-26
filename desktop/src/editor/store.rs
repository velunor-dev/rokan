use crate::bridge::Pulse;
use gpui_kit::{App, AppContext as _, Entity};
use std::sync::Arc;
pub struct EditorStore {
    pub(super) opening: bool,
}
pub fn new(_core: Arc<rokan_app::app::App>, _pulse: Entity<Pulse>, cx: &mut App) -> Entity<EditorStore> {
    cx.new(|_| EditorStore { opening: false })
}
