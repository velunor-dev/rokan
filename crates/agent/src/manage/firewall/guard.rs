use super::{Manager, Reader, allows, firewalld, snapshot, source, ufw};
use rokan_collect::manage::{FirewallChange::*, *};
use std::path::Path;
use std::time::Instant;
pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && name.trim() == name && name.bytes().all(|b| b.is_ascii_alphanumeric() || b" ._+-".contains(&b))
}

pub(super) fn validate(rule: &mut Rule) -> Result<(), ManageError> {
    if rule.ports.len() > 15
        || rule.ports.iter().any(|p| p.from == 0 || p.from > p.to)
        || rule.label.as_deref().is_some_and(|s| !valid_name(s))
        || rule
            .comment
            .as_ref()
            .is_some_and(|s| s.chars().count() > 80 || s.starts_with('-') || s.contains(['\'', '"', '\\']) || s.contains(char::is_control))
    {
        return Err(ManageError::Invalid);
    }
    if let Some(value) = &mut rule.source {
        *value = source(value).ok_or(ManageError::Invalid)?;
    }
    Ok(())
}

fn check(
    manager: &Manager,
    state: &FirewallState,
    kind: FirewallKind,
    change: &FirewallChange,
    link: Option<&SshLink>,
    force: bool,
) -> Result<(), ManageError> {
    if kind == FirewallKind::Firewalld && !state.enabled && !matches!(change, Enable { .. } | Disable) {
        return Err(ManageError::UNAVAILABLE);
    }
    let (old, new) = match change {
        Policy { direction, action } => {
            if kind == FirewallKind::Ufw && *action == PolicyAction::Default {
                return Err(ManageError::Invalid);
            }
            if *direction == Direction::Out && kind == FirewallKind::Firewalld {
                return Err(ManageError::UNAVAILABLE);
            }
            if *direction == Direction::In
                && *action != PolicyAction::Allow
                && !force
                && link.is_some()
                && !state.entries.iter().any(|e| matches!(e, FirewallEntry::Rule { current: true, .. }))
            {
                return Err(ManageError::SshLockout);
            }
            return Ok(());
        }
        Ping { .. } if state.ping_blocked.is_none() => return Err(ManageError::UNAVAILABLE),
        AddForward { forward } | DeleteForward { forward } => {
            if matches!(change, AddForward { .. }) {
                if state.forwards.iter().any(|v| v.port == forward.port && v.protocol == forward.protocol) {
                    return Err(ManageError::Conflict);
                }
                #[cfg(any(test, target_os = "linux"))]
                if crate::manage::tunnel::holds(manager, forward.protocol, forward.port)? {
                    return Err(ManageError::Conflict);
                }
            } else if !state.forwards.contains(forward) {
                return Err(ManageError::Conflict);
            }
            return Ok(());
        }

        Add { rule, .. } => (None, Some(rule)),
        Replace { old, new, .. } => (Some(old), Some(new)),
        Delete { rule } => (Some(rule), None),
        Enable { .. } if state.enabled => return Err(ManageError::Conflict),
        Disable if !state.enabled => return Err(ManageError::Conflict),
        _ => return Ok(()),
    };

    for rule in old.into_iter().chain(new) {
        if rule.direction == Direction::Out && !state.outbound {
            return Err(ManageError::UNAVAILABLE);
        }
        let invalid = match kind {
            FirewallKind::Ufw => rule.action == RuleAction::Drop,
            FirewallKind::Firewalld => matches!(rule.action, RuleAction::Deny | RuleAction::Limit) || rule.comment.is_some(),
        };
        if invalid {
            return Err(ManageError::Invalid);
        }
    }
    let find = |r: &Rule| {
        state.entries.iter().find_map(|entry| match entry {
            FirewallEntry::Rule { rule, sole, .. } if rule == r => Some(*sole),
            _ => None,
        })
    };
    if let Some(new) = new {
        if find(new).is_some() {
            return Err(ManageError::Conflict);
        }
        if let Some(label) = &new.label {
            let resolved = match kind {
                FirewallKind::Ufw => ufw::profiles(&manager.etc.join("ufw/applications.d"))?
                    .get(label)
                    .and_then(|spec| super::ports(spec.split('|'), ':')),
                FirewallKind::Firewalld => {
                    let reader = Reader {
                        manager,
                        deadline: Instant::now() + manager.limits.timeout,
                    };
                    firewalld::service(&reader, label)?.map(|r| (r.ports, r.protocol))
                }
            };
            if !resolved.is_some_and(|(ports, proto)| ports == new.ports && proto == new.protocol) {
                return Err(ManageError::Invalid);
            }
        }
    }
    if let Some(old) = old {
        let sole = find(old).ok_or(ManageError::Conflict)?;
        if !force && sole && !new.zip(link).is_some_and(|(rule, link)| allows(rule, link)) {
            return Err(ManageError::SshLockout);
        }
    }
    Ok(())
}

pub(crate) fn backup(manager: &Manager, backup: &Path, change: &mut FirewallChange, link: Option<&SshLink>, force: bool) -> Result<FirewallKind, ManageError> {
    match change {
        AddForward { forward } | DeleteForward { forward } => {
            if forward.port == 0 || forward.to_port == 0 {
                return Err(ManageError::Invalid);
            }
            if let Some(value) = &mut forward.to_address {
                let ip = value.parse::<std::net::IpAddr>().map_err(|_| ManageError::Invalid)?.to_canonical();
                if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
                    return Err(ManageError::Invalid);
                }
                *value = ip.to_string();
            }
            if let Some(value) = &mut forward.source {
                *value = source(value).ok_or(ManageError::Invalid)?;
                if forward.to_address.as_ref().is_some_and(|to| to.contains(':') != value.contains(':')) {
                    return Err(ManageError::Invalid);
                }
            }
        }
        Add { rule, .. } | Delete { rule } => validate(rule)?,
        Replace { old, new, .. } => {
            validate(old)?;
            validate(new)?;
        }
        _ => {}
    }
    let state = snapshot(manager, link)?;
    let kind = state.kind.ok_or(ManageError::UNAVAILABLE)?;
    check(manager, &state, kind, change, link, force)?;
    crate::manage::files::private_dir(backup)?;
    match kind {
        FirewallKind::Ufw => ufw::backup(manager, backup, change)?,
        FirewallKind::Firewalld => firewalld::backup(
            backup,
            &state,
            change,
            &Reader {
                manager,
                deadline: Instant::now() + manager.limits.timeout,
            },
        )?,
    }
    Ok(kind)
}
pub(crate) fn apply(
    reader: &Reader<'_>,
    dir: &Path,
    kind: Option<FirewallKind>,
    change: &FirewallChange,
    link: Option<&SshLink>,
    permanent: bool,
) -> Result<(), ManageError> {
    match kind.ok_or(ManageError::Invalid)? {
        FirewallKind::Ufw if permanent => Ok(()),
        FirewallKind::Ufw => ufw::apply(reader, dir, change, link),
        FirewallKind::Firewalld => firewalld::apply(dir, change, reader, permanent),
    }
}
pub(crate) fn restore(reader: &Reader<'_>, dir: &Path, kind: Option<FirewallKind>, change: &FirewallChange) -> Result<bool, ManageError> {
    match kind.ok_or(ManageError::Invalid)? {
        FirewallKind::Ufw => ufw::restore(reader.manager, dir),
        FirewallKind::Firewalld => firewalld::restore(dir, change, reader).map(|()| false),
    }
}
