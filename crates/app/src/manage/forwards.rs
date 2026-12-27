//! The port forwarding tab of the firewall page: whether it is shown, which forward is selected in it, and where a jump leads.
//! `Tunnels` puts the rows together and lets go of a selection whose row is gone. `ForwardPage::read` is another number
//! after every read of the firewall.
//!
//! A jump may lead to a host that is not open yet. Its goal waits for that host and is met once the page can be read;
//! a watch of any other host drops it. A change of the firewall waits for the first reading of the rules and is then asked for
//! like one that was made there. If the page does not take it, it says so like for a change of its own. The question is
//! dropped if that reading fails, if the tab, the section or the connection changes, and if another change is asked for.

use super::*;
use crate::tunnels::HostForwardKey;

pub(crate) enum Goal {
    Forward(HostForwardKey),
    Service(String),
    Change(FirewallChange),
    Plugin(String),
}

pub(crate) struct ForwardPage {
    pub(crate) host: Uuid,
    pub(crate) line: Line,
    pub(crate) shown: bool,
    pub(crate) selected: Option<HostForwardKey>,
    pub(crate) read: u64,
    pub(crate) forwards: Option<Vec<wire::Forward>>,
    pub(crate) editable: bool,
    pub(crate) refusal: Option<String>,
}

impl Goal {
    pub(crate) fn section(&self) -> ManageSection {
        match self {
            Self::Forward(_) | Self::Change(_) => ManageSection::Firewall,
            Self::Service(_) => ManageSection::Services,
            Self::Plugin(_) => ManageSection::Plugins,
        }
    }
}

impl State {
    pub(super) fn reach_goal(&mut self) -> bool {
        let Some((_, goal)) = self.goal.take_if(|(host, _)| self.host == Some(*host)) else {
            return false;
        };
        if self.page.section != goal.section() {
            self.leave_section();
            self.page.section = goal.section();
        }
        match goal {
            Goal::Forward(key) => (self.page.forwarding, self.page.forward) = (true, Some(key)),
            Goal::Change(_) => {
                self.page.forwarding = true;
                self.goal = self.host.map(|host| (host, goal));
            }
            Goal::Service(name) => {
                let row = self.page.unit(&name);
                self.page.service_target = Some(name);
                self.page.select(row);
            }
            Goal::Plugin(id) => self.open_plugin(id),
        }
        true
    }
}

impl State {
    pub(super) fn drop_question(&mut self) {
        self.goal.take_if(|(_, goal)| matches!(goal, Goal::Change(_)));
    }
}

impl ManageModel {
    pub(crate) fn aim(&self, host: Uuid, goal: Goal) {
        self.change(|s| {
            s.goal = Some((host, goal));
            s.host == Some(host) && s.status(self.inner.monitor.management(host)) == ManageStatus::Available && s.reach_goal()
        });
    }

    pub(crate) fn forward_page(&self) -> Option<ForwardPage> {
        let access = self.access().ok()?;
        self.inspect(|s| {
            let page = &s.page;
            let firewall = page.guard.firewall.as_ref();
            (page.section == ManageSection::Firewall && s.epoch == access.epoch).then(|| ForwardPage {
                host: access.host,
                line: access.line,
                shown: page.forwarding,
                selected: page.forward.clone(),
                read: page.reads[page::Scope::Firewall as usize],
                forwards: firewall.map(|view| view.forwards.clone()),
                editable: firewall.is_some_and(|view| view.can_edit_rules),
                refusal: s.refusal_text(&ManageAction::Firewall),
            })
        })?
    }

    pub(super) fn ask_goal(&self) {
        let mut goal = None;
        self.change(|s| {
            let here = s.page.section == ManageSection::Firewall;
            goal = s.goal.take_if(|(host, goal)| here && s.host == Some(*host) && matches!(goal, Goal::Change(_)));
            false
        });
        let Some((host, Goal::Change(change))) = goal else { return };
        if self.request_forward(host, change.clone()) {
            return;
        }
        self.change(|s| {
            let label = describe_change(GuardedChange::Firewall { change });
            if s.host == Some(host) && s.refuse(&ManageAction::Firewall, &label).is_none() {
                let message = crate::i18n::t("manage-firewall-not-applied");
                s.page.issue = Some(manage_issue(ManageFailure::Failed { message }, label));
            }
            s.host == Some(host)
        });
    }

    pub(crate) fn drop_forward(&self, key: &HostForwardKey) {
        self.change(|s| s.page.forward.take_if(|selected| selected == key).is_some());
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    /// Shows the forwards of the firewall page, or its rules.
    pub fn show_forwards(&self, on: bool) {
        self.change(|s| {
            if !on {
                s.drop_question();
            }
            std::mem::replace(&mut s.page.forwarding, on) != on
        });
    }

    pub fn select_forward(&self, key: Option<HostForwardKey>) {
        self.change(|s| {
            let changed = s.page.forward != key;
            s.page.forward = key;
            changed
        });
    }
}
