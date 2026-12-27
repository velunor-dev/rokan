//! The plugins on the hosts, and the work that puts one there.
//!
//! The list of the host whose management page is open is the one that page has: whichever of the two reads it last, both show
//! the same. Every other list is read when its host connects and when something here ended.
//! A list that shows a task nobody here follows gets a job without a `Plan`, so its end is noticed. If the output has ended
//! while the list still says it works, that job waits a second before another one looks again.
//!
//! A `Job` is one plugin on one host. Those of one confirmation run side by side and know nothing of each other. A job reads
//! the list again before it asks for anything: what was agreed to is only what was shown.
//! The upload is repeated once the line is back, the request is not. If its answer was lost, the list says whether it
//! was taken, and then the task is followed without knowing the number of its run (`send` answers `None`). `Unseen` is a
//! task that the agent works on while the line is gone. A host that was deleted (`stands`) is asked for nothing more.
//! A job that got no further than this app stays with its reason until it is repeated, or until the host shows another state
//! of the plugin. After the agent took over, the list says how it ended.
//! Ports are opened one after another after a success, each only while the plugin uses the number that was agreed to.
//! What was not opened is said beside the host until the next job there.

use std::sync::Arc;

use rokan_core::collect::manage::{ManageError, ManageRequest};
use rokan_core::collect::plugins::{InstalledPlugin, PluginChunk, PluginFault, PluginRows, PluginStarted, PluginState, PluginStep, PluginTask};
use rokan_core::ssh::{Line, ManageFault};
use rokan_plugin_core::manifest::Protocol;
use uuid::Uuid;

use super::{Inner, State};
use crate::activity::Event;
use crate::i18n::{Text, current, list};
use crate::manage::{Cause, FirewallOutcome, GuardedChange, ManageSystem, Refused};
use crate::plugins::errors::fault;
use crate::plugins::official::Bundle;
use crate::plugins::page::{QueryData, current_port};
use crate::plugins::ports::{PortState, moved, opening, port_name, port_state};
use crate::plugins::text::{line, name, paragraph};
use crate::plugins::{PluginText, say};
use crate::route::Reason;
use crate::talk::{Halt, PAUSE, Patience, Talk, ready};

pub(super) type List = Arc<Vec<InstalledPlugin>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Place {
    pub host: Uuid,
    pub ready: Result<Line, Reason>,
}

impl Place {
    pub fn pending(&self) -> bool {
        self.ready == Err(Reason::Pending)
    }
}

pub(super) enum Unread {
    Outdated,
    Failed(Text),
}

pub(super) struct Listed {
    line: Line,
    read: u64,
    managed: Option<List>,
    pub list: Option<List>,
    pub unread: Option<Unread>,
}

pub(super) struct Plan {
    pub bundle: Arc<Bundle>,
    pub task: PluginTask,
    pub entry: Option<InstalledPlugin>,
    pub version: Option<String>,
    pub ports: Vec<u32>,
    pub total: usize,
}

pub(super) struct Job {
    serial: u64,
    pub plan: Option<Arc<Plan>>,
    pub phase: Phase,
}

pub(super) enum Phase {
    Waiting,
    Running(PluginStep),
    Failed(Trouble),
    Left(Vec<Port>),
}

pub(super) enum Trouble {
    Changed,
    Upload,
    Refused(PluginFault),
    Said(String),
    Halt(Text),
    Unseen(Text),
}

pub(super) enum Port {
    Moved(u16, u16, Protocol),
    Shut(u16, Protocol),
}

enum End {
    Done,
    Failed,
    Other,
}

struct At {
    host: Uuid,
    id: String,
    serial: u64,
}

impl Job {
    pub fn active(&self) -> bool {
        matches!(self.phase, Phase::Waiting | Phase::Running(_))
    }

    pub fn repeatable(&self) -> bool {
        matches!(self.phase, Phase::Failed(Trouble::Upload | Trouble::Said(_) | Trouble::Halt(_)))
    }

    /// What the activity log says of a task that the agent has and that is still followed.
    pub fn sent(&self) -> Option<(&'static str, String)> {
        let plan = self.plan.as_ref().filter(|_| matches!(self.phase, Phase::Running(_)))?;
        Some(plan.label())
    }
}

impl Plan {
    fn label(&self) -> (&'static str, String) {
        let m = &self.bundle.package.manifest;
        let action = match self.task {
            PluginTask::Update => "plugin-task-label-update",
            _ => "plugin-task-label-install",
        };
        (action, format!("{} {}", name(m, &current()), line(&m.version)))
    }
}

impl Trouble {
    pub fn text(&self, plan: &Plan, host: &str, lang: &str) -> PluginText {
        let m = &plan.bundle.package.manifest;
        let said = |message| PluginText { message, detail: None };
        match self {
            Self::Changed => said(say("plugin-dialog-changed-detail", &[("name", &name(m, lang))], lang)),
            Self::Upload => said(say("plugin-dialog-upload", &[("host", host)], lang)),
            Self::Refused(refused) => fault(refused, &m.id, Some(m), lang),
            Self::Said(message) => PluginText {
                message: say("ui-manage-failed", &[], lang),
                detail: Some(paragraph(message)),
            },
            Self::Halt(text) | Self::Unseen(text) => said(text.render(lang)),
        }
    }
}

pub(super) fn left_ports(ports: &[Port], lang: &str) -> String {
    let mut notes: Vec<_> = ports
        .iter()
        .filter_map(|port| match port {
            Port::Moved(port, used, protocol) => Some(moved(*port, *used, *protocol, lang)),
            Port::Shut(..) => None,
        })
        .collect();
    let shut: Vec<_> = ports
        .iter()
        .filter_map(|port| match port {
            Port::Shut(port, protocol) => Some(port_name(*port, *protocol)),
            Port::Moved(..) => None,
        })
        .collect();
    if !shut.is_empty() {
        notes.push(say("plugin-port-stopped", &[("ports", &list(&shut, lang))], lang));
    }
    notes.join("\n")
}

pub(super) fn working(p: &InstalledPlugin) -> bool {
    matches!(p.state, PluginState::Installing | PluginState::Updating | PluginState::Uninstalling)
}

impl State {
    pub(super) fn entry(&self, host: Uuid, id: &str) -> Option<&InstalledPlugin> {
        self.listed.get(&host)?.list.as_ref()?.iter().find(|p| p.id == id)
    }

    pub(super) fn busy(&self, host: Uuid) -> bool {
        self.jobs.iter().any(|((at, _), job)| *at == host && job.active())
            || self
                .listed
                .get(&host)
                .and_then(|l| l.list.as_ref())
                .is_some_and(|list| list.iter().any(working))
    }

    fn take(&mut self, host: Uuid, list: List) {
        self.jobs.retain(|(at, id), job| {
            let entry = list.iter().find(|p| p.id == *id);
            *at != host
                || match &job.phase {
                    Phase::Waiting | Phase::Running(_) => true,
                    Phase::Failed(_) => job.plan.as_ref().is_some_and(|plan| plan.entry.as_ref() == entry),
                    Phase::Left(_) => entry.is_some(),
                }
        });
        if let Some(listed) = self.listed.get_mut(&host) {
            listed.list = Some(list);
            listed.unread = None;
        }
    }
}

impl Inner {
    pub(super) fn sync(self: &Arc<Self>, state: &mut State) -> bool {
        if !state.watching || self.core.unlocked().is_none() {
            return false;
        }
        let places: Vec<_> = self
            .hosts
            .ids()
            .into_iter()
            .filter(|&host| self.monitor.system(host) == ManageSystem::Linux)
            .map(|host| Place {
                host,
                ready: ready(&self.monitor, host),
            })
            .collect();
        for place in places.iter().filter(|place| place.pending()) {
            self.monitor.probe_management(place.host);
        }
        let mut changed = state.places != places;
        let line = |host| places.iter().find(|place| place.host == host).and_then(|place| place.ready.ok());
        state.listed.retain(|host, listed| line(*host) == Some(listed.line));
        for (host, line) in places.iter().filter_map(|place| Some((place.host, place.ready.ok()?))) {
            let managed = self.manage.listed_plugins(host);
            let new = !state.listed.contains_key(&host);
            let listed = state.listed.entry(host).or_insert(Listed {
                line,
                read: 0,
                managed: None,
                list: None,
                unread: None,
            });
            if let Some(list) = managed
                && listed.managed.as_ref().is_none_or(|old| !Arc::ptr_eq(old, &list))
            {
                listed.managed = Some(list.clone());
                state.take(host, list);
                changed = true;
            } else if new {
                self.read_later(state, host);
            }
        }
        state.places = places;
        let unfollowed: Vec<_> = state
            .listed
            .iter()
            .filter(|(host, _)| !state.jobs.iter().any(|((at, _), job)| at == *host && job.active()))
            .filter_map(|(host, listed)| Some((*host, listed.list.as_ref()?.iter().find(|p| working(p))?.clone())))
            .collect();
        for (host, p) in unfollowed {
            self.begin(state, host, p.id, None, Phase::Running(p.step.unwrap_or(PluginStep::Prepare)));
        }
        self.look_at_targets(state);
        self.recount(state);
        changed
    }

    pub(super) fn renew(self: &Arc<Self>, state: &mut State) {
        let known: Vec<_> = state.listed.keys().copied().collect();
        state.watching = true;
        self.sync(state);
        for host in known {
            self.read_later(state, host);
        }
    }

    fn read_later(self: &Arc<Self>, state: &State, host: Uuid) {
        let (inner, talk) = (self.clone(), self.talk(state));
        self.core.spawn(async move { inner.read(&talk, host).await });
    }

    async fn read(self: &Arc<Self>, talk: &Talk, host: Uuid) -> Result<List, Halt> {
        let turn = {
            let mut state = self.lock();
            let turn = state.next();
            if let Some(listed) = state.listed.get_mut(&host) {
                listed.read = turn;
            }
            turn
        };
        let found = talk.ask(host, ManageRequest::PluginList).await.map(List::new);
        self.edit(|inner, state| {
            if state.listed.get(&host).is_none_or(|listed| listed.read != turn) {
                return;
            }
            match &found {
                Ok(list) => state.take(host, list.clone()),
                Err(halt) => {
                    let unread = match halt {
                        Halt::Stopped => return,
                        halt if halt.outdated() => Unread::Outdated,
                        halt => Unread::Failed(inner.words(halt)),
                    };
                    if let Some(listed) = state.listed.get_mut(&host) {
                        (listed.list, listed.unread) = (None, Some(unread));
                    }
                }
            }
        });
        self.core.plugin_wake.notify_one();
        found
    }

    pub(super) fn words(&self, halt: &Halt) -> Text {
        halt.text(&self.hosts).unwrap_or_else(|| Text::new("manage-invalid"))
    }

    pub(super) fn begin(self: &Arc<Self>, state: &mut State, host: Uuid, id: String, plan: Option<Arc<Plan>>, phase: Phase) {
        let serial = state.next();
        let job = Job {
            serial,
            plan: plan.clone(),
            phase,
        };
        state.jobs.insert((host, id.clone()), job);
        let (inner, talk) = (self.clone(), self.talk(state));
        self.core.spawn(async move { inner.work(talk, At { host, id, serial }, plan).await });
    }

    pub(super) fn again(self: &Arc<Self>, state: &mut State, host: Uuid, id: String) {
        let plan = state
            .jobs
            .get(&(host, id.clone()))
            .filter(|job| job.repeatable())
            .and_then(|job| job.plan.clone());
        if let Some(plan) = plan {
            self.begin(state, host, id, Some(plan), Phase::Waiting);
        }
    }

    fn stands(&self, at: &At) -> bool {
        self.lock().jobs.get(&(at.host, at.id.clone())).is_some_and(|job| job.serial == at.serial)
    }

    fn job(self: &Arc<Self>, at: &At, change: impl FnOnce(&mut Job)) {
        self.edit(|_, state| {
            if let Some(job) = state.jobs.get_mut(&(at.host, at.id.clone())).filter(|job| job.serial == at.serial) {
                change(job);
            }
        });
    }

    async fn work(self: Arc<Self>, talk: Talk, at: At, plan: Option<Arc<Plan>>) {
        let mut run = None;
        if let Some(plan) = &plan {
            match self.send(&talk, &at, plan).await {
                Ok(started) => run = started,
                Err(trouble) => return self.job(&at, |job| job.phase = Phase::Failed(trouble)),
            }
            let (action, target) = plan.label();
            self.job(&at, |job| job.phase = Phase::Running(PluginStep::Prepare));
            self.record(at.host, Event::ManagementStarted { action, target });
            self.manage.renew_plugins(at.host);
        }
        let mut mine = false;
        let ours = |id: &str, number| id == at.id && run.is_none_or(|run| run == number);
        let end = talk.follow(at.host, ManageRequest::PluginView, |chunk: PluginChunk| {
            Ok(match chunk {
                PluginChunk::Started { run, id, .. } => {
                    mine = ours(&id, run);
                    (!mine).then_some(End::Other)
                }
                PluginChunk::Step { step } => {
                    self.job(&at, |job| job.phase = Phase::Running(step));
                    None
                }
                PluginChunk::Output { .. } => None,
                PluginChunk::Done { run, id, failure, .. } if ours(&id, run) => Some(if failure.is_none() { End::Done } else { End::Failed }),
                PluginChunk::Done { .. } | PluginChunk::Idle => Some(End::Other),
            })
        });
        let listed = match end.await {
            Ok(end) => self.read(&talk, at.host).await.map(|list| (end, list)),
            Err(halt @ (Halt::Stopped | Halt::Lost(_))) => Err(halt),
            Err(Halt::Refused(..)) => self.read(&talk, at.host).await.map(|list| (End::Other, list)),
        };
        let (end, list) = match listed {
            Ok(listed) => listed,
            Err(Halt::Stopped) => return,
            Err(halt) => return self.unseen(&at, plan.as_deref(), self.words(&halt)),
        };
        let entry = list.iter().find(|p| p.id == at.id);
        if entry.is_some_and(working) && talk.pause(PAUSE).await.is_err() {
            return;
        }
        let mut left = vec![];
        if let Some(plan) = &plan {
            let current = entry.filter(|p| p.state == PluginState::Installed).and_then(|p| p.current.as_ref());
            let failed = matches!(end, End::Failed) || current.is_none_or(|r| r.sha256 != plan.bundle.sha256);
            let (action, target) = plan.label();
            self.record(at.host, Event::Management { action, target, failed });
            if !failed && !plan.ports.is_empty() && self.stands(&at) {
                left = self.open_ports(&talk, &at, plan).await;
            }
        }
        self.end(&at, (!left.is_empty()).then_some(Phase::Left(left)));
    }

    fn unseen(self: &Arc<Self>, at: &At, plan: Option<&Plan>, text: Text) {
        if let Some(plan) = plan {
            let (action, target) = plan.label();
            self.record(at.host, Event::ManagementInterrupted { action, target });
        }
        self.end(at, plan.map(|_| Phase::Failed(Trouble::Unseen(text))));
    }

    fn end(self: &Arc<Self>, at: &At, phase: Option<Phase>) {
        self.edit(|_, state| {
            let key = (at.host, at.id.clone());
            match state.jobs.get_mut(&key).filter(|job| job.serial == at.serial).zip(Some(phase)) {
                Some((job, Some(phase))) => job.phase = phase,
                Some((_, None)) => _ = state.jobs.remove(&key),
                None => {}
            }
        });
        self.core.plugin_wake.notify_one();
    }

    async fn send(self: &Arc<Self>, talk: &Talk, at: &At, plan: &Plan) -> Result<Option<u64>, Trouble> {
        let host = at.host;
        let (line, upload) = loop {
            let line = talk.line(host).await.map_err(|halt| self.trouble(halt))?;
            match self.core.backend.upload(host, line, plan.bundle.bytes.clone()).await {
                Ok(upload) => break (line, upload),
                Err(_) if talk.cut(host, line, &Refused::new(Cause::Fault(ManageFault::Unavailable))).await => {}
                Err(_) => return Err(Trouble::Upload),
            }
        };
        let request = ManageRequest::PluginInstall {
            path: upload.path.clone(),
            sha256: plan.bundle.sha256.clone(),
            source: plan.bundle.origin,
            scripts_ok: plan.bundle.scripts(),
            expected_sha256: plan
                .entry
                .as_ref()
                .and_then(|p| p.current.as_ref().or(p.target.as_ref()))
                .map(|r| r.sha256.clone()),
            source_version: plan.version.clone(),
        };
        let sent = self.ask(talk, at, plan, request).await;
        let backend = self.core.backend.clone();
        self.core.spawn(async move { backend.remove_upload(host, line, upload).await });
        sent
    }

    fn trouble(&self, halt: Halt) -> Trouble {
        let Halt::Refused(
            _,
            Refused {
                cause: Cause::Agent(error), ..
            },
        ) = &halt
        else {
            return Trouble::Halt(self.words(&halt));
        };
        match error {
            ManageError::Failed { message } => Trouble::Said(message.clone()),
            ManageError::Plugin {
                fault: PluginFault::State { .. },
            } => Trouble::Changed,
            ManageError::Plugin { fault } => Trouble::Refused(fault.clone()),
            _ => Trouble::Halt(self.words(&halt)),
        }
    }

    async fn ask(&self, talk: &Talk, at: &At, plan: &Plan, request: ManageRequest) -> Result<Option<u64>, Trouble> {
        let host = at.host;
        let unchanged = async || {
            let list: Vec<InstalledPlugin> = talk.ask(host, ManageRequest::PluginList).await.map_err(|halt| self.trouble(halt))?;
            Ok::<_, Trouble>(list.iter().find(|p| p.id == at.id) == plan.entry.as_ref())
        };
        if !unchanged().await? || !self.stands(at) {
            return Err(Trouble::Changed);
        }
        let patience = Patience::new();
        let refused = loop {
            let line = talk.line(host).await.map_err(|halt| self.trouble(halt))?;
            let refused = if self.manage.plugin_refusal(host, &at.id).is_some() {
                Refused::new(Cause::Fault(ManageFault::Busy))
            } else {
                match talk
                    .guarded(host, line, async |guarded| guarded.write::<PluginStarted>(request.clone()).await)
                    .await
                {
                    Ok(started) => return Ok(Some(started.run)),
                    Err(refused) => refused,
                }
            };
            if !patience.busy(&refused).await {
                break refused;
            }
        };
        let lost = matches!(
            refused.cause,
            Cause::Stopped | Cause::Fault(ManageFault::Timeout | ManageFault::Unavailable) | Cause::Agent(ManageError::Timeout)
        );
        if lost {
            talk.pause(PAUSE).await.map_err(|halt| self.trouble(halt))?;
            if !unchanged().await? {
                return Ok(None);
            }
        }
        Err(self.trouble(Halt::Refused(host, refused)))
    }

    async fn open_ports(&self, talk: &Talk, at: &At, plan: &Plan) -> Vec<Port> {
        let m = &plan.bundle.package.manifest;
        let mut left = vec![];
        let chosen: Vec<_> = plan.ports.iter().filter_map(|index| m.ports.get(*index as usize)).collect();
        for (i, port) in chosen.iter().enumerate() {
            let shut = || chosen[i..].iter().map(|port| Port::Shut(port.port, port.protocol));
            let used = match port.current.as_ref().and_then(|from| m.query(from.split_once('.')?.0)) {
                None => Some(port.port),
                Some(query) => {
                    let request = ManageRequest::PluginQuery {
                        id: at.id.clone(),
                        query: query.id.clone(),
                    };
                    let rows = talk.ask::<PluginRows>(at.host, request).await.ok();
                    let data = rows.map(|rows| QueryData::new(m, query, rows, 0, 0));
                    current_port(port, |_| data.as_ref())
                }
            };
            let (Some(used), Ok(firewall)) = (used, talk.firewall(at.host).await) else {
                left.extend(shut());
                break;
            };
            if used != port.port {
                left.push(Port::Moved(port.port, used, port.protocol));
                continue;
            }
            if matches!(port_state(&firewall, used, port.protocol).0, PortState::Open | PortState::Limited) {
                continue;
            }
            let opened = match opening(&firewall, used, port.protocol) {
                Some(change) => self.open_port(talk, at.host, GuardedChange::Firewall { change }).await,
                None => false,
            };
            if !opened {
                left.extend(shut());
                break;
            }
        }
        left
    }

    async fn open_port(&self, talk: &Talk, host: Uuid, change: GuardedChange) -> bool {
        let (Ok(link), Ok(line)) = (talk.link(host).await, talk.line(host).await) else {
            return false;
        };
        let result = talk.guarded(host, line, async |guarded| guarded.apply(change, link, false, None).await).await;
        matches!(result, Ok(FirewallOutcome::Applied))
    }
}
