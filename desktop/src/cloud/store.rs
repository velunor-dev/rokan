//! Cache a single presentation snapshot per cloud pulse. Shot data never enters the core.
use crate::bridge::Pulse;
use gpui_kit::{App, AppContext as _, Entity};
use rokan_app::cloud::CloudSnapshot;
use std::sync::Arc;
pub struct CloudStore {
    pub(crate) snapshot: CloudSnapshot,
    #[cfg(windows)]
    pub(super) real: bool,
    pub(super) preview: bool,
}
pub fn new(core: Arc<rokan_app::app::App>, pulse: Entity<Pulse>, _real: bool, cx: &mut App) -> Entity<CloudStore> {
    let cloud = core.cloud();
    cx.new(|cx| {
        let snapshot = cloud.snapshot();
        cx.observe(&pulse, move |s: &mut CloudStore, _, cx| {
            if !s.preview {
                s.snapshot = cloud.snapshot();
                cx.notify()
            }
        })
        .detach();
        CloudStore {
            snapshot,
            #[cfg(windows)]
            real: _real,
            preview: false,
        }
    })
}
