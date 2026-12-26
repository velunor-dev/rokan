//! Keep the original manual jail duration fixed. fail2ban recomputes existing
//! ticket expiry from the jail's bantime on reload. The other duration has its own jail.
//! Debian fail2ban 1.0 can silently drop a replaced action on reload. Check the
//! running jails and restart only if one is left without an action.
//! Adoption promotes only exceptions shared by the managed jails. The previous
//! generated sections also identify cleanup work after an interrupted site delete.
use super::{
    render::{BanBackend, jail_local},
    *,
};
use std::collections::BTreeMap;

fn client(m: &Manager, args: &[&str]) -> Result<String, ManageError> {
    command(m, Program::Fail2banClient, args)
}
pub(crate) fn epel(m: &Manager) -> EpelNeed {
    if super::super::packages::installer(&m.limits) != Some(rokan_collect::sites::Installer::Dnf)
        || command(m, Program::Dnf, &["-q", "list", "--available", "fail2ban"]).is_ok()
    {
        return EpelNeed::None;
    }
    let os = fs::read_to_string(m.etc.join("os-release")).unwrap_or_default();
    match os.lines().find_map(|l| l.strip_prefix("ID=")).map(|s| s.trim_matches(['"', '\''])) {
        Some("rocky" | "almalinux" | "centos" | "ol") => EpelNeed::Available,
        Some("rhel") => EpelNeed::Unsupported,
        _ => EpelNeed::None,
    }
}
pub(crate) fn backend(m: &Manager) -> BanBackend {
    let conf = fs::read_to_string(m.etc.join("firewalld/firewalld.conf")).unwrap_or_default();
    if conf
        .lines()
        .any(|l| l.split_once('=').is_some_and(|(k, v)| k.trim() == "FirewallBackend" && v.trim() == "iptables"))
    {
        BanBackend::FirewalldIpset
    } else {
        BanBackend::Nftables
    }
}
fn version(m: &Manager) -> Result<(String, bool), ManageError> {
    let text = client(m, &["version"])?;
    let v = text
        .split_ascii_whitespace()
        .find(|s| s.starts_with(|c: char| c.is_ascii_digit()))
        .ok_or(ManageError::Invalid)?;
    let mut parts = v.split('.');
    let mut number = || parts.next().and_then(|p| p.parse::<u32>().ok()).ok_or(ManageError::Invalid);
    Ok((v.into(), (number()?, number()?) >= (0, 11)))
}
fn names(m: &Manager) -> Result<Vec<String>, ManageError> {
    let status = client(m, &["status"])?;
    let list = status.lines().find_map(|l| l.split_once("Jail list:")).ok_or(ManageError::Invalid)?.1;
    list.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            if !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)) {
                Ok(s.to_owned())
            } else {
                Err(ManageError::Invalid)
            }
        })
        .collect()
}
fn active(m: &Manager) -> Result<Vec<String>, ManageError> {
    if !version(m)?.1 {
        return Err(ManageError::UNAVAILABLE);
    }
    names(m)
}
fn ignored(m: &Manager, name: &str) -> Result<Vec<String>, ManageError> {
    let mut result = Vec::new();
    for line in client(m, &["get", name, "ignoreip"])?.lines() {
        if let Some(item) = line.split_ascii_whitespace().last()
            && firewall::source(item).is_some()
        {
            result.push(item.to_owned());
        }
    }
    Ok(result)
}
fn params(m: &Manager, name: &str) -> Result<JailSettings, ManageError> {
    let get = |key: &str| client(m, &["get", name, key])?.trim().parse().map_err(|_| ManageError::Invalid);
    Ok(JailSettings {
        maxretry: get("maxretry")?,
        findtime: get("findtime")?,
        bantime: get("bantime")?,
    })
}
fn exceptions(m: &Manager, names: &[String]) -> Result<BTreeMap<String, Vec<String>>, ManageError> {
    names
        .iter()
        .filter(|n| !matches!(kind(n), JailKind::Other))
        .map(|n| Ok((n.clone(), ignored(m, n)?)))
        .collect()
}
fn common(lists: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let Some(first) = lists.values().next() else {
        return vec!["127.0.0.1/8".into(), "::1".into()];
    };
    first.iter().filter(|a| lists.values().all(|v| v.contains(a))).cloned().collect()
}
fn load(m: &Manager) -> Result<Option<SecuritySettings>, ManageError> {
    read(&m.directory.join("security.json"))?
        .map(|b| serde_json::from_slice(&b).map_err(|_| ManageError::Invalid))
        .transpose()
}
fn kind(name: &str) -> JailKind {
    match name {
        "sshd" => JailKind::Sshd,
        "recidive" => JailKind::Recidive,
        "rokan-manual" | "rokan-manual-alt" => JailKind::Manual,
        _ => name.strip_prefix("rokan-site-").map_or(JailKind::Other, |s| JailKind::Site { name: s.into() }),
    }
}
pub(super) fn state(m: &Manager) -> Result<Fail2banState, ManageError> {
    if !Program::Fail2banClient.installed(&m.limits) {
        return Ok(Fail2banState::Missing { epel: epel(m) });
    }
    let (running, names) = match names(m) {
        Ok(v) => (true, v),
        Err(ManageError::Failed { .. }) => (false, vec![]),
        Err(e) => return Err(e),
    };
    let version = match version(m) {
        Ok((version, false)) => return Ok(Fail2banState::TooOld { version }),
        Ok((version, true)) => version,
        Err(ManageError::Failed { .. }) if !running => String::new(),
        Err(e) => return Err(e),
    };
    let saved = load(m)?;
    if running && saved.is_some() {
        reconcile(m, &names)?;
    }
    let mut cfg = saved.clone().unwrap_or_default();
    if saved.is_none() && running {
        cfg.allow = common(&exceptions(m, &names)?);
    }
    let mut rules = vec![];
    let mut banned = 0u32;
    for name in &names {
        let count = client(m, &["status", name])?
            .lines()
            .find_map(|l| l.split_once("Currently banned:")?.1.trim().parse::<u32>().ok())
            .ok_or(ManageError::Invalid)?;
        banned = banned.saturating_add(count);
        let settings = params(m, name).ok();
        let kind = kind(name);
        rules.push(JailInfo {
            name: name.clone(),
            managed: !matches!(kind, JailKind::Other),
            kind,
            enabled: true,
            settings,
            banned: count,
        });
    }
    for (name, settings, enabled) in [("sshd", cfg.sshd, cfg.sshd_enabled), ("recidive", cfg.recidive, cfg.recidive_enabled)] {
        if !names.iter().any(|n| n == name) {
            rules.push(JailInfo {
                name: name.into(),
                kind: kind(name),
                managed: true,
                enabled: !running && saved.is_some() && enabled,
                settings: Some(settings),
                banned: 0,
            });
        }
    }
    Ok(Fail2banState::Ready {
        version,
        running,
        rules,
        allow: cfg.allow,
        banned,
    })
}
fn address(s: &str) -> Result<String, ManageError> {
    firewall::source(s).ok_or(ManageError::Invalid)
}
fn ticket(line: &str) -> Option<(String, u64, Option<u64>)> {
    let mut fields = line.split_ascii_whitespace();
    let ip = firewall::source(fields.next()?)?;
    let at = local_time(&format!("{} {}", fields.next()?, fields.next()?), c"%Y-%m-%d %H:%M:%S")?;
    let duration = fields.find(|s| *s == "+").and_then(|_| fields.next())?.parse::<i64>().ok()?;
    Some((ip, at, u64::try_from(duration).ok().and_then(|s| at.checked_add(s))))
}
pub(super) fn bans(m: &Manager, rule: Option<&str>) -> Result<BanList, ManageError> {
    let mut entries = BTreeMap::<String, Ban>::new();
    let mut truncated = false;
    let mut total = 0u32;
    let names = active(m)?;
    if rule.is_some_and(|r| !names.iter().any(|n| n == r)) {
        return Err(ManageError::NotFound);
    }
    for name in names.into_iter().filter(|n| rule.is_none_or(|r| n == r)) {
        let nginx = name
            .strip_prefix("rokan-site-")
            .is_some_and(|s| m.etc.join(format!("nginx/rokan/bans/{s}.conf")).is_file());
        let mut i = 0;
        visit_bans(m, &name, true, |line| {
            i += 1;
            total = total.saturating_add(1);
            if i > 1000 {
                truncated = true;
                return Ok(());
            }
            let (ip, at, until) = ticket(line).ok_or(ManageError::Invalid)?;
            let ban = entries.entry(ip.clone()).or_insert_with(|| Ban {
                address: ip,
                at,
                until,
                rules: vec![],
                in_nginx: false,
            });
            ban.rules.push(name.clone());
            ban.in_nginx |= nginx;
            ban.at = ban.at.min(at);
            ban.until = ban.until.zip(until).map(|(a, b)| a.max(b));
            Ok(())
        })?;
    }
    let mut bans: Vec<_> = entries.into_values().collect();
    bans.sort_by_key(|b| std::cmp::Reverse(b.at));
    if !truncated {
        total = bans.len() as u32
    }
    while serde_json::to_vec(&bans).map_err(|_| ManageError::Invalid)?.len() > rokan_collect::REPLY_LIMIT - 128 {
        truncated = true;
        bans.truncate(bans.len() * 9 / 10);
    }
    Ok(BanList { bans, total, truncated })
}
pub(super) fn unban(m: &Manager, value: &str) -> Result<(), ManageError> {
    let ip = address(value)?;
    for name in active(m)? {
        let mut found = false;
        visit_bans(m, &name, false, |value| {
            found |= firewall::source(value).as_ref() == Some(&ip);
            Ok(())
        })?;
        if found {
            client(m, &["set", &name, "unbanip", &ip])?;
        }
    }
    Ok(())
}
fn check_action(m: &Manager, name: &str) -> Result<(), ManageError> {
    let missing = || client(m, &["get", name, "actions"]).map(|s| s.starts_with("No actions"));
    if !missing()? {
        return Ok(());
    }
    command(m, Program::Systemctl, &["restart", "fail2ban"])?;
    let deadline = std::time::Instant::now() + m.limits.timeout;
    loop {
        m.limits.check()?;
        match missing() {
            Ok(false) => return Ok(()),
            Err(ManageError::Failed { .. }) | Ok(true) if crate::remaining(deadline).is_some() => std::thread::sleep(std::time::Duration::from_millis(100)),
            Ok(true) => return Err(ManageError::UNAVAILABLE),
            Err(e) => return Err(e),
        }
    }
}

fn verify(m: &Manager, cfg: &SecuritySettings, sites: &[(&str, rokan_collect::sites::SiteBan, bool)]) -> Result<(), ManageError> {
    let mut expected = Vec::new();
    if cfg.sshd_enabled {
        expected.push("sshd".to_owned());
    }
    if cfg.recidive_enabled {
        expected.push("recidive".to_owned());
    }
    if cfg.initialized {
        expected.extend(["rokan-manual".into(), "rokan-manual-alt".into()]);
    }
    expected.extend(sites.iter().map(|s| format!("rokan-site-{}", s.0)));
    for name in &expected {
        check_action(m, name)?;
    }
    let live = exceptions(m, &names(m)?)?;
    if live.len() != expected.len() {
        return Err(ManageError::Conflict);
    }
    for name in expected {
        let actual = live.get(&name).ok_or(ManageError::Conflict)?;
        let wanted = cfg.allow.iter().chain(cfg.exceptions.get(&name).into_iter().flatten()).collect::<Vec<_>>();
        if !wanted.iter().all(|a| actual.iter().any(|b| firewall::contains(b, a))) || !actual.iter().all(|a| wanted.iter().any(|b| firewall::contains(b, a))) {
            return Err(ManageError::Conflict);
        }
    }
    for (name, on, settings) in [("sshd", cfg.sshd_enabled, cfg.sshd), ("recidive", cfg.recidive_enabled, cfg.recidive)] {
        if on && params(m, name)? != settings {
            return Err(ManageError::Conflict);
        }
    }
    Ok(())
}

fn save(m: &Manager, cfg: &SecuritySettings) -> Result<(), ManageError> {
    let path = m.etc.join("fail2ban/jail.d/rokan.local");
    let data = m.directory.join("security.json");
    let old = read(&path)?;
    let saved = read(&data)?;
    let stored = crate::manage::sites::store::all(m)?;
    let mut sites = vec![];
    for site in &stored {
        if site.enabled
            && let Some(ban) = site.settings.ban
        {
            if !rokan_collect::sites::valid_name(&site.settings.name) {
                return Err(ManageError::Invalid);
            }
            sites.push((site.settings.name.as_str(), ban, site.settings.origin.is_some()));
        }
    }
    sites.sort_by_key(|s| s.0);
    if !sites.is_empty() && !cfg.initialized {
        return Err(ManageError::Invalid);
    }
    let action = m.etc.join("fail2ban/action.d/rokan-nginx-deny.conf");
    let change_action = sites.iter().any(|s| s.2);
    let old_action = if change_action { read(&action)? } else { None };
    let text = jail_local(cfg, &sites, backend(m), m.proc.with_file_name("run/systemd/journal").exists());
    let bytes = serde_json::to_vec(cfg).map_err(|_| ManageError::Invalid)?;
    let previous = exceptions(m, &names(m)?)?;
    let prior_params = previous
        .keys()
        .map(|name| Ok((name, params(m, name)?)))
        .collect::<Result<Vec<_>, ManageError>>()?;
    let mut reloaded = false;
    let result = (|| {
        if change_action {
            replace(&action, Some(render::ACTION.as_bytes()))?;
        }
        replace(&path, Some(text.as_bytes()))?;
        client(m, &["-t"]).map_err(|e| match e {
            ManageError::Failed { message: output } => ManageError::Rejected { output },
            other => other,
        })?;
        replace(&data, Some(&bytes))?;
        reloaded = true;
        client(m, &["reload"])?;
        verify(m, cfg, &sites)?;
        if let Some(previous) = old.as_deref().and_then(|b| std::str::from_utf8(b).ok()) {
            for name in previous.lines().filter_map(|line| line.strip_prefix("[rokan-site-")?.strip_suffix(']')) {
                if !stored.iter().any(|s| s.settings.name == name) {
                    crate::manage::sites::remove_unused(m, name)?;
                }
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let mut restored = replace(&path, old.as_deref()).and(replace(&data, saved.as_deref()));
        if change_action {
            restored = restored.and(replace(&action, old_action.as_deref()));
        }
        if reloaded {
            restored = restored.and_then(|_| {
                client(m, &["reload"])?;
                for (name, settings) in prior_params {
                    check_action(m, name)?;
                    if params(m, name)? != settings {
                        return Err(ManageError::Conflict);
                    }
                }
                if exceptions(m, &names(m)?)? != previous {
                    return Err(ManageError::Conflict);
                }
                Ok(())
            });
        }
        if let Err(e) = restored {
            return Err(ManageError::SecurityRestoreFailed {
                message: match e {
                    ManageError::Failed { message } => message,
                    _ => e.word().into(),
                },
            });
        }
    }
    result
}
fn settings(m: &Manager) -> Result<SecuritySettings, ManageError> {
    let names = active(m)?;
    if let Some(cfg) = load(m)? {
        return Ok(cfg);
    }
    let mut exceptions = exceptions(m, &names)?;
    let allow = common(&exceptions);
    for list in exceptions.values_mut() {
        list.retain(|a| !allow.contains(a));
    }
    let mut cfg = SecuritySettings {
        allow,
        sshd_enabled: exceptions.contains_key("sshd"),
        recidive_enabled: exceptions.contains_key("recidive"),
        exceptions,
        ..Default::default()
    };
    cfg.ssh_initialized = cfg.sshd_enabled;
    if cfg.sshd_enabled {
        cfg.sshd = params(m, "sshd")?;
    }
    if cfg.recidive_enabled {
        cfg.recidive = params(m, "recidive")?;
    }
    Ok(cfg)
}
fn initialize(cfg: &mut SecuritySettings, link: Option<&SshLink>) -> Result<Option<String>, ManageError> {
    let mut added_self = None;
    if let Some(link) = link
        && !cfg.initialized
    {
        cfg.initialized = true;
        let ip = address(&link.client)?;
        if !cfg.allow.iter().any(|s| firewall::contains(s, &ip)) {
            cfg.allow.push(ip.clone());
            added_self = Some(ip);
        }
    }
    Ok(added_self)
}
pub(in crate::manage) fn sync_sites(m: &Manager, link: Option<&SshLink>, enable: bool) -> Result<Option<String>, ManageError> {
    let _guard = crate::serve::lock(&m.security_write);
    let mut cfg = settings(m)?;
    if enable && !cfg.initialized && link.is_none() {
        return Err(ManageError::Invalid);
    }
    let added = initialize(&mut cfg, link.filter(|_| enable))?;
    save(m, &cfg)?;
    Ok(added)
}
pub(super) fn update(m: &Manager, request: ManageRequest) -> Result<SecurityApplied, ManageError> {
    let mut cfg = settings(m)?;
    let mut ban = None;
    let link = match request {
        ManageRequest::SecurityJail { jail, settings, enabled, link } => {
            if [settings.bantime, settings.findtime, settings.maxretry].contains(&0) {
                return Err(ManageError::Invalid);
            }
            match jail {
                JailKind::Sshd => {
                    cfg.sshd = settings;
                    cfg.sshd_enabled = enabled;
                    if enabled && !cfg.ssh_initialized {
                        cfg.ssh_initialized = true;
                        cfg.recidive_enabled = true;
                    }
                }
                JailKind::Recidive => {
                    cfg.ssh_initialized = true;
                    cfg.recidive = settings;
                    cfg.recidive_enabled = enabled;
                }
                _ => return Err(ManageError::Invalid),
            }
            enabled.then_some(link)
        }
        ManageRequest::SecurityAllow { addresses } => {
            cfg.allow = addresses.iter().map(|a| address(a)).collect::<Result<_, _>>()?;
            None
        }
        ManageRequest::SecurityBan { address: value, hours, link } => {
            if !matches!(hours, 1 | 24) {
                return Err(ManageError::Invalid);
            }
            let ip = address(&value)?;
            address(&link.client)?;
            if firewall::contains(&ip, &link.client) || firewall::contains(&link.client, &ip) {
                return Err(ManageError::BanRefused { reason: BanReason::Current });
            }
            if cfg.allow.iter().any(|s| firewall::contains(s, &ip) || firewall::contains(&ip, s)) {
                return Err(ManageError::BanRefused { reason: BanReason::Allowed });
            }
            ban = Some((ip, hours));
            Some(link)
        }
        _ => return Err(ManageError::Invalid),
    };
    let added_self = initialize(&mut cfg, link.as_ref())?;
    save(m, &cfg)?;
    if let Some((ip, hours)) = ban {
        client(m, &["set", render::manual(&cfg, hours), "banip", &ip])?;
    }
    Ok(SecurityApplied { added_self })
}

pub(super) fn mark_banned(m: &Manager, attackers: &mut [Attacker], deadline: std::time::Instant) -> Result<(), ManageError> {
    let mut m = m.clone();
    let left = crate::remaining(deadline).ok_or(ManageError::Timeout)?;
    m.limits.timeout = left;
    if let Ok(names) = names(&m) {
        for name in names {
            let left = crate::remaining(deadline).ok_or(ManageError::Timeout)?;
            m.limits.timeout = left;
            if visit_bans(&m, &name, false, |ban| {
                for a in attackers.iter_mut() {
                    a.banned |= firewall::contains(ban, &a.address);
                }
                Ok(())
            }) == Err(ManageError::Timeout)
            {
                return Err(ManageError::Timeout);
            }
        }
    }
    Ok(())
}

fn visit_bans(m: &Manager, name: &str, timed: bool, mut visit: impl FnMut(&str) -> Result<(), ManageError>) -> Result<(), ManageError> {
    let args = ["get", name, "banip", "--with-time"].map(OsStr::new);
    let args = if timed { &args[..] } else { &args[..3] };
    let deadline = std::time::Instant::now() + m.limits.timeout;
    let mut pending = vec![];
    let mut feed = |chunk: &[u8]| {
        crate::remaining(deadline).ok_or(ManageError::Timeout)?;
        for part in chunk.split_inclusive(|&b| b == b'\n' || !timed && b.is_ascii_whitespace()) {
            if pending.len() + part.len() > 4096 {
                return Err(ManageError::Invalid);
            }
            pending.extend_from_slice(part);
            if part.ends_with(b"\n") || !timed && part.last().is_some_and(u8::is_ascii_whitespace) {
                let text = std::str::from_utf8(&pending).map_err(|_| ManageError::Invalid)?.trim();
                if !text.is_empty() {
                    visit(text)?;
                }
                pending.clear();
            }
        }
        Ok(())
    };
    exec::checked(exec::stream(Program::Fail2banClient, args, m.limits.clone(), &mut feed)?)?;
    feed(b"\n")
}

fn reconcile(m: &Manager, active: &[String]) -> Result<(), ManageError> {
    let dir = m.etc.join("nginx/rokan/bans");
    if !dir.try_exists().map_err(file_error)? {
        return Ok(());
    }
    let mut changed = false;
    for name in active {
        let Some(site) = name.strip_prefix("rokan-site-") else { continue };
        if !rokan_collect::sites::valid_name(site) {
            return Err(ManageError::Invalid);
        }
        let path = dir.join(format!("{site}.conf"));
        let old = read(&path)?;
        if old.is_none()
            && !crate::manage::sites::store::all(m)?
                .iter()
                .any(|s| s.settings.name == site && s.enabled && s.settings.origin.is_some() && s.settings.ban.is_some())
        {
            continue;
        }
        let mut bans = std::collections::BTreeSet::new();
        visit_bans(m, name, false, |ip| {
            bans.insert(format!("{} 1;\n", address(ip)?));
            Ok(())
        })?;
        let text = bans.into_iter().collect::<String>();
        if old.as_deref() == Some(text.as_bytes()) {
            continue;
        }
        let lock = files::trusted(&dir).map_err(file_error)?;
        if !crate::flock(&lock).map_err(file_error)? {
            return Err(ManageError::Busy);
        }
        if read(&path)? != old {
            return Err(ManageError::Conflict);
        }
        files::write_mode(&path, text.as_bytes(), 0o600, None).map_err(file_error)?;
        changed = true;
    }
    if changed {
        command(m, Program::Systemctl, &["reload", "nginx"])?;
    }
    Ok(())
}
pub(crate) fn recover(m: &Manager) {
    if m.etc.join("nginx/rokan/bans").is_dir()
        && let Ok(active) = names(m)
        && let Err(e) = reconcile(m, &active)
    {
        crate::log(format_args!("rokan-agent: nginx ban recovery: {}", e.word()));
    }
}

pub(in crate::manage) fn prepare_install(m: &Manager, link: &SshLink) -> Result<SecuritySettings, ManageError> {
    let mut cfg = SecuritySettings {
        allow: vec!["127.0.0.1/8".into(), "::1".into()],
        ssh_initialized: true,
        ..Default::default()
    };
    initialize(&mut cfg, Some(link))?;
    let path = m.etc.join("fail2ban/jail.d/rokan.local");
    if read(&path)?.is_some() || load(m)?.is_some() {
        return Err(ManageError::Conflict);
    }
    if !path.parent().unwrap().exists() {
        files::dir_mode(path.parent().unwrap(), 0o755, None).map_err(file_error)?;
    }
    let journal = !m.logs.join("auth.log").exists() && !m.logs.join("secure").exists();
    files::create_new(&path, jail_local(&cfg, &[], backend(m), journal).as_bytes(), 0o600).map_err(file_error)?;
    Ok(cfg)
}
pub(in crate::manage) fn finish_install(m: &Manager, cfg: &SecuritySettings) -> Result<(), ManageError> {
    let deadline = std::time::Instant::now() + m.limits.timeout;
    while let Err(e) = active(m) {
        if !matches!(e, ManageError::Failed { .. }) || crate::remaining(deadline).is_none() {
            return Err(e);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    verify(m, cfg, &[])?;
    replace(
        &m.directory.join("security.json"),
        Some(&serde_json::to_vec(cfg).map_err(|_| ManageError::Invalid)?),
    )
}
