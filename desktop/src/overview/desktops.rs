//! The desktops of Windows hosts as cards above the table. The core says which hosts have one and what it shows; what is
//! here lays them out, holds the pictures and tells the core which cards are in view, once per frame and only when that
//! changed. A folded section, another page, another mode, a maximised panel over the overview, or a window that is hidden or
//! minimised shows none.
//!
//! A picture is decoded in the background into a RenderImage, which replaces the old one when it is ready. `img` would
//! decode an `Image` by itself, but it draws nothing until it is done, so each new picture would flash.
//! A picture that was drawn stays in the atlas of the window until `drop_image`, so whatever replaces a picture or lets
//! one go has to call it (`release`). A card out of view lets its picture go at once.
//! A result for a picture that the host no longer shows is dropped and the present one is decoded. One that cannot be
//! decoded is not tried again (`tried`).
//! Pictures are held in memory only: keep them out of files, logs and descriptions.
//!
//! A card is as wide as the smaller of the two widths that fill the page without and with the inspector, so that choosing
//! one resizes none.
//!
//! The grid is one tab stop. The current card is the selected one, or the one the arrows would start from. Only its
//! buttons are tab stops, and they are there even while they do not show. The picture would cover the edge of its card,
//! so the edge is a layer above it.
//! Enter and Delete are also clicks on the focused card, which do nothing: `perform_chosen` answers the keys. It does
//! nothing while the inspector shows a host of the table, although the focus can be on a card then.
//! Which columns are a metric of the card is the core's to say: `desktop_usage` without a reading has no metrics only when
//! one of the columns is one (`measured`). The settings offer the columns that the cards read (`reads`).
//! The title opens the column settings of the page, which are the only way back to the table while every host has a card.
//! An installation that fails says why in the inspector, so `act` selects the host first.
//!
//! shortcut: two scroll areas, merge them if people miss one long page
use super::*;
use crate::{
    dock::DockArea,
    icons::logo,
    route::spoken,
    topology::{Edge, face, outline},
};
use gpui_kit::{
    Axis, ClickEvent, ElementId, Image, ImageFormat, KeyDownEvent, ObjectFit, Pixels, Point, RenderImage, SharedString, Size, WeakEntity, WindowId,
    base::input::Copy, size,
};
use rokan_app::{
    desktops::{DesktopCard, DesktopMetric, DesktopState, DesktopTile, DesktopUsage, Desktops, MonitorBadge, TileAction, desktop_age, desktop_usage},
    hosts::{HostAction, HostRow, HostStatus},
    monitor::{HostUsage, MonitorLevel},
};
use std::{collections::HashMap, ops::Range, rc::Rc, sync::Arc};
use ui::list_nav::ListFocus;

const NARROWEST: f32 = 260.;
const METRIC: f32 = 64.;
const SHARE: f32 = 0.45;
const OS: &str = "os";
const LATENCY: &str = "latency";

pub(super) fn window(id: WindowId) -> String {
    format!("overview:{}", id.as_u64())
}

fn measured(columns: Vec<String>) -> bool {
    desktop_usage(None, HostStatus::Idle, columns).metrics.is_none()
}

pub(super) fn reads(column: &str) -> bool {
    [OS, LATENCY].contains(&column) || measured(vec![column.into()])
}

pub(super) fn columns(room: f32, full: f32, inspector: f32, scale: f32) -> (usize, f32) {
    let (margin, gap) = (32. * scale, 12. * scale);
    let (room, full) = (room - margin, full.max(room) - margin);
    let fill = |width: f32| {
        let count = ((width + gap) / (NARROWEST * scale + gap)).floor().max(1.);
        (width - (count - 1.) * gap) / count
    };
    let beside = full - inspector;
    let width = if beside < NARROWEST * scale {
        fill(full)
    } else {
        fill(full).min(fill(beside))
    }
    .min(room);
    ((((room + gap) / (width + gap) + 0.001) as usize).max(1), width)
}

pub(super) fn in_view(top: f32, room: f32, row: f32, gap: f32) -> Range<usize> {
    let step = row + gap;
    let start = ((top - row) / step).floor() + 1.;
    start as usize..((top + room) / step).ceil() as usize
}

pub(super) fn height(cards: f32, table: f32, room: f32) -> f32 {
    cards.min(room - table.min(room * SHARE)).max(0.)
}

fn step(at: usize, columns: usize, count: usize, axis: Axis, ahead: bool) -> usize {
    match (axis, ahead) {
        (Axis::Horizontal, true) => (at + 1).min(count - 1),
        (Axis::Horizontal, false) => at.saturating_sub(1),
        (Axis::Vertical, true) if at / columns < (count - 1) / columns => (at + columns).min(count - 1),
        (Axis::Vertical, false) if at >= columns => at - columns,
        (Axis::Vertical, _) => at,
    }
}

#[derive(Default)]
pub(super) struct Picture {
    tried: Option<String>,
    decoding: bool,
    pub(super) image: Option<Arc<RenderImage>>,
}

pub(super) struct Cards {
    store: Entity<Store>,
    dock: Option<Entity<DockArea>>,
    pub(super) desktops: Arc<Desktops>,
    owner: String,
    read: Option<(u64, String)>,
    pub(super) rows: Vec<HostRow>,
    cards: HashMap<String, DesktopCard>,
    pub(super) pictures: HashMap<String, Picture>,
    pub(super) shown: Vec<String>,
    visible: bool,
    pub(super) room: Size<Pixels>,
    width: f32,
    pub(super) below: f32,
    pub(super) columns: usize,
    row: f32,
    at: usize,
    pub(super) hover: Option<String>,
    pub(super) menu: Option<String>,
    table: WeakEntity<HostsView>,
    titled: bool,
    pub(super) focus: ListFocus,
    pub(super) scroll: base::VirtualListScrollHandle,
}

impl Cards {
    pub(super) fn new(store: Entity<Store>, dock: Option<Entity<DockArea>>, table: WeakEntity<HostsView>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&store, w, |s, _, w, cx| {
            s.load(cx);
            s.tell(w, cx);
            cx.notify()
        })
        .detach();
        cx.observe(&store.read(cx).features.monitor.clone(), |_, _, cx| cx.notify()).detach();
        cx.observe(&store.read(cx).pulse(ModelId::Desktops).clone(), |s, _, cx| s.renew(cx)).detach();
        cx.observe_window_visibility(w, |s, visibility, w, cx| {
            s.visible = visibility.is_visible();
            s.tell(w, cx)
        })
        .detach();
        if let Some(dock) = &dock {
            cx.observe_in(dock, w, |s, _, w, cx| s.tell(w, cx)).detach()
        }
        cx.on_release(|s, cx| s.show(vec![], cx)).detach();
        let mut cards = Self {
            desktops: store.read(cx).core().desktops(),
            owner: window(w.window_handle().window_id()),
            store,
            dock,
            read: None,
            rows: vec![],
            cards: HashMap::new(),
            pictures: HashMap::new(),
            shown: vec![],
            visible: w.visibility().is_visible(),
            room: Size::default(),
            width: 0.,
            below: 0.,
            columns: 1,
            row: 0.,
            at: 0,
            hover: None,
            menu: None,
            table,
            titled: false,
            focus: ListFocus::new(cx),
            scroll: base::VirtualListScrollHandle::new(),
        };
        cards.load(cx);
        cards
    }

    fn load(&mut self, cx: &App) {
        let store = self.store.read(cx);
        let read = Some((store.hosts().revision, rokan_app::i18n::current()));
        if self.read != read {
            (self.read, self.rows) = (read, store.core().hosts().desktop_rows())
        }
    }

    fn in_view(&self, w: &Window, cx: &App) -> Vec<String> {
        let store = self.store.read(cx);
        let covered = self.dock.as_ref().is_some_and(|dock| !dock.read(cx).center_visible(w, cx));
        let hidden = covered || !self.visible || store.boot().page != rokan_app::app::AppPage::Overview || store.boot().lock.locked;
        if hidden || store.hosts().desktops_collapsed || self.row == 0. {
            return vec![];
        }
        let m = &store.theme().metrics;
        let (top, room) = (-f32::from(self.scroll.offset().y), f32::from(self.scroll.bounds().size.height));
        let rows = in_view(top - m.spacing[0], room, self.row, m.spacing[2]);
        let last = (rows.end * self.columns).min(self.rows.len());
        self.rows[(rows.start * self.columns).min(last)..last]
            .iter()
            .map(|host| host.id.clone())
            .collect()
    }

    fn tell(&mut self, w: &Window, cx: &mut App) {
        let hosts = self.in_view(w, cx);
        self.show(hosts, cx)
    }

    fn show(&mut self, hosts: Vec<String>, cx: &mut App) {
        if self.shown == hosts {
            return;
        }
        if hosts.is_empty() {
            self.desktops.hide(self.owner.clone())
        } else {
            self.desktops.show(self.owner.clone(), hosts.clone())
        }
        self.shown = hosts;
        let gone: Vec<_> = self.pictures.keys().filter(|host| !self.shown.contains(host)).cloned().collect();
        for host in gone {
            self.cards.remove(&host);
            self.release(&host, cx)
        }
    }

    fn release(&mut self, host: &str, cx: &mut App) {
        let Some(picture) = self.pictures.get_mut(host) else { return };
        picture.tried = None;
        if let Some(image) = picture.image.take() {
            cx.drop_image(image, None)
        }
        if !picture.decoding {
            self.pictures.remove(host);
        }
    }

    fn renew(&mut self, cx: &mut Context<Self>) {
        self.cards = self.desktops.snapshot().into_iter().map(|card| (card.host.clone(), card)).collect();
        for host in self.shown.clone() {
            self.decode(host, cx)
        }
        cx.notify()
    }

    fn decode(&mut self, host: String, cx: &mut Context<Self>) {
        let Some(id) = self.picture(&host).cloned() else {
            return self.release(&host, cx);
        };
        let picture = self.pictures.entry(host.clone()).or_default();
        if picture.decoding || picture.tried.as_ref() == Some(&id) {
            return;
        }
        let Some(jpeg) = self.desktops.picture(host.clone(), id.clone()) else {
            return;
        };
        picture.decoding = true;
        let renderer = cx.svg_renderer();
        let decoded = cx
            .background_executor()
            .spawn(async move { Image::from_bytes(ImageFormat::Jpeg, jpeg).to_image_data(renderer).ok() });
        cx.spawn(async move |weak, cx| {
            let image = decoded.await;
            let _ = weak.update(cx, |s, cx| s.decoded(host, id, image, cx));
        })
        .detach()
    }

    pub(super) fn card(&self, host: &str) -> Option<&DesktopCard> {
        self.cards.get(host)
    }

    fn picture(&self, host: &str) -> Option<&String> {
        self.cards.get(host)?.picture.as_ref().map(|picture| &picture.id)
    }

    pub(super) fn decoded(&mut self, host: String, id: String, image: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        let current = self.picture(&host) == Some(&id);
        let Some(picture) = self.pictures.get_mut(&host) else { return };
        picture.decoding = false;
        if !current {
            return self.decode(host, cx);
        }
        picture.tried = Some(id);
        if let Some(old) = std::mem::replace(&mut picture.image, image) {
            cx.drop_image(old, None)
        }
        cx.notify()
    }

    fn selected(&self, cx: &App) -> Option<usize> {
        let id = &self.store.read(cx).hosts().selected.as_ref()?.id;
        self.rows.iter().position(|row| row.id == *id)
    }

    fn current(&self, selected: Option<usize>) -> usize {
        selected.unwrap_or(self.at.min(self.rows.len().saturating_sub(1)))
    }

    pub(super) fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else { return };
        self.at = index;
        self.store.read(cx).core().hosts().select_host(Some(row.id.clone()));
        cx.notify()
    }

    fn perform(&self, action: HostAction, index: usize, w: &mut Window, cx: &mut App) {
        if let Some(row) = self.rows.get(index) {
            let (ids, actions) = (vec![row.id.clone()], self.store.read(cx).overview.clone());
            actions.update(cx, |a, cx| a.perform(action, ids, w, cx))
        }
    }

    fn perform_chosen(&self, action: HostAction, w: &mut Window, cx: &mut App) {
        if let Some(index) = self.selected(cx) {
            self.perform(action, index, w, cx)
        }
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let heading = ui::list_nav::heading(e);
        if heading.is_some() {
            cx.stop_propagation()
        }
        if !self.focus.owns(w) || self.rows.is_empty() || e.keystroke.modifiers.modified() {
            return;
        }
        let selected = self.selected(cx);
        let (at, last) = (self.current(selected), self.rows.len() - 1);
        let next = match (heading, e.keystroke.key.as_str()) {
            (Some(_), _) if selected.is_none() => at,
            (Some((axis, ahead)), _) => step(at, self.columns, self.rows.len(), axis, ahead),
            (_, "home") => 0,
            (_, "end") => last,
            (_, "space") => at,
            (_, "enter") => {
                cx.stop_propagation();
                return self.perform_chosen(HostAction::OpenTerminal, w, cx);
            }
            (_, "delete" | "backspace") => {
                cx.stop_propagation();
                return self.perform_chosen(HostAction::Delete, w, cx);
            }
            _ => return,
        };
        cx.stop_propagation();
        ui::list_nav::Reveal::reveal(&self.scroll, next / self.columns);
        self.focus.row().focus(w, cx);
        self.select(next, cx)
    }

    fn copy(&mut self, _: &Copy, w: &mut Window, cx: &mut Context<Self>) {
        if self.focus.owns(w) {
            self.perform_chosen(HostAction::CopyAddress, w, cx)
        } else {
            cx.propagate()
        }
    }

    fn open_menu(&self, id: String, at: Point<Pixels>, cx: &mut App) {
        let actions = self.store.read(cx).overview.clone();
        actions.update(cx, |a, cx| a.card_menu(id, at, cx))
    }

    fn act(&mut self, action: TileAction, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index).cloned() else { return };
        match action {
            TileAction::InstallAgent | TileAction::UpdateAgent => {
                self.select(index, cx);
                w.dispatch_action(Box::new(crate::shortcuts::InstallAgent { connection: row.id }), cx)
            }
            TileAction::OpenPreview => self.perform(HostAction::OpenPreview, index, w, cx),
            TileAction::Connect => {
                let actions = self.store.read(cx).overview.clone();
                actions.update(cx, |a, cx| a.connect_desktop(row.id, w, cx))
            }
            TileAction::Host => {
                let actions = self.store.read(cx).overview.clone();
                actions.update(cx, |a, cx| a.connection(row.id, w, cx))
            }
        }
    }

    fn line(&mut self, view: &Entity<Self>, row: usize, chosen: &[String], selected: Option<usize>, w: &mut Window, cx: &mut App) -> Div {
        let hosts = row * self.columns..((row + 1) * self.columns).min(self.rows.len());
        let motion = self.store.read(cx).theme().motion;
        let (current, keyboard) = (self.current(selected), ui::keyboard_focus());
        let fades: Vec<_> = hosts
            .clone()
            .map(|i| {
                let focused = keyboard && i == current && self.focus.row().contains_focused(w, cx);
                let lit = focused || self.hover.as_ref() == Some(&self.rows[i].id);
                [("tools", lit || selected == Some(i)), ("monitor", lit)].map(|(part, on)| ui::motion::fade((self.name(i), part), on, motion, w, cx))
            })
            .collect();
        let m = &self.store.read(cx).theme().metrics;
        div()
            .flex()
            .w_full()
            .h(px(self.row))
            .gap(px(m.spacing[2]))
            .children(hosts.zip(fades).map(|(i, fades)| {
                Face {
                    cards: self,
                    view,
                    index: i,
                    row: &self.rows[i],
                    theme: self.store.read(cx).theme(),
                    chosen,
                    selected: selected == Some(i),
                    current: current == i,
                    fades,
                }
                .card(w, cx)
            }))
    }

    fn name(&self, index: usize) -> ElementId {
        SharedString::from(format!("desktop-{}", self.rows[index].id)).into()
    }
}

fn words(id: &'static str, text: String) -> gpui_kit::Stateful<Div> {
    div()
        .id(id)
        .role(gpui_kit::Role::Label)
        .aria_label(text.clone())
        .w_full()
        .text_ellipsis()
        .child(text)
}

pub(super) fn title(text: String) -> gpui_kit::Stateful<Div> {
    words("tile-title", text).line_clamp(2)
}

pub(super) fn note(text: String, failed: bool, theme: &Theme) -> gpui_kit::Stateful<Div> {
    let m = &theme.metrics;
    words("tile-note", text)
        .text_size(px(m.caption))
        .line_height(px(m.spacing[3]))
        .text_color(theme.color(if failed { TextAlert } else { TextTertiary }))
        .line_clamp(3)
}

struct Face<'a> {
    cards: &'a Cards,
    view: &'a Entity<Cards>,
    index: usize,
    row: &'a HostRow,
    theme: &'a Theme,
    chosen: &'a [String],
    selected: bool,
    current: bool,
    fades: [f32; 2],
}

impl Face<'_> {
    fn has(&self, column: &str) -> bool {
        self.chosen.iter().any(|id| id == column)
    }

    fn faint(&self) -> gpui_kit::Hsla {
        self.theme.color(TextTertiary)
    }

    fn on_click(
        &self,
        act: impl Fn(&mut Cards, usize, &ClickEvent, &mut Window, &mut Context<Cards>) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let (view, index) = (self.view.clone(), self.index);
        move |e, w, cx| {
            cx.stop_propagation();
            view.update(cx, |s, cx| act(s, index, e, w, cx))
        }
    }

    fn card(&self, w: &Window, cx: &App) -> AnyElement {
        let (theme, m) = (self.theme, &self.theme.metrics);
        let usage = self.cards.store.read(cx).features.monitor.read(cx).usage.get(&self.row.id);
        let DesktopUsage { metrics, spoken: value } = desktop_usage(usage.cloned(), self.row.status.clone(), self.chosen.to_vec());
        let system = usage.filter(|_| self.has(OS)).map_or("", |u| &*u.os_short_text);
        let edge = if self.selected { Edge::Tone(theme.color(TextTertiary)) } else { Edge::Plain };
        let focused = self.current.then(|| ui::focus_line(self.cards.focus.row(), w, theme)).flatten();
        let line = focused.unwrap_or_else(|| outline(edge, theme));
        let index = self.index;
        let card = div()
            .id(self.cards.name(index))
            .debug_selector(move || format!("desktop-card-{index}"))
            .role(gpui_kit::Role::ListItem)
            .aria_label(spoken([&*self.row.name, &self.row.status_text, system, &self.row.group]))
            .aria_value(value)
            .relative()
            .flex_none()
            .w(px(self.cards.width))
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(m.radius_panel));
        let card = face(card, edge, true, theme);
        let card =
            ui::row_semantics(card, self.selected, ui::RowKind::Nav).when(self.current, |e| e.track_focus(&self.cards.focus.row().clone().tab_stop(true)));
        let (view, id) = (self.view.clone(), self.row.id.clone());
        let card = ui::context_area(card, move |opening, w, cx| {
            view.update(cx, |s, cx| match opening {
                ui::Opening::Pointer(at) => {
                    s.select(index, cx);
                    s.focus.row().focus(w, cx);
                    s.open_menu(id.clone(), at, cx)
                }
                ui::Opening::Keyboard if s.selected(cx) == Some(index) => {
                    s.menu = Some(id.clone());
                    cx.notify()
                }
                ui::Opening::Keyboard => {}
            })
        });
        let (view, id) = (self.view.clone(), self.row.id.clone());
        let hover = move |over: &bool, _: &mut Window, cx: &mut App| {
            view.update(cx, |s, cx| {
                if *over {
                    s.hover = Some(id.clone())
                } else if s.hover.as_ref() == Some(&id) {
                    s.hover = None
                }
                cx.notify()
            })
        };
        let anchor = (self.cards.menu.as_ref() == Some(&self.row.id)).then(|| {
            let (view, id) = (self.view.clone(), self.row.id.clone());
            ui::context_anchor(move |at, _, cx| {
                view.update(cx, |s, cx| {
                    s.menu = None;
                    s.open_menu(id, at, cx)
                })
            })
        });
        card.on_hover(hover)
            .on_click(self.on_click(|s, index, e, w, cx| {
                if matches!(e, ClickEvent::Keyboard(_)) {
                    return;
                }
                // The inspector that the first click opens can put another card under the second.
                if e.click_count() > 1 {
                    let chosen = s.store.read(cx).core().hosts().state().selected;
                    if let Some(index) = chosen.and_then(|host| s.rows.iter().position(|row| row.id == host.id)) {
                        s.perform(HostAction::OpenTerminal, index, w, cx)
                    }
                } else {
                    s.select(index, cx)
                }
            }))
            .child(self.screen())
            .child(self.body(system, usage, metrics, w))
            .child(div().absolute().inset_0().rounded(px(m.radius_panel)).shadow(vec![line]))
            .children(anchor)
            .into_any_element()
    }

    fn screen(&self) -> Div {
        let (theme, m) = (self.theme, &self.theme.metrics);
        let card = self.cards.cards.get(&self.row.id);
        let index = self.index;
        let area = div()
            .relative()
            .flex_none()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .rounded_t(px(m.radius_panel))
            .bg(theme.color(Terminal))
            .border_b(px(m.separator))
            .border_color(theme.color(Separator));
        let image = self.cards.pictures.get(&self.row.id).and_then(|picture| picture.image.clone());
        let tile = self.cards.desktops.tile(card.cloned(), self.row.clone());
        let tile = tile.or_else(|| {
            let waiting = DesktopCard {
                state: DesktopState::Loading,
                ..card.filter(|_| image.is_none())?.clone()
            };
            self.cards.desktops.tile(Some(waiting), self.row.clone())
        });
        let area = match (tile, image) {
            (Some(tile), _) => area.child(self.tile(tile)),
            (None, Some(image)) => {
                let picture = gpui_kit::img(image)
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .rounded_t(px(m.radius_panel))
                    .when(card.is_some_and(|card| card.stale), |e| e.opacity(0.4));
                area.child(
                    div()
                        .id("picture")
                        .debug_selector(move || format!("desktop-picture-{index}"))
                        .role(gpui_kit::Role::Image)
                        .aria_label(arg("desktop-picture", "host", self.row.name.clone()))
                        .size_full()
                        .child(picture),
                )
                .children(card.map(|card| self.badges(card)))
            }
            (None, None) => area,
        };
        area.when(self.current || self.fades[0] > 0., |e| e.child(self.tools()))
    }

    fn tile(&self, tile: DesktopTile) -> Div {
        let (theme, m) = (self.theme, &self.theme.metrics);
        let index = self.index;
        ui::vstack(m.spacing[0])
            .absolute()
            .inset_0()
            .items_center()
            .justify_center()
            .px(px(m.spacing[3]))
            .text_center()
            .text_color(theme.color(TextSecondary))
            .line_height(px(m.h20))
            .when(tile.busy, |e| e.child(ui::spinner(theme).size(px(m.icon))))
            .children(tile.icon.map(|glyph| icon(glyph, px(m.h20), theme.color(TextTertiary)).flex_none()))
            .child(title(tile.title).debug_selector(move || format!("desktop-tile-{index}")))
            .children(
                tile.note
                    .map(|text| note(text, tile.failed, theme).when(tile.failed, |e| e.debug_selector(move || format!("desktop-tile-failed-{index}")))),
            )
            .children(tile.action.zip(tile.action_label).map(|(action, label)| {
                ui::button(label, ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                    .id("tile-action")
                    .on_click(self.on_click(move |s, index, _, w, cx| s.act(action, index, w, cx)))
                    .build(theme)
                    .when(!self.current, |e| e.sample())
                    .mt(px(m.spacing[0]))
            }))
    }

    fn badge(&self) -> Div {
        let (theme, m) = (self.theme, &self.theme.metrics);
        ui::hstack(m.spacing[0])
            .h(px(m.h24))
            .px(px(m.spacing[1]))
            .rounded(px(m.radius))
            .bg(theme.color(PanelRaised))
            .text_size(px(m.caption))
            .text_color(theme.color(Text))
            .font_features(ui::numeric())
    }

    fn badges(&self, card: &DesktopCard) -> Div {
        let (theme, m) = (self.theme, &self.theme.metrics);
        let monitor = card.picture.as_ref().and_then(|picture| {
            let MonitorBadge { at, total, next, always } = picture.badge?;
            let share = if always { 1. } else { self.fades[1] };
            if share == 0. && !self.current {
                return None;
            }
            let label = rokan_app::i18n::label_args(
                "desktop-next-monitor".into(),
                [("n".into(), at.to_string()), ("total".into(), total.to_string())].into(),
            );
            let badge = ui::control("next-monitor", label.clone(), theme)
                .tab_stop(self.current)
                .rounded(px(m.radius))
                .opacity(share)
                .child(
                    self.badge()
                        .child(icon(Glyph::Monitor, px(m.icon_small), theme.color(Icon)))
                        .child(format!("{at} / {total}")),
                )
                .on_click(self.on_click(move |s, index, _, _, _| s.desktops.set_monitor(s.rows[index].id.clone(), next)));
            Some(ui::with_help(badge, label, theme))
        });
        let age = desktop_age(card.clone()).map(|age| self.badge().debug_selector(|| "desktop-age".into()).child(age));
        ui::hstack(m.spacing[0])
            .absolute()
            .left(px(m.spacing[1]))
            .bottom(px(m.spacing[1]))
            .children(monitor)
            .children(age)
    }

    fn tools(&self) -> Div {
        let (theme, m) = (self.theme, &self.theme.metrics);
        let index = self.index;
        let tool = |id: &'static str, label: String, glyph| ui::icon_button(label, glyph, ui::IconButtonSize::Inline).id(id);
        let action = |id, key, glyph, action: HostAction| {
            tool(id, t(key), glyph)
                .on_click(self.on_click(move |s, index, _, w, cx| s.perform(action, index, w, cx)))
                .build(theme)
        };
        let more = tool("desktop-more", t("ui-more"), Glyph::DotsThree)
            .on_click(self.on_click(|s, index, e, _, cx| {
                s.select(index, cx);
                s.open_menu(s.rows[index].id.clone(), e.position(), cx)
            }))
            .build(theme);
        let (_, shadows) = ui::elevation(theme.elevation.floating, theme);
        div()
            .debug_selector(move || format!("desktop-tools-{index}"))
            .absolute()
            .right(px(m.spacing[1]))
            .top(px(m.spacing[1]))
            .flex()
            .gap(px(m.accent_line))
            .p(px(m.accent_line))
            .rounded(px(m.radius))
            .bg(theme.color(PanelRaised))
            .shadow(shadows)
            .opacity(self.fades[0])
            .children(
                [
                    action("desktop-terminal", "manage-terminal", Glyph::TerminalWindow, HostAction::OpenTerminal),
                    action("desktop-files", "desktop-open-files", Glyph::Folder, HostAction::OpenFiles),
                    more,
                ]
                .map(|tool| tool.when(!self.current, |e| e.sample())),
            )
    }

    fn body(&self, system: &str, usage: Option<&HostUsage>, metrics: Option<Vec<DesktopMetric>>, w: &Window) -> Div {
        let (theme, m) = (self.theme, &self.theme.metrics);
        let latency = usage.filter(|u| self.has(LATENCY) && !u.latency_text.is_empty());
        let about = [system, &*self.row.group]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let first = ui::hstack(m.spacing[1])
            .h(px(m.h20))
            .child(cells::dot(&self.row.status, theme, w, m.spacing[1]))
            .child(
                ui::clipped("name", self.row.name.clone(), theme)
                    .flex_1()
                    .min_w_0()
                    .font_weight(ui::SEMIBOLD)
                    .text_color(theme.color(TextEmphasis)),
            )
            .children(latency.map(|u| {
                div()
                    .flex_none()
                    .text_size(px(m.caption))
                    .font_features(ui::numeric())
                    .text_color(if u.latency_high { theme.color(StatusWarn) } else { self.faint() })
                    .child(u.latency_text.clone())
            }));
        let second = ui::hstack(m.radius)
            .h(px(m.spacing[3]))
            .mt(px(m.accent_line))
            .text_size(px(m.caption))
            .text_color(self.faint())
            .children(logo("windows", px(m.caption), theme))
            .child(ui::clipped("about", about, theme).flex_1().min_w_0());
        let foot = |e: Div| e.h(px(m.h24)).mt(px(m.spacing[1])).text_size(px(m.caption));
        div()
            .flex_none()
            .px(px(m.spacing[2]))
            .pt(px(m.spacing[1]))
            .pb(px(m.spacing[2]))
            .child(first)
            .child(second)
            .map(|e| match metrics {
                None => e.child(foot(div()).line_height(px(m.h24)).text_color(self.faint()).child(t("desktop-no-metrics"))),
                Some(metrics) if metrics.is_empty() => e,
                Some(metrics) => {
                    let gap = m.spacing[2];
                    let room = self.cards.width - 2. * m.spacing[2];
                    let fits = ((room + gap) / (METRIC * m.scale + gap)) as usize;
                    let stale = usage.is_some_and(|u| u.stale);
                    e.child(foot(div().flex().gap(px(gap))).children(metrics.into_iter().take(fits.max(1)).map(|metric| self.metric(metric, stale))))
                }
            })
    }

    fn metric(&self, metric: DesktopMetric, stale: bool) -> Div {
        let (theme, m) = (self.theme, &self.theme.metrics);
        let index = self.index;
        ui::vstack(m.spacing[0])
            .debug_selector(move || format!("desktop-{}-{index}", metric.id))
            .flex_auto()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(px(m.spacing[0]))
                    .line_height(px(m.spacing[3]))
                    .font_features(ui::numeric())
                    .child(div().min_w_0().truncate().text_color(self.faint()).child(metric.title))
                    .child(
                        div()
                            .flex_none()
                            .relative()
                            .child(div().invisible().font_weight(ui::MEDIUM).child("00%"))
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .right_0()
                                    .whitespace_nowrap()
                                    .text_color(theme.color(crate::monitor::level_ink(metric.level, stale)))
                                    .font_weight(if metric.level == MonitorLevel::Alert { ui::SEMIBOLD } else { ui::MEDIUM })
                                    .child(metric.text),
                            ),
                    ),
            )
            .children(metric.permille.map(|n| ui::meter::bar(f64::from(n) / 1000., metric.level, stale, theme)))
    }
}

impl Cards {
    fn fit(&mut self, chosen: &[String], w: &Window, cx: &App) -> f32 {
        let m = &self.store.read(cx).theme().metrics;
        let measured = measured(chosen.to_vec());
        let room = self.room.width.into();
        let full = self.dock.as_ref().map_or(room, |dock| dock.read(cx).width_without_side(w, cx));
        (self.columns, self.width) = columns(room, full, m.detail_width, m.scale);
        let lines = m.spacing[1] + m.h20 + m.accent_line + m.spacing[3] + m.spacing[2];
        let foot = if measured { m.spacing[1] + m.h24 } else { 0. };
        self.row = (self.width * 9. / 16. + m.separator + lines + foot).round();
        let rows = self.rows.len().div_ceil(self.columns) as f32;
        m.spacing[0] + m.spacing[3] + rows * self.row + (rows - 1.).max(0.) * m.spacing[2]
    }

    fn header(&self, theme: &Theme, open: bool, cx: &Context<Self>) -> AnyElement {
        let m = &theme.metrics;
        let title = t("desktop-section");
        let count = self.rows.len().to_string();
        let toggle = cx.listener(|s, _: &ClickEvent, _, cx| s.store.read(cx).core().hosts().toggle_desktops());
        let title = ui::disclosure("desktops-toggle", spoken([&*title, &count]), open)
            .build(theme)
            .flex_none()
            .w_full()
            .h(px(m.h32))
            .justify_start()
            .px(px(m.spacing[3]))
            .text_color(theme.color(TextSecondary))
            .child(title)
            .child(div().text_color(theme.color(TextTertiary)).child(count))
            .on_click(toggle)
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, _, cx| {
                if let Some((Axis::Horizontal, ahead)) = ui::list_nav::heading(e) {
                    cx.stop_propagation();
                    if ahead != open {
                        s.store.read(cx).core().hosts().toggle_desktops()
                    }
                }
            }));
        let (view, anchored) = (cx.entity(), cx.entity());
        ui::context_area(title, move |opening, w, cx| {
            view.update(cx, |s, cx| match opening {
                ui::Opening::Pointer(at) => {
                    let _ = s.table.update(cx, |table, cx| table.open_columns(at, false, w, cx));
                }
                ui::Opening::Keyboard => {
                    s.titled = true;
                    cx.notify()
                }
            })
        })
        .relative()
        .when(self.titled, |e| {
            e.child(ui::context_anchor(move |at, w, cx| {
                anchored.update(cx, |s, cx| {
                    if std::mem::take(&mut s.titled) {
                        let _ = s.table.update(cx, |table, cx| table.open_columns(at, true, w, cx));
                        cx.notify()
                    }
                })
            }))
        })
        .into_any_element()
    }
}

impl Render for Cards {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chosen: Vec<_> = columns::merged(self.store.read(cx)).into_iter().filter(|c| c.visible).map(|c| c.id).collect();
        let selected = self.selected(cx);
        let content = self.fit(&chosen, w, cx);
        let open = !self.store.read(cx).hosts().desktops_collapsed;
        let motion = self.store.read(cx).theme().motion;
        let fold = ui::motion::expansion("desktops-fold", open, motion, w, cx);
        let view = cx.weak_entity();
        w.defer(cx, move |w, cx| {
            let _ = view.update(cx, |s, cx| s.tell(w, cx));
        });
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let full = height(m.h32 + content, self.below, self.room.height.into()) - m.h32;
        let rows = self.rows.len().div_ceil(self.columns);
        let heights = Rc::new(vec![size(px(0.), px(self.row)); rows]);
        let list = base::v_virtual_list(cx.entity(), "desktops", heights, move |s, range: Range<usize>, w, cx| {
            let view = cx.entity();
            range.map(|row| s.line(&view, row, &chosen, selected, w, cx)).collect()
        })
        .track_scroll(&self.scroll)
        .px(px(m.spacing[3]))
        .pt(px(m.spacing[0]))
        .pb(px(m.spacing[3]))
        .gap(px(m.spacing[2]));
        let grid = ui::list_nav::roving(
            div().id("desktop-grid").w_full().h(px(full.max(0.))).flex_none(),
            &self.focus,
            !self.rows.is_empty(),
            ui::RowKind::Nav,
            t("desktop-section"),
        )
        .on_key_down(cx.listener(Self::key))
        .on_action(cx.listener(Self::copy))
        .on_click({
            let table = self.table.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                drop(table.update(cx, |table, cx| table.choose_none(cx)))
            }
        })
        .child(ui::viewport("desktops", list, self.scroll.clone(), ui::ScrollAxis::Vertical));
        div()
            .debug_selector(|| "desktop-cards".into())
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .h(px(m.h32 + fold.height(full.max(0.))))
            .overflow_hidden()
            .child(self.header(theme, open, cx))
            .when(fold.shown(), |e| e.child(fold.body("desktops-body", grid)))
    }
}
