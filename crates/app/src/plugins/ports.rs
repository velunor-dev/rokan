//! What the host's firewall does with a port. The first rule for every address decides, or else the default policy, and
//! an allowing rule for some addresses before a refusal makes the port `Limited`. ufw applies its rules in the order
//! they are listed; firewalld applies refusing rules before allowing ones, whatever their order.
//! With ufw, what allows after a refusal for some addresses, a rule or the default policy, makes the state `Unknown`:
//! who is let in would take comparing networks.
//! A port that no listed rule covers is `Unknown` too while there are rules this app cannot read.
//! `opening` is the rule that opens a port, if one is missing and this app may add it.
//! A `limit` rule lets connections through at a limited rate, so it counts as allowing.

use rokan_core::collect::manage::{Direction, FirewallChange, FirewallEntry, FirewallKind, Rule, RuleAction, RuleProtocol};
use rokan_plugin_core::manifest::Protocol;

use super::say;
use super::text::line;
use crate::manage::{FirewallView, allow_ports};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PortState {
    NoFirewall,
    Open,
    Limited,
    Closed,
    Unknown,
}

pub(crate) fn port_state(view: &FirewallView, port: u16, protocol: Protocol) -> (PortState, Option<FirewallEntry>) {
    if view.kind.is_none() || !view.enabled {
        return (PortState::NoFirewall, None);
    }
    let protocol = rule_protocol(protocol);
    let refuses = |rule: &Rule| matches!(rule.action, RuleAction::Deny | RuleAction::Reject | RuleAction::Drop);
    let mut rules: Vec<_> = view
        .entries
        .iter()
        .filter_map(|entry| match entry {
            FirewallEntry::Rule { rule, .. }
                if rule.direction == Direction::In
                    && rule.protocol.is_none_or(|p| p == protocol)
                    && (rule.ports.is_empty() || rule.ports.iter().any(|p| (p.from..=p.to).contains(&port))) =>
            {
                Some((entry, rule))
            }
            _ => None,
        })
        .collect();
    if view.kind == Some(FirewallKind::Firewalld) {
        rules.sort_by_key(|(_, rule)| !refuses(rule));
    }
    let (mut refused, mut limited) = (false, None);
    for (entry, rule) in rules {
        match (refuses(rule), rule.source.is_none()) {
            (true, false) => refused = view.kind == Some(FirewallKind::Ufw),
            (false, _) if refused => return (PortState::Unknown, None),
            (false, true) => return (PortState::Open, Some(entry.clone())),
            (false, false) => limited = limited.or(Some(entry)),
            (true, true) => {
                let state = if limited.is_some() { PortState::Limited } else { PortState::Closed };
                return (state, Some(limited.unwrap_or(entry).clone()));
            }
        }
    }
    let unread = view.entries.iter().any(|entry| matches!(entry, FirewallEntry::Raw { .. }));
    match limited {
        _ if view.incoming == Some(RuleAction::Allow) => (if refused { PortState::Unknown } else { PortState::Open }, None),
        Some(entry) => (PortState::Limited, Some(entry.clone())),
        None => (if unread { PortState::Unknown } else { PortState::Closed }, None),
    }
}

pub(crate) fn opening(view: &FirewallView, port: u16, protocol: Protocol) -> Option<FirewallChange> {
    let shut = view.can_edit_rules && matches!(port_state(view, port, protocol).0, PortState::Closed | PortState::Unknown);
    shut.then(|| allow_ports(vec![port], rule_protocol(protocol)))
}

pub(crate) fn moved(port: u16, used: u16, protocol: Protocol, lang: &str) -> String {
    say(
        "plugin-port-moved",
        &[("port", &port_name(port, protocol)), ("current", &port_name(used, protocol))],
        lang,
    )
}

fn rule_protocol(protocol: Protocol) -> RuleProtocol {
    match protocol {
        Protocol::Tcp => RuleProtocol::Tcp,
        Protocol::Udp => RuleProtocol::Udp,
    }
}

pub(crate) fn port_name(port: u16, protocol: Protocol) -> String {
    match protocol {
        Protocol::Tcp => format!("{port}/TCP"),
        Protocol::Udp => format!("{port}/UDP"),
    }
}

pub(super) fn open_text(state: PortState, rule: Option<&FirewallEntry>, lang: &str) -> Option<String> {
    match (state, rule) {
        (PortState::Open, _) => Some(say("plugin-confirm-port-open", &[], lang)),
        (PortState::Limited, Some(FirewallEntry::Rule { rule, .. })) => {
            let source = rule.source.as_deref().unwrap_or_default();
            Some(say("plugin-confirm-port-limited", &[("source", &line(source))], lang))
        }
        (PortState::Unknown, _) => Some(say("plugin-page-port-unknown", &[], lang)),
        _ => None,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use PortState::*;
    use RuleAction::*;
    use rokan_core::collect::manage::PortRange;

    pub(in crate::plugins) fn view(kind: Option<FirewallKind>, entries: Vec<FirewallEntry>) -> FirewallView {
        FirewallView {
            can_switch: true,
            can_edit_rules: true,
            allow_port: None,
            install_package: None,
            install_title: None,
            installation_text: None,
            installer: None,
            kind,
            version: String::new(),
            enabled: kind.is_some(),
            incoming: Some(Deny),
            outgoing: None,
            zone: None,
            other_zones: vec![],
            forwards: vec![],
            ping_blocked: None,
            outbound: false,
            entries,
            notes: vec![],
            docker: false,
            pending: None,
            last: None,
            ssh_port: None,
            can_allow_ssh: false,
        }
    }

    pub(in crate::plugins) fn rule(action: RuleAction, ports: &[(u16, u16)], protocol: Option<RuleProtocol>, source: Option<&str>) -> FirewallEntry {
        FirewallEntry::Rule {
            rule: Rule {
                direction: Direction::In,
                action,
                ports: ports.iter().map(|&(from, to)| PortRange { from, to }).collect(),
                protocol,
                source: source.map(Into::into),
                label: None,
                comment: None,
            },
            listener: None,
            current: false,
            sole: false,
        }
    }

    #[test]
    fn port_state_table() {
        let tcp = Some(RuleProtocol::Tcp);
        let ufw = |entries| view(Some(FirewallKind::Ufw), entries);
        let firewalld = |entries| view(Some(FirewallKind::Firewalld), entries);
        let exact = || rule(Allow, &[(6379, 6379)], tcp, None);
        let some = || rule(Allow, &[(6379, 6379)], tcp, Some("10.0.0.0/8"));
        let deny = || rule(Deny, &[(6379, 6379)], tcp, None);
        let network = |ports| rule(Deny, ports, None, Some("10.0.0.0/8"));
        let raw = || FirewallEntry::Raw { text: "?".into() };
        let mut out = exact();
        if let FirewallEntry::Rule { rule, .. } = &mut out {
            rule.direction = Direction::Out;
        }
        let mut disabled = ufw(vec![exact()]);
        disabled.enabled = false;
        let mut open = ufw(vec![some(), raw()]);
        open.incoming = Some(Allow);
        let mut open_but = ufw(vec![deny()]);
        open_but.incoming = Some(Allow);
        let mut open_but_some = ufw(vec![network(&[])]);
        open_but_some.incoming = Some(Allow);
        let mut firewalld_open = firewalld(vec![network(&[])]);
        firewalld_open.incoming = Some(Allow);
        for (name, view, state, decides) in [
            ("allowed by default but refused for some", open_but_some, Unknown, None),
            ("firewalld allows by default but refuses some", firewalld_open, Open, None),
            ("some allowed, some refused", ufw(vec![some(), network(&[])]), Limited, Some(some())),
            ("some refused, then all", ufw(vec![network(&[]), deny(), exact()]), Closed, Some(deny())),
            ("no firewall", view(None, vec![exact()]), NoFirewall, None),
            ("disabled", disabled, NoFirewall, None),
            ("incoming allowed by default", open, Open, None),
            ("allowed by default but refused by a rule", open_but, Closed, Some(deny())),
            ("exact rule", ufw(vec![raw(), exact()]), Open, Some(exact())),
            (
                "range",
                ufw(vec![rule(Allow, &[(80, 80), (6000, 6379)], tcp, None)]),
                Open,
                Some(rule(Allow, &[(80, 80), (6000, 6379)], tcp, None)),
            ),
            ("range that ends before", ufw(vec![rule(Allow, &[(6000, 6378)], tcp, None)]), Closed, None),
            (
                "rate limit",
                ufw(vec![rule(Limit, &[(6379, 6379)], tcp, None)]),
                Open,
                Some(rule(Limit, &[(6379, 6379)], tcp, None)),
            ),
            ("every port", ufw(vec![rule(Allow, &[], None, None)]), Open, Some(rule(Allow, &[], None, None))),
            (
                "other protocol",
                ufw(vec![rule(Allow, &[(6379, 6379)], Some(RuleProtocol::Udp), None)]),
                Closed,
                None,
            ),
            (
                "no protocol",
                ufw(vec![rule(Allow, &[(6379, 6379)], None, None)]),
                Open,
                Some(rule(Allow, &[(6379, 6379)], None, None)),
            ),
            ("outgoing", ufw(vec![out]), Closed, None),
            ("some addresses", ufw(vec![some(), raw()]), Limited, Some(some())),
            ("some addresses, then all", ufw(vec![some(), exact()]), Open, Some(exact())),
            ("some addresses, then refused", ufw(vec![some(), deny(), exact()]), Limited, Some(some())),
            ("refused first", ufw(vec![deny(), exact()]), Closed, Some(deny())),
            ("refused for a network, then allowed for it", ufw(vec![network(&[]), some()]), Unknown, None),
            (
                "some refused, some allowed, then refused",
                ufw(vec![network(&[]), some(), deny()]),
                Unknown,
                None,
            ),
            ("some allowed, some refused, then all", ufw(vec![some(), network(&[]), exact()]), Unknown, None),
            ("some refused", ufw(vec![network(&[])]), Closed, None),
            ("another port refused", ufw(vec![network(&[(22, 22)]), exact()]), Open, Some(exact())),
            ("firewalld refuses some", firewalld(vec![exact(), network(&[])]), Open, Some(exact())),
            (
                "some refused, then all allowed",
                ufw(vec![rule(Drop, &[(6379, 6379)], tcp, Some("10.0.0.0/8")), exact()]),
                Unknown,
                None,
            ),
            ("firewalld refuses first", firewalld(vec![exact(), deny()]), Closed, Some(deny())),
            ("only unreadable rules", ufw(vec![raw()]), Unknown, None),
            ("no rules", ufw(vec![]), Closed, None),
        ] {
            assert_eq!(port_state(&view, 6379, Protocol::Tcp), (state, decides), "{name}");
        }
        assert_eq!(port_state(&ufw(vec![exact()]), 6379, Protocol::Udp).0, Closed);
    }
}
