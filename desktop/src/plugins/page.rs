//! The page: the toolbar, then the table or what stands in its place. Below the rows stands when the catalog was last read, or
//! that it could not be.
use super::*;

pub(super) struct Page {
    pub store: Entity<Store>,
    pub scroll: gpui_kit::ScrollHandle,
    pub focus: ui::list_nav::ListFocus,
}

pub(super) fn view(store: Entity<Store>, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        cx.observe(&store.read(cx).features.plugins.clone(), |_: &mut Page, _, cx| cx.notify()).detach();
        Page {
            store,
            scroll: gpui_kit::ScrollHandle::new(),
            focus: ui::list_nav::ListFocus::new(cx),
        }
    })
    .into()
}

fn title(filter: PluginFilter) -> String {
    t(match filter {
        PluginFilter::All => "ui-plugins-all",
        PluginFilter::Installed => "plugin-list-installed",
        PluginFilter::Updates => "plugin-list-update",
        PluginFilter::Hosts => "plugin-home-host",
        PluginFilter::Local => "plugin-home-local",
    })
}

impl Page {
    fn toolbar(&self, cx: &Context<Self>) -> Div {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.plugins.read(cx);
        let (owner, check) = (self.store.clone(), f.model.clone());
        div()
            .flex()
            .items_center()
            .flex_none()
            .h(px(m.h44))
            .pl(px(m.spacing[2]))
            .pr(px(m.spacing[1]))
            .gap(px(m.spacing[1]))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.color(TextEmphasis))
                    .text_size(px(m.title))
                    .font_weight(ui::SEMIBOLD)
                    .child(title(f.view.filter)),
            )
            .child(
                ui::button(format!("{}…", t("plugin-list-from-file")), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                    .id("plugins-from-file")
                    .icon(Glyph::FolderPlus)
                    .on_click(move |_, _, cx| PluginsStore::from_file(&owner, cx))
                    .build(theme),
            )
            .when(f.view.catalog, |bar| {
                bar.child(
                    ui::icon_button(t("ui-update-check"), Glyph::ArrowClockwise, ui::IconButtonSize::Toolbar)
                        .id("plugins-check")
                        .frame(m.h32, m.radius)
                        .look(ui::IconLook::Tool)
                        .busy(f.view.checking)
                        .on_click(move |_, _, _| check.check())
                        .build(theme),
                )
            })
    }

    pub(super) fn catalog(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.plugins.read(cx);
        if let Some(issue) = &f.view.issue {
            let model = f.model.clone();
            let mut banner = ui::panel_banner(issue.message.clone(), theme).warning();
            if let Some(detail) = &issue.detail {
                banner = banner.detail(detail.clone())
            }
            let banner = banner.button("plugins-retry", t("ui-retry"), move |_, _, _| model.check());
            let banner = banner.into_element().id("plugins-issue").role(gpui_kit::Role::Status);
            return Some(banner.aria_label(issue.message.clone()).into_any_element());
        }
        let checked = f.view.checked.clone().filter(|_| f.view.catalog)?;
        let line = div()
            .debug_selector(|| "plugins-checked".into())
            .px(px(m.spacing[2]))
            .py(px(m.spacing[2]))
            .text_size(px(m.caption))
            .text_color(theme.color(TextTertiary))
            .child(checked);
        Some(line.into_any_element())
    }
}

impl Render for Page {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.plugins.read(cx);
        let error = f.error.as_ref().map(|error| {
            let error = ui::error_text("plugins-error", error.clone(), theme);
            error.debug_selector(|| "plugins-error".into()).p(px(m.spacing[1]))
        });
        let page = div()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .text_size(px(m.body))
            .text_color(theme.color(Text))
            .child(self.toolbar(cx))
            .children(error);
        match &f.view.empty {
            Some(empty) => page
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(ui::empty_state(None, empty.clone(), None, theme).debug_selector(|| "plugins-empty".into())),
                )
                .children(self.catalog(cx)),
            None => page.child(self.table(w, cx)),
        }
    }
}
