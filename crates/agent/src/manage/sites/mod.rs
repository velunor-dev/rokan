//! Check rendered references in include order. Detached sites keep their files.
//! Only files that reference rokan_stats need the log format.
//! Stored settings own generated files even when edited or no longer loaded.
//! Limit the encoded overview only after assembling the full inventory. Expand
//! sibling names one row at a time to bound duplication in large shared files.
//! Serialize revision checks with writes. Only an explicit overwrite may replace
//! edited contents. Restores inherit current users, never historical credentials.
//! Retain a public directory on unknown references or mounts. Mountinfo uses
//! escaped paths and includes bind mounts even on the parent's own device.
//! Deletion assumes privileged mount changes are serialized by the operator.
pub(crate) mod apply;
mod cloudflare;
pub(super) mod files;
mod password;
use rokan_collect::manage::SshLink;
pub(in crate::manage) mod render;
pub(in crate::manage) mod store;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rokan_collect::{
    REPLY_LIMIT,
    manage::{ManageError, ManageReply},
    sites::*,
};

use super::{Manager, Operation, Reply, certs, file_error, nginx};

fn tls(path: &Path, binding: Option<CertRef>) -> SiteTlsInfo {
    let cert = certs::x509::read(path).ok();
    SiteTlsInfo {
        cert: binding,
        path: path.display().to_string(),
        not_before: cert.as_ref().map(|c| c.not_before),
        not_after: cert.map(|c| c.not_after),
    }
}

fn certificate(manager: &Manager, reference: CertRef) -> Result<SiteTlsInfo, ManageError> {
    let (base, name) = match &reference {
        CertRef::Certbot { name } => ("letsencrypt/live", name),
        CertRef::Rokan { id } => ("nginx/rokan/certs", id),
    };
    if Path::new(name).file_name() != Some(name.as_ref()) {
        return Err(ManageError::Invalid);
    }
    let path = manager.etc.join(base).join(name).join("fullchain.pem");
    Ok(tls(&path, Some(reference)))
}

fn managed(manager: &Manager, scan: &nginx::Scan, rows: &mut Vec<SiteRow>) -> Result<HashSet<PathBuf>, ManageError> {
    let mut generated = HashSet::new();
    for stored in store::all(manager)? {
        let file = store::file(&stored);
        let site = stored.settings;
        let resolved = file.canonicalize().unwrap_or_else(|_| file.clone());
        let condition = if !stored.enabled {
            SiteCondition::Disabled
        } else {
            generated.insert(resolved.clone());
            match file.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => SiteCondition::Missing,
                Err(e) => return Err(file_error(e)),
                Ok(meta) if !meta.is_file() => SiteCondition::Edited,
                Ok(_) if apply::digest(&fs::read(&file).map_err(file_error)?) != stored.digest => SiteCondition::Edited,
                Ok(_) if !scan.servers.iter().any(|server| server.file == resolved) => SiteCondition::Unloaded,
                Ok(_) => SiteCondition::Enabled,
            }
        };
        let target = match site.kind {
            SiteType::Proxy => site.proxies.into_iter().next().map(|p| p.target),
            SiteType::Static => site.root,
            SiteType::Redirect => site.redirect.map(|r| r.target),
        };
        let listen = site
            .http
            .into_iter()
            .chain(site.https.as_ref().map(|t| t.port))
            .map(|p| p.to_string())
            .collect();
        rows.push(SiteRow {
            access_log: Some(manager.logs.join(format!("nginx/rokan-{}.access.log", site.name)).display().to_string()),
            name: Some(site.name),
            kind: Some(site.kind),
            condition,
            revision: Some(stored.revision),
            domains: site.domains,
            listen,
            tls: site.https.map(|t| certificate(manager, t.cert)).transpose()?,
            target,
            file: file.display().to_string(),
            line: 1,
            siblings: Vec::new(),
        });
    }
    Ok(generated)
}

pub(crate) fn ensure_include(manager: &Manager, limits: &crate::exec::Limits<'_>) -> Result<String, ManageError> {
    include_if_needed(manager, limits)?.ok_or(ManageError::Invalid)
}

pub(super) fn include_if_needed(manager: &Manager, limits: &crate::exec::Limits<'_>) -> Result<Option<String>, ManageError> {
    let scan = nginx::scan(manager);
    if scan.http_close.is_none() {
        return Ok(None);
    }
    let IncludeState::Needed { line, .. } = scan.include(manager, limits) else {
        return Ok(None);
    };
    let close = scan.http_close.ok_or(ManageError::Invalid)?;
    let root = manager.etc.join("nginx");
    let path = root.join("nginx.conf");
    let (meta, original) = apply::current(&path).map_err(file_error)?.ok_or(ManageError::NotFound)?;
    if apply::digest(&original) != scan.main_digest {
        return Err(ManageError::Conflict);
    }
    let dir = apply::root(manager).join("backup");
    dir_mode(&dir, 0o700, None).map_err(file_error)?;
    let backup = dir.join(format!("nginx.conf.{}", crate::now()));
    create_new(&backup, &original, 0o600).map_err(file_error)?;
    let mut content = original;
    let start = content[..close].iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let nl = if content.windows(2).any(|w| w == b"\r\n") { "\r\n" } else { "\n" };
    let (at, sep) = if content[start..close].trim_ascii().is_empty() {
        (start, "")
    } else {
        (close, nl)
    };
    content.splice(at..at, format!("{sep}    {line}{nl}").bytes());
    let edit = apply::Edit::Write {
        path,
        content,
        mode: meta.mode() & 0o7777,
        owner: Some((meta.uid(), meta.gid())),
        exclusive: false,
    };
    let conf = root.join("conf.d");
    let create = !conf.try_exists().map_err(file_error)?;
    if create {
        dir_mode(&conf, 0o755, None).map_err(file_error)?;
    } else {
        trusted(&conf).map_err(file_error)?;
    }
    if let Err(e) = apply::locked(manager, apply::Kind::Include(scan.main_digest), vec![edit], &[], vec![], || Ok(())) {
        if create {
            fs::remove_dir(conf).map_err(file_error)?;
        }
        return Err(e);
    }
    Ok(Some(backup.display().to_string()))
}

pub(crate) fn list(op: &mut Operation<'_>) -> Reply {
    let manager = op.manager;
    let probe = nginx::probe(manager, &op.command_limits()?)?;
    let scan = nginx::scan(manager);
    let mut rows = Vec::new();
    let generated = managed(manager, &scan, &mut rows)?;
    let directory = nginx::directories(manager, &scan).next().map(|p| p.display().to_string());
    let limits = op.command_limits()?;
    let mut overview = SiteOverview {
        installer: super::packages::installer(&limits),
        nginx_source: crate::exec::Program::Nginx.installed(&limits).then(|| nginx::repo::source(manager, &limits)),
        include: scan.include(manager, &limits),
        realip: probe.version.is_some() && scan.build(&limits).is_ok_and(|b| b.realip),
        status: probe.status,
        version: probe.version,
        broken: probe.broken,
        directory,
        pending: apply::state(manager),
        selinux: nginx::selinux(manager, scan.servers.iter().any(|s| s.proxy.is_some())),
        worker_group: nginx::worker_group(&scan, &limits).is_some(),
        read: scan.read,
        sites: Vec::new(),
    };
    if let rokan_collect::manage::NginxRead::Failed { file, .. } = &mut overview.read
        && let Ok(real) = Path::new(file).canonicalize()
        && scan.files.contains(&real)
    {
        *file = real.display().to_string();
    }
    let mut siblings = HashMap::<String, Vec<String>>::new();
    for server in scan.servers {
        if generated.contains(&server.file) {
            continue;
        }
        let file = server.file.display().to_string();
        if let Some(domain) = server.names.first() {
            siblings.entry(file.clone()).or_default().push(domain.clone());
        }
        rows.push(SiteRow {
            name: None,
            kind: None,
            condition: SiteCondition::Enabled,
            revision: None,
            domains: server.names,
            listen: server.listen,
            tls: server.certificate.map(|p| tls(&p, None)),
            target: server.proxy.or(server.root),
            file,
            line: server.line,
            siblings: Vec::new(),
            access_log: server.access_log.map(|p| p.display().to_string()),
        });
    }
    rows.sort_by_cached_key(|r| r.domains.first().map(|d| domain_key(d)));
    let mut remaining = REPLY_LIMIT
        - ManageReply::Data {
            data: &overview,
            truncated: false,
        }
        .encode()?
        .len();
    let mut truncated = false;
    for mut row in rows {
        if let Some(names) = siblings.get(&row.file) {
            row.siblings.clone_from(names);
            if let Some(index) = row.siblings.iter().position(|name| Some(name) == row.domains.first()) {
                row.siblings.remove(index);
            }
        }
        let length = row.encoded_len() + usize::from(!overview.sites.is_empty());
        if length > remaining {
            truncated = true;
            break;
        }
        remaining -= length;
        overview.sites.push(row);
    }
    ManageReply::Data { data: overview, truncated }.encode()
}

use super::files::{create_new, dir_mode, trusted, under_parent};
use apply::{Edit, Kind};

fn fault(fault: SiteFault) -> ManageError {
    ManageError::Site { fault }
}

fn clear(users: &mut [SiteUser]) {
    for user in users {
        user.password = None;
    }
}

pub(crate) fn get(op: &mut Operation<'_>, name: &str) -> Reply {
    let manager = op.manager;
    let mut site = store::read(manager, name)?;
    let history = store::versions(manager, name)?;
    let path = store::file(&site);
    let config = if site.enabled && path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        fs::read_to_string(path).map_err(file_error)?
    } else if let Some(last) = history.first() {
        fs::read_to_string(store::history(manager, name).join(&last.id).join("config")).map_err(file_error)?
    } else {
        String::new()
    };
    clear(&mut site.settings.users);
    ManageReply::Data {
        data: SiteDetail {
            settings: site.settings,
            revision: site.revision,
            enabled: site.enabled,
            owns_root: site.owns_root,
            config,
            history,
        },
        truncated: false,
    }
    .encode()
}

fn ports(site: &SiteSettings) -> impl Iterator<Item = u16> {
    site.http.into_iter().chain(site.https.as_ref().map(|t| t.port))
}

fn check_host(manager: &Manager, limits: &crate::exec::Limits<'_>, scan: &nginx::Scan, site: &SiteSettings) -> Result<Vec<u16>, ManageError> {
    let domains: HashMap<_, _> = site.domains.iter().map(|d| (domain_key(d), d)).collect();
    let check = |names: &[String], port: u16, other: &str| {
        if ports(site).any(|p| p == port)
            && let Some(domain) = names.iter().find_map(|n| domains.get(&domain_key(n)))
        {
            return Err(fault(SiteFault::DomainTaken {
                domain: (*domain).clone(),
                port,
                site: other.into(),
            }));
        }
        Ok(())
    };
    let mut own = None;
    for stored in store::all(manager)? {
        if stored.settings.name == site.name && stored.enabled {
            own = store::file(&stored).canonicalize().ok();
        }
        let other = &stored.settings;
        if other.name != site.name {
            for p in ports(other) {
                check(&other.domains, p, &other.name)?;
            }
        }
    }
    for server in &scan.servers {
        if own.as_ref() == Some(&server.file) {
            continue;
        }
        let name = server.names.first().map_or("", String::as_str);
        if server.listen.is_empty() {
            check(&server.names, 80, name)?;
        }
        for listen in &server.listen {
            if let Some(port) = nginx::parse::tcp_port(listen) {
                check(&server.names, port, name)?;
            }
        }
    }
    nginx::check_ports(limits, ports(site))
}

fn auth(manager: &Manager, name: &str) -> PathBuf {
    apply::root(manager).join("htpasswd").join(name)
}

fn credentials(
    manager: &Manager,
    scan: &nginx::Scan,
    site: &mut SiteSettings,
    old: &[SiteUser],
    edits: &mut Vec<Edit>,
) -> Result<Option<PathBuf>, ManageError> {
    let path = auth(manager, &site.name);
    if site.users.is_empty() {
        if path.exists() && !old.is_empty() {
            edits.push(Edit::Remove { path });
        }
        return Ok(None);
    }
    let gid = nginx::worker_group(scan, &manager.limits).ok_or_else(|| fault(SiteFault::NoWorkerGroup))?;
    let mut content = String::new();
    for user in &mut site.users {
        let hash = match user.password.take() {
            Some(secret) => password::hash(secret.expose()).map_err(file_error)?.into(),
            None => old
                .iter()
                .find(|u| u.name == user.name)
                .and_then(|u| u.password.clone())
                .ok_or_else(|| fault(SiteFault::UserPassword { value: user.name.clone() }))?,
        };
        content.push_str(&format!("{}:{}\n", user.name, hash.expose()));
        user.password = Some(hash);
    }
    let owner = Some((unsafe { libc::geteuid() }, gid));
    dir_mode(path.parent().unwrap(), 0o750, owner).map_err(file_error)?;
    edits.push(Edit::Write {
        path: path.clone(),
        content: content.into_bytes(),
        mode: 0o640,
        owner,
        exclusive: false,
    });
    Ok(Some(path))
}

fn prepare_root(manager: &Manager, op: Option<&Operation<'_>>, site: &SiteSettings) -> Result<Option<PathBuf>, ManageError> {
    let Some(path) = site.root.as_deref().map(Path::new) else { return Ok(None) };
    let default_root = path == manager.www.join(&site.name);
    if default_root {
        if path.is_symlink() {
            return Err(fault(SiteFault::RootMissing));
        }
        super::files::walk(&manager.www, op.map(|_| 0o755)).map_err(file_error)?;
    }
    if path.is_dir() {
        let real = path.canonicalize().map_err(file_error)?;
        if real == Path::new("/") || ["/etc", "/root", "/opt/rokan-agent"].iter().any(|d| real.starts_with(d)) {
            return Err(fault(SiteFault::Root));
        }
        return Ok(None);
    }
    let op = op.ok_or_else(|| fault(SiteFault::RootMissing))?;
    if !default_root || path.symlink_metadata().is_ok() {
        return Err(fault(SiteFault::RootMissing));
    }
    under_parent(path, |p| fs::create_dir(p)).map_err(file_error)?;
    if let Err(e) = create_new(&path.join("index.html"), b"<!doctype html><title>Rokan</title>Site ready.\n", 0o644)
        .and_then(|()| dir_mode(path, 0o755, Some((op.caller.uid, op.caller.gid))))
    {
        cleanup_root(path);
        return Err(file_error(e));
    }
    Ok(Some(path.to_owned()))
}

fn applied(outcome: ApplyOutcome, revision: Option<u64>, update: Result<Option<String>, ManageError>) -> Reply {
    let ban_pending = update.is_err();
    let (added_self, ban_error) = match update {
        Ok(ip) => (ip, None),
        Err(e) => (None, Some(e)),
    };
    ManageReply::Data {
        data: SiteApplied {
            outcome,
            revision,
            ban_pending,
            ban_error,
            added_self,
        },
        truncated: false,
    }
    .encode()
}

const STATS_FILE: &str = "00-rokan-stats.conf";
const STATS_FORMAT: &str = r#"log_format rokan_stats escape=json '{"t":"$msec","s":"$status","b":"$body_bytes_sent","in":"$request_length","m":"$request_method","u":"$request_uri","ip":"$remote_addr","r":"$http_referer","ua":"$http_user_agent","ct":"$sent_http_content_type","rt":"$request_time","site":"$rokan_site"}';
"#;

fn stats_format(manager: &Manager, scan: &nginx::Scan, file: &Path, enabled: bool, edits: &mut Vec<Edit>) -> Result<(), ManageError> {
    let mut dirs: Vec<_> = nginx::directories(manager, scan).collect();
    dirs.sort_by_key(|dir| scan.includes.iter().position(|p| p.parent() == Some(dir)));
    let mut placed = false;
    for dir in dirs {
        let base = dir.canonicalize().map_err(file_error)?;
        let mut needed = enabled && file.parent() == Some(&dir);
        for other in &scan.files {
            if other.parent() == Some(&base)
                && other.file_name() != file.file_name()
                && other.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b"rokan-"))
                && fs::read_to_string(other).map_err(file_error)?.contains(" rokan_stats;")
            {
                needed = true;
                break;
            }
        }
        let path = dir.join(STATS_FILE);
        let current = apply::current(&path).map_err(file_error)?;
        if needed && !placed {
            match current {
                None => edits.push(Edit::Write {
                    path,
                    content: STATS_FORMAT.as_bytes().to_vec(),
                    mode: 0o600,
                    owner: None,
                    exclusive: true,
                }),
                Some((_, bytes)) if bytes != STATS_FORMAT.as_bytes() => return Err(ManageError::Conflict),
                _ => {}
            }
            placed = true;
        } else if current.is_some_and(|(_, bytes)| bytes == STATS_FORMAT.as_bytes()) {
            edits.push(Edit::Remove { path });
        }
    }
    Ok(())
}

fn publish(
    manager: &Manager,
    op: Option<&Operation<'_>>,
    mut site: SiteSettings,
    old: Option<&StoredSite>,
    action: SiteAction,
    link: Option<&SshLink>,
) -> Reply {
    site.validate().map_err(fault)?;
    let scan = nginx::scan(manager);
    if site.origin.is_some() && !scan.build(&manager.limits)?.realip {
        return Err(fault(SiteFault::OriginUnsupported));
    }
    let dir = nginx::directories(manager, &scan)
        .find(|d| old.is_none_or(|s| Path::new(&s.directory) == d))
        .ok_or_else(|| fault(SiteFault::NoDirectory))?;
    if !dir.symlink_metadata().map_err(file_error)?.is_dir() {
        return Err(fault(SiteFault::NoDirectory));
    }
    let directory = dir.display().to_string();
    if let Some(old) = old
        && (old.directory != directory || old.settings.name != site.name || old.settings.kind != site.kind)
    {
        return Err(ManageError::Invalid);
    }
    let exclusive = matches!(action, SiteAction::Created | SiteAction::Enabled);
    let file = dir.join(format!("rokan-{}.conf", site.name));
    if exclusive && file.symlink_metadata().is_ok() {
        return Err(fault(SiteFault::NameTaken));
    }
    if let Some(old) = old
        && old.enabled
    {
        let edited = !file.symlink_metadata().is_ok_and(|m| m.is_file()) || apply::digest(&fs::read(&file).map_err(file_error)?) != old.digest;
        if edited != (action == SiteAction::Overwritten) {
            return Err(ManageError::Conflict);
        }
    }
    let new_ports = check_host(
        manager,
        &match op {
            Some(op) => op.command_limits()?,
            None => manager.limits.clone(),
        },
        &scan,
        &site,
    )?;
    let cert = site
        .https
        .as_ref()
        .map(|t| certs::store::paths(manager, &t.cert).ok_or_else(|| fault(SiteFault::Cert)))
        .transpose()?;
    dir_mode(&apply::root(manager), 0o755, None).map_err(file_error)?;
    let mut edits = Vec::new();
    let enabled = exclusive || old.is_some_and(|s| s.enabled);
    if enabled && site.ban.is_some() && site.origin.is_some() {
        let bans = apply::root(manager).join("bans");
        dir_mode(&bans, 0o755, None).map_err(file_error)?;
        let path = bans.join(format!("{}.conf", site.name));
        match path.symlink_metadata() {
            Ok(meta) if meta.is_file() => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => edits.push(Edit::Write {
                path,
                content: vec![],
                mode: 0o600,
                owner: None,
                exclusive: true,
            }),
            _ => return Err(ManageError::Invalid),
        }
    }
    let htpasswd = credentials(manager, &scan, &mut site, old.map_or(&[], |s| s.settings.users.as_slice()), &mut edits)?;
    let config = render::render(
        &site,
        &render::Context {
            ipv6: fs::read(manager.proc.join("net/if_inet6")).is_ok_and(|v| !v.is_empty()),
            logs: &manager.logs,
            acme_root: &manager.www.join("rokan-acme"),
            htpasswd: htpasswd.as_deref(),
            certificate: cert.as_ref().map(|(c, k)| (c.as_path(), k.as_path())),
        },
    )
    .into_bytes();
    if enabled {
        stats_format(manager, &scan, &file, site.stats, &mut edits)?;
        edits.push(Edit::Write {
            path: file,
            content: config.clone(),
            mode: 0o600,
            owner: None,
            exclusive,
        });
    }
    let revision = old.map_or(Ok(1), |s| s.revision.checked_add(1).ok_or(ManageError::Invalid))?;
    let created = prepare_root(manager, op, &site)?;
    let owns_root = created.is_some() || old.is_some_and(|s| s.owns_root && s.settings.root == site.root);
    let stored = StoredSite {
        settings: site,
        revision,
        enabled,
        directory,
        digest: apply::digest(&config),
        owns_root,
    };
    let result = store::snapshot(manager, &stored, action, config)
        .and_then(|metadata| apply::locked(manager, Kind::Form, edits, if enabled { &new_ports } else { &[] }, metadata, || Ok(())));
    if result.is_err()
        && let Some(path) = created
        && !apply::pending(manager)
        && path.symlink_metadata().is_ok_and(|m| m.is_dir())
    {
        cleanup_root(&path);
    }
    store::prune(manager, &stored.settings.name);
    let outcome = result?;
    manager.stats.update(&stored);
    let needs = stored.settings.ban.is_some() || old.is_some_and(|v| v.settings.ban.is_some());
    let update = sync_ban(manager, &stored, needs, enabled, link, false);
    applied(outcome, Some(revision), update)
}

pub(crate) fn cleanup(manager: &Manager, name: &str) -> Reply {
    let _guard = apply::lock(manager)?;
    if !valid_name(name) {
        return Err(ManageError::Invalid);
    }
    if store::settings(manager, name).try_exists().map_err(file_error)? {
        return Err(ManageError::Conflict);
    }
    let update = if has_jail(manager, name)? {
        super::security::fail2ban::sync_sites(manager, None, false)
    } else {
        Ok(None)
    };
    if update.is_ok() {
        remove_unused(manager, name)?;
    }
    applied(ApplyOutcome::Applied, None, update)
}

pub(in crate::manage) fn remove_unused(manager: &Manager, name: &str) -> Result<(), ManageError> {
    if !valid_name(name) {
        return Err(ManageError::Invalid);
    }
    for dir in ["sites-enabled", "conf.d"] {
        if manager
            .etc
            .join("nginx")
            .join(dir)
            .join(format!("rokan-{name}.conf"))
            .try_exists()
            .map_err(file_error)?
        {
            return Ok(());
        }
    }
    super::security::replace(&apply::root(manager).join("bans").join(format!("{name}.conf")), None)
}

fn has_jail(manager: &Manager, name: &str) -> Result<bool, ManageError> {
    let jail = manager.etc.join("fail2ban/jail.d/rokan.local");
    let section = format!("[rokan-site-{name}]");
    Ok(super::security::read(&jail)?.is_some_and(|s| String::from_utf8_lossy(&s).lines().any(|l| l == section)))
}

fn sync_ban(manager: &Manager, site: &StoredSite, needs: bool, enabled: bool, link: Option<&SshLink>, detach: bool) -> Result<Option<String>, ManageError> {
    let path = apply::root(manager).join("bans").join(format!("{}.conf", site.settings.name));
    if !needs && !path.exists() && !has_jail(manager, &site.settings.name)? {
        return Ok(None);
    }
    let active = enabled && site.settings.ban.is_some();
    let added = super::security::fail2ban::sync_sites(manager, link, active)?;
    if !detach && (!active || site.settings.origin.is_none()) && path.try_exists().map_err(file_error)? {
        under_parent(&path, |p| fs::remove_file(p)).map_err(file_error)?;
    }
    Ok(added)
}
fn current(manager: &Manager, name: &str, revision: u64) -> Result<StoredSite, ManageError> {
    let stored = store::read(manager, name)?;
    if stored.revision != revision {
        return Err(ManageError::Conflict);
    }
    Ok(stored)
}

pub(crate) fn save(op: &mut Operation<'_>, site: SiteSettings, revision: Option<u64>, link: Option<&SshLink>) -> Reply {
    let manager = op.manager;
    let _guard = apply::lock(manager)?;
    if !valid_name(&site.name) {
        return Err(fault(SiteFault::Name));
    }
    match revision {
        Some(rev) => {
            let old = current(manager, &site.name, rev)?;
            publish(op.manager, Some(op), site, Some(&old), SiteAction::Saved, link)
        }
        None if store::settings(manager, &site.name).symlink_metadata().is_ok() => Err(fault(SiteFault::NameTaken)),
        None => publish(op.manager, Some(op), site, None, SiteAction::Created, link),
    }
}

pub(super) fn bind(manager: &Manager, site: &IssueSite, id: &str, domains: &[String]) -> Result<BindOutcome, ManageError> {
    let old = match current(manager, &site.name, site.revision) {
        Err(ManageError::Conflict | ManageError::NotFound) => return Ok(BindOutcome::Conflict),
        result => result?,
    };
    if !old.enabled || old.settings.http != Some(80) || old.settings.https.is_some() || old.settings.domains.iter().any(|d| !domains.contains(&domain_key(d))) {
        return Ok(BindOutcome::Conflict);
    }
    let mut settings = old.settings.clone();
    clear(&mut settings.users);
    settings.https = Some(SiteTls {
        port: site.port,
        cert: CertRef::Rokan { id: id.into() },
        redirect: site.redirect,
        hsts: site.hsts,
        http2: site.http2,
    });
    publish(manager, None, settings, Some(&old), SiteAction::Saved, None)?;
    Ok(BindOutcome::Bound)
}

fn cleanup_root(path: &Path) {
    let _ = under_parent(path, |p| {
        if p.symlink_metadata()?.is_dir() {
            let _ = fs::remove_file(p.join("index.html"));
            fs::remove_dir(p)?;
        }
        Ok(())
    });
}

fn unmounted(manager: &Manager, path: &Path) -> bool {
    let Ok(data) = fs::read(manager.proc.join("self/mountinfo")) else {
        return false;
    };
    let mut encoded = Vec::new();
    for &byte in path.as_os_str().as_encoded_bytes() {
        if matches!(byte, b' ' | b'\t' | b'\n' | b'\\') {
            encoded.extend(format!("\\{byte:03o}").bytes())
        } else {
            encoded.push(byte)
        }
    }
    let mut seen = false;
    for line in data.split(|b| *b == b'\n').filter(|s| !s.is_empty()) {
        let Some(mount) = line.split(|b| *b == b' ').nth(4) else { return false };
        if !mount.starts_with(b"/")
            || !line.windows(3).any(|s| s == b" - ")
            || mount.strip_prefix(encoded.as_slice()).is_some_and(|s| s.is_empty() || s.starts_with(b"/"))
        {
            return false;
        }
        seen = true;
    }
    seen
}

fn separate(reference: &str, root: &Path) -> bool {
    let mut path = Path::new(reference);
    if !path.is_absolute() || reference.contains('$') {
        return false;
    }
    let mut missing = PathBuf::new();
    loop {
        match path.canonicalize() {
            Ok(real) => {
                let resolved = real.join(missing);
                return !resolved.starts_with(root) && !root.starts_with(&resolved);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && path.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) => {
                let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                    return false;
                };
                missing = Path::new(name).join(missing);
                path = parent;
            }
            _ => return false,
        }
    }
}

fn delete_root(manager: &Manager, stored: &StoredSite) -> Result<Option<ApplyOutcome>, ManageError> {
    let path = manager.www.join(&stored.settings.name);
    if !stored.owns_root || stored.settings.root.as_deref().map(Path::new) != Some(&path) {
        return Ok(None);
    }
    let mounted = Some(ApplyOutcome::RootMounted);
    let Ok(parent) = trusted(&manager.www) else { return Ok(mounted) };
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(meta) => meta,
        _ => return Ok(mounted),
    };
    if !meta.is_dir() || meta.dev() != parent.metadata().map_err(file_error)?.dev() {
        return Ok(mounted);
    }
    let real = path.canonicalize().map_err(file_error)?;
    let scan = nginx::scan(manager);
    if scan.read != rokan_collect::manage::NginxRead::Read
        || !scan.roots.iter().all(|r| separate(r, &real))
        || !store::all(manager).is_ok_and(|sites| {
            sites
                .iter()
                .all(|s| (s.enabled || s.settings.custom.is_empty()) && s.settings.root.as_deref().is_none_or(|r| separate(r, &real)))
        })
    {
        return Ok(Some(ApplyOutcome::RootReferenced));
    }
    if !unmounted(manager, &real) || (real != path && !unmounted(manager, &path)) {
        return Ok(mounted);
    }
    under_parent(&path, |p| fs::remove_dir_all(p)).map_err(file_error)?;
    Ok(None)
}

pub(crate) fn state(op: &mut Operation<'_>, name: &str, revision: u64, change: SiteChange, link: Option<&SshLink>) -> Reply {
    let manager = op.manager;
    let _guard = apply::lock(manager)?;
    let mut old = current(manager, name, revision)?;
    let file = store::file(&old);
    let settings = store::settings(manager, name);
    let history = store::history(manager, name);
    match change {
        SiteChange::Detach | SiteChange::Delete { .. } => {
            let has_history = match trusted(&history) {
                Ok(_) => true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(e) => return Err(file_error(e)),
            };
            let mut outcome = if change == SiteChange::Detach {
                under_parent(&settings, |p| fs::remove_file(p)).map_err(file_error)?;
                super::files::sync_parent(&settings).map_err(file_error)?;
                manager.stats.forget(&manager.directory, name, false)?;
                ApplyOutcome::Applied
            } else {
                let mut edits = vec![];
                if old.enabled {
                    if file.exists()
                        && (!file.symlink_metadata().map_err(file_error)?.is_file() || apply::digest(&fs::read(&file).map_err(file_error)?) != old.digest)
                    {
                        return Err(ManageError::Conflict);
                    }
                    stats_format(manager, &nginx::scan(manager), &file, false, &mut edits)?;
                    edits.push(Edit::Remove { path: file });
                }
                let path = auth(manager, name);
                if path.exists() {
                    edits.push(Edit::Remove { path });
                }
                apply::locked(manager, Kind::Form, edits, &[], vec![Edit::Remove { path: settings }], || {
                    manager.stats.forget(&manager.directory, name, true)
                })?
            };
            if has_history {
                under_parent(&history, |p| fs::remove_dir_all(p)).map_err(file_error)?;
            }
            if change == (SiteChange::Delete { root: true })
                && let Some(reason) = delete_root(manager, &old)?
            {
                outcome = reason;
            }
            applied(
                outcome,
                None,
                sync_ban(manager, &old, old.settings.ban.is_some(), false, link, change == SiteChange::Detach),
            )
        }
        SiteChange::Disable if old.enabled => {
            let bytes = fs::read(&file).map_err(file_error)?;
            if apply::digest(&bytes) != old.digest {
                return Err(ManageError::Conflict);
            }
            old.enabled = false;
            old.revision = revision.checked_add(1).ok_or(ManageError::Invalid)?;
            let metadata = store::snapshot(manager, &old, SiteAction::Disabled, bytes)?;
            let mut edits = Vec::new();
            stats_format(manager, &nginx::scan(manager), &file, false, &mut edits)?;
            edits.push(Edit::Remove { path: file });
            let outcome = apply::locked(manager, Kind::Form, edits, &[], metadata, || Ok(()))?;
            manager.stats.update(&old);
            store::prune(manager, name);
            applied(
                outcome,
                Some(old.revision),
                sync_ban(manager, &old, old.settings.ban.is_some(), false, link, false),
            )
        }
        SiteChange::Restore { version } => {
            if !store::versions(manager, name)?.iter().any(|v| v.id == version) {
                return Err(ManageError::Invalid);
            }
            let mut site = StoredSite::decode(&fs::read(history.join(version).join("settings.json")).map_err(file_error)?)?.settings;
            site.users.clone_from(&old.settings.users);
            clear(&mut site.users);
            publish(op.manager, Some(op), site, Some(&old), SiteAction::Restored, link)
        }
        SiteChange::Enable | SiteChange::Overwrite if old.enabled == (change == SiteChange::Overwrite) => {
            let mut site = old.settings.clone();
            clear(&mut site.users);
            publish(
                op.manager,
                Some(op),
                site,
                Some(&old),
                if old.enabled { SiteAction::Overwritten } else { SiteAction::Enabled },
                link,
            )
        }
        _ => Err(ManageError::Invalid),
    }
}
