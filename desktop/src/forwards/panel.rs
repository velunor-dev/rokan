use super::*;
pub(super) fn terminal(store: Entity<Store>, cx: &mut App) -> PanelDef {
    PanelDef {
        count: |s, cx| s.features.forwards.read(cx).snapshot.running,
        summary: |s, cx| {
            Some(rokan_app::i18n::label_count(
                "ui-forwards-running-count".into(),
                s.features.forwards.read(cx).snapshot.running,
            ))
        },
        ..PanelDef::new("forwards", Dock::Bottom, "ui-nav-forwards", page::view(store, Listing::All, cx))
    }
}
