//! Page, panel and overview index one publication. Only header reads advance it, never
//! background progress or tray reads. A row stamp includes localized text and progress.
//! The overview keeps unfinished rows first without inheriting a table's filter or sort.
use super::list::{group, passes};
use super::*;
use jiff::tz::TimeZone;

const BLOCK: usize = 200;

#[derive(Default)]
pub(super) struct Published {
    version: u64,
    lang: &'static str,
    rows: Vec<TransferRow>,
    orders: [Order; 3],
}

#[derive(Default)]
struct Order {
    indexes: Vec<u32>,
    blocks: Vec<u64>,
    version: u64,
    sort: Option<SortState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferPage {
    pub version: u64,
    pub rows: Vec<TransferRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferListHeader {
    pub shown_count: u32,
    pub sections: Vec<TransferSection>,
    pub sort: Option<SortState>,
    pub order_version: u64,
    pub blocks: Vec<u64>,
    pub selected_index: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferHeader {
    pub version: u64,
    pub block_size: u32,
    pub page: TransferListHeader,
    pub panel: TransferListHeader,
    pub overview: TransferListHeader,
    pub selected: Option<String>,
    pub detail: Option<TransferDetail>,
    pub peers: Vec<TransferRow>,
    pub first_running: Option<TransferRow>,
    pub pending: Option<TransferConflict>,
    pub conflict_count: u32,
    pub collapsed: Vec<TransferGroup>,
    pub revision: u64,
    pub parallel: u32,
    pub rate: u32,
    pub unfinished: u32,
    pub total: u32,
    pub running: u32,
    pub running_text: String,
    pub status_text: String,
    pub queued: u32,
    pub failed: u32,
    pub done: u32,
    pub uploads: u32,
    pub downloads: u32,
    pub hosts: Vec<TransferHost>,
    pub filter: TransferFilter,
    pub paused: u32,
    pub conflict: ConflictPolicy,
    pub columns: Vec<ColumnDef>,
    pub summary: String,
    pub overview_summary: String,
    pub toolbar_summary: String,
    pub pausable: u32,
    pub alerts: Vec<TransferAlert>,
    pub batch: Option<TransferBatch>,
}

impl Transfers {
    pub(super) fn header_in(&self, lang: &'static str) -> TransferHeader {
        let mut state = self.inner.lock();
        let listing = state.render(&self.inner.core, lang);
        let overview_summary = overview_summary(&listing, lang);
        let selected = state.selected.take().filter(|id| state.get(id).is_some());
        state.selected = selected.clone();
        let detail = selected.as_ref().and_then(|id| state.detail(id, lang));
        let peers = selected
            .as_ref()
            .and_then(|id| listing.rows.iter().find(|r| &r.id == id))
            .map(|selected| {
                listing
                    .rows
                    .iter()
                    .filter(|r| r.connection == selected.connection && r.id != selected.id)
                    .take(3)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let active = &listing.rows[..listing.running as usize];
        let running_downloads = active.iter().filter(|r| r.direction == TransferDirection::Download).count() as u32;
        let first_running = active.iter().find(|r| r.state == TransferState::Running).cloned();
        let running_text = first_running.as_ref().map_or_else(String::new, |r| running_text(r, lang));
        let status_text = status_text(running_downloads, listing.running - running_downloads, &listing.speed, lang);
        state.deferred.retain(|id| listing.conflicts.iter().any(|c| c.id == *id));
        let conflict_count = listing.conflicts.len() as u32;
        let pending = listing.conflicts.into_iter().find(|c| !state.deferred.contains(&c.id));
        let published = &mut state.published;
        let mut shown: Vec<_> = (0..listing.total).collect();
        shown.sort_by_key(|&i| listing.rows[i as usize].finished.is_some());
        let overview = TransferView {
            shown,
            sections: vec![],
            sort: None,
        };
        let [page, panel, bottom] = &mut published.orders;
        let views = [(listing.page, page), (listing.panel, panel), (overview, bottom)];
        let language = published.lang != lang;
        if language || published.rows != listing.rows || views.iter().any(|(v, o)| v.shown != o.indexes || v.sort != o.sort) {
            published.version += 1;
        }
        let version = published.version;
        let [page, panel, overview] = views.map(|(view, order)| {
            let previous = |&i: &u32| &published.rows[i as usize];
            let current = |&i: &u32| &listing.rows[i as usize];
            if order
                .indexes
                .iter()
                .map(previous)
                .map(|r| &r.id)
                .ne(view.shown.iter().map(current).map(|r| &r.id))
            {
                order.version += 1;
            }
            let blocks: Vec<_> = view
                .shown
                .chunks(BLOCK)
                .enumerate()
                .map(|(i, chunk)| {
                    let start = i * BLOCK;
                    let end = (start + BLOCK).min(order.indexes.len());
                    if !language
                        && order
                            .indexes
                            .get(start..end)
                            .is_some_and(|old| old.iter().map(previous).eq(chunk.iter().map(current)))
                    {
                        order.blocks[i]
                    } else {
                        version
                    }
                })
                .collect();
            let selected_index = selected
                .as_ref()
                .and_then(|id| view.shown.iter().map(current).position(|r| &r.id == id))
                .map(|i| i as u32);
            order.indexes = view.shown;
            order.blocks = blocks.clone();
            order.sort = view.sort.clone();
            TransferListHeader {
                shown_count: order.indexes.len() as u32,
                sections: view.sections,
                sort: view.sort,
                order_version: order.version,
                blocks,
                selected_index,
            }
        });
        published.rows = listing.rows;
        published.lang = lang;
        TransferHeader {
            overview_summary,
            version,
            block_size: BLOCK as u32,
            page,
            panel,
            overview,
            selected,
            detail,
            peers,
            first_running,
            pending,
            conflict_count,
            collapsed: state.collapsed.clone(),
            revision: listing.revision,
            parallel: listing.parallel,
            rate: listing.rate,
            unfinished: listing.unfinished,
            total: listing.total,
            running: listing.running,
            running_text,
            status_text,
            queued: listing.queued,
            failed: listing.failed,
            done: listing.done,
            uploads: listing.uploads,
            downloads: listing.downloads,
            hosts: listing.hosts,
            filter: listing.filter,
            toolbar_summary: transfer_summary(&listing.download_speed, &listing.upload_speed, &listing.remaining, lang),
            paused: listing.paused,
            conflict: listing.conflict,
            columns: listing.columns,
            summary: listing.summary,
            pausable: listing.pausable,
            alerts: listing.alerts,
            batch: listing.batch,
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Transfers {
    pub fn header(&self) -> TransferHeader {
        self.header_in(i18n::current_tag())
    }

    pub fn rows(&self, list: TransferList, offset: u32, limit: u32) -> TransferPage {
        self.inner.lock().published.page(list as usize, offset, limit)
    }

    pub fn overview_rows(&self, offset: u32, limit: u32) -> TransferPage {
        self.inner.lock().published.page(2, offset, limit)
    }

    pub fn row(&self, id: String) -> Option<TransferRow> {
        self.inner.lock().published.rows.iter().find(|r| r.id == id).cloned()
    }

    pub fn select(&self, id: Option<String>) {
        let mut state = self.inner.lock();
        let id = id.filter(|id| state.get(id).is_some());
        if state.selected == id {
            return;
        }
        state.selected = id;
        drop(state);
        self.inner.core.notify_only(ModelId::Transfers);
    }

    /// Selects a row and makes the lists show it: expands its group and drops the filter only when that hides the row.
    pub fn reveal(&self, id: String) {
        let mut state = self.inner.lock();
        let Some(row) = state.get(&id).map(|row| row.view(i18n::current_tag(), &TimeZone::UTC, 0, None)) else {
            return;
        };
        state.collapsed.retain(|g| *g != group(row.state));
        if !passes(&state.filter)(&row) {
            state.filter = TransferFilter::default();
        }
        state.selected = Some(id);
        drop(state);
        self.inner.core.notify_only(ModelId::Transfers);
    }

    pub fn toggle(&self, group: TransferGroup) {
        let mut state = self.inner.lock();
        if let Some(pos) = state.collapsed.iter().position(|g| *g == group) {
            state.collapsed.remove(pos);
        } else {
            state.collapsed.push(group);
        }
        drop(state);
        self.inner.core.notify_only(ModelId::Transfers);
    }

    pub fn expand(&self) {
        let mut state = self.inner.lock();
        if state.collapsed.is_empty() {
            return;
        }
        state.collapsed.clear();
        drop(state);
        self.inner.core.notify_only(ModelId::Transfers);
    }

    pub fn defer_conflict(&self, id: String) {
        let mut state = self.inner.lock();
        if state.pending().as_ref() != Some(&id) {
            return;
        }
        state.deferred.insert(id);
        drop(state);
        self.inner.core.notify_only(ModelId::Transfers);
    }

    pub fn show_conflict(&self, row: String) {
        let mut state = self.inner.lock();
        let Some(conflict) = state.conflicts().into_iter().find(|c| c.transfer == row) else {
            return;
        };
        if state.deferred.remove(&conflict.id) {
            drop(state);
            self.inner.core.notify_only(ModelId::Transfers);
        }
    }
}

impl Published {
    fn page(&self, order: usize, offset: u32, limit: u32) -> TransferPage {
        let indexes = self.orders[order].indexes.get(offset as usize..).unwrap_or_default();
        let rows = indexes.iter().take(limit as usize).map(|&i| self.rows[i as usize].clone()).collect();
        TransferPage { version: self.version, rows }
    }
}

impl State {
    pub(super) fn pending(&self) -> Option<String> {
        self.conflicts().into_iter().find(|c| !self.deferred.contains(&c.id)).map(|c| c.id)
    }

    pub(super) fn detail(&self, id: &str, lang: &str) -> Option<TransferDetail> {
        let row = self.get(id)?;
        let skipped = row.files.iter().filter(|file| matches!(file.fate, Fate::Skipped)).map(|file| &file.name);
        let failures = row.files.iter().filter_map(|file| {
            Some(TransferIssue {
                name: file.name.clone(),
                reason: file.error()?.render(lang),
            })
        });
        Some(TransferDetail {
            files: row.files.len() as u32,
            finished: row.files.iter().filter(|file| matches!(file.fate, Fate::Done)).count() as u32,
            verified: row.files.iter().any(|file| file.resumed),
            skipped: row.skipped.iter().chain(skipped).take(LISTED).cloned().collect(),
            failures: failures.take(LISTED).collect(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TransferTone {
    Normal,
    Warning,
    Alert,
}

pub(super) fn transfer_tone(state: TransferState) -> TransferTone {
    match state {
        TransferState::Failed => TransferTone::Alert,
        TransferState::Waiting => TransferTone::Warning,
        _ => TransferTone::Normal,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn next_transfer_sort(current: Option<SortState>, column: String) -> Option<SortState> {
    match current {
        Some(old) if old.column == column => old.ascending.then_some(SortState { column, ascending: false }),
        _ => Some(SortState { column, ascending: true }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferBulk {
    pub resume: bool,
    pub enabled: bool,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn transfer_bulk(pausable: u32, paused: u32) -> TransferBulk {
    TransferBulk {
        resume: pausable == 0 && paused > 0,
        enabled: pausable > 0 || paused > 0,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn transfer_parallel_choices() -> Vec<u32> {
    (1..=6).collect()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn transfer_rate_choices() -> Vec<u32> {
    vec![0, 1, 5, 10, 50]
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn transfer_rate_text(rate: u32) -> String {
    if rate == 0 {
        crate::i18n::t("ui-transfers-rate-none")
    } else {
        crate::i18n::label_count("ui-transfers-rate-n".into(), rate)
    }
}

pub(super) fn transfer_summary(download: &str, upload: &str, remaining: &str, lang: &str) -> String {
    let mut summary = String::new();
    for (key, value) in [
        ("ui-transfers-download", download),
        ("ui-transfers-upload", upload),
        ("ui-transfers-remaining", remaining),
    ] {
        if value.is_empty() {
            continue;
        }
        if !summary.is_empty() {
            summary.push_str(" · ");
        }
        summary.push_str(&crate::i18n::Text::new(key).render(lang));
        summary.push(' ');
        summary.push_str(value);
    }
    summary
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn offer_rest(others: bool, changed: bool) -> bool {
    others && !changed
}

pub(super) fn eta_seconds(total: Option<u64>, moved: u64, rate: u64) -> Option<u64> {
    let left = total?.saturating_sub(moved);
    (rate > 0).then(|| left.div_ceil(rate))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn transfer_finish(total: Option<u64>, moved: u64, rate: u64, now: i64) -> Option<i64> {
    eta_seconds(total, moved, rate)
        .and_then(|s| now.checked_add_unsigned(s))
        .filter(|&at| at < 253_402_300_800)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn transfer_amount(moved: u64, total: Option<u64>) -> String {
    let done = format::bytes(moved);
    let Some(size) = total.filter(|&total| total != moved).map(format::bytes) else {
        return done;
    };
    match (done.split_once(' '), size.split_once(' ')) {
        (Some((number, unit)), Some((_, shared))) if unit == shared => format!("{number} / {size}"),
        _ => format!("{done} / {size}"),
    }
}

fn running_text(row: &TransferRow, lang: &str) -> String {
    let way = match row.direction {
        TransferDirection::Download => "ui-transfers-download",
        TransferDirection::Upload => "ui-transfers-upload",
    };
    let mut parts = vec![crate::i18n::Text::new(way).render(lang), row.speed.clone(), row.eta.clone()];
    parts.retain(|part| !part.is_empty());
    parts.join(" · ")
}

fn status_text(down: u32, up: u32, speed: &str, lang: &str) -> String {
    use crate::i18n::{Arg, Text};
    let text = match (down + up, speed) {
        (0, _) => return String::new(),
        (_, "") => Text::new("ui-status-transfers"),
        _ => Text::new("ui-status-transfers-speed").arg("speed", Arg::Str(speed.into())),
    };
    text.arg("down", Arg::Str(down.to_string())).arg("up", Arg::Str(up.to_string())).render(lang)
}

fn overview_summary(listing: &TransfersSnapshot, lang: &str) -> String {
    use crate::i18n::{Arg, Text};
    let mut summary = Text::new("ui-transfers-running-count").arg("n", Arg::Num(listing.running.into())).render(lang);
    if let Some(percent) = listing.percent {
        summary.push_str(" · ");
        summary.push_str(
            &Text::new("ui-transfers-total-progress")
                .arg("percent", Arg::Str(format!("{percent}%")))
                .render(lang),
        );
    }
    if !listing.speed.is_empty() {
        summary.push_str(" · ");
        summary.push_str(&listing.speed);
    }
    summary
}
