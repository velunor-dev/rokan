//! A run is one side of a test and has a number. Aborting its task is not enough: on another thread it can be
//! about to write, so an update counts only while its number is the current one.
//!
//! `Backend::local_route` ends when its receiver is dropped, and its last update may be a failure. `manage`
//! does the same. An agent that does not know the request refuses it before the first frame. One that answers in
//! an older form is told by a frame that cannot be read, which need not be the first one. A server that was taken
//! over can send any numbers: a report that the probe never makes counts as such a frame, so hints and rows
//! need not check the numbers.
//!
//! A `Round` ends when a place, the method or the port changes or the test starts again. Its ten minutes begin with
//! the first run and hold for both sides. What it learned about the address of this computer goes with it. An agent
//! that does not fit is looked at again once for each connection, or a refusal by a current one would never end.
//! After that its side waits until the monitor knows something else about that agent than when the run began.
//!
//! The watcher tells the listener at most four times a second and once a second for the clock. It also starts
//! a side whose host became ready and stops both when the time is over.

use super::hints::{Reach, reach};
use super::{Inner, Open, Plan, RouteSide, SIDES, State, Target};
use crate::app::ModelId;
use crate::backend::AgentInfo;
use rokan_core::collect::manage::{ManageReply, ManageRequest};
use rokan_core::collect::route::{FARTHEST, HOP_ADDRESSES, IpFamily, RouteFault, RouteHop, RouteMethod, RouteReport, RouteRequest, RouteUpdate};
use rokan_core::ssh::{Line, ManageFault};
use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio::time::{Instant, interval, sleep};
use uuid::Uuid;

const CLOCK: Duration = Duration::from_secs(1);
const PAUSE: Duration = Duration::from_millis(250);
pub(super) const LIMIT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Running,
    Stopped,
    Over,
    Lost,
    Failed(RouteFault),
    Busy,
    Outdated,
    NoAddress,
}

pub(super) struct Run {
    pub(super) number: u64,
    pub(super) target: String,
    pub(super) method: RouteMethod,
    pub(super) phase: Phase,
    pub(super) report: Option<RouteReport>,
    agent: Option<AgentInfo>,
}

#[derive(Default)]
pub(super) struct Round {
    started: Option<Instant>,
    pub(super) ended: Option<Duration>,
    pub(super) stopped: bool,
    pub(super) told: bool,
    pub(super) own: Vec<IpAddr>,
    looked: Vec<Line>,
    over: bool,
    tasks: Tasks,
}

impl Round {
    pub(super) fn elapsed(&self) -> Duration {
        self.started.map_or(Duration::ZERO, |started| started.elapsed().min(LIMIT))
    }

    pub(super) fn left(&self) -> bool {
        self.elapsed() < LIMIT
    }
}

impl Open {
    pub(super) fn stop(&mut self) {
        self.round.stopped = true;
        self.round.tasks = Tasks::default();
        for side in SIDES {
            self.finish(side, Phase::Stopped);
        }
    }

    fn finish(&mut self, side: RouteSide, phase: Phase) {
        if let Some(run) = &mut self.runs[side as usize]
            && run.phase == Phase::Running
        {
            run.phase = phase;
            self.round.ended = Some(self.round.elapsed());
        }
    }
}

#[derive(Default)]
pub(crate) struct Tasks(Vec<AbortHandle>);

impl Tasks {
    pub(crate) fn one(runtime: &Handle, work: impl Future<Output = ()> + Send + 'static) -> Self {
        Self(vec![runtime.spawn(work).abort_handle()])
    }

    fn add(&mut self, runtime: &Handle, work: impl Future<Output = ()> + Send + 'static) {
        self.0.retain(|task| !task.is_finished());
        self.0.push(runtime.spawn(work).abort_handle());
    }
}

impl Drop for Tasks {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

fn sound(update: &RouteUpdate) -> bool {
    let RouteUpdate::Report(report) = update else { return true };
    let possible = |(ttl, hop): (u8, &RouteHop)| hop.ttl == ttl && hop.received.checked_add(hop.lost).is_some() && hop.addresses.len() <= HOP_ADDRESSES;
    report.hops.len() <= usize::from(FARTHEST) && (1..).zip(&report.hops).all(possible)
}

impl Inner {
    pub(super) fn start(self: &Arc<Self>, state: &mut State) {
        let Some(open) = &mut state.open else { return };
        let names: Vec<_> = open.chosen().filter_map(|id| Some((id, self.hosts.known(id)?))).collect();
        open.hosts.extend(names);
        open.round = Round::default();
        self.ask(open);
        self.launch(state, &SIDES);
    }

    fn ask(&self, open: &Open) {
        open.chosen().for_each(|id| self.monitor.probe_management(id));
    }

    pub(super) fn launch(self: &Arc<Self>, state: &mut State, sides: &[RouteSide]) {
        let Some(open) = &mut state.open else { return };
        let mut plans = [None, None];
        for &side in sides {
            let slot = &mut open.runs[side as usize];
            *slot = None;
            let Ok(plan) = self.plan(open, side) else { continue };
            state.serial += 1;
            open.runs[side as usize] = Some(Run {
                number: state.serial,
                target: match &plan.to {
                    Target::Computer { .. } => String::new(),
                    Target::Host { address, .. } | Target::Address(address) => address.clone(),
                },
                method: plan.method,
                phase: Phase::Running,
                report: None,
                agent: plan.from.and_then(|(id, _)| self.monitor.agent_details(id).1),
            });
            plans[side as usize] = Some((state.serial, plan));
        }
        if plans.iter().all(Option::is_none) {
            return;
        }
        let lines = open.chosen().filter_map(|id| Some((id, self.monitor.management(id)?.0))).collect();
        open.round.started.get_or_insert_with(Instant::now);
        open.round.tasks.add(&self.core.runtime, self.clone().drive(lines, plans));
    }

    async fn drive(self: Arc<Self>, lines: Vec<(Uuid, Line)>, plans: [Option<(u64, Plan)>; 2]) {
        let number = plans.iter().flatten().map(|(number, _)| *number).next().unwrap_or_default();
        let mut clients = HashMap::new();
        for (host, line) in lines {
            let link = self.core.backend.ssh_link(host, line).await;
            let Some(client) = link.and_then(|link| link.client.parse::<IpAddr>().ok()) else {
                continue;
            };
            let client = client.to_canonical();
            clients.insert(host, client);
            self.update(number, |open, _| {
                if self.direct(host) {
                    open.round.told = true;
                    open.round.own.extend(Some(client).filter(|ip| reach(*ip) == Reach::Public));
                }
            });
        }
        let clients = &clients;
        let [out, back] = plans.map(|plan| async {
            if let Some((number, plan)) = plan {
                self.run(number, plan, clients).await;
            }
        });
        tokio::join!(out, back);
    }

    async fn run(&self, number: u64, plan: Plan, clients: &HashMap<Uuid, IpAddr>) {
        let Some(target) = self.target(number, &plan.to, clients) else { return };
        let from = plan.from;
        let phase = match (target, from) {
            (None, _) => Phase::NoAddress,
            (Some((target, family)), from) => {
                let request = RouteRequest {
                    target,
                    method: plan.method,
                    family,
                };
                match from {
                    None => self.local(number, request).await,
                    Some((host, line)) => self.remote(number, host, line, request).await,
                }
            }
        };
        self.update(number, |open, side| {
            open.round.stopped |= phase == Phase::Over;
            open.finish(side, phase);
            if let (Phase::Outdated, Some((host, line))) = (phase, from)
                && !open.round.looked.contains(&line)
                && self.monitor.look_again(host, line)
            {
                open.round.looked.push(line);
                open.runs[side as usize] = None;
            }
        });
        self.fresh.notify_one();
    }

    fn target(&self, number: u64, to: &Target, clients: &HashMap<Uuid, IpAddr>) -> Option<Option<(String, Option<IpFamily>)>> {
        self.update(number, |open, side| {
            let (target, family) = match to {
                Target::Address(text) => (text.clone(), None),
                Target::Computer { seen_by } => (clients.get(seen_by)?.to_string(), None),
                Target::Host { id, address } => {
                    let seen = clients.get(id).filter(|_| self.direct(*id));
                    let family = seen.map(|ip| if ip.is_ipv4() { IpFamily::V4 } else { IpFamily::V6 });
                    (address.clone(), family)
                }
            };
            if let Some(run) = &mut open.runs[side as usize] {
                run.target.clone_from(&target);
            }
            Some((target, family))
        })
    }

    async fn local(&self, number: u64, request: RouteRequest) -> Phase {
        let (updates, mut inbox) = mpsc::channel(1);
        let read = async move {
            let mut fault = None;
            while let Some(update) = inbox.recv().await {
                fault = self.receive(number, update);
            }
            fault
        };
        let ((), fault) = tokio::join!(self.core.backend.local_route(request, updates), read);
        fault.map_or(Phase::Over, Phase::Failed)
    }

    async fn remote(&self, number: u64, host: Uuid, line: Line, request: RouteRequest) -> Phase {
        let (updates, mut inbox) = mpsc::channel::<Vec<u8>>(1);
        let read = async move {
            let (mut any, mut fault) = (false, None);
            while let Some(body) = inbox.recv().await {
                match ManageReply::decode(&body) {
                    Ok(ManageReply::Data { data, .. }) if sound(&data) => fault = self.receive(number, data),
                    Ok(ManageReply::Error(_)) => return (any, Err(ManageFault::Invalid)),
                    _ => return (false, Err(ManageFault::Invalid)),
                }
                any = true;
            }
            (any, Ok(fault))
        };
        let request = ManageRequest::RouteTest { route: request };
        let call = self.core.backend.manage(host, line, request, Some(updates));
        let (result, (any, read)) = tokio::join!(call, read);
        match result.and(read) {
            Ok(Some(fault)) => Phase::Failed(fault),
            Ok(None) => Phase::Over,
            Err(ManageFault::Busy) => Phase::Busy,
            Err(ManageFault::Invalid | ManageFault::NeedsUpdate) if !any => Phase::Outdated,
            Err(_) => Phase::Lost,
        }
    }

    pub(super) fn receive(&self, number: u64, update: RouteUpdate) -> Option<RouteFault> {
        match update {
            RouteUpdate::Failed(fault) => Some(fault),
            RouteUpdate::Report(report) => {
                self.update(number, |open, side| {
                    open.names.learn(&report);
                    if let Some(run) = &mut open.runs[side as usize] {
                        run.report = Some(report);
                    }
                });
                self.fresh.notify_one();
                None
            }
        }
    }

    fn update<T>(&self, number: u64, update: impl FnOnce(&mut Open, RouteSide) -> T) -> Option<T> {
        let mut state = self.state.lock().unwrap();
        let open = state.open.as_mut()?;
        let current = |side: &RouteSide| open.runs[*side as usize].as_ref().is_some_and(|run| run.number == number);
        let side = SIDES.into_iter().find(current)?;
        Some(update(open, side))
    }

    pub(super) async fn watch(self: Arc<Self>) {
        self.load().await;
        let mut clock = interval(CLOCK);
        loop {
            let tell = tokio::select! {
                _ = clock.tick() => self.tick(),
                () = self.fresh.notified() => true,
            };
            if tell {
                self.core.notify_only(ModelId::Route);
                sleep(PAUSE).await;
            }
        }
    }

    fn tick(self: &Arc<Self>) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(open) = &mut state.open else { return false };
        self.ask(open);
        let connected = self.monitor.connected().into_iter().map(|(id, _)| (id, self.ready(id))).collect();
        let mut changed = std::mem::replace(&mut open.connected, connected) != open.connected;
        let agents = SIDES.map(|side| open.ends(side).0.host().map(|id| self.monitor.installation(id)).unwrap_or_default());
        changed |= std::mem::replace(&mut open.agents, agents) != open.agents;
        if !open.round.left() && !std::mem::replace(&mut open.round.over, true) {
            open.stop();
            changed = true;
        }
        let mut ready = Vec::new();
        for side in SIDES {
            let planned = self.plan(open, side).is_ok();
            let from = open.ends(side).0.host();
            let slot = &mut open.runs[side as usize];
            if let Some(run) = slot
                && run.phase == Phase::Outdated
                && from.is_some_and(|id| self.ready(id).is_err() || run.agent != self.monitor.agent_details(id).1)
            {
                *slot = None;
            }
            if planned && slot.is_none() && !open.round.stopped {
                ready.push(side);
            }
        }
        if !ready.is_empty() {
            self.launch(&mut state, &ready);
            changed = true;
        }
        changed || state.open.as_ref().is_some_and(Open::running)
    }
}
