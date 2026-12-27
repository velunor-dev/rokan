//! Mirrors TransfersSidebar.swift. Apply each edit to the latest filter.
use super::*;
use base::input::InputEvent;
use rokan_app::sessions::{SessionStatus, SessionTarget};
fn change(owner: &Entity<TransfersStore>, cx: &mut App, edit: impl FnOnce(&mut TransferFilter)) {
    owner.update(cx, |s, cx| {
        edit(&mut s.header.filter);
        s.model.set_filter(s.header.filter.clone());
        cx.notify()
    })
}
impl Surface {
    pub(super) fn sidebar(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        use TransferScope::*;
        let owner = self.store.read(cx).features.transfers.clone();
        let input = self.filter.get_or_insert_with(|| {
            let label = t("ui-transfers-filter");
            let input = ui::input_state(label.clone(), label, false, w, cx);
            let query = owner.read(cx).header.filter.query.clone();
            ui::fill_input(&input, query, w, cx);
            let model = owner.clone();
            cx.subscribe(&input, move |_, i, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) && !i.read(cx).is_composing() {
                    let q = ui::input_value(&i, cx).to_string();
                    change(&model, cx, |f| f.query = q)
                }
            })
            .detach();
            cx.observe_in(&owner, w, |s, owner, w, cx| {
                let query = &owner.read(cx).header.filter.query;
                if let Some(input) = &s.filter
                    && !input.read(cx).is_composing()
                    && ui::input_value(input, cx).as_ref() != query
                {
                    let query = query.clone();
                    ui::fill_input(input, query, w, cx)
                }
            })
            .detach();
            input
        });
        let h = &owner.read(cx).header;
        let scopes = [
            (All, "ui-transfers-scope-all", h.total, Icon::ListBullets),
            (Running, "ui-transfers-scope-running", h.running, Icon::Play),
            (Queued, "ui-transfers-scope-queued", h.queued, Icon::Clock),
            (Paused, "transfer-status-paused", h.paused, Icon::Pause),
            (Done, "ui-transfers-scope-done", h.done, Icon::Check),
            (Failed, "ui-transfers-scope-failed", h.failed, Icon::Warning),
        ];
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let section = || div().flex().flex_col();
        let mut list = section();
        let glyph = |g| icon(g, px(m.icon_small), theme.color(TextSecondary));
        for (i, (scope, key, n, g)) in scopes.into_iter().enumerate() {
            let f = owner.clone();
            list = list.child(
                ui::sidebar_row(("tr-scope", i), t(key), glyph(g), Some(n.to_string().into()), scope == h.filter.scope, theme)
                    .on_click(move |_, _, cx| change(&f, cx, |filter| filter.scope = scope)),
            )
        }
        let heading = |key| {
            div()
                .px(px(m.spacing[2]))
                .mt(px(m.spacing[3]))
                .flex()
                .items_center()
                .h(px(m.h28))
                .map(ui::heading(theme))
                .child(t(key))
        };
        let mut directions = section();
        for (dir, key, n, g) in [
            (TransferDirection::Download, "ui-transfers-download", h.downloads, Icon::ArrowDown),
            (TransferDirection::Upload, "ui-transfers-upload", h.uploads, Icon::ArrowUp),
        ] {
            let f = owner.clone();
            let active = h.filter.direction == Some(dir);
            directions = directions.child(
                ui::sidebar_row(key, t(key), glyph(g), Some(n.to_string().into()), active, theme)
                    .on_click(move |_, _, cx| change(&f, cx, |filter| filter.direction = (!active).then_some(dir))),
            )
        }
        let mut hosts = section();
        for (i, host) in h.hosts.iter().enumerate() {
            let connected = s
                .sessions()
                .sessions
                .iter()
                .any(|v| v.status == SessionStatus::Connected && matches!(&v.target,SessionTarget::Ssh{connection,..} if connection==&host.connection));
            let f = owner.clone();
            let id = host.connection.clone();
            let active = h.filter.connection.as_ref() == Some(&id);
            hosts = hosts.child(
                ui::sidebar_row(
                    ("tr-host", i),
                    host.name.clone(),
                    if connected {
                        icon(Icon::CircleFill, px(m.icon_small), theme.color(StatusOk))
                    } else {
                        glyph(Icon::Circle)
                    },
                    Some(host.count.to_string().into()),
                    active,
                    theme,
                )
                .on_click(move |_, _, cx| change(&f, cx, |filter| filter.connection = (!active).then(|| id.clone()))),
            )
        }
        list = list
            .child(heading("ui-transfers-direction"))
            .child(directions)
            .child(heading("ui-transfers-hosts"))
            .child(hosts);
        ui::sidebar(ui::sidebar_filter(input, theme).build(), theme).child(
            ui::scroll("tr-filters", div().flex_1(), ui::ScrollAxis::Vertical)
                .edge_fade(Background, theme)
                .child(heading("ui-transfers-status").mt_0())
                .child(list),
        )
    }
}
