//! Reads the tunnels while the firewall page is open. Its host is asked whenever the page reads the firewall, and every
//! five seconds while the tab with the forwards is shown and there is a tunnel. Then the servers at the other ends are
//! asked too, every thirty seconds and as soon as something changed, if they are connected.
//!
//! The mark that a tunnel holds for its other server is known to the computer that made it, and the host it names can be
//! another server by now or not be connected. Until the other one is found by its key, every connected host is asked
//! once for its own. One that had none gets it with its first tunnel, so it is asked again when another tunnel appears.
//!
//! An answer belongs to the connection it was asked on. The last one stays when a later one fails. In `Seen`, `at` is
//! this computer's clock at the last answer that is no failure, in seconds, or 0. `changed` is when the tunnels were
//! last found to be others, and `appeared` when there was last one with a server that had none before, also at the
//! first answer. `looked` says that the agent did not know the request and was identified again, which is worth it once
//! on a line. An agent from before there were tunnels has none.
//!
//! While the topology is shown, every connected host is asked every thirty seconds, and all at once when it opens. Their
//! firewalls are read then too, which takes commands on the server, so that is done again only for a refresh, after a run
//! here, when the tunnels were found changed, when the topology opens again after more than a minute, or when the firewall
//! page has shown other forwards in between. It follows the answer about the tunnels, which bring forwards of their own: a
//! firewall that was read before the tunnels last changed does not say that one of theirs is missing. An agent that was
//! busy is asked again five seconds later. A host that lost its agent counts as one that could not be read, and one that
//! was deleted while it is connected is left alone.
//!
//! The names of the saved hosts that this computer connects to itself are resolved just as often, as soon as there is a
//! forward that could lead to one. A name behind a jump host or a proxy means something there, not here.
//!
//! The topology also says which hosts are connected, whether they can be asked and what system they have. The monitor finds
//! that out and tells other models, so the loop compares it.
//!
//! The loop runs once a second while the page or the topology is open and otherwise only when the core wakes it.

use super::graph::Saved;
use super::list::{carries, plain_forwards};
use super::{HostForwardKey, Inner, State};
use crate::backend::Backend;
use crate::i18n::{Arg, Text};
use crate::manage::{FirewallView, ForwardPage, decode, fault_key};
use crate::monitor;
use crate::route::{Reason, ready};
use rokan_core::collect::manage::{FirewallState, Forward, ManageRequest};
use rokan_core::collect::tunnel::{PublicKey, Side, TunnelState};
use rokan_core::ssh::{Line, ManageFault};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::time::{Instant, sleep};
use uuid::Uuid;

const CLOCK: Duration = Duration::from_secs(1);
const SHOWN: Duration = Duration::from_secs(5);
const OTHER: Duration = Duration::from_secs(30);
pub(super) const FRESH: Duration = Duration::from_secs(60);

pub(super) type Reading = (Instant, FirewallView);

pub(super) struct Seen {
    pub(super) state: Option<TunnelState>,
    pub(super) at: u64,
    pub(super) answered: Instant,
    pub(super) changed: Option<Instant>,
    pub(super) appeared: Option<Instant>,
    pub(super) failure: Option<Text>,
    firewall: Option<Reading>,
    firewall_failed: bool,
    firewall_due: Option<Instant>,
    firewall_asked: Option<Instant>,
    firewall_asking: bool,
    line: Line,
    asked: Option<Instant>,
    asking: bool,
    due: bool,
    looked: bool,
}

impl Seen {
    fn new(line: Line) -> Self {
        Self {
            state: None,
            at: 0,
            answered: Instant::now(),
            changed: None,
            appeared: None,
            failure: None,
            firewall: None,
            firewall_failed: false,
            firewall_due: Some(Instant::now()),
            firewall_asked: None,
            firewall_asking: false,
            line,
            asked: None,
            asking: false,
            due: true,
            looked: false,
        }
    }

    pub(super) fn key(&self) -> Option<&PublicKey> {
        self.state.as_ref()?.key.as_ref()
    }

    pub(super) fn heard(&self) -> bool {
        self.at != 0 || self.failure.is_some()
    }

    pub(super) fn current(&self) -> bool {
        self.at != 0 && self.failure.is_none()
    }

    pub(super) fn unread(&self) -> bool {
        self.failure.is_some() || self.firewall_failed
    }

    pub(super) fn coming(&self) -> bool {
        self.due || self.asking
    }

    pub(super) fn firewall_coming(&self) -> bool {
        self.firewall.is_none() && !self.firewall_failed && (self.firewall_due.is_some() || self.firewall_asking)
    }

    pub(super) fn firewall(&self) -> Option<&FirewallView> {
        self.firewall.as_ref().map(|(_, view)| view)
    }

    pub(super) fn reading(&self) -> Option<&Reading> {
        self.firewall.as_ref()
    }

    pub(super) fn forwards<'a>(&self, (at, view): &'a Reading) -> Option<&'a [Forward]> {
        self.changed.is_none_or(|changed| *at >= changed).then_some(&view.forwards)
    }

    pub(super) fn renew(&mut self) {
        (self.due, self.firewall_due) = (true, Some(Instant::now()));
    }

    pub(super) fn reopen(&mut self) {
        self.due = true;
        if self.firewall_asked.is_some_and(|at| at.elapsed() > FRESH) {
            self.firewall_due = Some(Instant::now());
        }
    }

    fn waited(&self, period: Duration) -> bool {
        self.asked.is_none_or(|at| at.elapsed() >= period)
    }
}

enum Unread {
    Outdated,
    Failed(&'static str),
}

async fn read(backend: &dyn Backend, host: Uuid, line: Line) -> Result<Option<TunnelState>, Unread> {
    match backend.manage(host, line, ManageRequest::TunnelList, None).await {
        Ok(body) => match decode::<TunnelState>(&body) {
            Ok((state, _)) => Ok(Some(state)),
            Err((_, "manage-unavailable")) => Ok(None),
            Err((_, key)) => Err(Unread::Failed(key)),
        },
        Err(ManageFault::Invalid | ManageFault::NeedsUpdate) => Err(Unread::Outdated),
        Err(fault) => Err(Unread::Failed(fault_key(fault))),
    }
}

pub(crate) async fn kept(backend: &dyn Backend, host: Uuid, line: Line) -> Result<Option<TunnelState>, ()> {
    match read(backend, host, line).await {
        Ok(state) => Ok(state),
        Err(Unread::Outdated) => Ok(None),
        Err(Unread::Failed(_)) => Err(()),
    }
}

pub(super) async fn run(model: Weak<Inner>) {
    let Some(wake) = model.upgrade().map(|inner| inner.core.tunnel_wake.clone()) else {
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
        let unlocked = self.core.unlocked().is_some();
        let page = self.manage.forward_page().filter(|_| unlocked);
        let mut guard = self.lock();
        let state = &mut *guard;
        let read = page.as_ref().map(|page| (page.host, page.line, page.read));
        let fresh = std::mem::replace(&mut state.page, read) != read;
        let topology = state.topology && unlocked;
        if page.is_none() && !topology {
            return Some(false);
        }
        let mut connected = self.monitor.connected();
        connected.retain(|(host, _)| (page.is_some() || self.hosts.known(*host).is_some()) && !self.monitor.windows(*host));
        state.seen.retain(|id, seen| connected.contains(&(*id, seen.line)));
        let mut changed = false;
        if let Some(page) = &page {
            let own = state.seen.entry(page.host).or_insert_with(|| Seen::new(page.line));
            let live = own.failure.is_some() || own.state.as_ref().is_some_and(|state| !state.tunnels.is_empty());
            own.due |= fresh || page.shown && live && own.waited(SHOWN);
            let differs = |now: &Vec<Forward>| own.firewall().is_none_or(|known| known.forwards != *now);
            if !topology && page.forwards.as_ref().is_some_and(differs) {
                own.firewall_due = Some(Instant::now());
            }
        }
        if let Some(page) = page.as_ref().filter(|page| page.shown) {
            for host in self.others(state, page.host) {
                let Some(&(_, line)) = connected.iter().find(|(id, _)| *id == host) else {
                    continue;
                };
                let seen = state.seen.entry(host).or_insert_with(|| Seen::new(line));
                seen.due |= seen.waited(OTHER);
            }
        }
        if topology {
            let known = connected.iter().filter(|(host, _)| self.hosts.known(*host).is_some());
            let told = |&(host, line): &(Uuid, Line)| (host, (line, ready(&self.monitor, host).err(), self.monitor.distribution(host)));
            let hosts = known.map(told).collect();
            changed = std::mem::replace(&mut state.hosts, hosts) != state.hosts;
            for (&host, (line, reason, _)) in &state.hosts {
                let seen = state.seen.entry(host).or_insert_with(|| Seen::new(*line));
                seen.due |= seen.waited(OTHER);
                if reason.is_some_and(|reason| reason != Reason::Pending) {
                    seen.failure.get_or_insert_with(|| Text::new("manage-unavailable"));
                    seen.due = true;
                }
            }
            self.resolve_names(state);
        }
        let due: Vec<_> = state
            .seen
            .iter()
            .filter(|(_, seen)| seen.due && !seen.asking)
            .map(|(id, seen)| (*id, seen.line))
            .collect();
        for (host, line) in due {
            match ready(&self.monitor, host) {
                Ok(now) if now == line => {}
                Err(Reason::Pending) => {
                    self.monitor.probe_management(host);
                    continue;
                }
                _ => continue,
            }
            let Some(seen) = state.seen.get_mut(&host) else { continue };
            (seen.asked, seen.asking, seen.due) = (Some(Instant::now()), true, false);
            self.core.runtime.spawn(self.clone().ask(host, line));
        }
        if topology {
            let now = Instant::now();
            let next = |seen: &Seen| seen.firewall_due.is_some_and(|at| at <= now) && !seen.firewall_asking && !seen.due && !seen.asking;
            for (host, seen) in state.seen.iter_mut().filter(|(_, seen)| next(seen)) {
                if ready(&self.monitor, *host) == Ok(seen.line) {
                    (seen.firewall_asking, seen.firewall_due, seen.firewall_asked) = (true, None, Some(now));
                    self.core.runtime.spawn(self.clone().ask_firewall(*host, seen.line));
                }
            }
            changed |= self.settle_link(state);
        }
        drop(guard);
        if let Some(page) = &page {
            self.settle(page);
        }
        if changed {
            self.changed();
        }
        Some(true)
    }

    fn resolve_names(self: &Arc<Self>, state: &mut State) {
        let leads = |seen: &Seen| {
            let forwards = seen.firewall().map_or(&[][..], |view| &view.forwards);
            plain_forwards(Some(seen), forwards).any(|forward| forward.to_address.is_some())
        };
        if !state.seen.values().any(leads) {
            return;
        }
        for host in self.saved().into_iter().filter(Saved::named) {
            let (asked, _) = state.names.entry(host.address.clone()).or_default();
            if asked.is_none() {
                let now = Instant::now();
                *asked = Some(now);
                self.core.runtime.spawn(self.clone().resolve(host.address, now));
            }
        }
    }

    async fn resolve(self: Arc<Self>, name: String, at: Instant) {
        let found = self.core.backend.addresses(name.clone()).await;
        if let Some((_, known)) = self.lock().names.get_mut(&name).filter(|(asked, _)| *asked == Some(at)) {
            *known = found;
        }
        self.changed();
    }

    async fn ask_firewall(self: Arc<Self>, host: Uuid, line: Line) {
        let asked = Instant::now();
        let request = ManageRequest::FirewallState { link: None };
        let answer = match self.core.backend.manage(host, line, request, None).await {
            Ok(body) => decode::<FirewallState>(&body).map_err(|(_, key)| key),
            Err(fault) => Err(fault_key(fault)),
        };
        {
            let mut state = self.lock();
            let Some(seen) = state.seen.get_mut(&host).filter(|seen| seen.line == line) else {
                return;
            };
            seen.firewall_asking = false;
            seen.firewall_failed = answer.is_err();
            match answer {
                Ok((state, _)) => seen.firewall = Some((asked, FirewallView::new(state, None))),
                Err("manage-busy") => _ = seen.firewall_due.get_or_insert(Instant::now() + SHOWN),
                Err(_) => {}
            }
        }
        self.changed();
    }

    fn others(&self, state: &State, host: Uuid) -> Vec<Uuid> {
        let Some(seen) = state.seen.get(&host) else { return Vec::new() };
        let Some(own) = &seen.state else { return Vec::new() };
        let before = |other: &Seen| seen.appeared.is_some_and(|at| other.answered < at);
        let mut hosts = Vec::new();
        for tunnel in &own.tunnels {
            let marked = tunnel.peer.host.as_deref().and_then(|id| Uuid::parse_str(id).ok());
            let found = state.seen.iter().find(|(id, seen)| **id != host && seen.key() == Some(&tunnel.peer.key));
            if let Some((id, _)) = found {
                hosts.push(*id);
                continue;
            }
            let wanted = |id: &Uuid| match state.seen.get(id) {
                Some(seen) if seen.asked.is_some() => {
                    let keyless = seen.state.is_some() && seen.key().is_none();
                    marked == Some(*id) && seen.failure.is_some() || keyless && before(seen)
                }
                _ => true,
            };
            let connected = self.monitor.connected().into_iter().map(|(id, _)| id);
            hosts.extend(connected.filter(|id| *id != host && !self.monitor.windows(*id) && wanted(id)));
        }
        hosts
    }

    async fn ask(self: Arc<Self>, host: Uuid, line: Line) {
        let answer = read(&*self.core.backend, host, line).await;
        let outdated = matches!(answer, Err(Unread::Outdated));
        let answer = answer.map_err(|unread| match unread {
            Unread::Outdated => Text::new("route-needs-update").arg("host", Arg::Str(self.hosts.name(host))),
            Unread::Failed(key) => Text::new(key),
        });
        {
            let mut state = self.lock();
            let Some(seen) = state.seen.get_mut(&host).filter(|seen| seen.line == line) else {
                return;
            };
            seen.asking = false;
            if outdated && !seen.looked {
                seen.looked = self.monitor.look_again(host, line);
            }
            let (mut changed, mut appeared) = (false, false);
            match answer {
                Ok(new) => {
                    let peers = |state: &Option<TunnelState>| -> Vec<_> {
                        let tunnels = state.iter().flat_map(|state| &state.tunnels);
                        tunnels.map(|tunnel| tunnel.peer.key.clone()).collect()
                    };
                    let known = peers(&seen.state);
                    appeared = peers(&new).iter().any(|peer| !known.contains(peer));
                    let revision = |state: &Option<TunnelState>| state.as_ref().map(|state| (state.revision, state.key.clone()));
                    changed = seen.state.is_some() && revision(&seen.state) != revision(&new);
                    (seen.state, seen.failure) = (new, None);
                    (seen.at, seen.answered) = (monitor::now() / 1000, Instant::now());
                    if changed {
                        (seen.changed, seen.firewall_due) = (Some(seen.answered), Some(seen.answered));
                    }
                    if appeared {
                        seen.appeared = Some(seen.answered);
                    }
                }
                Err(failure) => seen.failure = Some(failure),
            }
            let mut others = match state.page {
                Some((page, ..)) if page == host && (changed || appeared) => self.others(&state, host),
                Some((page, ..)) if page != host && changed => vec![page],
                _ => Vec::new(),
            };
            if state.topology && (changed || appeared) {
                let idle = |id: &Uuid| state.seen.get(id).is_some_and(|seen| !seen.asking);
                others.extend(self.others(&state, host).into_iter().filter(idle));
            }
            for other in others {
                if let Some(seen) = state.seen.get_mut(&other) {
                    seen.due = true;
                }
            }
        }
        self.changed();
        self.core.tunnel_wake.notify_one();
    }

    fn settle(&self, page: &ForwardPage) {
        let Some(selected) = &page.selected else { return };
        let gone = match selected {
            HostForwardKey::Firewall { forward } => {
                let state = self.lock();
                let tunnels = state.seen.get(&page.host).and_then(|seen| seen.state.as_ref());
                page.forwards.as_ref().is_some_and(|forwards| !forwards.contains(forward)) || tunnels.is_some_and(|tunnels| carries(tunnels, forward))
            }
            HostForwardKey::Tunnel { peer, rule } => {
                let state = self.lock();
                let own = state.seen.get(&page.host).filter(|seen| seen.asked.is_some() && !seen.due && !seen.asking);
                own.is_some_and(|own| {
                    let tunnels = own.state.iter().flat_map(|state| &state.tunnels);
                    let mut rules = tunnels.filter(|tunnel| String::from(tunnel.peer.key.clone()) == *peer);
                    let entry = |tunnel: &rokan_core::collect::tunnel::Tunnel| {
                        let mut rules = tunnel.peer.rules.iter();
                        rules.any(|present| Some(present.id) == *rule && matches!(present.side, Side::Entry { .. }))
                    };
                    !rules.any(entry)
                })
            }
        };
        if gone {
            self.manage.drop_forward(selected);
        }
    }

    pub(super) fn touched(&self, hosts: &[Uuid]) {
        {
            let mut state = self.lock();
            let keys: Vec<_> = hosts.iter().filter_map(|host| state.seen.get(host)?.key().cloned()).collect();
            let same = |host: &Uuid, seen: &Seen| hosts.contains(host) || seen.key().is_some_and(|key| keys.contains(key));
            state.seen.iter_mut().filter(|(host, seen)| same(host, seen)).for_each(|(_, seen)| seen.renew());
        }
        self.core.tunnel_wake.notify_one();
        if self.manage.forward_page().is_some_and(|page| hosts.contains(&page.host)) {
            self.manage.refresh(false);
        }
    }
}
