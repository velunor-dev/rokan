//! Only a live question can authorize a forced change. Login rows stay outside
//! the shared snapshot and are discarded as soon as their sheet closes.
//! The agent replaces the whole fail2ban allow list and every SSH setting, so clients
//! name one address and the SSH values they started from. The write reads the server
//! first and stops when that read fails or shows other values. A failed read keeps
//! the last known pane, because an empty one looks like an empty list.
//! A change that still waits for confirmation is known here, whichever page is open.
//! Its question or sheet needs the page it belongs to. Elsewhere it ends as a notice. The question of a
//! forward takes the place of one that still waits on that page.
//! For a chosen plugin port, only an applied change returns Some. Its value says whether the firewall read
//! that follows succeeded and still owned its ticket, so the next port can use it.
use super::*;
use crate::i18n::{Arg, t, tf};
use crate::sessions::ConfirmText;
use std::net::IpAddr;

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RuleDraft {
    pub kind: FirewallKind,
    pub old: Option<Rule>,
    pub direction: Direction,
    pub action: RuleAction,
    pub ports: String,
    pub proto: Option<RuleProtocol>,
    pub source: String,
    pub first: bool,
    pub comment: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RuleCheck {
    pub draft: RuleDraft,
    pub actions: Vec<RuleAction>,
    pub position: bool,
    pub port_error: Option<String>,
    pub source_error: Option<String>,
    pub comment_error: Option<String>,
    pub change: Option<FirewallChange>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SshDraft {
    pub ports: String,
    pub password: bool,
    pub pubkey: bool,
    pub root: RootLogin,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SshCheck {
    pub problem: Option<String>,
    pub change: Option<SshChange>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PortMigration {
    pub old: u16,
    pub new: u16,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FirewallQuestion {
    pub ticket: u64,
    pub change: FirewallChange,
    pub warning: Option<String>,
    pub text: ConfirmText,
    pub danger: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum FirewallNotice {
    Reverted { change: GuardedChange, others: bool },
    Automatic { last: LastOutcome, others: bool },
    Failed { issue: ManageIssue },
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SecuritySheet {
    Diagnostic { title: String, detail: String, overridden: bool },
    Ssh { initial: SshSettings },
    Logins,
    Ban { address: String },
    Allow,
    Remove { address: String },
    Jail { rule: JailInfo },
    Epel,
    ClosePort,
    Report { title: String, hint: String },
    Policy,
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct GuardState {
    pub question: Option<FirewallQuestion>,
    pub notice: Option<FirewallNotice>,
    pub verifying: Option<String>,
    pub verify_until: u64,
    pub retry_id: Option<String>,
    pub sheet: Option<SecuritySheet>,
    pub added_self: Option<String>,
    pub ssh_notice: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SecurityPane {
    pub state: Option<SecurityState>,
    pub link: Option<SshLink>,
    pub bans: Option<BanList>,
    pub allow: Vec<String>,
    pub rules: Vec<JailInfo>,
    pub clients: Vec<String>,
    pub manual_rules: Vec<String>,
    pub install_need: Option<EpelNeed>,
    pub ban_unavailable: Option<String>,
    pub migration: Option<PortMigration>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn rule_draft(kind: FirewallKind, old: Option<Rule>) -> RuleDraft {
    let action = old.as_ref().map_or(RuleAction::Allow, |r| r.action);
    let r = old.as_ref();
    RuleDraft {
        kind,
        action,
        first: action != RuleAction::Allow,
        direction: r.map_or(Direction::In, |r| r.direction),
        ports: r.map_or_else(String::new, |r| firewall::port_text(&r.ports)),
        proto: r.and_then(|r| r.protocol),
        source: r.and_then(|r| r.source.clone()).unwrap_or_default(),
        comment: r.and_then(|r| r.comment.clone()).unwrap_or_default(),
        old,
    }
}

fn parse_ports(input: &str) -> Result<Vec<PortRange>, String> {
    if input.is_empty() {
        return Ok(vec![]);
    }
    let invalid = || t("ui-fw-port-error");
    let port = |s: &str| s.parse::<u16>().ok().filter(|&v| v > 0 && !s.starts_with('+')).ok_or_else(invalid);
    let mut ports = vec![];
    for part in input.split(',') {
        if ports.len() == 15 {
            return Err(invalid());
        }
        let s = part.trim_matches(|c: char| c == '\t' || c.is_whitespace() && !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}'));
        let (from, to) = if let Some((a, b)) = s.split_once(':') {
            let pair = (port(a)?, port(b)?);
            if pair.0 >= pair.1 {
                return Err(t("ui-fw-range-error"));
            }
            pair
        } else {
            let n = port(s)?;
            (n, n)
        };
        ports.push(PortRange { from, to });
    }
    Ok(ports)
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardCheck {
    pub change: Option<FirewallChange>,
    pub source_problem: Option<String>,
    pub problem: Option<String>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn check_forward(kind: Option<FirewallKind>, protocol: RuleProtocol, port: &str, source: &str, address: &str, to_port: &str) -> ForwardCheck {
    let to = address.parse::<IpAddr>();
    let source_problem = match network(source) {
        _ if source.is_empty() => None,
        Some((ip, _)) if (ip.is_ipv4() || kind != Some(FirewallKind::Ufw)) && !to.as_ref().is_ok_and(|to| to.is_ipv4() != ip.is_ipv4()) => None,
        _ => Some(t("ui-fw-source-error")),
    };
    let problem = match to {
        _ if address.is_empty() => None,
        Ok(ip) if ip.is_loopback() => Some(t("ui-sec-loopback")),
        Ok(ip) if ip.is_ipv4() || kind != Some(FirewallKind::Ufw) => None,
        _ => Some(t("ui-fw-source-error")),
    };
    let number = |s: &str| s.parse::<u16>().ok().filter(|n| *n > 0);
    let text = |s: &str| (!s.is_empty()).then(|| s.into());
    let change = number(port)
        .zip(number(to_port))
        .filter(|_| source_problem.is_none() && problem.is_none())
        .map(|(port, to_port)| FirewallChange::AddForward {
            forward: Forward {
                protocol,
                port,
                source: text(source),
                to_address: text(address),
                to_port,
            },
        });
    ForwardCheck {
        change,
        source_problem,
        problem,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PolicyChoice {
    pub action: PolicyAction,
    pub title: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PolicyRow {
    pub direction: Direction,
    pub title: String,
    pub current: Option<PolicyAction>,
    pub choices: Vec<PolicyChoice>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn policy_rows(view: &FirewallView) -> Vec<PolicyRow> {
    use PolicyAction::*;
    let row = |direction, title, current, choices: &[(PolicyAction, String)]| PolicyRow {
        direction,
        title,
        current: match current {
            Some(RuleAction::Allow) => Some(Allow),
            Some(RuleAction::Deny | RuleAction::Drop) => Some(Deny),
            Some(RuleAction::Reject) => Some(Reject),
            None if view.kind == Some(FirewallKind::Firewalld) => Some(Default),
            _ => None,
        },
        choices: choices
            .iter()
            .map(|(action, title)| PolicyChoice {
                action: *action,
                title: title.clone(),
            })
            .collect(),
    };
    if view.kind == Some(FirewallKind::Firewalld) {
        let choices = [
            (Default, t("manage-firewall-default")),
            (Allow, t("ui-sec-zone-accept")),
            (Deny, rule_action_title(RuleAction::Drop)),
            (Reject, t("ui-sec-zone-reject")),
        ];
        let title = params("ui-sec-zone", "zone", view.zone.as_deref().unwrap_or_default());
        return vec![row(Direction::In, title, view.incoming, &choices)];
    }
    let choices = [
        (Allow, rule_action_title(RuleAction::Allow)),
        (Deny, rule_action_title(RuleAction::Deny)),
        (Reject, rule_action_title(RuleAction::Reject)),
    ];
    vec![
        row(Direction::In, t("manage-firewall-in"), view.incoming, &choices),
        row(Direction::Out, t("manage-firewall-out"), view.outgoing, &choices),
    ]
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BanDuration {
    pub seconds: u32,
    pub title: String,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn ban_durations(current: u32) -> Vec<BanDuration> {
    let mut values = vec![60, 300, 600, 1800, 3600, 21600, 86400, 604800, current];
    values.sort_unstable();
    values.dedup();
    values
        .into_iter()
        .map(|seconds| BanDuration {
            seconds,
            title: security_duration(seconds),
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AddressCheck {
    pub address: String,
    pub valid: bool,
    pub problem: Option<String>,
}

fn network(input: &str) -> Option<(IpAddr, u8)> {
    let (address, bits) = input.split_once('/').map_or((input, None), |(a, b)| (a, Some(b)));
    let ip = address.parse::<IpAddr>().ok()?;
    let width = if ip.is_ipv4() { 32 } else { 128 };
    let bits = match bits {
        Some(s) => s.parse().ok()?,
        None => width,
    };
    (bits <= width).then_some((ip, bits))
}

pub(super) fn contains(range: &str, address: &str) -> bool {
    let Some((ip, bits)) = network(range) else { return false };
    let Ok(client) = address.split('/').next().unwrap_or_default().parse::<IpAddr>() else {
        return false;
    };
    match (ip, client) {
        (IpAddr::V4(a), IpAddr::V4(b)) => (a.to_bits() ^ b.to_bits()).leading_zeros() >= bits.into(),
        (IpAddr::V6(a), IpAddr::V6(b)) => (a.to_bits() ^ b.to_bits()).leading_zeros() >= bits.into(),
        _ => false,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn check_rule(mut draft: RuleDraft, previous: RuleAction) -> RuleCheck {
    use RuleAction::*;
    let position = draft.kind == FirewallKind::Ufw;
    if draft.direction == Direction::Out && draft.action == Limit {
        draft.action = Allow
    }
    if draft.action != previous {
        draft.first = draft.action != Allow
    }
    let actions = if !position {
        vec![Allow, Reject, Drop]
    } else if draft.direction == Direction::In {
        vec![Allow, Deny, Reject, Limit]
    } else {
        vec![Allow, Deny, Reject]
    };
    let ports = parse_ports(&draft.ports);
    let source_error = (!draft.source.is_empty() && network(&draft.source).is_none()).then(|| t("ui-fw-source-error"));
    let c = &draft.comment;
    let comment_error = if c.starts_with('-') || c.contains(['\'', '"', '\\']) {
        Some(t("ui-fw-comment-error"))
    } else if c.chars().take(81).count() > 80 || c.chars().any(char::is_control) {
        Some(t("ui-fw-comment-length"))
    } else {
        None
    };
    let port_error = ports.as_ref().err().cloned();
    let change = ports
        .ok()
        .filter(|_| source_error.is_none() && comment_error.is_none() && actions.contains(&draft.action))
        .map(|ports| {
            let label = draft
                .old
                .as_ref()
                .filter(|r| r.ports == ports && r.protocol == draft.proto)
                .and_then(|r| r.label.clone());
            let rule = Rule {
                direction: draft.direction,
                action: draft.action,
                ports,
                protocol: draft.proto,
                source: (!draft.source.is_empty()).then(|| draft.source.clone()),
                label,
                comment: (position && !c.is_empty()).then(|| c.clone()),
            };
            let first = position && draft.first;
            match &draft.old {
                Some(old) => FirewallChange::Replace {
                    old: old.clone(),
                    new: rule,
                    first,
                },
                None => FirewallChange::Add { rule, first },
            }
        });
    RuleCheck {
        draft,
        actions,
        position,
        port_error,
        source_error,
        comment_error,
        change,
    }
}

fn problem(settings: &SshSettings, link: &SshLink) -> Option<String> {
    let key = link.method == LoginMethod::Publickey;
    if key && !settings.pubkey {
        return Some(t("manage-ssh-pubkey"));
    }
    if !key && !settings.password {
        return Some(t("manage-ssh-password"));
    }
    (link.user == "root" && (settings.root == RootLogin::No || settings.root == RootLogin::ProhibitPassword && !key)).then(|| t("manage-ssh-root"))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn check_ssh(draft: SshDraft, current: SshSettings, link: SshLink, firewall: bool) -> SshCheck {
    let mut settings = SshSettings {
        ports: vec![],
        password: draft.password,
        pubkey: draft.pubkey,
        root: draft.root,
    };
    let problem = problem(&settings, &link);
    let change = (|| {
        for part in draft.ports.split(',') {
            let n = part
                .trim_matches(|c| {
                    matches!(
                        c,
                        '\t' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
                    )
                })
                .parse::<u16>()
                .ok()?;
            if n == 0 || settings.ports.contains(&n) {
                return None;
            }
            settings.ports.push(n);
        }
        let added: Vec<_> = settings.ports.iter().copied().filter(|p| !current.ports.contains(p)).collect();
        if !added.is_empty() {
            settings.ports = current.ports;
            settings.ports.extend_from_slice(&added)
        }
        settings.ports.contains(&link.port).then_some(SshChange {
            settings,
            open: if firewall { added } else { vec![] },
            close: vec![],
        })
    })();
    SshCheck { problem, change }
}

fn params(key: &str, k: &str, v: impl ToString) -> String {
    tf(key, &[(k, Arg::Str(v.to_string()))])
}
fn summary(change: &FirewallChange) -> String {
    firewall::summary(change, &crate::i18n::current())
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn describe_change(change: GuardedChange) -> String {
    match change {
        GuardedChange::Ssh { change } => format!(
            "{} · {}",
            t("manage-ssh-settings"),
            change.settings.ports.iter().map(u16::to_string).collect::<Vec<_>>().join(", ")
        ),
        GuardedChange::Firewall { change } => match change {
            FirewallChange::Ping { block } => t(if block { "ui-sec-ping" } else { "ui-sec-unping" }),
            FirewallChange::Enable { .. } | FirewallChange::Disable => summary(&change),
            _ => tf(
                "ui-fw-change",
                &[("action", Arg::Str(t(firewall::action(&change)))), ("rule", Arg::Str(summary(&change)))],
            ),
        },
    }
}

impl FirewallView {
    pub(super) fn flags(&mut self) {
        self.can_switch = self.kind.is_some() && self.pending.is_none();
        self.can_edit_rules = self.can_switch && (self.kind == Some(FirewallKind::Ufw) || self.enabled);
        self.allow_port = self.ssh_port.filter(|_| self.can_allow_ssh);
        self.install_package = self
            .installer
            .filter(|_| self.kind.is_none())
            .map(|i| if i == Installer::Dnf { Package::Firewalld } else { Package::Ufw });
        self.installation_text = if self.kind.is_none() {
            Some(t("ui-firewall-absent"))
        } else if !self.enabled {
            Some(t("ui-firewall-installed-inactive"))
        } else {
            None
        };
        self.install_title = self
            .install_package
            .map(|p| params("ui-firewall-install", "name", if p == Package::Firewalld { "firewalld" } else { "ufw" }));
    }
    pub(super) fn question(&self, change: FirewallChange, warning: Option<String>, host: String, ticket: u64) -> FirewallQuestion {
        use FirewallChange::*;
        let zone = self.kind == Some(FirewallKind::Firewalld);
        let force = warning.is_some();
        let rule = |r: &Rule| {
            let mut out = summary(&Delete { rule: r.clone() });
            if r.source.is_none() {
                out.push_str(" · ");
                out.push_str(&t("ui-fw-any-source"))
            }
            out
        };
        let note = |yes, key| if yes { format!("\n{}", t(key)) } else { String::new() };
        let (title, message, action, danger) = match &change {
            Policy { .. } => (
                t("ui-sec-policy"),
                summary(&change) + &note(zone, "ui-sec-reload"),
                if force { "ui-fw-force-edit" } else { "ui-sec-apply" },
                force,
            ),
            AddForward { forward } => (
                t("ui-sec-add-forward"),
                summary(&change) + &note(forward.to_address.is_some(), "ui-sec-masq"),
                "ui-fw-add",
                false,
            ),
            DeleteForward { .. } => (t("manage-firewall-forward-delete"), summary(&change), "ui-delete", true),
            Ping { block } => (
                t(if *block { "ui-sec-block-ping" } else { "ui-sec-unping" }),
                if *block { t("ui-sec-ping-note") } else { host },
                if *block { "ui-sec-deny" } else { "ui-sec-apply" },
                false,
            ),
            Enable { .. } => (
                params("ui-fw-enable-title", "host", host),
                if zone {
                    t("ui-fw-enable-firewalld")
                } else if let Some(p) = self.allow_port {
                    params("ui-fw-enable-missing", "port", p)
                } else if self.ssh_port.is_none() {
                    t("ui-fw-enable-unknown")
                } else {
                    params("ui-fw-enable-detail", "count", self.entries.len())
                },
                "manage-firewall-enable",
                false,
            ),
            Disable => (
                params("ui-fw-disable-title", "host", host),
                t(if zone { "ui-fw-firewalld-disable-detail" } else { "ui-fw-disable-detail" }),
                "manage-firewall-disable",
                true,
            ),
            Delete { rule: r } => (
                t("ui-fw-delete-title"),
                params(
                    if force {
                        "ui-fw-summary"
                    } else if r.action == RuleAction::Allow {
                        "ui-fw-delete-allow"
                    } else {
                        "ui-fw-delete-other"
                    },
                    "rule",
                    rule(r),
                ),
                if force { "ui-fw-force-delete" } else { "manage-firewall-delete" },
                true,
            ),
            Replace { old, new, .. } => (
                t("ui-fw-edit-title"),
                params("ui-fw-summary", "rule", format!("{} → {}", rule(old), rule(new))),
                "ui-fw-force-edit",
                true,
            ),
            Add { rule: r, .. } => (t("manage-firewall-add"), rule(r), "ui-site-open", force),
        };
        FirewallQuestion {
            ticket,
            change,
            warning,
            text: ConfirmText {
                title,
                message,
                action: t(action),
            },
            danger,
        }
    }
}

struct Chosen<'a> {
    id: &'a str,
    index: u32,
    sha: &'a str,
    done: tokio::sync::oneshot::Sender<Option<bool>>,
}

#[derive(Default)]
pub(super) struct Protection {
    pub control: GuardState,
    pub plugin_port: Option<(String, u32)>,
    pub firewall: Option<FirewallView>,
    pub security: SecurityPane,
    pub logins: Option<Logins>,
    login_failure: Option<ManageIssue>,
    pub version: u64,
    pub fw_version: u64,
    pub sec_version: u64,
    pub login_version: u64,
    last: Option<String>,
}

impl Protection {
    pub fn clear(&mut self) {
        if self.control.verifying.is_none() && self.control.retry_id.is_none() {
            self.plugin_port = None;
        }
        self.set_sheet(None);
        self.edit(|c| {
            c.question = None;
        });
    }
    pub fn edit(&mut self, f: impl FnOnce(&mut GuardState)) -> bool {
        let old = self.control.clone();
        f(&mut self.control);
        let changed = old != self.control;
        self.version += u64::from(changed);
        changed
    }
    pub(super) fn receive_logins(&mut self, result: Result<Logins, ManageFailure>) -> bool {
        if self.control.sheet != Some(SecuritySheet::Logins) {
            return false;
        }
        let (rows, issue) = match result {
            Ok(rows) => (Some(rows), None),
            Err(e) => (None, Some(e.into())),
        };
        if self.logins == rows && self.login_failure == issue {
            return false;
        }
        self.logins = rows;
        self.login_failure = issue;
        self.login_version += 1;
        true
    }
    fn set_sheet(&mut self, sheet: Option<SecuritySheet>) -> bool {
        if sheet != Some(SecuritySheet::Logins) && (self.logins.is_some() || self.login_failure.is_some()) {
            self.logins = None;
            self.login_failure = None;
            self.login_version += 1
        }
        self.edit(|c| c.sheet = sheet)
    }
    fn receive(&mut self, fw: FirewallView) -> bool {
        if self.firewall.as_ref() == Some(&fw) && (fw.pending.is_none() || self.control.verifying.is_some() || self.control.retry_id.is_some()) {
            return false;
        }
        let mut automatic = false;
        if let Some(last) = &fw.last
            && !matches!(last.kind, LastKind::RevertFailed { .. })
            && self.last.as_ref() != Some(&last.id)
        {
            self.last = Some(last.id.clone());
            automatic = true;
        }
        self.edit(|c| {
            c.retry_id = None;
            c.verifying = fw.pending.as_ref().map(|p| describe_change(p.change.clone()));
            if let Some(p) = &fw.pending {
                c.verify_until = crate::monitor::now() / 1000 + u64::from(p.seconds)
            }
            if let Some(last) = &fw.last {
                match last.kind {
                    LastKind::RevertFailed { .. } => {
                        c.retry_id = Some(last.id.clone());
                        c.verifying = None;
                        c.notice = None
                    }
                    LastKind::AutoReverted { other_changes } | LastKind::Unconfirmed { other_changes } => {
                        if automatic {
                            c.notice = Some(FirewallNotice::Automatic {
                                last: last.clone(),
                                others: other_changes,
                            })
                        }
                    }
                }
            } else if matches!(c.notice, Some(FirewallNotice::Automatic { .. })) {
                c.notice = None
            }
        });
        if fw.pending.is_none() && self.control.question.is_none() && self.firewall.as_ref().is_some_and(|old| old.pending.is_some()) {
            self.plugin_port = None;
        }
        self.firewall = Some(fw);
        self.fw_version += 1;
        true
    }
    fn replace_security(&mut self, pane: SecurityPane) -> bool {
        if self.security == pane {
            return false;
        }
        self.version += u64::from(self.control.added_self.is_some() && self.security.allow != pane.allow);
        if matches!(pane.state.as_ref().map(|s| &s.fail2ban), Some(Fail2banState::Ready { .. })) {
            self.edit(|c| c.added_self = c.added_self.take().filter(|a| pane.allow.contains(a)));
        }
        self.security = pane;
        self.sec_version += 1;
        true
    }
    fn begin(&mut self, change: GuardedChange) {
        self.set_sheet(None);
        self.edit(|c| {
            c.question = None;
            c.notice = None;
            if matches!(change, GuardedChange::Ssh { .. }) {
                c.ssh_notice = None
            }
            c.verifying = Some(describe_change(change));
            c.verify_until = crate::monitor::now() / 1000 + 60;
        });
    }
}

impl SecurityPane {
    fn new(state: Option<SecurityState>, link: Option<SshLink>, bans: Option<BanList>, migration: Option<PortMigration>) -> Self {
        let mut p = Self {
            state,
            link,
            bans,
            ..Default::default()
        };
        p.migration = migration.filter(|m| {
            p.state
                .as_ref()
                .and_then(|s| s.ssh.as_ref())
                .is_some_and(|ssh| ssh.effective.ports.contains(&m.old) && ssh.effective.ports.contains(&m.new))
        });
        p.ban_unavailable = match p.state.as_ref().map(|s| &s.fail2ban) {
            None => Some(t("error-unavailable")),
            Some(Fail2banState::Missing { epel }) => {
                p.install_need = Some(*epel);
                Some(t("ui-sec-need"))
            }
            Some(Fail2banState::TooOld { .. }) => Some(t("ui-sec-old-version")),
            Some(Fail2banState::Ready { running, rules, allow, .. }) => {
                p.allow = allow.clone();
                for mut rule in rules.iter().cloned() {
                    if rule.kind == JailKind::Manual {
                        if let Some(first) = p.rules.iter_mut().find(|r| r.kind == JailKind::Manual) {
                            first.banned += rule.banned;
                            continue;
                        }
                        rule.settings = None;
                    }
                    p.rules.push(rule);
                }
                (!running).then(|| t("ui-sec-not-running"))
            }
        };
        p.manual_rules = vec!["rokan-manual".into(), "rokan-manual-alt".into()];
        p.clients = p
            .allow
            .iter()
            .chain(p.bans.iter().flat_map(|list| list.bans.iter().map(|b| &b.address)))
            .filter(|a| p.includes(a))
            .cloned()
            .collect();
        p
    }
    fn includes(&self, range: &str) -> bool {
        self.link.as_ref().is_some_and(|l| contains(range, &l.client))
    }
    fn can_ban(&self, a: &str) -> bool {
        self.ban_unavailable.is_none() && self.link.is_some() && !self.includes(a) && !self.allow.iter().any(|b| contains(b, a) || contains(a, b))
    }
}

impl ManageModel {
    pub(super) async fn load_firewall(&self) -> bool {
        let Some(m) = self.begin(Scope::Firewall) else { return false };
        let mut fresh = false;
        let result = m.firewall().await;
        m.change(|s| match result {
            Ok(fw) => {
                fresh = true;
                let changed = s.page.guard.receive(fw);
                if changed {
                    s.check_plugin_question();
                }
                changed
            }
            Err(e) => {
                s.drop_question();
                s.page
                    .list_error(&[ManageSection::Firewall, ManageSection::Security, ManageSection::Plugins], e)
            }
        });
        if fresh {
            self.ask_goal();
        }
        fresh
    }
    pub(super) async fn load_security(&self) {
        const SHOWN: [ManageSection; 2] = [ManageSection::Security, ManageSection::Sites];
        if self.inspect(|s| matches!(s.running_package(), Some(Package::Fail2ban { .. }))) != Some(false) {
            return;
        }
        let Some(m) = self.begin(Scope::Security) else { return };
        let state = m.security().await;
        let running = matches!(
            &state,
            Ok(SecurityState {
                fail2ban: Fail2banState::Ready { running: true, .. },
                ..
            })
        );
        let bans = if running && m.inspect(|s| s.page.section) == Some(ManageSection::Security) {
            m.security_bans(None).await.map(Some)
        } else {
            state.as_ref().map(|_| None).map_err(Clone::clone)
        };
        let link = m.security_link().await.ok();
        m.change(|s| {
            let old = s.page.guard.security.clone();
            let mut changed = false;
            let state = state.map(Some).unwrap_or_else(|e| {
                changed |= s.page.list_error(&SHOWN, e);
                old.state
            });
            let bans = bans.unwrap_or_else(|e| {
                changed |= s.page.list_error(&SHOWN, e);
                old.bans
            });
            let migration = s.host.and_then(|h| s.migrations.get(&h).cloned());
            changed | s.page.guard.replace_security(SecurityPane::new(state, link.or(old.link), bans, migration))
        });
    }
    fn ask(&self, f: impl FnOnce(&FirewallView) -> Option<(FirewallChange, Option<String>)>) {
        if let Ok(access) = self.access() {
            self.ask_on(access, f);
        }
    }

    pub(crate) fn request_forward(&self, entry: Uuid, change: FirewallChange) -> bool {
        self.inner.state.lock().unwrap().drop_question();
        let access = self.access().ok().filter(|access| access.host == entry);
        access.is_some_and(|access| self.ask_on(access, |fw| fw.can_edit_rules.then_some((change, None))))
    }

    fn ask_on(&self, a: Access, f: impl FnOnce(&FirewallView) -> Option<(FirewallChange, Option<String>)>) -> bool {
        let host = self.inner.hosts.name(a.host);
        let mut asked = false;
        self.change(|s| {
            if s.epoch != a.epoch || s.line != Some(a.line) || s.refused(&ManageAction::Firewall) {
                return false;
            }
            let p = &mut s.page;
            if p.section != ManageSection::Firewall || p.guard.control.question.is_some() {
                return false;
            }
            let Some(fw) = p.guard.firewall.as_ref().filter(|v| v.can_switch) else {
                return false;
            };
            let Some((change, warning)) = f(fw) else { return false };
            let fw = fw.clone();
            let q = fw.question(change, warning, host, p.next_ticket());
            p.guard.set_sheet(None);
            asked = p.guard.edit(|c| c.question = Some(q));
            asked
        });
        asked
    }

    pub(super) async fn apply_plugin_port(&self, id: &str, index: u32, sha: &str) -> Option<bool> {
        let change = self.inspect(|s| s.plugin_rule(id, index)).flatten()?;
        let (done, result) = tokio::sync::oneshot::channel();
        self.guarded(GuardedChange::Firewall { change }, None, Some(Chosen { id, index, sha, done }))
            .wait()
            .await;
        result.await.ok().flatten()
    }

    fn guarded(&self, change: GuardedChange, answer: Option<(FirewallQuestion, bool)>, plugin: Option<Chosen<'_>>) -> Arc<ManageWork> {
        let (port, done) = plugin.map(|p| ((p.id, p.index, p.sha), p.done)).unzip();
        let mut accepted = change.clone();
        if let (
            Some((_, allow)),
            GuardedChange::Firewall {
                change: FirewallChange::Enable { allow_ssh },
            },
        ) = (&answer, &mut accepted)
        {
            *allow_ssh &= *allow
        }
        let force = answer.as_ref().is_some_and(|(q, _)| q.warning.is_some());
        let ssh = std::cell::Cell::new(None);
        let action = if matches!(change, GuardedChange::Ssh { .. }) {
            ManageAction::Ssh
        } else {
            ManageAction::Firewall
        };
        self.write(
            action,
            describe_change(change.clone()),
            |s| {
                let port = match port {
                    Some((id, index, sha)) => {
                        s.checked_plugin_port(id, index, sha, &change)?;
                        Some((id.to_owned(), index))
                    }
                    None if s.page.section == ManageSection::Plugins && answer.is_some() => {
                        s.check_plugin_question();
                        s.page.guard.plugin_port.clone()
                    }
                    _ => None,
                };
                let p = &mut s.page;
                let g = &p.guard;
                match &change {
                    GuardedChange::Firewall { change } => {
                        let fw = g.firewall.as_ref()?;
                        if p.section != ManageSection::Firewall && port.is_none() || !fw.can_switch {
                            return None;
                        }
                        if let Some((q, _)) = &answer {
                            if g.control.question.as_ref() != Some(q) || q.change != *change {
                                return None;
                            }
                        } else if g.control.question.is_some()
                            || !fw.can_edit_rules
                            || !matches!(change, FirewallChange::Add { .. } | FirewallChange::Replace { .. })
                        {
                            return None;
                        }
                    }
                    GuardedChange::Ssh { change } => {
                        let link = g.security.link.as_ref()?;
                        if p.section != ManageSection::Security
                            || g.firewall.as_ref().is_some_and(|v| v.pending.is_some())
                            || !change.settings.ports.contains(&link.port)
                            || problem(&change.settings, link).is_some()
                        {
                            return None;
                        }
                        ssh.set(match &g.control.sheet {
                            Some(SecuritySheet::Ssh { initial }) => Some(initial.clone()),
                            _ => g.security.state.as_ref().and_then(|s| Some(s.ssh.as_ref()?.effective.clone())),
                        });
                    }
                }
                p.guard.plugin_port = port;
                p.guard.begin(accepted.clone());
                Some(())
            },
            |m| {
                let edit = accepted.clone();
                let ssh = ssh.take();
                async move {
                    let applied = m.run_guarded(edit, force, ssh).await;
                    if let Some(done) = done {
                        let _ = done.send(applied);
                    }
                }
            },
        )
    }

    async fn run_guarded(&self, change: GuardedChange, force: bool, ssh: Option<SshSettings>) -> Option<bool> {
        let applied;
        match &change {
            GuardedChange::Firewall { change: edit } => {
                let result = self.firewall_apply(edit.clone(), force).await;
                applied = matches!(result, Ok(FirewallOutcome::Applied));
                let locked = matches!(result, Err(ManageFailure::Lockout { .. }));
                let host = self.bound.unwrap().0.host;
                let name = self.inner.hosts.name(host);
                let pending = self.inner.monitor.pending_firewall(host).is_some_and(|p| p.change == change);
                self.finish(|s| {
                    let p = &mut s.page;
                    let ticket = p.next_ticket();
                    let open = p.section == ManageSection::Firewall || p.section == ManageSection::Plugins && p.guard.plugin_port.is_some();
                    if !locked && !pending {
                        p.guard.plugin_port = None;
                    }
                    if let (Ok(FirewallOutcome::Applied), FirewallChange::Add { rule, .. }, Some(saved)) = (&result, edit, &mut s.saved_site)
                        && (rule.direction, rule.action, rule.protocol, &rule.source) == (Direction::In, RuleAction::Allow, Some(RuleProtocol::Tcp), &None)
                    {
                        let closed = &mut saved.result.closed_ports;
                        closed.retain(|port| !rule.ports.iter().any(|r| (r.from..=r.to).contains(port)));
                        p.site_version += 1;
                    }
                    let q = match &result {
                        Err(ManageFailure::Lockout { message }) if open => p
                            .guard
                            .firewall
                            .as_ref()
                            .map(|fw| fw.question(edit.clone(), Some(message.clone()), name, ticket)),
                        _ => None,
                    };
                    p.guard.edit(|c| {
                        c.verifying = None;
                        match result {
                            Err(ManageFailure::Lockout { .. }) if open => c.question = q,
                            Err(e) => c.notice = Some(FirewallNotice::Failed { issue: e.into() }),
                            Ok(FirewallOutcome::Reverted { other_changes }) => {
                                c.notice = Some(FirewallNotice::Reverted {
                                    change: change.clone(),
                                    others: other_changes,
                                })
                            }
                            Ok(FirewallOutcome::Applied) => {}
                        }
                    });
                    s.check_plugin_question();
                });
                if locked {
                    return None;
                }
            }
            GuardedChange::Ssh { change: edit } => {
                applied = false;
                let result = self.ssh_apply(edit.clone(), ssh).await;
                self.finish(|s| s.ssh_result(result, edit));
                self.load_security().await;
            }
        }
        let fresh = self.load_firewall().await;
        applied.then_some(fresh)
    }

    fn edit_allow(&self, edit: impl FnOnce(&mut Vec<String>) + Send + 'static) -> Arc<ManageWork> {
        self.security_write("manage-security-allow", |m| async move {
            let (_, mut list) = m.fail2ban().await?;
            edit(&mut list);
            m.security_allow(list).await
        })
    }
    fn security_write<F: Future<Output = Result<SecurityApplied, ManageFailure>> + Send + 'static>(
        &self,
        key: &'static str,
        run: impl FnOnce(Self) -> F,
    ) -> Arc<ManageWork> {
        let sheet = std::cell::Cell::new(None);
        self.write(
            ManageAction::Security,
            t(key),
            |s| {
                sheet.set(s.page.guard.control.sheet.clone());
                Some(())
            },
            |m| {
                let operation = run(m.same());
                let sheet = sheet.take();
                async move {
                    let result = operation.await;
                    let reload = matches!(result, Ok(_) | Err(ManageFailure::Conflict { .. }));
                    m.finish(|s| {
                        let p = &mut s.page;
                        let open = matches!(p.section, ManageSection::Security | ManageSection::Sites) && p.guard.control.sheet == sheet;
                        match result {
                            Ok(applied) => {
                                if open {
                                    p.guard.set_sheet(None);
                                }
                                if let Some(a) = applied.added_self {
                                    p.guard.edit(|c| c.added_self = Some(a));
                                }
                            }
                            Err(ManageFailure::Diagnostic { message, detail, kind }) if open => {
                                p.guard.set_sheet(Some(diagnostic(message, detail, kind)));
                            }
                            Err(e) => p.issue = Some(manage_issue(e, t(key))),
                        }
                    });
                    if reload {
                        m.load_security().await
                    }
                }
            },
        )
    }
}

fn diagnostic(title: String, detail: String, kind: DiagnosticKind) -> SecuritySheet {
    SecuritySheet::Diagnostic {
        title,
        detail,
        overridden: kind == DiagnosticKind::Overridden,
    }
}

impl State {
    pub(super) fn ssh_result(&mut self, result: Result<SshOutcome, ManageFailure>, change: &SshChange) {
        let open = self.page.section == ManageSection::Security && self.page.guard.control.sheet.is_none();
        let g = &mut self.page.guard;
        let added = change.settings.ports.iter().copied().find(|p| {
            g.security
                .state
                .as_ref()
                .and_then(|s| s.ssh.as_ref())
                .is_some_and(|ssh| !ssh.effective.ports.contains(p))
        });
        let old = g.security.link.as_ref().map(|l| l.port);
        let closing = g.security.migration.as_ref().is_some_and(|pair| !change.settings.ports.contains(&pair.old));
        g.edit(|c| {
            c.verifying = None;
            match result {
                Ok(SshOutcome::Applied { old_port, new_port }) => {
                    if let Some(host) = self.host {
                        if let Some(new) = new_port {
                            self.migrations.insert(host, PortMigration { old: old_port, new });
                        } else {
                            self.migrations.remove(&host);
                        }
                    }
                    c.ssh_notice = new_port.is_none().then(|| {
                        t(if added.is_some() || change.settings.ports.len() > 1 {
                            "ui-sec-keep"
                        } else {
                            "ui-sec-done"
                        })
                    });
                }
                Ok(SshOutcome::Reverted { other_changes }) => {
                    let title = added
                        .or(old)
                        .map(|p| params("ui-sec-failed", "port", p))
                        .unwrap_or_else(|| t("manage-firewall-reverted"));
                    let mut hint = if closing {
                        t("ui-sec-close-error")
                    } else if let (Some(old), Some(new)) = (old, added) {
                        tf("ui-sec-check", &[("old", Arg::Str(old.to_string())), ("port", Arg::Str(new.to_string()))])
                    } else {
                        t("manage-firewall-reverted")
                    };
                    if other_changes {
                        hint.push(' ');
                        hint.push_str(&t("ui-fw-others"))
                    }
                    if open {
                        c.sheet = Some(SecuritySheet::Report { title, hint })
                    } else {
                        let issue = ManageIssue {
                            message: title,
                            action: String::new(),
                            detail: Some(hint),
                        };
                        c.notice = Some(FirewallNotice::Failed { issue })
                    }
                }
                Err(ManageFailure::Diagnostic { message, detail, kind }) if open => c.sheet = Some(diagnostic(message, detail, kind)),
                Err(e) => c.notice = Some(FirewallNotice::Failed { issue: e.into() }),
            }
        });
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn firewall_state(&self) -> Option<FirewallView> {
        self.visible(|s| s.page.guard.firewall.clone())
    }
    pub fn guard_state(&self) -> GuardState {
        self.visible(|s| {
            let g = &s.page.guard;
            let mut state = g.control.clone();
            state.added_self = state.added_self.filter(|a| g.security.allow.contains(a));
            state
        })
    }
    pub fn security_state(&self) -> SecurityPane {
        self.visible(|s| s.page.guard.security.clone())
    }
    pub fn current_logins(&self) -> Option<Logins> {
        self.visible(|s| s.page.guard.logins.clone())
    }
    pub fn dismiss_firewall_notice(&self) {
        self.change(|s| s.page.guard.edit(|c| c.notice = None))
    }
    pub fn dismiss_ssh_notice(&self) {
        self.change(|s| s.page.guard.edit(|c| c.ssh_notice = None))
    }
    pub fn login_failure(&self, version: u64) -> Option<ManageIssue> {
        self.visible(|s| {
            let g = &s.page.guard;
            if g.login_version == version && g.control.sheet == Some(SecuritySheet::Logins) {
                g.login_failure.clone()
            } else {
                None
            }
        })
    }
    pub fn bannable_attackers(&self) -> Vec<String> {
        self.visible(|s| {
            let g = &s.page.guard;
            g.logins
                .iter()
                .flat_map(|l| &l.attackers)
                .filter(|a| !a.banned && g.security.can_ban(&a.address))
                .map(|a| a.address.clone())
                .collect()
        })
    }
    pub fn security_confirmation(&self) -> Option<ConfirmText> {
        self.visible(|s| match s.page.guard.control.sheet.as_ref()? {
            SecuritySheet::Remove { address } => Some(ConfirmText {
                title: params("ui-sec-remove", "address", address),
                message: t("ui-sec-remove-note"),
                action: t("ui-delete"),
            }),
            SecuritySheet::Epel => Some(ConfirmText {
                title: t("ui-sec-confirm-epel"),
                message: t("ui-sec-repo"),
                action: t("ui-sec-enable"),
            }),
            _ => None,
        })
    }
    /// A sheet shows the failure of its own submit, so it starts without an earlier one.
    pub fn set_security_sheet(&self, sheet: Option<SecuritySheet>) {
        self.change(|s| {
            let cleared = sheet.is_some() && s.page.issue.take().is_some();
            s.page.guard.set_sheet(sheet) | cleared
        })
    }
    pub fn open_site_ports(&self, ports: Vec<u16>) -> Arc<ManageWork> {
        if ports.is_empty() || ports.contains(&0) {
            return ManageWork::empty();
        }
        self.read(
            Scope::Ports,
            |s| (s.page.section == ManageSection::Sites).then_some(false),
            |m| async move {
                let Ok(fw) = m.firewall().await.map_err(|e| m.change(|s| s.page.error(e))) else {
                    return;
                };
                let host = m.inner.hosts.name(m.bound.unwrap().0.host);
                m.change(|s| {
                    s.leave_section();
                    s.page.section = ManageSection::Firewall;
                    if fw.can_edit_rules {
                        let q = fw.question(allow_ports(ports, RuleProtocol::Tcp), None, host, s.page.next_ticket());
                        s.page.guard.edit(|c| c.question = Some(q));
                    }
                    s.page.guard.receive(fw);
                    true
                });
            },
        )
    }
    pub fn request_rule_delete(&self, entry: FirewallEntry) {
        self.ask(|fw| {
            if !fw.can_edit_rules || !fw.entries.contains(&entry) {
                return None;
            }
            let FirewallEntry::Rule { rule, sole, .. } = entry else { return None };
            Some((
                FirewallChange::Delete { rule },
                fw.ssh_port.filter(|_| sole).map(|p| params("manage-firewall-ssh-lockout", "port", p)),
            ))
        });
    }
    pub fn toggle_firewall(&self) {
        self.ask(|fw| {
            Some((
                if fw.enabled {
                    FirewallChange::Disable
                } else {
                    FirewallChange::Enable {
                        allow_ssh: fw.allow_port.is_some(),
                    }
                },
                None,
            ))
        })
    }
    pub fn request_firewall(&self, change: FirewallChange) {
        self.ask(|fw| fw.can_edit_rules.then_some((change, None)))
    }
    pub fn answer_firewall(&self, ticket: u64, accept: bool, allow_ssh: bool) -> Arc<ManageWork> {
        let Some(q) = self.visible(|s| s.page.guard.control.question.clone()).filter(|q| q.ticket == ticket) else {
            return ManageWork::empty();
        };
        if !accept {
            self.change(|s| {
                if s.page.guard.control.question.as_ref() != Some(&q) {
                    return false;
                }
                s.page.guard.plugin_port = None;
                s.page.guard.edit(|c| c.question = None)
            });
            return ManageWork::empty();
        }
        self.guarded(GuardedChange::Firewall { change: q.change.clone() }, Some((q, allow_ssh)), None)
    }
    pub fn submit_rule(&self, draft: RuleDraft) -> Arc<ManageWork> {
        let previous = draft.action;
        let Some(change) = check_rule(draft, previous).change else {
            return ManageWork::empty();
        };
        self.guarded(GuardedChange::Firewall { change }, None, None)
    }
    pub fn retry_revert(&self) -> Arc<ManageWork> {
        let Some((id, change)) = self.visible(|s| {
            let g = &s.page.guard;
            let id = g.control.retry_id.as_ref()?;
            let pending = g.firewall.as_ref()?.pending.as_ref()?;
            (&pending.id == id).then(|| (id.clone(), pending.change.clone()))
        }) else {
            return ManageWork::empty();
        };
        self.write(
            ManageAction::Revert,
            t("manage-firewall-retry"),
            |s| (s.page.guard.control.retry_id.as_ref() == Some(&id)).then_some(()),
            |m| {
                let id = id.clone();
                async move {
                    let result = m.firewall_revert(id).await;
                    m.finish(|s| {
                        let p = &mut s.page;
                        match result {
                            Ok(FirewallOutcome::Reverted { other_changes }) => {
                                p.guard.plugin_port = None;
                                p.guard.edit(|c| {
                                    c.verifying = None;
                                    c.retry_id = None;
                                    c.notice = Some(FirewallNotice::Reverted { change, others: other_changes })
                                });
                            }
                            Err(e) => p.issue = Some(manage_issue(e, t("manage-firewall-retry"))),
                            _ => {}
                        }
                    });
                    m.load_firewall().await;
                }
            },
        )
    }
    pub fn show_logins(&self) -> Arc<ManageWork> {
        self.read(
            Scope::Logins,
            |s| {
                if s.page.section != ManageSection::Security {
                    return None;
                }
                Some(s.page.guard.set_sheet(Some(SecuritySheet::Logins)))
            },
            |m| async move {
                let result = m.security_logins().await;
                m.change(|s| s.page.guard.receive_logins(result))
            },
        )
    }
    pub fn check_address(&self, address: String, ban: bool) -> AddressCheck {
        self.visible(|s| {
            let sec = &s.page.guard.security;
            let address = address.trim().to_owned();
            let valid = !address.is_empty() && if ban { sec.can_ban(&address) } else { !sec.allow.contains(&address) };
            let problem = (ban && !valid && !address.is_empty()).then(|| t(if sec.includes(&address) { "manage-ban-current" } else { "manage-ban-allowed" }));
            AddressCheck { address, valid, problem }
        })
    }
    pub fn remove_allow(&self, address: String) -> Arc<ManageWork> {
        let asking = SecuritySheet::Remove { address: address.clone() };
        let ask = self.visible(|s| {
            let g = &s.page.guard;
            g.security
                .allow
                .contains(&address)
                .then(|| g.control.sheet.as_ref() != Some(&asking) && (g.security.includes(&address) || g.control.added_self.as_ref() == Some(&address)))
        });
        match ask {
            Some(false) => self.edit_allow(move |list| list.retain(|a| a != &address)),
            Some(true) => {
                self.set_security_sheet(Some(asking));
                ManageWork::empty()
            }
            None => ManageWork::empty(),
        }
    }
    pub fn add_allow(&self, address: String) -> Arc<ManageWork> {
        let check = self.check_address(address, false);
        if !check.valid {
            return ManageWork::empty();
        }
        self.edit_allow(move |list| {
            if !list.contains(&check.address) {
                list.push(check.address)
            }
        })
    }
    pub fn ban_address(&self, address: String, hours: u8) -> Arc<ManageWork> {
        if !self.check_address(address.clone(), true).valid {
            return ManageWork::empty();
        }
        self.security_write("manage-security-ban", |m| async move { m.security_ban(address, hours).await })
    }
    pub fn unban_address(&self, address: String) -> Arc<ManageWork> {
        self.security_write("manage-security-unban", |m| async move {
            m.security_unban(address).await.map(|_| SecurityApplied { added_self: None })
        })
    }
    pub fn edit_jail(&self, rule: JailInfo, settings: SiteBan, enabled: bool) -> Arc<ManageWork> {
        if !rule.managed || !matches!(rule.kind, JailKind::Sshd | JailKind::Recidive) {
            return ManageWork::empty();
        }
        self.security_write("manage-security-jail", move |m| async move {
            let (rules, _) = m.fail2ban().await?;
            if !rules
                .iter()
                .any(|r| r.kind == rule.kind && r.settings == rule.settings && r.enabled == rule.enabled)
            {
                return Err(ManageFailure::Conflict {
                    message: t("manage-security-conflict"),
                });
            }
            m.security_jail(rule.kind, settings, enabled).await
        })
    }
    pub fn close_old(&self, remove_rule: bool) -> Option<SshChange> {
        self.visible(|s| {
            let g = &s.page.guard;
            let sec = &g.security;
            let pair = sec.migration.as_ref()?;
            if sec.link.as_ref()?.port != pair.new {
                return None;
            }
            let mut settings = sec.state.as_ref()?.ssh.as_ref()?.effective.clone();
            settings.ports.retain(|p| *p != pair.old);
            let close = g
                .firewall
                .iter()
                .filter(|fw| remove_rule && fw.enabled)
                .flat_map(|fw| &fw.entries)
                .filter_map(|e| {
                    let FirewallEntry::Rule { rule: r, .. } = e else { return None };
                    (r.direction == Direction::In
                        && matches!(r.action, RuleAction::Allow | RuleAction::Limit)
                        && r.protocol != Some(RuleProtocol::Udp)
                        && r.ports == [PortRange { from: pair.old, to: pair.old }])
                    .then(|| r.clone())
                })
                .collect();
            Some(SshChange { settings, open: vec![], close })
        })
    }
    pub fn apply_ssh(&self, change: SshChange) -> Arc<ManageWork> {
        self.guarded(GuardedChange::Ssh { change }, None, None)
    }
}

#[cfg(any(test, feature = "mock"))]
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn sample_added_self(&self, address: String) {
        self.change(|s| s.page.guard.edit(|c| c.added_self = Some(address)))
    }
    pub fn sample_notice(&self, notice: FirewallNotice) {
        self.change(|s| s.page.guard.edit(|c| c.notice = Some(notice)))
    }
    pub fn sample_firewall(&self, view: FirewallView) {
        let mut view = view;
        view.flags();
        self.change(|s| s.page.guard.receive(view))
    }
    pub fn sample_security(&self, state: Option<SecurityState>, link: Option<SshLink>, bans: Option<BanList>) {
        self.change(|s| {
            let migration = s.host.and_then(|h| s.migrations.get(&h).cloned());
            s.page.guard.replace_security(SecurityPane::new(state, link, bans, migration))
        })
    }
    pub fn sample_ssh(&self, outcome: SshOutcome, change: SshChange) {
        self.change(|s| {
            s.ssh_result(Ok(outcome), &change);
            true
        })
    }
}

pub(super) fn allow_ports(ports: Vec<u16>, protocol: RuleProtocol) -> FirewallChange {
    let rule = Rule {
        direction: Direction::In,
        action: RuleAction::Allow,
        ports: ports.into_iter().map(|p| PortRange { from: p, to: p }).collect(),
        protocol: Some(protocol),
        source: None,
        label: None,
        comment: None,
    };
    FirewallChange::Add { rule, first: false }
}
