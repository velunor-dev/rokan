//! Work belongs to the connection. It starts through `write`, stays in `State::work` or in the
//! job state until it ends, and reports its result whichever page is open. A page only decides
//! whether to show the output. A plugin upload is bound to its work ticket even on the same connection.
//! A plugin task (`ManageAction::Plugin`) installs, updates, removes or retries a plugin or is a long action of it,
//! `PluginAction` is a short one. A numbered run takes over the work at handoff. Otherwise releasing it resumes the
//! currently selected page.
//!
//! `blocks` is the only answer to whether the agent would refuse an action now. Buttons, dialogs
//! and the write itself ask it through `refusal`.
//!
//! | Running                     | Refused                                                        |
//! |-----------------------------|----------------------------------------------------------------|
//! | any package job             | packages, sites, certificates, production orders, stop and restart of the agent |
//! | ufw or firewalld job        | also firewall and SSH changes                                  |
//! | fail2ban job                | also fail2ban and SSH changes                                  |
//! | site or certificate change  | sites, certificates, packages, production orders               |
//! | site change                 | also fail2ban changes                                          |
//! | certificate order           | orders                                                         |
//! | certbot renewal             | certbot renewals                                               |
//! | firewall or SSH change      | firewall and SSH changes, ufw and firewalld jobs               |
//! | the same, unconfirmed       | the same, except its own revert                                |
//! | fail2ban change             | fail2ban, SSH and site changes, fail2ban jobs                  |
//! | service action              | the same service                                               |
//! | crontab change              | crontab changes, whatever their source                         |
//! | timer, statistics or DNS settings | the same item                                            |
//! | plugin task, anyone's       | plugin tasks, what is asked of that plugin, packages, sites, certificates, production orders, certbot renewals, stop and restart of the agent, its upgrade and removal (`monitor`) |
//! | package job, site or certificate change, production order, certbot renewal | plugin tasks             |
//! | short action of a plugin    | actions and tasks of that plugin                               |
//!
//! A certificate waiting for its deployment, or renewed by a running production order, cannot be
//! replaced or deleted. Saving a site can add an address to the fail2ban allow list, which a
//! fail2ban change writes as a whole. A staging order skips the nginx lock. Reads and logs are never refused,
//! except the security state during a fail2ban job or change. An SSH change reads that state first.
//! The agent itself would let an order or a renewal run beside a plugin task, and could then not put the certificate to
//! use, because both write under one lock at the end.
use super::*;
use crate::i18n::t;

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ManageAction {
    Site,
    Certificate { id: Option<String> },
    Issue { staging: bool },
    Renew,
    Package { package: Package },
    Firewall,
    Revert,
    Ssh,
    Security,
    Service { scope: ManageScope, unit: String, action: ServiceAction },
    Timer { scope: ManageScope, unit: String },
    Cron { source: CronSource },
    Statistics,
    Dns { cert: String },
    Plugin { id: String },
    PluginAction { id: String },
}

pub(super) struct Work {
    pub id: u64,
    pub action: ManageAction,
}

fn blocks(running: &ManageAction, wanted: &ManageAction) -> bool {
    use ManageAction as A;
    use Package::*;
    match (running, wanted) {
        (A::Package { package: Ufw | Firewalld }, A::Firewall | A::Revert | A::Ssh)
        | (A::Firewall | A::Revert | A::Ssh, A::Package { package: Ufw | Firewalld })
        | (A::Site, A::Security)
        | (A::Security, A::Site) => true,
        (A::Package { package: Fail2ban { .. } } | A::Security, A::Security | A::Ssh) | (A::Security, A::Package { package: Fail2ban { .. } }) => true,
        (A::Package { .. }, A::Service { scope, unit, action }) => {
            *scope == ManageScope::System && unit == "rokan-agent.service" && matches!(action, ServiceAction::Stop | ServiceAction::Restart)
        }
        (A::Package { .. } | A::Site | A::Certificate { .. }, A::Package { .. } | A::Site | A::Certificate { .. } | A::Issue { staging: false }) => true,
        (A::Issue { .. }, A::Issue { .. }) | (A::Firewall | A::Revert | A::Ssh, A::Firewall | A::Revert | A::Ssh) | (A::Cron { .. }, A::Cron { .. }) => true,
        (A::Plugin { .. }, A::Service { scope, unit, action }) => {
            *scope == ManageScope::System && unit == "rokan-agent.service" && matches!(action, ServiceAction::Stop | ServiceAction::Restart)
        }
        (A::Plugin { .. }, A::Plugin { .. } | A::Package { .. } | A::Site | A::Certificate { .. } | A::Issue { staging: false } | A::Renew)
        | (A::Package { .. } | A::Site | A::Certificate { .. } | A::Issue { staging: false } | A::Renew, A::Plugin { .. }) => true,
        (A::Plugin { id } | A::PluginAction { id }, A::PluginAction { id: other }) | (A::PluginAction { id }, A::Plugin { id: other }) => id == other,
        (A::Service { scope, unit, .. }, A::Service { scope: s, unit: u, .. }) => (scope, unit) == (s, u),
        _ => running == wanted,
    }
}

impl Inner {
    pub(super) fn release(&self, access: Access, release: impl FnOnce(&mut State) -> bool) {
        let mut s = self.state.lock().unwrap();
        if s.host == Some(access.host) && s.line == Some(access.line) && s.epoch == access.epoch && release(&mut s) {
            drop(s);
            self.core.notify(ModelId::Manage);
        }
    }
}

impl State {
    pub(super) fn refused(&self, wanted: &ManageAction) -> bool {
        use ManageAction as A;
        let guard = &self.page.guard.control;
        let package = self.running_package().map(|package| A::Package { package });
        let order = self.running_order().map(|staging| A::Issue { staging });
        let renewal = self.renewing().then_some(A::Renew);
        let plugin = self.running_plugin().map(|id| A::Plugin { id: id.into() });
        let change = (guard.verifying.is_some() || guard.retry_id.is_some()).then_some(A::Firewall);
        self.work
            .iter()
            .map(|w| &w.action)
            .chain(&package)
            .chain(&order)
            .chain(&renewal)
            .chain(&plugin)
            .any(|a| blocks(a, wanted))
            || *wanted != A::Revert && change.is_some_and(|a| blocks(&a, wanted))
            || matches!(wanted, A::Certificate { id: Some(id) } if self.undeployed(id) || self.reissuing(id))
    }
    pub(super) fn refusal_text(&self, wanted: &ManageAction) -> Option<String> {
        let task = self.running_plugin().map(|id| ManageAction::Plugin { id: id.into() });
        let reason = task.filter(|task| blocks(task, wanted)).and_then(|_| self.plugin_reason());
        self.refused(wanted)
            .then(|| reason.map_or_else(|| t("manage-busy"), |text| text.render(&crate::i18n::current())))
    }
    pub(super) fn refuse(&mut self, action: &ManageAction, label: &str) -> Option<ManageFailure> {
        let failure = ManageFailure::Failed {
            message: self.refusal_text(action)?,
        };
        if !label.is_empty() {
            self.page.issue = Some(manage_issue(failure.clone(), label.into()));
        }
        Some(failure)
    }
    pub(super) fn end_work(&mut self, id: u64) -> bool {
        let before = self.work.len();
        self.work.retain(|w| w.id != id);
        let ended = self.work.len() != before;
        self.work_version += u64::from(ended);
        if self.page.owns_upload(id) {
            self.page.plugin_upload = None;
            self.plugins_changed();
        }
        ended
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn refusal(&self, action: &ManageAction) -> Option<String> {
        self.visible(|s| s.refusal_text(action))
    }
}

impl ManageModel {
    pub(super) fn write<F: Future<Output = ()> + Send + 'static>(
        &self,
        action: ManageAction,
        label: String,
        begin: impl FnOnce(&mut State) -> Option<()>,
        run: impl FnOnce(Self) -> F,
    ) -> Arc<ManageWork> {
        self.write_from(action, label, |s, _| begin(s), run)
    }
    pub(super) fn write_from<F: Future<Output = ()> + Send + 'static>(
        &self,
        action: ManageAction,
        label: String,
        begin: impl FnOnce(&mut State, u64) -> Option<()>,
        run: impl FnOnce(Self) -> F,
    ) -> Arc<ManageWork> {
        let Ok(a) = self.access() else { return ManageWork::empty() };
        let mut s = self.inner.state.lock().unwrap();
        if !self.valid(&s) || s.epoch != a.epoch || s.line != Some(a.line) {
            return ManageWork::empty();
        }
        if let Some(failure) = s.refuse(&action, &label) {
            drop(s);
            self.inner.core.notify(ModelId::Manage);
            return ManageWork::rejected(failure);
        }
        let id = s.page.next_ticket();
        if begin(&mut s, id).is_none() {
            drop(s);
            self.inner.core.notify(ModelId::Manage);
            return ManageWork::empty();
        }
        s.page.issue = None;
        let upload = s.page.owns_upload(id);
        s.work.push(Work { id, action });
        s.work_version += 1;
        drop(s);
        let end = Self {
            inner: self.inner.clone(),
            bound: Some((a, id, Scope::Connection)),
        };
        let scope = if upload { Scope::PluginUpload } else { Scope::Connection };
        let run = run(Self {
            inner: self.inner.clone(),
            bound: Some((a, id, scope)),
        });
        let task = self.inner.core.spawn(async move {
            run.await;
            let mut refresh = false;
            end.inner.release(a, |s| {
                let ended = s.end_work(id);
                refresh = ended && upload;
                ended
            });
            if refresh {
                end.refresh_plugin_page().wait().await;
            }
        });
        self.inner.core.notify(ModelId::Manage);
        ManageWork::started(id, task)
    }
    pub(super) async fn settle(&self, label: String, result: Result<(), ManageFailure>, section: ManageSection, close: impl FnOnce(&mut Page) -> bool) {
        let done = result.is_ok();
        self.finish(|s| match result {
            Ok(()) => {
                close(&mut s.page);
            }
            Err(e) => s.page.issue = Some(manage_issue(e, label)),
        });
        if done && self.inspect(|s| self.section(s)) == Some(section) {
            self.load_page(false).await;
        }
    }
    pub(super) fn finish(&self, apply: impl FnOnce(&mut State)) {
        let id = self.id();
        self.change(|s| {
            s.end_work(id);
            apply(s);
            true
        })
    }
}
