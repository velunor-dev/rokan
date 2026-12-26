//! All targets between the saved hosts, a row for each start and a column for each end, in the order of the host list.
//! A host that is not connected and is no end of a target is only counted.
//!
//! A target leads to a host when it has its ID or its address. With several, the one tried by ICMP is shown.
//!
//! The popover of a cell shows both ways between two hosts. They keep their order when the other one is chosen. Its
//! history is loaded until `close_cell`.

use super::poll::Link;
use super::view::{about, delay_text, text, value};
use super::{
    Inner, LatencyCell, LatencyCellDetail, LatencyCellState, LatencyMatrix, LatencyMatrixHost, LatencyMatrixRow, LatencyMissing, LatencyRange, LatencyTone,
    LatencyValue, LatencyWay, State, same_address,
};
use crate::i18n::{Arg, Text};
use crate::route::Reason;
use rokan_core::collect::latency::{LatencyRow, LatencyTarget};
use rokan_core::collect::route::RouteMethod;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Cell {
    pub(super) from: Uuid,
    pub(super) to: Uuid,
    turned: bool,
}

struct Host {
    id: Uuid,
    name: String,
    address: String,
}

pub(super) fn leads_to(target: &LatencyTarget, host: Uuid, address: &str) -> bool {
    target.host.as_deref().is_some_and(|id| Uuid::parse_str(id) == Ok(host)) || same_address(&target.address, address)
}

fn between<'a>(link: Option<&'a Link>, to: Uuid, address: &str) -> Option<&'a LatencyRow> {
    let rows = || link.into_iter().flat_map(Link::rows).filter(|row| leads_to(&row.target, to, address));
    rows().find(|row| row.target.method == RouteMethod::Icmp).or_else(|| rows().next())
}

impl State {
    pub(super) fn choose(&mut self, from: Uuid, to: Uuid) -> bool {
        let turned = match self.cell {
            Some(cell) if (cell.from, cell.to) == (from, to) => return false,
            Some(cell) if (cell.to, cell.from) == (from, to) => !cell.turned,
            _ => false,
        };
        self.cell = Some(Cell { from, to, turned });
        true
    }
}

impl Inner {
    pub(super) fn chosen(&self, state: &State) -> Option<(Uuid, u32)> {
        let Cell { from, to, .. } = state.cell?;
        let row = between(state.links.get(&from), to, &self.saved(to)?.address)?;
        Some((from, row.target.id))
    }

    fn saved(&self, id: Uuid) -> Option<Host> {
        self.hosts.profile(id, |profile| Host {
            id,
            name: profile.name.clone(),
            address: profile.host.clone(),
        })
    }

    pub(super) fn matrix(&self, state: &State, hosts: &[String], lang: &str) -> LatencyMatrix {
        let hosts: Vec<Host> = hosts.iter().filter_map(|id| self.saved(Uuid::parse_str(id).ok()?)).collect();
        let all = hosts.len();
        let ends = |host: &Host| state.links.values().any(|link| between(Some(link), host.id, &host.address).is_some());
        let shown: Vec<Host> = hosts.into_iter().filter(|host| state.links.contains_key(&host.id) || ends(host)).collect();
        let rows: Vec<_> = shown.iter().map(|from| self.matrix_row(state, from, &shown, lang)).collect();
        let cells = || rows.iter().flat_map(|row| &row.cells);
        let known = cells().next().is_some() && cells().all(|cell| matches!(cell.state, LatencyCellState::Own | LatencyCellState::Empty));
        let hidden = all - shown.len();
        LatencyMatrix {
            note: text("latency-matrix-note", lang),
            hidden: (hidden > 0).then(|| Text::new("latency-matrix-hidden").arg("count", Arg::Num(hidden as i64)).render(lang)),
            start: text("latency-matrix-start", lang),
            add: text("latency-matrix-add", lang),
            empty: known.then(|| text("latency-matrix-empty", lang)),
            empty_hint: known.then(|| text("latency-matrix-empty-hint", lang)),
            columns: shown
                .iter()
                .map(|host| LatencyMatrixHost {
                    connection: host.id.to_string(),
                    name: host.name.clone(),
                })
                .collect(),
            rows,
        }
    }

    fn matrix_row(&self, state: &State, from: &Host, ends: &[Host], lang: &str) -> LatencyMatrixRow {
        let link = state.links.get(&from.id);
        let missing = self.missing(link, from.id, lang).map(|missing| LatencyMissing {
            text: match link.map(|link| link.agent.0) {
                None => text("latency-matrix-offline", lang),
                Some(Err(Reason::NeedsAgent)) => text("latency-matrix-no-agent", lang),
                _ => missing.text,
            },
            ..missing
        });
        LatencyMatrixRow {
            connection: from.id.to_string(),
            name: from.name.clone(),
            connected: link.is_some(),
            cells: if missing.is_some() {
                Vec::new()
            } else {
                ends.iter().map(|to| self.cell(state, from.id, to, lang)).collect()
            },
            missing,
        }
    }

    fn cell(&self, state: &State, from: Uuid, to: &Host, lang: &str) -> LatencyCell {
        let link = state.links.get(&from);
        let row = between(link, to.id, &to.address);
        let none = |state, text: &str| LatencyCell {
            state,
            id: None,
            delay: value(text.into(), LatencyTone::Muted),
            loss: None,
        };
        match (link, row) {
            _ if from == to.id => none(LatencyCellState::Own, ""),
            (Some(link), Some(row)) => {
                let total = link.hour(row).total();
                let alarm = |delay| state.alerts.on(from, row.target.id, delay);
                LatencyCell {
                    state: LatencyCellState::Target,
                    id: Some(row.target.id),
                    delay: match total.average() {
                        _ if link.silent(row) => value(text("route-no-answer", lang), LatencyTone::Alert),
                        Some(average) if alarm(true) => value(delay_text(average, lang), LatencyTone::Alert),
                        Some(average) => value(delay_text(average, lang), LatencyTone::Plain),
                        None => value("—".into(), LatencyTone::Muted),
                    },
                    loss: (total.lost > 0 && !link.silent(row)).then(|| {
                        let LatencyValue { text, tone } = total.loss(alarm(false), lang);
                        value(about("latency-matrix-loss", "value", text, lang), tone)
                    }),
                }
            }
            (Some(link), None) if link.state.is_none() => none(LatencyCellState::Loading, ""),
            _ => none(LatencyCellState::Empty, "—"),
        }
    }

    pub(super) fn cell_detail(&self, state: &State, lang: &str) -> Option<LatencyCellDetail> {
        let cell = state.cell?;
        let hosts = [self.saved(cell.from)?, self.saved(cell.to)?];
        let way = |from: usize| {
            let (from, to) = (&hosts[from], &hosts[1 - from]);
            LatencyWay {
                from: from.id.to_string(),
                to: to.id.to_string(),
                text: format!("{} → {}", from.name, to.name),
                chosen: from.id == cell.from,
                cell: self.cell(state, from.id, to, lang),
            }
        };
        let order = if cell.turned { [1, 0] } else { [0, 1] };
        let shown = self.chosen(state).map(|(host, id)| (host, id, LatencyRange::Day));
        Some(LatencyCellDetail {
            hour: text("latency-cell-hour", lang),
            day: text("latency-cell-day", lang),
            ways: order.map(way).into(),
            detail: shown.and_then(|shown| self.detail(state, shown, lang)),
        })
    }
}
