//! Mirrors RokanViews/Forwards/ForwardsToolbar.swift.
use super::*;
const SCOPES: [(ForwardScope, &str); 4] = [
    (ForwardScope::All, "ui-forwards-scope-all"),
    (ForwardScope::Running, "ui-forwards-scope-running"),
    (ForwardScope::Stopped, "ui-forwards-scope-stopped"),
    (ForwardScope::Failed, "ui-forwards-scope-failed"),
];

pub(super) fn create(id: &'static str, f: &ForwardsStore, theme: &Theme) -> ui::ButtonFace {
    let connection = f.snapshot.new_connection.clone();
    ui::button(t("ui-forward-new"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
        .id(id)
        .icon(Glyph::Plus)
        .on_click(move |_, w, cx| {
            w.dispatch_action(
                Box::new(crate::shortcuts::NewForward {
                    connection: connection.clone(),
                }),
                cx,
            )
        })
        .build(theme)
}
pub(super) fn tool(id: &'static str, label: &str, glyph: Glyph, side: f32, theme: &Theme) -> ui::IconButton {
    ui::icon_button(t(label), glyph, ui::IconButtonSize::Inline)
        .id(id)
        .frame(side, theme.metrics.radius)
        .look(ui::IconLook::Tool)
}
impl page::Page {
    pub(super) fn toolbar(&self, width: f32, cx: &Context<Self>) -> Div {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.forwards.read(cx);
        let snap = &f.snapshot;
        let c = &snap.chips;
        let counts = [c.all, c.running, c.stopped, c.failed];
        let model = f.model.clone();
        let pick = move |n: usize| {
            let mut filter = model.state().filter;
            filter.scope = SCOPES[n].0;
            model.set_filter(filter)
        };
        let selected = snap.filter.scope as usize;
        let mut bar = div()
            .flex()
            .items_center()
            .flex_none()
            .h(px(m.h44))
            .px(px(m.spacing[3]))
            .gap(px(m.spacing[2]))
            .child(
                div()
                    .truncate()
                    .text_color(theme.color(TextEmphasis))
                    .text_size(px(m.title))
                    .child(t("ui-nav-forwards")),
            );
        if width >= m.sheet_width {
            let choices = SCOPES
                .iter()
                .zip(counts)
                .map(|((_, key), n)| ui::Choice::new(t(key)).detail(n.to_string()))
                .collect();
            bar = bar.child(ui::seg_control(
                "forward-scope",
                choices,
                selected,
                ui::ControlSize::Regular,
                theme,
                move |n, _, _| pick(*n),
            ))
        } else {
            let items = SCOPES
                .iter()
                .zip(counts)
                .enumerate()
                .map(|(i, ((_, key), n))| {
                    let pick = pick.clone();
                    ui::MenuItem::choice(format!("{} {n}", t(key)), i == selected, move |_, _| pick(i))
                })
                .collect();
            bar = bar.child(ui::menu(items).selected(selected).build(
                "scope-menu",
                tool("forwards-filter", "ui-panel-filter", Glyph::Funnel, m.h32, theme).trigger(theme),
                theme,
            ))
        }
        let store = self.store.clone();
        let mut start = ui::MenuItem::new(t("ui-forwards-start-all"), Glyph::Play, move |_, cx| {
            let feature = store.read(cx).features.forwards.clone();
            let model = feature.read(cx).model.clone();
            ForwardsStore::run(&feature, cx, async move { model.start_all().await })
        })
        .disabled(snap.startable == 0);
        start.id = Some("forwards-start-all".into());
        let store = self.store.clone();
        let mut stop = ui::MenuItem::new(format!("{}…", t("ui-forwards-stop-all")), Glyph::Stop, move |w, cx| {
            actions::confirm(&store, None, w, cx)
        })
        .disabled(snap.active == 0);
        stop.id = Some("forwards-stop-all".into());
        stop.destructive = true;
        bar.child(div().flex_1())
            .child(create("forwards-new", f, theme))
            .child(ui::menu(vec![start, stop]).build(
                "all-menu",
                tool("forwards-more", "ui-more", Glyph::DotsThree, m.h32, theme).trigger(theme),
                theme,
            ))
    }
}
