//! Mirrors SettingsSearch.swift. The target is attached for one layout pass.
use super::*;
use rokan_app::settings::{SettingsPlatform, settings_search};

#[derive(Clone)]
pub(super) struct Hit {
    category: usize,
    title: String,
    pub(super) row: Option<String>,
}

impl SettingsView {
    pub(super) fn matches(&self, query: &str, cx: &App) -> Vec<Hit> {
        if query.trim().is_empty() {
            return Vec::new();
        }
        let platform = if cfg!(windows) {
            SettingsPlatform::Windows
        } else {
            SettingsPlatform::Desktop
        };
        let actions = self.listed(cx).into_iter().map(|s| s.action).collect();
        let account = self.store.read(cx).features.cloud.read(cx).snapshot.account_active;
        settings_search(query, platform, actions, account, self.updates.action().is_some())
            .into_iter()
            .filter_map(|hit| {
                let category = SECTIONS.iter().position(|s| s.id == hit.section)?;
                Some(Hit {
                    category,
                    title: hit.title,
                    row: hit.row,
                })
            })
            .collect()
    }

    pub(super) fn open_match(&mut self, hit: Hit, w: &mut Window, cx: &mut Context<Self>) {
        self.change(hit.category, cx);
        if SECTIONS[hit.category].id == keys::SECTION.id {
            self.known_hosts = Some(hit.row.as_deref() == Some("ui-known-hosts"));
        } else {
            self.target = hit.row.map(|id| (id, ScrollAnchor::for_handle(self.scroll.clone())));
        }
        if let Some(input) = &self.search {
            ui::fill_input(input, "", w, cx);
        }
    }
    pub(super) fn anchored(&self, id: &str) -> Div {
        anchored(self.target.as_ref(), id)
    }

    pub(super) fn sidebar(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let language = rokan_app::i18n::current_language();
        if self.search.is_none() || self.language != language {
            let label = t("ui-settings-search");
            let input = ui::input_state(label.clone(), label, false, w, cx);
            cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify()
                }
            })
            .detach();
            ui::on_enter(&input, w, cx, |s, input, _, w, cx| {
                if let Some(hit) = s.matches(&ui::input_value(input, cx), cx).into_iter().next() {
                    s.open_match(hit, w, cx)
                }
            });
            self.search = Some(input);
            self.language = language;
        }
        let input = self.search.as_ref().unwrap();
        let query = ui::input_value(input, cx);
        let focus = w
            .use_keyed_state("settings-categories-focus", cx, |_, cx| ui::list_nav::ListFocus::new(cx))
            .read(cx)
            .clone();
        let theme = self.theme(cx);
        let m = &theme.metrics;
        let browsing = query.trim().is_empty();
        let mut list = ui::list_nav::roving(
            ui::scroll("settings-categories", div().flex_1().min_h_0(), ui::ScrollAxis::Vertical).edge_fade(Panel, theme),
            &focus,
            browsing,
            ui::RowKind::Nav,
            t("ui-nav-settings"),
        )
        .flex()
        .flex_col();
        if browsing {
            for (index, section) in SECTIONS.iter().enumerate() {
                let selected = self.category == index;
                let nav = ui::control(section.id, t(section.title), theme)
                    .selected(selected)
                    .w_full()
                    .h(px(m.h32))
                    .flex_none()
                    .justify_start()
                    .px(px(m.spacing[2]))
                    .rounded(px(m.radius))
                    .when(selected, |b| b.font_weight(ui::MEDIUM).text_color(theme.color(TextEmphasis)));
                let nav = ui::list_nav::rove(ui::selectable(nav, selected, ui::RowKind::Nav, theme), selected, &focus)
                    .child(t(section.title))
                    .on_click(cx.listener(move |s, _, _, cx| s.change(index, cx)));
                list = list.child(ui::sliding_row("settings-category", index, Some(self.category), nav, theme).geometry(m.h32, 0., m.radius));
            }
        } else {
            let hits = self.matches(&query, cx);
            if hits.is_empty() {
                list = list.child(div().p(px(m.spacing[2])).text_color(theme.color(TextTertiary)).child(t("ui-search-empty")))
            }
            for (i, hit) in hits.into_iter().enumerate() {
                let row = ui::control(("settings-hit", i), hit.title.clone(), theme)
                    .w_full()
                    .flex_none()
                    .min_h(px(m.h32))
                    .px(px(m.spacing[2]))
                    .gap(px(m.spacing[1]))
                    .rounded(px(m.radius))
                    .hover(|s| s.bg(theme.color(HoverRow)))
                    .child(div().flex_1().child(hit.title.clone()))
                    .when(hit.row.is_some(), |b| {
                        b.child(
                            div()
                                .text_size(px(m.caption))
                                .text_color(theme.color(TextTertiary))
                                .child(t(SECTIONS[hit.category].title)),
                        )
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.open_match(hit.clone(), w, cx)));
                list = list.child(row);
            }
        }
        div()
            .flex()
            .flex_col()
            .h_full()
            .flex_none()
            .w(px(m.sidebar_width))
            .p(px(m.spacing[1]))
            .bg(theme.color(Panel))
            .border_r(px(m.separator))
            .border_color(theme.color(Separator))
            .child(
                div().id("settings-search").mb(px(m.spacing[3])).child(
                    ui::text_input(input, theme)
                        .icon(Glyph::MagnifyingGlass)
                        .on_escape(cx.listener(|s, _, w, cx| {
                            if let Some(input) = &s.search
                                && !ui::input_value(input, cx).is_empty()
                            {
                                ui::fill_input(input, "", w, cx);
                                cx.stop_propagation()
                            }
                        }))
                        .build(),
                ),
            )
            .child(list.on_key_down(cx.listener(move |s, e: &gpui_kit::KeyDownEvent, w, cx| {
                if let Some(n) = ui::arrows(Some(s.category), SECTIONS.len()).focus(focus.row()).key(e, w, cx) {
                    s.change(n, cx)
                }
            })))
            .child(
                div()
                    .p(px(m.spacing[2]))
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(t("ui-settings-immediate")),
            )
    }
}

pub(super) fn anchored(target: Option<&(String, ScrollAnchor)>, id: &str) -> Div {
    let target = target.filter(|(name, _)| name == id);
    div().when_some(target, |d, (_, a)| {
        d.child(div().id("settings-target").absolute().top_0().left_0().anchor_scroll(Some(a.clone())))
    })
}
