//! The tab of the firewall page with the forwards of a server and the inspector of the selected one. `HostForwardsView` has
//! all of it, the selection included; the page only adds the headings that the firewall already had words for.
//! A row keeps its server and its key as its id, and its buttons the server they were drawn for: a refresh moves rows, and a
//! position would hand focus, hover and an open press to another forward. A notice has the action of its button instead of a
//! key, as its title changes with the state. The scroll area is the list itself, with its rows between a child above and one
//! below them, because a scroll handle finds only its own children; `firewall::State` brings a row into view when it becomes
//! the selected one, by the arrow keys as by a jump from another server, but not before the rules of the server are read,
//! when its rows are neither complete nor drawn.
use super::*;
use crate::{
    route::spoken,
    shortcuts::OpenRoute,
    tunnels::{act, dot},
};
use common::ManageRow;
use rokan_app::{latency::LatencyTone, route::RouteEntry, tunnels::*};
use ui::{ButtonKind, ControlSize};

const VIA: f32 = 200.;

fn width(value: f32, theme: &Theme) -> gpui_kit::Pixels {
    px(value * theme.metrics.scale)
}

fn named(part: &'static str, header: bool) -> impl FnOnce() -> String {
    move || format!("forward{}-{part}", if header { "-head" } else { "" })
}

fn way(via: &str, mark: Option<TunnelDot>, state: Option<&rokan_app::latency::LatencyValue>, theme: &Theme) -> Div {
    div()
        .min_w_0()
        .w(width(VIA, theme))
        .flex()
        .items_center()
        .gap(px(theme.metrics.spacing[1]))
        .children(mark.map(|mark| dot(mark, theme)))
        .child(div().min_w_0().truncate().child(via.to_owned()))
        .children(state.map(|state| {
            ui::clipped("state", state.text.clone(), theme)
                .debug_selector(|| "forward-state".into())
                .flex_1()
                .min_w_0()
                .text_color(theme.color(ui::chart::tone(state.tone, TextSecondary)))
        }))
}

fn columns(row: Option<&HostForwardRow>, via: &str, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let mono = |cell: Div, on: bool| cell.when(on, |e| e.font_family(theme.terminal_family.clone()));
    let cell = |part: &'static str, size: f32, text: String| {
        div()
            .debug_selector(named(part, row.is_none()))
            .min_w_0()
            .w(width(size, theme))
            .truncate()
            .child(text)
    };
    let text = |key: &str, value: fn(&HostForwardRow) -> &String| row.map_or_else(|| t(key), |row| value(row).clone());
    let address = row.is_some_and(|row| matches!(&row.key, HostForwardKey::Firewall { forward } if forward.to_address.is_some()));
    let port = match row {
        Some(row) => mono(cell("port", 96., row.port.clone()), true),
        None => div().debug_selector(named("port", true)).min_w_0().w(width(96., theme)).child(ui::tooltip(
            "fw-external-tip",
            t("ui-tip-fw-external"),
            t("ui-sec-external"),
            theme,
        )),
    };
    let target = ui::clipped("target", text("ui-sec-dest", |row| &row.target), theme)
        .debug_selector(named("target", row.is_none()))
        .flex_1()
        .min_w(width(96., theme))
        .when(address, |e| e.font_family(theme.terminal_family.clone()));
    common::columns(row.is_none(), theme)
        .child(cell("protocol", 64., text("ui-transfers-protocol", |row| &row.protocol)).text_color(theme.color(TextTertiary)))
        .child(port)
        .child(mono(cell("source", 128., text("ui-fw-source", |row| &row.source)), row.is_some()))
        .child(target)
        .child(mono(cell("to", 96., text("ui-sec-port", |row| &row.target_port)), row.is_some()))
        .child(
            match row {
                Some(row) => way(&row.via, row.dot, row.state.as_ref(), theme),
                None => way(via, None, None, theme),
            }
            .debug_selector(named("via", row.is_none())),
        )
        .when(row.is_none(), |e| e.child(div().flex_none().w(px(m.h28 * 3. - m.spacing[1]))))
}

pub(crate) struct Page<'a> {
    pub connection: &'a str,
    pub busy: bool,
    pub theme: &'a Theme,
}

impl<'a> Page<'a> {
    fn new(store: &'a Entity<ManageStore>, theme: &'a Theme, cx: &'a App) -> Self {
        let s = store.read(cx);
        Self {
            connection: &s.snapshot.connection,
            busy: s.firewall.busy,
            theme,
        }
    }

    pub fn id(&self, key: &impl std::fmt::Debug) -> gpui_kit::ElementId {
        gpui_kit::SharedString::from(format!("{} {key:?}", self.connection)).into()
    }

    fn off(&self, action: &HostForwardAction) -> bool {
        self.busy && matches!(action, HostForwardAction::Delete { .. })
    }

    pub fn press(&self, action: HostForwardAction) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + use<> {
        let connection = self.connection.to_owned();
        move |_, w, cx| {
            let Some(shell) = sheet::root(w, cx) else { return };
            let root = shell.read(cx).store.clone();
            act(&root, connection.clone(), action.clone(), w, cx)
        }
    }
}

fn test(entry: RouteEntry) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) {
    move |_, w, cx| w.dispatch_action(Box::new(OpenRoute { entry: entry.clone() }), cx)
}

pub(crate) fn banner(view: &HostForwardBanner, page: &Page) -> gpui_kit::Stateful<Div> {
    let mut banner = ui::panel_banner(view.title.clone(), page.theme).detail(view.text.clone());
    banner = match view.tone {
        LatencyTone::Alert => banner.alert(),
        LatencyTone::Warning => banner.symbol(Glyph::Warning),
        _ => banner,
    };
    if let Some(HostForwardButton { text, action }) = &view.button {
        let button = ui::button(text.clone(), ButtonKind::Secondary, ControlSize::Compact).id("fw-banner-button");
        banner = banner.action(button.disabled(page.off(action)).on_click(page.press(action.clone())))
    }
    banner.into_element().id(page.id(&view.button.as_ref().map(|button| &button.action)))
}

fn select(store: &mut ManageStore, key: HostForwardKey, cx: &mut Context<ManageStore>) {
    store.model.select_forward(Some(key));
    store.update(cx)
}

fn row(page: &Page, row: &HostForwardRow, store: &Entity<ManageStore>, list: &ui::list_nav::ListFocus) -> impl IntoElement {
    let theme = page.theme;
    let icon = |id: &'static str, text: String, glyph| ui::icon_button(text, glyph, ui::IconButtonSize::Inline).id(id).look(ui::IconLook::Bare);
    let actions = div()
        .flex()
        .gap(px(theme.metrics.spacing[0]))
        .children(
            row.route
                .clone()
                .map(|entry| icon("fw-route", t("ui-route-title"), Glyph::Path).on_click(test(entry)).build(theme)),
        )
        .children(row.delete.clone().map(|HostForwardButton { text, action }| {
            icon("fw-remove", text, Glyph::Trash)
                .disabled(page.off(&action))
                .on_click(page.press(action))
                .build(theme)
        }));
    let state = row.state.as_ref().map_or("", |state| state.text.as_str());
    let label = spoken([&*row.protocol, &row.port, &row.source, &row.target, &row.target_port, &row.via, state]);
    let look = ManageRow {
        current: row.selected,
        persistent: false,
        list: list.clone(),
    };
    let (owner, key) = (store.clone(), row.key.clone());
    look.view(page.id(&row.key), label, columns(Some(row), "", theme), actions, theme, move |_, _, cx| {
        owner.update(cx, |m, cx| select(m, key.clone(), cx))
    })
}

fn incoming(page: &Page, view: &HostForwardsView) -> Div {
    let theme = page.theme;
    let m = &theme.metrics;
    let labels = &view.labels;
    let end = px(m.h28 * 3.);
    let line = |header: bool, source: String, service: String, via: Div| {
        ui::panel_table_row(header, false, theme)
            .child(ui::clipped("source", source, theme).flex_1().min_w_0())
            .child(
                ui::clipped("service", service, theme)
                    .flex_1()
                    .min_w_0()
                    .when(!header, |e| e.font_family(theme.terminal_family.clone())),
            )
            .child(via)
    };
    div()
        .debug_selector(|| "forward-incoming".into())
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .px(px(m.spacing[2]))
                .pt(px(m.spacing[3]))
                .pb(px(m.spacing[0]))
                .child(ui::fact_heading(labels.incoming.clone(), theme).text_size(px(m.body)))
                .child(labels.read_only.clone()),
        )
        .child(
            line(true, labels.source.clone(), labels.service.clone(), way(&labels.via, None, None, theme))
                .child(div().flex_none().w(end))
                .id("fw-incoming-head"),
        )
        .children(view.incoming.iter().map(|forward| {
            let button = forward.button.as_ref().map(|HostForwardButton { text, action }| {
                let shows = matches!(action, HostForwardAction::Show { .. });
                let button = ui::button(text.clone(), ButtonKind::Text, ControlSize::Compact)
                    .id("fw-incoming-button")
                    .disabled(page.off(action));
                let button = if shows { button.icon(Glyph::ArrowRight) } else { button };
                button
                    .on_click(page.press(action.clone()))
                    .build(theme)
                    .spoken(spoken([text.as_str(), &forward.source, &forward.service]).into())
            });
            let via = way(&forward.via, Some(forward.dot), forward.state.as_ref(), theme);
            line(false, forward.source.clone(), forward.service.clone(), via)
                .child(div().flex_none().w(end).flex().justify_end().children(button))
                .id(page.id(&forward.key))
                .role(gpui_kit::Role::Row)
        }))
}

pub(super) fn list(area: ui::Scroll, notes: Option<Div>, end: Div, store: &Entity<ManageStore>, theme: &Theme, cx: &App) -> impl IntoElement + use<> {
    let m = &theme.metrics;
    let s = store.read(cx);
    let page = Page::new(store, theme, cx);
    let view = &s.firewall.forwards;
    let current = view.rows.iter().position(|row| row.selected);
    let head = div()
        .flex()
        .flex_col()
        .children(notes)
        .children(view.error.clone().map(|text| ui::panel_banner(text, theme).alert()))
        .children(view.banners.iter().map(|view| banner(view, &page)))
        .child(columns(None, &view.labels.via, theme));
    let tail = div()
        .flex()
        .flex_col()
        .when(view.error.is_none() && view.rows.is_empty() && view.incoming.is_empty(), |e| {
            let empty = ui::empty_state(Some(Glyph::ArrowsLeftRight), t("ui-forwards-empty"), None, theme);
            e.child(empty.debug_selector(|| "forwards-empty".into()).py(px(m.spacing[3])))
        })
        .children(
            view.note
                .clone()
                .map(|text| div().debug_selector(|| "forward-note".into()).p(px(m.spacing[2])).child(text)),
        )
        .when(!view.incoming.is_empty(), |e| e.child(incoming(&page, view)))
        .child(end);
    let owner = store.clone();
    ui::list_nav::roving(
        area.handle(&s.firewall.scroll)
            .child(head)
            .children(view.rows.iter().map(|item| row(&page, item, store, &s.list)))
            .child(tail),
        &s.list,
        current.is_some(),
        ui::RowKind::Table,
        t("ui-sec-forward"),
    )
    .on_key_down(move |event, w, cx| {
        owner.update(cx, |m, cx| {
            let rows = &m.firewall.forwards.rows;
            if m.list.owns(w)
                && let Some(next) = ui::arrows(current, rows.len()).focus(m.list.row()).key(event, w, cx)
            {
                let key = rows[next].key.clone();
                select(m, key, cx)
            }
        })
    })
}

pub(super) fn inspector_header(store: &Entity<ManageStore>, theme: &Theme, cx: &App) -> Option<common::InspectorHeader> {
    let detail = store.read(cx).firewall.forwards.detail.as_ref()?;
    let title = div()
        .debug_selector(|| "forward-title".into())
        .flex()
        .items_center()
        .gap(px(theme.metrics.spacing[1]))
        .children(detail.dot.map(|mark| dot(mark, theme)))
        .child(ui::clipped("forward-name", detail.title.clone(), theme).min_w_0());
    Some(common::InspectorHeader {
        title: title.into_any_element(),
        actions: None,
    })
}

pub(crate) fn button(id: &'static str, text: String, glyph: Glyph) -> ui::Button {
    ui::button(text, ButtonKind::Secondary, ControlSize::Regular).id(id).icon(glyph)
}

pub(crate) fn route_button(entry: RouteEntry, theme: &Theme) -> ui::ButtonFace {
    button("forward-route", t("ui-route-title"), Glyph::Path).on_click(test(entry)).build(theme)
}

pub(crate) fn sections(view: &[HostForwardSection], ids: &[&'static str], root: &Entity<Store>, theme: &Theme) -> Vec<ui::DetailSection> {
    let section = |(id, section): (&&'static str, &HostForwardSection)| {
        let lines = section.facts.iter().enumerate().map(|(i, fact)| {
            let value = match &fact.note {
                Some(note) => format!("{} · {note}", fact.value.text),
                None => fact.value.text.clone(),
            };
            ui::key_value_line(format!("{id}-{i}"), fact.label.clone(), value, fact.code, theme).text_color(theme.color(ui::chart::tone(fact.value.tone, Text)))
        });
        let body = div().px(px(theme.metrics.spacing[3])).children(lines);
        ui::detail_section(root, id, section.title.clone(), section.note.clone(), body)
    };
    ids.iter().zip(view).map(section).collect()
}

pub(super) fn inspector(store: &Entity<ManageStore>, root: &Entity<Store>, cx: &App) -> Option<AnyElement> {
    let theme = root.read(cx).theme();
    let m = &theme.metrics;
    let detail = store.read(cx).firewall.forwards.detail.as_ref()?;
    let page = Page::new(store, theme, cx);
    let actions = ui::panel_header(theme)
        .h(px(m.h44))
        .children(detail.route.clone().map(|entry| route_button(entry, theme)))
        .children(detail.delete.clone().map(|HostForwardButton { text, action }| {
            button("forward-delete", text, Glyph::Trash)
                .disabled(page.off(&action))
                .on_click(page.press(action))
                .build(theme)
        }));
    Some(
        ui::scroll("forward-inspector", div().size_full(), ui::ScrollAxis::Vertical)
            .edge_fade(Panel, theme)
            .text_size(px(m.body))
            .text_color(theme.color(Text))
            .child(actions)
            .children(detail.banner.as_ref().map(|view| banner(view, &page)))
            .children(sections(&detail.sections, &["forward-rule", "forward-tunnel"], root, theme))
            .into_any_element(),
    )
}
