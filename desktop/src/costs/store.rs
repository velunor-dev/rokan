//! The model says that it changed for every keystroke in a dialog as well, but keeps its version then. The page is read
//! and drawn again only for a new version.
use super::*;
use crate::bridge::Pulse;
use gpui_kit::Subscription;
use rokan_app::app::AppError;

pub struct CostsStore {
    pub snapshot: CostsSnapshot,
    pub(super) model: Arc<Costs>,
    pub(super) error: crate::lock::Failure,
    pub(super) waiting: Option<Subscription>,
}

pub fn new(core: Arc<rokan_app::app::App>, pulse: Entity<Pulse>, cx: &mut App) -> Entity<CostsStore> {
    let model = core.costs();
    cx.new(|cx| {
        cx.observe(&pulse, |s: &mut CostsStore, _, cx| {
            if s.model.version() != s.snapshot.version {
                s.snapshot = s.model.state();
                cx.notify()
            }
        })
        .detach();
        CostsStore {
            snapshot: model.state(),
            model,
            error: Default::default(),
            waiting: None,
        }
    })
}

impl CostsStore {
    pub(super) fn run(entity: &Entity<Self>, cx: &mut App, work: impl Future<Output = Result<(), AppError>> + 'static) {
        entity.update(cx, |s, cx| crate::lock::report(s, |s| &mut s.error, |_| true, work, cx))
    }
}
