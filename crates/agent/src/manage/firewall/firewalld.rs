//! --list-all prints activity in the zone heading, not in the configuration.
//! Preserve each rich rule as one line. Only exact optional source + port/service + action
//! forms can be represented by Rule. Cache service lookups within one snapshot.
//! Stopping firewalld discards temporary rules across all zones. Save the full
//! listing and replay missing items in runtime only. A rich rule stays one argv
//! element. Read back even after command success. Undo has a fresh budget per step.
//! What a replaced rule and the new one share is never removed, so undo finds it and the port stays open. The commit
//! adds it when only the runtime had it. firewalld merges a port into an added range around it, and removing the range
//! takes the port along. So the ports of the zone are saved first, and undo puts back what is missing of those that a
//! range it removed overlaps. It leaves the others alone, since someone may have removed them meanwhile. An entry that
//! overlaps only in part comes back whole, since firewalld does not join adjacent pieces. Rich rules, the only kind in
//! the policy for outbound traffic, do not merge.
//! Journal the intent before each mutation. A crash between the journal write
//! and the command is harmless because undo checks the actual membership.
//! forward-port has no source, so a forward with a source is a rich rule. Only the
//! exact text written here reads back as a forward or a rule, since firewalld removes
//! a rich rule by its text. The rest, such as host bits in the source, stays raw.

use super::guard::valid_name;
use crate::manage::{exec, file_error, files::atomic_write};
use rokan_collect::manage::{Direction, FirewallChange, Forward, PolicyAction, RuleProtocol};
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use super::{FirewallNote, FirewallState, ManageError, Program, Reader, Rule, RuleAction, entry, ports, source};

fn fields(text: &str) -> BTreeMap<&str, Vec<&str>> {
    let mut fields = BTreeMap::<_, Vec<_>>::new();
    let mut key = "";
    for line in text.lines().skip(1).map(str::trim).filter(|s| !s.is_empty()) {
        let value = if line.starts_with("rule ") || line.starts_with("port=") {
            line
        } else if let Some((name, rest)) = line.split_once(':') {
            key = name;
            rest.trim()
        } else {
            line
        };
        if !value.is_empty() {
            let values = fields.entry(key).or_default();
            if key == "rich rules" {
                values.push(value);
            } else {
                values.extend(value.split_ascii_whitespace());
            }
        }
    }
    fields
}

fn port_rule(values: &[&str]) -> Option<Rule> {
    let (ports, protocol) = ports(values.iter().copied(), '-')?;
    Some(Rule {
        direction: Direction::In,
        action: RuleAction::Allow,
        ports,
        protocol,
        source: None,
        label: None,
        comment: None,
    })
}

pub(super) fn service(reader: &Reader<'_>, name: &str) -> Result<Option<Rule>, ManageError> {
    if !valid_name(name) || name.contains(' ') {
        return Ok(None);
    }
    let info = match reader.text(Program::FirewallCmd, &[&format!("--info-service={name}")]) {
        Ok(text) => text,
        Err(ManageError::Failed { .. }) => return Ok(None),
        Err(error) => return Err(error),
    };
    let info = fields(&info);
    let mut rule = info.get("ports").and_then(|values| port_rule(values));
    if let Some(rule) = &mut rule {
        rule.label = Some(name.into());
    }
    Ok(rule)
}

fn attr<'a>(word: &'a str, key: &str) -> Option<&'a str> {
    word.strip_prefix(key)?.strip_prefix("=\"")?.strip_suffix('"')
}

fn rich(line: &str, direction: Direction, services: &mut impl FnMut(&str) -> Result<Option<Rule>, ManageError>) -> Result<Option<Rule>, ManageError> {
    let words = line.split_ascii_whitespace().collect::<Vec<_>>();
    let ["rule", rest @ .., action] = words.as_slice() else { return Ok(None) };
    let (address, target) = match rest {
        [family, field, address, target @ ..] if *field == if direction == Direction::In { "source" } else { "destination" } => {
            let Some(address) = attr(address, "address").filter(|text| source(text).as_deref() == Some(text)).map(str::to_owned) else {
                return Ok(None);
            };
            if attr(family, "family") != Some(if address.contains(':') { "ipv6" } else { "ipv4" }) {
                return Ok(None);
            }
            (Some(address), target)
        }
        _ if direction == Direction::Out || matches!(*action, "reject" | "drop") => (None, rest),
        _ => return Ok(None),
    };
    let action = match *action {
        "accept" => RuleAction::Allow,
        "reject" => RuleAction::Reject,
        "drop" => RuleAction::Drop,
        _ => return Ok(None),
    };
    let mut rule = match target {
        ["service", name] => match attr(name, "name") {
            Some(name) => services(name)?,
            None => None,
        },
        ["port", number, proto] => attr(number, "port")
            .zip(attr(proto, "protocol"))
            .and_then(|(number, proto)| port_rule(&[&format!("{number}/{proto}")])),
        _ => None,
    };
    if let Some(rule) = &mut rule {
        rule.direction = direction;
        rule.action = action;
        rule.source = address;
    }
    Ok(rule)
}

pub(super) fn read(reader: &Reader<'_>, state: &mut FirewallState) -> Result<bool, ManageError> {
    let query = |args: &[&str]| reader.text(Program::FirewallCmd, args);
    let zone = query(&["--get-default-zone"])?;
    let zone = zone.trim();
    let active = query(&["--get-active-zones"])?;
    let zones = active
        .lines()
        .filter(|line| !line.starts_with(char::is_whitespace))
        .filter_map(|line| line.split_ascii_whitespace().next())
        .collect::<Vec<_>>();
    state.zone = Some(zone.into());
    state.other_zones = zones.iter().copied().filter(|&name| name != zone).map(str::to_owned).collect();
    let runtime = query(&["--list-all"])?;
    let permanent = query(&["--permanent", "--list-all"])?;
    let config = fields(&runtime);
    let values = |name: &str| config.get(name).map_or(&[][..], Vec::as_slice);
    if config != fields(&permanent) {
        state.notes.push(FirewallNote::RuntimeDiffers);
    }
    state.incoming = match values("target") {
        ["ACCEPT"] => Some(RuleAction::Allow),
        ["DROP"] => Some(RuleAction::Drop),
        ["REJECT" | "%%REJECT%%"] => Some(RuleAction::Reject),
        _ => None,
    };
    for raw in values("forward-ports") {
        if let Some(f) = parse_forward(raw) {
            state.forwards.push(f)
        } else {
            state.entries.push(entry(raw, None))
        }
    }
    if values("icmp-block-inversion") == ["yes"] {
        state.notes.push(FirewallNote::IcmpBlockInversion);
    } else {
        state.ping_blocked = Some(values("icmp-blocks").contains(&"echo-request"));
    }
    if values("masquerade") == ["yes"] {
        state.notes.push(FirewallNote::Masquerade);
    }
    if !values("sources").is_empty() {
        state.notes.push(FirewallNote::Sources);
    }
    if !values("interfaces").is_empty() {
        state.notes.push(FirewallNote::Interfaces);
    }
    let mut cache = HashMap::new();
    let mut services = |name: &str| {
        if !cache.contains_key(name) {
            cache.insert(name.to_owned(), service(reader, name)?);
        }
        Ok(cache[name].clone())
    };
    for name in values("services") {
        state.entries.push(entry(name, services(name)?));
    }
    for port in values("ports") {
        state.entries.push(entry(port, port_rule(&[port])));
    }
    for line in values("rich rules") {
        if let Some(f) = rich_forward(line) {
            state.forwards.push(f)
        } else {
            state.entries.push(entry(line, rich(line, Direction::In, &mut services)?));
        }
    }
    state.version = query(&["--version"]).unwrap_or_default().trim().into();
    let mut version = state.version.split('.');
    let mut part = || version.next().and_then(|s| s.parse::<u32>().ok());
    state.outbound = matches!((part(),part()),(Some(major),Some(minor)) if (major,minor)>=(0,9));
    if state.outbound && has_policy(reader, false)? {
        let runtime = query(&["--policy=rokan-out", "--list-rich-rules"])?;
        for line in runtime.lines().map(str::trim).filter(|s| !s.is_empty()) {
            state.entries.push(entry(line, rich(line, Direction::Out, &mut services)?));
        }
        if query(&["--permanent", "--policy=rokan-out", "--list-rich-rules"]).as_ref() != Ok(&runtime) && !state.notes.contains(&FirewallNote::RuntimeDiffers) {
            state.notes.push(FirewallNote::RuntimeDiffers);
        }
    }
    Ok(zones == [zone])
}

fn systemctl(limits: &exec::Limits<'_>, args: &[&str]) -> Result<exec::Output, ManageError> {
    let args = args.iter().map(OsStr::new).collect::<Vec<_>>();
    exec::run(Program::Systemctl, &args, limits.clone())
}

fn setting(limits: &exec::Limits<'_>, query: &str) -> Result<bool, ManageError> {
    let result = systemctl(limits, &[query, "firewalld"])?;
    match result.stdout.trim_ascii() {
        b"active" | b"enabled" | b"enabled-runtime" => Ok(true),
        b"inactive" | b"failed" | b"disabled" | b"masked" | b"static" => Ok(false),
        _ => Err(ManageError::Failed {
            message: String::from_utf8_lossy(&result.stderr).into_owned(),
        }),
    }
}

pub(super) fn backup(dir: &Path, state: &FirewallState, change: &FirewallChange, reader: &Reader<'_>) -> Result<(), ManageError> {
    let limits = &reader.manager.limits;
    if matches!(change, FirewallChange::Enable { .. } | FirewallChange::Disable) {
        let active = setting(limits, "is-active")?;
        let enabled = setting(limits, "is-enabled")?;
        if active && *change == FirewallChange::Disable {
            let listing = runtime(reader)?;
            zones(&listing)?;
            atomic_write(&dir.join("runtime"), listing.as_bytes(), None).map_err(file_error)?;
        }
        return atomic_write(&dir.join("service"), &[active as u8, enabled as u8], None).map_err(file_error);
    }
    let zone = state
        .zone
        .as_deref()
        .filter(|s| valid_name(s) && !s.contains(' '))
        .ok_or(ManageError::Invalid)?;
    let create_policy =
        matches!(change,FirewallChange::Add{rule,..}|FirewallChange::Replace{new:rule,..} if rule.direction==Direction::Out) && !has_policy(reader, false)?;
    if (create_policy || matches!(change, FirewallChange::Policy { .. })) && state.notes.contains(&FirewallNote::RuntimeDiffers) {
        return Err(ManageError::RuntimeDiffers);
    }
    if matches!(change, FirewallChange::Policy { .. }) {
        let target = reader.text(Program::FirewallCmd, &["--permanent", &format!("--zone={zone}"), "--get-target"])?;
        if !matches!(target.trim(), "default" | "ACCEPT" | "DROP" | "REJECT" | "%%REJECT%%") {
            return Err(ManageError::Invalid);
        }
        atomic_write(&dir.join("target"), target.trim().as_bytes(), None).map_err(file_error)?;
    }
    if create_policy {
        if has_policy(reader, true)? {
            return Err(ManageError::Conflict);
        }
        atomic_write(&dir.join("create-policy"), b"", None).map_err(file_error)?;
    }
    let list = [&format!("--zone={zone}"), "--list-ports"];
    for (name, args) in [("runtime-ports", &list[..]), ("permanent-ports", &[&["--permanent"], &list[..]].concat())] {
        let ports = reader.text(Program::FirewallCmd, args)?;
        atomic_write(&dir.join(name), ports.as_bytes(), None).map_err(file_error)?;
    }
    atomic_write(&dir.join("zone"), zone.as_bytes(), None).map_err(file_error)
}

fn targets(rule: &Rule) -> Result<Vec<String>, ManageError> {
    let plain = rule.direction == Direction::In && rule.source.is_none() && rule.action == RuleAction::Allow;
    let mut prefix = "rich-rule=rule".to_owned();
    if let Some(address) = &rule.source {
        if super::source(address).as_ref() != Some(address) {
            return Err(ManageError::Invalid);
        }
        let family = if address.contains(':') { "ipv6" } else { "ipv4" };
        let side = if rule.direction == Direction::In { "source" } else { "destination" };
        prefix.push_str(&format!(r#" family="{family}" {side} address="{address}""#));
    }
    let action = match rule.action {
        RuleAction::Allow => "accept",
        RuleAction::Reject => "reject",
        RuleAction::Drop => "drop",
        _ => return Err(ManageError::Invalid),
    };
    if let Some(name) = &rule.label {
        if !valid_name(name) || name.contains(' ') {
            return Err(ManageError::Invalid);
        }
        return Ok(vec![if plain {
            format!("service={name}")
        } else {
            format!(r#"{prefix} service name="{name}" {action}"#)
        }]);
    }
    let protocols: &[&str] = match rule.protocol {
        Some(RuleProtocol::Tcp) => &["tcp"],
        Some(RuleProtocol::Udp) => &["udp"],
        None => &["tcp", "udp"],
    };
    let all = [super::PortRange { from: 1, to: u16::MAX }];
    let ports = if rule.ports.is_empty() { &all[..] } else { &rule.ports };
    let mut values = vec![];
    for p in ports {
        let port = if p.from == p.to { p.from.to_string() } else { format!("{}-{}", p.from, p.to) };
        for proto in protocols {
            values.push(if plain {
                format!("port={port}/{proto}")
            } else {
                format!(r#"{prefix} port port="{port}" protocol="{proto}" {action}"#)
            });
        }
    }
    Ok(values)
}

fn parse_forward(value: &str) -> Option<Forward> {
    let (port, rest) = value.strip_prefix("port=")?.split_once(":proto=")?;
    let (proto, rest) = rest.split_once(":toport=")?;
    let (to, addr) = rest.split_once(":toaddr=").unwrap_or((rest, ""));
    let to_address = if addr.is_empty() {
        None
    } else {
        Some(addr.trim_matches(['[', ']']).parse::<std::net::IpAddr>().ok()?.to_string())
    };
    Some(Forward {
        port: port.parse().ok()?,
        protocol: super::protocol(proto)?,
        to_port: to.parse().ok()?,
        source: None,
        to_address,
    })
}
fn rich_forward(line: &str) -> Option<Forward> {
    let words = line.split_ascii_whitespace().collect::<Vec<_>>();
    let ["rule", _, "source", address, "forward-port", port, proto, to, rest @ ..] = words.as_slice() else {
        return None;
    };
    let to_address = match rest {
        [] => None,
        [address] => Some(attr(address, "to-addr")?.parse::<std::net::IpAddr>().ok()?.to_string()),
        _ => return None,
    };
    let forward = Forward {
        port: attr(port, "port")?.parse().ok()?,
        protocol: super::protocol(attr(proto, "protocol")?)?,
        source: Some(attr(address, "address").and_then(source)?),
        to_port: attr(to, "to-port")?.parse().ok()?,
        to_address,
    };
    (forward_target(&forward).strip_prefix("rich-rule=") == Some(line)).then_some(forward)
}
fn forward_target(f: &Forward) -> String {
    let proto = match f.protocol {
        RuleProtocol::Tcp => "tcp",
        RuleProtocol::Udp => "udp",
    };
    let (port, to_port) = (f.port, f.to_port);
    if let Some(source) = &f.source {
        let family = if source.contains(':') { "ipv6" } else { "ipv4" };
        let to = f.to_address.as_ref().map(|a| format!(r#" to-addr="{a}""#)).unwrap_or_default();
        return format!(r#"rich-rule=rule family="{family}" source address="{source}" forward-port port="{port}" protocol="{proto}" to-port="{to_port}"{to}"#);
    }
    let to = f.to_address.as_ref().map(|a| format!(":toaddr={a}")).unwrap_or_default();
    format!("forward-port=port={port}:proto={proto}:toport={to_port}{to}")
}
fn has_policy(reader: &Reader<'_>, permanent: bool) -> Result<bool, ManageError> {
    let args: &[&str] = if permanent { &["--permanent", "--get-policies"] } else { &["--get-policies"] };
    Ok(reader.text(Program::FirewallCmd, args)?.split_ascii_whitespace().any(|s| s == "rokan-out"))
}
fn reload(reader: &Reader<'_>) -> Result<(), ManageError> {
    use crate::manage::security::{fail2ban, render::BanBackend};
    let result = reader.run(Program::FirewallCmd, &["--reload"]).and_then(exec::checked);
    if fail2ban::backend(reader.manager) == BanBackend::FirewalldIpset && Program::Fail2banClient.installed(&reader.manager.limits) {
        exec::checked(reader.fresh().run(Program::Systemctl, &["restart", "fail2ban"])?)?;
    }
    result.map(drop)
}
fn set_target(dir: &Path, reader: &Reader<'_>, target: &str) -> Result<(), ManageError> {
    let zone = fs::read_to_string(dir.join("zone")).map_err(file_error)?;
    reader.text(
        Program::FirewallCmd,
        &["--permanent", &format!("--zone={zone}"), &format!("--set-target={target}")],
    )?;
    reload(reader)
}
type Step = (Direction, bool, String);
fn steps(change: &FirewallChange, permanent: bool) -> Result<Vec<Step>, ManageError> {
    use FirewallChange::*;
    let mut steps: Vec<Step> = vec![];
    if let Delete { rule } | Replace { old: rule, .. } = change {
        steps.extend(targets(rule)?.into_iter().map(|target| (rule.direction, false, target)));
    }
    if let Add { rule, .. } | Replace { new: rule, .. } = change {
        for target in targets(rule)? {
            let old = steps
                .iter()
                .position(|(direction, add, old)| !add && *direction == rule.direction && *old == target);
            if let Some(old) = old {
                steps.remove(old);
            }
            if old.is_none() || permanent {
                steps.push((rule.direction, true, target));
            }
        }
    }
    if let Ping { block } = change {
        steps.push((Direction::In, *block, "icmp-block=echo-request".into()));
    }
    if let AddForward { forward: f } | DeleteForward { forward: f } = change {
        let add = matches!(change, AddForward { .. });
        if add && f.to_address.is_some() {
            steps.push((Direction::In, true, "masquerade".into()));
        }
        steps.push((Direction::In, add, forward_target(f)));
    }
    Ok(steps)
}
fn overlap(saved: &str, added: &str) -> bool {
    port_rule(&[saved]).zip(port_rule(&[added])).is_some_and(|(saved, added)| {
        let (a, b) = (&saved.ports[0], &added.ports[0]);
        saved.protocol == added.protocol && a.from <= b.to && b.from <= a.to
    })
}
fn rules(dir: &Path, change: &FirewallChange, reader: &Reader<'_>, permanent: bool, undo: bool) -> Result<(), ManageError> {
    let zone = fs::read_to_string(dir.join("zone")).map_err(file_error)?;
    let zone = format!("--zone={zone}");
    let run = |direction: Direction, op: &str, target: &str| {
        let option = format!("--{op}-{target}");
        let mut args = vec![if direction == Direction::Out { "--policy=rokan-out" } else { zone.as_str() }, option.as_str()];
        if permanent {
            args.insert(0, "--permanent");
        }
        if undo {
            reader.fresh().run(Program::FirewallCmd, &args)
        } else {
            reader.run(Program::FirewallCmd, &args)
        }
    };
    let present = |direction: Direction, target: &str| {
        let query = run(direction, "query", target)?;
        match query.status.code() {
            Some(0) => Ok(true),
            Some(1) if query.stderr.is_empty() => Ok(false),
            _ => Err(ManageError::Failed {
                message: String::from_utf8_lossy(&query.stderr).into_owned(),
            }),
        }
    };
    let set = |direction: Direction, wanted: bool, target: &str| {
        let result = run(direction, if wanted { "add" } else { "remove" }, target)?;
        if (undo || permanent) && matches!((wanted, result.status.code()), (true, Some(11)) | (false, Some(12))) {
            return Ok(());
        }
        exec::checked(result).map(drop)
    };
    let scope = if permanent { "permanent" } else { "runtime" };
    let marker = |i: usize| dir.join(format!("{scope}-{i}"));
    let step = |(i, (direction, add, target)): (usize, &Step)| -> Result<(), ManageError> {
        let (direction, wanted) = (*direction, *add != undo);
        if undo && !marker(i).try_exists().map_err(file_error)? {
            return Ok(());
        }
        if undo && direction == Direction::Out && dir.join("create-policy").try_exists().map_err(file_error)? {
            return Ok(());
        }
        if wanted == present(direction, target)? {
            if permanent || undo || target == "masquerade" {
                return Ok(());
            }
            return Err(ManageError::Conflict);
        }
        if !undo {
            atomic_write(&marker(i), b"", None).map_err(file_error)?;
        }
        set(direction, wanted, target)
    };
    let steps = steps(change, permanent)?;
    let mut steps = steps.iter().enumerate();
    if !undo {
        return steps.try_for_each(step);
    }
    let mut result = Ok(());
    for operation in steps.clone() {
        result = result.and(step(operation));
    }
    let saved = fs::read_to_string(dir.join(format!("{scope}-ports"))).map_err(file_error)?;
    for (i, (direction, add, target)) in steps {
        let Some(added) = target.strip_prefix("port=").filter(|_| *add) else {
            continue;
        };
        if !marker(i).try_exists().map_err(file_error)? {
            continue;
        }
        for port in saved.split_ascii_whitespace().filter(|port| overlap(port, added)) {
            let target = format!("port={port}");
            result = result.and(present(*direction, &target).and_then(|there| if there { Ok(()) } else { set(*direction, true, &target) }));
        }
    }
    result
}

pub(super) fn apply(dir: &Path, change: &FirewallChange, reader: &Reader<'_>, permanent: bool) -> Result<(), ManageError> {
    if let FirewallChange::Policy { action, .. } = change {
        if permanent {
            return Ok(());
        }
        return set_target(
            dir,
            reader,
            match action {
                PolicyAction::Allow => "ACCEPT",
                PolicyAction::Deny => "DROP",
                PolicyAction::Reject => "REJECT",
                PolicyAction::Default => "default",
            },
        );
    }
    if !permanent && dir.join("create-policy").try_exists().map_err(file_error)? {
        reader.text(Program::FirewallCmd, &["--permanent", "--new-policy=rokan-out"])?;
        for arg in ["--add-ingress-zone=HOST", "--add-egress-zone=ANY"] {
            reader.text(Program::FirewallCmd, &["--permanent", "--policy=rokan-out", arg])?;
        }
        reload(reader)?;
    }
    let op = match change {
        FirewallChange::Enable { .. } => "enable",
        FirewallChange::Disable => "disable",
        _ => return rules(dir, change, reader, permanent, false),
    };
    if !permanent {
        exec::checked(systemctl(&reader.limits()?, &[op, "--now", "firewalld"])?)?;
    }
    Ok(())
}

fn runtime(reader: &Reader<'_>) -> Result<String, ManageError> {
    reader.fresh().text(Program::FirewallCmd, &["--list-all-zones"])
}

type Zones<'a> = BTreeMap<&'a str, BTreeMap<&'a str, Vec<&'a str>>>;

fn zones(list: &str) -> Result<Zones<'_>, ManageError> {
    let mut zones = Zones::new();
    let mut rest = list.trim_start();
    while !rest.is_empty() {
        let end = rest
            .match_indices('\n')
            .find_map(|(i, _)| rest[i + 1..].starts_with(|c: char| !c.is_whitespace()).then_some(i + 1))
            .unwrap_or(rest.len());
        let (block, next) = rest.split_at(end);
        let zone = block.split_ascii_whitespace().next().filter(|s| valid_name(s)).ok_or(ManageError::Invalid)?;
        if !block.contains(':') || zones.insert(zone, fields(block)).is_some() {
            return Err(ManageError::Invalid);
        }
        rest = next;
    }
    if zones.is_empty() {
        return Err(ManageError::Invalid);
    }
    Ok(zones)
}

fn missing(saved: &Zones<'_>, current: &Zones<'_>) -> Vec<(String, Option<String>)> {
    let mut items = Vec::new();
    for (&zone, config) in saved {
        for (&key, values) in config {
            for value in values {
                if current.get(zone).and_then(|m| m.get(key)).is_some_and(|v| v.contains(value)) {
                    continue;
                }
                let option = match key {
                    "ports" => Some(format!("--add-port={value}")),
                    "services" => Some(format!("--add-service={value}")),
                    "rich rules" => Some(format!("--add-rich-rule={value}")),
                    "protocols" => Some(format!("--add-protocol={value}")),
                    "source-ports" => Some(format!("--add-source-port={value}")),
                    "forward-ports" => Some(format!("--add-forward-port={value}")),
                    "icmp-blocks" => Some(format!("--add-icmp-block={value}")),
                    "sources" => Some(format!("--add-source={value}")),
                    "interfaces" => Some(format!("--add-interface={value}")),
                    "forward" | "masquerade" | "icmp-block-inversion" if *value == "yes" => Some(format!("--add-{key}")),
                    _ => None,
                };
                items.push((format!("--zone={zone}"), option));
            }
        }
    }
    items
}

fn replay(dir: &Path, reader: &Reader<'_>) -> Result<(), ManageError> {
    let listing = fs::read_to_string(dir.join("runtime")).map_err(file_error)?;
    let saved = zones(&listing)?;
    let mut result = Ok(());
    for (zone, option) in missing(&saved, &zones(&runtime(reader)?)?) {
        if let Some(option) = option {
            let step = reader.fresh().run(Program::FirewallCmd, &[&zone, &option]).and_then(exec::checked);
            result = result.and(step.map(|_| ()));
        }
    }
    if !missing(&saved, &zones(&runtime(reader)?)?).is_empty() {
        return result.and(Err(ManageError::Failed {
            message: "firewalld runtime configuration incomplete".into(),
        }));
    }
    result
}

pub(super) fn restore(dir: &Path, change: &FirewallChange, reader: &Reader<'_>) -> Result<(), ManageError> {
    if matches!(change, FirewallChange::Enable { .. } | FirewallChange::Disable) {
        let state = fs::read(dir.join("service")).map_err(file_error)?;
        let [active, enabled] = state.as_slice() else {
            return Err(ManageError::Invalid);
        };
        let reset = |op| reader.fresh().run(Program::Systemctl, &[op, "firewalld"]).and_then(exec::checked);
        let running = reset(if *active == 1 { "start" } else { "stop" });
        let rules = if *active == 1 && *change == FirewallChange::Disable {
            replay(dir, reader)
        } else {
            Ok(())
        };
        let boot = reset(if *enabled == 1 { "enable" } else { "disable" });
        running.and(rules).and(boot)?;
        return Ok(());
    }
    if matches!(change, FirewallChange::Policy { .. }) {
        return set_target(dir, reader, &fs::read_to_string(dir.join("target")).map_err(file_error)?);
    }
    let runtime = rules(dir, change, reader, false, true);
    let permanent = rules(dir, change, reader, true, true);
    if dir.join("create-policy").try_exists().map_err(file_error)? {
        if has_policy(&reader.fresh(), true)? {
            reader.fresh().text(Program::FirewallCmd, &["--permanent", "--delete-policy=rokan-out"])?;
        }
        reload(&reader.fresh())?;
    }
    runtime.and(permanent)
}
