//! Mirrors RokanViews/Overview/HostTable.swift. Revalidate selection against row revisions,
//! and keep the probe's top alignment even for already visible rows. The virtual body
//! invalidates independently of the toolbar and headers. The idle label spans only
//! the first contiguous run of usage bars, so reordering cannot hide other cells.
//! Cache row sizes separately from host data. Folding a group changes display
//! offsets without changing the revision used by the paged host cache.
//! `sync` has the table follow the host that the core has selected, so the keys act on the host in the inspector. Rows
//! get other numbers when hosts move between the table and the cards: a selected row is found again by its host, and is
//! let go when the host has a card. A host that is filtered out or in a folded group stays selected in the core, and
//! its row is selected when it is back. A row that only moved is let go, and so is a filtered host when the list takes
//! over from the matrix or the topology.
//! The column settings open from the header or the title of the cards, at the pointer or at the corner that `context_anchor`
//! reports, which can be more than once. They are drawn over the window, so that they have room beside a high bottom
//! dock. From the keyboard they take the focus and keep Tab. Closed with the focus inside, they give it back to what had
//! it, or to the table if that is gone. They close when the focus leaves the page, as they would lie over a sheet too.
use super::*;
use crate::{latency::matrix::Matrix, topology::view::Graph};
use desktops::Cards;
use gpui_kit::{ClickEvent, FocusHandle, Focusable, KeyDownEvent, Pixels, Point, SharedString, Size, base::input::Copy, point, size};
use rokan_app::{
    app::ModelId,
    hosts::{HostAction, HostRow, RowsPage, Section},
    settings::OverviewMode,
};
use std::{
    cell::{OnceCell, Ref, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
    rc::Rc,
};
use ui::table_layout::Column;
const BLOCK: u32 = 200;
const KEEP: usize = 8;

fn usage_span(columns: &[Column]) -> Option<(Range<usize>, f32)> {
    let bar = |c: &Column| matches!(c.id.as_str(), "cpu" | "memory" | "disk");
    let start = columns.iter().position(bar)?;
    let run = columns[start..].iter().take_while(|c| bar(c));
    Some((start..start + run.clone().count(), run.map(|c| c.width).sum()))
}

pub(super) struct CachedRow {
    data: HostRow,
    label: OnceCell<SharedString>,
    address: OnceCell<SharedString>,
    pub(super) last_connection: OnceCell<SharedString>,
    status: OnceCell<SharedString>,
}
impl std::ops::Deref for CachedRow {
    type Target = HostRow;
    fn deref(&self) -> &HostRow {
        &self.data
    }
}
impl CachedRow {
    pub(super) fn address(&self) -> SharedString {
        self.address.get_or_init(|| cells::address(self).into()).clone()
    }
    pub(super) fn status(&self) -> SharedString {
        self.status.get_or_init(|| self.status_text.clone().into()).clone()
    }
    pub(super) fn title(&self) -> SharedString {
        self.label.get_or_init(|| self.name.clone().into()).clone()
    }
}

#[derive(Default)]
pub struct RowCache {
    blocks: HashMap<u32, Vec<Rc<CachedRow>>>,
    titles: HashMap<u32, SharedString>,
    recent: Vec<u32>,
    fetched: Option<Vec<u32>>,
}

impl RowCache {
    pub fn new() -> RowCache {
        RowCache {
            fetched: cfg!(test).then(Vec::new),
            ..Default::default()
        }
    }

    fn title(&mut self, section: &Section) -> SharedString {
        self.titles
            .entry(section.start)
            .or_insert_with(|| format!("{}  {}", section.title, section.count).into())
            .clone()
    }
    fn cached(&self, index: u32) -> Option<Rc<CachedRow>> {
        self.blocks.get(&(index / BLOCK))?.get((index % BLOCK) as usize).cloned()
    }
    fn row(&mut self, index: u32, revision: u64, fetch: impl FnOnce(u32, u32) -> RowsPage) -> Option<Rc<CachedRow>> {
        let block = index / BLOCK;
        if self.recent.last() == Some(&block) {
            return self.cached(index);
        }
        self.recent.retain(|recent| *recent != block);
        if !self.blocks.contains_key(&block) {
            if let Some(log) = &mut self.fetched {
                log.push(block * BLOCK);
            }
            let page = fetch(block * BLOCK, BLOCK);
            if page.revision != revision {
                self.clear();
                return None;
            }
            self.blocks.insert(
                block,
                page.rows
                    .into_iter()
                    .map(|data| {
                        Rc::new(CachedRow {
                            label: Default::default(),
                            data,
                            address: Default::default(),
                            last_connection: Default::default(),
                            status: Default::default(),
                        })
                    })
                    .collect(),
            );
            if self.recent.len() == KEEP {
                self.blocks.remove(&self.recent.remove(0));
            }
        }
        self.recent.push(block);
        self.cached(index)
    }

    pub fn clear(&mut self) {
        self.blocks.clear();
        self.titles.clear();
        self.recent.clear();
    }

    pub fn fetched(&self) -> &[u32] {
        self.fetched.as_deref().unwrap_or_default()
    }
}

#[derive(Debug, PartialEq)]
pub enum Item<'a> {
    Section(&'a Section),
    Host(u32),
}

pub(super) fn display_for(sections: &[Section], index: u32) -> Option<u32> {
    if sections.is_empty() {
        return Some(index);
    }
    let end = sections.partition_point(|s| s.start <= index);
    let section = sections[..end].last()?;
    (!section.collapsed && index - section.start < section.count).then(|| section.header + 1 + (index - section.start))
}

pub fn item_at(sections: &[Section], display: u32) -> Option<Item<'_>> {
    if sections.is_empty() {
        return Some(Item::Host(display));
    }
    let end = sections.partition_point(|s| s.header <= display);
    let section = sections[..end].last()?;
    let offset = display - section.header;
    if offset == 0 {
        Some(Item::Section(section))
    } else if section.collapsed || offset > section.count {
        None
    } else {
        Some(Item::Host(section.start + offset - 1))
    }
}

struct Heading(gpui_kit::WeakEntity<HostsView>);
struct Toolbar(gpui_kit::WeakEntity<HostsView>);

impl Render for Heading {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0.update(cx, |view, cx| view.header(view.store.read(cx), cx)).unwrap()
    }
}
impl Render for Toolbar {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0.update(cx, |view, cx| view.toolbar(view.store.read(cx), view.width, w, cx)).unwrap()
    }
}

struct Body {
    view: gpui_kit::WeakEntity<HostsView>,
    sizes: Rc<Vec<Size<Pixels>>>,
    headers: Vec<u32>,
    heights: (Pixels, Pixels),
}

impl Render for Body {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.view.upgrade().unwrap();
        let table = view.read(cx);
        let scroll = table.scroll.clone();
        let store = table.store.read(cx);
        let hosts = store.hosts();
        let m = &store.theme().metrics;
        let heights = (w.pixel_snap(px(m.h28)), w.pixel_snap(px(m.h32)));
        let headers = hosts.sections.iter().map(|s| s.header);
        if self.sizes.len() != hosts.display_count as usize || self.heights != heights || self.headers.iter().copied().ne(headers.clone()) {
            self.heights = heights;
            self.headers.clear();
            self.headers.extend(headers);
            let mut sizes = vec![size(px(0.), heights.1); hosts.display_count as usize];
            for &header in &self.headers {
                sizes[header as usize].height = heights.0;
            }
            self.sizes = Rc::new(sizes);
        }
        let list = base::v_virtual_list(cx.entity(), "hosts", self.sizes.clone(), move |_, range, w, cx| {
            let table = view.read(cx);
            let rows = table.rows(&view, range.clone(), w, cx);
            let stale = rows.len() != range.len();
            table.visible_rows(range, cx);
            if stale {
                HostsView::refresh(table.store.clone(), cx);
            }
            rows
        })
        .track_scroll(&scroll)
        .min_h_0()
        .flex_1()
        .w_full();
        let view = self.view.clone();
        div()
            .id("hosts-blank")
            .debug_selector(|| "hosts-blank".into())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .on_click(move |_, _, cx| drop(view.update(cx, |s, cx| s.choose_none(cx))))
            .child(ui::viewport("hosts", list, scroll, ui::ScrollAxis::Vertical))
    }
}

pub struct HostsView {
    body: Entity<Body>,
    toolbar: Entity<Toolbar>,
    heading: Entity<Heading>,
    width: f32,
    pub(super) store: Entity<Store>,
    pub(crate) dock: Option<gpui_kit::WeakEntity<crate::dock::DockArea>>,
    pub(super) focus: FocusHandle,
    scroll: base::VirtualListScrollHandle,
    cache: RefCell<RowCache>,
    pub(super) filter_widths: ui::Widths<8>,
    pub(super) label_widths: ui::Widths<7>,
    revision: u64,
    language: String,
    pub(super) selection: BTreeMap<u32, String>,
    chosen: Option<String>,
    desktops: u32,
    displayed: u32,
    anchor: Option<u32>,
    focused_row: Option<u32>,
    menu_anchor: Option<u32>,
    rendered: RefCell<Vec<String>>,
    pub(super) visible: RefCell<Vec<Rc<CachedRow>>>,
    pub(super) columns: Vec<Column>,
    fitted: Option<f32>,
    pub(crate) chooser: bool,
    pub(crate) chooser_at: Point<Pixels>,
    chooser_key: bool,
    pub(super) chooser_focus: FocusHandle,
    chooser_back: Option<FocusHandle>,
    pub(crate) matrix: Option<Entity<Matrix>>,
    pub(crate) topology: Option<Entity<Graph>>,
    pub(super) cards: Option<Entity<Cards>>,
    batch_ids: Rc<[String]>,
    pub(super) preview: Option<(String, f32)>,
    pub(crate) tooltip: bool,
}
impl HostsView {
    pub fn new(store: Entity<Store>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        cx.on_focus_out(&focus, w, |s, _, _, cx| {
            if std::mem::take(&mut s.chooser) {
                cx.notify()
            }
        })
        .detach();
        cx.on_release(|s, cx| s.store.read(cx).overview.clone().update(cx, |a, cx| a.exit_batch(cx)))
            .detach();
        cx.subscribe(&store, |s, _, _: &crate::bridge::SettingsChanged, cx| {
            s.fitted = None;
            cx.notify()
        })
        .detach();
        cx.observe(&store, |s, store, cx| {
            let h = store.read(cx).hosts();
            let language = rokan_app::i18n::current();
            let changed = h.revision != s.revision || s.language != language;
            if changed {
                s.revision = h.revision;
                s.language = language;
                s.cache.get_mut().clear();
                s.fitted = None;
                s.batch_ids = Rc::default();
            }
            if store.read(cx).boot().lock.locked {
                s.chooser = false;
                s.matrix = None;
                s.topology = None;
                s.selection.clear();
                s.anchor = None
            }
            s.sync(changed, cx);
            if changed {
                store.read(cx).overview.clone().update(cx, |a, cx| a.prune_batch(cx))
            }
            cx.notify();
        })
        .detach();
        let view = cx.entity().downgrade();
        Self {
            toolbar: cx.new(|_| Toolbar(view.clone())),
            heading: cx.new(|_| Heading(view.clone())),
            width: 0.,
            body: cx.new(|cx| {
                cx.observe(&store.read(cx).features.monitor.clone(), |_, _, cx| cx.notify()).detach();
                Body {
                    view,
                    sizes: Rc::default(),
                    headers: vec![],
                    heights: Default::default(),
                }
            }),
            revision: store.read(cx).hosts().revision,
            store,
            dock: None,
            focus,
            scroll: base::VirtualListScrollHandle::new(),
            cache: RefCell::new(RowCache::new()),
            filter_widths: ui::Widths::default(),
            label_widths: ui::Widths::default(),
            language: rokan_app::i18n::current(),
            selection: Default::default(),
            chosen: None,
            desktops: 0,
            displayed: 0,
            anchor: None,
            focused_row: None,
            menu_anchor: None,
            rendered: RefCell::default(),
            visible: RefCell::default(),
            columns: vec![],
            fitted: None,
            chooser: false,
            chooser_at: Point::default(),
            chooser_key: false,
            chooser_focus: cx.focus_handle(),
            chooser_back: None,
            matrix: None,
            topology: None,
            cards: None,
            batch_ids: Rc::default(),
            preview: None,
            tooltip: false,
        }
    }
    pub(crate) fn open_columns(&mut self, at: Point<Pixels>, keyboard: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !keyboard {
            self.focus.focus(w, cx)
        }
        self.chooser_back = w.focused(cx);
        if keyboard {
            self.chooser_focus.focus(w, cx)
        }
        (self.chooser, self.chooser_at) = (true, at);
        cx.notify()
    }
    pub(super) fn close_columns(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.chooser = false;
        if self.chooser_focus.contains_focused(w, cx) {
            let back = self.chooser_back.take().filter(|back| self.focus.contains(back, w));
            back.as_ref().unwrap_or(&self.focus).focus(w, cx)
        }
        cx.notify()
    }
    pub(super) fn show_mode(&mut self, mode: OverviewMode, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let settings = store.core().settings();
        if settings.overview_mode() == mode {
            return;
        }
        settings.set_overview_mode(mode);
        let hosts = store.core().hosts();
        let chosen = store.hosts().selected.as_ref().filter(|_| mode == OverviewMode::List);
        let filtered = chosen.is_some_and(|host| hosts.visible_ids(store.hosts().revision).is_some_and(|ids| !ids.contains(&host.id)));
        self.chooser = false;
        self.selection.clear();
        self.anchor = None;
        if filtered {
            hosts.select_host(None)
        } else {
            self.sync(true, cx)
        }
        cx.notify()
    }
    fn sync(&mut self, changed: bool, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let (h, hosts) = (store.hosts(), store.core().hosts());
        let chosen = h.selected.as_ref().map(|row| row.id.clone());
        let (moved, parted) = (self.chosen != chosen, self.desktops != h.desktops);
        let changed = changed || self.displayed != h.display_count;
        let back = changed && self.selection.is_empty();
        let follow = moved || parted || back;
        let wanted: BTreeSet<String> = match &chosen {
            Some(id) if follow => [id.clone()].into(),
            None if moved && self.selection.len() == 1 => BTreeSet::new(),
            _ => self.selection.values().cloned().collect(),
        };
        let listed = store.core().settings().overview_mode() == OverviewMode::List;
        let placed = self.selection.len() == wanted.len()
            && self.selection.iter().all(|(i, id)| {
                wanted.contains(id) && display_for(&h.sections, *i).is_some() && (!changed || hosts.rows(*i, 1).rows.first().is_some_and(|row| row.id == *id))
            });
        let ids = if listed && !placed {
            let Some(ids) = hosts.visible_ids(h.revision) else { return };
            ids
        } else {
            vec![]
        };
        (self.chosen, self.desktops, self.displayed) = (chosen.clone(), h.desktops, h.display_count);
        if !listed || placed {
            return;
        }
        let (rows, cards) = ids.split_at(ids.len().min(h.shown as usize));
        let mut selection: BTreeMap<u32, String> = (0..)
            .zip(rows)
            .filter(|(i, id)| wanted.contains(*id) && display_for(&h.sections, *i).is_some())
            .map(|(i, id)| (i, id.clone()))
            .collect();
        let hidden = selection.is_empty() && chosen.as_ref().is_some_and(|id| hosts.row(id.clone()).is_some());
        if !follow {
            selection.clear()
        }
        let lost = selection.len() + cards.iter().filter(|id| wanted.contains(*id)).count() < wanted.len();
        let place = |old: Option<u32>| {
            let id = old.and_then(|i| self.selection.get(&i));
            let same = selection.iter().find(|(_, row)| Some(*row) == id);
            same.or(selection.iter().next()).map(|(i, _)| *i)
        };
        (self.anchor, self.focused_row) = (place(self.anchor), place(self.focused_row));
        self.selection = selection;
        if moved || back && !parted {
            return;
        }
        if lost && !hidden {
            self.selection.clear();
            self.anchor = None;
            hosts.select_host(None)
        } else if chosen.is_none() && self.selection.len() == 1 {
            hosts.select_host(self.selected().map(str::to_owned))
        }
        store.overview.clone().update(cx, |a, cx| a.close_menu(cx))
    }
    pub(crate) fn track_fetches(&self) {
        self.cache.borrow_mut().fetched.get_or_insert_default();
    }

    pub fn fetched(&self) -> Ref<'_, [u32]> {
        Ref::map(self.cache.borrow(), RowCache::fetched)
    }

    pub fn rendered(&self) -> Ref<'_, [String]> {
        Ref::map(self.rendered.borrow(), |r| r.as_slice())
    }

    pub fn selected(&self) -> Option<&str> {
        self.selection.values().next().map(String::as_str)
    }
    pub fn scroll_to(view: &Entity<Self>, display: u32, cx: &mut App) {
        let table = view.read(cx);
        let body = table.body.read(cx);
        let headers = body.headers.partition_point(|&i| i < display) as u32;
        let offset = body.heights.0 * headers as f32 + body.heights.1 * (display - headers) as f32;
        table.scroll.base_handle().set_offset(point(px(0.), -offset));
        cx.notify(table.body.entity_id());
    }

    fn row(&self, index: u32, cx: &App) -> Option<Rc<CachedRow>> {
        self.cache
            .borrow_mut()
            .row(index, self.revision, |offset, limit| self.store.read(cx).core().hosts().rows(offset, limit))
    }

    pub(super) fn refresh(store: Entity<Store>, cx: &mut App) {
        cx.defer(move |cx| {
            store.update(cx, |store, cx| {
                store.refresh(ModelId::Hosts);
                cx.notify();
            })
        });
    }

    pub(super) fn choose_none(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        if store.overview.read(cx).batch.active() {
            return;
        }
        store.core().hosts().select_host(None);
        self.selection.clear();
        self.anchor = None;
        cx.notify()
    }

    pub(crate) fn select(&mut self, index: u32, control: bool, shift: bool, cx: &mut Context<Self>) {
        let first = if shift { self.anchor.unwrap_or(index) } else { index };
        let indices = first.min(index)..=first.max(index);
        let mut picked = BTreeMap::new();
        for i in indices {
            if display_for(&self.store.read(cx).hosts().sections, i).is_some() {
                let Some(row) = self.row(i, cx) else {
                    Self::refresh(self.store.clone(), cx);
                    return;
                };
                picked.insert(i, row.id.clone());
            }
        }
        self.focused_row = Some(index);
        if !shift {
            self.anchor = Some(index)
        }
        if !control {
            self.selection.clear()
        }
        if shift || self.selection.remove(&index).is_none() {
            self.selection.extend(picked)
        }
        let id = if self.selection.len() == 1 {
            self.selection.values().next().cloned()
        } else {
            None
        };
        self.store.read(cx).core().hosts().select_host(id);
        cx.notify()
    }
    fn step(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<HostsView>) {
        let snapshot = self.store.read(cx).hosts();
        let hosts: Vec<_> = (0..snapshot.display_count)
            .filter_map(|display| match item_at(&snapshot.sections, display) {
                Some(Item::Host(index)) => Some((display, index)),
                _ => None,
            })
            .collect();
        let current = self
            .selection
            .keys()
            .next()
            .and_then(|index| display_for(&snapshot.sections, *index))
            .and_then(|display| hosts.iter().position(|(d, _)| *d == display));
        let scroll = &self.scroll;
        if let Some(p) = ui::arrows(current, hosts.len())
            .many(self.selection.len() > 1)
            .reveal(&|p: usize| ui::list_nav::Reveal::reveal(scroll, hosts[p].0 as usize))
            .focus(&self.focus)
            .key(e, w, cx)
        {
            self.select(hosts[p].1, false, false, cx)
        }
    }
    fn pick(&mut self, index: u32, cx: &mut Context<Self>) {
        if self.store.read(cx).overview.read(cx).batch.active() {
            return;
        }
        if self.selection.contains_key(&index) {
            self.focused_row = Some(index)
        } else {
            self.select(index, false, false, cx)
        }
    }
    fn menu(&self, index: u32, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        let batch = self.store.read(cx).overview.read(cx).batch.active();
        let ids = if !batch && self.selection.contains_key(&index) {
            self.selection.values().cloned().collect()
        } else {
            vec![id.to_owned()]
        };
        self.store.read(cx).overview.clone().update(cx, |a, cx| a.menu(ids, at, cx))
    }
    fn perform(&self, action: HostAction, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let s = self.store.read(cx);
        if s.overview.read(cx).batch.active() {
            return false;
        }
        let current = s.core().hosts().state();
        if self.selection.is_empty() || current.revision != self.revision || self.selection.keys().any(|i| display_for(&current.sections, *i).is_none()) {
            return false;
        }
        let ids = if action == HostAction::Connect {
            let Some(id) = self.focused_row.and_then(|i| self.selection.get(&i)) else {
                return false;
            };
            vec![id.clone()]
        } else {
            self.selection.values().cloned().collect()
        };
        s.overview.clone().update(cx, |a, cx| a.perform(action, ids, w, cx));
        true
    }
    fn copy(&mut self, _: &Copy, w: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(w) || self.selection.len() != 1 || !self.perform(HostAction::CopyAddress, w, cx) {
            cx.propagate()
        }
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if k.modifiers.platform || k.modifiers.alt || k.modifiers.shift || self.matrix.is_some() || self.topology.is_some() {
            return;
        }
        if !self.store.read(cx).overview.read(cx).batch.active() && !self.chooser_focus.contains_focused(w, cx) {
            self.step(e, w, cx)
        }
        match (k.modifiers.control, k.key.as_str()) {
            (false, "escape") if self.chooser => self.close_columns(w, cx),
            (false, "enter" | "delete" | "backspace") if self.focus.is_focused(w) => {
                let action = match k.key.as_str() {
                    "enter" => HostAction::Connect,
                    "delete" | "backspace" => HostAction::Delete,
                    _ => return,
                };
                if !self.perform(action, w, cx) {
                    return;
                }
            }
            _ => return,
        }
        cx.stop_propagation()
    }

    fn visible_rows(&self, range: Range<usize>, cx: &App) {
        let sections = &self.store.read(cx).hosts().sections;
        let cache = self.cache.borrow();
        let mut labels = self.rendered.borrow_mut();
        let mut visible = self.visible.borrow_mut();
        visible.clear();
        labels.resize_with(range.len(), String::new);
        for (i, display) in range.enumerate() {
            let label = &mut labels[i];
            match item_at(sections, display as u32) {
                Some(Item::Section(section)) => {
                    label.clear();
                    label.push_str("section:");
                    label.push_str(section.group.as_deref().unwrap_or("ungrouped"));
                }
                Some(Item::Host(index)) => {
                    let Some(row) = cache.cached(index) else {
                        labels.truncate(i);
                        break;
                    };
                    label.clone_from(&row.id);
                    visible.push(row);
                }
                None => {
                    labels.truncate(i);
                    break;
                }
            }
        }
    }

    fn rows(&self, view: &Entity<Self>, range: Range<usize>, w: &mut Window, cx: &App) -> Vec<AnyElement> {
        let mut rows = Vec::with_capacity(range.len());
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let batch = &s.overview.read(cx).batch;
        let bars = usage_span(&self.columns);
        for display in range {
            match item_at(&s.hosts().sections, display as u32) {
                Some(Item::Section(section)) => {
                    let group = section.group.clone();
                    let hosts = s.core().hosts();
                    let title = self.cache.borrow_mut().title(section);
                    let mut line = ui::row_rule(
                        div()
                            .debug_selector(|| format!("host-group-{display}"))
                            .flex()
                            .items_center()
                            .w_full()
                            .h(px(m.h28)),
                        theme,
                    );
                    if batch.active() {
                        line = line.child(batch::check(
                            s,
                            &self.batch_ids,
                            section.start..section.start + section.count,
                            section.title.clone(),
                            cx,
                        ))
                    }
                    rows.push(
                        line.child(
                            ui::disclosure(("section", display), title.clone(), !section.collapsed)
                                .caret(m.caption, TextTertiary)
                                .build(theme)
                                .w_full()
                                .h_full()
                                .bg(theme.color(Panel))
                                .font_weight(ui::SEMIBOLD)
                                .text_size(px(m.caption))
                                .text_color(theme.color(TextTertiary))
                                .gap(px(m.spacing[0]))
                                .px(px(m.spacing[1]))
                                .child(div().flex_1().child(title))
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    hosts.toggle_section(group.clone())
                                }),
                        )
                        .into_any_element(),
                    )
                }
                Some(Item::Host(index)) => {
                    let Some(row) = self.row(index, cx) else { break };
                    let selected = if batch.active() {
                        batch.checked.contains(&row.id)
                    } else {
                        self.selection.contains_key(&index) || s.hosts().selected.as_ref().is_some_and(|r| r.id == row.id)
                    };
                    let menu = row.clone();
                    let clicked = row.clone();
                    let click = w.listener_for(view, move |this, e: &ClickEvent, w, cx| {
                        cx.stop_propagation();
                        this.focus.focus(w, cx);
                        let a = this.store.read(cx).overview.clone();
                        if a.read(cx).batch.active() {
                            a.update(cx, |a, cx| a.toggle_batch(std::slice::from_ref(&clicked.id), cx));
                            return;
                        }
                        let mods = e.modifiers();
                        this.select(index, mods.secondary(cx), mods.shift, cx);
                        if e.click_count() > 1 {
                            this.store.read(cx).overview.clone().update(cx, |a, cx| a.open(clicked.id.clone(), w, cx))
                        }
                    });
                    let mut merged = bars.is_some().then(|| cells::merged(&row, s, cx)).flatten();
                    let combine = merged.is_some();
                    let line = div()
                        .id(("host", index as usize))
                        .debug_selector(|| format!("host-row-{index}"))
                        .aria_label(row.title())
                        .aria_value(row.status())
                        .child(ui::RowHover)
                        .flex()
                        .items_center()
                        .h(px(m.h32))
                        .w_full()
                        .map(|row| ui::row_rule(row, theme));
                    let open = {
                        let (view, id) = (view.clone(), menu.id.clone());
                        move |opening: ui::Opening, w: &mut Window, cx: &mut App| {
                            view.update(cx, |this, cx| match opening {
                                ui::Opening::Pointer(at) => {
                                    this.focus.focus(w, cx);
                                    this.pick(index, cx);
                                    this.menu(index, &id, at, cx)
                                }
                                ui::Opening::Keyboard => {
                                    this.menu_anchor = Some(index);
                                    cx.notify()
                                }
                            })
                        }
                    };
                    let line = ui::context_area(ui::selectable(line, selected, ui::RowKind::Table, theme), open)
                        .on_click(click)
                        .when(self.menu_anchor == Some(index), |e| {
                            let (view, id) = (view.clone(), menu.id.clone());
                            e.relative().child(ui::context_anchor(move |at, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.menu_anchor = None;
                                    this.menu(index, &id, at, cx)
                                })
                            }))
                        })
                        .when(batch.active(), |e| {
                            e.child(batch::check(s, &self.batch_ids, index..index + 1, row.data.name.clone(), cx))
                        })
                        .children(self.columns.iter().enumerate().filter_map(|(i, c)| {
                            if let Some((range, width)) = &bars
                                && combine
                                && range.contains(&i)
                            {
                                return merged.take().map(|line| line.w(px(*width)));
                            }
                            Some(cells::cell((i, c), &row, s, selected, self.tooltip && selected, batch.active(), (w, cx)))
                        }));
                    rows.push(line.into_any_element())
                }
                None => break,
            }
        }
        rows
    }

    fn header(&self, s: &Store, cx: &Context<Self>) -> Div {
        let theme = s.theme();
        let m = &theme.metrics;
        let sort = &s.hosts().sort;
        let columns = columns::movable(gpui_kit::Axis::Horizontal, &self.store, theme);
        let (view, anchored) = (cx.entity().downgrade(), cx.entity().downgrade());
        let row = ui::context_area(div(), move |opening, w, cx| {
            let _ = view.update(cx, |s, cx| match opening {
                ui::Opening::Pointer(at) => s.open_columns(at, false, w, cx),
                ui::Opening::Keyboard => {
                    s.chooser_key = true;
                    cx.notify()
                }
            });
        });
        row.relative()
            .when(self.chooser_key, |e| {
                e.child(ui::context_anchor(move |at, w, cx| {
                    let _ = anchored.update(cx, |s, cx| {
                        if std::mem::take(&mut s.chooser_key) {
                            s.open_columns(at, true, w, cx)
                        }
                    });
                }))
            })
            .flex()
            .h(px(m.h28))
            .flex_none()
            .border_b(px(m.separator))
            .border_color(theme.color(Separator))
            .when(s.overview.read(cx).batch.active(), |e| {
                e.child(batch::check(s, &self.batch_ids, 0..s.hosts().shown, t("ui-select-all"), cx))
            })
            .children(self.columns.iter().map(|c| {
                let id = c.id.clone();
                let sorted = sort.column == id;
                let up = !sorted || !sort.ascending;
                let a = s.overview.clone();
                let inset = if id == "name" && s.overview.read(cx).batch.active() { m.h32 } else { 0. };
                let mut cell = div()
                    .id(SharedString::from(format!("header-cell-{id}")))
                    .w(px(c.width - inset))
                    .flex_none()
                    .relative()
                    .h_full();
                if id != "actions" {
                    let button = ui::control(SharedString::from(format!("header-{id}")), c.title.clone(), theme)
                        .debug_selector(|| format!("hosts-header-{id}"))
                        .w_full()
                        .h_full()
                        .px(px(m.spacing[1]))
                        .text_size(px(m.caption))
                        .text_color(theme.color(if sorted { Text } else { TextTertiary }))
                        .justify_start()
                        .gap(px(m.spacing[0]))
                        .font_weight(ui::SEMIBOLD)
                        .child(div().min_w_0().truncate().child(c.title.clone()))
                        .when(sorted, |e| {
                            e.child(icon(if up { Glyph::CaretDown } else { Glyph::CaretUp }, px(m.caption), theme.color(Icon)))
                        })
                        .when(c.sortable, |e| {
                            e.on_click(move |_, _, cx| {
                                a.update(cx, |a, cx| {
                                    let hosts = a.core.hosts();
                                    let id = id.clone();
                                    a.run(async move { hosts.set_sort(id, up).await }, cx)
                                })
                            })
                        });
                    let item = columns.item(c.id.clone());
                    let button = item.handle(button);
                    let button = item.row(button);
                    let help = match c.id.as_str() {
                        "disk" => Some("ui-host-disk-help"),
                        "load" => Some("ui-tip-col-load"),
                        "latency" => Some("ui-tip-col-latency"),
                        "network" => Some("ui-tip-col-network"),
                        "auth" => Some("ui-tip-col-auth"),
                        "uptime" => Some("ui-tip-col-uptime"),
                        _ => None,
                    };
                    cell = match help {
                        Some(help) => cell.child(ui::tooltip("header-tip", t(help), button, theme).size_full()),
                        None => cell.child(button),
                    }
                }
                cell.child(self.handle(c, theme, cx))
            }))
    }
}
impl Focusable for HostsView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let matrix = self.matrix.as_ref().map(|matrix| matrix.read(cx).focus());
        let topology = self.topology.as_ref().map(|topology| topology.read(cx).focus());
        matrix.or(topology).unwrap_or(&self.focus).clone()
    }
}
impl Render for HostsView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let width = self
            .dock
            .as_ref()
            .and_then(|d| d.upgrade())
            .map_or_else(|| f32::from(crate::frame::inner_size(w).width), |d| d.read(cx).center_width(w, cx));
        self.width = width;
        let rows = !matches!(s.hosts().content, Content::Loading | Content::Empty | Content::NoMatch);
        let mode = if rows && !s.overview.read(cx).batch.active() {
            s.core().settings().overview_mode()
        } else {
            OverviewMode::List
        };
        let store = self.store.clone();
        if self.matrix.is_some() != (mode == OverviewMode::Matrix) {
            self.matrix = self.matrix.is_none().then(|| cx.new(|cx| Matrix::new(store.clone(), cx)));
        }
        if self.topology.is_some() != (mode == OverviewMode::Topology) {
            self.topology = self.topology.is_none().then(|| cx.new(|cx| Graph::new(store.clone(), cx)));
        }
        let carded = mode == OverviewMode::List && self.store.read(cx).hosts().desktops > 0;
        if self.cards.is_some() != carded {
            let dock = self.dock.clone().and_then(|dock| dock.upgrade());
            let table = cx.weak_entity();
            self.cards = carded.then(|| cx.new(|cx| Cards::new(store, dock, table, w, cx)));
        }
        let s = self.store.read(cx);
        let motion = s.theme().motion;
        let popup = ui::motion::popover(&"host-columns".into(), self.chooser, motion, w, cx);
        let fade = if rows { ui::motion::swap("overview-mode", mode, motion, w, cx) } else { 1. };
        let s = self.store.read(cx);
        let h = s.hosts();
        let theme = s.theme();
        let m = &theme.metrics;
        let view = cx.entity();
        let mut root = ui::context_list(div(), &self.focus, move |_, cx| {
            view.update(cx, |this, cx| {
                if this.store.read(cx).overview.read(cx).batch.active() {
                    return;
                }
                let Some(&index) = this.selection.keys().next() else { return };
                if let Some(display) = display_for(&this.store.read(cx).hosts().sections, index) {
                    ui::list_nav::Reveal::reveal(&this.scroll, display as usize);
                    this.menu_anchor = Some(index);
                    cx.notify()
                }
            })
        })
        .size_full()
        .relative()
        .flex()
        .flex_col()
        .on_key_down(cx.listener(Self::key))
        .on_action(cx.listener(Self::copy));
        let state = h.content;
        if state != Content::Loading {
            root = root.child(
                self.toolbar
                    .clone()
                    .cached(gpui_kit::StyleRefinement::default().flex_none().w_full().h(px(m.h44))),
            )
        }
        if let Some(error) = &h.refresh_error {
            root = root.child(ui::error_text("overview-error", error.clone(), theme))
        }
        if matches!(state, Content::Loading | Content::Empty) {
            self.rendered.get_mut().clear();
            return root.child(toolbar::empty(s, state));
        }
        let instead = self.matrix.clone().map(AnyView::from).or(self.topology.clone().map(AnyView::from));
        if let Some(view) = instead {
            self.rendered.get_mut().clear();
            return root.child(div().flex_1().min_h_0().opacity(fade).child(view));
        }

        if s.overview.read(cx).batch.active() {
            if self.batch_ids.len() != h.shown as usize {
                let Some(ids) = s.core().hosts().visible_ids(self.revision) else {
                    return root;
                };
                self.batch_ids = ids.into();
            }
        } else if !self.batch_ids.is_empty() {
            self.batch_ids = Rc::default();
        }
        if self.fitted != Some(width) || self.preview.is_some() {
            self.columns = ui::table_layout::fit(&columns::merged(s), width, m.scale);
            self.fitted = self.preview.is_none().then_some(width);
        }
        if let Some((id, width)) = &self.preview
            && let Some(c) = self.columns.iter_mut().find(|c| c.id == *id)
        {
            c.width = *width
        }
        let full = self.columns.iter().map(|c| c.width).sum::<f32>();
        let count = h.display_count as usize;
        let mut table = div().w(px(full)).h_full().flex().flex_col().child(
            self.heading
                .clone()
                .cached(gpui_kit::StyleRefinement::default().flex_none().w_full().h(px(m.h28))),
        );
        if count > 0 {
            table = table.child(self.body.clone());
        } else {
            self.rendered.get_mut().clear();
            if state == Content::NoMatch {
                table = table.child(toolbar::no_match(s))
            }
        }
        let table = ui::scroll("hosts-table", div().flex_1().min_h_0(), ui::ScrollAxis::Horizontal).child(table);
        let content = match self.cards.clone() {
            None => table.opacity(fade).into_any_element(),
            Some(cards) => {
                let list = (h.shown > 0).then(|| {
                    let sections = h.sections.len() as f32;
                    (table, m.h28 * (sections + 1.) + m.h32 * (count as f32 - sections))
                });
                div()
                    .flex_1()
                    .min_h_0()
                    .opacity(fade)
                    .id("overview-blank")
                    .debug_selector(|| "overview-blank".into())
                    .when(h.shown == 0, |e| e.on_click(cx.listener(|s, _, _, cx| s.choose_none(cx))))
                    .child(gpui_kit::container_query(move |room, _, cx| {
                        cards.update(cx, |s, _| (s.room, s.below) = (room, list.as_ref().map_or(0., |(_, height)| *height)));
                        div().size_full().flex().flex_col().child(cards).children(list.map(|(table, _)| table))
                    }))
                    .into_any_element()
            }
        };
        root.child(content)
            .when(self.chooser || popup.opacity > 0., |e| e.child(self.chooser(theme, popup, w, cx)))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use rokan_app::{hosts::HostStatus, settings::TableState};
    fn resolve_columns(defs: &[rokan_app::hosts::ColumnDef], table: Option<&TableState>, scale: f32) -> Vec<Column> {
        columns::resolve_columns(defs, table, scale).into_iter().filter(|c| c.visible).collect()
    }
    use crate::bridge::quiet;
    use rokan_app::backend::mock::MockScenario;
    use rokan_app::settings::ColumnState;

    fn page(revision: u64, offset: u32, limit: u32) -> RowsPage {
        let row = |index: u32| HostRow {
            id: index.to_string(),
            name: String::new(),
            host: String::new(),
            port: 22,
            user: String::new(),
            group: String::new(),
            tags: Vec::new(),
            favorite: false,
            last_used: String::new(),
            auth: String::new(),
            jump: String::new(),
            status: HostStatus::Idle,
            status_text: String::new(),
            expires: None,
        };
        RowsPage {
            revision,
            rows: (offset..offset + limit).map(row).collect(),
        }
    }

    fn id(cache: &mut RowCache, index: u32) -> Option<String> {
        cache.row(index, 1, |offset, limit| page(1, offset, limit)).map(|row| row.id.clone())
    }

    #[test]
    fn columns_say_what_they_show() {
        use rokan_app::i18n::t;
        let mut row = page(1, 0, 1).rows.remove(0);
        for (status, text) in [
            (HostStatus::Connected { sessions: 12 }, t("ui-host-status-connected")),
            (HostStatus::LoginFailed { reason: "denied".into() }, t("ui-host-login-failed")),
            (HostStatus::Failed { session: String::new() }, "sentence".into()),
            (
                HostStatus::Background {
                    reason: Some("denied".into()),
                    terminal: false,
                },
                "sentence".into(),
            ),
        ] {
            (row.status, row.status_text) = (status, "sentence".into());
            assert_eq!(cells::text(&row, "status"), Some(text));
        }
        assert_eq!(cells::text(&row, "expires"), None);
        let text = "Expired 12 days ago".to_owned();
        let tone = rokan_app::costs::CostTone::Alert;
        row.expires = Some(rokan_app::costs::CostText { text: text.clone(), tone });
        assert_eq!(cells::text(&row, "expires"), Some(text), "the width that fits it counts");
    }

    #[test]
    fn uninstrumented_cache_keeps_no_fetch_history() {
        let mut cache = RowCache::default();
        id(&mut cache, 0);
        assert!(cache.fetched().is_empty());
    }

    #[test]
    fn fetches_by_block() {
        let mut cache = RowCache::new();
        assert_eq!(id(&mut cache, 0).as_deref(), Some("0"));
        assert_eq!(id(&mut cache, 199).as_deref(), Some("199"));
        assert_eq!(cache.fetched(), [0]);
        assert_eq!(id(&mut cache, 200).as_deref(), Some("200"));
        assert_eq!(cache.fetched(), [0, 200]);
    }

    #[test]
    fn lru_keeps_eight_blocks() {
        let mut cache = RowCache::new();
        for block in 0..9 {
            id(&mut cache, block * 200);
        }
        id(&mut cache, 1600);
        assert_eq!(cache.fetched().len(), 9);
        id(&mut cache, 0);
        assert_eq!(cache.fetched(), [0, 200, 400, 600, 800, 1000, 1200, 1400, 1600, 0]);
    }

    #[test]
    fn stale_page_yields_none() {
        let mut cache = RowCache::new();
        assert!(cache.row(200, 6, |offset, limit| page(6, offset, limit)).is_some());
        assert!(cache.row(0, 6, |offset, limit| page(7, offset, limit)).is_none());
        assert!(cache.row(0, 6, |offset, limit| page(6, offset, limit)).is_some());
        assert!(cache.row(200, 6, |offset, limit| page(6, offset, limit)).is_some());
        assert_eq!(cache.fetched(), [200, 0, 0, 200]);
    }

    #[gpui_kit::test]
    fn shift_f10_opens_the_host_menu_at_the_selected_row(cx: &mut gpui_kit::TestAppContext) {
        let (store, shell, cx) = crate::shell::tests::open(cx, MockScenario::Populated { connections: 3, groups: 0 });
        let view = shell.read_with(cx, |s, _| s.hosts().clone());
        cx.simulate_keystrokes("down down");
        let index = view.read_with(cx, |v, _| *v.selection.keys().next().unwrap());
        cx.simulate_keystrokes("shift-f10");
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        crate::bridge::draw(cx);
        crate::bridge::draw(cx);
        let row = cx.debug_bounds(["host-row-0", "host-row-1", "host-row-2"][index as usize]).unwrap();
        let menu = cx.debug_bounds("host-menu").unwrap();
        assert_eq!(menu.left(), row.left());
        assert!((menu.top() - row.bottom()).abs() <= px(1.), "{menu:?} {row:?}");
        cx.simulate_keystrokes("escape");
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        crate::bridge::draw(cx);
        assert!(cx.debug_bounds("host-menu").is_none());
        cx.update(|w, cx| gpui_kit::test::TestWindowExt::click(w, ("overview-filter", 0usize), cx));
        cx.simulate_keystrokes("menu");
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        crate::bridge::draw(cx);
        crate::bridge::draw(cx);
        assert!(cx.debug_bounds("host-menu").is_none(), "a toolbar control keeps the menu key");
        cx.update(|w, cx| w.blur(cx));
        let last = cx.debug_bounds("host-row-2").unwrap();
        ui::right_press(last.center(), cx);
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        crate::bridge::draw(cx);
        assert!(cx.debug_bounds("host-menu").is_some());
        cx.simulate_keystrokes("escape");
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        crate::bridge::draw(cx);
        cx.simulate_keystrokes("up");
        assert_eq!(
            view.read_with(cx, |v, _| *v.selection.keys().next().unwrap()),
            1,
            "the arrows go on from the row of the right click"
        );
        store.read_with(cx, |s, _| s.core().shutdown());
    }

    #[gpui_kit::test]
    fn the_host_menu_closes_when_its_selection_moves(cx: &mut gpui_kit::TestAppContext) {
        let (store, shell, cx) = crate::shell::tests::open(cx, MockScenario::Populated { connections: 3, groups: 0 });
        let core = store.read_with(cx, |s, _| s.core().clone());
        let view = shell.read_with(cx, |s, _| s.hosts().clone());
        cx.simulate_keystrokes("down down shift-f10");
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        crate::bridge::draw(cx);
        assert!(cx.debug_bounds("host-menu").is_some());
        let index = view.read_with(cx, |v, _| *v.selection.keys().next().unwrap());
        assert!(index > 0);
        let first = core.hosts().rows(0, 1).rows[0].id.clone();
        futures::executor::block_on(core.hosts().delete(vec![first.clone()], vec![])).unwrap();
        crate::bridge::wait_until(cx, |_| core.hosts().row(first.clone()).is_none());
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        crate::bridge::draw(cx);
        assert!(view.read_with(cx, |v, _| v.selection.is_empty()));
        assert!(cx.debug_bounds("host-menu").is_none());
        core.shutdown();
    }

    #[gpui_kit::test]
    fn the_host_menu_runs_and_moves_from_the_keyboard(cx: &mut gpui_kit::TestAppContext) {
        let (store, shell, cx) = crate::shell::tests::open(cx, MockScenario::Populated { connections: 3, groups: 1 });
        let core = store.read_with(cx, |s, _| s.core().clone());
        let view = shell.read_with(cx, |s, _| s.hosts().clone());
        let settle = |cx: &mut gpui_kit::VisualTestContext| {
            cx.executor().advance_clock(std::time::Duration::from_secs(1));
            crate::bridge::draw(cx);
            crate::bridge::draw(cx);
        };
        cx.simulate_keystrokes("down");
        let id = view.read_with(cx, |v, _| v.selection.values().next().unwrap().clone());
        let group = || core.hosts().command_targets().into_iter().find(|h| h.id == id).unwrap().group;
        assert!(group().is_some());
        let find = |id: gpui_kit::ElementId, cx: &mut gpui_kit::VisualTestContext| {
            cx.update(|w, _| gpui_kit::test::TestWindowExt::try_find(w, id).filter(|e| e.visible()))
        };
        for (open, back) in [("enter", "left"), ("right", "escape")] {
            cx.simulate_keystrokes("shift-f10");
            settle(cx);
            cx.simulate_keystrokes(&format!("up up {open}"));
            settle(cx);
            assert!(
                find("ui-host-action-move".into(), cx).is_none() && find(("move-to", 0usize).into(), cx).is_some(),
                "{open}"
            );
            cx.simulate_keystrokes(back);
            settle(cx);
            assert!(find(("move-to", 0usize).into(), cx).is_none(), "{back}");
            assert_eq!(find("ui-host-action-move".into(), cx).and_then(|e| e.selected()), Some(true), "{back}");
            cx.simulate_keystrokes("escape");
            settle(cx);
            assert!(cx.debug_bounds("host-menu").is_none(), "{back}");
        }
        cx.simulate_keystrokes("shift-f10");
        settle(cx);
        cx.simulate_keystrokes("up up right");
        settle(cx);
        cx.simulate_keystrokes("down enter");
        crate::bridge::wait_until(cx, |_| group().is_none());
        cx.simulate_keystrokes("shift-f10");
        settle(cx);
        cx.simulate_keystrokes("down enter");
        crate::bridge::wait_until(cx, |_| !core.sessions().state().tabs.is_empty());
        core.shutdown();
    }

    #[gpui_kit::test]
    fn the_host_menu_closes_when_its_host_goes_and_stays_in_the_window(cx: &mut gpui_kit::TestAppContext) {
        let (store, _, cx) = crate::shell::tests::open(cx, MockScenario::Populated { connections: 3, groups: 1 });
        let (core, actions) = store.read_with(cx, |s, _| (s.core().clone(), s.overview.clone()));
        let id = core.hosts().command_targets()[0].id.clone();
        let inside = |id: gpui_kit::ElementId, cx: &mut gpui_kit::VisualTestContext| {
            let size = cx.update(|w, _| w.viewport_size());
            let row = cx.update(|w, _| gpui_kit::test::TestWindowExt::find(w, id).bounds());
            assert!(row.right() <= size.width && row.bottom() <= size.height, "{row:?} {size:?}");
        };
        let size = cx.update(|w, _| w.viewport_size());
        actions.update(cx, |a, cx| {
            a.menu(vec![id.clone()], gpui_kit::point(size.width - px(2.), size.height - px(2.)), cx)
        });
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        crate::bridge::draw(cx);
        inside("ui-host-action-edit".into(), cx);
        cx.simulate_keystrokes("up up right");
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        crate::bridge::draw(cx);
        inside(("move-to", 1usize).into(), cx);
        futures::executor::block_on(core.hosts().delete(vec![id.clone()], vec![])).unwrap();
        crate::bridge::wait_until(cx, |_| core.hosts().row(id.clone()).is_none());
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        crate::bridge::draw(cx);
        assert!(cx.debug_bounds("host-menu").is_none());
        assert!(cx.update(|w, _| gpui_kit::test::TestWindowExt::try_find(w, ("move-to", 1usize)).is_none()));
        core.shutdown();
    }

    #[gpui_kit::test]
    fn enter_opens_only_the_focused_row_of_a_shown_selection(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::Modifiers;
        let (store, shell, cx) = crate::shell::tests::open(cx, MockScenario::Populated { connections: 3, groups: 0 });
        let core = store.read_with(cx, |s, _| s.core().clone());
        let view = shell.read_with(cx, |s, _| s.hosts().clone());
        let ids: Vec<_> = core.hosts().rows(0, 3).rows.into_iter().map(|row| row.id).collect();
        let click = |row: usize, modifiers: Modifiers, cx: &mut gpui_kit::VisualTestContext| {
            crate::bridge::draw(cx);
            let at = cx.debug_bounds(["host-row-0", "host-row-1", "host-row-2"][row]).unwrap().center();
            cx.simulate_click(at, modifiers);
        };
        let opened = || -> Vec<_> {
            let sessions = core.sessions().state().sessions;
            sessions
                .into_iter()
                .filter_map(|s| match s.target {
                    rokan_app::sessions::SessionTarget::Ssh { connection, .. } => Some(connection),
                    _ => None,
                })
                .collect()
        };
        let control = cx.update(|_, cx| Modifiers::secondary_key(cx));
        click(0, Modifiers::none(), cx);
        click(1, control, cx);
        click(2, control, cx);
        click(2, control, cx);
        assert_eq!(view.read_with(cx, |v, _| v.selection.values().cloned().collect::<Vec<_>>()), ids[..2]);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(opened(), [""; 0], "the focused row is no longer selected");
        click(0, Modifiers::none(), cx);
        click(1, control, cx);

        cx.update(|w, cx| gpui_kit::test::TestWindowExt::click(w, "overview-batch", cx));
        click(2, Modifiers::none(), cx);
        for key in ["down", "enter", "delete", if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" }] {
            cx.simulate_keystrokes(key);
            crate::bridge::draw(cx);
            assert_eq!(opened(), [""; 0], "{key} reached the hidden selection");
            assert_eq!(view.read_with(cx, |v, _| v.selection.values().cloned().collect::<Vec<_>>()), ids[..2], "{key}");
            assert!(
                cx.update(|w, _| gpui_kit::test::TestWindowExt::try_find(w, "dialog-confirm").is_none()),
                "{key}"
            );
        }
        assert!(cx.read_from_clipboard().is_none());
        let overview = store.read_with(cx, |s, _| s.overview.clone());
        overview.update(cx, |a, cx| a.exit_batch(cx));
        crate::bridge::draw(cx);
        cx.simulate_keystrokes("enter");
        crate::bridge::wait_until(cx, |_| opened() == [ids[1].clone()]);
        core.shutdown();
    }

    #[gpui_kit::test]
    fn collapsed_sections_hide_rows(cx: &mut gpui_kit::TestAppContext) {
        let (store, shell, cx) = crate::shell::tests::open(cx, MockScenario::Populated { connections: 3, groups: 1 });
        let core = store.read_with(cx, |s, _| s.core().clone());
        let hosts = core.hosts();
        let view = shell.read_with(cx, |s, _| s.hosts().clone());
        cx.simulate_keystrokes("down");
        assert!(view.read_with(cx, |v, _| v.selected().is_some()));
        hosts.toggle_section(hosts.state().sections[0].group.clone());
        cx.simulate_keystrokes("enter");
        assert!(core.sessions().state().tabs.is_empty());
        crate::bridge::wait_until(cx, |cx| store.read_with(cx, |s, _| s.hosts().sections[0].collapsed));
        assert!(view.read_with(cx, |v, _| v.selected().is_none()));
        let state = hosts.state();
        let visible: Vec<_> = (0..=state.shown).filter_map(|i| item_at(&state.sections, i)).collect();
        assert_eq!(visible.len(), state.display_count as usize);
        assert_eq!(visible, [Item::Section(&state.sections[0])]);
        core.shutdown();
    }

    #[test]
    fn item_at_sections() {
        let section = |group: Option<&str>, start, count, header| Section {
            header,
            collapsed: false,
            group: group.map(Into::into),
            title: String::new(),
            start,
            count,
        };
        let mut sections = vec![section(Some("g"), 0, 3, 0), section(None, 3, 2, 4)];
        let expected = [
            Item::Section(&sections[0]),
            Item::Host(0),
            Item::Host(1),
            Item::Host(2),
            Item::Section(&sections[1]),
            Item::Host(3),
            Item::Host(4),
        ];
        for (display, item) in expected.into_iter().enumerate() {
            if let Item::Host(index) = item {
                assert_eq!(display_for(&sections, index), Some(display as u32));
            }
            assert_eq!(item_at(&sections, display as u32), Some(item));
        }
        sections[0].collapsed = true;
        sections[1].header = 1;
        assert_eq!(display_for(&sections, 2), None);
        assert_eq!(display_for(&sections, 3), Some(2));
        assert_eq!(item_at(&sections, 1), Some(Item::Section(&sections[1])));
        assert_eq!(item_at(&sections, 2), Some(Item::Host(3)));
        assert_eq!(item_at(&[], 1), Some(Item::Host(1)));
    }

    fn shape(columns: &[Column]) -> Vec<(&str, f32)> {
        columns.iter().map(|column| (column.id.as_str(), column.width)).collect()
    }

    #[test]
    fn resolve_columns_defaults() {
        let core = quiet(MockScenario::FirstRun);
        let columns = resolve_columns(&core.hosts().state().columns, None, 1.0);
        assert_eq!(
            shape(&columns),
            [
                ("name", 168.),
                ("host", 176.),
                ("os", 112.),
                ("cpu", 88.),
                ("memory", 88.),
                ("disk", 88.),
                ("latency", 72.),
                ("actions", 104.)
            ]
        );
        assert_eq!(columns[0].title, core.hosts().state().columns[0].title);
        assert_eq!(usage_span(&columns), Some((3..6, 264.)));
        assert_eq!(usage_span(&columns[..3]), None);
        let mut reordered = columns;
        reordered.swap(4, 6);
        assert_eq!(usage_span(&reordered), Some((3..4, 88.)));
        core.shutdown();
    }

    #[test]
    fn resolve_columns_record_and_scale() {
        let core = quiet(MockScenario::FirstRun);
        let state = |id: &str, visible, width| ColumnState {
            id: id.into(),
            visible,
            user_set: true,
            width,
        };
        let table = TableState {
            columns: vec![
                state("host", true, Some(300)),
                state("name", true, None),
                state("port", true, None),
                state("disk", false, None),
                state("host", true, Some(10)),
                state("nope", true, None),
            ],
            sort: None,
            grouped: false,
        };
        let columns = resolve_columns(&core.hosts().state().columns, Some(&table), 1.5);
        assert_eq!(
            shape(&columns),
            [
                ("host", 450.0),
                ("os", 168.),
                ("cpu", 132.),
                ("memory", 132.),
                ("name", 252.),
                ("port", 96.),
                ("latency", 108.),
                ("actions", 156.)
            ]
        );
        assert_eq!(usage_span(&columns), Some((2..4, 264.)));
        core.shutdown();
    }

    #[gpui_kit::test]
    fn another_way_to_show_the_hosts_fades_in(cx: &mut gpui_kit::TestAppContext) {
        let (store, shell, cx) = crate::shell::tests::open(cx, MockScenario::Showcase);
        let view = shell.read_with(cx, |s, _| s.hosts().clone());
        cx.update(|w, _| w.activate_window());
        crate::shot::finish_frames(cx);
        let center = cx.debug_bounds("dock-center").unwrap();
        let toolbar = gpui_kit::Bounds::new(center.origin, size(center.size.width, px(44.)));
        let area = gpui_kit::Bounds::from_corners(center.origin + point(px(0.), px(44.)), center.bottom_right());
        for mode in [OverviewMode::Matrix, OverviewMode::Topology, OverviewMode::List] {
            view.update(cx, |s, cx| s.show_mode(mode, cx));
            crate::shell::tests::assert_fades_in(area, toolbar, cx);
            crate::shell::tests::assert_static(cx);
        }
        crate::shell::tests::shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_header_opens_the_columns(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
        let (store, shell, cx) = crate::shell::tests::open(cx, MockScenario::Showcase);
        let view = shell.read_with(cx, |s, _| s.hosts().clone());
        cx.update(|w, _| w.activate_window());
        cx.simulate_keystrokes("down");
        crate::shot::finish_frames(cx);
        let state = |cx: &mut gpui_kit::VisualTestContext| {
            let sort = store.read_with(cx, |s, _| format!("{:?}", s.hosts().sort));
            (sort, view.read_with(cx, |v, _| v.selection.clone()))
        };
        let before = state(cx);
        assert_eq!(before.1.len(), 1);
        assert!(cx.update(|w, _| w.try_find_by_label(&rokan_app::i18n::t("ui-columns")).is_none()));
        let panel = |cx: &mut gpui_kit::VisualTestContext| cx.debug_bounds("overview-columns-panel");
        let name = cx.debug_bounds("hosts-header-name").unwrap();
        let window = cx.update(|w, _| w.viewport_size());
        for close in ["escape", "outside"] {
            ui::right_press(name.center(), cx);
            crate::shot::finish_frames(cx);
            let open = panel(cx).unwrap();
            assert!((open.origin - name.center()).magnitude() <= 1., "{open:?} {name:?}");
            assert!(open.size.height > px(200.) && open.bottom() <= window.height - px(8.), "{open:?}");
            let fit = cx.update(|w, _| w.find("columns-fit").bounds());
            assert!(open.size.width > px(230.) && fit.right() <= open.right() - px(8.), "{fit:?} {open:?}");
            match close {
                "escape" => cx.simulate_keystrokes("escape"),
                _ => cx.simulate_click(point(window.width - px(4.), window.height - px(4.)), Default::default()),
            }
            crate::shot::finish_frames(cx);
            assert_eq!(panel(cx), None, "{close}");
        }
        cx.simulate_resize(size(px(960.), px(600.)));
        crate::shot::finish_frames(cx);
        let center = cx.debug_bounds("dock-center").unwrap();
        ui::right_press(point(center.right() - px(4.), name.center().y), cx);
        crate::shot::finish_frames(cx);
        let open = panel(cx).unwrap();
        assert!(open.right() <= px(952.) && open.bottom() <= px(592.) && open.top() >= px(8.), "{open:?}");
        cx.simulate_keystrokes("escape");
        cx.simulate_resize(window);
        crate::shot::finish_frames(cx);
        for _ in 0..40 {
            if cx.update(|w, _| w.find("header-name").focused()) == Some(true) {
                break;
            }
            cx.simulate_keystrokes("tab");
            crate::bridge::draw(cx);
        }
        let name = cx.debug_bounds("hosts-header-name").unwrap();
        cx.simulate_keystrokes("shift-f10");
        crate::shot::finish_frames(cx);
        let open = panel(cx).unwrap();
        assert!((open.top() - name.bottom()).abs() <= px(1.) && open.left() <= name.left(), "{open:?} {name:?}");
        cx.simulate_keystrokes("down");
        let mut stops = vec![];
        for key in ["tab"; 44].into_iter().chain(["shift-tab"; 3]) {
            cx.simulate_keystrokes(key);
            crate::bridge::draw(cx);
            let at = cx.update(|w, _| {
                let elements = w.elements().into_iter();
                elements.rev().find(|e| e.try_focused() == Ok(Some(true))).map(|e| e.bounds())
            });
            assert!(at.is_some_and(|at| open.intersects(&at)), "{key}: {at:?} is outside {open:?}");
            stops.push(format!("{at:?}"));
        }
        let first = stops[0].clone();
        assert!(stops[1..44].contains(&first) && stops[1] != first, "Tab goes around: {stops:?}");
        cx.simulate_keystrokes("escape");
        crate::shot::finish_frames(cx);
        assert_eq!(panel(cx), None);
        assert_eq!(state(cx), before);
        assert_eq!(cx.update(|w, _| w.find("header-name").focused()), Some(true));
        ui::right_press(name.center(), cx);
        crate::shot::finish_frames(cx);
        assert!(panel(cx).is_some());
        cx.dispatch_action(crate::shortcuts::OpenEditor::default());
        crate::shot::settles(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_some()));
        assert_eq!(panel(cx), None, "a sheet closes them");
        crate::shell::tests::shutdown(&store, cx);
    }
}
