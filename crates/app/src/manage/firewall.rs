//! The line that supplied SSH_CONNECTION owns the entire change. A new watch,
//! line or unlock generation leaves the pending change to the agent's timer.
//! Keep the retry delay and both probes on the application runtime.
//!
//! `Guarded` makes the change on any host that has a line, also one whose page is not open. Whoever calls it says
//! through `current` whether the change may still go on.

use super::*;
use crate::i18n::{Arg, current};
use wire::{ManageError, Reverted, SshLink};

pub(super) fn action(change: &FirewallChange) -> &'static str {
    match change {
        FirewallChange::Add { .. } => "manage-firewall-add",
        FirewallChange::Replace { .. } => "manage-firewall-replace",
        FirewallChange::Delete { .. } => "manage-firewall-delete",
        FirewallChange::Enable { .. } => "manage-firewall-enable",
        FirewallChange::Disable => "manage-firewall-disable",
        FirewallChange::Policy { .. } => "manage-firewall-policy",
        FirewallChange::AddForward { .. } => "manage-firewall-forward-add",
        FirewallChange::DeleteForward { .. } => "manage-firewall-forward-delete",
        FirewallChange::Ping { .. } => "manage-firewall-ping",
    }
}

pub(super) fn port_text(ports: &[PortRange]) -> String {
    ports
        .iter()
        .map(|p| if p.from == p.to { p.from.to_string() } else { format!("{}:{}", p.from, p.to) })
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn action_key(action: RuleAction) -> &'static str {
    match action {
        RuleAction::Allow => "manage-firewall-allow",
        RuleAction::Deny => "manage-firewall-deny",
        RuleAction::Reject => "manage-firewall-reject",
        RuleAction::Limit => "manage-firewall-limit",
        RuleAction::Drop => "manage-firewall-drop",
    }
}

fn remote(direction: Direction, address: &str, lang: &str) -> String {
    Text::new(match direction {
        Direction::In => "manage-firewall-source",
        Direction::Out => "manage-firewall-destination",
    })
    .arg("source", Arg::Str(address.into()))
    .render(lang)
}

pub(crate) fn rule_summary(rule: &Rule, lang: &str) -> String {
    let mut parts = vec![Text::new(action_key(rule.action)).render(lang)];
    if rule.direction == Direction::Out {
        parts.push(Text::new("manage-firewall-out").render(lang));
    }
    if !rule.ports.is_empty() || rule.protocol.is_some() || rule.source.is_none() {
        let mut ports = if rule.ports.is_empty() {
            Text::new("manage-firewall-all").render(lang)
        } else {
            port_text(&rule.ports)
        };
        if let Some(protocol) = rule.protocol {
            ports.push_str(match protocol {
                RuleProtocol::Tcp => "/TCP",
                RuleProtocol::Udp => "/UDP",
            });
        }
        if let Some(label) = &rule.label {
            ports = format!("{label} ({ports})");
        }
        parts.push(ports);
    }
    if let Some(source) = &rule.source {
        parts.push(remote(rule.direction, source, lang));
    }
    parts.join(" · ")
}

pub(super) fn summary(change: &FirewallChange, lang: &str) -> String {
    match change {
        FirewallChange::Add { rule, .. } | FirewallChange::Delete { rule } => rule_summary(rule, lang),
        FirewallChange::Replace { old, new, .. } => format!("{} → {}", rule_summary(old, lang), rule_summary(new, lang)),
        FirewallChange::AddForward { forward: f } | FirewallChange::DeleteForward { forward: f } => format!(
            "{}/{:?} → {}{}{}",
            f.port,
            f.protocol,
            f.to_address.as_ref().map(|a| format!("{a}:")).unwrap_or_default(),
            f.to_port,
            f.source.as_ref().map(|s| format!(" · {}", remote(Direction::In, s, lang))).unwrap_or_default()
        ),
        FirewallChange::Policy { direction, action } => format!(
            "{} · {}",
            Text::new(match direction {
                Direction::In => "manage-firewall-in",
                Direction::Out => "manage-firewall-out",
            })
            .render(lang),
            Text::new(match action {
                PolicyAction::Allow => "manage-firewall-allow",
                PolicyAction::Deny => "manage-firewall-deny",
                PolicyAction::Reject => "manage-firewall-reject",
                PolicyAction::Default => "manage-firewall-default",
            })
            .render(lang)
        ),
        FirewallChange::Ping { block } => Text::new(if *block { "manage-firewall-deny" } else { "manage-firewall-allow" }).render(lang),
        _ => Text::new(action(change)).render(lang),
    }
}

type WriteResult<T> = Result<T, (ManageFailure, Text)>;

pub(crate) struct Guarded<'a> {
    pub(crate) core: &'a Core,
    pub(crate) monitor: &'a Monitor,
    pub(crate) host: Uuid,
    pub(crate) line: Line,
    pub(crate) current: &'a (dyn Fn() -> bool + Sync),
}

pub(crate) enum Cause {
    Stopped,
    Fault(ManageFault),
    Agent(ManageError),
}

pub(crate) struct Refused {
    pub(crate) cause: Cause,
    request: Option<Box<ManageRequest>>,
    ssh: bool,
}

impl Refused {
    pub(crate) fn new(cause: Cause) -> Self {
        Self {
            cause,
            request: None,
            ssh: false,
        }
    }

    pub(crate) fn guarded(&self) -> bool {
        use ManageRequest::{FirewallState, GuardedApply, GuardedConfirm, GuardedRevert};
        matches!(
            self.request.as_deref(),
            Some(FirewallState { .. } | GuardedApply { .. } | GuardedConfirm { .. } | GuardedRevert { .. })
        )
    }

    pub(crate) fn explain(self) -> (ManageFailure, Text) {
        match self.cause {
            Cause::Stopped => failed(Text::new("manage-unavailable")),
            Cause::Fault(fault) => (ManageFailure::transport(fault), Text::new(fault_key(fault))),
            Cause::Agent(error) => agent_error(self.request.as_deref(), error, self.ssh),
        }
    }
}

fn failed(text: Text) -> (ManageFailure, Text) {
    (
        ManageFailure::Failed {
            message: text.render(&current()),
        },
        text,
    )
}

fn agent_error(request: Option<&ManageRequest>, error: ManageError, ssh: bool) -> (ManageFailure, Text) {
    use ManageError as E;
    let diagnostic = |key, detail| {
        let text = Text::new(key);
        (
            ManageFailure::Diagnostic {
                message: text.render(&current()),
                detail,
                kind: DiagnosticKind::Other,
            },
            text,
        )
    };
    if ssh
        || matches!(
            request,
            Some(ManageRequest::GuardedApply {
                change: GuardedChange::Ssh { .. },
                ..
            })
        )
    {
        let key = match error {
            E::SshSettingLockout { reason } => errors::lockout(reason),
            E::SshOverridden { .. } => "manage-ssh-overridden",
            E::Conflict => {
                let text = Text::new("manage-security-conflict");
                return (
                    ManageFailure::Conflict {
                        message: text.render(&current()),
                    },
                    text,
                );
            }
            E::RevertFailed { message } => return diagnostic("manage-ssh-restore", message),
            E::Failed { message } => return diagnostic("manage-ssh-failed", message),
            _ => "manage-ssh-failed",
        };
        return (ManageFailure::agent(error), Text::new(key));
    }
    let text = match error {
        E::SshLockout => {
            let Some(ManageRequest::GuardedApply {
                link: Some(link),
                change: GuardedChange::Firewall { change },
                ..
            }) = request
            else {
                return failed(Text::new("manage-unavailable"));
            };
            let key = if matches!(change, FirewallChange::Policy { .. }) {
                "manage-fw-policy-lockout"
            } else if matches!(change, FirewallChange::Replace { .. }) {
                "manage-firewall-ssh-lockout-replace"
            } else {
                "manage-firewall-ssh-lockout"
            };
            let text = Text::new(key).arg("port", Arg::Str(link.port.to_string()));
            return (
                ManageFailure::Lockout {
                    message: text.render(&current()),
                },
                text,
            );
        }
        E::RevertFailed { message } => return diagnostic("manage-firewall-revert-failed", message),
        E::RuntimeDiffers => Text::new("manage-fw-save-runtime"),
        E::SecurityRestoreFailed { message } => return diagnostic("manage-security-restore", message),
        E::Conflict => Text::new("manage-firewall-conflict"),
        E::Invalid => Text::new("manage-firewall-invalid"),
        E::Failed { message } => return diagnostic("manage-firewall-not-applied", message),
        E::Busy => Text::new("manage-busy"),
        E::Timeout => Text::new("manage-timeout"),
        E::NotFound => Text::new("manage-not-found"),
        E::UserUnavailable => Text::new("manage-user-unavailable"),
        E::SiteCommand { .. }
        | E::Rejected { .. }
        | E::Broken { .. }
        | E::ReloadFailed { .. }
        | E::Listen { .. }
        | E::Site { .. }
        | E::Cert { .. }
        | E::InUse { .. }
        | E::BanRefused { .. }
        | E::SshOverridden { .. }
        | E::SshSettingLockout { .. }
        | E::Unavailable { .. } => Text::new("manage-unavailable"),
        E::Plugin { .. } => Text::new("plugin-refused"),
    };
    let failure = match error {
        E::Conflict => ManageFailure::Conflict {
            message: text.render(&current()),
        },
        E::Invalid => ManageFailure::Invalid {
            message: text.render(&current()),
        },
        other => ManageFailure::agent(other),
    };
    (failure, text)
}

impl Inner {
    pub(super) async fn ssh_link(&self, access: Access) -> Option<SshLink> {
        let cell = {
            let state = self.state.lock().unwrap();
            if state.epoch != access.epoch || state.line != Some(access.line) {
                return None;
            }
            state.ssh_link.clone()
        };
        cell.get_or_init(|| self.core.backend.ssh_link(access.host, access.line)).await.clone()
    }

    pub(super) async fn apply(&self, access: Access, change: GuardedChange, force: bool, port: Option<u16>) -> WriteResult<FirewallOutcome> {
        let link = self.ssh_link(access).await;
        let current = || self.current(access);
        let result = self.guarded(access, &current).apply(change, link, force, port).await;
        result.map_err(|refused| self.explain(access, refused))
    }

    async fn revert(&self, access: Access, id: String) -> WriteResult<FirewallOutcome> {
        let current = || self.current(access);
        let result = self.guarded(access, &current).revert(id).await;
        result.map_err(|refused| self.explain(access, refused))
    }

    fn guarded<'a>(&'a self, access: Access, current: &'a (dyn Fn() -> bool + Sync)) -> Guarded<'a> {
        Guarded {
            core: &self.core,
            monitor: &self.monitor,
            host: access.host,
            line: access.line,
            current,
        }
    }

    fn explain(&self, access: Access, refused: Refused) -> (ManageFailure, Text) {
        if let Cause::Fault(fault) = refused.cause {
            self.fault(access, fault);
        }
        refused.explain()
    }
}

impl Guarded<'_> {
    fn require_current(&self) -> Result<(), Refused> {
        (self.current)().then_some(()).ok_or_else(|| Refused::new(Cause::Stopped))
    }

    pub(crate) async fn write<T: serde::de::DeserializeOwned>(&self, request: ManageRequest) -> Result<T, Refused> {
        self.require_current()?;
        let reply = self.core.backend.manage(self.host, self.line, request.clone(), None).await;
        self.require_current()?;
        let body = reply.map_err(|fault| Refused::new(Cause::Fault(fault)))?;
        let refused = |error, ssh| Refused {
            cause: Cause::Agent(error),
            request: Some(Box::new(request.clone())),
            ssh,
        };
        match ManageReply::decode(&body).map_err(|e| refused(e, false))? {
            ManageReply::Data { data, truncated: false } => Ok(data),
            ManageReply::Data { .. } => Err(refused(ManageError::Invalid, false)),
            ManageReply::Error(error) => {
                let ssh = matches!(&request,ManageRequest::GuardedConfirm{id}|ManageRequest::GuardedRevert{id} if self.monitor.pending_firewall(self.host).is_some_and(|p| p.id==*id && matches!(p.change,GuardedChange::Ssh{..})));
                if let ManageRequest::GuardedConfirm { id } | ManageRequest::GuardedRevert { id } = &request {
                    if matches!(error, ManageError::RevertFailed { .. }) {
                        if let Some(pending) = self.monitor.pending_firewall(self.host).filter(|p| p.id == *id) {
                            self.monitor.set_pending_firewall(self.host, &pending, true);
                        }
                    } else if matches!(request, ManageRequest::GuardedConfirm { .. }) && error != ManageError::Busy {
                        self.monitor.clear_pending_firewall(self.host, id);
                    }
                }
                Err(refused(error, ssh))
            }
        }
    }

    pub(crate) async fn apply(&self, change: GuardedChange, link: Option<SshLink>, force: bool, port: Option<u16>) -> Result<FirewallOutcome, Refused> {
        let pending = self.begin(change, link, force).await?;
        self.prove(pending, port).await
    }

    pub(crate) async fn begin(&self, change: GuardedChange, link: Option<SshLink>, force: bool) -> Result<PendingChange, Refused> {
        let pending: PendingChange = self.write(ManageRequest::GuardedApply { change, link, force }).await?;
        self.monitor.set_pending_firewall(self.host, &pending, false);
        Ok(pending)
    }

    pub(crate) async fn prove(&self, pending: PendingChange, port: Option<u16>) -> Result<FirewallOutcome, Refused> {
        let reachable = || self.core.backend.reachable(self.host, self.line, port);
        let mut verified = reachable().await;
        self.require_current()?;
        if !verified {
            tokio::time::sleep(Duration::from_secs(3)).await;
            self.require_current()?;
            verified = reachable().await;
        }
        let id = pending.id;
        if verified {
            self.write::<()>(ManageRequest::GuardedConfirm { id: id.clone() }).await?;
            self.monitor.clear_pending_firewall(self.host, &id);
            Ok(FirewallOutcome::Applied)
        } else {
            self.revert(id).await
        }
    }

    pub(crate) async fn revert(&self, id: String) -> Result<FirewallOutcome, Refused> {
        let result: Reverted = self.write(ManageRequest::GuardedRevert { id: id.clone() }).await?;
        self.monitor.clear_pending_firewall(self.host, &id);
        Ok(FirewallOutcome::Reverted {
            other_changes: result.other_changes,
        })
    }
}

pub(crate) fn sync_pending(monitor: &Monitor, host: Uuid, previous: Option<PendingChange>, state: &FirewallState) {
    if let Some(pending) = &state.pending {
        let failed = state
            .last
            .as_ref()
            .is_some_and(|last| last.id == pending.id && matches!(last.kind, LastKind::RevertFailed { .. }));
        monitor.set_pending_firewall(host, pending, failed);
    } else if let Some(previous) = previous {
        monitor.clear_pending_firewall(host, &previous.id);
    }
}

impl FirewallView {
    pub(crate) fn new(state: FirewallState, ssh_port: Option<u16>) -> Self {
        let can_allow_ssh = state.kind == Some(FirewallKind::Ufw)
            && !state.enabled
            && ssh_port.is_some()
            && state.entries.iter().all(|e| matches!(e, FirewallEntry::Rule { current: false, .. }));
        let mut view = Self {
            can_switch: false,
            can_edit_rules: false,
            allow_port: None,
            install_package: None,
            install_title: None,
            installation_text: None,
            installer: state.installer,
            kind: state.kind,
            version: state.version,
            enabled: state.enabled,
            incoming: state.incoming,
            outgoing: state.outgoing,
            zone: state.zone,
            other_zones: state.other_zones,
            entries: state.entries,
            forwards: state.forwards,
            outbound: state.outbound,
            ping_blocked: state.ping_blocked,
            notes: state.notes,
            docker: state.docker,
            pending: state.pending,
            last: state.last,
            ssh_port,
            can_allow_ssh,
        };
        view.flags();
        view
    }
}

impl ManageModel {
    pub(super) async fn firewall(&self) -> Result<FirewallView, ManageFailure> {
        let access = self.access()?;
        let link = self.inner.ssh_link(access).await;
        let ssh_port = link.as_ref().map(|link| link.port);
        let previous = self.inner.monitor.pending_firewall(access.host);
        let (state, _) = self.request_on::<FirewallState>(access, ManageRequest::FirewallState { link }).await?;
        self.inner.set_installer(access, state.installer);
        sync_pending(&self.inner.monitor, access.host, previous, &state);
        Ok(FirewallView::new(state, ssh_port))
    }

    pub(super) async fn firewall_apply(&self, change: FirewallChange, force: bool) -> Result<FirewallOutcome, ManageFailure> {
        let access = self.access()?;
        let inner = self.inner.clone();
        self.inner
            .core
            .spawn(async move {
                let action = action(&change);
                let target = summary(&change, &current());
                let result = inner.apply(access, GuardedChange::Firewall { change }, force, None).await;
                let detail = match &result {
                    Ok(FirewallOutcome::Applied) => None,
                    Ok(FirewallOutcome::Reverted { other_changes }) => Some(Text::new(if *other_changes {
                        "manage-firewall-reverted-others"
                    } else {
                        "manage-firewall-reverted"
                    })),
                    Err((_, reason)) => Some(reason.clone()),
                };
                inner.record_management(access, action, target, detail);
                result.map_err(|(failure, _)| failure)
            })
            .await
            .map_err(|_| ManageFailure::unavailable())?
    }

    pub(super) async fn firewall_revert(&self, id: String) -> Result<FirewallOutcome, ManageFailure> {
        let access = self.access()?;
        let inner = self.inner.clone();
        self.inner
            .core
            .spawn(async move {
                let target = inner
                    .monitor
                    .pending_firewall(access.host)
                    .filter(|p| p.id == id)
                    .and_then(|p| match &p.change {
                        GuardedChange::Firewall { change } => Some(summary(change, &current())),
                        _ => None,
                    })
                    .unwrap_or_else(|| id.clone());
                let result = inner.revert(access, id).await;
                inner.record_management(access, "manage-firewall-retry", target, result.as_ref().err().map(|(_, reason)| reason.clone()));
                result.map_err(|(failure, _)| failure)
            })
            .await
            .map_err(|_| ManageFailure::unavailable())?
    }
}
