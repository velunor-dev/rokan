//! The legend, the graph and the tray of the hosts without a line.
//!
//! The plan is made anew only when the lines or the measured sizes change. A chip is as wide as its text in the weight of
//! the selected one, so a selection moves nothing. `drawn` is what stands on the screen: the plan, or a place between the
//! former one and the plan while `from` is there. All that asks for a place asks `drawn`.
//!
//! What the pointer is over is found by the places, not by the elements: a line has none, and the dot of a host reaches
//! beyond its card. The buttons are there for the keyboard, the screen reader and their own clicks; the rest of a click
//! is answered by `press`. The dots are drawn after all cards and chips, which would cover them otherwise.
//! Of lines that lie over each other the last one by `rank` is on top.
//!
//! What is dimmed stands on the colour of the ground, or the grid and the lines would show through it.
//!
//! The graph and the tray are one tab stop each. Only the chips in view exist.
//! The focus follows its host from one to the other, and goes to what is left there when the host is gone. An item that
//! moves is kept in view only if it was in view: one that was scrolled away is not brought back.
//!
//! shortcut: every card and line of the graph is drawn, in view or not; draw those in view when graphs of some hundred
//! hosts turn up.
use super::{
    drag::Drag,
    face::{ADD, Edge, HOST, add, emblem, face, picture, status},
    lines::{DIM, Ground, Look, between, course, distance, ends, sample},
    *,
};
use gpui_kit::{AnyElement, Axis, ElementId, KeyDownEvent, MouseButton, MouseMoveEvent, ScrollHandle, Size, WeakEntity, container_query};
use rokan_app::{i18n::t, latency::LatencyTone};
use ui::list_nav::ListFocus;

const HEIGHT: f32 = 52.;
const GAP: f32 = 42.;
const CHIP: f32 = 22.;
const BELOW: f32 = 28.;
const REACH: f32 = 5.;
const WAIT: f32 = 5.;
const TURN: f32 = 10.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Spot {
    Host(usize),
    Link(usize),
    Idle(usize),
}

#[derive(Default)]
struct Names {
    hosts: Vec<SharedString>,
    links: Vec<SharedString>,
    idle: Vec<SharedString>,
}

pub(crate) struct Graph {
    pub(super) store: Entity<Store>,
    pub(super) tunnels: Arc<Tunnels>,
    pub(super) shown: Rc<Topology>,
    names: Names,
    ends: Vec<TopologyEnds>,
    pub(super) sizes: TopologySizes,
    pub(super) plan: Rc<TopologyPlan>,
    pub(super) drawn: Rc<TopologyPlan>,
    from: Option<(TopologyPlan, Point<Pixels>)>,
    travel: usize,
    origin: Point<Pixels>,
    chips: Vec<(f32, f32)>,
    states: Vec<f32>,
    bring: bool,
    pub(super) stale: bool,
    pub(super) at: TopologyItem,
    pub(super) idle_at: usize,
    pub(super) pointer: Option<Point<Pixels>>,
    pub(super) hover: Option<Spot>,
    pub(super) drag: WeakEntity<Option<Drag>>,
    pub(super) lost: usize,
    pub(super) sight: [gpui_kit::Bounds<Pixels>; 2],
    menu: Option<Spot>,
    pub(super) focus: ListFocus,
    pub(super) tray_focus: ListFocus,
    pub(super) scroll: ScrollHandle,
    pub(super) tray: ScrollHandle,
    ground: Entity<Ground>,
}

fn selected(hosts: &[TopologyHost]) -> bool {
    hosts.iter().any(|host| host.selected)
}

impl Graph {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let tunnels = store.read(cx).core().tunnels();
        let pulse = store.read(cx).pulse(ModelId::Tunnels).clone();
        let renew = |s: &mut Self, cx: &mut Context<Self>| {
            s.stale = true;
            cx.notify()
        };
        cx.observe(&pulse, move |s, _, cx| renew(s, cx)).detach();
        cx.observe(&store, move |s, _, cx| renew(s, cx)).detach();
        Self {
            ground: cx.new(|_| Ground(store.clone())),
            store,
            tunnels,
            shown: Rc::default(),
            names: Names::default(),
            ends: vec![],
            sizes: TopologySizes {
                host_width: 0.,
                host_height: 0.,
                label_width: 0.,
                label_above: 0.,
                label_below: 0.,
                gap: 0.,
                label_widths: vec![],
            },
            plan: Rc::default(),
            drawn: Rc::default(),
            from: None,
            travel: 0,
            origin: Point::default(),
            chips: vec![],
            states: vec![],
            bring: false,
            stale: true,
            at: TopologyItem::Host { index: 0 },
            idle_at: 0,
            pointer: None,
            hover: None,
            drag: WeakEntity::new_invalid(),
            lost: 0,
            sight: Default::default(),
            menu: None,
            focus: ListFocus::new(cx),
            tray_focus: ListFocus::new(cx),
            scroll: ScrollHandle::new(),
            tray: ScrollHandle::new(),
        }
    }

    pub fn focus(&self) -> &gpui_kit::FocusHandle {
        if self.shown.hosts.is_empty() {
            self.tray_focus.row()
        } else {
            self.focus.row()
        }
    }

    pub(super) fn refresh(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.stale = false;
        let store = self.store.read(cx);
        let Some(ids) = store.core().hosts().visible_ids(store.hosts().revision) else {
            return;
        };
        let shown = self.tunnels.topology(ids);
        let (sizes, states, chips) = measure(&shown, store.theme(), w);
        let host = |host: &TopologyHost| format!("topology-host {}", host.id).into();
        let link = |TopologyLink { key, .. }: &TopologyLink| format!("topology-link {} {} {}", key.a, key.b, key.direct).into();
        let names = Names {
            hosts: shown.hosts.iter().map(host).collect(),
            links: shown.links.iter().map(link).collect(),
            idle: shown.idle.iter().map(host).collect(),
        };
        let ends: Vec<_> = shown.links.iter().map(|link| link.ends).collect();
        let focused = if self.tray_focus.owns(w) {
            self.names.idle.get(self.idle_at).cloned()
        } else {
            self.name(self.at).filter(|_| self.focus.owns(w)).cloned()
        };
        let stood = focused.is_some().then(|| self.stand(self.tray_focus.owns(w))).flatten();
        let stood = stood.and_then(|(place, item, handle)| inside(handle, place + handle.offset(), item).then_some(place));
        let old = std::mem::replace(&mut self.names, names);
        let moved = (old.hosts.len(), &self.ends, &self.sizes) != (shown.hosts.len(), &ends, &sizes);
        if moved {
            self.plan = topology_plan(shown.hosts.len() as u32, ends.clone(), sizes.clone()).into();
            (self.ends, self.sizes) = (ends, sizes)
        }
        (self.shown, self.states, self.chips) = (shown.into(), states, chips);
        if moved || (&old.hosts, &old.links) != (&self.names.hosts, &self.names.links) {
            self.go(&old)
        }
        let find = |new: &[SharedString], name: Option<&SharedString>| new.iter().position(|other| Some(other) == name);
        let (host, link) = (
            |i: usize| TopologyItem::Host { index: i as u32 },
            |i: usize| TopologyItem::Link { index: i as u32 },
        );
        let (at, count) = (self.at, self.names.hosts.len());
        self.at = match at {
            TopologyItem::Host { index } => find(&self.names.hosts, old.hosts.get(index as usize)).map(host),
            TopologyItem::Link { index } => find(&self.names.links, old.links.get(index as usize)).map(link),
        }
        .unwrap_or_else(|| match at {
            TopologyItem::Host { index } => host((index as usize).min(count.saturating_sub(1))),
            TopologyItem::Link { .. } => host(0),
        });
        self.idle_at = find(&self.names.idle, old.idle.get(self.idle_at)).unwrap_or(self.idle_at.min(self.names.idle.len().saturating_sub(1)));
        if focused.is_some() {
            self.keep(focused, stood, w, cx)
        }
    }

    fn stand(&self, tray: bool) -> Option<(Point<Pixels>, Size<Pixels>, &ScrollHandle)> {
        if tray {
            let (left, width) = self.chips.get(self.idle_at)?;
            return Some((point(px(*left), px(0.)), size(px(*width), px(0.)), &self.tray));
        }
        let sizes = &self.sizes;
        let (place, width, height) = match self.at {
            TopologyItem::Host { index } => (self.plan.hosts.get(index as usize)?, sizes.host_width, sizes.host_height),
            TopologyItem::Link { index } => {
                let height = sizes.label_above + sizes.label_below;
                (self.plan.labels.get(index as usize)?, sizes.label_width, height)
            }
        };
        Some((self.origin + point(px(place.x), px(place.y)), size(px(width), px(height)), &self.scroll))
    }

    fn keep(&mut self, focused: Option<SharedString>, stood: Option<Point<Pixels>>, w: &mut Window, cx: &mut Context<Self>) {
        let find = |names: &[SharedString]| names.iter().position(|name| Some(name) == focused.as_ref());
        let tray = self.tray_focus.owns(w);
        let (card, chip) = (find(&self.names.hosts), find(&self.names.idle));
        let stays = if tray { chip.is_some() } else { self.name(self.at) == focused.as_ref() };
        if stays {
            let moved = |place| self.stand(tray).is_some_and(|(now, ..)| now != place);
            if stood.is_some_and(moved) {
                if tray { self.show_chip() } else { self.bring = true }
            }
            return;
        }
        let left = if tray { !self.names.idle.is_empty() } else { self.names.hosts.is_empty() };
        let tray = chip.is_some() || card.is_none() && left;
        let focus = if tray {
            self.idle_at = chip.unwrap_or(self.idle_at);
            self.show_chip();
            &self.tray_focus
        } else {
            self.at = card.map_or(self.at, |i| TopologyItem::Host { index: i as u32 });
            self.bring = true;
            &self.focus
        };
        let row = focus.row().clone();
        w.defer(cx, move |w, cx| row.focus(w, cx))
    }

    fn name(&self, item: TopologyItem) -> Option<&SharedString> {
        match item {
            TopologyItem::Host { index } => self.names.hosts.get(index as usize),
            TopologyItem::Link { index } => self.names.links.get(index as usize),
        }
    }

    fn show_chip(&self) {
        if let Some((place, item, tray)) = self.stand(true) {
            reveal(tray, tray.bounds().size, place, item, px(0.))
        }
    }

    fn go(&mut self, old: &Names) {
        fn stood<T: Clone>(old: &[SharedString], new: &[SharedString], drawn: &[T], plan: &[T]) -> Vec<T> {
            let place = |(name, to): (&SharedString, &T)| {
                let from = old.iter().position(|other| other == name).and_then(|i| drawn.get(i));
                from.unwrap_or(to).clone()
            };
            new.iter().zip(plan).map(place).collect()
        }
        let (names, plan, drawn) = (&self.names, &self.plan, &self.drawn);
        let from = TopologyPlan {
            hosts: stood(&old.hosts, &names.hosts, &drawn.hosts, &plan.hosts),
            labels: stood(&old.links, &names.links, &drawn.labels, &plan.labels),
            lines: stood(&old.links, &names.links, &drawn.lines, &plan.lines),
            ..**plan
        };
        self.from = (from != **plan).then_some((from, self.origin));
        self.travel += 1;
        self.drawn = plan.clone()
    }

    pub(super) fn source(&self, id: &str) -> Option<Spot> {
        let find = |hosts: &[TopologyHost]| hosts.iter().position(|host| host.can_forward && host.connection.as_deref() == Some(id));
        find(&self.shown.hosts).map(Spot::Host).or_else(|| find(&self.shown.idle).map(Spot::Idle))
    }

    pub(super) fn host(&self, spot: Spot) -> Option<&TopologyHost> {
        match spot {
            Spot::Host(i) => self.shown.hosts.get(i),
            Spot::Idle(i) => self.shown.idle.get(i),
            Spot::Link(_) => None,
        }
    }

    pub(super) fn edge(&self, spot: Spot) -> Option<Point<Pixels>> {
        Some(match spot {
            Spot::Idle(i) => {
                let (left, width) = self.chips[i];
                let area = self.tray.bounds();
                point(area.left() + self.tray.offset().x + px(left + width), area.center().y) - self.scroll.bounds().origin
            }
            Spot::Link(_) => return None,
            Spot::Host(i) => {
                let TopologyPoint { x, y } = self.drawn.hosts[i];
                self.scroll.offset() + self.origin + point(px(x + self.sizes.host_width), px(y + self.sizes.host_height / 2.))
            }
        })
    }

    pub(super) fn spot(&self, at: Point<Pixels>) -> Option<Spot> {
        let round = |spot: Spot, x: f32, y: f32| self.hover == Some(spot) && x.hypot(y) <= self.sizes.host_height / HEIGHT * ADD / 2.;
        let within = |x: f32, y: f32, width: f32, height: f32| (0. ..=width).contains(&x) && (0. ..=height).contains(&y);
        let tray = self.tray.bounds();
        if !self.sight[1].contains(&at) {
            return None;
        }
        if !self.shown.idle.is_empty() && tray.contains(&at) {
            let x = f32::from(at.x - tray.left() - self.tray.offset().x);
            let y = f32::from(at.y - tray.center().y);
            let over = |(i, (left, width)): (usize, &(f32, f32))| within(x - left, 0., *width, 0.) || round(Spot::Idle(i), x - left - width, y);
            return self.chips.iter().enumerate().position(over).map(Spot::Idle);
        }
        if !self.scroll.bounds().contains(&at) {
            return None;
        }
        let at = at - self.scroll.bounds().origin - self.scroll.offset() - self.origin;
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        let TopologySizes {
            host_width,
            host_height,
            label_width,
            label_above,
            label_below,
            ..
        } = self.sizes;
        let host = |(i, place): (usize, &TopologyPoint)| {
            let (x, y) = (x - place.x, y - place.y);
            within(x, y, host_width, host_height) || round(Spot::Host(i), x - host_width, y - host_height / 2.)
        };
        if let Some(i) = self.drawn.hosts.iter().enumerate().position(host) {
            return Some(Spot::Host(i));
        }
        let label = |(i, place): (usize, &TopologyPoint)| {
            let (x, y, chip) = (x - place.x, y - place.y, 2. * label_above);
            let row = |y: f32, width: f32, height: f32| within(x - (label_width - width) / 2., y, width, height);
            row(y, self.sizes.label_widths[i], chip) || self.states[i] > 0. && row(y - chip, self.states[i], label_below - label_above)
        };
        if let Some(i) = self.drawn.labels.iter().enumerate().position(label) {
            return Some(Spot::Link(i));
        }
        let lines = self.drawn.lines.iter().map(|line| distance(line, x, y)).enumerate();
        let ink = |far: f32| (far - host_height / HEIGHT).max(0.);
        let first = |a: &(usize, f32), b: &(usize, f32)| ink(a.1).total_cmp(&ink(b.1)).then_with(|| self.rank(b.0).cmp(&self.rank(a.0)));
        let (i, _) = lines.filter(|(_, far)| *far <= REACH).min_by(first)?;
        Some(Spot::Link(i))
    }

    fn rank(&self, i: usize) -> (bool, bool, usize) {
        let selected = self.shown.links[i].selected;
        (selected || self.hover == Some(Spot::Link(i)), selected, i)
    }

    fn select(&mut self, spot: Spot, cx: &mut Context<Self>) {
        if self.drag(cx).is_some() {
            return;
        }
        match spot {
            Spot::Host(i) => self.at = TopologyItem::Host { index: i as u32 },
            Spot::Link(i) => self.at = TopologyItem::Link { index: i as u32 },
            Spot::Idle(i) => self.idle_at = i,
        }
        if let Spot::Link(i) = spot {
            self.tunnels.select_link(Some(self.shown.links[i].key.clone()))
        } else if let Some(id) = self.host(spot).and_then(|host| host.connection.clone()) {
            self.store.read(cx).core().hosts().select_host(Some(id))
        }
        cx.notify()
    }

    fn press(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        match self.spot(at) {
            Some(link @ Spot::Link(_)) => self.select(link, cx),
            Some(_) => {}
            None => {
                self.tunnels.select_link(None);
                self.store.read(cx).core().hosts().select_host(None)
            }
        }
    }

    fn point(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        self.pointer = at;
        if at.and_then(|at| self.spot(at)) != self.hover {
            cx.notify()
        }
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some((axis, ahead)) = ui::list_nav::heading(e).filter(|_| self.focus.owns(w)) else {
            return;
        };
        cx.stop_propagation();
        let step = match (axis, ahead) {
            (Axis::Horizontal, false) => TopologyStep::Left,
            (Axis::Horizontal, true) => TopologyStep::Right,
            (Axis::Vertical, false) => TopologyStep::Up,
            (Axis::Vertical, true) => TopologyStep::Down,
        };
        let Some(next) = topology_step(&self.plan, &self.sizes, self.at, step) else {
            return;
        };
        self.at = next;
        self.bring = true;
        self.focus.row().focus(w, cx);
        cx.notify()
    }

    fn tray_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some((Axis::Horizontal, ahead)) = ui::list_nav::heading(e).filter(|_| self.tray_focus.owns(w)) else {
            return;
        };
        cx.stop_propagation();
        let Some(next) = ui::list_nav::step(ahead, Some(self.idle_at), self.chips.len(), false) else {
            return;
        };
        self.idle_at = next;
        self.show_chip();
        self.tray_focus.row().focus(w, cx);
        cx.notify()
    }

    fn margin(&self) -> Pixels {
        px(self.sizes.host_width / HOST * ADD / 2.)
    }

    fn edging(&self, spot: Spot, cx: &App) -> Edge {
        let Some(host) = self.host(spot) else { return Edge::Plain };
        if self.aimed(cx).is_some_and(|(id, _)| host.connection.as_ref() == Some(id)) {
            Edge::Target
        } else if host.selected {
            Edge::Chosen
        } else {
            Edge::Plain
        }
    }

    fn names_of(&self, spot: Spot) -> &SharedString {
        match spot {
            Spot::Host(i) => &self.names.hosts[i],
            Spot::Link(i) => &self.names.links[i],
            Spot::Idle(i) => &self.names.idle[i],
        }
    }

    fn button(&self, spot: Spot, label: SharedString, edge: Edge, theme: &Theme, cx: &Context<Self>) -> gpui_kit::base::Button {
        let (name, focus, current, chosen) = match spot {
            Spot::Host(i) => (
                &self.names.hosts[i],
                &self.focus,
                self.at == TopologyItem::Host { index: i as u32 },
                self.shown.hosts[i].selected,
            ),
            Spot::Link(i) => (
                &self.names.links[i],
                &self.focus,
                self.at == TopologyItem::Link { index: i as u32 },
                self.shown.links[i].selected,
            ),
            Spot::Idle(i) => (&self.names.idle[i], &self.tray_focus, self.idle_at == i, self.shown.idle[i].selected),
        };
        let button = ui::control(name.clone(), label, theme).debug_selector(move || format!("topology-{spot:?}"));
        let button = face(button, edge, matches!(spot, Spot::Host(_)), theme);
        let button = if self.host(spot).is_some_and(|host| host.connection.is_none()) {
            button.role(gpui_kit::Role::ListItem)
        } else {
            ui::row_semantics(button, chosen, ui::RowKind::Nav).on_click(cx.listener(move |s, _, _, cx| s.select(spot, cx)))
        };
        ui::list_nav::rove(button, current, focus)
    }

    fn menu(&self, spot: Spot, button: gpui_kit::base::Button, cx: &Context<Self>) -> gpui_kit::base::Button {
        let Some(id) = self.host(spot).and_then(|host| host.connection.clone()) else {
            return button;
        };
        let actions = self.store.read(cx).overview.clone();
        let show = move |at: Point<Pixels>, cx: &mut App| actions.update(cx, |actions, cx| actions.menu(vec![id.clone()], at, cx));
        let (view, open) = (cx.weak_entity(), show.clone());
        let button = ui::context_area(button, move |opening, w, cx| {
            let _ = view.update(cx, |s, cx| {
                if s.drag(cx).is_some() {
                    return;
                }
                s.select(spot, cx);
                match opening {
                    ui::Opening::Pointer(at) => {
                        let focus = if matches!(spot, Spot::Idle(_)) { &s.tray_focus } else { &s.focus };
                        focus.row().focus(w, cx);
                        open(at, cx)
                    }
                    ui::Opening::Keyboard => s.menu = Some(spot),
                }
            });
        });
        let view = cx.weak_entity();
        button.when(self.menu == Some(spot), |e| {
            e.child(ui::context_anchor(move |at, _, cx| {
                let _ = view.update(cx, |s, _| s.menu = None);
                show(at, cx)
            }))
        })
    }

    fn dimmed(&self, host: &TopologyHost, cx: &App) -> bool {
        self.drag(cx).is_some() && !host.can_forward
    }

    fn near(&self, i: usize) -> bool {
        let chosen = |i: u32| self.shown.hosts[i as usize].selected;
        !selected(&self.shown.hosts)
            || chosen(i as u32)
            || self.ends.iter().any(|ends| {
                let i = i as u32;
                ends.from == i && chosen(ends.to) || ends.to == i && chosen(ends.from)
            })
    }

    fn card(&self, i: usize, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let m = &theme.metrics;
        let (host, place) = (&self.shown.hosts[i], self.drawn.hosts[i]);
        let edge = self.edging(Spot::Host(i), cx);
        let share = if !self.near(i) {
            DIM
        } else if self.dimmed(host, cx) {
            m.disabled_opacity
        } else {
            1.
        };
        let button = self
            .button(Spot::Host(i), spoken([&*host.name, &host.note]).into(), edge, theme, cx)
            .size_full()
            .px(px(10. * m.scale))
            .gap(px(10. * m.scale))
            .rounded(px(m.radius_panel))
            .justify_start()
            .opacity(share)
            .child(emblem(host, edge, theme))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        ui::clipped("name", host.name.clone(), theme)
                            .text_ellipsis_middle()
                            .text_size(px(m.body))
                            .line_height(px(18. * m.scale))
                            .font_weight(ui::SEMIBOLD)
                            .text_color(theme.color(TextEmphasis)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(m.count))
                            .line_height(px(14. * m.scale))
                            .font_features(ui::numeric())
                            .text_color(theme.color(if edge == Edge::Chosen { TextSelected } else { TextTertiary }))
                            .child(host.note.clone()),
                    ),
            );
        div()
            .absolute()
            .left(px(place.x))
            .top(px(place.y))
            .w(px(self.sizes.host_width))
            .h(px(self.sizes.host_height))
            .rounded(px(m.radius_panel))
            .bg(theme.color(Background))
            .child(self.menu(Spot::Host(i), button, cx))
            .into_any_element()
    }

    fn ink(&self, i: usize, theme: &Theme) -> Option<Hsla> {
        let tone = self.shown.links[i].state.as_ref()?.tone;
        matches!(tone, LatencyTone::Warning | LatencyTone::Alert).then(|| theme.color(ui::chart::tone(tone, Text)))
    }

    fn look(&self, i: usize, theme: &Theme) -> Look {
        let link = &self.shown.links[i];
        let lit = link.selected || self.hover == Some(Spot::Link(i));
        let strong = theme.color(if link.selected { TextEmphasis } else { Text });
        let look = match self.ink(i, theme) {
            Some(ink) => Look {
                wide: lit,
                port: strong,
                ..Look::strong(ink)
            },
            None if lit => Look::strong(strong),
            None => Look::plain(false, theme),
        };
        let share = if self.far(i) { DIM } else { 1. };
        let port = if lit { look.port } else { Look::plain(false, theme).port };
        Look {
            line: look.line.opacity(share),
            end: look.end.opacity(share),
            port: port.opacity(share),
            dotted: link.direct,
            ..look
        }
    }

    fn far(&self, i: usize) -> bool {
        let ends = self.ends[i];
        let chosen = |i: u32| self.shown.hosts[i as usize].selected;
        selected(&self.shown.hosts) && !chosen(ends.from) && !chosen(ends.to)
    }

    fn label(&self, i: usize, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let (link, place) = (&self.shown.links[i], self.drawn.labels[i]);
        let ink = self.ink(i, theme);
        let color = |chosen, plain| theme.color(if link.selected { chosen } else { plain });
        let edge = match ink {
            Some(ink) => Edge::Tone(ink),
            None if link.selected => Edge::Chosen,
            None => Edge::Plain,
        };
        let glyph = match ink {
            Some(_) => Some(Glyph::Warning),
            None => (!link.direct).then_some(Glyph::Lock),
        };
        let share = if self.far(i) { DIM } else { 1. };
        let small = |e: Div| e.text_size(px(m.count)).line_height(px(14. * m.scale));
        let chip = self
            .button(Spot::Link(i), link.spoken.clone().into(), edge, theme, cx)
            .flex_none()
            .w(px(self.sizes.label_widths[i]))
            .h(px(CHIP * m.scale))
            .gap(px(m.spacing[0]))
            .rounded(px(m.radius))
            .whitespace_nowrap()
            .text_size(px(m.caption))
            .text_color(color(TextEmphasis, Text))
            .opacity(share)
            .when(link.selected, |e| e.font_weight(ui::SEMIBOLD).bg(theme.color(SelectionRow)))
            .when(self.hover == Some(Spot::Link(i)) && !link.selected, |e| e.bg(theme.color(HoverRow)))
            .children(glyph.map(|glyph| icon(glyph, px(m.caption), ink.unwrap_or(color(TextSelected, TextTertiary))).flex_none()))
            .child(link.way.clone())
            .children(
                link.transport
                    .clone()
                    .map(|transport| small(div()).text_color(color(TextSelected, TextTertiary)).child(transport)),
            );
        div()
            .absolute()
            .left(px(place.x))
            .top(px(place.y))
            .w(px(self.sizes.label_width))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(3. * m.scale))
            .child(div().rounded(px(m.radius)).bg(theme.color(Background)).child(chip))
            .children(link.state.as_ref().map(|state| {
                let text = small(div())
                    .debug_selector(move || format!("topology-state-{i}"))
                    .opacity(share)
                    .flex()
                    .items_center()
                    .gap(px(WAIT * m.scale))
                    .whitespace_nowrap()
                    .font_features(ui::numeric())
                    .text_color(ink.unwrap_or(color(Text, TextTertiary)))
                    .when(link.dot == Some(TunnelDot::Connecting), |e| {
                        e.child(ui::spinner(theme).size(px(TURN * m.scale)))
                    })
                    .child(state.text.clone());
                div().when(self.far(i), |e| e.bg(theme.color(Background))).child(text)
            }))
    }

    fn dot(&self, spot: Spot, at: Point<Pixels>, share: f32, theme: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let host = self.host(spot).filter(|host| host.can_forward && share > 0.)?;
        let id = host.connection.clone()?;
        let view = cx.weak_entity();
        let half = px(ADD * theme.metrics.scale / 2.);
        let dot = ui::tooltip(
            (ElementId::from(self.names_of(spot).clone()), "dot"),
            self.shown.labels.drag.clone(),
            add(theme),
            theme,
        )
        .debug_selector(|| "topology-add".into())
        .absolute()
        .left(at.x - half)
        .top(at.y - half)
        .opacity(share)
        .on_mouse_down(MouseButton::Left, move |e, w, cx| {
            cx.stop_propagation();
            let _ = view.update(cx, |s, cx| s.grab(id.clone(), e.position, w, cx));
        });
        Some(dot.into_any_element())
    }

    fn settle(&mut self, view: Size<Pixels>, share: f32, w: &Window) -> Point<Pixels> {
        let margin = self.margin();
        let place = |room: Pixels, length: f32| w.pixel_snap(((room - px(length)) / 2.).max(margin));
        let origin = point(place(view.width, self.plan.width), place(view.height, self.plan.height));
        self.origin = match &self.from {
            Some((_, from)) => *from + (origin - *from) * share,
            None => origin,
        };
        origin
    }

    fn area(&mut self, view: Size<Pixels>, share: f32, dots: Vec<f32>, w: &Window, cx: &Context<Self>) -> Div {
        let origin = self.settle(view, share, w);
        let margin = self.margin();
        let (width, height) = (px(self.plan.width), px(self.plan.height));
        if std::mem::take(&mut self.bring)
            && let Some((place, item, area)) = self.stand(false)
        {
            reveal(area, view, place + origin - self.origin, item, margin)
        }
        let theme = self.store.read(cx).theme();
        let line = theme.metrics.accent_line;
        let looks: Rc<[Look]> = (0..self.shown.links.len()).map(|i| self.look(i, theme)).collect();
        let mut order: Vec<_> = (0..looks.len()).collect();
        order.sort_by_key(|i| self.rank(*i));
        let order: Rc<[usize]> = order.into();
        let layer = |ground: Option<Hsla>| {
            let (looks, order, plan) = (looks.clone(), order.clone(), self.drawn.clone());
            let paint = move |area: gpui_kit::Bounds<Pixels>, _, w: &mut Window, _: &mut App| {
                for &i in order.iter() {
                    match ground {
                        None => course(&plan.lines[i], &looks[i], line, area.origin, w),
                        Some(ground) => ends(&plan.lines[i], &looks[i], line, ground, area.origin, w),
                    }
                }
            };
            canvas(|_, _, _| (), paint).absolute().size_full()
        };
        let edge = |i: usize| {
            let TopologyPoint { x, y } = self.drawn.hosts[i];
            point(px(x + self.sizes.host_width), px(y + self.sizes.host_height / 2.))
        };
        let hosts = 0..self.shown.hosts.len();
        let graph = div()
            .debug_selector(|| "topology-graph".into())
            .absolute()
            .left(self.origin.x)
            .top(self.origin.y)
            .w(width)
            .h(height)
            .child(layer(None))
            .children((0..looks.len()).map(|i| self.label(i, theme, cx)))
            .children(hosts.clone().map(|i| self.card(i, theme, cx)))
            .child(layer(Some(theme.color(Background))))
            .children(hosts.filter_map(|i| self.dot(Spot::Host(i), edge(i), dots[i], theme, cx)));
        let extent = |room: Pixels, length: Pixels| room.max(length + margin * 2.);
        let body = div()
            .flex_none()
            .relative()
            .w(extent(view.width, width))
            .h(extent(view.height, height))
            .child(graph);
        div().size_full().child(
            ui::scroll("topology-area", div().size_full(), ui::ScrollAxis::Both)
                .handle(&self.scroll)
                .child(body),
        )
    }

    fn vacant(&self, theme: &Theme) -> Div {
        let m = &theme.metrics;
        let labels = &self.shown.labels;
        let center = div().absolute().inset_0().flex().items_center().justify_center();
        if self.shown.loading {
            return center.child(ui::spinner(theme));
        }
        let hint = (labels.empty_hint.clone().into(), 480. * m.scale);
        center.child(
            ui::empty_state(None, labels.empty.clone(), Some(hint), theme)
                .debug_selector(|| "topology-empty".into())
                .gap(px(m.spacing[0]))
                .text_color(theme.color(TextEmphasis)),
        )
    }

    fn legend(&self, theme: &Theme) -> Div {
        let m = &theme.metrics;
        let labels = &self.shown.labels;
        let item = |dotted: bool, text: &str| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6. * m.scale))
                .child(sample(dotted, theme))
                .child(text.to_owned())
        };
        let lines = div()
            .debug_selector(|| "topology-legend".into())
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(m.spacing[3]))
            .child(item(false, &labels.tunnel))
            .child(item(true, &labels.plain))
            .child(ui::clipped("direction", labels.direction.clone(), theme).min_w_0());
        note_bar(theme).child(lines).children(
            self.shown
                .note
                .clone()
                .map(|text| ui::clipped("note", text, theme).debug_selector(|| "topology-note".into()).min_w_0()),
        )
    }

    fn chip(&self, i: usize, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let m = &theme.metrics;
        let (host, (left, width)) = (&self.shown.idle[i], self.chips[i]);
        let button = self
            .button(
                Spot::Idle(i),
                spoken([&*host.name, &host.note]).into(),
                self.edging(Spot::Idle(i), cx),
                theme,
                cx,
            )
            .absolute()
            .left(px(left))
            .w(px(width))
            .h(px(m.h28))
            .gap(px(m.spacing[1]))
            .rounded(px(m.radius))
            .whitespace_nowrap()
            .text_size(px(m.caption))
            .text_color(theme.color(if host.connected { TextEmphasis } else { TextTertiary }))
            .when(self.dimmed(host, cx), |e| e.opacity(m.disabled_opacity))
            .child(picture(host, m.icon_small, theme))
            .child(host.name.clone())
            .child(status(host, theme));
        let button = self.menu(Spot::Idle(i), button, cx);
        let Some(id) = host.connection.clone().filter(|_| host.can_forward) else {
            return button.into_any_element();
        };
        let view = cx.weak_entity();
        button
            .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                let _ = view.update(cx, |s, cx| s.grab(id.clone(), e.position, w, cx));
            })
            .into_any_element()
    }

    fn idle(&self, dots: Vec<f32>, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let (offset, room) = (self.tray.offset().x, self.tray.bounds().size.width);
        let seen = |(left, width): &(f32, f32)| px(left + width) + offset >= px(0.) && px(*left) + offset <= room.max(px(1.));
        let row = div()
            .id(("topology-chips", self.lost))
            .flex_none()
            .relative()
            .w(px(self.chips.last().map_or(0., |(left, width)| left + width + ADD * m.scale / 2.)))
            .h(px(m.h28))
            .children((0..self.chips.len()).filter(|i| seen(&self.chips[*i])).map(|i| self.chip(i, theme, cx)))
            .children((0..self.chips.len()).filter_map(|i| {
                let (left, width) = self.chips[i];
                self.dot(Spot::Idle(i), point(px(left + width), px(m.h28 / 2.)), dots[i], theme, cx)
            }));
        let labels = &self.shown.labels;
        let area = ui::list_nav::roving(
            ui::scroll("topology-tray", div().flex_1().min_w_0(), ui::ScrollAxis::Horizontal)
                .bare()
                .handle(&self.tray)
                .child(row),
            &self.tray_focus,
            true,
            ui::RowKind::Nav,
            labels.idle.clone(),
        )
        .on_key_down(cx.listener(Self::tray_key));
        div()
            .debug_selector(|| "topology-idle".into())
            .flex()
            .flex_none()
            .items_center()
            .h(px(m.h48))
            .px(px(m.spacing[2]))
            .gap(px(m.spacing[1]))
            .border_t(px(m.separator))
            .border_color(theme.color(Separator))
            .text_size(px(m.caption))
            .text_color(theme.color(TextTertiary))
            .child(div().flex_none().child(labels.idle.clone()))
            .child(area)
    }

    fn fades(&self, spots: impl Iterator<Item = Spot>, w: &mut Window, cx: &mut App) -> Vec<f32> {
        let motion = self.store.read(cx).theme().motion;
        let keyboard = w.last_input_was_keyboard();
        let focused = match self.at {
            TopologyItem::Host { index } if keyboard && self.focus.row().is_focused(w) => Some(Spot::Host(index as usize)),
            _ if keyboard && self.tray_focus.row().is_focused(w) => Some(Spot::Idle(self.idle_at)),
            _ => None,
        };
        let source = self.drag(cx).is_some().then(|| self.dragged(cx));
        let lit = |spot| source.map_or(self.hover == spot || focused == spot, |source| source == spot);
        let share = |spot: Spot| ui::motion::fade((ElementId::from(self.names_of(spot).clone()), "add"), lit(Some(spot)), motion, w, cx);
        spots.map(share).collect()
    }
}

fn reveal(handle: &ScrollHandle, view: Size<Pixels>, place: Point<Pixels>, item: Size<Pixels>, margin: Pixels) {
    let offset = handle.offset();
    let bring = |offset: Pixels, start: Pixels, length: Pixels, room: Pixels| offset.min(room - start - length - margin).max(margin - start).min(px(0.));
    handle.set_offset(point(
        bring(offset.x, place.x, item.width, view.width),
        bring(offset.y, place.y, item.height, view.height),
    ))
}

fn inside(handle: &ScrollHandle, place: Point<Pixels>, item: Size<Pixels>) -> bool {
    let (room, end) = (handle.bounds().size, place + point(item.width, item.height));
    place.x >= px(0.) && place.y >= px(0.) && end.x <= room.width && end.y <= room.height
}

fn measure(shown: &Topology, theme: &Theme, w: &Window) -> (TopologySizes, Vec<f32>, Vec<(f32, f32)>) {
    let m = &theme.metrics;
    let style = w.text_style();
    let width = |text: &str, size: f32, bold: bool, digits: bool| {
        let mut run = style.to_run(text.len());
        if bold {
            run.font.weight = ui::SEMIBOLD
        }
        if digits {
            run.font.features = ui::numeric()
        }
        f32::from(w.text_system().shape_line(SharedString::from(text.to_owned()), px(size), &[run], None).width)
    };
    let even = |width: f32| (width / 2.).ceil() * 2.;
    let lead = |glyph: bool| if glyph { m.caption + m.spacing[0] } else { 0. };
    let chip = |link: &TopologyLink| {
        let warned = link
            .state
            .as_ref()
            .is_some_and(|state| matches!(state.tone, LatencyTone::Warning | LatencyTone::Alert));
        let way = width(&link.way, m.caption, true, false);
        let transport = link.transport.as_ref().map_or(0., |text| width(text, m.count, true, false) + m.spacing[0]);
        even(2. * m.spacing[1] + lead(warned || !link.direct) + way + transport)
    };
    let state = |link: &TopologyLink| {
        let state = link.state.as_ref()?;
        let wait = if link.dot == Some(TunnelDot::Connecting) {
            (TURN + WAIT) * m.scale
        } else {
            0.
        };
        Some(even(width(&state.text, m.count, false, true) + wait))
    };
    let label_widths: Vec<_> = shown.links.iter().map(chip).collect();
    let states: Vec<_> = shown.links.iter().map(|link| state(link).unwrap_or_default()).collect();
    let widest = label_widths.iter().chain(&states).copied().fold(0., f32::max);
    let mut left = 0.;
    let chips = shown.idle.iter().map(|host| {
        let width = (2. * 10. * m.scale + m.icon_small + 3. * m.spacing[1] + width(&host.name, m.caption, false, false)).ceil();
        let place = (left, width);
        left += width + m.spacing[1];
        place
    });
    let sizes = TopologySizes {
        host_width: HOST * m.scale,
        host_height: HEIGHT * m.scale,
        label_width: widest,
        label_above: CHIP / 2. * m.scale,
        label_below: BELOW * m.scale,
        gap: GAP * m.scale,
        label_widths,
    };
    (sizes, states, chips.collect())
}

impl Render for Graph {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tunnels = self.tunnels.clone();
        crate::latency::hold("topology-claim", move |on| tunnels.claim_topology(on), w, cx);
        self.drag = w.use_keyed_state("topology-drag", cx, |_, _| None).downgrade();
        if self.stale {
            self.refresh(w, cx)
        }
        let motion = self.store.read(cx).theme().motion;
        let mut share = 1.;
        if let Some((from, _)) = &self.from {
            share = ui::motion::travel(("topology-travel", self.travel), motion, w, cx);
            if share < 1. {
                self.drawn = between(from, &self.plan, share).into()
            } else {
                self.from = None;
                self.drawn = self.plan.clone()
            }
        }
        self.settle(self.scroll.bounds().size, share, w);
        self.aim(w.mouse_position(), cx);
        self.hover = self.pointer.and_then(|at| self.spot(at));
        let [hosts, idle] = [
            self.fades((0..self.shown.hosts.len()).map(Spot::Host), w, cx),
            self.fades((0..self.shown.idle.len()).map(Spot::Idle), w, cx),
        ];
        let theme = self.store.read(cx).theme();
        let view = cx.entity();
        let empty = self.shown.links.is_empty();
        let graph = ui::list_nav::roving(
            div().id("topology").relative().flex_1().min_h_0(),
            &self.focus,
            !self.shown.hosts.is_empty(),
            ui::RowKind::Nav,
            t("ui-hosts-topology"),
        )
        .on_key_down(cx.listener(Self::key))
        .on_click(cx.listener(|s, e: &gpui_kit::ClickEvent, _, cx| s.press(e.position(), cx)))
        .child(div().absolute().inset_0().child(self.ground.clone()))
        .child(container_query(move |size, w, cx| view.update(cx, |s, cx| s.area(size, share, hosts, w, cx))))
        .when(empty, |e| e.child(self.vacant(theme)));
        let stage = div()
            .id("topology-stage")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| s.point(Some(e.position), cx)))
            .on_hover(cx.listener(|s, over: &bool, _, cx| {
                if !over {
                    s.point(None, cx)
                }
            }))
            .child(graph)
            .when(!self.shown.idle.is_empty(), |e| e.child(self.idle(idle, theme, cx)))
            .child(self.pulled(theme, w, cx));
        div().size_full().flex().flex_col().child(self.legend(theme)).child(stage)
    }
}
