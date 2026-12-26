//! What the hosts allow: the preview, and AI on their desktop. The hosts hold it, so here is only what they last said.
//! A window names the host whose settings are on screen, and none while it is hidden, closed or locked. Such a host has
//! one task, which reads both settings at once and again five seconds later, when a change ends, when the card says that
//! the preview was turned on or off, and with a new line or agent. Without a window there is no task and no value. A
//! reading that fails keeps the old values and says why.
//!
//! A change shows at once and runs on its own, so it is not lost with the window. One at a time runs for each host, and
//! another one meanwhile is ignored. `marks` tells the readings apart: one that began before the change began or ended
//! says nothing of the changed setting, but still counts for the other one. A change that fails leaves what the host
//! last said. Its error stays next to the setting until the next change, or if the setting is no longer on screen it
//! waits in `failure` for a window to take it.
//!
//! The lock clears everything and drops the answer to a change that is under way.

use super::*;
use rokan_core::collect::desktop::DesktopSettings as Answer;

pub(super) const EVERY: Duration = Duration::from_secs(5);

/// `preview` and `access` are `None` until the host has answered. Neither can be changed while `saving`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DesktopSettings {
    pub preview: Option<bool>,
    pub access: Option<DesktopAccess>,
    pub saving: bool,
    pub error: Option<String>,
}

impl From<Answer> for DesktopAccess {
    fn from(answer: Answer) -> Self {
        Self {
            allowed: answer.ai && answer.ai_stopped_at.is_none(),
            stopped_at: answer.ai_stopped_at,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Switch {
    Preview,
    Ai,
}

pub(super) struct Setup {
    task: Option<AbortHandle>,
    pub(super) wake: Arc<Notify>,
    offered: bool,
    preview: Option<bool>,
    access: Option<DesktopAccess>,
    saving: Option<(Switch, bool)>,
    marks: [u64; 2],
    unread: Option<ManageFault>,
    unsaved: Option<ManageFault>,
}

impl Drop for Setup {
    fn drop(&mut self) {
        self.leave()
    }
}

impl Setup {
    fn new(mark: u64) -> Self {
        Self {
            task: None,
            wake: Arc::default(),
            offered: false,
            preview: None,
            access: None,
            saving: None,
            marks: [mark; 2],
            unread: None,
            unsaved: None,
        }
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        !self.offered && self.preview.is_none() && self.access.is_none() && self.saving.is_none()
    }

    fn leave(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort()
        }
        self.withdraw();
    }

    fn withdraw(&mut self) -> bool {
        (self.preview, self.access, self.unread, self.unsaved) = (None, None, None, None);
        std::mem::take(&mut self.offered)
    }

    fn take(&mut self, switch: Switch, answer: Answer) {
        match switch {
            Switch::Preview => self.preview = Some(answer.preview),
            Switch::Ai => self.access = Some(answer.into()),
        }
    }

    fn shown(&self) -> Option<DesktopSettings> {
        let saving = |switch| self.saving.filter(|(saved, _)| *saved == switch).map(|(_, on)| on);
        let access = saving(Switch::Ai).map(|allowed| DesktopAccess { allowed, stopped_at: None });
        self.offered.then(|| DesktopSettings {
            preview: saving(Switch::Preview).or(self.preview),
            access: access.or(self.access),
            saving: self.saving.is_some(),
            error: self.unsaved.or(self.unread).map(|fault| refusal(fault).to_string()),
        })
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Desktops {
    /// Names the host whose settings the window or page `owner` has on screen now, `None` if it has none, is hidden or is
    /// locked.
    pub fn show_settings(&self, owner: String, host: Option<String>) {
        self.inner.view(owner, host.and_then(|host| Uuid::parse_str(&host).ok()))
    }

    /// `None` unless some window shows them and the host can be asked. Every change is told as `ModelId::Desktops`.
    pub fn settings(&self, host: String) -> Option<DesktopSettings> {
        let read = || self.inner.lock().settings.get(&Uuid::parse_str(&host).ok()?)?.shown();
        self.inner.core.snapshot(read, |settings| *settings = None)
    }

    /// Has the host allow previews or not. `settings` tells how it went.
    pub fn allow_preview(&self, host: String, on: bool) {
        self.inner.save(host, Switch::Preview, on)
    }

    /// Lets AI use the desktop or not. `settings` tells how it went.
    pub fn allow_ai(&self, host: String, on: bool) {
        self.inner.save(host, Switch::Ai, on)
    }

    /// The message about a change that failed after its settings left the screen. It is handed out once, so only a window
    /// that can show it asks.
    pub fn take_failure(&self) -> Option<String> {
        let mut state = self.inner.lock();
        self.inner.core.unlocked()?;
        state.failure.take()
    }
}

impl State {
    fn mark(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    pub(super) fn forget_settings(&mut self) -> bool {
        let mark = self.mark();
        self.failure = None;
        self.settings.retain(|_, setup| setup.task.is_some());
        self.settings.values_mut().fold(false, |changed, setup| {
            (setup.saving, setup.marks) = (None, [mark; 2]);
            setup.withdraw() | changed
        })
    }
}

impl Inner {
    fn view(self: &Arc<Self>, owner: String, host: Option<Uuid>) {
        let mut state = self.lock();
        match host {
            Some(host) => state.viewed.insert(owner, host),
            None => state.viewed.remove(&owner),
        };
        let viewed: HashSet<_> = state.viewed.values().copied().collect();
        state.settings.retain(|id, setup| {
            let stays = viewed.contains(id);
            if !stays {
                setup.leave()
            }
            stays || setup.saving.is_some()
        });
        for id in viewed {
            let mark = state.mark();
            let setup = state.settings.entry(id).or_insert_with(|| Setup::new(mark));
            if setup.task.is_none() {
                setup.task = Some(self.core.runtime.spawn(self.clone().keep(id, setup.wake.clone())).abort_handle());
            }
        }
    }

    fn reach(&self, id: Uuid) -> Option<(Line, AgentMark)> {
        self.core.unlocked()?;
        let asks = self.monitor.runs_agent(id) && self.offers(id) && !self.without_desktop(id);
        let (line, _) = self.monitor.management(id).filter(|_| asks)?;
        Some((line, self.agent(id)))
    }

    async fn keep(self: Arc<Self>, id: Uuid, wake: Arc<Notify>) {
        let mut changed = self.core.desktop_wake.subscribe();
        loop {
            changed.borrow_and_update();
            let at = self.reach(id);
            self.edit(|state| {
                let Some(setup) = state.settings.get_mut(&id) else { return false };
                match at {
                    Some(_) => !std::mem::replace(&mut setup.offered, true),
                    None => setup.withdraw(),
                }
            });
            let read = async {
                let Some((line, _)) = &at else { return std::future::pending().await };
                let asked = Instant::now();
                self.read(id, *line).await;
                tokio::select! {
                    () = sleep_until(asked + EVERY) => {}
                    () = wake.notified() => {}
                }
            };
            let moved = async {
                while changed.changed().await.is_ok() {
                    if self.reach(id) != at {
                        return;
                    }
                }
            };
            tokio::select! {
                () = read => {}
                () = moved => {}
            }
        }
    }

    async fn read(&self, id: Uuid, line: Line) {
        let Some(marks) = self.lock().settings.get(&id).map(|setup| setup.marks) else {
            return;
        };
        let answer = self.core.backend.desktop_settings(id, line).await;
        self.edit(|state| {
            let Some(setup) = state.settings.get_mut(&id).filter(|_| self.core.unlocked().is_some()) else {
                return false;
            };
            let before = setup.shown();
            setup.unread = answer.err();
            for switch in [Switch::Preview, Switch::Ai] {
                let saving = setup.saving.is_some_and(|(saved, _)| saved == switch);
                if let Ok(answer) = answer
                    && !saving
                    && setup.marks[switch as usize] == marks[switch as usize]
                {
                    setup.take(switch, answer)
                }
            }
            setup.shown() != before
        });
    }

    fn save(self: &Arc<Self>, host: String, switch: Switch, on: bool) {
        let Ok(id) = Uuid::parse_str(&host) else { return };
        let mut begun = None;
        self.edit(|state| {
            let mark = state.mark();
            if self.core.admit().is_err() || self.core.unlocked().is_none() {
                return false;
            }
            let setup = state.settings.entry(id).or_insert_with(|| Setup::new(mark));
            if setup.saving.is_some() {
                return false;
            }
            (setup.saving, setup.unsaved) = (Some((switch, on)), None);
            setup.marks[switch as usize] = mark;
            begun = Some(mark);
            true
        });
        let Some(mark) = begun else { return };
        let inner = self.clone();
        self.core.spawn(async move {
            let backend = &inner.core.backend;
            let answer = match inner.monitor.management(id).filter(|_| inner.offers(id)) {
                None => Err(ManageFault::Unavailable),
                Some((line, _)) if switch == Switch::Preview => backend.set_desktop_preview(id, line, on).await,
                Some((line, _)) => backend.allow_desktop_use(id, line, on).await,
            };
            if switch == Switch::Preview && answer.is_ok() {
                inner.previewed(id, on)
            }
            inner.saved(id, switch, mark, answer)
        });
    }

    fn saved(&self, id: Uuid, switch: Switch, mark: u64, answer: Result<Answer, ManageFault>) {
        let name = self.hosts.profile(id, |profile| profile.name.clone());
        self.edit(|state| {
            let next = state.mark();
            let Some(setup) = state.settings.get_mut(&id).filter(|setup| setup.marks[switch as usize] == mark) else {
                return false;
            };
            setup.saving = None;
            setup.marks[switch as usize] = next;
            match answer {
                Ok(answer) => setup.take(switch, answer),
                Err(fault) if setup.offered => setup.unsaved = Some(fault),
                Err(fault) => {
                    let failed = |host| {
                        tf(
                            "desktop-setting-failed",
                            &[("host", Arg::Str(host)), ("reason", Arg::Str(refusal(fault).to_string()))],
                        )
                    };
                    state.failure = name.map(failed)
                }
            }
            match setup.task {
                Some(_) => setup.wake.notify_one(),
                None => drop(state.settings.remove(&id)),
            }
            true
        });
    }
}
