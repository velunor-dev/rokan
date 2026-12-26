//! Rules with a representable remote endpoint are editable. Keep other lines
//! intact, including rules for missing or mixed-protocol application profiles.
//! Local redirects journal before.rules. Ping and routed forwards journal both
//! before.rules and before6.rules. Routed forwards also save sysctl.conf and ip_forward.
//! Every forward has a tagged line in the filter table that accepts only connections
//! translated from its port. A ufw route rule would also let hosts that route through
//! this server reach the target directly, past the source limit.
//! The source therefore only limits the prerouting line. The managed nat block is IPv4 only.
//! ufw loads before.rules without flushing, so a line in a built-in nat chain would stay
//! in the kernel until a restart, even after its forward is gone. The rules therefore sit
//! in chains of their own, which a reload empties because the block declares them. Without
//! the block nothing declares them, so they are emptied before the reload.
//! Every reload adds another copy of the two jumps to these chains. The copies have no effect.
//! The sysctl suffix belongs to the first routed forward and saves the previous
//! kernel value independently of any pre-existing persistent assignments.
//! Outbound rules use the wire source field for the remote destination.
//! Restore kernel forwarding after reloading the original files. Unknown
//! digest or marker state is treated as a concurrent change. Profile scans are
//! bounded to 512 entries and 8 MiB total, with REPLY_LIMIT per file.

use rokan_collect::manage::{Direction, FirewallChange, Forward, PolicyAction, SshLink};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::{FirewallNote, FirewallState, ManageError, Manager, Program, Reader, Rule, RuleAction, RuleProtocol, entry, ports, protocol, source};
use crate::manage::{
    exec, file_error,
    files::{atomic_write, under_parent},
};

pub(crate) type Profiles = HashMap<String, String>;

fn file(path: &Path) -> std::io::Result<(Vec<u8>, fs::Metadata)> {
    under_parent(path, |path| {
        let f = fs::File::options().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW).open(path)?;
        let meta = f.metadata()?;
        let limit = rokan_collect::REPLY_LIMIT as u64;
        if !meta.is_file() || meta.len() > limit {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::new();
        f.take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() > rokan_collect::REPLY_LIMIT {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok((bytes, meta))
    })
}

fn config(path: &Path) -> Result<String, ManageError> {
    match file(path) {
        Ok((bytes, _)) => String::from_utf8(bytes).map_err(|_| ManageError::Invalid),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(file_error(e)),
    }
}

pub(super) fn profiles(path: &Path) -> Result<Profiles, ManageError> {
    let mut profiles = Profiles::new();
    let files = match fs::read_dir(path) {
        Ok(files) => files,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(profiles),
        Err(error) => return Err(file_error(error)),
    };
    let mut total = 0;
    for (index, file) in files.enumerate() {
        if index >= 512 {
            return Err(ManageError::Invalid);
        }
        let file = file.map_err(file_error)?;
        if !file.file_type().map_err(file_error)?.is_file() {
            continue;
        }
        let text = config(&file.path())?;
        total += text.len();
        if total > 8 << 20 {
            return Err(ManageError::Invalid);
        }
        let mut section = None;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                section = line.strip_prefix('[').and_then(|s| s.strip_suffix(']'));
            } else if let Some(name) = section
                && let Some((key, value)) = line.split_once('=')
                && key.trim() == "ports"
            {
                profiles.insert(name.into(), value.trim().into());
            }
        }
    }
    Ok(profiles)
}

fn policy(value: &str) -> Option<RuleAction> {
    match value {
        "ACCEPT" => Some(RuleAction::Allow),
        "DROP" => Some(RuleAction::Deny),
        "REJECT" => Some(RuleAction::Reject),
        _ => None,
    }
}

pub(super) fn read(reader: &Reader<'_>, state: &mut FirewallState) -> Result<(), ManageError> {
    let etc = &reader.manager.etc;
    state.outbound = true;
    let before = config(&etc.join("ufw/before.rules"))?;
    let six = config(&etc.join("ufw/before6.rules"))?;
    state.ping_blocked = ping(&before, false).filter(|&v| ping(&six, true) == Some(v));
    state.forwards = forwards(&before)?.0;
    for line in config(&etc.join("default/ufw"))?.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim().trim_matches(['"', '\'']);
        match key.trim() {
            "DEFAULT_INPUT_POLICY" => state.incoming = policy(value),
            "DEFAULT_OUTPUT_POLICY" => state.outgoing = policy(value),
            "MANAGE_BUILTINS" if value == "yes" => state.notes.push(FirewallNote::ManageBuiltins),
            _ => {}
        }
    }
    let profiles = profiles(&etc.join("ufw/applications.d"))?;
    let added = reader.text(Program::Ufw, &["show", "added"])?;
    for line in added.lines().map(str::trim) {
        if line.is_empty() || line.starts_with("Added user rules") || line == "(None)" {
            continue;
        }
        state.entries.push(entry(line, parse_rule(line, &profiles)));
    }
    Ok(())
}

fn words(mut text: &str) -> Option<Vec<&str>> {
    let mut result = Vec::new();
    while !text.is_empty() {
        let (word, rest) = if text.starts_with(['\'', '"']) {
            let (word, rest) = text[1..].split_once(text.chars().next()?)?;
            if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
                return None;
            }
            (word, rest)
        } else {
            text.split_once(char::is_whitespace).unwrap_or((text, ""))
        };
        result.push(word);
        text = rest.trim_start();
    }
    Some(result)
}

pub(crate) fn parse_rule(line: &str, profiles: &Profiles) -> Option<Rule> {
    let words = words(line.trim())?;
    let ["ufw", action, rest @ ..] = words.as_slice() else { return None };
    let action = match *action {
        "allow" => RuleAction::Allow,
        "deny" => RuleAction::Deny,
        "reject" => RuleAction::Reject,
        "limit" => RuleAction::Limit,
        _ => return None,
    };
    let (direction, rest) = match rest {
        ["out", tail @ ..] => (Direction::Out, tail),
        _ => (Direction::In, rest.strip_prefix(&["in"]).unwrap_or(rest)),
    };
    let (rest, comment) = match rest {
        [rest @ .., "comment", text] => (rest, Some((*text).into())),
        _ => (rest, None),
    };
    let mut rule = Rule {
        direction,
        action,
        ports: vec![],
        protocol: None,
        source: None,
        label: None,
        comment,
    };
    let mut fields = rest;
    let mut from = false;
    let mut to = false;
    let mut target = None;
    while !fields.is_empty() {
        fields = match fields {
            ["from", address, tail @ ..] if !from => {
                from = true;
                if *address != "any" {
                    if direction == Direction::Out {
                        return None;
                    }
                    rule.source = Some(source(address)?);
                }
                tail
            }
            ["to", address, tail @ ..] if !to => {
                if *address != "any" {
                    if direction == Direction::In {
                        return None;
                    }
                    rule.source = Some(source(address)?);
                }
                to = true;
                match tail {
                    ["port", value, rest @ ..] => {
                        target = Some((*value, false));
                        rest
                    }
                    ["app", name, rest @ ..] => {
                        target = Some((*name, true));
                        rest
                    }
                    _ => tail,
                }
            }
            ["proto", name, tail @ ..] if rule.protocol.is_none() => {
                rule.protocol = Some(protocol(name)?);
                tail
            }
            [value] if fields == rest => {
                target = Some((*value, profiles.contains_key(*value)));
                break;
            }
            _ => return None,
        };
    }
    if let Some((value, app)) = target {
        let spec = if app {
            rule.label = Some(value.into());
            profiles.get(value)?.as_str()
        } else {
            value
        };
        let (ports, proto) = ports(spec.split('|'), ':')?;
        if rule.protocol.is_some() && proto.is_some() {
            return None;
        }
        rule.ports = ports;
        rule.protocol = rule.protocol.or(proto);
    } else if !from && !to && rule.protocol.is_none() {
        return None;
    }
    super::guard::validate(&mut rule).ok()?;
    Some(rule)
}

pub(crate) fn command(rule: &Rule, first: bool) -> Vec<OsString> {
    let mut args = Vec::<OsString>::new();
    if first {
        args.push("prepend".into());
    }
    args.push(
        match rule.action {
            RuleAction::Allow => "allow",
            RuleAction::Deny => "deny",
            RuleAction::Reject => "reject",
            RuleAction::Limit => "limit",
            RuleAction::Drop => unreachable!("not a ufw action"),
        }
        .into(),
    );
    if rule.direction == Direction::Out {
        args.push("out".into());
    }
    let proto = rule.protocol.map(|p| match p {
        RuleProtocol::Tcp => "tcp",
        RuleProtocol::Udp => "udp",
    });
    let ports = rule
        .ports
        .iter()
        .map(|p| if p.from == p.to { p.from.to_string() } else { format!("{}:{}", p.from, p.to) })
        .collect::<Vec<_>>()
        .join(",");
    if rule.source.is_none() && (!ports.is_empty() || rule.label.is_some()) {
        if let Some(name) = &rule.label {
            args.push(name.into());
        } else if let Some(proto) = proto {
            args.push(format!("{ports}/{proto}").into());
        } else {
            args.push(ports.into());
        }
    } else {
        let remote = rule.source.as_deref().unwrap_or("any");
        let (from, to) = if rule.direction == Direction::In { (remote, "any") } else { ("any", remote) };
        args.extend(["from", from, "to", to].map(OsString::from));
        if let Some(name) = &rule.label {
            args.extend(["app", name].map(OsString::from));
        } else {
            if !ports.is_empty() {
                args.extend(["port", &ports].map(OsString::from));
            }
            if let Some(proto) = proto {
                args.extend(["proto", proto].map(OsString::from));
            }
        }
    }
    if let Some(comment) = &rule.comment {
        args.extend(["comment", comment].map(OsString::from));
    }
    args
}

const FILES: [&str; 4] = ["ufw/user.rules", "ufw/user6.rules", "ufw/ufw.conf", "default/ufw"];

fn copy(src: &Path, dest: &Path) -> Result<(), ManageError> {
    let (bytes, meta) = file(src).map_err(file_error)?;
    under_parent(dest, |p| atomic_write(p, &bytes, Some(&meta))).map_err(file_error)
}

const EXTRA: [&str; 3] = ["ufw/before.rules", "ufw/before6.rules", "ufw/sysctl.conf"];
const IP_FORWARD: &str = "sys/net/ipv4/ip_forward";
pub(super) fn backup(m: &Manager, dir: &Path, change: &FirewallChange) -> Result<(), ManageError> {
    let etc = &m.etc;
    let extra = match change {
        FirewallChange::AddForward { forward } | FirewallChange::DeleteForward { forward } if forward.to_address.is_none() => &EXTRA[..1],
        FirewallChange::AddForward { .. } | FirewallChange::DeleteForward { .. } => {
            let value = file(&m.proc.join(IP_FORWARD)).map_err(file_error)?.0;
            if !matches!(value.trim_ascii(), b"0" | b"1") {
                return Err(ManageError::Invalid);
            }
            atomic_write(&dir.join("ip_forward"), &value, None).map_err(file_error)?;
            &EXTRA[..]
        }
        FirewallChange::Ping { .. } => &EXTRA[..2],
        _ => &[],
    };
    for path in FILES.into_iter().chain(extra.iter().copied()) {
        let src = etc.join(path);
        copy(&src, &dir.join(src.file_name().ok_or(ManageError::Invalid)?))?;
    }
    restore_action(dir)?;
    Ok(())
}

fn restore_action(dir: &Path) -> Result<&'static str, ManageError> {
    let conf = config(&dir.join("ufw.conf"))?;
    match conf.lines().find_map(|line| line.trim().strip_prefix("ENABLED=")) {
        Some("yes") => Ok("reload"),
        Some("no") => Ok("disable"),
        _ => Err(ManageError::Invalid),
    }
}

fn originals(dir: &Path) -> impl Iterator<Item = &'static str> + '_ {
    FILES
        .into_iter()
        .chain(EXTRA.into_iter().filter(|s| dir.join(Path::new(s).file_name().unwrap()).exists()))
}
fn digest(etc: &Path, dir: &Path) -> Result<Vec<u8>, ManageError> {
    let mut hash = Sha256::new();
    for name in originals(dir) {
        let (data, _) = file(&etc.join(name)).map_err(file_error)?;
        hash.update(Sha256::digest(data));
    }
    Ok(hash.finalize().to_vec())
}

fn run(args: Vec<OsString>, limits: &exec::Limits<'_>) -> Result<(), ManageError> {
    let args = args.iter().map(OsString::as_os_str).collect::<Vec<_>>();
    exec::checked(exec::run(Program::Ufw, &args, limits.clone())?)?;
    Ok(())
}

pub(super) fn restore(m: &Manager, dir: &Path) -> Result<bool, ManageError> {
    let etc = &m.etc;
    let action = restore_action(dir)?;
    let marker = dir.join("other-changes");
    let other_changes = match file(&marker) {
        Ok((data, _)) => data != [0],
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let changed = !matches!((file(&dir.join("after")), digest(etc,dir)), (Ok((after, _)), Ok(now)) if after == now);
            if atomic_write(&marker, &[changed as u8], None).is_err() {
                let _ = atomic_write(&marker, &[1], None);
                true
            } else {
                changed
            }
        }
        Err(_) => true,
    };
    for name in originals(dir) {
        let dest = etc.join(name);
        copy(&dir.join(dest.file_name().ok_or(ManageError::Invalid)?), &dest)?;
    }
    let before = dir.join("before.rules");
    let emptied = if before.try_exists().map_err(file_error)? {
        empty_undeclared(&config(&before)?, &m.limits)
    } else {
        Ok(())
    };
    let reload = run(vec![action.into()], &m.limits);
    if dir.join("ip_forward").try_exists().map_err(file_error)? {
        let value = file(&dir.join("ip_forward")).map_err(file_error)?.0;
        set_forward(m, &value)?;
    }
    emptied.and(reload)?;
    Ok(other_changes)
}

pub(super) fn apply(reader: &Reader<'_>, dir: &Path, change: &FirewallChange, link: Option<&SshLink>) -> Result<(), ManageError> {
    use FirewallChange::*;
    let manager = reader.manager;
    if let Delete { rule } | Replace { old: rule, .. } = change {
        let mut args = vec!["--force".into(), "delete".into()];
        args.extend(command(rule, false));
        run(args, &reader.limits()?)?;
    }
    match change {
        Add { rule, first } | Replace { new: rule, first, .. } => {
            run(command(rule, *first), &reader.limits()?)?;
            let profiles = profiles(&manager.etc.join("ufw/applications.d"))?;
            let added = reader.text(Program::Ufw, &["show", "added"])?;
            if !added.lines().any(|line| parse_rule(line, &profiles).as_ref() == Some(rule)) {
                return Err(ManageError::Conflict);
            }
        }
        Enable { allow_ssh } => {
            if *allow_ssh && let Some(link) = link {
                run(vec!["allow".into(), format!("{}/tcp", link.port).into()], &reader.limits()?)?;
            }
            run(vec!["--force".into(), "enable".into()], &reader.limits()?)?;
        }
        Disable => run(vec!["disable".into()], &reader.limits()?)?,
        Delete { .. } => {}
        Policy { direction, action } => {
            let action = match action {
                PolicyAction::Allow => "allow",
                PolicyAction::Deny => "deny",
                PolicyAction::Reject => "reject",
                PolicyAction::Default => return Err(ManageError::Invalid),
            };
            let direction = if *direction == Direction::In { "incoming" } else { "outgoing" };
            run(vec!["default".into(), action.into(), direction.into()], &reader.limits()?)?;
        }
        Ping { block } => {
            for (name, six) in [("before.rules", false), ("before6.rules", true)] {
                let path = manager.etc.join("ufw").join(name);
                let text = config(&path)?;
                let mut out = String::new();
                for line in text.split_inclusive('\n') {
                    if let Some(old) = echo_target(line, six) {
                        out.push_str(&line.replacen(old, if *block { "DROP" } else { "ACCEPT" }, 1));
                    } else {
                        out.push_str(line)
                    }
                }
                write(&path, &out)?;
            }
            run(vec!["reload".into()], &reader.limits()?)?;
        }
        AddForward { forward } | DeleteForward { forward } => forwarding(reader, forward, matches!(change, AddForward { .. }))?,
    }
    let after = dir.join("after");
    atomic_write(&after, &digest(&manager.etc, dir)?, None).map_err(|error| {
        let _ = fs::remove_file(after);
        file_error(error)
    })
}

fn write(path: &Path, text: &str) -> Result<(), ManageError> {
    let (_, meta) = file(path).map_err(file_error)?;
    under_parent(path, |p| atomic_write(p, text.as_bytes(), Some(&meta))).map_err(file_error)
}

fn echo_target(line: &str, six: bool) -> Option<&str> {
    let mut parts = line.split_ascii_whitespace();
    if parts.next()? != "-A" || parts.next()? != if six { "ufw6-before-input" } else { "ufw-before-input" } {
        return None;
    }
    let words = parts.collect::<Vec<_>>();
    let [rest @ .., "-j", action @ ("ACCEPT" | "DROP")] = words.as_slice() else {
        return None;
    };
    rest.windows(2)
        .any(|v| matches!(v, ["--icmp-type" | "--icmpv6-type" | "--icmp6-type", "echo-request"]))
        .then_some(*action)
}
fn ping(text: &str, six: bool) -> Option<bool> {
    let mut lines = text.lines().filter_map(|l| echo_target(l, six));
    let value = lines.next()?;
    lines.all(|v| v == value).then_some(value == "DROP")
}
const BEGIN: &str = "# BEGIN Rokan forwards\n";
const END: &str = "# END Rokan forwards\n";

const CHAINS: &str = ":rokan-prerouting - [0:0]\n:rokan-postrouting - [0:0]\n";

fn empty_undeclared(before: &str, limits: &exec::Limits<'_>) -> Result<(), ManageError> {
    if !before.contains(BEGIN) {
        exec::checked(exec::feed(Program::IptablesRestore, &["-n"], &format!("*nat\n{CHAINS}COMMIT\n"), limits)?)?;
    }
    Ok(())
}

fn proto(f: &Forward) -> &'static str {
    match f.protocol {
        RuleProtocol::Tcp => "tcp",
        RuleProtocol::Udp => "udp",
    }
}
fn nat(rules: &[Forward]) -> String {
    use std::fmt::Write;
    if rules.is_empty() {
        return String::new();
    }
    let mut out = format!(
        "{BEGIN}*nat\n:PREROUTING ACCEPT [0:0]\n:POSTROUTING ACCEPT [0:0]\n{CHAINS}\
         -A PREROUTING -j rokan-prerouting\n-A POSTROUTING -j rokan-postrouting\n"
    );
    for f in rules {
        let p = proto(f);
        let source = f.source.as_ref().map(|s| format!("-s {s} ")).unwrap_or_default();
        write!(out, "-A rokan-prerouting {source}-p {p} --dport {} -j ", f.port).unwrap();
        match &f.to_address {
            Some(addr) => {
                writeln!(out, "DNAT --to-destination {addr}:{}", f.to_port).unwrap();
                writeln!(
                    out,
                    "-A rokan-postrouting -p {p} -d {addr} --dport {} -m conntrack --ctstate DNAT -j MASQUERADE",
                    f.to_port
                )
                .unwrap();
            }
            None => writeln!(out, "REDIRECT --to-ports {}", f.to_port).unwrap(),
        }
    }
    out.push_str("COMMIT\n");
    out.push_str(END);
    out
}
fn forwards(text: &str) -> Result<(Vec<Forward>, &str), ManageError> {
    if !text.contains(BEGIN) && !text.contains(END) {
        return Ok((vec![], text));
    }
    let (block, body) = text.strip_prefix(BEGIN).and_then(|s| s.split_once(END)).ok_or(ManageError::Invalid)?;
    let mut rules = vec![];
    for line in block.lines().filter(|l| l.starts_with("-A rokan-prerouting ")) {
        let words = line.split_ascii_whitespace().skip(2).collect::<Vec<_>>();
        let (from, words) = match words.as_slice() {
            ["-s", address, rest @ ..] => (Some(source(address).filter(|s| !s.contains(':')).ok_or(ManageError::Invalid)?), rest),
            rest => (None, rest),
        };
        let ["-p", p, "--dport", port, "-j", action, option, to] = words else {
            return Err(ManageError::Invalid);
        };
        let (address, to) = match (*action, *option) {
            ("DNAT", "--to-destination") => {
                let (a, b) = to.rsplit_once(':').ok_or(ManageError::Invalid)?;
                (Some(a.parse::<std::net::Ipv4Addr>().map_err(|_| ManageError::Invalid)?.to_string()), b)
            }
            ("REDIRECT", "--to-ports") => (None, *to),
            _ => return Err(ManageError::Invalid),
        };
        rules.push(Forward {
            protocol: protocol(p).ok_or(ManageError::Invalid)?,
            port: port.parse().map_err(|_| ManageError::Invalid)?,
            source: from,
            to_address: address,
            to_port: to.parse().map_err(|_| ManageError::Invalid)?,
        });
    }
    if text.strip_prefix(&nat(&rules)) != Some(body) || body.contains(BEGIN) {
        return Err(ManageError::Conflict);
    }
    Ok((rules, body))
}
fn set_forward(m: &Manager, value: &[u8]) -> Result<(), ManageError> {
    use std::io::Write;
    under_parent(&m.proc.join(IP_FORWARD), |p| {
        fs::File::options()
            .write(true)
            .truncate(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(p)?
            .write_all(value)
    })
    .map_err(file_error)
}

fn accept(f: &Forward) -> String {
    let (chain, target) = match &f.to_address {
        Some(address) => ("forward", format!("-d {address} ")),
        None => ("input", String::new()),
    };
    format!(
        "-A ufw-before-{chain} -p {} {target}--dport {} -m conntrack --ctstate DNAT --ctorigdstport {} -m comment --comment rokan-forward -j ACCEPT\n",
        proto(f),
        f.to_port,
        f.port
    )
}

fn forwarding(reader: &Reader<'_>, f: &Forward, add: bool) -> Result<(), ManageError> {
    if f.source.iter().chain(&f.to_address).any(|a| a.contains(':')) {
        return Err(ManageError::Invalid);
    }
    let base = reader.manager.etc.join("ufw");
    let path = base.join("before.rules");
    let text = config(&path)?;
    let (mut rules, body) = forwards(&text)?;
    let routed = |rules: &[Forward]| rules.iter().any(|r| r.to_address.is_some());
    let had_route = routed(&rules);
    let mut filter = body.to_string();
    for old in &rules {
        filter = filter.replacen(&accept(old), "", 1);
    }
    if add {
        rules.push(f.clone())
    } else {
        rules.retain(|r| r != f)
    }
    if !rules.is_empty() {
        let start = filter.find("*filter\n").ok_or(ManageError::Invalid)?;
        let end = filter[start..].find("\nCOMMIT").ok_or(ManageError::Invalid)?;
        filter.insert_str(start + end + 1, &rules.iter().map(accept).collect::<String>());
    }
    let before = nat(&rules) + &filter;
    write(&path, &before)?;
    let mut restore = None;
    if had_route != routed(&rules) {
        const MARK: &str = "\n# Rokan previous ip_forward=";
        const ENABLE: &str = "\nnet/ipv4/ip_forward=1\n";
        let path = base.join("sysctl.conf");
        let text = config(&path)?;
        if add {
            if text.contains(MARK) {
                return Err(ManageError::Conflict);
            }
            let old = config(&reader.manager.proc.join(IP_FORWARD))?;
            write(&path, &format!("{text}{MARK}{}{ENABLE}", old.trim()))?;
        } else if let Some((original, tail)) = text.split_once(MARK) {
            let old = tail.strip_suffix(ENABLE).filter(|v| matches!(*v, "0" | "1")).ok_or(ManageError::Conflict)?;
            write(&path, original)?;
            restore = Some(format!("{old}\n"));
        }
    }
    empty_undeclared(&before, &reader.limits()?)?;
    run(vec!["reload".into()], &reader.limits()?)?;
    if let Some(value) = restore {
        set_forward(reader.manager, value.as_bytes())?;
    }
    Ok(())
}
