//! Edit alerts come only from conflicts or failed rows, so the tray can check both without rendering text.
//! Queue scheduling and snapshots. Lowering the shared file and listing limit only delays
//! new work. Revisions track membership, section changes and priority independently of progress.
//! Before checking a promised row, enable the waiter to avoid missing removal. Its saved
//! outcome is consumed once after removal, so a caller waiting on several must retain it.
//! Count removed batch members by outcome. Exclude edit uploads, which alert separately.
//! Discard the open batch on shutdown so quitting cannot announce completion.
//!
//! shortcut: the end of a promised row is recorded when it leaves even if `settled` already returned
//! it while the row was present, and nobody reads that record, which stays for the rest of the run
//! (a few bytes per row); drop it when the caller says it stopped waiting if drags become numerous.

use super::list::{COLUMNS, SORT, SortKey, arrange, group, in_scope, summary};
use super::row::{Conflict, speed};
use super::{
    Attempt, ConflictPolicy, Edit, Fate, File, List, Listing, Row, TransferBatch, TransferConflict, TransferDirection, TransferEnd, TransferFilter,
    TransferGroup, TransferHost, TransferList, TransferRow, TransferState, Transfers, TransfersSnapshot,
};
use crate::activity::Event;
use crate::app::Core;
use crate::format;
use crate::hosts::{ColumnDef, natural};
use crate::i18n::{Arg, Text};
use crate::settings::SortState;
use crate::text::TextQuery;
use jiff::Timestamp;
use rokan_core::zone;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Default)]
pub(super) struct State {
    pub(super) activity_changed: bool,
    pub(super) serial: u64,
    pub(super) revision: u64,
    pub(super) rows: Vec<Row>,
    pub(super) attempts: HashMap<u64, Attempt>,
    pub(super) filter: TransferFilter,
    pub(super) selected: Option<String>,
    pub(super) deferred: HashSet<String>,
    pub(super) collapsed: Vec<TransferGroup>,
    pub(super) published: super::publication::Published,
    pub(super) ended: HashMap<u64, TransferEnd>,
    pub(super) edits: Vec<Edit>,
    pub(super) batch: Batch,
    finished: Option<TransferBatch>,
}

#[derive(Default)]
pub(super) struct Batch {
    pub(super) rows: HashSet<u64>,
    completed: u32,
    failed: u32,
}

impl Transfers {
    pub(crate) fn tray_attention(&self) -> bool {
        self.inner
            .lock()
            .rows
            .iter()
            .any(|row| row.state() == TransferState::Failed || row.files.iter().any(|file| file.conflict().is_some()))
    }

    pub(crate) fn finished_batch(&self) -> Option<TransferBatch> {
        self.inner.lock().finished
    }

    pub(crate) fn edit_alerts(&self) -> Vec<super::TransferAlert> {
        let lang = crate::i18n::current_tag();
        self.inner.lock().rows.iter().filter_map(|row| row.alert(lang)).collect()
    }

    pub(crate) fn snapshot(&self, lang: &str) -> TransfersSnapshot {
        self.inner.lock().render(&self.inner.core, lang)
    }
}

impl State {
    pub(super) fn render(&self, core: &Core, lang: &str) -> TransfersSnapshot {
        let settings = &core.settings;
        let (parallel, rate, conflict) = (settings.transfer_parallel(), settings.transfer_rate(), settings.transfer_conflict());
        let [page, panel] = [TransferList::Page, TransferList::Panel].map(|list| SORT.saved(settings.table(list.table()).as_ref()));
        self.snapshot(lang, parallel, rate, conflict, page, panel)
    }

    pub(super) fn find(&self, id: u64) -> Option<usize> {
        self.rows.iter().position(|row| row.id == id)
    }

    pub(super) fn listing(&self, list: &List) -> Option<usize> {
        self.find(list.row)
            .filter(|at| matches!(self.rows[*at].listing, Listing::Running(ticket) if ticket == list.ticket))
    }

    pub(super) fn position(&self, id: &str) -> Option<usize> {
        self.find(id.parse().ok()?)
    }

    pub(super) fn get(&self, id: &str) -> Option<&Row> {
        Some(&self.rows[self.position(id)?])
    }

    pub(super) fn keep_filter(&mut self) {
        let rows = &self.rows;
        self.filter
            .connection
            .take_if(|connection| !rows.iter().any(|row| row.connection.to_string() == *connection));
    }

    pub(super) fn conflict(&self, id: u64) -> Option<(usize, usize)> {
        self.rows.iter().enumerate().find_map(|(at, row)| {
            let index = row.files.iter().position(|file| file.conflict().is_some_and(|conflict| conflict.id == id))?;
            Some((at, index))
        })
    }

    pub(super) fn locate(&self, attempt: u64) -> Option<(usize, usize)> {
        let attempt = self.attempts.get(&attempt)?;
        Some((self.find(attempt.row)?, attempt.file))
    }

    pub(super) fn slots(&self) -> usize {
        self.attempts.len() + self.rows.iter().filter(|row| matches!(row.listing, Listing::Running(_))).count()
    }

    pub(super) fn next(&self) -> Option<(usize, Option<usize>)> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !row.paused && row.stopped.is_none())
            .find_map(|(at, row)| match row.listing {
                Listing::Pending => Some((at, None)),
                Listing::Listed => Some((at, Some(row.files.iter().position(|file| matches!(file.fate, Fate::Queued))?))),
                Listing::Running(_) | Listing::Failed(_) => None,
            })
    }

    pub(super) fn edit<T>(&mut self, core: &Core, at: usize, edit: impl FnOnce(&mut Row) -> T) -> T {
        let before = self.rows[at].state();
        let out = edit(&mut self.rows[at]);
        let row = &mut self.rows[at];
        let now = row.state();
        if now == TransferState::Done {
            row.image = None;
        }
        if !row.recorded {
            let event = match now {
                TransferState::Failed => Some((Event::TransferFailed(row.direction), row.stopped.as_ref().or(row.error()).cloned())),
                TransferState::Done if row.completed() => {
                    let size = Text::new("activity-detail-done").arg("size", Arg::Str(format::bytes(row.moved())));
                    let event = match row.direction {
                        rokan_core::ssh::Direction::Upload => Event::Uploaded(crate::prompts::plain(&row.name, 255)),
                        rokan_core::ssh::Direction::Download => Event::Downloaded,
                    };
                    Some((event, Some(size)))
                }
                _ => None,
            };
            if let Some((event, detail)) = event {
                row.recorded = true;
                self.activity_changed |= core.record(event, Some((row.connection, row.host.clone())), None, detail);
            }
        }
        if now == TransferState::Reconnecting && before != now {
            row.rates.clear();
        }
        if group(now) != group(before) {
            self.revision += 1;
            row.entered = self.revision;
            row.rates = VecDeque::new();
            if now == TransferState::Done {
                row.finished = Some(Timestamp::now().as_second());
            }
        }
        out
    }

    pub(super) fn conclude(&mut self) {
        let open: Vec<u64> = self
            .rows
            .iter()
            .filter(|row| row.edit.is_none() && !matches!(row.state(), TransferState::Done | TransferState::Failed))
            .map(|row| row.id)
            .collect();
        if !open.is_empty() {
            self.batch.rows.extend(open);
            return;
        }
        let mut batch = std::mem::take(&mut self.batch);
        for row in &self.rows {
            if batch.rows.remove(&row.id) {
                batch.count(row);
            }
        }
        if batch.completed + batch.failed > 0 {
            self.serial += 1;
            self.finished = Some(TransferBatch {
                serial: self.serial,
                completed: batch.completed,
                failed: batch.failed,
            });
        }
    }

    pub(super) fn snapshot(
        &self,
        lang: &str,
        parallel: u32,
        rate: u32,
        conflict: ConflictPolicy,
        page: Option<(SortState, SortKey)>,
        panel: Option<(SortState, SortKey)>,
    ) -> TransfersSnapshot {
        let (tz, now) = (zone::system(), Timestamp::now().as_second());
        let mut queued = 0;
        let mut all: Vec<(TransferGroup, u64, TransferRow)> = Vec::new();
        let mut alerts = Vec::new();
        for row in &self.rows {
            let state = row.state();
            let position = (state == TransferState::Queued).then(|| {
                queued += 1;
                queued
            });
            let view = row.view(lang, &tz, now, position);
            alerts.extend(row.alert(lang));
            all.push((group(state), row.entered, view));
        }
        all.sort_by(|(group, a, _), (other, b, _)| {
            group.cmp(other).then(match group {
                TransferGroup::Running => a.cmp(b),
                TransferGroup::Queued | TransferGroup::Paused => Ordering::Equal,
                TransferGroup::Failed | TransferGroup::Done => b.cmp(a),
            })
        });

        let in_group = |wanted| all.iter().filter(|(group, ..)| *group == wanted).count() as u32;
        let going = || {
            all.iter()
                .filter(|(group, ..)| matches!(group, TransferGroup::Running | TransferGroup::Queued | TransferGroup::Paused))
        };
        let way = |direction| all.iter().filter(move |(.., row)| row.direction == direction);
        let mut hosts: Vec<TransferHost> = Vec::new();
        for (.., row) in &all {
            match hosts.iter_mut().find(|host| host.connection == row.connection) {
                Some(host) => host.count += 1,
                None => hosts.push(TransferHost {
                    connection: row.connection.clone(),
                    name: row.host.clone(),
                    count: 1,
                }),
            }
        }
        hosts.sort_by(|a, b| natural(&a.name.to_lowercase(), &b.name.to_lowercase()).then_with(|| a.connection.cmp(&b.connection)));

        let (mut moved, mut total, mut left) = (0u128, 0u128, 0u128);
        for (.., row) in going().filter(|(.., row)| !matches!(row.state, TransferState::Paused | TransferState::Waiting)) {
            if let Some(size) = row.total {
                (moved, total, left) = (moved + row.moved as u128, total + size as u128, left + size.saturating_sub(row.moved) as u128);
            }
        }
        let (download, upload): (u64, u64) = (
            way(TransferDirection::Download).map(|(.., row)| row.rate).fold(0, u64::saturating_add),
            way(TransferDirection::Upload).map(|(.., row)| row.rate).fold(0, u64::saturating_add),
        );
        let left = u64::try_from(left).unwrap_or(u64::MAX);
        let remaining = match (left, download.saturating_add(upload)) {
            (0, _) => String::new(),
            (left, 0) => format::bytes(left),
            (left, rate) => format!(
                "{} · {}",
                format::bytes(left),
                Text::new("transfer-about")
                    .arg("time", Arg::Str(format::duration_in(left.div_ceil(rate), lang)))
                    .render(lang)
            ),
        };

        let filter = &self.filter;
        let query = TextQuery::new(filter.query.trim());
        let others = |row: &TransferRow| {
            filter.direction.is_none_or(|direction| direction == row.direction)
                && filter.connection.as_ref().is_none_or(|connection| *connection == row.connection)
                && [&row.name, &row.host, &row.from, &row.to].iter().any(|s| query.matches(s))
        };
        let page = arrange(&all, page, lang, |group, row| in_scope(filter.scope, group, row.state) && others(row));
        let panel = arrange(&all, panel, lang, |_, _| true);

        TransfersSnapshot {
            revision: self.revision,
            page,
            panel,
            parallel,
            rate,
            unfinished: going().count() as u32,
            total: all.len() as u32,
            running: in_group(TransferGroup::Running),
            queued: in_group(TransferGroup::Queued),
            failed: in_group(TransferGroup::Failed),
            done: in_group(TransferGroup::Done),
            uploads: way(TransferDirection::Upload).count() as u32,
            downloads: way(TransferDirection::Download).count() as u32,
            hosts,
            filter: filter.clone(),
            percent: (total > 0).then(|| (moved * 100 / total).min(100) as u32),
            download_speed: speed(download),
            upload_speed: speed(upload),
            speed: speed(download.saturating_add(upload)),
            remaining,
            paused: all.iter().filter(|(.., row)| row.state == TransferState::Paused).count() as u32,
            conflict,
            conflicts: self.conflicts(),
            columns: COLUMNS
                .iter()
                .map(|&(id, title, width, min, priority, sort)| ColumnDef {
                    id: id.into(),
                    title: Text::new(title).render(lang),
                    default_width: width,
                    min_width: min,
                    priority,
                    default_visible: id != "to",
                    sortable: sort.is_some(),
                })
                .collect(),
            summary: summary(&all, lang),
            pausable: self.rows.iter().filter(|row| row.pausable()).count() as u32,
            alerts,
            batch: self.finished,
            rows: all.into_iter().map(|(.., row)| row).collect(),
        }
    }

    pub(super) fn conflicts(&self) -> Vec<TransferConflict> {
        let mut conflicts: Vec<(u64, TransferConflict)> = self
            .rows
            .iter()
            .filter_map(|row| {
                let waiting: Vec<(&File, &Conflict)> = row.files.iter().filter_map(|file| Some((file, file.conflict()?))).collect();
                let (file, first) = waiting.iter().min_by_key(|(_, conflict)| conflict.id)?;
                let conflict = TransferConflict {
                    id: first.id.to_string(),
                    transfer: row.id.to_string(),
                    name: file.remote.rsplit_once('/').map_or(&*file.remote, |(_, name)| name).to_owned(),
                    target: first.target.clone(),
                    existing: first.existing.clone(),
                    incoming: first.incoming.clone(),
                    more: waiting.len() as u32 - 1,
                    others: row.others(),
                    changed: row.edit.is_some(),
                };
                Some((first.id, conflict))
            })
            .collect();
        conflicts.sort_by_key(|(id, _)| *id);
        conflicts.into_iter().map(|(_, conflict)| conflict).collect()
    }
}

impl Batch {
    pub(super) fn count(&mut self, row: &Row) {
        match row.state() {
            TransferState::Done if row.completed() => self.completed += 1,
            TransferState::Failed => self.failed += 1,
            _ => {}
        }
    }
}
