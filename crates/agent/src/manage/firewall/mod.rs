//! All probes for a snapshot share one time budget. A missing executable is distinct
//! from a failed query. Never build a rule list from truncated command output.
//! Probe the firewalld version before edits to gate policy support.

mod firewalld;
mod guard;
pub(super) use guard::{apply, backup, restore};
pub(super) mod listen;
pub(crate) mod ufw;

use std::ffi::OsStr;
use std::time::Instant;

use rokan_collect::manage::{FirewallEntry, FirewallKind, FirewallNote, FirewallState, ManageError, PortRange, Rule, RuleAction, RuleProtocol, SshLink};
use rokan_collect::network::Network;

use super::{Manager, Output, Program, checked, exec};

pub(super) struct Reader<'a> {
    pub(super) manager: &'a Manager,
    pub(super) deadline: Instant,
}

impl Reader<'_> {
    fn fresh(&self) -> Self {
        Self {
            manager: self.manager,
            deadline: Instant::now() + self.manager.limits.timeout,
        }
    }

    pub(super) fn limits(&self) -> Result<exec::Limits<'static>, ManageError> {
        let left = crate::remaining(self.deadline).ok_or(ManageError::Timeout)?;
        Ok(exec::Limits {
            timeout: self.manager.limits.timeout.min(left),
            ..self.manager.limits.clone()
        })
    }

    fn run(&self, program: Program, args: &[&str]) -> Result<Output, ManageError> {
        let limits = self.limits()?;
        let args = args.iter().map(OsStr::new).collect::<Vec<_>>();
        let output = exec::run(program, &args, limits)?;
        if output.truncated {
            return Err(ManageError::Invalid);
        }
        Ok(output)
    }

    pub(super) fn text(&self, program: Program, args: &[&str]) -> Result<String, ManageError> {
        let output = checked(self.run(program, args)?)?;
        String::from_utf8(output.stdout).map_err(|_| ManageError::Invalid)
    }

    fn detect(&self) -> Result<(Option<FirewallKind>, bool), ManageError> {
        let ufw = match self.text(Program::Ufw, &["status"]) {
            Ok(text) => match text.lines().next() {
                Some("Status: active") => return Ok((Some(FirewallKind::Ufw), true)),
                Some("Status: inactive") => Some(FirewallKind::Ufw),
                _ => return Err(ManageError::Invalid),
            },
            Err(ManageError::Unavailable { .. }) => None,
            Err(error) => return Err(error),
        };
        let output = match self.run(Program::FirewallCmd, &["--state"]) {
            Ok(output) => output,
            Err(ManageError::Unavailable { .. }) => {
                self.manager.limits.check()?;
                return Ok((ufw, false));
            }
            Err(error) => return Err(error),
        };
        if output.stdout.trim_ascii() == b"not running" || output.stderr.trim_ascii() == b"not running" {
            return Ok((ufw.or(Some(FirewallKind::Firewalld)), false));
        }
        if checked(output)?.stdout.trim_ascii() != b"running" {
            return Err(ManageError::Invalid);
        }
        Ok((Some(FirewallKind::Firewalld), true))
    }
}

pub(crate) fn state(manager: &Manager, link: Option<&SshLink>) -> Result<FirewallState, ManageError> {
    let mut state = FirewallState::default();
    super::guard::status(manager, &mut state)?;
    let mut rules = match snapshot(manager, link) {
        Ok(rules) => rules,
        Err(_) if state.pending.is_some() || state.last.is_some() => return Ok(state),
        Err(e) => return Err(e),
    };
    rules.pending = state.pending;
    rules.last = state.last;
    let mut state = rules;
    let reader = Reader {
        manager,
        deadline: Instant::now() + manager.limits.timeout,
    };
    if !state.entries.is_empty()
        && let Err(e) = listen::mark(&reader, &mut state.entries)
        && state.pending.is_none()
        && state.last.is_none()
    {
        return Err(e);
    }
    let version = match state.kind {
        Some(FirewallKind::Ufw) => reader
            .text(Program::Ufw, &["version"])
            .ok()
            .and_then(|s| Some(s.lines().next()?.strip_prefix("ufw ")?.trim().to_owned())),
        Some(FirewallKind::Firewalld) if state.enabled => Some(std::mem::take(&mut state.version)),
        Some(FirewallKind::Firewalld) => reader.text(Program::FirewallCmd, &["--version"]).ok().map(|s| s.trim().to_owned()),
        None => None,
    };
    state.version = version
        .filter(|s| s.starts_with(|c: char| c.is_ascii_digit()) && !s.contains(char::is_whitespace))
        .unwrap_or_default();
    Ok(state)
}

pub(super) fn snapshot(manager: &Manager, link: Option<&SshLink>) -> Result<FirewallState, ManageError> {
    let reader = Reader {
        manager,
        deadline: Instant::now() + manager.limits.timeout,
    };
    let (kind, enabled) = reader.detect()?;
    let mut state = FirewallState {
        installer: super::packages::installer(&manager.limits),
        kind,
        enabled,
        docker: manager.etc.with_file_name("var/run/docker.sock").exists(),
        ..Default::default()
    };
    let link = match kind {
        Some(FirewallKind::Ufw) => {
            ufw::read(&reader, &mut state)?;
            link
        }
        Some(FirewallKind::Firewalld) if enabled => {
            let only_default = firewalld::read(&reader, &mut state)?;
            link.filter(|_| only_default)
        }
        _ => return Ok(state),
    };
    if let Some(link) = link {
        let mut count = 0;
        let mut last = None;
        for entry in &mut state.entries {
            if let FirewallEntry::Rule { rule, current, sole, .. } = entry
                && allows(rule, link)
            {
                *current = true;
                last = Some(sole);
                count += 1;
            }
        }
        if count == 1
            && enabled
            && state.incoming != Some(RuleAction::Allow)
            && let Some(sole) = last
        {
            *sole = true;
        }
    }
    Ok(state)
}

fn entry(text: &str, rule: Option<Rule>) -> FirewallEntry {
    match rule {
        Some(rule) => FirewallEntry::Rule {
            rule,
            listener: None,
            current: false,
            sole: false,
        },
        None => FirewallEntry::Raw { text: text.into() },
    }
}

fn protocol(value: &str) -> Option<RuleProtocol> {
    match value {
        "tcp" => Some(RuleProtocol::Tcp),
        "udp" => Some(RuleProtocol::Udp),
        _ => None,
    }
}

fn ports<'a>(values: impl Iterator<Item = &'a str>, separator: char) -> Option<(Vec<PortRange>, Option<RuleProtocol>)> {
    let mut tcp = Vec::new();
    let mut udp = Vec::new();
    for value in values {
        let (numbers, proto) = match value.split_once('/') {
            Some((numbers, name)) => (numbers, Some(protocol(name)?)),
            None if separator == ':' => (value, None),
            None => return None,
        };
        for number in numbers.split(',') {
            let range = port_range(number, separator)?;
            if proto != Some(RuleProtocol::Udp) {
                tcp.push(range.clone());
            }
            if proto != Some(RuleProtocol::Tcp) {
                udp.push(range);
            }
        }
    }
    match (tcp.is_empty(), udp.is_empty()) {
        (false, true) => Some((tcp, Some(RuleProtocol::Tcp))),
        (true, false) => Some((udp, Some(RuleProtocol::Udp))),
        (false, false) if tcp == udp => Some((tcp, None)),
        _ => None,
    }
}

fn port_range(value: &str, separator: char) -> Option<PortRange> {
    let (from, to) = match value.split_once(separator) {
        Some((a, b)) => {
            let (a, b) = (a.parse().ok()?, b.parse().ok()?);
            if a >= b {
                return None;
            }
            (a, b)
        }
        None => {
            let port = value.parse().ok()?;
            (port, port)
        }
    };
    (from > 0).then_some(PortRange { from, to })
}

pub(super) fn source(value: &str) -> Option<String> {
    value.parse::<Network>().ok().map(|network| network.to_string())
}

pub(super) fn allows(rule: &Rule, link: &SshLink) -> bool {
    if rule.direction != rokan_collect::manage::Direction::In
        || !matches!(rule.action, RuleAction::Allow | RuleAction::Limit)
        || rule.protocol == Some(RuleProtocol::Udp)
        || !rule.ports.is_empty() && !rule.ports.iter().any(|p| (p.from..=p.to).contains(&link.port))
    {
        return false;
    }
    let Some(value) = &rule.source else { return true };
    contains(value, &link.client)
}
pub(super) fn contains(value: &str, client: &str) -> bool {
    let network = |text: &str| text.parse::<Network>().ok();
    network(value).zip(network(client)).is_some_and(|(value, client)| value.covers(&client))
}
