//! Mirrors ManageToolbar in ManagePage.swift.
use super::*;
#[derive(Default)]
pub struct ManageToolbar {
    pub filters: Option<AnyElement>,
    pub actions: Option<AnyElement>,
}
impl ManageToolbar {
    pub fn view(self, store: &Entity<ManageStore>, theme: &Theme, w: &Window, cx: &App) -> Div {
        let s = store.read(cx);
        let m = &theme.metrics;
        let state = &s.snapshot;
        let inspector_error = s.inspector_error()
            && sheet::root(w, cx)
                .and_then(|sh| sh.read(cx).dock()?.read(cx).open(w, cx)[Dock::Trailing as usize])
                .unwrap_or(false);
        let mac = state.system == ManageSystem::Mac;
        let owner = store.clone();
        let header = ui::panel_header(theme).debug_selector(|| "manage-toolbar".into()).h(px(m.h44));
        let header = if s.section() == ManageSection::Sites {
            header.child(site_tabs(store, theme, cx))
        } else {
            let title = match s.section() {
                ManageSection::Logs if mac => t("ui-manage-log-files"),
                ManageSection::Plugins => s.plugin().map_or_else(String::new, |p| p.name.clone()),
                section => sidebar::title(section),
            };
            header.child(
                div()
                    .id("manage-heading")
                    .min_w_0()
                    .truncate()
                    .role(gpui_kit::Role::Heading)
                    .font_weight(ui::SEMIBOLD)
                    .text_size(px(m.title))
                    .text_color(theme.color(TextEmphasis))
                    .child(title),
            )
        };
        let header = header.children(self.filters).child(div().flex_1()).children(self.actions).child(
            ui::icon_button(t("ui-hosts-refresh"), Glyph::ArrowClockwise, ui::IconButtonSize::Toolbar)
                .animate_icon()
                .id("manage-refresh")
                .look(ui::IconLook::Bare)
                .on_click(move |_, _, cx| {
                    owner.update(cx, |s, cx| {
                        if s.section() == ManageSection::Plugins {
                            s.started(s.model.refresh_plugins(), cx)
                        } else {
                            s.refresh(false, cx)
                        }
                    })
                })
                .build(theme)
                .debug_selector(|| "manage-refresh".into()),
        );
        let info = || common::info_header(theme);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(header)
            .when(mac, |e| e.child(info().child(div().pl(px(m.spacing[0])).child(t("manage-mac-unsupported")))))
            .when(matches!(s.section(), ManageSection::Services | ManageSection::Cron), |e| {
                let mut name = state.name.clone();
                if let Some(version) = &state.agent_version {
                    name.push_str(" · agent ");
                    name.push_str(version)
                }
                e.child(
                    info()
                        .child(div().flex_1().truncate().child(name))
                        .when(s.section() == ManageSection::Services, |e| e.child(t("ui-manage-refresh"))),
                )
            })
            .when(state.truncated, |e| {
                e.child(
                    info()
                        .debug_selector(|| "manage-truncated".into())
                        .text_color(theme.color(TextAlert))
                        .child(t("ui-manage-truncated")),
                )
            })
            .when(!inspector_error, |e| e.children(common::ManageErrorBar::view(store, theme, cx)))
    }
}

fn site_tabs(store: &Entity<ManageStore>, theme: &Theme, cx: &App) -> base::Tabs {
    let s = store.read(cx);
    let mut tabs = base::Tabs::new("site-tabs").flex().flex_none().gap(px(theme.metrics.spacing[3]));
    for (stats, id, key) in [(false, "site-list-tab", "ui-site-tab-sites"), (true, "site-stats-tab", "ui-site-tab-stats")] {
        let owner = store.clone();
        tabs = tabs.child(
            ui::panel_tab(id, ui::Choice::new(t(key)), stats == s.stats.pane.visible, theme).on_click(move |_, _, cx| {
                owner.update(cx, |s, cx| {
                    if stats {
                        let pane = s.model.stats_state();
                        s.local_issue = None;
                        s.model.show_stats(pane.row, pane.range);
                    } else {
                        s.model.hide_stats();
                    }
                    s.sync(s.model.state(), cx)
                })
            }),
        );
    }
    tabs
}
