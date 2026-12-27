//! Mirrors ForwardsPageModel and ForwardKinds in RokanViews/Forwards/ForwardsPage.swift.
use super::*;

pub(super) struct Page {
    pub store: Entity<Store>,
    pub list: Listing,
    pub scroll: base::VirtualListScrollHandle,
    pub selected: Option<String>,
    pub preview: Option<(String, f32)>,
    pub focus: ui::list_nav::ListFocus,
}

pub(super) fn view(store: Entity<Store>, list: Listing, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        cx.observe(&store.read(cx).features.forwards.clone(), |_: &mut Page, _, cx| cx.notify())
            .detach();
        cx.subscribe(&store, |_: &mut Page, _, _: &crate::bridge::SettingsChanged, cx| cx.notify())
            .detach();
        Page {
            store,
            list,
            scroll: base::VirtualListScrollHandle::new(),
            selected: None,
            preview: None,
            focus: ui::list_nav::ListFocus::new(cx),
        }
    })
    .into()
}

pub(super) fn diagram(from: ForwardNode, to: ForwardNode, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let node = |node: ForwardNode| {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .p(px(m.spacing[1] - m.separator))
            .rounded(px(m.radius))
            .border(px(m.separator))
            .border_color(theme.color(Border))
            .child(div().truncate().font_weight(ui::SEMIBOLD).child(node.title))
            .child(
                div()
                    .font_family(theme.terminal_family.clone())
                    .text_size(px(m.count))
                    .line_height(px(m.icon_small))
                    .text_color(theme.color(TextTertiary))
                    .truncate()
                    .child(node.address),
            )
    };
    div()
        .flex()
        .items_center()
        .gap(px(m.spacing[1]))
        .child(node(from))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .text_size(px(m.caption))
                .text_color(theme.color(TextTertiary))
                .child("SSH")
                .child(icon(Glyph::ArrowRight, px(m.icon_small), theme.color(Icon))),
        )
        .child(node(to))
}

impl Page {
    fn kinds(&self, theme: &Theme) -> ui::DetailSection {
        let m = &theme.metrics;
        let body = div().flex().gap(px(m.separator)).bg(theme.color(Separator)).children(KINDS.map(|kind| {
            let (flag, key, about) = kind_info(kind);
            let node = |title: String, address: &str| ForwardNode {
                title,
                address: address.into(),
            };
            let local = |address| node(t("ui-forward-node-local"), address);
            let remote = |address| node(t("ui-forward-node-remote"), address);
            let (from, to) = match kind {
                Kind::Local => (local("127.0.0.1:8080"), remote("127.0.0.1:8080")),
                Kind::Remote => (remote("0.0.0.0:9000"), local("127.0.0.1:3000")),
                Kind::Dynamic => (local("127.0.0.1:1080"), remote(&t("ui-forward-node-exit"))),
            };
            div()
                .flex_1()
                .min_w_0()
                .bg(theme.color(Background))
                .flex()
                .flex_col()
                .line_height(px(m.spacing[3]))
                .p(px(m.spacing[2]))
                .gap(px(m.spacing[2]))
                .child(
                    div().flex().gap(px(m.spacing[1])).child(div().font_weight(ui::SEMIBOLD).child(t(key))).child(
                        div()
                            .font_family(theme.terminal_family.clone())
                            .text_size(px(m.caption))
                            .text_color(theme.color(TextTertiary))
                            .child(flag),
                    ),
                )
                .child(div().text_color(theme.color(TextSecondary)).child(t(about)))
                .child(diagram(from, to, theme))
        }));
        ui::detail_section(&self.store, "forwards-kinds", t("ui-forward-types"), None, body).flush()
    }
}
impl Render for Page {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.list == Listing::Page;
        if page {
            let model = self.store.read(cx).core().forwards();
            w.use_keyed_state("forwards-reload", cx, |_, cx| {
                cx.spawn(async move |_, _| {
                    let _ = model.reload().await;
                })
                .detach()
            });
        }
        let s = self.store.read(cx);
        let width = crate::sheet::root(w, cx)
            .and_then(|r| r.read(cx).dock().map(|d| d.read(cx).center_width(w, cx)))
            .unwrap_or_else(|| crate::frame::inner_size(w).width.into());
        let f = s.features.forwards.read(cx);
        let snap = &f.snapshot;
        let loading = snap.loading;
        let empty = snap.total == 0;
        let matched = !snap.rows.is_empty() || !page;
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.forwards.read(cx);
        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .text_size(px(m.body))
            .text_color(theme.color(Text));
        if page {
            root = root.child(self.toolbar(width, cx))
        }
        if loading {
            root = root.child(div().flex_1())
        } else if empty {
            let empty = ui::empty_state(None, t("ui-forwards-empty"), None, theme)
                .size_full()
                .debug_selector(move || if page { "forwards-empty".into() } else { "forwards-panel-empty".into() })
                .gap(px(m.spacing[3]))
                .when(page, |e| e.child(toolbar::create("forwards-empty-new", f, theme)));
            root = root.child(self.rows(false, cx).child(empty))
        } else if !matched {
            let model = f.model.clone();
            let empty = ui::empty_state(None, t("ui-forwards-no-match"), None, theme)
                .size_full()
                .gap(px(m.spacing[2]))
                .child(
                    ui::button(t("ui-clear-filter"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                        .on_click(move |_, _, _| model.set_filter(Default::default()))
                        .build(theme),
                );
            root = root.child(self.rows(false, cx).child(empty))
        } else {
            root = root.child(self.table(width, w, cx))
        }
        let s = self.store.read(cx);
        let f = s.features.forwards.read(cx);
        if let Some(error) = f.error.text().or(f.snapshot.refresh_error.as_ref()) {
            root = root.child(ui::error_text("forwards-error", error.clone(), s.theme()))
        }
        if page {
            root = root.child(self.kinds(s.theme()))
        }
        root
    }
}
