//! Transfer page and panel views. Both index the same snapshot rows. Keep sorts independent
//! and stable within sections so ties preserve queue or section order and missing values
//! stay last in either direction.

use super::row::speed;
use super::{TransferFilter, TransferGroup, TransferList, TransferRow, TransferScope, TransferSection, TransferState, TransferView};
use crate::hosts::natural;
use crate::i18n::{Arg, Text};
use crate::settings::SortState;
use crate::sort::Columns;
use crate::text::TextQuery;
use std::cmp::Ordering;

#[derive(Clone, Copy)]
pub(super) enum SortKey {
    Name,
    Host,
    From,
    To,
    Size,
    Progress,
    Speed,
}

pub(super) type Column = (&'static str, &'static str, u32, u32, u32, Option<SortKey>);

pub(super) const SORT: Columns<Column, SortKey> = Columns(&COLUMNS, |c| (c.0, c.5));
pub(super) const COLUMNS: [Column; 9] = [
    ("direction", "transfers-column-direction", 32, 28, 7, None),
    ("name", "transfers-column-name", 152, 120, 0, Some(SortKey::Name)),
    ("host", "transfers-column-host", 80, 80, 3, Some(SortKey::Host)),
    ("from", "transfers-column-from", 112, 80, 1, Some(SortKey::From)),
    ("to", "transfers-column-to", 112, 80, 2, Some(SortKey::To)),
    ("size", "transfers-column-size", 88, 60, 5, Some(SortKey::Size)),
    ("progress", "transfers-column-progress", 200, 168, 8, Some(SortKey::Progress)),
    ("speed", "transfers-column-speed", 104, 60, 4, Some(SortKey::Speed)),
    ("actions", "transfers-column-actions", 112, 104, 6, None),
];

pub(super) fn group(state: TransferState) -> TransferGroup {
    match state {
        TransferState::Paused => TransferGroup::Paused,
        TransferState::Queued | TransferState::Waiting => TransferGroup::Queued,
        TransferState::Failed => TransferGroup::Failed,
        TransferState::Done => TransferGroup::Done,
        TransferState::Preparing | TransferState::Running | TransferState::Verifying | TransferState::Reconnecting => TransferGroup::Running,
    }
}

fn in_scope(scope: TransferScope, group: TransferGroup, state: TransferState) -> bool {
    match scope {
        TransferScope::All => true,
        TransferScope::Running => group == TransferGroup::Running,
        TransferScope::Queued => matches!(state, TransferState::Queued | TransferState::Waiting),
        TransferScope::Paused => state == TransferState::Paused,
        TransferScope::Done => group == TransferGroup::Done,
        TransferScope::Failed => group == TransferGroup::Failed,
    }
}

pub(super) fn passes(filter: &TransferFilter) -> impl Fn(&TransferRow) -> bool {
    let query = TextQuery::new(filter.query.trim());
    move |row| {
        in_scope(filter.scope, group(row.state), row.state)
            && filter.direction.is_none_or(|direction| direction == row.direction)
            && filter.connection.as_ref().is_none_or(|connection| *connection == row.connection)
            && [&row.name, &row.host, &row.from, &row.to].iter().any(|s| query.matches(s))
    }
}

impl TransferList {
    pub(super) fn table(self) -> &'static str {
        match self {
            TransferList::Page => "transfers",
            TransferList::Panel => "transfers-panel",
        }
    }
}

pub(super) fn arrange(
    all: &[(TransferGroup, u64, TransferRow)],
    sort: Option<(SortState, SortKey)>,
    lang: &str,
    keep: impl Fn(&TransferRow) -> bool,
) -> TransferView {
    let mut shown: Vec<u32> = (0..all.len() as u32).filter(|&i| keep(&all[i as usize].2)).collect();
    if let Some((sort, key)) = &sort {
        shown.sort_by(|&a, &b| {
            let ((group, _, a), (other, _, b)) = (&all[a as usize], &all[b as usize]);
            group.cmp(other).then_with(|| order(*key, sort.ascending, a, b))
        });
    }
    let mut sections: Vec<TransferSection> = Vec::new();
    for &i in &shown {
        let group = all[i as usize].0;
        match sections.last_mut() {
            Some(section) if section.group == group => section.count += 1,
            _ => sections.push(TransferSection {
                group,
                title: Text::new(match group {
                    TransferGroup::Running => "transfer-section-running",
                    TransferGroup::Queued => "transfer-section-queued",
                    TransferGroup::Paused => "transfer-status-paused",
                    TransferGroup::Failed => "transfer-section-failed",
                    TransferGroup::Done => "transfer-section-done",
                })
                .render(lang),
                count: 1,
            }),
        }
    }
    TransferView {
        shown,
        sections,
        sort: sort.map(|(sort, _)| sort),
    }
}

fn folders(row: &TransferRow) -> (&str, &str) {
    match row.direction {
        super::TransferDirection::Download => (&row.from, &row.to),
        super::TransferDirection::Upload => (&row.to, &row.from),
    }
}

fn order(key: SortKey, ascending: bool, a: &TransferRow, b: &TransferRow) -> Ordering {
    let direct = |order: Ordering| if ascending { order } else { order.reverse() };
    let text = |a: &str, b: &str| direct(natural(&a.to_lowercase(), &b.to_lowercase()));
    let known = |a: Option<u64>, b: Option<u64>| a.is_none().cmp(&b.is_none()).then_with(|| direct(a.cmp(&b)));
    match key {
        SortKey::Name => text(&a.name, &b.name),
        SortKey::Host => text(&a.host, &b.host),
        SortKey::From => text(folders(a).0, folders(b).0),
        SortKey::To => text(folders(a).1, folders(b).1),
        SortKey::Size => known(a.total, b.total),
        SortKey::Progress => known(a.percent.map(u64::from), b.percent.map(u64::from)),
        SortKey::Speed => direct(a.rate.cmp(&b.rate)),
    }
}

pub(super) fn summary(all: &[(TransferGroup, u64, TransferRow)], lang: &str) -> String {
    let running: Vec<&TransferRow> = all.iter().filter(|(group, ..)| *group == TransferGroup::Running).map(|(.., row)| row).collect();
    if running.is_empty() {
        return String::new();
    }
    let (mut moved, mut total) = (0u128, 0u128);
    for row in &running {
        if let Some(size) = row.total {
            (moved, total) = (moved + row.moved as u128, total + size as u128);
        }
    }
    let rate = running.iter().map(|row| row.rate).fold(0, u64::saturating_add);
    let parts = [
        Some(Text::new("transfer-summary-count").arg("n", Arg::Num(running.len() as i64)).render(lang)),
        (total > 0).then(|| format!("{}%", (moved * 100 / total).min(100))),
        (rate > 0).then(|| speed(rate)),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}
