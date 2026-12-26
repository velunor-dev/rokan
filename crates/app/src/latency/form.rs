//! The dialog for one target, and every write of a list of targets.
//!
//! A write takes the list as it is held. When the agent has another one by then, the change is applied to that and
//! sent once more. An edited target that is no longer what the dialog was opened with is not overwritten: the dialog
//! says so, and `reload_form` takes the present one as the ground for what was typed. A target that is gone
//! meanwhile is then added. A deletion takes the target that was shown for the confirmation, and nothing that has
//! its ID by then but measures something else. After every write, also a failed one, the whole list is read again.
//!
//! A problem is shown once its field was left or saving was tried. The name of a saved host is never sent. The port
//! follows the SSH port of the chosen host until it is typed. A target of a host that is not saved here keeps its
//! host ID as long as no other is chosen.

use super::poll::Fault;
use super::view::{about, text, unit};
use super::{
    Inner, LatencyChoice, LatencyDeletion, LatencyField, LatencyForm, LatencyFormChange, LatencyFormLabels, LatencyFormTarget, LatencyProblem, State,
    canonical, same_address,
};
use crate::app::ModelId;
use crate::forwards::parse_port;
use crate::i18n::{self, Arg, Text};
use rokan_core::collect::latency::{LATENCY_TARGETS, LatencyState, LatencyTarget};
use rokan_core::collect::manage::ManageRequest;
use rokan_core::collect::route::RouteMethod;
use rokan_core::ssh::Line;
use std::net::IpAddr;
use std::sync::Arc;
use tokio::sync::OwnedMutexGuard;
use uuid::Uuid;

pub(super) const LOSS: u8 = 10;
const NAME: usize = 64;

#[derive(Clone, Copy, PartialEq)]
enum End {
    Open,
    Host(Uuid),
    Typed,
}

pub(super) struct Form {
    serial: u64,
    start: Uuid,
    before: Option<LatencyTarget>,
    end: End,
    address: String,
    name: String,
    tcp: bool,
    port: String,
    typed_port: bool,
    loss: (bool, String),
    delay: (bool, String),
    left: Vec<LatencyField>,
    saving: bool,
    error: Option<String>,
    found: Option<Option<LatencyTarget>>,
}

pub(super) enum Refusal {
    Offline,
    Full,
    Present,
    Conflict(Option<LatencyTarget>),
    Changed,
    Outdated,
    Failed(&'static str),
}

pub(super) fn same_place(a: &LatencyTarget, b: &LatencyTarget) -> bool {
    a.method == b.method && same_address(&a.address, &b.address)
}

fn untouched(a: &LatencyTarget, b: &LatencyTarget) -> bool {
    let rest = |target: &LatencyTarget| (target.host.clone(), target.label.clone(), target.alert_loss, target.alert_delay);
    same_place(a, b) && rest(a) == rest(b)
}

fn valid_address(address: &str) -> bool {
    let part = |part: &str| (1..=63).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
    let number = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    address.parse::<IpAddr>().is_ok() || (address.len() <= 253 && address.split('.').all(part) && !address.rsplit('.').next().is_some_and(number))
}

pub(super) fn add(targets: &mut Vec<LatencyTarget>, target: LatencyTarget) -> Result<(), Refusal> {
    if targets.iter().any(|other| same_place(other, &target)) {
        return Err(Refusal::Present);
    }
    if targets.len() >= LATENCY_TARGETS {
        return Err(Refusal::Full);
    }
    targets.push(target);
    Ok(())
}

impl Form {
    fn new(serial: u64, start: Uuid, before: Option<LatencyTarget>) -> Self {
        let mut form = Self {
            serial,
            start,
            before: None,
            end: End::Open,
            address: String::new(),
            name: String::new(),
            tcp: false,
            port: String::new(),
            typed_port: false,
            loss: (true, LOSS.to_string()),
            delay: (false, String::new()),
            left: Vec::new(),
            saving: false,
            error: None,
            found: None,
        };
        if let Some(target) = &before {
            let host = target.host.as_ref().and_then(|id| Uuid::parse_str(id).ok());
            form.end = host.map_or(End::Typed, End::Host);
            form.address.clone_from(&target.address);
            form.name = target.label.clone().unwrap_or_default();
            if let RouteMethod::Tcp { port } = target.method {
                (form.tcp, form.port, form.typed_port) = (true, port.to_string(), true);
            }
            form.loss = (target.alert_loss.is_some(), target.alert_loss.map_or_else(String::new, |loss| loss.to_string()));
            form.delay = (
                target.alert_delay.is_some(),
                target.alert_delay.map_or_else(String::new, |delay| delay.to_string()),
            );
        }
        form.before = before;
        form
    }

    fn change(&mut self, change: LatencyFormChange) {
        use LatencyFormChange::*;
        match change {
            Choose { connection } => {
                if let Ok(id) = Uuid::parse_str(&connection) {
                    self.end = End::Host(id);
                }
            }
            Type => {
                if self.end != End::Typed {
                    self.address.clear();
                    self.left.retain(|field| *field != LatencyField::Address);
                }
                self.end = End::Typed;
            }
            Address { text } => self.address = text,
            Name { text } => self.name = text.chars().filter(|c| !c.is_control()).take(NAME).collect(),
            Tcp { on } => self.tcp = on,
            Port { text } => (self.port, self.typed_port) = (text, true),
            AlertLoss { on } => self.loss.0 = on,
            Loss { text } => self.loss.1 = text,
            AlertDelay { on } => self.delay.0 = on,
            Delay { text } => self.delay.1 = text,
            Left { field } => self.left.push(field),
        }
    }
}

impl Inner {
    pub(super) fn open_form(&self, state: &mut State, start: Uuid, target: LatencyFormTarget) {
        let before = match &target {
            LatencyFormTarget::Edit { id } => {
                let Some(row) = state.links.get(&start).and_then(|link| link.row(*id)) else {
                    return;
                };
                Some(row.target.clone())
            }
            _ => None,
        };
        state.serial += 1;
        let mut form = Form::new(state.serial, start, before);
        if let LatencyFormTarget::Host { connection } = target {
            self.edit_form(&mut form, LatencyFormChange::Choose { connection });
        }
        state.form = Some(form);
    }

    pub(super) fn edit_form(&self, form: &mut Form, change: LatencyFormChange) {
        form.change(change);
        if !form.typed_port {
            form.port = match form.end {
                End::Host(id) => self.hosts.profile(id, |profile| profile.port.to_string()).unwrap_or_default(),
                _ => String::new(),
            };
        }
    }

    fn address(&self, form: &Form) -> String {
        match form.end {
            End::Host(id) => self.hosts.profile(id, |profile| profile.host.clone()).unwrap_or_else(|| form.address.clone()),
            _ => form.address.trim().into(),
        }
    }

    fn draft(&self, state: &State, form: &Form) -> (LatencyTarget, Vec<(LatencyField, &'static str)>) {
        use LatencyField::*;
        let mut problems = Vec::new();
        let port = parse_port(form.port.trim());
        let label = Some(form.name.trim()).filter(|name| !name.is_empty() && form.end == End::Typed);
        let loss = form.loss.1.trim().parse::<u8>().ok().filter(|loss| (1..=100).contains(loss));
        let delay = form.delay.1.trim().parse::<u32>().ok().filter(|delay| *delay > 0);
        let target = LatencyTarget {
            id: form.before.as_ref().map_or(0, |before| before.id),
            address: canonical(&self.address(form)),
            host: if let End::Host(id) = form.end { Some(id.to_string()) } else { None },
            label: label.map(str::to_owned),
            method: if form.tcp {
                RouteMethod::Tcp { port: port.unwrap_or(0) }
            } else {
                RouteMethod::Icmp
            },
            alert_loss: loss.filter(|_| form.loss.0),
            alert_delay: delay.filter(|_| form.delay.0),
        };
        let place = if form.end == End::Typed { Address } else { Target };
        let rows = state.links.get(&form.start).map_or(&[][..], |link| link.rows());
        if form.end == End::Typed && !valid_address(&target.address) {
            problems.push((Address, "latency-form-invalid-address"));
        } else if rows.iter().any(|row| row.target.id != target.id && same_place(&row.target, &target)) {
            problems.push((place, "latency-form-duplicate"));
        }
        if form.tcp && port.is_none() {
            problems.push((Port, "editor-port-invalid"));
        }
        if form.loss.0 && loss.is_none() {
            problems.push((Loss, "latency-form-invalid-loss"));
        }
        if form.delay.0 && delay.is_none() {
            problems.push((Delay, "latency-form-invalid-delay"));
        }
        (target, problems)
    }

    pub(super) fn form(&self, state: &State, lang: &str) -> Option<LatencyForm> {
        let form = state.form.as_ref()?;
        let (target, problems) = self.draft(state, form);
        let start = self.hosts.name(form.start);
        let mut hosts: Vec<_> = self
            .hosts
            .names()
            .into_iter()
            .filter(|(id, ..)| *id != form.start)
            .map(|(id, name, connected)| LatencyChoice {
                connection: id.to_string(),
                name,
                connected,
            })
            .collect();
        let chosen = target.host.clone();
        if let Some(id) = chosen.as_ref().filter(|id| hosts.iter().all(|host| host.connection != **id)) {
            hosts.push(LatencyChoice {
                connection: id.clone(),
                name: target.address.clone(),
                connected: false,
            });
        }
        let ssh = match form.end {
            End::Host(id) if form.tcp => self.hosts.profile(id, |profile| {
                let same = Some(profile.port) == parse_port(form.port.trim());
                same.then(|| profile.name.clone())
            }),
            _ => None,
        };
        Some(LatencyForm {
            title: text(if form.before.is_some() { "latency-form-edit" } else { "latency-form-add" }, lang),
            start: about("latency-form-start", "name", start.clone(), lang),
            save: text(if form.before.is_some() { "ui-save" } else { "ui-fw-add" }, lang),
            labels: LatencyFormLabels {
                target: text("latency-target", lang),
                choose: text("latency-form-choose", lang),
                typed: text("latency-form-type", lang),
                type_address: text("latency-form-type-open", lang),
                address: text("latency-form-address", lang),
                name: text("latency-form-name", lang),
                optional: text("latency-form-optional", lang),
                method: text("latency-form-method", lang),
                port: text("latency-form-port", lang),
                alerts: text("latency-form-alerts", lang),
                loss: text("latency-form-loss", lang),
                delay: text("latency-form-delay", lang),
                ms: unit(lang),
            },
            hosts,
            typed: form.end == End::Typed,
            chosen,
            address: form.address.clone(),
            name: form.name.clone(),
            tcp: form.tcp,
            port: form.port.clone(),
            alert_loss: form.loss.0,
            loss: form.loss.1.clone(),
            alert_delay: form.delay.0,
            delay: form.delay.1.clone(),
            can_save: form.end != End::Open && problems.is_empty() && !form.saving,
            changed: form.before.as_ref().filter(|_| problems.is_empty()).and_then(|before| {
                let place = if form.end == End::Typed {
                    LatencyField::Address
                } else {
                    LatencyField::Target
                };
                let (field, id) = match (before.method, target.method) {
                    _ if !same_address(&before.address, &target.address) => (place, "latency-form-address-changed"),
                    (RouteMethod::Tcp { port: a }, RouteMethod::Tcp { port: b }) if a != b => (LatencyField::Port, "latency-form-port-changed"),
                    (a, b) if a != b => (LatencyField::Method, "latency-form-method-changed"),
                    _ => return None,
                };
                Some(LatencyProblem { field, text: text(id, lang) })
            }),
            problems: problems
                .into_iter()
                .filter(|(field, id)| *id == "latency-form-duplicate" || form.left.contains(field))
                .map(|(field, id)| LatencyProblem { field, text: text(id, lang) })
                .collect(),
            ssh_note: ssh.flatten().map(|name| {
                Text::new("latency-form-ssh")
                    .arg("port", Arg::Str(form.port.trim().into()))
                    .arg("name", Arg::Str(name))
                    .render(lang)
            }),
            alert_note: about("latency-form-note", "name", start, lang),
            error: form.error.clone(),
            can_reload: form.found.is_some(),
            saving: form.saving,
        })
    }

    pub(super) fn save_form(self: &Arc<Self>, state: &mut State) {
        let Some(form) = &state.form else { return };
        let (target, problems) = self.draft(state, form);
        let ready = form.end != End::Open && problems.is_empty() && !form.saving;
        let (serial, start, before) = (form.serial, form.start, form.before.clone());
        let Some(form) = &mut state.form else { return };
        if !ready {
            form.left.extend(problems.into_iter().map(|(field, _)| field));
            return;
        }
        (form.saving, form.error, form.found) = (true, None, None);
        let inner = self.clone();
        self.core.runtime.spawn(async move {
            let write = |targets: &mut Vec<LatencyTarget>| {
                let Some(before) = &before else { return add(targets, target.clone()) };
                let found = targets.iter().position(|other| other.id == before.id);
                let Some(at) = found.filter(|at| untouched(&targets[*at], before)) else {
                    return Err(Refusal::Conflict(found.map(|at| targets[at].clone())));
                };
                if targets.iter().any(|other| other.id != target.id && same_place(other, &target)) {
                    return Err(Refusal::Present);
                }
                targets[at] = target.clone();
                Ok(())
            };
            let result = inner.write(start, write).await;
            let mut state = inner.lock();
            if let Some(form) = state.form.as_mut().filter(|form| form.serial == serial) {
                match result {
                    Ok(()) => state.form = None,
                    Err(refusal) => {
                        form.saving = false;
                        form.error = Some(inner.refusal(&refusal, start, i18n::current_tag()));
                        if let Refusal::Conflict(found) = refusal {
                            form.found = Some(found);
                        }
                    }
                }
            }
            drop(state);
            inner.core.notify_only(ModelId::Latency);
        });
    }

    pub(super) fn reload_form(form: &mut Form) {
        if let Some(found) = form.found.take() {
            (form.before, form.error) = (found, None);
        }
    }

    pub(super) fn refusal(&self, refusal: &Refusal, start: Uuid, lang: &str) -> String {
        match refusal {
            Refusal::Offline => about("route-offline", "host", self.hosts.name(start), lang),
            Refusal::Full => Text::new("latency-full").arg("max", Arg::Num(LATENCY_TARGETS as i64)).render(lang),
            Refusal::Present => text("latency-form-duplicate", lang),
            Refusal::Conflict(_) | Refusal::Changed => text("latency-conflict", lang),
            Refusal::Outdated => text("latency-needs-update", lang),
            Refusal::Failed(key) => text(key, lang),
        }
    }

    pub(super) async fn write(&self, host: Uuid, edit: impl Fn(&mut Vec<LatencyTarget>) -> Result<(), Refusal>) -> Result<(), Refusal> {
        let link = self.lock().links.get(&host).map(|link| (link.line, link.gate.clone()));
        let (line, gate) = link.ok_or(Refusal::Offline)?;
        let gate = gate.lock_owned().await;
        let result = self.exchange(host, line, &gate, edit).await;
        self.lock().renew(host);
        drop(gate);
        self.changed();
        result
    }

    async fn exchange(
        &self,
        host: Uuid,
        line: Line,
        gate: &OwnedMutexGuard<()>,
        edit: impl Fn(&mut Vec<LatencyTarget>) -> Result<(), Refusal>,
    ) -> Result<(), Refusal> {
        let mut held = {
            let mut state = self.lock();
            state.link(host, gate).ok_or(Refusal::Offline)?.state.clone()
        };
        let mut again = true;
        loop {
            let current = match held.take() {
                Some(current) => current,
                None => self.fresh(host, gate).await?,
            };
            let mut targets: Vec<_> = current.rows.into_iter().map(|row| row.target).collect();
            let before = targets.clone();
            let edited = edit(&mut targets);
            if edited.is_err() && again {
                again = false;
                continue;
            }
            edited?;
            if targets == before {
                return Ok(());
            }
            self.lock().link(host, gate).ok_or(Refusal::Offline)?;
            let request = ManageRequest::LatencySet {
                revision: current.revision,
                targets,
            };
            match self.ask::<LatencyState>(host, line, request).await {
                Ok(_) => return Ok(()),
                Err(Fault::Conflict) if again => again = false,
                Err(fault) => return Err(self.refused(host, gate, fault)),
            }
        }
    }

    pub(super) async fn fresh(&self, host: Uuid, gate: &OwnedMutexGuard<()>) -> Result<LatencyState, Refusal> {
        let line = self.lock().link(host, gate).ok_or(Refusal::Offline)?.line;
        let answer = self.ask(host, line, ManageRequest::LatencyList { after: u64::MAX }).await;
        answer.map_err(|fault| self.refused(host, gate, fault))
    }

    fn refused(&self, host: Uuid, gate: &OwnedMutexGuard<()>, fault: Fault) -> Refusal {
        match fault {
            Fault::Failed(key) => Refusal::Failed(key),
            Fault::Conflict => Refusal::Changed,
            Fault::Outdated => {
                if let Some(link) = self.lock().link(host, gate) {
                    self.failed(link, host, &fault);
                }
                Refusal::Outdated
            }
        }
    }

    pub(super) fn deletion(&self, state: &State, lang: &str) -> Option<LatencyDeletion> {
        let (_, target) = state.deleting.as_ref()?;
        Some(LatencyDeletion {
            title: about("latency-delete-title", "name", self.target_name(target), lang),
            text: text("latency-delete-text", lang),
        })
    }

    pub(super) fn delete(self: &Arc<Self>, host: Uuid, target: LatencyTarget) {
        let inner = self.clone();
        self.core.runtime.spawn(async move {
            let write = |targets: &mut Vec<LatencyTarget>| {
                let Some(at) = targets.iter().position(|other| other.id == target.id) else {
                    return Ok(());
                };
                if !same_place(&targets[at], &target) {
                    return Err(Refusal::Changed);
                }
                targets.remove(at);
                Ok(())
            };
            let result = inner.write(host, write).await;
            let mut state = inner.lock();
            if let Some(link) = state.links.get_mut(&host) {
                link.error = result.err().map(|refusal| inner.refusal(&refusal, host, i18n::current_tag()));
            }
            drop(state);
            inner.core.notify_only(ModelId::Latency);
        });
    }
}
