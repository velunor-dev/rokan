//! Mirrors ManageSidebar in ManagePage.swift: the sections, and on a Linux host its plugins below them. Both groups are one
//! list for the arrow keys, but each slides its own selection, as the heading between them breaks the rhythm of the rows.
//! Plugins are installed on the page of all plugins, which the plus of the heading and the row of an empty group open.
use super::*;
use gpui_kit::SharedString;
pub(super) const IDS: [&str; 7] = [
    "manage-services",
    "manage-cron",
    "manage-logs",
    "manage-firewall",
    "manage-security",
    "manage-sites",
    "manage-certs",
];
const GLYPHS: [Glyph; 7] = [
    Glyph::Power,
    Glyph::Clock,
    Glyph::TextAlignLeft,
    Glyph::Shield,
    Glyph::ShieldCheck,
    Glyph::Globe,
    Glyph::SealCheck,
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
    ][section as usize])
}

pub(crate) fn panel(root: Entity<Store>, cx: &mut App) -> AnyView {
    sidebar(root, false, cx)
}
pub(crate) fn compact(root: Entity<Store>, cx: &mut App) -> AnyView {
    sidebar(root, true, cx)
}
fn sidebar(root: Entity<Store>, compact: bool, cx: &mut App) -> AnyView {
    cx.new(|_| Sidebar { root, compact, focus: vec![] }).into()
}
struct Sidebar {
    root: Entity<Store>,
    compact: bool,
    focus: Vec<gpui_kit::FocusHandle>,
}
enum Mark {
    Section(Glyph),
    Plugin(Option<SharedString>),
    Add,
}
struct Entry {
    id: SharedString,
    title: String,
    mark: Mark,
    detail: Option<String>,
    busy: bool,
    alert: bool,
    active: bool,
    open: Box<dyn Fn(&mut App)>,
}
impl Sidebar {
    fn sections(&self, cx: &Context<Self>) -> Vec<Entry> {
        let store = &self.root.read(cx).features.manage;
        let s = store.read(cx);
        let entry = |&section: &ManageSection| {
            let badge = s.snapshot.counts.iter().find(|c| c.section == section);
            let store = store.clone();
            Entry {
                id: IDS[section as usize].into(),
                title: title(section),
                mark: Mark::Section(GLYPHS[section as usize]),
                detail: badge.and_then(|c| c.count).map(|n| n.to_string()),
                busy: false,
                alert: badge.is_some_and(|c| c.alert),
                active: !s.snapshot.connection.is_empty() && section == s.section(),
                open: Box::new(move |cx| store.update(cx, |s, cx| s.set_section(section, cx))),
            }
        };
        s.snapshot.sections.iter().map(entry).collect()
    }

    fn plugins(&self, cx: &Context<Self>) -> Vec<Entry> {
        let store = &self.root.read(cx).features.manage;
        let s = store.read(cx);
        let entry = |p: &PluginNav| {
            let (store, id) = (store.clone(), p.id.clone());
            Entry {
                id: format!("manage-plugin-{}", p.id).into(),
                title: p.name.clone(),
                mark: Mark::Plugin(s.plugin_icons.get(&p.id).cloned()),
                detail: p.mark.clone(),
                busy: p.busy,
                alert: p.alert,
                active: p.selected,
                open: Box::new(move |cx| store.update(cx, |m, cx| m.started(m.model.select_plugin(Some(id.clone())), cx))),
            }
        };
        s.snapshot.plugins_nav.iter().map(entry).collect()
    }

    fn row(&self, entry: Entry, index: usize, order: std::rc::Rc<[gpui_kit::FocusHandle]>, theme: &Theme, enabled: bool) -> base::Button {
        let m = &theme.metrics;
        let compact = self.compact;
        let label = entry
            .detail
            .as_ref()
            .map_or_else(|| entry.title.clone(), |detail| format!("{} · {detail}", entry.title));
        let selector = entry.id.clone();
        let button = ui::control(entry.id.clone(), label.clone(), theme)
            .debug_selector(move || selector.to_string())
            .selected(entry.active)
            .disabled(!enabled)
            .track_focus(&self.focus[index])
            .relative()
            .h(px(if compact { 32. } else { m.h28 }))
            .rounded(px(m.radius));
        let open = entry.open;
        let button = ui::selectable(button, entry.active, ui::RowKind::Nav, theme)
            .on_key_down(move |ev, w, cx| {
                if let Some(p) = ui::arrows(Some(index), order.len()).key(ev, w, cx) {
                    order[p].focus(w, cx)
                }
            })
            .on_click(move |_, _, cx| open(cx))
            .when(enabled, |b| b.child(ui::RowHover));
        let (size, ink) = match (compact, entry.active) {
            (true, true) => (m.icon, TextEmphasis),
            (true, false) => (m.icon, TextSecondary),
            _ => (m.icon_small, TextTertiary),
        };
        let ink = theme.color(ink);
        let mark = match entry.mark {
            _ if compact && entry.busy => ui::spinner(theme).into_any_element(),
            Mark::Section(glyph) if enabled => ui::HoverPart::Icon(ui::AnimatedIcon { glyph, size, ink, lit: None }).into_any_element(),
            Mark::Section(glyph) => icon(glyph, px(size), ink).into_any_element(),
            Mark::Plugin(path) => crate::plugins::mark(path.as_ref(), px(size), ink).into_any_element(),
            Mark::Add => icon(Glyph::Plus, px(size), ink).into_any_element(),
        };
        if compact {
            let button = button.w(px(36.)).child(mark).when(entry.alert, |e| {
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
            return ui::with_help(button, label, theme);
        }
        let id = entry.id;
        button
            .w_full()
            .px(px(m.spacing[2]))
            .child(mark)
            .justify_start()
            .gap(px(m.spacing[1]))
            .child(div().flex_1().truncate().child(entry.title))
            .when(entry.busy, |e| e.child(ui::spinner(theme)))
            .when_some(entry.detail.filter(|_| !entry.busy), |e, detail| {
                e.child(
                    div()
                        .flex_none()
                        .text_size(px(m.caption))
                        .when(entry.alert, |e| e.debug_selector(move || format!("{id}-alert")))
                        .text_color(theme.color(if entry.alert { TextAlert } else { TextTertiary }))
                        .child(detail),
                )
            })
    }

    fn list(&self, sections: Vec<Entry>, plugins: Vec<Entry>, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let compact = self.compact;
        let s = self.root.read(cx).features.manage.read(cx);
        let enabled = !s.snapshot.connection.is_empty();
        let (height, gap) = if compact { (32., 2.) } else { (m.h28, 0.) };
        let start = sections.len();
        let order: &std::rc::Rc<[gpui_kit::FocusHandle]> = &self.focus.as_slice().into();
        let group = |id: &'static str, start: usize, entries: Vec<Entry>| {
            let current = entries.iter().position(|entry| entry.active);
            let rows = entries.into_iter().enumerate().map(move |(i, entry)| {
                let row = self.row(entry, start + i, order.clone(), theme, enabled);
                ui::sliding_row(id, i, current, row, theme).geometry(height, gap, m.radius)
            });
            div().flex().flex_col().gap(px(gap)).children(rows)
        };
        let list = div()
            .flex()
            .flex_col()
            .when(compact, |e| e.items_center())
            .when(!enabled, |e| e.opacity(m.disabled_opacity))
            .child(group("manage-section", 0, sections));
        if plugins.is_empty() {
            return list;
        }
        let list = if compact {
            list.child(line(theme))
        } else {
            let root = self.root.clone();
            let add = ui::icon_button(install(), Glyph::Plus, ui::IconButtonSize::Inline)
                .id("manage-plugins-add")
                .look(ui::IconLook::Tool)
                .on_click(move |_, _, cx| add(&root, cx))
                .build(theme);
            let title = div().flex_1().min_w_0().truncate().child(t("plugin-view-section"));
            let heading = div().flex().items_center().h(px(m.h40)).pl(px(m.spacing[2])).pr(px(m.spacing[0]));
            list.child(heading.child(ui::heading(theme)(title)).child(add))
        };
        list.child(group("manage-plugin", start, plugins))
    }
}
fn install() -> String {
    format!("{}…", t("plugin-task-label-install"))
}
fn add(root: &Entity<Store>, cx: &App) {
    let root = root.read(cx);
    root.core().open_plugins(root.features.manage.read(cx).snapshot.connection.clone())
}
fn line(theme: &Theme) -> Div {
    let m = &theme.metrics;
    div().w(px(m.h28)).h(px(m.separator)).my(px(m.spacing[0])).bg(theme.color(Separator))
}
impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sections = self.sections(cx);
        let snapshot = &self.root.read(cx).features.manage.read(cx).snapshot;
        let mut plugins = vec![];
        if snapshot.status == ManageStatus::Available && snapshot.system == ManageSystem::Linux {
            plugins = self.plugins(cx);
            if self.compact || plugins.is_empty() {
                let root = self.root.clone();
                plugins.push(Entry {
                    id: "manage-plugins-install".into(),
                    title: install(),
                    mark: Mark::Add,
                    detail: None,
                    busy: false,
                    alert: false,
                    active: false,
                    open: Box::new(move |cx| add(&root, cx)),
                })
            }
        }
        self.focus.resize_with(sections.len() + plugins.len(), || cx.focus_handle());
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
            ui::input_look(picker.flex_1().w_full().min_w_0().justify_start(), theme, false, false)
                .when(selected, |e| e.child(ui::status_dot("host-status", status, theme)))
                .child(label.flex_1())
                .when(!user.is_empty(), |e| {
                    e.child(div().truncate().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(user))
                })
                .child(icon(Glyph::CaretDown, px(m.icon_small), theme.color(Icon)))
        };
        let mut menu = ui::menu(items).action("manage-host-menu", picker, theme);
        menu.fit = true;
        let body = if compact {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .pt(px(m.spacing[1]))
                .child(menu)
                .child(line(theme))
        } else {
            ui::sidebar(menu, theme)
        };
        let body = body.text_size(px(m.body)).text_color(theme.color(Text));
        let area = div().flex_1().min_h_0().w_full();
        let area = ui::scroll("manage-sections", area, ui::ScrollAxis::Vertical).edge_fade(Background, theme);
        body.child(area.child(self.list(sections, plugins, theme, cx)))
    }
}
