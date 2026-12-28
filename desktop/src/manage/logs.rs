//! Mirrors ManageStore.syncLogs and Logs.swift. Retain raw
//! bytes for UTF-8 split across chunks and decode only affected lines. Earlier pages
//! keep their oldest edge, live output keeps its newest edge.
use super::*;
use common::{ManageSearch, ManageToolbar};
use gpui_kit::{ScrollStrategy, SharedString, UniformListScrollHandle};
use std::collections::{BTreeMap, VecDeque};
use ui::{
    date_time::DateTimeField,
    output_view::{self, OutputView},
};
const QUERY: &str = "ui-manage-keyword";
const SEARCH: &str = "ui-manage-search-file";
const FILTER: &str = "ui-manage-filter-file";
struct Entry {
    time: SharedString,
    level: SharedString,
    origin: SharedString,
    message: SharedString,
    priority: u8,
}
impl From<JournalEntry> for Entry {
    fn from(e: JournalEntry) -> Self {
        Self {
            time: journal_time(&e, false).into(),
            level: journal_level(&e).into(),
            origin: journal_origin(&e).into(),
            message: e.message.into(),
            priority: e.priority.unwrap_or(7),
        }
    }
}
struct Line {
    len: usize,
    text: SharedString,
}
impl Line {
    fn new(bytes: &[u8]) -> Self {
        Self {
            len: bytes.len(),
            text: String::from_utf8_lossy(bytes).into_owned().into(),
        }
    }
}
#[derive(Default)]
struct FileBuffer {
    bytes: Vec<u8>,
    lines: VecDeque<Line>,
    scroll: UniformListScrollHandle,
}
impl FileBuffer {
    fn truncate(&mut self, len: usize) {
        while self.bytes.len() > len {
            let line = self.lines.pop_back().unwrap();
            let start = self.bytes.len() - line.len;
            if start <= len {
                self.bytes.truncate(len);
                self.lines.push_back(Line::new(&self.bytes[start..]));
            } else {
                self.bytes.truncate(start - 1);
            }
        }
    }
    fn apply(&mut self, mut skip: usize, prefix: &[u8], delta: &[u8]) {
        self.bytes.drain(..skip);
        if self.bytes.is_empty() {
            self.lines.clear()
        }
        while skip > 0
            && let Some(first) = self.lines.front_mut()
        {
            if skip <= first.len {
                *first = Line::new(&self.bytes[..first.len - skip]);
                break;
            }
            skip -= first.len + 1;
            self.lines.pop_front();
        }
        if !prefix.is_empty() {
            let n = self.lines.len();
            let len = self.lines.pop_front().map_or(0, |l| l.len);
            self.bytes.splice(..0, prefix.iter().copied());
            let mut start = prefix.len();
            let mut end = start + len;
            while let Some(i) = prefix[..start].iter().rposition(|b| *b == b'\n') {
                self.lines.push_front(Line::new(&self.bytes[i + 1..end]));
                start = i;
                end = i;
            }
            self.lines.push_front(Line::new(&self.bytes[..end]));
            output_view::shift(&self.scroll, (self.lines.len() - n) as f32);
        }
        if !delta.is_empty() {
            let first = self.bytes.len() - self.lines.pop_back().map_or(0, |l| l.len);
            self.bytes.extend_from_slice(delta);
            let mut start = first;
            let offset = self.bytes.len() - delta.len();
            for (i, b) in delta.iter().enumerate() {
                if *b == b'\n' {
                    self.lines.push_back(Line::new(&self.bytes[start..offset + i]));
                    start = offset + i + 1;
                }
            }
            self.lines.push_back(Line::new(&self.bytes[start..]));
            self.scroll.scroll_to_item(self.lines.len() - 1, ScrollStrategy::Bottom)
        }
    }
}
fn output(model: &ManageModel, mut from: u64, to: u64, version: u64) -> Option<Vec<u8>> {
    let mut data = Vec::with_capacity((to - from) as usize);
    while from < to {
        let block = model.text_block(OutputSource::File, from, (to - from).min(256 << 10) as u32);
        if block.version != version || block.next <= from {
            return None;
        }
        from = block.next;
        data.extend(block.bytes)
    }
    Some(data)
}
fn matches(lines: Vec<String>, q: &str) -> OutputView {
    let mut out = OutputView::new(lines.len());
    out.keyword(q);
    for line in lines {
        out.append(line, false)
    }
    out
}
struct FileLabel {
    name: SharedString,
    size: SharedString,
    modified: SharedString,
}
#[derive(Default)]
pub struct State {
    pane: LogPane,
    files: Vec<LogFile>,
    labels: Vec<FileLabel>,
    groups: Vec<(String, Vec<usize>)>,
    collapsed: Vec<String>,
    filename: String,
    list_scroll: UniformListScrollHandle,
    selected: Option<usize>,
    file: FileBuffer,
    journal: VecDeque<Entry>,
    scroll: UniformListScrollHandle,
    results: Option<OutputView>,
    current: usize,
    keyword: String,
    earlier: bool,
    input: Option<ManageSearch>,
    filter: Option<ManageSearch>,
    dates: Option<[Entity<DateTimeField>; 2]>,
}
impl State {
    pub(super) fn toolbar(root: &Entity<Store>, _: &mut Window, cx: &mut App) -> ManageToolbar {
        let root = root.read(cx);
        let theme = root.theme();
        let store = &root.features.manage;
        let m = store.read(cx);
        let file = m.snapshot.files_mode;
        let filters = (m.snapshot.system != ManageSystem::Mac).then(|| {
            let mut tabs = base::Tabs::new("log-mode").flex().flex_none().gap(px(theme.metrics.spacing[3]));
            for (mode, id, key) in [(false, "manage-journal", "ui-manage-journal"), (true, "manage-files", "ui-manage-log-files")] {
                let owner = store.clone();
                let tab = ui::panel_tab(id, ui::Choice::new(t(key)), file == mode, theme)
                    .on_click(move |_, _, cx| owner.update(cx, |m, cx| m.set_files_mode(mode, cx)));
                tabs = if mode {
                    tabs.child(tab)
                } else {
                    tabs.child(ui::tooltip("journal-tip", t("ui-tip-journal"), tab, theme))
                }
            }
            tabs.into_any_element()
        });
        let actions = if file {
            m.logs
                .filter
                .as_ref()
                .map(|f| f.view(theme).debug_selector(|| FILTER.into()).into_any_element())
        } else {
            Some(save(store, theme, m.logs.journal.is_empty()).into_any_element())
        };
        ManageToolbar { filters, actions }
    }
    pub(super) fn clear(&mut self) {
        *self = Self::default()
    }
    fn group(&mut self) {
        let mut groups = BTreeMap::<String, Vec<usize>>::new();
        for i in log_files_view(&self.files, &self.filename) {
            groups.entry(log_file_group(&self.files[i as usize])).or_default().push(i as usize)
        }
        self.groups = groups.into_iter().collect()
    }
    pub(super) fn sync(&mut self, model: &ManageModel, _: &ManageSnapshot, n: &ManageSnapshot, _: &mut Context<ManageStore>) -> bool {
        if n.section != ManageSection::Logs {
            return false;
        }
        for _ in 0..2 {
            let p = model.log_state();
            if p == self.pane {
                return false;
            }
            if self.receive(model, p).is_some() {
                return true;
            }
        }
        false
    }
    fn receive(&mut self, model: &ManageModel, p: LogPane) -> Option<()> {
        let old = &self.pane;
        let reset = p.journal_revision != old.journal_revision;
        let prepend = reset && self.earlier && !p.files_mode && p.prepended > 0;
        let dropped = if reset && !prepend {
            self.journal.len()
        } else {
            self.journal.len().min(p.journal_first.saturating_sub(old.journal_first) as usize)
        };
        let kept = self.journal.len() - dropped;
        let mut entries = vec![];
        let count = p.journal_count as usize;
        let mut offset = if prepend { 0 } else { kept };
        let end = if prepend { p.prepended as usize } else { count };
        while offset < end {
            let block = model.journal_rows(offset as u32, (end - offset).min(200) as u32);
            if block.version != p.version || block.entries.is_empty() {
                return None;
            }
            offset += block.entries.len();
            entries.extend(block.entries.into_iter().map(Entry::from));
        }
        let new_results = old.matches_version != p.matches_version;
        let mut lines = vec![];
        if new_results && let Some(count) = p.match_count {
            while lines.len() < count as usize {
                let block = model.match_rows(lines.len() as u32, 200);
                if block.version != p.version || block.lines.is_empty() {
                    return None;
                }
                lines.extend(block.lines)
            }
        }
        let prepending = self.earlier && p.files_mode && p.prepended > 0 && p.first < old.first;
        let replace = p.file_revision != old.file_revision && !prepending;
        let last = p.first + p.loaded_bytes;
        let start = if replace { p.first } else { old.first.max(p.first).min(last) };
        let skip = if replace {
            self.file.bytes.len()
        } else {
            self.file.bytes.len().min(p.first.saturating_sub(old.first) as usize)
        };
        let prefix = output(model, p.first, start, p.version)?;
        let delta = output(model, (start + (self.file.bytes.len() - skip) as u64).min(last), last, p.version)?;
        let files_changed = old.files_version != p.files_version;
        let path_changed = old.path != p.path;
        if files_changed {
            let files = model.log_files();
            if model.log_state().version != p.version {
                return None;
            }
            self.files = files;
            let now = jiff::Timestamp::now().as_second();
            self.labels = self
                .files
                .iter()
                .map(|f| FileLabel {
                    name: f.path.rsplit('/').next().unwrap().to_owned().into(),
                    size: rokan_app::format::file_bytes(f.size).into(),
                    modified: log_file_modified(f, now).into(),
                })
                .collect();
            self.group()
        }
        if files_changed || path_changed {
            self.selected = self.files.iter().position(|f| Some(&f.path) == p.path.as_ref());
        }
        if path_changed {
            self.keyword.clear();
            self.input = None
        }
        if new_results {
            self.results = p.match_count.map(|_| matches(lines, &self.keyword));
            self.current = 0
        }
        self.journal.drain(..dropped);
        if prepend {
            output_view::shift(&self.scroll, entries.len() as f32);
            for e in entries.into_iter().rev() {
                self.journal.push_front(e)
            }
            self.journal.truncate(count);
        } else if !entries.is_empty() {
            self.journal.extend(entries);
            self.scroll.scroll_to_item(self.journal.len() - 1, ScrollStrategy::Bottom)
        }
        if !prefix.is_empty() {
            self.file.truncate(p.loaded_bytes as usize - prefix.len())
        }
        self.file.apply(skip, &prefix, &delta);
        self.earlier = false;
        self.pane = p;
        Some(())
    }
}

fn message(p: &LogPane, listed: bool) -> Option<String> {
    if !listed {
        Some(t("ui-site-log-unlisted"))
    } else {
        p.binary_message.as_ref().map(|_| t("ui-manage-binary-log"))
    }
}
fn bounds(start: Option<i64>, end: Option<i64>) -> Option<(u64, u64)> {
    let (a, b) = (u64::try_from(start?).ok()?, u64::try_from(end?).ok()?);
    (a <= b).then_some((a, b))
}
fn filter(m: &mut ManageStore, text: String, cx: &mut Context<ManageStore>) {
    m.logs.filename = text;
    m.logs.group();
    cx.notify()
}
fn search(m: &mut ManageStore, text: String, cx: &mut Context<ManageStore>) {
    m.logs.keyword = text.clone();
    m.model.search_file(text);
    m.sync(m.model.state(), cx)
}
fn keyword(m: &mut ManageStore, text: String, cx: &mut Context<ManageStore>) {
    let mut filter = m.logs.pane.filter.clone();
    filter.keyword = (!text.is_empty()).then_some(text);
    query(m, m.logs.pane.interval, filter, cx)
}
fn range(s: &State, cx: &App) -> Option<(u64, u64)> {
    let [a, b] = s.dates.as_ref()?;
    bounds(a.read(cx).value(cx), b.read(cx).value(cx))
}
fn query(m: &mut ManageStore, interval: JournalInterval, mut filter: JournalFilter, cx: &mut Context<ManageStore>) {
    if !m.visible || m.section() != ManageSection::Logs || m.snapshot.files_mode {
        return;
    }
    if interval == JournalInterval::Custom {
        let Some((a, b)) = range(&m.logs, cx) else {
            cx.notify();
            return;
        };
        filter.since = Some(a);
        filter.until = Some(b)
    } else if range(&m.logs, cx).is_none() {
        m.logs.dates = None // Days that make no range would keep the custom interval from being chosen again.
    }
    if interval == m.logs.pane.interval && filter == m.logs.pane.filter {
        return;
    }
    m.logs.earlier = false;
    m.model.set_journal_filter(interval, filter);
    m.model.query_journal(false);
    m.sync(m.model.state(), cx);
}
pub(super) fn inputs(root: &Entity<Store>, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) {
    let m = store.read(cx);
    let file = m.snapshot.files_mode;
    if m.logs.input.is_none() {
        let value = if file { None } else { m.logs.pane.filter.keyword.clone() };
        let input = if file {
            ManageSearch::new(SEARCH, store, w, cx, search)
        } else {
            ManageSearch::new(QUERY, store, w, cx, keyword)
        };
        if let Some(q) = value {
            ui::fill_input(&input.0, q, w, cx)
        }
        store.update(cx, |m, cx| {
            if file {
                cx.subscribe(&input.0, |m, _, event: &base::input::InputEvent, cx| {
                    if matches!(event, base::input::InputEvent::Change) {
                        m.model.invalidate_search();
                        m.sync(m.model.state(), cx)
                    }
                })
                .detach()
            }
            m.logs.input = Some(input)
        })
    }
    if file && store.read(cx).logs.filter.is_none() {
        let field = ManageSearch::new(FILTER, store, w, cx, filter);
        store.update(cx, |m, _| m.logs.filter = Some(field))
    }
    if !file && store.read(cx).logs.dates.is_none() {
        let m = store.read(cx);
        let now = m.now();
        let p = &m.logs.pane;
        let (start, end) = if p.interval == JournalInterval::Custom {
            (p.filter.since.unwrap_or_default() as i64, p.filter.until.unwrap_or_default() as i64)
        } else {
            (now - 3600, now)
        };
        let dates = [("ui-manage-since", start), ("ui-manage-until", end)].map(|(key, time)| DateTimeField::new(root.clone(), t(key), time, w, cx));
        store.update(cx, |m, cx| {
            for field in &dates {
                cx.observe(field, |m, _, cx| {
                    if m.logs.pane.interval == JournalInterval::Custom {
                        let mut filter = m.logs.pane.filter.clone();
                        // A word typed while the days made no range has not been asked for yet.
                        let word = m.logs.input.as_ref().map(|input| ui::input_value(&input.0, cx).to_string());
                        filter.keyword = word.filter(|word| !word.is_empty());
                        query(m, JournalInterval::Custom, filter, cx)
                    }
                })
                .detach()
            }
            m.logs.dates = Some(dates)
        })
    }
}
fn follow(store: &Entity<ManageStore>, theme: &Theme, cx: &App) -> impl IntoElement + use<> {
    let owner = store.clone();
    let m = store.read(cx);
    let on = m.snapshot.following;
    ui::button(
        t(if on { "ui-manage-end-follow" } else { "ui-manage-follow" }),
        ui::ButtonKind::Secondary,
        ui::ControlSize::Compact,
    )
    .id("manage-follow")
    .on(on)
    .on_click(move |_, _, cx| {
        owner.update(cx, |m, cx| {
            if !m.visible {
                return;
            }
            if !on && m.snapshot.files_mode {
                m.cancel(SEARCH);
                m.searches.remove(SEARCH);
                m.logs.keyword.clear();
                m.logs.input = None;
                m.model.invalidate_search()
            }
            m.model.set_following(!on);
            m.sync(m.model.state(), cx);
            cx.notify()
        })
    })
    .build(theme)
}
fn save(store: &Entity<ManageStore>, theme: &Theme, disabled: bool) -> ui::IconFace {
    let owner = store.clone();
    ui::icon_button(t("ui-save"), Glyph::DownloadSimple, ui::IconButtonSize::Toolbar)
        .id("logs-save")
        .look(ui::IconLook::Bare)
        .disabled(disabled)
        .on_click(move |_, _, cx| {
            let m = owner.read(cx);
            let s = &m.logs;
            let text = if !s.pane.files_mode {
                use std::fmt::Write;
                let mut text = String::new();
                for e in &s.journal {
                    if !text.is_empty() {
                        text.push('\n')
                    }
                    let _ = write!(text, "{} {} {} {}", e.time, e.level, e.origin, e.message);
                }
                text
            } else if let Some(matches) = &s.results {
                matches.text()
            } else {
                String::from_utf8_lossy(&s.file.bytes).into_owned()
            };
            let generation = m.generation;
            let store = owner.clone();
            let picker = cx.prompt_for_new_path(std::path::Path::new(""), Some("rokan.log"));
            cx.spawn(async move |cx| {
                let result = picker.await;
                if !store.read_with(cx, |m, _| m.generation == generation) {
                    return;
                }
                let error = match result {
                    Ok(Ok(Some(path))) => {
                        cx.background_executor()
                            .spawn(async move { std::fs::write(path, text).err().map(|e| e.to_string()) })
                            .await
                    }
                    Ok(Ok(None)) => None,
                    Ok(Err(e)) => Some(e.to_string()),
                    Err(e) => Some(e.to_string()),
                };
                if let Some(detail) = error {
                    store.update(cx, |m, cx| {
                        if m.generation == generation {
                            m.local_issue = Some(ManageIssue {
                                message: t("error-io"),
                                action: t("ui-save"),
                                detail: Some(detail),
                            });
                            cx.notify()
                        }
                    })
                }
            })
            .detach()
        })
        .build(theme)
}

fn filters(root: &Entity<Store>, store: &Entity<ManageStore>, theme: &Theme, cx: &App) -> Div {
    use JournalInterval::*;
    let m = store.read(cx);
    let s = &m.logs;
    let p = &s.pane;
    let dim = &theme.metrics;
    let owner = store.clone();
    let label = p.filter.unit.clone().unwrap_or_else(|| t("ui-manage-all-services"));
    let trigger = |id: &'static str, label: String| {
        ui::control(id, label.clone(), theme)
            .max_w(px(dim.dock_min))
            .h(px(dim.h28))
            .gap(px(dim.spacing[0]))
            .font_weight(gpui_kit::FontWeight::NORMAL)
            .text_size(px(dim.body))
            .text_color(theme.color(TextSecondary))
            .child(div().truncate().child(label))
            .child(icon(Glyph::CaretDown, px(dim.icon_small), theme.color(TextSecondary)).flex_none())
    };
    let service = trigger("journal-service", label);
    let services = m.services.rows.clone();
    let selected = (p.filter.scope, p.filter.unit.clone());
    let menu = ui::deferred_menu("journal-services", service, 0, root.clone(), cx, move || {
        std::iter::once(None)
            .chain(services.iter().map(Some))
            .map(|row| {
                let (scope, unit) = row.map_or((ManageScope::System, None), |r| (r.scope, Some(r.unit.clone())));
                let mut label = unit.clone().unwrap_or_else(|| t("ui-manage-all-services"));
                if scope == ManageScope::User {
                    label.push_str(" · ");
                    label.push_str(&t("ui-manage-user-services"))
                }
                let owner = owner.clone();
                let checked = selected.1 == unit && (unit.is_none() || selected.0 == scope);
                ui::MenuItem::choice(label, checked, move |_, cx| {
                    owner.update(cx, |m, cx| {
                        let mut f = m.logs.pane.filter.clone();
                        f.unit = unit.clone();
                        f.scope = scope;
                        query(m, m.logs.pane.interval, f, cx)
                    })
                })
            })
            .collect()
    });
    let levels = journal_levels();
    let current = p.filter.priority;
    let label = current
        .and_then(|i| levels.get(i as usize).cloned())
        .unwrap_or_else(|| t("ui-manage-all-levels"));
    let owner = store.clone();
    let priority = ui::deferred_menu(
        "journal-levels",
        trigger("journal-level", label),
        current.map_or(0, |v| v as usize + 1),
        root.clone(),
        cx,
        move || {
            std::iter::once(t("ui-manage-all-levels"))
                .chain(levels)
                .enumerate()
                .map(|(i, label)| {
                    let level = i.checked_sub(1).map(|v| v as u8);
                    let owner = owner.clone();
                    ui::MenuItem::choice(label, current == level, move |_, cx| {
                        owner.update(cx, |m, cx| {
                            let mut f = m.logs.pane.filter.clone();
                            f.priority = level;
                            query(m, m.logs.pane.interval, f, cx)
                        })
                    })
                })
                .collect()
        },
    );
    let owner = store.clone();
    let times = ui::seg_control(
        "journal-interval",
        ["ui-manage-quarter-hour", "ui-manage-hour", "ui-manage-today", "ui-manage-custom"]
            .into_iter()
            .map(|k| ui::Choice::new(t(k)))
            .collect(),
        p.interval as usize,
        ui::ControlSize::Compact,
        theme,
        move |i, _, cx| owner.update(cx, |m, cx| query(m, [QuarterHour, Hour, Today, Custom][*i], m.logs.pane.filter.clone(), cx)),
    );
    let bar = ui::panel_header(theme)
        .child(menu)
        .child(priority)
        .child(times)
        .child(div().flex_1())
        .children(s.input.as_ref().map(|input| input.view(theme).min_w_0()))
        .child(follow(store, theme, cx));
    div().flex().flex_col().child(bar).when(p.interval == Custom, |e| {
        let mut dates = ui::panel_header(theme).when(range(s, cx).is_none(), |d| d.text_color(theme.color(TextAlert)));
        if let Some([start, end]) = &s.dates {
            dates = dates
                .child(t("ui-manage-since"))
                .child(DateTimeField::view(start, theme, cx))
                .child(t("ui-manage-until"))
                .child(DateTimeField::view(end, theme, cx))
        }
        e.child(dates)
    })
}

fn earlier(m: &mut ManageStore, cx: &mut Context<ManageStore>) {
    if m.logs.earlier || m.snapshot.following {
        return;
    }
    m.logs.earlier = true;
    let work = if m.snapshot.files_mode {
        m.model.read_file(m.logs.pane.path.clone().unwrap(), true)
    } else {
        m.model.query_journal(true)
    };
    let ticket = m.generation;
    cx.notify();
    cx.spawn(async move |weak, cx| {
        work.wait().await;
        let _ = weak.update(cx, |m, cx| {
            if m.generation == ticket {
                m.sync(m.model.state(), cx);
                if m.logs.earlier {
                    m.logs.earlier = false;
                    cx.notify()
                }
            }
        });
    })
    .detach()
}
fn console(root: &Entity<Store>, store: &Entity<ManageStore>, theme: &Theme, cx: &App) -> Div {
    let m = store.read(cx);
    let s = &m.logs;
    let file = s.pane.files_mode;
    let count = if file { s.file.lines.len() } else { s.journal.len() };
    let owner = store.clone();
    let dim = &theme.metrics;
    let mut body = div().flex_1().min_h_0().flex().flex_col().px(px(dim.spacing[2]));
    if s.pane.earlier && !m.snapshot.following && s.results.is_none() {
        let info = if file {
            tf(
                "ui-manage-file-loaded",
                &[("size", Arg::Str(rokan_app::format::bytes(s.file.bytes.len() as u64)))],
            )
        } else {
            tf("ui-manage-journal-loaded", &[("count", Arg::Str(count.to_string()))])
        };
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(dim.spacing[1]))
                .text_color(theme.color(TextTertiary))
                .text_size(px(dim.caption))
                .child(info)
                .child(
                    ui::button(t("ui-manage-earlier"), ui::ButtonKind::Text, ui::ControlSize::Compact)
                        .disabled(s.earlier)
                        .on_click(move |_, _, cx| owner.update(cx, earlier))
                        .build(theme),
                ),
        )
    }
    if (count == 0 && s.results.is_none()) || file && s.pane.match_count == Some(0) {
        return body.child(
            div()
                .debug_selector(|| "manage-logs-empty".into())
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(t(if file { "ui-search-empty" } else { "ui-manage-journal-empty" })),
        );
    }
    if file && let Some(results) = &s.results {
        return body.child(results.selected_view("log-matches", Some(s.current), theme));
    }
    let (owner, root) = (store.clone(), root.clone());
    let scroll = if file { &s.file.scroll } else { &s.scroll };
    body.child(
        div()
            .flex_1()
            .min_h_0()
            .font_family(theme.terminal_family.clone())
            .text_size(px(dim.caption))
            .child(output_view::rows("log-lines", count, scroll, m.snapshot.following, move |visible, _, cx| {
                let s = &owner.read(cx).logs;
                let theme = root.read(cx).theme();
                let dim = &theme.metrics;
                visible
                    .map(|i| {
                        let mut line = div()
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .gap(px(dim.spacing[1]))
                            .h(px(dim.h20))
                            .text_color(theme.color(TextTertiary));
                        let message = if file {
                            s.file.lines[i].text.clone()
                        } else {
                            let entry = &s.journal[i];
                            let ink = match entry.priority {
                                0..=3 => TextAlert,
                                4 => StatusWarn,
                                _ => TextTertiary,
                            };
                            line = line
                                .child(div().flex_none().child(entry.time.clone()))
                                .child(div().flex_none().w(px(dim.h32 * 2.)).text_color(theme.color(ink)).child(entry.level.clone()))
                                .child(div().flex_none().w(px(dim.h44 * 4.)).truncate().child(entry.origin.clone()));
                            entry.message.clone()
                        };
                        line.child(ui::clipped(("log-message", i), message, theme).text_color(theme.color(Text)).min_w_0().flex_1())
                    })
                    .collect()
            })),
    )
}
fn files(root: &Entity<Store>, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Div {
    let motion = root.read(cx).theme().motion;
    let mut groups = common::Groups::default();
    for g in 0..store.read(cx).logs.groups.len() {
        let s = &store.read(cx).logs;
        let (name, items) = &s.groups[g];
        let open = !s.collapsed.contains(name);
        let key = gpui_kit::ElementId::from(name.clone());
        groups.add(g, key.clone(), items.len(), ui::motion::expansion((key, "expand"), open, motion, w, cx))
    }
    let theme = root.read(cx).theme();
    let dim = &theme.metrics;
    let s = &store.read(cx).logs;
    let (owner, root) = (store.clone(), root.clone());
    div()
        .w(px(dim.dock_min * 2.))
        .flex()
        .flex_col()
        .border_r(px(dim.separator))
        .border_color(theme.color(Separator))
        .child(
            ui::panel_header(theme)
                .text_color(theme.color(TextTertiary))
                .child(t("ui-manage-name"))
                .child(div().flex_1())
                .child(t("ui-manage-size"))
                .child(t("ui-manage-modified")),
        )
        .child(groups.table(
            "files-list",
            &s.list_scroll,
            None,
            move |g, i, cx| {
                let theme = root.read(cx).theme();
                let dim = &theme.metrics;
                let s = &owner.read(cx).logs;
                let (name, ids) = &s.groups[g];
                let owner = owner.clone();
                let Some(i) = i else {
                    let name = name.clone();
                    let open = !s.collapsed.contains(&name);
                    return common::header(name.clone(), Some(ids.len()), open, theme, move |_, _, cx| {
                        owner.update(cx, |m, cx| {
                            if open {
                                m.logs.collapsed.push(name.clone())
                            } else {
                                m.logs.collapsed.retain(|n| n != &name)
                            }
                            cx.notify()
                        })
                    });
                };
                let id = ids[i];
                let (f, l) = (&s.files[id], &s.labels[id]);
                let selected = s.selected == Some(id);
                let path = f.path.clone();
                let line = ui::control("log-file", path.clone(), theme)
                    .selected(selected)
                    .disabled(f.compressed)
                    .w_full()
                    .h(px(dim.h32))
                    .px(px(dim.spacing[2]))
                    .gap(px(dim.spacing[1]));
                let line = ui::selectable(line, selected, ui::RowKind::Table, theme)
                    .child(icon(
                        if f.readable { Glyph::TextAlignLeft } else { Glyph::Lock },
                        px(dim.icon),
                        theme.color(Icon),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme.terminal_family.clone())
                            .child(l.name.clone()),
                    )
                    .when(f.compressed, |d| d.child(ui::mark(t("ui-manage-compressed"), theme)))
                    .when(!f.readable, |d| d.child(ui::mark(t("ui-manage-no-read"), theme)))
                    .child(l.size.clone())
                    .child(div().text_color(theme.color(TextTertiary)).child(l.modified.clone()))
                    .on_click(move |_, _, cx| {
                        owner.update(cx, |m, cx| {
                            m.cancel(SEARCH);
                            m.searches.remove(SEARCH);
                            m.logs.earlier = false;
                            m.model.read_file(path.clone(), false);
                            m.sync(m.model.state(), cx)
                        })
                    });
                div().child(
                    ui::tooltip(
                        f.path.clone(),
                        if f.compressed { t("ui-manage-compressed-hint") } else { f.path.clone() },
                        line,
                        theme,
                    )
                    .w_full(),
                )
            },
            |_, _, _| None,
        ))
}
fn file_content(root: &Entity<Store>, store: &Entity<ManageStore>, theme: &Theme, cx: &App) -> Div {
    let m = store.read(cx);
    let s = &m.logs;
    let body = div().flex().flex_col().flex_1().min_w_0();
    let Some(path) = &s.pane.path else { return body.child(t("ui-search-empty")) };
    let note = message(&s.pane, s.selected.is_some());
    let mut bar = ui::panel_header(theme)
        .h(px(theme.metrics.h44))
        .child(
            ui::tooltip(
                "file-path",
                path.clone(),
                div()
                    .truncate()
                    .text_ellipsis_middle()
                    .font_family(theme.terminal_family.clone())
                    .child(format!("/var/log/{path}")),
                theme,
            )
            .min_w_0()
            .flex_1(),
        )
        .when_some(s.selected, |d, i| {
            d.child(
                div()
                    .truncate()
                    .text_size(px(theme.metrics.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(s.labels[i].size.clone())
                    .child(" · ")
                    .child(s.labels[i].modified.clone()),
            )
        });
    if note.is_none() {
        bar = bar.children(s.input.as_ref().map(|i| i.view(theme)));
        if let Some(n) = s.pane.match_count.filter(|n| *n > 0) {
            bar = bar.child(format!("{} / {n}", s.current + 1));
            for (key, icon) in [("ui-manage-previous", Glyph::CaretUp), ("ui-manage-next-match", Glyph::CaretDown)] {
                let owner = store.clone();
                bar = bar.child(
                    ui::icon_button(t(key), icon, ui::IconButtonSize::Inline)
                        .id(key)
                        .look(ui::IconLook::Bare)
                        .on_click(move |_, _, cx| {
                            owner.update(cx, |m, cx| {
                                let s = &mut m.logs;
                                if let Some(results) = &s.results {
                                    let n = n as usize;
                                    s.current = (s.current + if icon == Glyph::CaretUp { n - 1 } else { 1 }) % n;
                                    results.scroll.scroll_to_item(s.current, ScrollStrategy::Center);
                                    cx.notify()
                                }
                            })
                        })
                        .build(theme),
                )
            }
        }
    }
    if note.is_none() || m.snapshot.following {
        bar = bar.child(follow(store, theme, cx))
    }
    let body = body.child(bar.child(save(store, theme, note.is_some() || s.file.bytes.is_empty())));
    if let Some(note) = note {
        body.child(div().flex().flex_1().justify_center().items_center().child(note))
    } else {
        body.child(console(root, store, theme, cx))
    }
}
pub(super) fn page(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> AnyElement {
    let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
    let file = store.read(cx).snapshot.files_mode;
    let list = file.then(|| files(&root, store, w, cx));
    let theme = root.read(cx).theme();
    let mut body = div()
        .flex()
        .flex_col()
        .size_full()
        .text_size(px(theme.metrics.body))
        .text_color(theme.color(Text));
    if let Some(list) = list {
        body = body.child(div().flex().flex_1().min_h_0().child(list).child(file_content(&root, store, theme, cx)))
    } else {
        body = body.child(filters(&root, store, theme, cx)).child(console(&root, store, theme, cx))
    }
    body.into_any_element()
}
pub(super) fn shot(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    shot::section(page, shell, w, cx, |m, _, _| !m.logs.journal.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bridge::draw, manage::tests::Scene, shell::tests::shutdown};
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
    fn journal(cx: &mut TestAppContext) -> (Scene, &mut VisualTestContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Logs);
        s.store.update(cx, |m, cx| {
            m.model.set_sample_time(Some(1_795_932_120));
            m.refresh(false, cx);
        });
        s.wait(cx, |m| !m.logs.journal.is_empty());
        (s, cx)
    }
    #[gpui_kit::test]
    fn save_exports_visible_logs(cx: &mut TestAppContext) {
        let (s, cx) = journal(cx);
        let dir = std::env::temp_dir().join(format!("rokan-log-save-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        for index in 0..3 {
            let expected = match index {
                0 => s.store.read_with(cx, |m, _| {
                    m.logs
                        .journal
                        .iter()
                        .map(|e| format!("{} {} {} {}", e.time, e.level, e.origin, e.message))
                        .collect::<Vec<_>>()
                        .join("\n")
                }),
                1 => {
                    s.store.update(cx, |m, cx| m.set_files_mode(true, cx));
                    s.wait(cx, |m| !m.logs.file.bytes.is_empty() && m.model.settled());
                    s.store.read_with(cx, |m, _| String::from_utf8(m.logs.file.bytes.clone()).unwrap())
                }
                _ => {
                    s.store.update(cx, |m, cx| search(m, "upstream".into(), cx));
                    s.wait(cx, |m| m.logs.pane.match_count == Some(2));
                    s.store.read_with(cx, |m, _| m.logs.results.as_ref().unwrap().text())
                }
            };
            draw(cx);
            let file = dir.join(format!("{index}.log"));
            cx.update(|w, cx| w.click("logs-save", cx));
            assert!(cx.did_prompt_for_new_path());
            cx.simulate_new_path_selection(|_| Some(file.clone()));
            s.wait(cx, |_| std::fs::read_to_string(&file).is_ok_and(|v| v == expected));
            std::fs::remove_file(file).unwrap();
        }
        cx.update(|w, cx| w.click("logs-save", cx));
        cx.simulate_new_path_selection(|_| None);
        draw(cx);
        assert!(s.store.read_with(cx, |m, _| m.issue().is_none()));
        cx.update(|w, cx| w.click("logs-save", cx));
        cx.simulate_new_path_selection(|_| Some(dir.clone()));
        s.wait(cx, |m| m.issue().is_some_and(|e| e.action == t("ui-save") && e.detail.is_some()));
        std::fs::remove_dir(dir).unwrap();
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn log_blocks_reach_the_store_and_clear_on_unmount(cx: &mut TestAppContext) {
        let (s, cx) = journal(cx);
        let count = s.store.read_with(cx, |m, _| m.logs.journal.len());
        s.core.manage().set_following(true);
        s.wait(cx, |m| {
            m.logs.journal.len() > count && m.logs.journal.back().unwrap().message.as_ref() == "Connection restored"
        });
        s.store.update(cx, |m, cx| m.set_files_mode(true, cx));
        s.wait(cx, |m| !m.logs.file.bytes.is_empty());
        let initial = s.store.update(cx, |m, cx| {
            search(m, "upstream".into(), cx);
            m.logs.file.bytes.clone()
        });
        s.wait(cx, |m| m.logs.pane.match_count == Some(2));
        s.core.manage().set_following(true);
        s.wait(cx, |m| m.logs.file.bytes.len() > initial.len());
        s.store.read_with(cx, |m, _| {
            assert_eq!(
                m.logs.file.bytes,
                [initial, b"2026/11/29 14:02:01 [info] connection recovered\n".to_vec()].concat()
            )
        });
        s.show(AppPage::Overview, cx);
        s.wait(cx, |m| {
            m.logs.files.is_empty() && m.logs.journal.is_empty() && m.logs.file.bytes.is_empty() && !m.snapshot.following && m.cron.pane.list.is_none()
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn binary_log_message_follows_language_without_reloading(cx: &mut TestAppContext) {
        use rokan_app::i18n::{LanguageChoice, set_language};
        if crate::shot::check_output(&[]) {
            return;
        }
        let (s, cx) = Scene::open(cx, rokan_app::backend::mock::MockScenario::Management);
        cx.update(|w, cx| shot::setup(ShotPage::ManageMac, &s.shell, w, cx));
        s.wait(cx, |m| m.snapshot.status == ManageStatus::NotInstalled);
        let id = s.store.read_with(cx, |m, _| m.snapshot.connection.clone());
        futures::executor::block_on(s.core.monitor().install_agent(id)).unwrap();
        s.wait(cx, |m| m.snapshot.status == ManageStatus::Available);
        s.store.update(cx, |m, cx| m.set_section(ManageSection::Logs, cx));
        s.wait(cx, |m| m.logs.files.iter().any(|f| f.path.ends_with(".asl")));
        s.store.update(cx, |m, _| {
            let file = m.logs.files.iter().find(|f| f.path.ends_with(".asl")).unwrap();
            m.model.read_file(file.path.clone(), false);
        });
        s.wait(cx, |m| m.logs.pane.binary_message.is_some());
        for (tag, want) in [
            ("en", "This file is binary and cannot be displayed."),
            ("zh-Hans", "此文件为二进制格式，无法显示。"),
        ] {
            set_language(&LanguageChoice::Tag { tag: tag.into() }, "");
            s.store.read_with(cx, |m, _| assert_eq!(message(&m.logs.pane, true).as_deref(), Some(want)));
        }
        s.core.manage().read_file("system.log".into(), false);
        s.wait(cx, |m| m.logs.pane.binary_message.is_none());
        shutdown(&s.root, cx)
    }
    #[test]
    fn file_blocks_join_partial_utf8_before_and_after() {
        let mut file = FileBuffer::default();
        let text = "首行\n日志\n尾行".as_bytes();
        file.apply(0, b"", &text[2..9]);
        file.apply(0, &text[..2], &text[9..]);
        assert_eq!(file.lines.iter().map(|l| l.text.as_ref()).collect::<Vec<_>>(), ["首行", "日志", "尾行"]);
        file.truncate(7);
        assert_eq!(file.lines.len(), 2);
        assert_eq!(file.lines.back().unwrap().text.as_ref(), "");
    }
    #[test]
    fn matching_log_lines_highlight_each_literal_occurrence() {
        let output = matches(vec!["日志 [a] a [a]".into()], "[a]");
        assert_eq!(output.highlights(0), [7..10, 13..16]);
    }
    #[gpui_kit::test]
    fn earlier_keeps_scroll_anchor(cx: &mut TestAppContext) {
        let (s, cx) = journal(cx);
        let mut f = FileBuffer::default();
        f.apply(0, b"", &b"line\n".repeat(1000));
        s.store.update(cx, |m, cx| {
            m.logs.file = f;
            m.logs.pane.files_mode = true;
            m.logs.pane.path = Some("test.log".into());

            cx.notify()
        });
        draw(cx);
        s.store.update(cx, |m, _| {
            let scroll = m.logs.file.scroll.0.borrow().base_handle.clone();
            let row = scroll.bounds_for_item(0).unwrap().size.height;
            let before = scroll.offset().y;
            m.logs.file.apply(0, b"old\nolder\n", b"");
            assert_eq!(m.logs.file.lines[2].text.as_ref(), "line");
            assert_eq!(scroll.offset().y, before - row * 2.);
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn follow_stops_when_window_hidden(cx: &mut TestAppContext) {
        let (s, cx) = journal(cx);
        s.core.manage().set_following(true);
        s.wait(cx, |m| m.snapshot.following);
        s.root.update(cx, |r, cx| r.set_visible(false, cx));
        assert!(!s.core.manage().state().following);
        assert!(!s.store.read_with(cx, |m, _| m.snapshot.following));
        s.root.update(cx, |r, cx| r.set_visible(true, cx));
        s.wait(cx, |m| m.visible && !m.snapshot.following);
        assert!(!s.core.manage().state().following);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn journal_debounce_resumes_on_show(cx: &mut TestAppContext) {
        let (s, cx) = journal(cx);
        draw(cx);
        let input = s.store.read_with(cx, |m, _| m.logs.input.as_ref().unwrap().0.clone());
        input.update_in(cx, |i, w, cx| i.replace_all("upstream", w, cx));
        cx.run_until_parked();
        s.root.update(cx, |r, cx| r.set_visible(false, cx));
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        assert!(s.core.manage().log_state().filter.keyword.is_none());
        s.root.update(cx, |r, cx| r.set_visible(true, cx));
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        assert_eq!(s.core.manage().log_state().filter.keyword.as_deref(), Some("upstream"));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn days_that_make_no_range_lose_nothing(cx: &mut TestAppContext) {
        let (s, cx) = journal(cx);
        let choose = |interval, cx: &mut VisualTestContext| {
            s.store.update(cx, |m, cx| query(m, interval, m.logs.pane.filter.clone(), cx));
            draw(cx);
            s.core.manage().log_state().interval
        };
        let type_day = |text: &str, cx: &mut VisualTestContext| {
            let field = s.store.read_with(cx, |m, _| m.logs.dates.as_ref().unwrap()[0].clone());
            cx.update(|w, cx| field.update(cx, |field, cx| field.type_day(text, w, cx)));
            cx.run_until_parked();
        };
        draw(cx);
        assert_eq!(choose(JournalInterval::Custom, cx), JournalInterval::Custom);
        let since = s.core.manage().log_state().filter.since;
        let day = s.store.read_with(cx, |m, cx| m.logs.dates.as_ref().unwrap()[0].read(cx).day(cx));
        type_day("2026-02-30", cx);
        let input = s.store.read_with(cx, |m, _| m.logs.input.as_ref().unwrap().0.clone());
        input.update_in(cx, |i, w, cx| i.replace_all("upstream", w, cx));
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        assert!(s.core.manage().log_state().filter.keyword.is_none());
        type_day(&day, cx);
        let filter = s.core.manage().log_state().filter;
        assert_eq!((filter.keyword.as_deref(), filter.since), (Some("upstream"), since));
        type_day("2026-02-30", cx);
        assert_eq!(choose(JournalInterval::Hour, cx), JournalInterval::Hour);
        assert_eq!(choose(JournalInterval::Custom, cx), JournalInterval::Custom);
        shutdown(&s.root, cx)
    }
    #[test]
    fn journal_custom_range_bounds() {
        for (a, b, valid) in [(1, 2, true), (2, 2, true), (2, 1, false), (-1, 0, false)] {
            assert_eq!(bounds(Some(a), Some(b)).is_some(), valid);
        }
        assert_eq!(bounds(None, Some(2)), None);
    }
    #[gpui_kit::test]
    fn file_bytes_bounded_by_core_window(cx: &mut TestAppContext) {
        let (s, cx) = journal(cx);
        s.store.update(cx, |m, cx| m.set_files_mode(true, cx));
        s.wait(cx, |m| !m.logs.file.bytes.is_empty());
        s.store.update(cx, |m, cx| {
            let file = &mut m.logs.file;
            *file = FileBuffer::default();
            file.apply(0, b"", &b"line\n".repeat(200000));
            file.apply(51424, b"", &vec![b'x'; 100000]);
            assert_eq!(file.bytes.len(), 1 << 20);
            assert_eq!(file.lines[0].text.as_ref(), "");
            assert_eq!(file.lines[1].text.as_ref(), "line");
            assert_eq!(file.bytes[0], b'\n');
            m.snapshot.truncated = true;
            cx.notify();
        });
        draw(cx);
        assert!(cx.debug_bounds("manage-truncated").is_some());
        shutdown(&s.root, cx)
    }
}
