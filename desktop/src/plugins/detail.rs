//! The details of the selected plugin. Another plugin starts at the top, and the last one stays while the panel closes.
//! A host opens the page of the plugin on it. What went wrong there stands below it, with the words of the package manager.
use super::*;

struct Detail {
    store: Entity<Store>,
    last: Option<PluginDetail>,
    scroll: gpui_kit::ScrollHandle,
}

pub(super) fn view(store: Entity<Store>, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        cx.observe(&store.read(cx).features.plugins.clone(), |_: &mut Detail, _, cx| cx.notify())
            .detach();
        Detail {
            store,
            last: None,
            scroll: gpui_kit::ScrollHandle::new(),
        }
    })
    .into()
}

impl Detail {
    fn header(&self, detail: &PluginDetail, cx: &Context<Self>) -> Div {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.plugins.read(cx);
        let items = detail.menu.iter().map(|shown| {
            let (model, id, command) = (f.model.clone(), detail.id.clone(), shown.command);
            let item = ui::MenuItem::new(shown.title.clone(), glyph(command), move |_, _| model.run(id.clone(), command, None));
            let mut item = item.disabled(shown.blocked.is_some());
            item.destructive = shown.danger;
            item
        });
        let more = (!detail.menu.is_empty()).then(|| {
            let trigger = ui::icon_button(t("plugin-view-more"), Glyph::DotsThree, ui::IconButtonSize::Inline)
                .id("plugins-detail-more")
                .frame(m.h24, m.radius)
                .look(ui::IconLook::Tool)
                .trigger(theme);
            ui::menu(items.collect()).build("plugins-detail-menu", trigger, theme)
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(m.h44))
            .pl(px(m.spacing[2]))
            .pr(px(m.h32))
            .gap(px(m.spacing[1]))
            .child(mark(f.icons.get(&detail.id), px(m.icon), theme.color(Icon)))
            .child(
                ui::clipped("plugins-detail-name", detail.name.clone(), theme)
                    .flex_1()
                    .min_w_0()
                    .text_size(px(m.title))
                    .font_weight(ui::SEMIBOLD)
                    .text_color(theme.color(TextEmphasis)),
            )
            .children(more)
    }

    fn buttons(&self, detail: &PluginDetail, cx: &Context<Self>) -> Div {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let model = &s.features.plugins.read(cx).model;
        div()
            .flex()
            .flex_wrap()
            .gap(px(m.spacing[1]))
            .p(px(m.spacing[2]))
            .children(detail.buttons.iter().enumerate().map(|(i, shown)| {
                let button = button(model, &detail.id, None, shown, ui::ControlSize::Regular).id(("plugins-detail-button", i));
                let bare = shown.command == PluginCommand::Uninstall;
                if bare { button } else { button.icon(glyph(shown.command)) }.build(theme)
            }))
    }

    fn host(&self, plugin: &str, host: &PluginHostRow, cx: &Context<Self>) -> Div {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let id = SharedString::from(format!("plugin-host-{}", host.host));
        let (store, plugin_id, connection) = (self.store.clone(), plugin.to_owned(), host.host.clone());
        let (selector, label) = (id.clone(), format!("{} · {}", host.name, host.text));
        let ink = theme.color(if host.alert { ui::Status::Alert.text() } else { TextTertiary });
        let text = ui::clipped("text", host.text.clone(), theme);
        let cells = [
            dot(host.dot, host.busy, theme),
            ui::clipped("name", host.name.clone(), theme).flex_1().min_w_0().into_any_element(),
            text.min_w_0().text_size(px(m.caption)).text_color(ink).into_any_element(),
        ];
        let row = if host.open {
            let row = ui::control(id.clone(), label, theme)
                .debug_selector(move || selector.to_string())
                .w_full()
                .h(px(m.h28))
                .justify_start()
                .gap(px(m.spacing[1]))
                .rounded(px(m.radius))
                .aria_description(t("ui-plugins-open-host"))
                .children(cells)
                .child(ui::leads_on(theme))
                .on_click(move |_, _, cx| {
                    let core = store.read(cx).core().clone();
                    if let Some(jump) = core.open_host_plugin(connection.clone(), plugin_id.clone()) {
                        crate::tunnels::follow(&store, jump, cx)
                    }
                });
            div()
                .mx(px(-m.spacing[1]))
                .child(ui::with_help(row, t("ui-plugins-open-host"), theme).px(px(m.spacing[1])))
                .into_any_element()
        } else {
            div()
                .id(id.clone())
                .debug_selector(move || selector.to_string())
                .role(gpui_kit::Role::Group)
                .aria_label(label)
                .flex()
                .items_center()
                .h(px(m.h28))
                .gap(px(m.spacing[1]))
                .pr(px(m.icon_small + m.spacing[1]))
                .children(cells)
                .into_any_element()
        };
        let model = &s.features.plugins.read(cx).model;
        let retry = host.button.as_ref().map(|shown| {
            let button = button(model, plugin, Some(&host.host), shown, ui::ControlSize::Compact);
            let button = button.id((gpui_kit::ElementId::from(id), "retry")).build(theme);
            div().flex().child(button.description(host.name.clone()))
        });
        if host.note.is_none() && host.raw.is_none() && retry.is_none() {
            return div().child(row);
        }
        let why = [&host.note, &host.raw].into_iter().flatten().map(String::as_str).collect::<Vec<_>>();
        let why = (!host.alert && !why.is_empty()).then(|| why.join(" · "));
        let note = host.note.clone().map(|note| match host.alert {
            true => ui::warning_text("failure", note, theme).into_any_element(),
            false => div().whitespace_normal().child(note).into_any_element(),
        });
        div().child(row).child(
            div()
                .id(SharedString::from(format!("why-{}", host.host)))
                .when_some(why, |e, why| e.role(gpui_kit::Role::Status).aria_label(why))
                .flex()
                .flex_col()
                .gap(px(m.spacing[0]))
                .pl(px(m.spacing[3]))
                .pb(px(m.spacing[1]))
                .text_size(px(m.caption))
                .text_color(theme.color(TextTertiary))
                .children(note)
                .children(host.raw.clone().map(|raw| {
                    let text = base::SelectableText::new(SharedString::from(format!("raw-{}", host.host)), raw);
                    div().whitespace_normal().font_family(theme.terminal_family.clone()).child(text)
                }))
                .children(retry),
        )
    }

    fn hosts(&self, plugin: &str, hosts: &PluginHosts, cx: &Context<Self>) -> ui::DetailSection {
        let theme = self.store.read(cx).theme();
        let note = hosts
            .note
            .clone()
            .map(|text| note(text, theme).text_size(px(theme.metrics.caption)).text_color(theme.color(TextTertiary)));
        let body = div().children(hosts.rows.iter().map(|host| self.host(plugin, host, cx))).children(note);
        let count = (!hosts.rows.is_empty()).then(|| hosts.rows.len().to_string());
        ui::detail_section(&self.store, "plugins-hosts", t("plugin-home-host"), count, body)
    }

    fn themes(&self, themes: &[PluginTheme], cx: &Context<Self>) -> ui::DetailSection {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let swatch = |color: &String| {
            let side = px(m.icon);
            let fill = gpui_kit::Rgba::try_from(color.as_str()).unwrap();
            div()
                .size(side)
                .rounded(px(m.radius_mark))
                .bg(fill)
                .border(px(m.separator))
                .border_color(theme.color(Border))
        };
        let rows = themes.iter().map(|shown| {
            div()
                .flex()
                .items_center()
                .h(px(m.h28))
                .gap(px(m.spacing[0]))
                .child(
                    ui::clipped(SharedString::from(shown.title.clone()), shown.title.clone(), theme)
                        .w(px(m.h44 * 2.))
                        .text_color(theme.color(TextTertiary)),
                )
                .children(shown.colors.iter().map(swatch))
        });
        let count = Some(themes.len().to_string());
        ui::detail_section(&self.store, "plugins-themes", t("ui-plugins-themes"), count, div().children(rows))
    }

    fn terms(
        &self,
        id: &'static str,
        title: String,
        count: Option<String>,
        terms: impl Iterator<Item = (String, String, bool)>,
        cx: &Context<Self>,
    ) -> ui::DetailSection {
        let theme = self.store.read(cx).theme();
        let lines = terms
            .enumerate()
            .map(|(i, (label, text, mono))| ui::key_value_line_with_truncation(format!("{id}-{i}"), label, text, mono, ui::Truncation::Tail, theme));
        ui::detail_section(&self.store, id, title, count, div().children(lines))
    }
}

fn note(text: String, theme: &Theme) -> Div {
    div().py(px(theme.metrics.spacing[0])).whitespace_normal().child(text)
}

fn term(term: &rokan_app::plugins::confirm::PluginTerm) -> (String, String, bool) {
    let text = [Some(&term.text), term.note.as_ref()].into_iter().flatten();
    let text = text.map(String::as_str).collect::<Vec<_>>().join(" · ");
    (term.label.clone(), text, term.mono)
}

impl Render for Detail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let theme = s.theme();
        let now = s.features.plugins.read(cx).view.detail.as_ref();
        if now.is_some_and(|now| self.last.as_ref().is_none_or(|last| last.id != now.id)) {
            self.scroll.set_offset(Default::default())
        }
        crate::dock::keep(&mut self.last, now);
        let Some(detail) = &self.last else { return div() };
        let hosts = detail.hosts.as_ref().filter(|hosts| !hosts.rows.is_empty() || hosts.note.is_some());
        let body = ui::scroll("plugins-detail", div().flex_1().min_h_0(), ui::ScrollAxis::Vertical)
            .handle(&self.scroll)
            .edge_fade(Panel, theme)
            .bg(theme.color(Panel))
            .when(!detail.buttons.is_empty(), |e| e.child(self.buttons(detail, cx)))
            .when(!detail.about.is_empty(), |e| {
                let about = note(detail.about.clone(), theme).text_color(theme.color(TextSecondary));
                e.child(ui::detail_section(&self.store, "plugins-about", t("ui-plugins-about"), None, about))
            })
            .children(hosts.map(|hosts| self.hosts(&detail.id, hosts, cx)))
            .when(!detail.themes.is_empty(), |e| e.child(self.themes(&detail.themes, cx)))
            .when(!detail.commands.is_empty(), |e| {
                let lines = detail.commands.iter().map(|line| (line.name.clone(), line.command.clone(), true));
                let count = Some(detail.commands.len().to_string());
                e.child(self.terms("plugins-commands", t("ui-quick"), count, lines, cx))
            })
            .when(!detail.effects.is_empty(), |e| {
                e.child(self.terms("plugins-effects", detail.effects_title.clone(), None, detail.effects.iter().map(term), cx))
            })
            .when(!detail.facts.is_empty(), |e| {
                e.child(self.terms("plugins-facts", t("ui-plugins-facts"), None, detail.facts.iter().map(term), cx))
            });
        div()
            .flex()
            .flex_col()
            .size_full()
            .debug_selector(|| "plugins-detail".into())
            .text_size(px(theme.metrics.body))
            .child(self.header(detail, cx))
            .child(body)
    }
}
