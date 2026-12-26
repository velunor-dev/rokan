//! Mirrors RokanKit/ForwardsStore.swift. Editing pulses do not change the list version.
use super::*;
use crate::bridge::Pulse;
use rokan_app::app::AppError;

pub struct ForwardsStore {
    pub snapshot: ForwardsSnapshot,
    pub(super) model: Arc<Forwards>,
    pub(super) error: crate::lock::Failure,
}

pub fn new(core: Arc<rokan_app::app::App>, pulse: Entity<Pulse>, cx: &mut App) -> Entity<ForwardsStore> {
    let model = core.forwards();
    cx.new(|cx| {
        cx.observe(&pulse, |s: &mut ForwardsStore, _, cx| {
            if s.model.presentation().list_version != s.snapshot.list_version {
                s.snapshot = s.model.state();
                cx.notify()
            }
        })
        .detach();
        ForwardsStore {
            snapshot: model.state(),
            model,
            error: Default::default(),
        }
    })
}

impl ForwardsStore {
    pub(super) fn run(entity: &Entity<Self>, cx: &mut App, work: impl Future<Output = Result<(), AppError>> + 'static) {
        entity.update(cx, |s, cx| crate::lock::report(s, |s| &mut s.error, |_| true, work, cx))
    }
}

pub(super) fn listing(snapshot: &ForwardsSnapshot, list: Listing) -> (&[ForwardRow], &[ForwardSection], Option<&str>) {
    match list {
        Listing::Page => (&snapshot.rows, &snapshot.sections, snapshot.selection.as_deref()),
        Listing::All => (&snapshot.all_rows, &snapshot.all_sections, snapshot.panel_selection.as_deref()),
    }
}
