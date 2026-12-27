//! Mirrors RokanViews/Dock/DockArea.swift. Only the active panel of an open dock enters the view tree.
//! `lifted` is there while a panel is dragged: GPUI drops its picture with the drag, and files dragged over the window are
//! a drag of GPUI too.
//!
//! A dock that the user opens, closes or maximizes slides from its own side; anything else that changes a size (the
//! window, a splitter, a dropped panel, a page) is there at once. Everything but the drawing works with the final sizes
//! in `Fit`. On its way a panel is laid out at its open size inside a slot that clips it, and a closing one is inert (see
//! ui::fold). `ui::folded` is around a resting panel too, so that the state under its id outlives the slide. The layout
//! arrives after the click, once the settings are written: `Asked` waits for it and `Running` ends when the sizes are
//! reached. The center goes only when a maximized bottom dock has reached its size, and stays away while a side slides
//! beside it. `Store::sliding` keeps the grid of the terminals until then, so they are resized once.
//!
//! The trailing dock slides too when its detail comes or goes with a selection, but not with a section of the page. By the
//! time such a detail leaves, its selection is gone: `left` names the panel, and its view draws what it kept (`keep`).
//!
//! A page fades in with its center and its trailing dock, and the center rises to its place unless it is a terminal; the
//! leading and the bottom dock are there at once, and so is the whole first page of the window (`Store::entered`).
//!
//! The sidebars start with the same field in the same place (`ui::sidebar`), and `SidebarTop` lets that row move the panel.
//! The top bar already closes the leading dock, so the controls are beside the field in the other docks only.
//!
//! Each dock has a focus of its own (`frames`) around its panel and its splitter, and around the rail or the bar that is
//! there while it is closed. It takes over from a control inside that goes away, see shell.rs.
//!
//! The splitters are outside the panels, which clip, so that their lines lie across the separators, and each is the tab
//! stop after its panel. GPUI paints in the order of the tab stops, so the page covers what the leading one draws over it:
//! its line ends with the separator.
mod header;
pub(crate) use header::SidebarTop;
mod model;
pub mod panels;
use crate::{
    bridge::Store,
    theme::{Theme, ThemeColorName::*},
    ui,
};
use gpui_kit::{AnyElement, AnyView, App, Axis, Context, Div, Entity, Window, div, prelude::*, px};
use model::*;
use rokan_app::app::ModelId;
use rokan_app::{
    i18n::t,
    layout::{
        Dock::{self, *},
        LayoutEdit, PageLayout, PanelSlot, arrange,
    },
    theme::Metrics,
};
const RAIL_WIDTH: f32 = 52.;
const SIDEBARS: [&str; 7] = [
    "hosts",
    "transfers-filter",
    "forwards-filter",
    "costs-filter",
    "plugins-filter",
    "container-hosts",
    "manage-hosts",
];
#[derive(Clone, Copy, PartialEq)]
enum Slide {
    Rest,
    Asked,
    Running,
}
pub(crate) fn keep<T: Clone + PartialEq>(last: &mut Option<T>, now: Option<&T>) {
    if now.is_some() && last.as_ref() != now {
        *last = now.cloned()
    }
}
pub struct PanelDef {
    pub id: &'static str,
    pub dock: Dock,
    pub title: &'static str,
    pub view: AnyView,
    pub shown: fn(&Store, &App) -> bool,
    pub summary: fn(&Store, &App) -> Option<String>,
    pub count: fn(&Store, &App) -> u32,
    pub accessory: Option<AnyView>,
    pub own_header: bool,
    pub rail: Option<AnyView>,
    pub heading: Option<fn(&Store, &App) -> String>,
}
impl PanelDef {
    pub fn new(id: &'static str, dock: Dock, title: &'static str, view: AnyView) -> Self {
        Self {
            id,
            dock,
            title,
            view,
            shown: |_, _| true,
            summary: |_, _| None,
            count: |_, _| 0,
            accessory: None,
            own_header: false,
            rail: None,
            heading: None,
        }
    }
}
pub struct DockArea {
    page: &'static str,
    panels: Vec<PanelDef>,
    center: AnyView,
    pub(crate) focus: gpui_kit::FocusHandle,
    pub(crate) center_focus: gpui_kit::FocusHandle,
    frames: [gpui_kit::FocusHandle; 3],
    controls: [Entity<header::Controls>; 3],
    store: Entity<Store>,
    slots: Vec<PanelSlot>,
    layout: PageLayout,
    pub(crate) maximized: bool,
    shown: [bool; 3],
    preview: Option<(Dock, f32)>,
    slide: Slide,
    left: Option<String>,
    section: usize,
    extents: [f32; 3],
    targets: [f32; 3],
    opened: [f32; 3],
    swaps: [f32; 3],
    viewport: gpui_kit::Size<gpui_kit::Pixels>,
    pub error: Option<String>,
    revision: u64,
    lifted: gpui_kit::WeakEntity<header::Drag>,
}
impl DockArea {
    pub fn new(page: &'static str, panels: Vec<PanelDef>, center: AnyView, pulses: &'static [ModelId], store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let s = store.read(cx);
        let slots = Self::slots(&panels, s, cx);
        let layout = arrange(s.core().settings().layout(page.into()), slots.clone());
        cx.observe(&store, |area, _, cx| area.refresh(false, cx)).detach();
        cx.subscribe(&store, |area, _, _: &crate::bridge::SettingsChanged, cx| area.refresh(true, cx))
            .detach();
        if page == "overview" {
            cx.observe(&store.read(cx).features.transfers.clone(), |area, _, cx| {
                if area.layout.bottom.collapsed {
                    cx.notify()
                }
            })
            .detach();
            cx.observe(&store.read(cx).overview.clone(), |area, _, cx| {
                area.refresh(false, cx);
                cx.notify()
            })
            .detach();
        }
        for &model in pulses {
            let pulse = store.read(cx).pulse(model).clone();
            cx.observe(&pulse, |area, _, cx| area.refresh(false, cx)).detach();
            let features = &store.read(cx).features;
            match model {
                ModelId::Transfers => cx.observe(&features.transfers.clone(), |a, _, cx| a.refresh(false, cx)),
                ModelId::Forwards => cx.observe(&features.forwards.clone(), |a, _, cx| a.refresh(false, cx)),
                ModelId::Manage => cx.observe(&features.manage.clone(), |a, _, cx| a.refresh(false, cx)),
                ModelId::Containers => cx.observe(&features.containers.clone(), |a, _, cx| a.refresh(false, cx)),
                ModelId::Ai => cx.observe(&features.ai.clone(), |a, _, cx| a.refresh(false, cx)),
                ModelId::Costs => cx.observe(&features.costs.clone(), |a, _, cx| a.refresh(false, cx)),
                ModelId::Plugins => cx.observe(&features.plugins.clone(), |a, _, cx| a.refresh(false, cx)),
                _ => continue,
            }
            .detach();
        }
        let area = cx.entity().downgrade();
        Self {
            controls: DOCKS.map(|d| cx.new(|_| header::Controls(area.clone(), d))),
            page,
            panels,
            center,
            focus: cx.focus_handle(),
            center_focus: cx.focus_handle(),
            frames: std::array::from_fn(|_| cx.focus_handle()),
            store,
            slots,
            layout,
            maximized: false,
            shown: [false; 3],
            preview: None,
            slide: Slide::Rest,
            left: None,
            section: 0,
            extents: [0.; 3],
            targets: [0.; 3],
            opened: [0.; 3],
            swaps: [1.; 3],
            viewport: Default::default(),
            error: None,
            revision: 0,
            lifted: gpui_kit::WeakEntity::new_invalid(),
        }
    }
    fn slots(panels: &[PanelDef], store: &Store, cx: &App) -> Vec<PanelSlot> {
        panels
            .iter()
            .filter(|p| (p.shown)(store, cx))
            .map(|p| PanelSlot { id: p.id.into(), dock: p.dock })
            .collect()
    }
    fn refresh(&mut self, settings: bool, cx: &mut Context<Self>) {
        let s = self.store.read(cx);
        let section = match self.page {
            "manage" => s.features.manage.read(cx).section() as usize,
            "ai" => s.features.ai.read(cx).state.section as usize,
            _ => 0,
        };
        let selection = std::mem::replace(&mut self.section, section) == section && !settings;
        if !settings
            && self
                .panels
                .iter()
                .filter(|p| (p.shown)(s, cx))
                .map(|p| p.id)
                .eq(self.slots.iter().map(|p| p.id.as_str()))
        {
            return;
        }
        self.slots = Self::slots(&self.panels, s, cx);
        let layout = arrange(s.core().settings().layout(self.page.into()), self.slots.clone());
        if layout != self.layout {
            let old = std::mem::replace(&mut self.layout, layout);
            if selection && old.trailing.panels.is_empty() != self.layout.trailing.panels.is_empty() {
                self.slide = Slide::Running
            }
            self.left = old.trailing.active.or(self.left.take());
            if self.slide == Slide::Asked {
                self.slide = Slide::Running
            }
            if self.layout.bottom.panels.is_empty() {
                self.maximized = false;
            }
            cx.notify()
        }
    }
    fn active(&self, d: Dock) -> Option<&PanelDef> {
        let left = self.left.as_ref().filter(|_| d == Trailing);
        let id = state(&self.layout, d).active.as_ref().or(left)?;
        self.panels.iter().find(|p| p.id == id)
    }
    fn home(&self, panel: &str) -> Option<Dock> {
        DOCKS.into_iter().find(|&d| state(&self.layout, d).panels.iter().any(|id| id == panel))
    }
    fn prefer(&mut self, d: Dock) {
        self.shown[d as usize] = true;
        if d != Bottom {
            self.shown[if d == Leading { 2 } else { 0 }] = false
        }
    }
    #[cfg(any(not(target_os = "macos"), test))]
    pub(crate) fn make_room(&mut self, panel: &str, cx: &mut Context<Self>) {
        if let Some(d) = self.home(panel) {
            self.prefer(d);
            cx.notify()
        }
    }
    pub(crate) fn activate(&mut self, panel: &str, cx: &mut Context<Self>) {
        if let Some(d) = self.home(panel) {
            self.shown[d as usize] = true;
            self.edit(LayoutEdit::Activate { panel: panel.into() }, cx);
            cx.notify();
        }
    }
    pub(crate) fn edit(&mut self, edit: LayoutEdit, cx: &mut Context<Self>) {
        let settings = self.store.read(cx).core().settings();
        let write = settings.edit_layout(self.page.into(), self.slots.clone(), edit);
        self.revision += 1;
        let rev = self.revision;
        cx.spawn(async move |weak, cx| {
            let error = write.wait().await.err().map(|e| e.to_string());
            let _ = weak.update(cx, |area, cx| {
                if area.revision != rev {
                    return;
                }
                if error.is_some() {
                    area.slide = Slide::Rest
                }
                if area.error != error {
                    area.error = error;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn fit(&self, w: &Window, cx: &App) -> Fit {
        let store = self.store.read(cx);
        let m = &store.theme().metrics;
        let size = crate::frame::inner_size(w);
        let footer = if self.page == "overview" && store.overview.read(cx).batch.active() {
            m.h40
        } else {
            0.
        };
        let mut fit = Fit::new(
            m,
            &self.layout,
            (
                f32::from(size.width).max(m.min_window_width),
                f32::from(size.height).max(m.min_window_height) - m.h44 - m.h24 - footer,
            ),
            store.settings().auto_collapse,
            self.shown,
            self.maximized,
            self.preview,
        );
        if self.page == "overview" {
            let batch = &store.overview.read(cx).batch;
            let bottom = &self.layout.bottom;
            if bottom.active.as_deref() == Some("batch-results") && fit.size(Bottom) > 0. && bottom.size.is_none() && !matches!(self.preview, Some((Bottom, _)))
            {
                let table = m.h44 + m.h28 + m.h32 * 7. + m.h40;
                let rows = if batch.expanded.is_empty() { 6. } else { 10. };
                fit.sizes[1] = (m.h32 * rows).min(fit.height + footer - table - m.separator).max(m.dock_min)
            }
        }
        let rows = match (self.page, self.layout.bottom.active.as_deref()) {
            ("containers", Some("container-console")) => Some(m.h44 + m.h32 * 5. + m.h28 * 3.),
            ("ai", Some("ai-history")) => Some(m.h44 * 2. + m.h28 + m.h32 * 5.),
            _ => None,
        };
        if let Some(rows) = rows
            && fit.size(Bottom) > 0.
            && self.layout.bottom.size.is_none()
            && !matches!(self.preview, Some((Bottom, _)))
        {
            fit.sizes[Bottom as usize] = (fit.height - rows - m.separator).clamp(m.bottom_height, m.dock_max);
        }
        fit
    }
    pub(crate) fn center_width(&self, w: &Window, cx: &App) -> f32 {
        self.width_without_side(w, cx) - self.fit(w, cx).size(Trailing)
    }
    pub(crate) fn width_without_side(&self, w: &Window, cx: &App) -> f32 {
        let fit = self.fit(w, cx);
        fit.width - if self.rail(fit).is_some() { RAIL_WIDTH } else { fit.size(Leading) }
    }
    fn uncovered(&self, fit: Fit) -> bool {
        !fit.maximized || self.slide != Slide::Rest && self.extents[Bottom as usize] != fit.height
    }
    pub(crate) fn keeps(&self, focus: &gpui_kit::FocusHandle) -> bool {
        let closed = |d: Dock| state(&self.layout, d).collapsed && self.frames[d as usize] == *focus;
        *focus != self.focus && !DOCKS.into_iter().any(closed)
    }
    pub(crate) fn holds_focus(&self, w: &Window, cx: &App) -> bool {
        DOCKS
            .into_iter()
            .any(|d| !state(&self.layout, d).collapsed && self.frames[d as usize].contains_focused(w, cx))
    }
    pub(crate) fn covers_center(&self, w: &Window, cx: &App) -> bool {
        self.fit(w, cx).maximized
    }
    pub fn center_visible(&self, w: &Window, cx: &App) -> bool {
        self.uncovered(self.fit(w, cx))
    }
    pub fn open(&self, w: &Window, cx: &App) -> [Option<bool>; 3] {
        let fit = self.fit(w, cx);
        DOCKS.map(|d| (!state(&self.layout, d).panels.is_empty()).then(|| fit.size(d) > 0.))
    }
    pub fn toggle(&mut self, d: Dock, w: &Window, cx: &mut Context<Self>) {
        let Some(open) = self.open(w, cx)[d as usize] else { return };
        if open {
            self.shown[d as usize] = false
        } else {
            self.prefer(d)
        }
        if d == Bottom {
            self.maximized = false
        }
        self.slide = Slide::Running;
        if open || state(&self.layout, d).collapsed {
            self.slide = Slide::Asked;
            self.edit(LayoutEdit::Toggle { dock: d }, cx)
        }
        cx.notify();
    }
    fn maximize(&mut self, cx: &mut Context<Self>) {
        self.maximized = !self.maximized;
        self.slide = Slide::Running;
        cx.notify()
    }
    fn extent(&self, d: Dock, fit: Fit, m: &Metrics) -> f32 {
        let st = state(&self.layout, d);
        match d {
            Leading if self.rail(fit).is_some() => RAIL_WIDTH,
            Bottom if fit.maximized => fit.height,
            Bottom if fit.size(d) > 0. => fit.size(d) + m.separator,
            Bottom if st.collapsed && st.active.is_some() => m.h32,
            _ => fit.size(d),
        }
    }
    fn slide(&mut self, fit: Fit, w: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let (motion, sliding) = (store.theme().motion, store.sliding.clone());
        self.targets = DOCKS.map(|d| self.extent(d, fit, &store.theme().metrics));
        let viewport = crate::frame::inner_size(w);
        if self.preview.is_some() || std::mem::replace(&mut self.viewport, viewport) != viewport {
            self.slide = Slide::Rest
        }
        let asked = self.slide != Slide::Rest;
        self.extents = DOCKS.map(|d| {
            let i = d as usize;
            if fit.size(d) > 0. {
                self.opened[i] = fit.size(d)
            }
            ui::motion::extent(("dock-extent", i), self.targets[i], self.extents[i], asked, motion, w, cx)
        });
        let moving = self.moving();
        if moving && !*sliding.read(cx) {
            sliding.write(cx, true);
        }
        if !moving && (self.slide == Slide::Running || *sliding.read(cx)) {
            cx.defer_in(w, move |s, _, cx| {
                if s.slide == Slide::Running {
                    s.slide = Slide::Rest
                }
                sliding.update(cx, |s, cx| {
                    *s = false;
                    cx.notify()
                });
                cx.notify()
            });
        }
    }
    fn moving(&self) -> bool {
        self.extents != self.targets
    }
    fn splitter(&self, d: Dock, fit: Fit, t: &Theme, cx: &Context<Self>) -> Div {
        let m = &t.metrics;
        let size = fit.size(d);
        let length = if d == Bottom { fit.height } else { fit.width };
        let (min, max) = match d {
            Leading => (m.dock_min, fit.width - m.center_min_width - fit.size(Trailing)),
            Bottom => (m.dock_min, fit.height - m.center_min_height - m.separator),
            Trailing => (m.detail_min, m.detail_max),
        };
        if max < min {
            return div();
        }
        let ratio = move |points| if d == Leading { points / length } else { 1. - points / length };
        let points = move |ratio: f32| if d == Leading { ratio * length } else { (1. - ratio) * length };
        let limits = if d == Leading { ratio(min)..=ratio(max) } else { ratio(max)..=ratio(min) };
        let axis = if d == Bottom { Axis::Vertical } else { Axis::Horizontal };
        let label = t_label(d);
        let handle = ui::splitter(label, axis, ratio(size), length, t)
            .limits(limits)
            .reset(ratio(standard(m, d)))
            .step(m.spacing[1] / length)
            .on_preview(cx.listener(move |s, r: &f32, _, cx| {
                s.preview = Some((d, points(*r)));
                cx.notify()
            }))
            .on_change(cx.listener(move |s, r: &f32, _, cx| {
                s.preview = None;
                let size = stored(&s.store.read(cx).theme().metrics, d, points(*r));
                s.edit(LayoutEdit::Size { dock: d, size: Some(size) }, cx);
                cx.notify();
            }))
            .line(if d == Leading {
                m.spacing[1] + m.separator - m.accent_line * 0.5
            } else {
                -m.separator * 0.5
            })
            .build()
            .absolute()
            .debug_selector(move || format!("split-{d:?}"));
        match d {
            Leading => handle.top_0().right(px(m.separator)).h_full(),
            Trailing => handle.top_0().left(px(m.separator)).h_full(),
            Bottom => handle.left_0().top(px(m.separator)).w_full(),
        }
    }
    fn rail(&self, fit: Fit) -> Option<&AnyView> {
        if fit.size(Leading) > 0. || fit.maximized {
            return None;
        }
        self.panels
            .iter()
            .filter(|p| self.layout.leading.panels.iter().any(|id| id == p.id))
            .find_map(|p| p.rail.as_ref())
    }
    fn panel(&self, d: Dock, fit: Fit, opacity: f32, t: &Theme, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let st = state(&self.layout, d);
        let shown = self.extents[d as usize];
        let moving = shown != self.targets[d as usize];
        let open = fit.size(d) > 0.;
        let frame = &self.frames[d as usize];
        let size = if moving && !open { self.opened[d as usize] } else { fit.size(d) };
        if !moving
            && d == Leading
            && let Some(rail) = self.rail(fit)
        {
            return Some(
                div()
                    .id("manage-rail")
                    .track_focus(frame)
                    .debug_selector(|| "manage-rail".into())
                    .w(px(RAIL_WIDTH))
                    .h_full()
                    .flex_none()
                    .bg(t.color(Background))
                    .border_r(px(t.metrics.separator))
                    .border_color(t.color(Separator))
                    .flex()
                    .flex_col()
                    .items_center()
                    .pb(px(t.metrics.spacing[1]))
                    .child(div().min_h_0().flex_1().w_full().child(rail.clone()))
                    .child(self.controls[d as usize].clone())
                    .into_any_element(),
            );
        }
        let active = self.active(d)?;
        if size == 0. {
            let store = self.store.read(cx);
            if d != Bottom || !st.collapsed {
                return None;
            }
            let activity = active.id == "overview-bottom";
            let title = if activity { "ui-panel-activity" } else { active.title };
            let m = &t.metrics;
            return Some(
                div()
                    .id("activity-brief")
                    .track_focus(frame)
                    .flex_none()
                    .child(
                        ui::control("expand-activity", rokan_app::i18n::t(title), t)
                            .flex()
                            .w_full()
                            .h(px(m.h32))
                            .gap(px(m.spacing[1]))
                            .px(px(m.spacing[2]))
                            .bg(t.color(Panel))
                            .border_t(px(m.separator))
                            .border_color(t.color(Separator))
                            .child(crate::icons::icon(rokan_app::icons::Icon::CaretRight, px(m.icon_small), t.color(Icon)))
                            .child(div().font_weight(ui::SEMIBOLD).child(rokan_app::i18n::t(title)))
                            .map(|e| {
                                if activity {
                                    e.child(crate::overview::activity::Brief(self.store.clone()))
                                } else {
                                    e.child(
                                        div()
                                            .flex_1()
                                            .truncate()
                                            .debug_selector(|| "bottom-summary".into())
                                            .child((active.summary)(store, cx).unwrap_or_default()),
                                    )
                                }
                            })
                            .child(crate::icons::icon(rokan_app::icons::Icon::CaretUp, px(m.icon_small), t.color(Icon)))
                            .on_click(cx.listener(|s, _, w, cx| s.toggle(Bottom, w, cx))),
                    )
                    .into_any_element(),
            );
        }
        let max = d == Bottom && fit.maximized;
        let line = px(t.metrics.separator);
        let own = (st.panels.len() <= 1 && active.own_header)
            || (active.id == "batch-results" && st.panels.iter().all(|id| matches!(id.as_str(), "overview-bottom" | "batch-results")));
        let pane = div()
            .id(("dock", d as usize))
            .debug_selector(move || format!("dock-{d:?}"))
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .overflow_hidden()
            .bg(t.color(
                if matches!(
                    active.id,
                    "hosts"
                        | "manage-hosts"
                        | "manage-detail"
                        | "container-hosts"
                        | "transfers-filter"
                        | "forwards-filter"
                        | "costs-filter"
                        | "plugins-filter"
                        | "host-detail"
                        | "container-detail"
                        | "ai-detail"
                        | "forward-detail"
                        | "cost-detail"
                        | "plugins-detail"
                        | "transfer-detail"
                        | "files"
                        | "transfers"
                        | "forwards"
                        | "processes"
                ) {
                    Background
                } else {
                    Panel
                },
            ))
            .border_color(if active.id == "host-detail" && !self.store.read(cx).overview.read(cx).batch.active() {
                t.host_detail_separator
            } else {
                t.color(Separator)
            })
            .on_drop(cx.listener(move |s, drag: &header::Drag, _, cx| s.drop_panel(drag, d, None, cx)))
            .when(!own, |e| e.child(self.header(d, t, if d == Bottom { fit.width } else { size }, w, cx)))
            .child(div().flex_1().min_h_0().opacity(self.swaps[d as usize]).map(|e| {
                if active.id == "hosts" {
                    e.child(active.view.clone().cached(gpui_kit::StyleRefinement::default().size_full()))
                } else {
                    e.child(active.view.clone())
                }
            }))
            .when(own && active.id != "ai-sidebar" && !SIDEBARS.contains(&active.id), |e| {
                e.child(
                    div()
                        .child(self.controls[d as usize].clone())
                        .absolute()
                        .right(px(t.metrics.spacing[0]))
                        .top(px(match active.id {
                            "host-detail" | "ai-detail" => t.metrics.spacing[1],
                            "manage-detail" | "container-detail" | "forward-detail" | "cost-detail" | "plugins-detail" => (t.metrics.h44 - t.metrics.h32) / 2.,
                            "transfer-detail" => (t.metrics.h40 - t.metrics.h32) / 2.,
                            _ => 0.,
                        })),
                )
            });
        let pane = match d {
            Leading => pane.w(px(size)).border_r(line),
            Trailing => pane.w(px(size)).border_l(line).opacity(opacity),
            Bottom if moving => pane
                .w_full()
                .h(px(shown.max(if max { fit.height } else { size + t.metrics.separator })))
                .when(!max, |e| e.border_t(line)),
            Bottom if max => pane.flex_1(),
            Bottom => pane.h(px(size + t.metrics.separator)).border_t(line),
        };
        let pane = pane.when(moving, |e| e.absolute().top_0()).map(|e| match d {
            Leading if moving => e.right_0().h_full(),
            Trailing if moving => e.left_0().h_full(),
            _ => e,
        });
        let body = ui::folded(("dock-body", d as usize), open, pane);
        if !moving {
            let around = div().track_focus(frame).relative().flex().when(d == Bottom, |e| e.flex_col()).child(body);
            return Some(if max {
                around.flex_1().min_h_0().into_any_element()
            } else {
                let around = around.flex_none();
                around.when(!self.moving(), |e| e.child(self.splitter(d, fit, t, cx))).into_any_element()
            });
        }
        let scale = w.scale_factor();
        let shown = px((shown * scale).round() / scale);
        let slot = div().track_focus(frame).relative().flex_none().overflow_hidden();
        let slot = if d == Bottom { slot.w_full().h(shown) } else { slot.h_full().w(shown) };
        Some(slot.child(body).into_any_element())
    }
}
fn t_label(d: Dock) -> String {
    t(match d {
        Leading => "ui-panel-left",
        Bottom => "ui-panel-bottom",
        Trailing => "ui-panel-right",
    })
}
impl DockArea {
    pub(crate) fn panel_view(&self, id: &str) -> AnyView {
        self.panels.iter().find(|p| p.id == id).unwrap().view.clone()
    }
}
impl Render for DockArea {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fit = self.fit(w, cx);
        self.slide(fit, w, cx);
        let store = self.store.read(cx);
        if self.page == "terminal" {
            let readings = DOCKS
                .into_iter()
                .any(|d| fit.size(d) > 0. && state(&self.layout, d).active.as_deref().is_some_and(rokan_app::monitor::local_readings));
            if store.local_readings.replace(readings) != readings {
                crate::monitor::store::watch_local(store, store.visible)
            }
        }
        let motion = store.theme().motion;
        let follows = *w.use_keyed_state("follows", cx, |_, cx| self.store.read(cx).entered.replace(true)).read(cx);
        let (opacity, rise) = if follows { ui::motion::entrance(motion, w, cx) } else { (1., 0.) };
        let rise = if self.page == "terminal" { 0. } else { rise };
        for (d, id) in [(Bottom, "bottom-panel"), (Trailing, "trailing-panel")] {
            let active = state(&self.layout, d).active.as_deref();
            let active = self.panels.iter().find(|p| Some(p.id) == active).map(|p| p.id);
            self.swaps[d as usize] = if fit.size(d) > 0. { ui::motion::swap(id, active, motion, w, cx) } else { 1. };
        }
        let theme = self.store.read(cx).theme();
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .relative()
            .when(self.page == "overview" && self.store.read(cx).overview.read(cx).batch.active(), |e| {
                let actions = self.store.read(cx).overview.clone();
                e.on_key_down(move |ev, _, cx| {
                    if ev.keystroke.key == "escape" && actions.update(cx, |a, cx| a.batch_escape(cx)) {
                        cx.stop_propagation()
                    }
                })
            })
            .children(self.panel(Leading, fit, opacity, theme, w, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .when(self.uncovered(fit), |e| {
                        e.child(
                            div()
                                .track_focus(&self.center_focus)
                                .debug_selector(|| "dock-center".into())
                                .flex_1()
                                .min_h_0()
                                .overflow_hidden()
                                .opacity(opacity)
                                .top(px(rise))
                                .child(self.center.clone()),
                        )
                    })
                    .children(self.panel(Bottom, fit, opacity, theme, w, cx))
                    .when(self.page == "overview", |e| e.children(crate::overview::batch::bar(self.store.read(cx), cx))),
            )
            .children(self.panel(Trailing, fit, opacity, theme, w, cx))
            .when(self.lifted.upgrade().is_some(), |e| e.children(self.drop_zones(fit, theme, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open, shutdown},
        shortcuts::ToggleSidebar,
    };
    use gpui_kit::{MouseButton, TestAppContext, VisualTestContext, point, size, test::TestEventExt as _};
    use rokan_app::{app::AppPage, backend::mock::MockScenario};
    const SCENARIO: MockScenario = MockScenario::Populated { connections: 3, groups: 1 };

    #[gpui_kit::test]
    fn dock_toggles_resize_and_persist(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, SCENARIO);
        let settings = store.read_with(cx, |s, _| s.core().settings());
        cx.dispatch_action(ToggleSidebar);
        wait_until(cx, |_| settings.layout("overview".into()).is_some_and(|l| l.leading.collapsed));
        futures::executor::block_on(settings.set_ui_scale(150)).unwrap();
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.theme().metrics.scale == 1.5));
        cx.simulate_resize(size(px(2160.), px(1350.)));
        draw(cx);
        let start = cx.debug_bounds("split-Bottom").unwrap().center();
        let end = start - point(px(0.), px(60.));
        cx.update(|w, cx| {
            w.pointer_down(start, MouseButton::Left, cx);
            w.pointer_move(end, Some(MouseButton::Left), cx);
            w.pointer_up(end, MouseButton::Left, cx);
        });
        wait_until(cx, |_| settings.layout("overview".into()).unwrap().bottom.size == Some(268));
        cx.update(|_, cx| {
            let panels = panels::catalogue(AppPage::Overview, store.clone(), cx);
            let center = cx.new(|_| gpui_kit::Empty).into();
            let area = cx.new(|cx| DockArea::new("overview", panels, center, &[], store.clone(), cx));
            let layout = &area.read(cx).layout;
            assert!(layout.leading.collapsed);
            assert_eq!(layout.bottom.size, Some(268));
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn panel_control_collapses_its_own_dock(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let (store, _, cx) = open(cx, SCENARIO);
        let settings = store.read_with(cx, |s, _| s.core().settings());
        cx.simulate_keystrokes("down");
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.hosts().selected.is_some()));
        draw(cx);
        cx.update(|w, _| assert!(w.try_find(("dock-menu", Leading as usize)).is_none()));
        for dock in [Bottom, Trailing] {
            let button = cx.update(|w, _| w.find(("dock-menu", dock as usize)).bounds().center());
            cx.simulate_click(button, Default::default());
            wait_until(cx, |_| settings.layout("overview".into()).is_some_and(|l| state(&l, dock).collapsed));
            draw(cx);
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_rail_goes_with_its_panel(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, SCENARIO);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Manage), w, cx));
        let dock = shell.read_with(cx, |s, _| s.dock().unwrap().clone());
        for dest in [Bottom, Leading] {
            dock.update(cx, |s, cx| {
                s.edit(
                    LayoutEdit::Move {
                        panel: "manage-hosts".into(),
                        dock: dest,
                    },
                    cx,
                )
            });
            wait_until(cx, |cx| {
                dock.read_with(cx, |s, _| state(&s.layout, dest).active.as_deref() == Some("manage-hosts"))
            });
            draw(cx);
            assert!(cx.debug_bounds("manage-rail").is_none());
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn unknown_panels_survive_edits(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, SCENARIO);
        let settings = store.read_with(cx, |s, _| s.core().settings());
        let mut layout = PageLayout::default();
        layout.bottom.panels.push("files".into());
        futures::executor::block_on(settings.edit_layout("overview".into(), vec![], LayoutEdit::Replace { layout }).wait()).unwrap();
        cx.dispatch_action(ToggleSidebar);
        wait_until(cx, |_| settings.layout("overview".into()).unwrap().leading.collapsed);
        assert!(settings.layout("overview".into()).unwrap().bottom.panels.contains(&"files".into()));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn catalogue_matches_mac_panels(cx: &mut TestAppContext) {
        use AppPage::*;
        let store = crate::bridge::loaded_hosts(cx, SCENARIO);
        for (page, expected) in [
            (
                Overview,
                vec![
                    ("hosts", Leading),
                    ("overview-bottom", Bottom),
                    ("host-detail", Trailing),
                    ("batch-results", Bottom),
                ],
            ),
            (
                Terminal,
                vec![
                    ("hosts", Leading),
                    ("files", Bottom),
                    ("transfers", Bottom),
                    ("forwards", Bottom),
                    ("command-history", Bottom),
                    ("monitor", Trailing),
                    ("processes", Trailing),
                    ("system", Trailing),
                    ("commands", Trailing),
                ],
            ),
            (Transfers, vec![("transfers-filter", Leading), ("transfer-detail", Trailing)]),
            (
                Containers,
                vec![("container-hosts", Leading), ("container-detail", Trailing), ("container-console", Bottom)],
            ),
            (Manage, vec![("manage-hosts", Leading), ("manage-detail", Trailing)]),
            (Forwards, vec![("forwards-filter", Leading), ("forward-detail", Trailing)]),
            (Costs, vec![("costs-filter", Leading), ("cost-detail", Trailing)]),
            (Plugins, vec![("plugins-filter", Leading), ("plugins-detail", Trailing)]),
            (Ai, vec![("ai-sidebar", Leading), ("ai-history", Bottom), ("ai-detail", Trailing)]),
        ] {
            let panels = cx.update(|cx| panels::catalogue(page, store.clone(), cx));
            assert_eq!(panels.iter().map(|p| (p.id, p.dock)).collect::<Vec<_>>(), expected);
        }
        store.read_with(cx, |s, _| s.core().shutdown());
    }

    #[gpui_kit::test]
    fn panels_follow_shown(cx: &mut TestAppContext) {
        let (store, shell, cx) = crate::shell::tests::live(cx);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Transfers), w, cx));
        let model = store.read_with(cx, |s, _| s.core().transfers());
        let id = model.header().first_running.unwrap().id;
        for selected in [false, true, false] {
            model.select(selected.then(|| id.clone()));
            wait_until(cx, |cx| {
                shell.read_with(cx, |s, cx| {
                    s.dock().unwrap().read(cx).layout.trailing.active.as_deref() == selected.then_some("transfer-detail")
                })
            });
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_place_for_a_panel_shows_for_a_panel_only(cx: &mut TestAppContext) {
        use gpui_kit::{ExternalPaths, FileDropEvent, test::TestWindowExt as _};
        let (store, shell, cx) = open(cx, SCENARIO);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Terminal), w, cx));
        let dock = shell.read_with(cx, |s, _| s.dock().unwrap().clone());
        cx.dispatch_action(ToggleSidebar);
        wait_until(cx, |cx| dock.read_with(cx, |s, _| s.layout.leading.collapsed));
        draw(cx);
        let middle = point(px(700.), px(300.));
        cx.simulate_event(FileDropEvent::Entered {
            position: middle,
            paths: ExternalPaths(std::iter::once("/tmp/file".into()).collect()),
        });
        draw(cx);
        assert!(cx.update(|_, cx| cx.has_active_drag()) && cx.debug_bounds("dock-zone").is_none());
        cx.simulate_event(FileDropEvent::Exited);
        draw(cx);
        let panel = cx.update(|w, _| w.find("processes").bounds().center());
        cx.simulate_mouse_down(panel, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(middle, MouseButton::Left, Default::default());
        draw(cx);
        assert!(cx.debug_bounds("dock-zone").is_some());
        cx.simulate_mouse_up(middle, MouseButton::Left, Default::default());
        draw(cx);
        assert!(cx.debug_bounds("dock-zone").is_none());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn collapsed_bottom_shows_summary(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, SCENARIO);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Terminal), w, cx));
        let dock = shell.read_with(cx, |s, _| s.dock().unwrap().clone());
        dock.update(cx, |s, cx| s.activate("command-history", cx));
        wait_until(cx, |cx| dock.read_with(cx, |s, _| s.layout.bottom.active.as_deref() == Some("command-history")));
        cx.dispatch_action(crate::shortcuts::ToggleBottomPanel);
        wait_until(cx, |cx| dock.read_with(cx, |s, _| s.layout.bottom.collapsed));
        draw(cx);
        assert!(cx.debug_bounds("bottom-summary").is_some());
        shutdown(&store, cx);
    }

    fn terminal(cx: &mut TestAppContext) -> (Entity<Store>, Entity<DockArea>, &mut VisualTestContext) {
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        cx.update(|w, _| w.activate_window());
        store.read_with(cx, |s, _| s.core().sessions().open_local());
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.terminal().is_some()));
        crate::shot::finish_frames(cx);
        let dock = shell.read_with(cx, |s, _| s.terminal_area.clone());
        (store, dock, cx)
    }
    fn edges(cx: &mut VisualTestContext) -> [f32; 3] {
        let center = cx.debug_bounds("dock-center").unwrap();
        [center.left(), center.bottom(), center.right()].map(f32::from)
    }
    fn frame(cx: &mut VisualTestContext) -> [f32; 3] {
        cx.executor().advance_clock(std::time::Duration::from_millis(16));
        cx.update(|w, cx| w.simulate_next_frame(cx));
        draw(cx);
        edges(cx)
    }
    fn quads(cx: &mut VisualTestContext) -> Vec<String> {
        cx.update(|w, _| w.painted_scene().quads.iter().map(|q| format!("{:?} {:?}", q.bounds, q.background)).collect())
    }
    fn press(d: Dock, dock: &Entity<DockArea>, cx: &mut VisualTestContext) {
        let before = dock.read_with(cx, |s, _| state(&s.layout, d).collapsed);
        match d {
            Leading => cx.dispatch_action(ToggleSidebar),
            Bottom => cx.dispatch_action(crate::shortcuts::ToggleBottomPanel),
            Trailing => cx.dispatch_action(crate::shortcuts::ToggleRightPanel),
        }
        wait_until(cx, |cx| dock.read_with(cx, |s, _| state(&s.layout, d).collapsed != before));
        draw(cx);
    }

    #[gpui_kit::test]
    fn a_dock_slides_when_the_user_opens_or_closes_it(cx: &mut TestAppContext) {
        use gpui_kit::base::{ReduceMotionPreference::*, set_reduce_motion_preference};
        let (store, dock, cx) = terminal(cx);
        dock.update(cx, |s, cx| s.activate("commands", cx));
        wait_until(cx, |cx| dock.read_with(cx, |s, _| s.layout.trailing.active.as_deref() == Some("commands")));
        for d in DOCKS {
            for _ in 0..2 {
                let start = edges(cx)[d as usize];
                cx.update(|_, cx| set_reduce_motion_preference(Reduce, cx));
                press(d, &dock, cx);
                let end = edges(cx)[d as usize];
                assert!((start - end).abs() > 100., "{d:?}: {start} to {end}");
                assert_eq!(frame(cx)[d as usize], end, "{d:?}: there at once under reduced motion");
                crate::shot::finish_frames(cx);
                let still = quads(cx);
                press(d, &dock, cx);
                assert_eq!(edges(cx)[d as usize], start);
                cx.update(|_, cx| set_reduce_motion_preference(Allow, cx));
                press(d, &dock, cx);
                let seen: Vec<_> = std::iter::once(edges(cx)[d as usize]).chain((0..20).map(|_| frame(cx)[d as usize])).collect();
                assert!((seen[0] - start).abs() < (start - end).abs() / 4., "{d:?} jumped: {seen:?} from {start}");
                let between = seen.iter().filter(|v| **v != start && **v != end).count();
                assert!((5..=13).contains(&between), "{d:?}: {seen:?}");
                assert!(seen.is_sorted_by(|a, b| if end > start { a <= b } else { a >= b }), "{d:?}: {seen:?}");
                assert_eq!(seen.last(), Some(&end), "{d:?}: ends where it is without motion");
                assert_eq!(quads(cx), still, "{d:?}: looks the same as without motion");
                crate::shell::tests::assert_static(cx);
            }
        }
        cx.deactivate_window();
        press(Leading, &dock, cx);
        let there = edges(cx);
        assert_eq!(frame(cx), there, "an inactive window does not move");
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_sidebars_of_all_pages_start_with_the_same_field(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, shell, cx) = open(cx, SCENARIO);
        let field = |page, cx: &mut VisualTestContext| {
            shell.update_in(cx, |s, w, cx| s.show(Some(page), w, cx));
            crate::shot::finish_frames(cx);
            let (fill, width) = store.read_with(cx, |s, _| {
                let t = s.theme();
                (t.color(crate::theme::ThemeColorName::Field), px(t.metrics.sidebar_width))
            });
            cx.update(|w, _| {
                let quads = w.painted_scene().quads.iter();
                let fields = quads.filter(|q| q.background.as_solid() == Some(fill) && q.bounds.right() < width.scale(w.scale_factor()));
                let top = fields.min_by(|a, b| a.bounds.top().partial_cmp(&b.bounds.top()).unwrap());
                top.map(|q| (q.bounds, q.corner_radii, q.border_widths, q.border_color))
            })
        };
        let overview = field(AppPage::Overview, cx);
        assert!(overview.is_some());
        for page in [
            AppPage::Terminal,
            AppPage::Transfers,
            AppPage::Forwards,
            AppPage::Containers,
            AppPage::Manage,
            AppPage::Costs,
            AppPage::Plugins,
        ] {
            assert_eq!(field(page, cx), overview, "{page:?}");
            cx.update(|w, _| assert!(w.try_find(("dock-menu", Leading as usize)).is_none(), "{page:?}: the top bar closes it"));
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_first_row_of_a_sidebar_moves_it(cx: &mut TestAppContext) {
        use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
        let (store, shell, cx) = open(cx, SCENARIO);
        for page in [
            AppPage::Transfers,
            AppPage::Forwards,
            AppPage::Containers,
            AppPage::Manage,
            AppPage::Costs,
            AppPage::Plugins,
        ] {
            shell.update_in(cx, |s, w, cx| s.show(Some(page), w, cx));
            crate::shot::finish_frames(cx);
            let dock = shell.read_with(cx, |s, _| s.dock().unwrap().clone());
            let sidebar = |s: &DockArea| s.panels.iter().map(|p| p.id).find(|id| SIDEBARS.contains(id)).unwrap();
            let home = |s: &DockArea, _: &App| s.home(sidebar(s));
            let row = |cx: &mut VisualTestContext| cx.debug_bounds("sidebar-top").unwrap();
            let drag = |from, to: Dock, cx: &mut VisualTestContext| {
                let far = cx.update(|w, _| w.viewport_size().width) - px(20.);
                let at = point(if to == Leading { px(20.) } else { far }, px(400.));
                cx.simulate_mouse_down(from, MouseButton::Left, Default::default());
                cx.simulate_mouse_move(at, MouseButton::Left, Default::default());
                draw(cx);
                let lifted = cx.update(|_, cx| cx.has_active_drag());
                cx.simulate_mouse_move(at, MouseButton::Left, Default::default());
                cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
                lifted
            };
            let middle = row(cx).origin + point(px(100.), px(24.));
            assert!(!drag(middle, Trailing, cx), "{page:?}: the field keeps its own drag");
            crate::shot::press("escape", cx);
            crate::ui::right_press(middle, cx);
            crate::shot::finish_frames(cx);
            let item = cx.update(|w, _| w.find_by_label(&rokan_app::i18n::t("ui-dock-move-trailing")).bounds().center());
            cx.simulate_click(item, Default::default());
            for (from, to) in [(Trailing, Leading), (Leading, Trailing), (Trailing, Leading)] {
                wait_until(cx, |cx| dock.read_with(cx, home) == Some(from));
                crate::shot::finish_frames(cx);
                let row = row(cx);
                let controls = cx.update(|w, _| w.try_find(("dock-menu", from as usize)).map(|e| e.bounds()));
                let beside = controls.is_some_and(|c| row.contains(&c.center()) && c.left() > row.center().x);
                let alone = dock.read_with(cx, |s, _| state(&s.layout, from).panels.len()) == 1;
                assert_eq!(beside, from == Trailing && alone, "{page:?} {from:?}: {controls:?}");
                assert!(drag(point(row.center().x, row.bottom() - px(4.)), to, cx), "{page:?} {from:?}");
            }
            wait_until(cx, |cx| dock.read_with(cx, home) == Some(Leading));
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_detail_slides_with_the_selection_and_keeps_what_it_showed(cx: &mut TestAppContext) {
        use gpui_kit::{
            base::{ReduceMotionPreference::*, set_reduce_motion_preference},
            test::TestWindowExt as _,
        };
        let (store, shell, cx) = open(cx, SCENARIO);
        cx.update(|w, _| w.activate_window());
        crate::shot::finish_frames(cx);
        let hosts = store.read_with(cx, |s, _| s.core().hosts());
        let ids: Vec<_> = hosts.command_targets().into_iter().map(|h| h.id).collect();
        let select = |row: Option<usize>, cx: &mut VisualTestContext| {
            let id = row.map(|i| ids[i].clone());
            hosts.select_host(id.clone());
            wait_until(cx, |cx| store.read_with(cx, |s, _| s.hosts().selected.as_ref().map(|h| h.id.clone()) == id));
            draw(cx);
        };
        let run = |cx: &mut VisualTestContext| -> Vec<f32> { std::iter::once(edges(cx)[2]).chain((0..20).map(|_| frame(cx)[2])).collect() };
        let shows = |cx: &mut VisualTestContext| cx.update(|w, _| w.try_find("detail-more").is_some());
        let wide = edges(cx)[2];
        select(Some(0), cx);
        let seen = run(cx);
        let narrow = *seen.last().unwrap();
        let slides = |seen: &[f32]| (5..=13).contains(&seen.iter().filter(|v| **v != narrow && **v != wide).count());
        assert!(narrow < wide - 100. && slides(&seen) && seen.is_sorted_by(|a, b| a >= b), "{seen:?}");
        select(Some(1), cx);
        assert_eq!(run(cx), [narrow; 21], "another host does not play it again");
        select(None, cx);
        assert!(shows(cx), "its content stays until it is gone");
        let seen = run(cx);
        assert!(*seen.last().unwrap() == wide && slides(&seen) && seen.is_sorted(), "{seen:?}");
        assert!(!shows(cx));
        cx.update(|_, cx| set_reduce_motion_preference(Reduce, cx));
        for (row, there) in [(Some(0), narrow), (None, wide)] {
            select(row, cx);
            assert_eq!(run(cx), [there; 21], "reduced motion");
        }
        cx.update(|_, cx| set_reduce_motion_preference(Allow, cx));
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Transfers), w, cx));
        draw(cx);
        select(Some(0), cx);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Overview), w, cx));
        draw(cx);
        assert_eq!(run(cx), [narrow; 21], "a page comes with its detail");
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_transfer_slides_its_detail_in_and_out(cx: &mut TestAppContext) {
        let (store, shell, cx) = crate::shell::tests::live(cx);
        cx.update(|w, _| w.activate_window());
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Transfers), w, cx));
        let (model, owner) = store.read_with(cx, |s, _| (s.core().transfers(), s.features.transfers.clone()));
        wait_until(cx, |cx| owner.read_with(cx, |s, _| s.header.first_running.is_some()));
        crate::shot::finish_frames(cx);
        let id = owner.read_with(cx, |s, _| s.header.first_running.as_ref().unwrap().id.clone());
        let wide = edges(cx)[2];
        for shown in [true, false] {
            model.select(shown.then(|| id.clone()));
            wait_until(cx, |cx| owner.read_with(cx, |s, _| s.header.selected.is_some() == shown));
            draw(cx);
            let seen: Vec<f32> = std::iter::once(edges(cx)[2]).chain((0..20).map(|_| frame(cx)[2])).collect();
            let last = *seen.last().unwrap();
            assert!(if shown { last < wide - 100. } else { last == wide }, "{seen:?}");
            assert!(seen.iter().filter(|v| **v != seen[0] && **v != last).count() >= 4, "{seen:?}");
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_narrow_header_keeps_the_title_of_the_selected_tab(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, dock, cx) = terminal(cx);
        cx.simulate_resize(size(px(1900.), px(900.)));
        dock.update(cx, |s, cx| s.activate("monitor", cx));
        wait_until(cx, |cx| dock.read_with(cx, |s, _| s.layout.trailing.active.as_deref() == Some("monitor")));
        let widths = |size: u32, cx: &mut VisualTestContext| {
            dock.update(cx, |s, cx| {
                s.edit(
                    LayoutEdit::Size {
                        dock: Trailing,
                        size: Some(size),
                    },
                    cx,
                )
            });
            wait_until(cx, |cx| dock.read_with(cx, |s, _| s.layout.trailing.size == Some(size)));
            crate::shot::finish_frames(cx);
            ["monitor", "system"].map(|id| cx.update(|w, _| f32::from(w.find(id).bounds().size.width)))
        };
        let [full, other] = widths(400, cx);
        let [selected, icon] = widths(300, cx);
        assert!(
            icon < other && selected > full,
            "an icon joins the title of the selected tab: {full} {other} {selected} {icon}"
        );
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_dock_does_not_slide_for_the_window_or_a_page(cx: &mut TestAppContext) {
        let (store, dock, cx) = terminal(cx);
        let shell = cx.update(|w, cx| crate::sheet::root(w, cx).unwrap());
        let wide = edges(cx);
        for (width, open) in [(1000., false), (1440., true)] {
            cx.simulate_resize(size(px(width), px(900.)));
            draw(cx);
            let there = edges(cx);
            assert_eq!(cx.update(|w, cx| dock.read(cx).open(w, cx))[2], Some(open));
            assert_eq!(frame(cx), there, "{width}");
        }
        assert_eq!(edges(cx), wide);
        press(Leading, &dock, cx);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Transfers), w, cx));
        draw(cx);
        let ([left, _, right], next) = (edges(cx), frame(cx));
        assert_eq!([next[0], next[2]], [left, right]);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Terminal), w, cx));
        draw(cx);
        let there = edges(cx);
        assert_eq!(there[0], 0., "the page is back with its sidebar closed");
        assert_eq!(frame(cx), there);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_slide_sent_back_turns_where_it_is(cx: &mut TestAppContext) {
        let (store, dock, cx) = terminal(cx);
        let open = edges(cx)[0];
        press(Leading, &dock, cx);
        for _ in 0..3 {
            frame(cx);
        }
        let middle = edges(cx)[0];
        assert!(middle > 0. && middle < open);
        assert!(cx.debug_bounds("split-Leading").is_none(), "nothing to drag on the way");
        press(Leading, &dock, cx);
        let seen: Vec<_> = std::iter::once(edges(cx)[0]).chain((0..20).map(|_| frame(cx)[0])).collect();
        assert!((seen[0] - middle).abs() < open / 4., "{middle}: {seen:?}");
        assert!(seen.is_sorted() && seen.last() == Some(&open), "{seen:?}");
        assert!(cx.debug_bounds("split-Leading").is_some());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_slide_resizes_a_terminal_once(cx: &mut TestAppContext) {
        let (store, dock, cx) = terminal(cx);
        let term = store.read_with(cx, |s, _| s.core().sessions().terminal(&s.sessions().sessions[0].id).unwrap());
        for d in DOCKS {
            for _ in 0..2 {
                let before = term.size();
                press(d, &dock, cx);
                let mut sizes = vec![before, term.size()];
                for _ in 0..20 {
                    frame(cx);
                    sizes.push(term.size());
                }
                sizes.dedup();
                assert_eq!(sizes.len(), 2, "{d:?}: {sizes:?}");
            }
        }
        let before = term.size();
        for maximized in [true, false] {
            dock.update(cx, |s, cx| s.maximize(cx));
            draw(cx);
            assert!(cx.debug_bounds("dock-center").is_some(), "still there on the way");
            for _ in 0..20 {
                cx.executor().advance_clock(std::time::Duration::from_millis(16));
                cx.update(|w, cx| w.simulate_next_frame(cx));
                draw(cx);
                assert_eq!(term.size(), before);
            }
            assert_eq!(cx.debug_bounds("dock-center").is_none(), maximized);
        }
        crate::shell::tests::assert_static(cx);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_maximized_bottom_dock_stays_while_a_side_slides(cx: &mut TestAppContext) {
        let (store, dock, cx) = terminal(cx);
        dock.update(cx, |s, cx| s.maximize(cx));
        crate::shot::finish_frames(cx);
        let bottom = |cx: &mut VisualTestContext| cx.debug_bounds("dock-Bottom").unwrap();
        let still = bottom(cx);
        for d in [Leading, Leading, Trailing, Trailing] {
            let before = bottom(cx);
            let closed = dock.read_with(cx, |s, _| state(&s.layout, d).collapsed);
            dock.update_in(cx, |s, w, cx| s.toggle(d, w, cx));
            wait_until(cx, |cx| dock.read_with(cx, |s, _| state(&s.layout, d).collapsed != closed));
            draw(cx);
            let mut widths = vec![before.size.width];
            for _ in 0..20 {
                let now = bottom(cx);
                assert_eq!((now.top(), now.size.height), (still.top(), still.size.height), "{d:?}");
                assert!(cx.debug_bounds("dock-center").is_none(), "{d:?}");
                assert!(!cx.update(|w, cx| dock.read(cx).center_visible(w, cx)), "{d:?}");
                widths.push(now.size.width);
                cx.executor().advance_clock(std::time::Duration::from_millis(16));
                cx.update(|w, cx| w.simulate_next_frame(cx));
                draw(cx);
            }
            widths.dedup();
            assert!(widths.len() > 4, "{d:?} slides: {widths:?}");
        }
        assert_eq!(bottom(cx), still);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_leading_splitter_is_the_tab_stop_after_its_panel(cx: &mut TestAppContext) {
        use gpui_kit::test::TestQueryExt as _;
        let (store, dock, cx) = terminal(cx);
        let accent = store.read_with(cx, |s, _| s.theme().color(crate::theme::ThemeColorName::StatusInfo));
        let on = |cx: &mut VisualTestContext| {
            let handle = cx.debug_bounds("split-Leading").unwrap();
            cx.update(|w, _| {
                let handle = handle.scale(w.scale_factor());
                let quads = &w.painted_scene().quads;
                quads.iter().any(|q| q.background.as_solid() == Some(accent) && q.bounds == handle)
            })
        };
        cx.update(|w, cx| w.focus_next(cx));
        draw(cx);
        cx.simulate_keystrokes("tab");
        for _ in 0..200 {
            if on(cx) {
                break;
            }
            cx.update(|w, cx| w.focus_next(cx));
            draw(cx);
        }
        assert!(on(cx));
        cx.simulate_keystrokes("shift-tab");
        draw(cx);
        let center = cx.debug_bounds("dock-center").unwrap();
        let focused = cx.update(|w, _| {
            let elements = w.elements().into_iter();
            elements.rev().find(|e| e.try_focused() == Ok(Some(true))).map(|e| e.bounds())
        });
        let focused = focused.expect("a control has the focus");
        assert!(focused.right() <= center.left() && focused.top() >= center.top(), "{focused:?} {center:?}");
        cx.simulate_keystrokes("tab");
        draw(cx);
        assert!(on(cx), "the sidebar leads to it");
        cx.simulate_keystrokes("tab");
        draw(cx);
        assert!(
            cx.update(|w, cx| dock.read(cx).center_focus.contains_focused(w, cx)),
            "and it leads to the page"
        );
        shutdown(&store, cx);
    }

    fn assert_focus(what: &str, shell: &Entity<crate::shell::Shell>, on_page: bool, cx: &mut VisualTestContext) {
        use gpui_kit::Focusable as _;
        crate::shot::finish_frames(cx);
        let dock = shell.read_with(cx, |s, _| s.dock().unwrap().clone());
        cx.update(|w, cx| {
            let s = shell.read(cx);
            let focused = w.focused(cx).filter(|f| f.is_rendered(w));
            let page = s.terminal().map_or_else(|| s.hosts().focus_handle(cx), |v| v.focus_handle(cx));
            assert!(focused.is_some(), "{what}: nothing on screen has the focus");
            assert_eq!(focused == Some(page), on_page, "{what}");
        });
        for _ in 0..2 {
            let before = dock.read_with(cx, |s, _| s.layout.leading.collapsed);
            cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-b" } else { "ctrl-shift-b" });
            wait_until(cx, |cx| dock.read_with(cx, |s, _| s.layout.leading.collapsed != before));
            crate::shot::finish_frames(cx);
        }
    }

    #[gpui_kit::test]
    fn the_keyboard_works_while_the_bottom_dock_covers_the_page(cx: &mut TestAppContext) {
        use gpui_kit::test::TestQueryExt as _;
        let (store, dock, cx) = terminal(cx);
        let shell = cx.update(|w, cx| crate::sheet::root(w, cx).unwrap());
        let click = |label: &str, cx: &mut VisualTestContext| {
            let at = cx.update(|w, _| w.find_by_label(&t(label)).bounds().center());
            cx.simulate_click(at, Default::default());
        };
        let show = |page, cx: &mut VisualTestContext| {
            shell.update_in(cx, |s, w, cx| s.show(Some(page), w, cx));
            crate::shot::finish_frames(cx);
        };
        for page in [AppPage::Terminal, AppPage::Overview] {
            let other = if page == AppPage::Overview { AppPage::Terminal } else { AppPage::Overview };
            show(page, cx);
            assert_focus("at rest", &shell, true, cx);
            click("ui-dock-maximize", cx);
            assert_focus("maximized", &shell, false, cx);
            show(other, cx);
            show(page, cx);
            assert_focus("on the page again", &shell, false, cx);
            click("ui-dock-restore", cx);
            assert_focus("restored", &shell, true, cx);
            let area = shell.read_with(cx, |s, _| s.dock().unwrap().clone());
            for on_page in [false, true] {
                area.update(cx, |s, cx| s.maximize(cx));
                assert_focus("without a click", &shell, on_page, cx);
            }
            crate::shell::tests::assert_static(cx);
        }
        show(AppPage::Terminal, cx);
        click("ui-dock-maximize", cx);
        crate::shot::finish_frames(cx);
        let bottom = cx.debug_bounds("dock-Bottom").unwrap();
        let held = |cx: &mut VisualTestContext| {
            cx.update(|w, _| {
                let elements = w.elements().into_iter();
                elements.rev().find(|e| e.try_focused() == Ok(Some(true))).map(|e| e.bounds())
            })
        };
        for _ in 0..80 {
            if held(cx).is_some_and(|at| bottom.contains(&at.center())) {
                break;
            }
            cx.update(|w, cx| w.focus_next(cx));
            draw(cx);
        }
        let before = held(cx);
        assert!(before.is_some_and(|at| bottom.contains(&at.center())));
        let tabs = store.read_with(cx, |s, _| s.sessions().tabs.len());
        store.read_with(cx, |s, _| s.core().sessions().open_local());
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.sessions().tabs.len() > tabs));
        crate::shot::finish_frames(cx);
        assert_eq!(held(cx), before, "a control of the bottom dock keeps the focus");
        assert!(dock.read_with(cx, |s, _| s.maximized));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_side_that_closes_gives_its_focus_to_the_page(cx: &mut TestAppContext) {
        use gpui_kit::test::TestQueryExt as _;
        let (store, dock, cx) = terminal(cx);
        let shell = cx.update(|w, cx| crate::sheet::root(w, cx).unwrap());
        for page in [AppPage::Terminal, AppPage::Overview] {
            shell.update_in(cx, |s, w, cx| s.show(Some(page), w, cx));
            crate::shot::finish_frames(cx);
            let dock = shell.read_with(cx, |s, _| s.dock().unwrap().clone());
            for (d, name) in [(Leading, "dock-Leading"), (Trailing, "dock-Trailing")] {
                let Some(panel) = cx.debug_bounds(name) else { continue };
                for _ in 0..200 {
                    let inside = cx.update(|w, _| {
                        let mut elements = w.elements().into_iter();
                        elements.any(|e| e.try_focused() == Ok(Some(true)) && panel.contains(&e.bounds().center()))
                    });
                    if inside {
                        break;
                    }
                    cx.update(|w, cx| w.focus_next(cx));
                    draw(cx);
                }
                cx.update(|w, cx| assert!(dock.read(cx).frames[d as usize].contains_focused(w, cx), "{page:?} {d:?}"));
                press(d, &dock, cx);
                assert_focus(&format!("{page:?} {d:?}"), &shell, true, cx);
                press(d, &dock, cx);
                assert_focus(&format!("{page:?} {d:?} again"), &shell, true, cx);
            }
        }
        assert!(dock.read_with(cx, |s, _| !s.layout.leading.collapsed));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_shell_receives_no_key_while_the_bottom_dock_grows_over_it(cx: &mut TestAppContext) {
        use gpui_kit::test::TestQueryExt as _;
        let (store, dock, cx) = terminal(cx);
        let shell = cx.update(|w, cx| crate::sheet::root(w, cx).unwrap());
        assert_focus("at rest", &shell, true, cx);
        let term = store.read_with(cx, |s, _| {
            let sessions = s.core().sessions();
            sessions.terminal(s.sessions().focused.as_ref().unwrap()).unwrap()
        });
        let typed = term.typed();
        let at = cx.update(|w, _| w.find_by_label(&t("ui-dock-maximize")).bounds().center());
        cx.simulate_click(at, Default::default());
        cx.simulate_keystrokes("x");
        assert!(dock.read_with(cx, |s, _| s.maximized && s.slide != Slide::Rest), "the dock still grows");
        crate::shot::finish_frames(cx);
        cx.simulate_keystrokes("x");
        assert_eq!(term.typed(), typed, "the shell received a key");
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_bottom_dock_that_closes_gives_the_focus_it_kept_to_the_page(cx: &mut TestAppContext) {
        let (store, dock, cx) = terminal(cx);
        let shell = cx.update(|w, cx| crate::sheet::root(w, cx).unwrap());
        let frame = dock.read_with(cx, |s, _| s.frames[Bottom as usize].clone());
        cx.update(|w, cx| frame.focus(w, cx));
        draw(cx);
        cx.update(|w, _| assert!(frame.is_focused(w)));
        press(Bottom, &dock, cx);
        assert_focus("closed", &shell, true, cx);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_bar_that_opens_the_bottom_dock_hands_its_focus_to_it(cx: &mut TestAppContext) {
        let (store, dock, cx) = terminal(cx);
        press(Bottom, &dock, cx);
        assert_focus("closed", &cx.update(|w, cx| crate::sheet::root(w, cx).unwrap()), true, cx);
        let frame = dock.read_with(cx, |s, _| s.frames[Bottom as usize].clone());
        cx.update(|w, cx| frame.focus(w, cx));
        draw(cx);
        cx.update(|w, cx| w.focus_next(cx));
        draw(cx);
        cx.update(|w, cx| assert!(!frame.is_focused(w) && frame.contains_focused(w, cx)));
        cx.update(|w, cx| gpui_kit::test::TestWindowExt::press(w, "enter", cx));
        wait_until(cx, |cx| dock.read_with(cx, |s, _| !s.layout.bottom.collapsed));
        crate::shot::finish_frames(cx);
        let term = store.read_with(cx, |s, _| {
            let sessions = s.core().sessions();
            sessions.terminal(s.sessions().focused.as_ref().unwrap()).unwrap()
        });
        let typed = term.typed();
        cx.simulate_keystrokes("x");
        assert_eq!(term.typed(), typed, "the shell received a key");
        cx.update(|w, _| assert!(frame.is_focused(w)));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_splitter_shows_a_line_while_it_is_hovered_or_dragged(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, dock, cx) = terminal(cx);
        let (first, metrics, accent) = store.read_with(cx, |s, _| {
            let t = s.theme();
            (
                s.sessions().sessions[0].id.clone(),
                t.metrics.clone(),
                t.color(crate::theme::ThemeColorName::StatusInfo),
            )
        });
        let count = store.read_with(cx, |s, _| {
            let sessions = s.core().sessions();
            let count = s.sessions().sessions.len();
            let second = sessions.split(first, rokan_app::sessions::Axis::Horizontal, false).unwrap();
            sessions.split(second, rokan_app::sessions::Axis::Vertical, false).unwrap();
            count
        });
        let [root, nested] = [1, 3].map(|n| format!("{} {n}", t("ui-splitter")));
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.sessions().sessions.len() == count + 2));
        crate::shot::finish_frames(cx);
        let line = |cx: &mut VisualTestContext| {
            draw(cx);
            cx.update(|w, _| {
                let scale = w.scale_factor();
                let long = |q: &&gpui_kit::Quad| q.bounds.size.width.max(q.bounds.size.height).as_f32() > 100. * scale;
                let quads = &w.painted_scene().quads;
                let found: Vec<_> = quads.iter().filter(|q| q.background.as_solid() == Some(accent)).filter(long).collect();
                assert!(found.len() <= 1, "{found:?}");
                found.first().map(|q| {
                    let (b, mask) = (q.bounds, q.content_mask.bounds);
                    assert_eq!(b.intersect(&mask), b, "nothing clips it");
                    [b.left(), b.top(), b.size.width, b.size.height].map(|v| v.as_f32() / scale)
                })
            })
        };
        let away = point(px(700.), px(20.));
        let center = cx.debug_bounds("dock-center").unwrap();
        let half = px(metrics.separator / 2.);
        for (label, down, middle) in [
            ("split-Leading", true, center.left() - px(metrics.accent_line / 2.)),
            ("split-Trailing", true, center.right() + half),
            ("split-Bottom", false, center.bottom() + half),
            (&root, true, px(0.)),
            (&nested, false, px(0.)),
        ] {
            let handle = match label {
                "split-Leading" => cx.debug_bounds("split-Leading").unwrap(),
                "split-Trailing" => cx.debug_bounds("split-Trailing").unwrap(),
                "split-Bottom" => cx.debug_bounds("split-Bottom").unwrap(),
                _ => cx.update(|w, _| w.find(gpui_kit::SharedString::from(label.to_owned())).bounds()),
            };
            let along = if down { handle.size.height } else { handle.size.width };
            let middle = match (middle > px(0.), down) {
                (true, _) => middle,
                (_, true) => handle.center().x,
                (_, false) => handle.center().y,
            };
            let start = handle.center();
            let out = if down { point(start.x, px(-50.)) } else { point(px(-50.), start.y) };
            cx.simulate_mouse_move(away, None, Default::default());
            assert_eq!(line(cx), None, "{label}");
            cx.simulate_mouse_move(start, None, Default::default());
            let shown = line(cx).unwrap_or_else(|| panic!("no line on {label}"));
            let (at, thick, long) = if down {
                (shown[0], shown[2], shown[3])
            } else {
                (shown[1], shown[3], shown[2])
            };
            assert_eq!((thick, long), (metrics.accent_line, f32::from(along)), "{label}");
            assert!((at + thick / 2. - f32::from(middle)).abs() <= 0.25, "{label}: {shown:?} for {middle:?}");
            crate::shell::tests::assert_static(cx);
            cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
            assert_eq!(line(cx), Some(shown), "{label}");
            for _ in 0..2 {
                cx.simulate_mouse_move(out, MouseButton::Left, Default::default());
                assert_eq!(line(cx), Some(shown), "{label}: the pointer is off the handle");
            }
            cx.simulate_mouse_up(out, MouseButton::Left, Default::default());
            assert_eq!(line(cx), None, "{label}: let go outside");
            crate::shot::finish_frames(cx);
        }
        for (d, handle) in [(Leading, "split-Leading"), (Bottom, "split-Bottom"), (Trailing, "split-Trailing")] {
            let start = cx.debug_bounds(handle).unwrap().center() + if d == Bottom { point(px(100.), px(0.)) } else { point(px(0.), px(100.)) };
            cx.simulate_mouse_move(start, None, Default::default());
            assert!(line(cx).is_some(), "{d:?}");
            press(d, &dock, cx);
            for _ in 0..20 {
                assert_eq!(line(cx), None, "{d:?} on its way or closed");
                frame(cx);
            }
            cx.simulate_mouse_move(away, None, Default::default());
            press(d, &dock, cx);
            crate::shot::finish_frames(cx);
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn another_panel_of_a_dock_fades_in(cx: &mut TestAppContext) {
        use crate::shell::tests::assert_fades_in;
        let (store, dock, cx) = terminal(cx);
        let bar = gpui_kit::Bounds::new(point(px(0.), px(0.)), size(px(1440.), px(44.)));
        for (d, other, panel) in [(Bottom, "command-history", "files"), (Trailing, "monitor", "commands")] {
            for id in [other, panel] {
                dock.update(cx, |s, cx| s.activate(id, cx));
                wait_until(cx, |cx| dock.read_with(cx, |s, _| state(&s.layout, d).active.as_deref() == Some(id)));
                if id == other {
                    crate::shot::finish_frames(cx);
                }
            }
            let center = cx.debug_bounds("dock-center").unwrap();
            let (from, to) = match d {
                Bottom => (center.bottom_left(), center.right()),
                _ => (center.top_right(), px(1440.)),
            };
            assert_fades_in(gpui_kit::Bounds::from_corners(from + point(px(0.), px(44.)), point(to, px(870.))), bar, cx);
            crate::shell::tests::assert_static(cx);
            press(d, &dock, cx);
            crate::shot::finish_frames(cx);
            press(d, &dock, cx);
            assert_eq!(dock.read_with(cx, |s, _| s.swaps), [1.; 3], "a panel that comes back is there at once");
            crate::shot::finish_frames(cx);
        }
        shutdown(&store, cx);
    }
}
