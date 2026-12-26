//! Every direction between the chosen hosts at once. The lists of all starts are read first, so that what is there
//! already is not added again: a target with the ID or the address of the end, by whatever method. Each start gets
//! one write. What it refused stays in the dialog and can be tried again, the others are present by then. The list of
//! a start that refused is read once more before that, as it may be another one by now.

use super::form::{LOSS, Refusal};
use super::matrix::leads_to;
use super::view::{about, text};
use super::{Inner, LatencyDirection, LatencyDirectionState, LatencyMutual, State};
use crate::app::ModelId;
use crate::i18n::{self, Arg, Text};
use crate::route::{Reason, without_agent};
use rokan_core::collect::latency::{LATENCY_TARGETS, LatencyTarget};
use rokan_core::collect::route::RouteMethod;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::sleep;
use uuid::Uuid;

const PAUSE: Duration = Duration::from_millis(250);
const PAUSES: usize = 40;

pub(super) struct Mutual {
    serial: u64,
    pub(super) hosts: Vec<Uuid>,
    lists: HashMap<Uuid, Result<Vec<LatencyTarget>, String>>,
    failed: HashMap<Uuid, String>,
    reading: usize,
    writing: usize,
    added: usize,
}

struct Direction {
    start: Uuid,
    end: Uuid,
    state: LatencyDirectionState,
    target: LatencyTarget,
}

impl Inner {
    pub(super) fn open_mutual(self: &Arc<Self>, state: &mut State, hosts: &[String]) {
        let known = |id: &String| Uuid::parse_str(id).ok().filter(|id| self.hosts.known(*id).is_some());
        let hosts: Vec<Uuid> = hosts.iter().filter_map(known).collect();
        state.serial += 1;
        let serial = state.serial;
        for &host in &hosts {
            let inner = self.clone();
            self.core.runtime.spawn(async move {
                let list = inner.targets(host).await;
                inner.update_mutual(serial, |mutual| {
                    mutual.reading -= 1;
                    mutual.lists.insert(host, list);
                });
            });
        }
        state.mutual = Some(Mutual {
            serial,
            reading: hosts.len(),
            hosts,
            lists: HashMap::new(),
            failed: HashMap::new(),
            writing: 0,
            added: 0,
        });
    }

    fn update_mutual(&self, serial: u64, update: impl FnOnce(&mut Mutual)) {
        if let Some(mutual) = self.lock().mutual.as_mut().filter(|mutual| mutual.serial == serial) {
            update(mutual);
        }
        self.core.notify_only(ModelId::Latency);
    }

    async fn targets(&self, host: Uuid) -> Result<Vec<LatencyTarget>, String> {
        let reason = async {
            for _ in 0..PAUSES {
                let agent = self.lock().links.get(&host).map(|link| (link.agent.0, link.refused.is_some()));
                match agent {
                    None => return Err(Reason::Offline),
                    Some((Ok(_), true)) => return Err(Reason::NeedsUpdate),
                    Some((Ok(_), false)) => return Ok(()),
                    Some((Err(Reason::Pending), _)) => sleep(PAUSE).await,
                    Some((Err(reason), _)) => return Err(reason),
                }
            }
            Err(Reason::Pending)
        };
        let reason = reason.await;
        let lang = i18n::current_tag();
        let name = self.hosts.name(host);
        reason.map_err(|reason| match reason {
            Reason::Offline => about("latency-mutual-offline", "name", name.clone(), lang),
            Reason::NeedsAgent => about("latency-mutual-no-agent", "name", name.clone(), lang),
            Reason::NeedsUpdate => about("latency-mutual-old-agent", "name", name.clone(), lang),
            reason => without_agent(reason, None).map_or_else(String::new, |(id, _)| about(id, "host", name.clone(), lang)),
        })?;
        let list = async {
            let gate = self.lock().links.get(&host).ok_or(Refusal::Offline)?.gate.clone();
            let gate = gate.lock_owned().await;
            self.fresh(host, &gate).await
        };
        match list.await {
            Ok(state) => Ok(state.rows.into_iter().map(|row| row.target).collect()),
            Err(Refusal::Outdated) => Err(about("latency-mutual-old-agent", "name", name, lang)),
            Err(refusal) => Err(Text::new("latency-mutual-failure")
                .arg("name", Arg::Str(name))
                .arg("reason", Arg::Str(self.refusal(&refusal, host, lang)))
                .render(lang)),
        }
    }

    fn directions(&self, mutual: &Mutual) -> Vec<Direction> {
        let mut directions = Vec::new();
        for &start in &mutual.hosts {
            let list = mutual.lists.get(&start).and_then(|list| list.as_ref().ok());
            let mut held = list.cloned();
            for &end in mutual.hosts.iter().filter(|end| **end != start) {
                let Some(address) = self.hosts.profile(end, |profile| profile.host.clone()) else {
                    continue;
                };
                let target = LatencyTarget {
                    id: 0,
                    address,
                    host: Some(end.to_string()),
                    label: None,
                    method: RouteMethod::Icmp,
                    alert_loss: Some(LOSS),
                    alert_delay: None,
                };
                let state = match &mut held {
                    None => LatencyDirectionState::Skipped,
                    Some(held) if held.iter().any(|other| leads_to(other, end, &target.address)) => LatencyDirectionState::Present,
                    Some(held) if held.len() >= LATENCY_TARGETS => LatencyDirectionState::Skipped,
                    Some(held) => {
                        held.push(target.clone());
                        if mutual.failed.contains_key(&start) {
                            LatencyDirectionState::Failed
                        } else {
                            LatencyDirectionState::New
                        }
                    }
                };
                directions.push(Direction { start, end, state, target });
            }
        }
        directions
    }

    pub(super) fn mutual(&self, state: &State, lang: &str) -> Option<LatencyMutual> {
        use LatencyDirectionState::*;
        let mutual = state.mutual.as_ref()?;
        let number = |n: usize| Arg::Num(n as i64);
        let reading = mutual.reading > 0;
        let directions = if reading { Vec::new() } else { self.directions(mutual) };
        let count = |state| directions.iter().filter(|direction| direction.state == state).count();
        let (failed, skipped) = (count(Failed), count(Skipped));
        let new = count(New) + failed;
        let mut summary = Text::new(if skipped > 0 {
            "latency-mutual-summary-skipped"
        } else {
            "latency-mutual-summary"
        })
        .arg("all", number(directions.len()))
        .arg("new", number(new))
        .arg("old", number(count(Present)));
        if skipped > 0 {
            summary = summary.arg("skipped", number(skipped));
        }
        let full = |start: Uuid| {
            Text::new("latency-mutual-full")
                .arg("name", Arg::Str(self.hosts.name(start)))
                .arg("max", number(LATENCY_TARGETS))
                .render(lang)
        };
        let reason = |direction: &Direction| match direction.state {
            Skipped => match mutual.lists.get(&direction.start) {
                Some(Err(reason)) => Some(reason.clone()),
                _ => Some(full(direction.start)),
            },
            Failed => mutual.failed.get(&direction.start).cloned(),
            New | Present => None,
        };
        let mut reasons: Vec<String> = directions.iter().filter(|direction| direction.state == Skipped).filter_map(reason).collect();
        reasons.dedup();
        let row = |direction: &Direction| LatencyDirection {
            from: direction.start.to_string(),
            to: direction.end.to_string(),
            text: format!("{} → {}", self.hosts.name(direction.start), self.hosts.name(direction.end)),
            state: direction.state,
            state_text: text(
                match direction.state {
                    New => "latency-mutual-new",
                    Present => "latency-mutual-present",
                    Skipped => "latency-mutual-skipped",
                    Failed => "latency-mutual-failed",
                },
                lang,
            ),
            reason: reason(direction),
        };
        let busy = mutual.writing > 0;
        Some(LatencyMutual {
            title: Text::new("latency-mutual-title").arg("count", number(mutual.hosts.len())).render(lang),
            reading: reading.then(|| text("latency-mutual-reading", lang)),
            summary: if reading { String::new() } else { summary.render(lang) },
            reasons,
            note: Text::new("latency-mutual-note").arg("limit", Arg::Num(LOSS.into())).render(lang),
            rows: directions.iter().map(row).collect(),
            start: text(if failed > 0 { "ui-retry" } else { "ui-fw-add" }, lang),
            can_start: new > 0 && !busy,
            busy,
            done: (mutual.added > 0 && new == 0 && !busy).then(|| Text::new("latency-mutual-done").arg("count", number(mutual.added)).render(lang)),
        })
    }

    pub(super) fn start_mutual(self: &Arc<Self>, state: &mut State) {
        use LatencyDirectionState::{Failed, New};
        let Some(mutual) = state.mutual.as_ref().filter(|mutual| mutual.reading + mutual.writing == 0) else {
            return;
        };
        let mut writes: HashMap<Uuid, Vec<(Uuid, LatencyTarget)>> = HashMap::new();
        for direction in self.directions(mutual).into_iter().filter(|direction| matches!(direction.state, New | Failed)) {
            writes.entry(direction.start).or_default().push((direction.end, direction.target));
        }
        let serial = mutual.serial;
        if let Some(mutual) = &mut state.mutual {
            mutual.writing = writes.len();
            mutual.failed.clear();
        }
        for (start, new) in writes {
            let inner = self.clone();
            self.core.runtime.spawn(async move {
                let write = |targets: &mut Vec<LatencyTarget>| {
                    for (end, target) in &new {
                        if !targets.iter().any(|other| leads_to(other, *end, &target.address)) {
                            targets.push(target.clone());
                        }
                    }
                    if targets.len() > LATENCY_TARGETS { Err(Refusal::Full) } else { Ok(()) }
                };
                let result = inner.write(start, write).await;
                let list = if result.is_err() { inner.targets(start).await.ok() } else { None };
                inner.update_mutual(serial, |mutual| {
                    mutual.writing -= 1;
                    match result {
                        Ok(()) => {
                            mutual.added += new.len();
                            if let Some(Ok(list)) = mutual.lists.get_mut(&start) {
                                list.extend(new.into_iter().map(|(_, target)| target));
                            }
                        }
                        Err(refusal) => {
                            mutual.failed.insert(start, inner.refusal(&refusal, start, i18n::current_tag()));
                            if let Some(list) = list {
                                mutual.lists.insert(start, Ok(list));
                            }
                        }
                    }
                });
            });
        }
    }
}
