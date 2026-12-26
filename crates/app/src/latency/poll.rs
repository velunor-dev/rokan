//! Asks the agents. A request opens a channel to the agent of its own, so a host is asked for one thing at a time:
//! whoever asks holds the gate of its link. A link lives as long as the connection it belongs to.
//!
//! Only the minutes after the last one held are asked for. An answer about another revision of the targets, from a
//! clock that was set back, or of a history whose epoch changed does not fit to what is held: it is asked for whole
//! and shown once that answer is there. A list that was whole anyway is taken, only the histories are read again.
//!
//! A history that could not be read is tried again after a minute. What it held is dropped if it had to be read whole,
//! because it may be of another target or another time.
//!
//! A host is lost when the last request failed or none can be made, and the newest answer is older than three minutes.
//! One failure is not enough, although a host without targets had no answer for five minutes by then.
//!
//! After a lock the alerts are there before the links are. They stay until the first answer judges them, or for ten
//! minutes if none comes.
//!
//! A host that was deleted can still be connected. It is left out like one that is not.
//!
//! An agent that does not know the request is looked at again once for each connection, which may also update it.
//! After that it is asked when the monitor knows something else about it than at the refusal.
//!
//! The clock of a server is not that of this computer. The difference is measured with every answer and kept while
//! it changes by a few seconds, or the times on a chart would move with each delay of the network.
//!
//! The matrix asks each host once a minute, as its averages change no faster.
//!
//! The loop runs once a second while a host is connected and otherwise only when the core wakes it.

use super::alerts::Crossing;
use super::{Inner, LatencyRange, State};
use crate::activity::Event;
use crate::app::ModelId;
use crate::backend::AgentInfo;
use crate::i18n::Text;
use crate::manage::{ManageFailure, decode, fault_key};
use crate::monitor;
use crate::route::{Reason, ready};
use rokan_core::collect::latency::{LatencyHistory, LatencyLayer, LatencyPoint, LatencyState};
use rokan_core::collect::manage::ManageRequest;
use rokan_core::ssh::{Line, ManageFault};
use serde::de::DeserializeOwned;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::{Mutex as Gate, OwnedMutexGuard};
use tokio::time::{Instant, sleep};
use uuid::Uuid;

const CLOCK: Duration = Duration::from_secs(1);
const SHOWN: Duration = Duration::from_secs(10);
const WATCHED: Duration = Duration::from_secs(60);
const IDLE: Duration = Duration::from_secs(300);
const HOUR: u64 = 3600;
const DRIFT: i64 = 5;
const LOST: Duration = Duration::from_secs(180);
const UNJUDGED: Duration = Duration::from_secs(600);

pub(super) type Key = (Uuid, u32, bool);
type Agent = (Result<Line, Reason>, (u64, bool, Option<Text>));

pub(super) struct Link {
    pub(super) line: Line,
    pub(super) gate: Arc<Gate<()>>,
    pub(super) agent: Agent,
    pub(super) refused: Option<Option<AgentInfo>>,
    pub(super) failure: Option<&'static str>,
    pub(super) lost: bool,
    pub(super) error: Option<String>,
    pub(super) state: Option<LatencyState>,
    pub(super) offset: i64,
    looked: bool,
    failing: bool,
    answered: Instant,
    asked: Option<Instant>,
    due: bool,
    whole: bool,
}

#[derive(Default)]
pub(super) struct History {
    pub(super) loaded: bool,
    pub(super) failure: Option<&'static str>,
    pub(super) now: u64,
    pub(super) points: Vec<LatencyPoint>,
    epoch: u64,
    asked: Option<Instant>,
    whole: bool,
}

pub(super) enum Fault {
    Outdated,
    Conflict,
    Failed(&'static str),
}

impl State {
    pub(super) fn ask(&mut self, host: Uuid) {
        if let Some(link) = self.links.get_mut(&host) {
            link.due = true;
        }
    }

    pub(super) fn link(&mut self, host: Uuid, gate: &OwnedMutexGuard<()>) -> Option<&mut Link> {
        let link = self.links.get_mut(&host);
        link.filter(|link| Arc::ptr_eq(&link.gate, OwnedMutexGuard::mutex(gate)))
    }

    fn wanted(&self) -> Vec<Key> {
        let shown = |(&host, &(id, range)): (&Uuid, &(u32, LatencyRange))| {
            (range != LatencyRange::Hour && self.claims.contains_key(&host)).then_some((host, id, range == LatencyRange::Quarter))
        };
        self.open.iter().filter_map(shown).collect()
    }

    fn watches(&self, host: Uuid) -> bool {
        self.matrix || self.mutual.as_ref().is_some_and(|mutual| mutual.hosts.contains(&host))
    }

    pub(super) fn renew(&mut self, host: Uuid) {
        if let Some(link) = self.links.get_mut(&host) {
            (link.due, link.whole) = (true, true);
        }
        self.renew_histories(host);
    }

    fn renew_histories(&mut self, host: Uuid) {
        for (_, history) in self.histories.iter_mut().filter(|(key, _)| key.0 == host) {
            (history.asked, history.whole) = (None, true);
        }
    }
}

impl Link {
    fn new(line: Line, agent: Agent) -> Self {
        Self {
            line,
            gate: Arc::default(),
            agent,
            refused: None,
            failure: None,
            lost: false,
            error: None,
            state: None,
            offset: 0,
            looked: false,
            failing: false,
            answered: Instant::now(),
            asked: None,
            due: false,
            whole: true,
        }
    }

    fn period(&self, claimed: bool, watched: bool) -> Duration {
        match &self.state {
            _ if claimed => SHOWN,
            Some(state) if state.rows.is_empty() && !watched && self.failure.is_none() => IDLE,
            _ => WATCHED,
        }
    }

    fn newest(&self) -> u64 {
        let rows = self.state.iter().flat_map(|state| &state.rows);
        rows.filter_map(|row| Some(row.recent.last()?.at)).max().unwrap_or(0)
    }

    fn fits(&self, new: &LatencyState) -> bool {
        self.state.as_ref().is_none_or(|old| old.revision == new.revision && old.now <= new.now)
    }

    fn merge(&mut self, mut new: LatencyState, whole: bool) {
        if let Some(old) = self.state.as_mut().filter(|_| !whole) {
            for (row, old) in new.rows.iter_mut().zip(&mut old.rows) {
                let added = std::mem::replace(&mut row.recent, std::mem::take(&mut old.recent));
                row.recent.retain(|point| point.at + HOUR >= new.now - new.now % 60);
                row.recent.extend(added);
            }
        }
        let offset = (monitor::now() / 1000) as i64 - new.now as i64;
        if (offset - self.offset).abs() > DRIFT {
            self.offset = offset;
        }
        self.whole = false;
        self.state = Some(new);
    }
}

pub(super) async fn run(model: Weak<Inner>) {
    let Some(wake) = model.upgrade().map(|inner| inner.core.latency_wake.clone()) else {
        return;
    };
    loop {
        let Some(active) = model.upgrade().and_then(Inner::step) else { return };
        tokio::select! {
            () = wake.notified() => {}
            () = sleep(CLOCK), if active => {}
        }
    }
}

impl Inner {
    fn step(self: Arc<Self>) -> Option<bool> {
        if self.core.closed.load(Ordering::SeqCst) {
            return None;
        }
        if self.core.unlocked().is_none() {
            return Some(false);
        }
        let mut guard = self.lock();
        let state = &mut *guard;
        let mut connected = self.monitor.connected();
        connected.retain(|(id, _)| self.hosts.profile(*id, |_| ()).is_some());
        let before = state.links.len();
        state.links.retain(|id, link| {
            let kept = connected.contains(&(*id, link.line));
            if !kept {
                state.alerts.forget(*id);
            }
            kept
        });
        let mut changed = state.links.len() != before;
        let mut wanted = state.wanted();
        wanted.extend(self.chosen(state).map(|(host, id)| (host, id, false)));
        state.histories.retain(|key, _| wanted.contains(key) && state.links.contains_key(&key.0));
        for &(host, line) in &connected {
            let claimed = state.claims.contains_key(&host);
            let watched = state.watches(host);
            if claimed || watched {
                self.monitor.probe_management(host);
            }
            let agent = (ready(&self.monitor, host), self.monitor.installation(host));
            let link = state.links.entry(host).or_insert_with(|| {
                changed = true;
                Link::new(line, agent.clone())
            });
            if link.agent != agent {
                changed = true;
                link.due |= link.agent.0.is_err() && agent.0.is_ok();
                link.agent = agent;
            }
            let unasked = link.failing || link.refused.is_some() || link.agent.0.is_err();
            let lost = unasked && link.answered.elapsed() >= LOST;
            changed |= std::mem::replace(&mut link.lost, lost) != lost;
            if let Some(known) = &link.refused {
                if link.agent.0.is_ok() && *known != self.monitor.agent_details(host).1 {
                    (link.refused, link.due) = (None, true);
                } else {
                    link.looked = link.looked || self.monitor.look_again(host, line);
                    continue;
                }
            }
            if link.agent.0.is_err() {
                continue;
            }
            let list = link.due || link.asked.is_none_or(|at| at.elapsed() >= link.period(claimed, watched));
            let history = |key: &&Key| {
                let held = state.histories.get(*key);
                let every = if key.2 && held.is_some_and(|history| history.failure.is_none()) {
                    1800
                } else {
                    60
                };
                let asked = held.and_then(|history| history.asked);
                key.0 == host && asked.is_none_or(|at| at.elapsed() >= Duration::from_secs(every))
            };
            let key = wanted.iter().find(history).copied();
            if !list && key.is_none() {
                continue;
            }
            let Ok(gate) = link.gate.clone().try_lock_owned() else { continue };
            if list {
                (link.asked, link.due) = (Some(Instant::now()), false);
                let after = if link.whole { 0 } else { link.newest() };
                self.core.runtime.spawn(self.clone().list(host, line, after, gate));
            } else if let Some(key) = key {
                let history = state.histories.entry(key).or_default();
                history.asked = Some(Instant::now());
                let after = if history.whole {
                    0
                } else {
                    history.points.last().map_or(0, |point| point.at)
                };
                self.core.runtime.spawn(self.clone().history(key, line, after, gate));
            }
        }
        let enabled = self.core.settings.monitor_enabled();
        let clock = (monitor::now() / 1000) as i64;
        state.alerts.keep(|host| {
            let link = state.links.get(&host).filter(|_| enabled)?;
            match link.state {
                Some(_) => Some((clock - link.offset) as u64),
                None => (link.answered.elapsed() < UNJUDGED).then_some(0),
            }
        });
        let raised = state.alerts.list(|host| self.hosts.name(host), |target| self.target_name(target));
        drop(guard);
        self.monitor.raise_latency(raised);
        if changed {
            self.core.notify_only(ModelId::Latency);
        }
        Some(!connected.is_empty())
    }

    pub(super) async fn ask<T: DeserializeOwned>(&self, host: Uuid, line: Line, request: ManageRequest) -> Result<T, Fault> {
        let answer = self.core.backend.manage(host, line, request, None).await;
        let body = answer.map_err(|fault| match fault {
            ManageFault::Invalid | ManageFault::NeedsUpdate => Fault::Outdated,
            fault => Fault::Failed(fault_key(fault)),
        })?;
        match decode(&body) {
            Ok((data, _)) => Ok(data),
            Err((ManageFailure::Conflict { .. }, _)) => Err(Fault::Conflict),
            Err((_, key)) => Err(Fault::Failed(key)),
        }
    }

    async fn list(self: Arc<Self>, host: Uuid, line: Line, after: u64, gate: OwnedMutexGuard<()>) {
        let answer = self.ask(host, line, ManageRequest::LatencyList { after }).await;
        self.listed(host, &gate, answer, after == 0);
        drop(gate);
        self.changed();
    }

    pub(super) fn listed(&self, host: Uuid, gate: &OwnedMutexGuard<()>, answer: Result<LatencyState, Fault>, whole: bool) {
        let mut guard = self.lock();
        let state = &mut *guard;
        if state.link(host, gate).is_none() {
            return;
        }
        let Some(link) = state.links.get_mut(&host) else { return };
        match answer {
            Ok(new) => {
                (link.failure, link.failing, link.lost, link.answered) = (None, false, false, Instant::now());
                let fits = link.fits(&new);
                if !fits && !whole {
                    return state.renew(host);
                }
                link.merge(new, whole);
                if self.core.settings.monitor_enabled()
                    && let Some(new) = &link.state
                {
                    self.crossed(host, state.alerts.judge(host, new));
                }
                if let Some(&(id, _)) = state.open.get(&host)
                    && state.links[&host].row(id).is_none()
                {
                    state.open.remove(&host);
                }
                if !fits {
                    state.renew_histories(host);
                }
            }
            Err(fault) => self.failed(link, host, &fault),
        }
    }

    fn crossed(&self, host: Uuid, crossed: Vec<Crossing>) {
        let mut recorded = false;
        for Crossing { target, delay, raised } in crossed {
            let target = self.target_name(&target);
            let detail = raised.then(|| Text::new("activity-detail-alert"));
            recorded |= self
                .core
                .record(Event::Latency { delay, raised, target }, Some((host, self.hosts.name(host))), None, detail);
        }
        if recorded {
            self.core.notify(ModelId::Activity);
        }
    }

    pub(super) fn failed(&self, link: &mut Link, host: Uuid, fault: &Fault) {
        match fault {
            Fault::Outdated => link.refused = Some(self.monitor.agent_details(host).1),
            Fault::Failed(key) => link.failing = link.failure.replace(key).is_some(),
            Fault::Conflict => {}
        }
    }

    async fn history(self: Arc<Self>, key: Key, line: Line, after: u64, gate: OwnedMutexGuard<()>) {
        let (host, id, coarse) = key;
        let layer = if coarse { LatencyLayer::Coarse } else { LatencyLayer::Fine };
        let answer = self.ask::<LatencyHistory>(host, line, ManageRequest::LatencyHistory { id, layer, after }).await;
        {
            let mut state = self.lock();
            if state.link(host, &gate).is_none() {
                return;
            }
            let Some(history) = state.histories.get_mut(&key) else { return };
            match answer {
                Ok(new) if after > 0 && new.epoch != history.epoch => (history.asked, history.whole) = (None, true),
                Ok(new) => {
                    if after == 0 {
                        history.points.clear();
                    }
                    history.points.extend(new.points);
                    let kept = new.now.saturating_sub(if coarse { 90 } else { 7 } * 24 * HOUR);
                    history.points.retain(|point| point.at >= kept);
                    (history.now, history.epoch) = (new.now, new.epoch);
                    (history.loaded, history.whole, history.failure) = (true, false, None);
                }
                Err(fault) => {
                    let key = if let Fault::Failed(key) = fault { key } else { "latency-needs-update" };
                    history.failure = Some(key);
                    if history.whole {
                        history.loaded = false;
                        history.points.clear();
                    }
                    if key == "manage-not-found" {
                        state.ask(host);
                    }
                }
            }
        }
        drop(gate);
        self.changed();
    }
}
