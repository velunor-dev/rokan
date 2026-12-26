//! Mirrors ManageSidebar in ManagePage.swift.
use super::*;
pub(super) const IDS: [&str; 8] = [
    "manage-services",
    "manage-cron",
    "manage-logs",
    "manage-firewall",
    "manage-security",
    "manage-sites",
    "manage-certs",
    "manage-plugins",
];
pub(crate) fn title(section: ManageSection) -> String {
    t([
        "ui-manage-services",
        "ui-manage-cron",
        "ui-manage-logs",
        "ui-fw",
        "ui-sec-title",
        "ui-sites",
        "ui-certs",
        "plugin-view-section",
    ][section as usize])
}

pub(crate) fn panel(root: Entity<Store>, cx: &mut App) -> AnyView {
    sidebar(root, false, cx)
}
pub(crate) fn compact(root: Entity<Store>, cx: &mut App) -> AnyView {
    sidebar(root, true, cx)
}
fn sidebar(root: Entity<Store>, compact: bool, cx: &mut App) -> AnyView {
    cx.new(|cx| Sidebar {
        root,
        compact,
        focus: std::array::from_fn(|_| cx.focus_handle()),
    })
    .into()
}
struct Sidebar {
    root: Entity<Store>,
    compact: bool,
    focus: [gpui_kit::FocusHandle; 8],
}
impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = self.root.read(cx);
        let store = &root.features.manage;
        let s = store.read(cx);
        let theme = root.theme();
        let m = &theme.metrics;
        let compact = self.compact;
        let host = &s.snapshot.connection;
        let selected = !host.is_empty();
        let name = if selected { s.snapshot.name.clone() } else { t("ui-manage-choose") };
        let mut user = String::new();
        let mut items = vec![];
        for h in &s.targets {
            let id = h.id.clone();
            let current = h.id == *host;
            if current {
                user = h.user.clone()
            }
            let store = store.clone();
            let mut item = ui::MenuItem::choice(h.name.clone(), current, move |_, cx| {
                store.update(cx, |s, cx| s.jump(id.clone(), s.section(), cx))
            });
            item.shortcut = Some(h.user.clone());
            items.push(item);
        }
        let hint = if user.is_empty() { name.clone() } else { format!("{name} · {user}") };
        let status = if s.snapshot.status == ManageStatus::Disconnected {
            ui::Status::Offline
        } else {
            ui::Status::Ok
        };
        let picker = ui::control("manage-host", hint.clone(), theme)
            .debug_selector(|| "manage-host".into())
            .disabled(items.is_empty())
            .relative()
            .h(px(m.h32))
            .rounded(px(m.radius))
            .gap(px(m.spacing[0]));
        let picker = if compact {
            picker
                .w(px(36.))
                .bg(theme.color(PanelRaised))
                .text_size(px(m.caption))
                .font_weight(ui::SEMIBOLD)
                .when(selected, |e| {
                    let side = m.spacing[1] * 1.5;
                    let inset = 5. - (side - m.spacing[1]) / 2.;
                    e.child(name.chars().next().unwrap_or_default().to_uppercase().to_string()).child(
                        div()
                            .absolute()
                            .bottom(px(inset))
                            .right(px(inset))
                            .debug_selector(|| "manage-host-dot".into())
                            .child(ui::status_dot("host-status", status, theme).size(px(side))),
                    )
                })
                .when(!selected, |e| e.child(icon(Glyph::HardDrives, px(m.icon), theme.color(Icon))))
                .map(|e| ui::with_help(e, hint, theme))
        } else {
            let name = gpui_kit::SharedString::from(name);
            let text = div().debug_selector(|| "manage-host-name".into()).child(name.clone());
            let label = ui::middle_text(name, px(m.body), false, text);
            picker
                .flex_1()
                .w_full()
                .min_w_0()
                .justify_start()
                .bg(theme.color(Field))
                .px(px(m.spacing[1]))
                .when(selected, |e| e.child(ui::status_dot("host-status", status, theme)))
                .child(label.flex_1())
                .when(!user.is_empty(), |e| {
                    e.child(div().truncate().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(user))
                })
                .child(icon(Glyph::CaretDown, px(m.icon_small), theme.color(Icon)))
        };
        let mut menu = ui::menu(items).action("manage-host-menu", picker, theme);
        menu.fit = true;
        let mut body = div().size_full().flex().flex_col().text_size(px(m.body)).text_color(theme.color(Text));
        body = if compact {
            body.items_center()
                .pt(px(m.spacing[1]))
                .child(menu)
                .child(div().w(px(m.h28)).h(px(m.separator)).my(px(m.spacing[0])).bg(theme.color(Separator)))
        } else {
            body.child(
                ui::panel_header(theme)
                    .h(px(m.h44))
                    .pr(px(m.spacing[0] + m.h24 + m.spacing[3]))
                    .child(div().flex_1().min_w_0().child(menu)),
            )
        };
        let sections = &s.snapshot.sections;
        let current = sections.iter().position(|&section| selected && section == s.section());
        let order: std::rc::Rc<[gpui_kit::FocusHandle]> = sections.iter().map(|&section| self.focus[section as usize].clone()).collect();
        let (height, gap) = if compact { (32., 2.) } else { (m.h28, 0.) };
        let mut list = div()
            .flex()
            .flex_col()
            .when(!selected, |e| e.opacity(m.disabled_opacity))
            .gap(px(gap))
            .when(!compact, |e| e.p(px(m.spacing[1])));
        for (index, &section) in sections.iter().enumerate() {
            let i = section as usize;
            let id = IDS[i];
            let glyph = [
                Glyph::Power,
                Glyph::Clock,
                Glyph::TextAlignLeft,
                Glyph::Shield,
                Glyph::ShieldCheck,
                Glyph::Globe,
                Glyph::SealCheck,
                Glyph::Puzzle,
            ][i];
            let badge = s.snapshot.counts.iter().find(|c| c.section == section);
            let count = badge.and_then(|c| c.count);
            let text = title(section);
            let label = count.map_or_else(|| text.clone(), |n| format!("{text} · {n}"));
            let active = selected && section == s.section();
            let alert = badge.is_some_and(|c| c.alert);
            let store = store.clone();
            let order = order.clone();
            let button = ui::control(id, label.clone(), theme)
                .debug_selector(move || id.into())
                .selected(active)
                .disabled(!selected)
                .track_focus(&self.focus[i])
                .relative()
                .h(px(height))
                .rounded(px(m.radius));
            let button = ui::selectable(button, active, ui::RowKind::Nav, theme)
                .on_key_down(move |ev, w, cx| {
                    if let Some(p) = ui::arrows(Some(index), order.len()).key(ev, w, cx) {
                        order[p].focus(w, cx)
                    }
                })
                .on_click(move |_, _, cx| store.update(cx, |s, cx| s.set_section(section, cx)));
            let mark = |size, ink| {
                let ink = theme.color(ink);
                if selected {
                    ui::HoverPart::Icon(ui::AnimatedIcon { glyph, size, ink, lit: None }).into_any_element()
                } else {
                    icon(glyph, px(size), ink).into_any_element()
                }
            };
            let button = button.when(selected, |b| b.child(ui::RowHover));
            let row = |b| ui::sliding_row("manage-section", index, current, b, theme).geometry(height, gap, m.radius);
            list = if compact {
                let b = button
                    .w(px(36.))
                    .child(mark(m.icon, if active { TextEmphasis } else { TextSecondary }))
                    .when(alert, |e| {
                        e.child(
                            div()
                                .absolute()
                                .top(px(6.))
                                .right(px(6.))
                                .size(px(6.))
                                .rounded_full()
                                .bg(theme.color(StatusWarn)),
                        )
                    });
                list.child(row(ui::with_help(b, label, theme)))
            } else {
                list.child(row(button
                    .w_full()
                    .px(px(m.spacing[2]))
                    .child(mark(m.icon_small, TextTertiary))
                    .justify_start()
                    .gap(px(m.spacing[1]))
                    .child(div().flex_1().truncate().child(text))
                    .when_some(count, |e, n| {
                        e.child(
                            div()
                                .text_size(px(m.caption))
                                .when(alert, |e| e.debug_selector(move || format!("{id}-alert")))
                                .text_color(theme.color(if alert { TextAlert } else { TextTertiary }))
                                .child(n.to_string()),
                        )
                    })))
            }
        }
        body.child(list)
    }
}
