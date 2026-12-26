//! Previews of the desktops of Windows hosts, for the cards that are visible. A page says which hosts those are, and
//! without any there is no timer for pictures, and only the task that tells `Hosts` which hosts have a card. Each
//! visible host has one task with one channel to its agent. It asks again when the interval from the settings has
//! passed since the last request began, but never before that one was answered, so a slow host is asked less often. A
//! new interval counts at once, for the pause under way too. Without a picture of the chosen monitor, it asks again
//! after five seconds at most. A picture is stale after three intervals, but not before 15 seconds. A request that is
//! cut off leaves the channel out of step, so the channel is dropped with it.
//!
//! Pictures are held in memory only and do not appear in `Debug`. A picture goes as soon as its line, the preview or
//! the page does, or Rokan locks. The lock clears them itself instead of waiting for the tasks. `serial` changes with
//! each clearing and each choice of a monitor, and an answer to a request from before it is dropped. After a mere
//! failure the old picture stays.
//!
//! The number of the monitor belongs to the picture. `known` is empty while the held picture shows another monitor
//! than the chosen one, which makes the agent send a new one. The choice is not saved.
//!
//! An agent that does not know the request, or has no desktop, is not asked again until its version is another one, it
//! was installed or updated from here, or the line is another one. What was known of it before the request counts.
//!
//! A host that is deleted or no longer Windows loses its card, its choice and its place on the pages at once. Right after
//! unlocking, the saved systems are not loaded yet, and nobody is judged.
//!
//! A Windows host without a desktop, such as Server Core, has no card. Only its agent can tell, so a host whose agent
//! said so stays in `bare` until it has another agent, shows a picture, is gone or Rokan locks. A new line alone does not
//! bring the card back. An agent that cannot be reached says nothing about the desktop: the card stays. The ticks of the
//! monitoring look for the agent again. Without monitoring there are none, so the card does it while it is visible.
//!
//! What a host allows, and how that is changed, is in `settings`.
//!
//! `at` alone is no reason to notify: it is only shown once the picture is stale.

mod settings;
#[cfg(test)]
mod tests;
mod view;

use crate::app::{AppError, Core, ModelId, app_error};
use crate::backend::{DesktopLink, Installed};
use crate::hosts::Hosts;
use crate::i18n::{Arg, Text, tf};
use crate::manage::{ManageStatus, fault_key};
use crate::monitor::{self, AgentRefusal, Monitor};
use crate::settings::OverviewMode;
use rokan_core::collect::desktop::NoPicture;
use rokan_core::ssh::{Line, ManageFault, Preview, Shot};
pub use settings::DesktopSettings;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use tokio::sync::{Notify, watch};
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep_until};
use uuid::Uuid;
pub use view::{DesktopMetric, DesktopTile, DesktopUsage, TileAction, desktop_age, desktop_lines, desktop_usage};

const STALE: Duration = Duration::from_secs(15);
const LOOK_AGAIN: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DesktopCard {
    pub host: String,
    pub state: DesktopState,
    pub picture: Option<DesktopPicture>,
    pub stale: bool,
}

/// `at` is when the host last said that this is its desktop, in Unix milliseconds. `badge` is missing with one monitor.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DesktopPicture {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub user: String,
    pub monitor: u32,
    pub monitors: Vec<DesktopMonitor>,
    #[cfg_attr(feature = "uniffi", uniffi(default = None))]
    pub badge: Option<MonitorBadge>,
    pub at: u64,
}

/// Which of the monitors the picture shows, counted from 1, and the number of the one after it. `always` marks one that
/// is not the primary, which people have to be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorBadge {
    pub at: u32,
    pub total: u32,
    pub next: u32,
    pub always: bool,
}

impl fmt::Debug for DesktopPicture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DesktopPicture")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

/// Whether AI may use the desktop. `stopped_at` is when a person at that computer ended it, in Unix seconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DesktopAccess {
    pub allowed: bool,
    pub stopped_at: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DesktopMonitor {
    pub number: u32,
    pub width: u32,
    pub height: u32,
    pub scale: u32,
    pub primary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DesktopState {
    Loading,
    Live,
    Locked,
    NoUser,
    OtherUser,
    Off,
    Stopped,
    NeedsAgent { refusal: Option<AgentRefusal> },
    AgentStopped,
    NeedsUpdate,
    AppOutdated,
    Offline,
    Unsupported,
    Failed,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Desktops {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    monitor: Arc<Monitor>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    shown: HashMap<String, BTreeSet<Uuid>>,
    cards: BTreeMap<Uuid, Card>,
    chosen: HashMap<Uuid, u32>,
    bare: HashMap<Uuid, AgentMark>,
    viewed: HashMap<String, Uuid>,
    settings: HashMap<Uuid, settings::Setup>,
    failure: Option<String>,
    serial: u64,
}

type AgentMark = (u64, Option<String>);

struct Card {
    task: AbortHandle,
    wake: Arc<Notify>,
    serial: u64,
    state: DesktopState,
    held: Option<Held>,
    stale: bool,
}

struct Held {
    shot: Shot,
    monitor: u32,
    at: u64,
    answered: Instant,
}

struct Ask {
    serial: u64,
    monitor: u32,
    known: String,
}

impl Drop for Card {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Card {
    fn clear(&mut self, serial: &mut u64, state: DesktopState) -> bool {
        *serial += 1;
        self.serial = *serial;
        self.stale = false;
        let changed = self.state != state || self.held.is_some();
        (self.state, self.held) = (state, None);
        changed
    }

    fn shown(&self, id: Uuid) -> DesktopCard {
        DesktopCard {
            host: id.to_string(),
            state: self.state,
            picture: self.picture(),
            stale: self.stale,
        }
    }

    fn picture(&self) -> Option<DesktopPicture> {
        let Held { shot, monitor, at, .. } = self.held.as_ref()?;
        let monitors = shot.monitors.iter().map(|monitor| DesktopMonitor {
            number: monitor.number,
            width: monitor.width,
            height: monitor.height,
            scale: monitor.scale,
            primary: monitor.primary,
        });
        let monitors: Vec<_> = monitors.collect();
        Some(DesktopPicture {
            id: shot.id.clone(),
            width: shot.width,
            height: shot.height,
            user: shot.user.clone(),
            monitor: *monitor,
            badge: badge(&monitors, *monitor),
            monitors,
            at: *at,
        })
    }
}

fn badge(monitors: &[DesktopMonitor], shown: u32) -> Option<MonitorBadge> {
    let at = monitors.iter().position(|monitor| monitor.number == shown);
    let at = at.or_else(|| monitors.iter().position(|monitor| monitor.primary)).unwrap_or(0);
    (monitors.len() > 1).then(|| MonitorBadge {
        at: at as u32 + 1,
        total: monitors.len() as u32,
        next: monitors[(at + 1) % monitors.len()].number,
        always: !monitors[at].primary,
    })
}

impl From<NoPicture> for DesktopState {
    fn from(reason: NoPicture) -> Self {
        match reason {
            NoPicture::Locked => Self::Locked,
            NoPicture::NoUser => Self::NoUser,
            NoPicture::OtherUser => Self::OtherUser,
            NoPicture::Off => Self::Off,
            NoPicture::Stopped => Self::Stopped,
        }
    }
}

impl Desktops {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, monitor: Arc<Monitor>) -> Self {
        Self {
            inner: Arc::new(Inner {
                core,
                hosts,
                monitor,
                state: Mutex::default(),
            }),
        }
    }

    pub(crate) fn start(&self) {
        self.inner.core.runtime.spawn(tell(Arc::downgrade(&self.inner)));
    }

    pub(crate) fn clear(&self) {
        self.inner.edit(|state| {
            state.bare.clear();
            let forgotten = state.forget_settings();
            let State { cards, serial, .. } = state;
            cards
                .values_mut()
                .fold(forgotten, |changed, card| card.clear(serial, DesktopState::Loading) | changed)
        });
    }

    pub(crate) fn close(&self) {
        *self.inner.lock() = State::default();
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Desktops {
    /// The hosts that get a card: Windows now or when last seen, and with a desktop as far as is known.
    pub fn hosts(&self) -> Vec<String> {
        let inner = &self.inner;
        inner.core.snapshot(|| inner.carded().iter().map(Uuid::to_string).collect(), Vec::clear)
    }

    /// Whether `host` is among `hosts()`.
    pub fn has(&self, host: String) -> bool {
        let inner = &self.inner;
        let has = || Uuid::parse_str(&host).is_ok_and(|id| inner.offers(id) && !inner.without_desktop(id));
        inner.core.snapshot(has, |has| *has = false)
    }

    /// The card of `host` as in `snapshot()`, `None` while no page shows it.
    pub fn card(&self, host: String) -> Option<DesktopCard> {
        let card = || {
            let id = Uuid::parse_str(&host).ok()?;
            Some(self.inner.lock().cards.get(&id)?.shown(id))
        };
        self.inner.core.snapshot(card, |card| *card = None)
    }

    /// Whether the settings of the desktop can be read and changed now: the host is connected and its agent runs.
    pub fn settable(&self, host: String) -> bool {
        Uuid::parse_str(&host).is_ok_and(|id| self.inner.monitor.runs_agent(id)) && self.has(host)
    }

    /// The hosts that are visible on the page `owner` now, in place of those it named before.
    pub fn show(&self, owner: String, hosts: Vec<String>) {
        let hosts = hosts.iter().filter_map(|host| Uuid::parse_str(host).ok());
        let hosts = hosts.filter(|id| !self.inner.gone(*id)).collect();
        self.inner.reveal(owner, Some(hosts));
    }

    pub fn hide(&self, owner: String) {
        self.inner.reveal(owner, None);
    }

    pub fn snapshot(&self) -> Vec<DesktopCard> {
        let cards = || {
            let state = self.inner.lock();
            state.cards.iter().map(|(id, card)| card.shown(*id)).collect()
        };
        self.inner.core.snapshot(cards, Vec::clear)
    }

    /// The JPEG of the picture `id`. None if the host shows another one by now, or none.
    pub fn picture(&self, host: String, id: String) -> Option<Vec<u8>> {
        let read = || {
            let state = self.inner.lock();
            let held = state.cards.get(&Uuid::parse_str(&host).ok()?)?.held.as_ref()?;
            (held.shot.id == id).then(|| held.shot.jpeg.to_vec())
        };
        self.inner.core.snapshot(read, |jpeg| *jpeg = None)
    }

    /// Shows the monitor `number` of the host until Rokan quits. The old picture stays until the new one is there.
    pub fn set_monitor(&self, host: String, number: u32) {
        let Ok(id) = Uuid::parse_str(&host) else { return };
        let mut state = self.inner.lock();
        if state.chosen.insert(id, number).unwrap_or_default() == number {
            return;
        }
        state.serial += 1;
        let serial = state.serial;
        if let Some(card) = state.cards.get_mut(&id) {
            card.serial = serial;
            card.wake.notify_one();
        }
    }
}

async fn tell(desktops: Weak<Inner>) {
    let Some(mut changed) = desktops.upgrade().map(|inner| inner.core.desktop_wake.subscribe()) else {
        return;
    };
    while let Some(inner) = desktops.upgrade() {
        let settings = &inner.core.settings;
        if inner.core.unlocked().is_some() {
            let bare: Vec<_> = inner.lock().bare.keys().copied().filter(|id| inner.gone(*id)).collect();
            inner.lock().bare.retain(|id, _| !bare.contains(id));
            let cards = settings.desktop_cards() && settings.overview_mode() == OverviewMode::List;
            inner.hosts.set_carded(if cards { inner.carded() } else { HashSet::new() });
        }
        drop(inner);
        if changed.changed().await.is_err() {
            return;
        }
    }
}

fn refusal(fault: ManageFault) -> AppError {
    app_error(&Text::new(fault_key(fault)))
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn edit(&self, change: impl FnOnce(&mut State) -> bool) {
        let changed = change(&mut self.lock());
        if changed {
            self.core.notify(ModelId::Desktops);
        }
    }

    fn reset(&self, id: Uuid, to: DesktopState) {
        self.edit(|state| state.cards.get_mut(&id).is_some_and(|card| card.clear(&mut state.serial, to)));
    }

    fn previewed(&self, id: Uuid, on: bool) {
        if !on {
            self.reset(id, DesktopState::Off)
        }
        if let Some(card) = self.lock().cards.get(&id) {
            card.wake.notify_one()
        }
    }

    fn reveal(self: &Arc<Self>, owner: String, hosts: Option<BTreeSet<Uuid>>) {
        self.edit(|state| {
            match hosts {
                Some(hosts) => state.shown.insert(owner, hosts),
                None => state.shown.remove(&owner),
            };
            let shown: BTreeSet<_> = state.shown.values().flatten().copied().collect();
            let before = state.cards.len();
            state.cards.retain(|id, _| shown.contains(id));
            let mut changed = state.cards.len() != before;
            for id in shown {
                if state.cards.contains_key(&id) {
                    continue;
                }
                state.serial += 1;
                let wake = Arc::new(Notify::new());
                let card = Card {
                    task: self.core.runtime.spawn(self.clone().run(id, wake.clone())).abort_handle(),
                    wake,
                    serial: state.serial,
                    state: DesktopState::Loading,
                    held: None,
                    stale: false,
                };
                state.cards.insert(id, card);
                changed = true;
            }
            changed
        });
    }

    fn offers(&self, id: Uuid) -> bool {
        self.hosts.profile(id, |_| ()).is_some() && self.monitor.windows(id)
    }

    fn carded(&self) -> HashSet<Uuid> {
        self.hosts
            .ids()
            .into_iter()
            .filter(|id| self.offers(*id) && !self.without_desktop(*id))
            .collect()
    }

    fn without_desktop(&self, id: Uuid) -> bool {
        let said = self.lock().bare.get(&id).cloned();
        said.is_some_and(|said| {
            let agent = self.agent(id);
            agent.1.is_none() || agent == said
        })
    }

    fn gone(&self, id: Uuid) -> bool {
        let known = self.core.unlocked().is_some() && self.core.host_info.lock().unwrap().is_some();
        known && !self.offers(id)
    }

    fn forget(&self, id: Uuid) {
        self.edit(|state| {
            for hosts in state.shown.values_mut() {
                hosts.remove(&id);
            }
            state.chosen.remove(&id);
            state.bare.remove(&id);
            state.cards.remove(&id).is_some()
        });
    }

    fn agent(&self, id: Uuid) -> AgentMark {
        let version = self.monitor.agent_details(id).1.and_then(|agent| agent.version);
        (self.monitor.installation(id).0, version)
    }

    fn installed(&self, id: Uuid) -> Option<Installed> {
        Some(self.monitor.agent_details(id).1?.installed)
    }

    fn line(&self, id: Uuid) -> Result<Line, DesktopState> {
        use DesktopState::*;
        if self.core.unlocked().is_none() {
            return Err(Loading);
        }
        let (line, status) = self.monitor.management(id).ok_or(Offline)?;
        match status {
            Some(ManageStatus::NotInstalled | ManageStatus::Unsupported | ManageStatus::NeedsUpdate) if let Some(refusal) = self.monitor.agent_refusal(id) => {
                Err(NeedsAgent { refusal: Some(refusal) })
            }
            Some(ManageStatus::Available) => Ok(line),
            Some(ManageStatus::Checking) => Err(Loading),
            Some(ManageStatus::NotInstalled) => Err(NeedsAgent { refusal: None }),
            Some(ManageStatus::NeedsUpdate) if self.installed(id) == Some(Installed::Stopped) => Err(AgentStopped),
            Some(ManageStatus::NeedsUpdate) => Err(NeedsUpdate),
            Some(ManageStatus::Unsupported) if self.installed(id) == Some(Installed::AppOutdated) => Err(AppOutdated),
            Some(ManageStatus::Unsupported) => Err(Unsupported),
            Some(ManageStatus::ProbeFailed) => Err(Failed),
            Some(ManageStatus::Disconnected) => Err(Offline),
            None => {
                self.monitor.probe_management(id);
                Err(Loading)
            }
        }
    }

    async fn run(self: Arc<Self>, id: Uuid, wake: Arc<Notify>) {
        let mut changed = self.core.desktop_wake.subscribe();
        let (mut on, mut refused, mut link, mut look_at) = (None, None, None, None);
        loop {
            changed.borrow_and_update();
            if self.gone(id) {
                return self.forget(id);
            }
            let line = self.line(id);
            if line.is_err() || line.ok() != on {
                (on, refused, link) = (line.ok(), None, None);
                self.reset(id, line.err().unwrap_or(DesktopState::Loading));
            }
            look_at = (line == Err(DesktopState::Failed) && self.monitor.unwatched(id)).then(|| look_at.unwrap_or_else(|| Instant::now() + LOOK_AGAIN));
            let agent = self.agent(id);
            let Some(line) = on.filter(|_| refused.as_ref() != Some(&agent)) else {
                tokio::select! {
                    told = changed.changed() => if told.is_err() {
                        return;
                    },
                    () = sleep_until(look_at.unwrap_or_else(Instant::now)), if look_at.is_some() => {
                        look_at = None;
                        if let Some((line, _)) = self.monitor.management(id) {
                            self.monitor.look_again(id, line);
                        }
                    }
                }
                continue;
            };
            let asked = Instant::now();
            let Some(ask) = self.ask(id) else { return };
            let Some(answer) = self.meanwhile(id, line, &mut changed, self.request(id, line, &mut link, &ask)).await else {
                link = None;
                continue;
            };
            let bare = answer.as_ref().is_err_and(|fault| *fault == ManageFault::Unavailable);
            refused = self.accept(id, &ask, answer).then_some(agent);
            if bare && let Some(agent) = &refused {
                self.lock().bare.insert(id, agent.clone());
                self.core.desktop_wake.send_replace(());
            }
            let pause = async {
                let mut changed = self.core.desktop_wake.subscribe();
                loop {
                    let held = self.ask(id).is_some_and(|ask| !ask.known.is_empty());
                    let every = if held { self.every() } else { self.every().min(settings::EVERY) };
                    tokio::select! {
                        () = sleep_until(asked + every) => return,
                        () = wake.notified() => return,
                        _ = changed.changed() => {}
                    }
                }
            };
            self.meanwhile(id, line, &mut changed, pause).await;
        }
    }

    fn every(&self) -> Duration {
        Duration::from_secs(self.core.settings.desktop_refresh_seconds().into())
    }

    async fn meanwhile<T>(&self, id: Uuid, line: Line, changed: &mut watch::Receiver<()>, work: impl Future<Output = T>) -> Option<T> {
        tokio::pin!(work);
        loop {
            let fresh = self
                .lock()
                .cards
                .get(&id)
                .filter(|card| !card.stale)
                .and_then(|card| Some(card.held.as_ref()?.answered + STALE.max(self.every() * 3)));
            tokio::select! {
                done = &mut work => return Some(done),
                _ = changed.changed() => {
                    let same = self.core.unlocked().is_some() && self.monitor.management(id).is_some_and(|(on, _)| on == line);
                    if !same || self.gone(id) || !matches!(self.line(id), Ok(_) | Err(DesktopState::Loading)) {
                        return None;
                    }
                }
                () = sleep_until(fresh.unwrap_or_else(Instant::now)), if fresh.is_some() => {
                    self.edit(|state| state.cards.get_mut(&id).is_some_and(|card| !std::mem::replace(&mut card.stale, true)));
                }
            }
        }
    }

    fn ask(&self, id: Uuid) -> Option<Ask> {
        let state = self.lock();
        let card = state.cards.get(&id)?;
        let monitor = state.chosen.get(&id).copied().unwrap_or_default();
        let held = card.held.as_ref().filter(|held| held.monitor == monitor);
        Some(Ask {
            serial: card.serial,
            monitor,
            known: held.map(|held| held.shot.id.clone()).unwrap_or_default(),
        })
    }

    async fn request(&self, id: Uuid, line: Line, link: &mut Option<Box<dyn DesktopLink>>, ask: &Ask) -> Result<Preview, ManageFault> {
        let open = match link {
            Some(open) => open,
            None => link.insert(self.core.backend.open_desktop(id, line).await?),
        };
        let answer = open.picture(ask.monitor, &ask.known).await;
        if answer.is_err() {
            *link = None;
        }
        answer
    }

    fn accept(&self, id: Uuid, ask: &Ask, answer: Result<Preview, ManageFault>) -> bool {
        let mut refused = false;
        self.edit(|state| {
            let State {
                cards,
                chosen,
                bare,
                settings,
                serial,
                ..
            } = state;
            let Some(card) = cards.get_mut(&id).filter(|card| card.serial == ask.serial && self.core.unlocked().is_some()) else {
                return false;
            };
            let (at, answered) = (monitor::now(), Instant::now());
            let before = (card.state, card.stale);
            let replaced = match (answer, &mut card.held) {
                (Ok(Preview::Picture(shot)), held) => {
                    let listed = |number| shot.monitors.iter().any(|monitor| monitor.number == number);
                    bare.remove(&id);
                    if chosen.get(&id).is_some_and(|&number| !listed(number)) {
                        chosen.remove(&id);
                    }
                    let monitor = if listed(ask.monitor) { ask.monitor } else { 0 };
                    *held = Some(Held { shot, monitor, at, answered });
                    (card.state, card.stale) = (DesktopState::Live, false);
                    true
                }
                (Ok(Preview::Same), Some(held)) => {
                    (held.at, held.answered) = (at, answered);
                    (card.state, card.stale) = (DesktopState::Live, false);
                    false
                }
                (Ok(Preview::None(reason)), _) => card.clear(serial, reason.into()),
                (Err(fault @ (ManageFault::Invalid | ManageFault::NeedsUpdate | ManageFault::Unavailable)), _) => {
                    refused = true;
                    card.clear(
                        serial,
                        match fault {
                            ManageFault::Unavailable => DesktopState::Unsupported,
                            _ => DesktopState::NeedsUpdate,
                        },
                    )
                }
                (Ok(Preview::Same) | Err(_), _) => {
                    card.state = DesktopState::Failed;
                    false
                }
            };
            let closed = |state| matches!(state, DesktopState::Off | DesktopState::Stopped);
            if closed(before.0) != closed(card.state)
                && let Some(setup) = settings.get(&id)
            {
                setup.wake.notify_one()
            }
            replaced || before != (card.state, card.stale)
        });
        refused
    }
}
