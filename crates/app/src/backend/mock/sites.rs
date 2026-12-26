//! In-memory management fixtures keep each host and its history independent.
//! Never retain credential inputs. The showcase uses synthetic certificate
//! metadata and configuration text instead of parsing PEM or running nginx.
//! Daily traffic uses units of 440 requests and 100 page views. Split cumulative
//! totals at hour boundaries for additive counts. Visitors and IPs can recur
//! across hours, so each active hour rounds up independently.

use super::{
    MockBackend,
    manage::{Fixture, data},
};
use rokan_core::collect::{manage::*, sites::*, stats::*};
use rokan_core::ssh::ManageFault;
use std::collections::HashMap;
use uuid::Uuid;

pub(super) struct Sites {
    overview: SiteOverview,
    stats_settings: StatsSettings,
    details: HashMap<String, SiteDetail>,
    versions: HashMap<String, SiteSettings>,
    files: HashMap<String, SiteFile>,
    backups: HashMap<String, String>,
    install: Vec<InstallChunk>,
    failure: Option<ManageError>,
    #[cfg(test)]
    debug: String,
}

fn now() -> u64 {
    crate::monitor::now() / 1000
}

fn sample(name: &str, kind: SiteType) -> SiteSettings {
    SiteSettings {
        name: name.into(),
        kind,
        domains: vec![name.into()],
        http: Some(80),
        https: None,
        proxies: vec![],
        root: None,
        index: vec![],
        redirect: None,
        rules: vec![],
        users: vec![],
        limit: None,
        origin: None,
        ban: None,
        custom: String::new(),
        stats: true,
    }
}

fn statistics(weight: u64, range: StatsRange) -> SiteStats {
    let (first, last) = match range {
        StatsRange::Today => (0, 0),
        StatsRange::Yesterday => (1, 1),
        StatsRange::Last7 => (6, 0),
        StatsRange::Last30 => (29, 0),
    };
    let today = now() as i64;
    let date = |ago: i64| {
        jiff::Timestamp::from_second(today - ago * 86400)
            .unwrap()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date()
            .to_string()
    };
    let hourly = first == last;
    let hours = [6, 4, 3, 2, 3, 5, 8, 13, 21, 32, 38, 35, 29, 31, 36, 42, 38, 33, 30, 32, 37, 31, 22, 12];
    let day = hours.iter().sum::<u64>();
    let traffic = [(14, 148), (12, 84), (15, 105), (13, 91), (16, 128), (11, 88), (15, 120)];
    let mut series = Vec::new();
    let mut units = 0;
    let mut errors = 0;
    for ago in (last..=first).rev() {
        let (volume, failures) = traffic[ago as usize % traffic.len()];
        units += volume * weight;
        errors += failures * weight;
        let mut start = 0;
        let mut push = |label, span: u64| {
            let end = start + span;
            let share = |n| (n * end / day - n * start / day) * weight;
            let distinct = |n: u64| (n * span).div_ceil(day) * weight;
            let requests = share(volume * 440);
            series.push(StatsPoint {
                label,
                requests,
                pv: share(volume * 100),
                uv: distinct(volume * 21),
                ips: distinct(volume * 16),
                bytes_out: requests * 15000,
                errors: share(failures),
            });
            start = end;
        };
        if hourly {
            for (hour, n) in hours.into_iter().enumerate() {
                push(format!("{hour:02}"), n);
            }
        } else {
            push(date(ago), day);
        }
    }
    let requests = units * 440;
    let totals = StatsTotals {
        requests,
        pv: units * 100,
        uv: units * 21,
        ips: units * 16,
        bytes_out: requests * 15000,
        bytes_in: requests * 640,
        s2xx: requests - units * 26 - errors,
        s3xx: units * 26,
        s4xx: errors - units,
        s5xx: units,
        spiders: units * 26,
    };
    let value = |text: &str| StatsKey::Value { text: text.into() };
    let rows = |entries: Vec<(StatsKey, u64)>| {
        entries
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .map(|(key, count)| StatsRow {
                key,
                count,
                bytes: count * 15000,
            })
            .collect()
    };
    let countries = [
        ("US", 5, 24),
        ("CN", 4, 19),
        ("JP", 2, 13),
        ("DE", 2, 9),
        ("GB", 1, 8),
        ("SG", 1, 7),
        ("FR", 1, 5),
        ("CA", 1, 4),
        ("AU", 1, 4),
        ("IN", 1, 3),
        ("KR", 1, 2),
        ("", 1, 2),
    ]
    .into_iter()
    .filter(|_| units > 0)
    .map(|(code, visitors, pv)| CountryRow {
        code: (!code.is_empty()).then(|| code.into()),
        visitors: visitors * units,
        pv: pv * units,
    })
    .collect();
    let mut slow = Vec::new();
    let mut paths = Vec::new();
    for (path, hits, avg_ms, max_ms) in [
        ("/", 86, 28, 189),
        ("/pricing", 56, 53, 401),
        ("/docs/getting-started", 46, 31, 189),
        ("/blog/2026-release", 38, 45, 308),
        ("/login", 34, 118, 604),
        ("/docs/api", 30, 205, 826),
        ("/about", 26, 24, 108),
        ("/docs/install", 20, 223, 923),
        ("/search", 16, 508, 1872),
        ("/api/orders", 10, 824, 3521),
    ] {
        let count = hits * units;
        paths.push((value(path), count));
        if count >= 5 {
            slow.push(SlowRow {
                path: path.into(),
                count,
                avg_ms,
                max_ms,
            });
        }
    }
    slow.sort_by_key(|row| std::cmp::Reverse(row.avg_ms));
    paths.push((StatsKey::Other, 78 * units));
    SiteStats {
        from: date(first),
        to: date(last),
        hourly,
        series,
        countries,
        geo: GeoState::Ready { month: date(0)[..7].into() },
        paths: rows(paths),
        referrers: rows(vec![
            (StatsKey::Direct, 45 * units),
            (value("www.google.com"), 20 * units),
            (value("github.com"), 9 * units),
            (value("news.ycombinator.com"), 6 * units),
            (value("bing.com"), 4 * units),
            (value("t.co"), 3 * units),
            (value("duckduckgo.com"), 2 * units),
            (StatsKey::Other, 11 * units),
        ]),
        ips: rows(vec![
            (value("203.0.113.17"), 9 * units),
            (value("198.51.100.4"), 7 * units),
            (value("192.0.2.18"), 6 * units),
            (value("203.0.113.22"), 5 * units),
            (value("192.0.2.43"), 4 * units),
            (value("198.51.100.38"), 3 * units),
            (value("203.0.113.26"), 2 * units),
            (value("192.0.2.11"), units),
        ]),
        clients: rows(vec![
            (value("Chrome / macOS"), 136 * units),
            (value("Safari / iOS"), 98 * units),
            (value("Chrome / Windows"), 84 * units),
            (value("Chrome / Android"), 48 * units),
            (value("Firefox / Linux"), 32 * units),
            (value("Safari / macOS"), 16 * units),
        ]),
        spiders: rows(vec![
            (value("Googlebot"), 16 * units),
            (value("bingbot"), 5 * units),
            (value("GPTBot"), 3 * units),
            (value("Baiduspider"), 2 * units),
        ]),
        statuses: rows(vec![
            (value("200"), totals.s2xx),
            (value("304"), 18 * units),
            (value("301"), 8 * units),
            (value("404"), totals.s4xx - 2 * units),
            (value("403"), 2 * units),
            (value("502"), totals.s5xx),
        ]),
        totals,
        slow,
        dropped: weight,
        earliest: (weight > 0).then(|| date(29)),
    }
}

fn binding(id: &str) -> CertRef {
    CertRef::Rokan { id: id.into() }
}
fn uploaded(id: &str) -> RokanCert {
    RokanCert {
        incomplete: false,
        id: id.into(),
        origin: CertOrigin::Uploaded,
        issued: None,
        public: true,
        used_by: vec![],
    }
}

impl Sites {
    pub(super) fn new(index: usize, certs: Option<&mut CertList>) -> Self {
        let installer = Some(match index {
            4 => Installer::Dnf,
            6 => Installer::Pacman,
            _ => Installer::Apt,
        });
        let status = match index {
            0 | 6 => NginxStatus::Running,
            4 => NginxStatus::Absent { installer },
            _ => NginxStatus::Unmanaged {
                reason: Unmanaged::OtherConfig {
                    path: "/usr/local/nginx/conf/nginx.conf".into(),
                },
            },
        };
        let installed = index != 4;
        let mut state = Self {
            stats_settings: StatsSettings { retention_days: 30 },
            overview: SiteOverview {
                installer,
                nginx_source: installed.then_some(if index == 0 { PackageSource::Official } else { PackageSource::System }),
                include: IncludeState::Present,
                status,
                version: installed.then(|| "1.30.8".into()),
                directory: (index == 0).then(|| "/etc/nginx/conf.d".into()),
                read: if installed { NginxRead::Read } else { NginxRead::Absent },
                broken: None,
                pending: Pending::None,
                selinux: Selinux::Off,
                worker_group: installed,
                realip: installed,
                sites: vec![],
            },
            details: HashMap::new(),
            versions: HashMap::new(),
            files: HashMap::new(),
            backups: HashMap::new(),
            install: vec![InstallChunk::Idle],
            failure: None,
            #[cfg(test)]
            debug: String::new(),
        };
        if !installed {
            return state;
        }
        let file = "/etc/nginx/sites-available/default";
        state.file(
            file,
            "server { listen 80 default_server; server_name _; root /var/www/html; }\n",
            vec!["_".into()],
        );
        state.file(
            "/etc/nginx/nginx.conf",
            "user www-data;\nhttp { include /etc/nginx/conf.d/*.conf; include /etc/nginx/sites-enabled/*; }\n",
            vec![],
        );
        state.overview.sites.push(SiteRow {
            name: None,
            kind: None,
            condition: SiteCondition::Enabled,
            revision: None,
            domains: vec!["_".into()],
            listen: vec!["80".into()],
            tls: None,
            target: Some("/var/www/html".into()),
            file: file.into(),
            line: 1,
            siblings: vec![],
            access_log: None,
        });
        if index == 6 {
            state.overview.include = IncludeState::Needed {
                path: "/etc/nginx/nginx.conf".into(),
                line: "include /etc/nginx/conf.d/*.conf;".into(),
            };
            state.file("/etc/nginx/nginx.conf", "http {}\n", vec![]);
        }
        let Some(list) = certs else { return state };
        let cert = &mut list.certs[1];
        let id = "3f9a61c2";
        cert.rokan = Some(uploaded(id));
        cert.binding = Some(binding(id));
        cert.paths = vec![format!("/etc/nginx/rokan/certs/{id}/fullchain.pem")];
        let mut proxy = sample("api.example.com", SiteType::Proxy);
        proxy.proxies.push(SiteProxy {
            path: "/".into(),
            target: "http://127.0.0.1:8080".into(),
            websocket: true,
        });
        proxy.https = Some(SiteTls {
            port: 443,
            cert: binding(id),
            redirect: true,
            hsts: false,
            http2: true,
        });
        let mut docs = sample("docs.example.com", SiteType::Static);
        docs.root = Some("/var/www/docs.example.com".into());
        docs.index = vec!["index.html".into(), "index.htm".into()];
        let mut old = sample("old.example.net", SiteType::Redirect);
        old.stats = false;
        old.redirect = Some(SiteRedirect {
            target: "https://example.com".into(),
            permanent: true,
            keep_path: true,
        });
        for site in [proxy, docs, old] {
            let enabled = site.kind != SiteType::Redirect;
            state.update(site, enabled, SiteAction::Created, list);
        }
        state.bindings(list);
        state
    }

    fn stats_weight(&self, site: Option<&str>) -> Result<u64, ManageError> {
        if let Some(name) = site
            && !self.details.contains_key(name)
        {
            return Err(ManageError::NotFound);
        }
        Ok(self
            .details
            .keys()
            .filter(|name| site.is_none_or(|s| s == *name))
            .map(|name| match name.as_str() {
                "api.example.com" => 3,
                "docs.example.com" => 2,
                _ => 0,
            })
            .sum())
    }

    fn bindings(&mut self, list: &mut CertList) {
        for cert in &mut list.certs {
            if let Some(info) = &mut cert.rokan {
                info.used_by = self
                    .details
                    .values()
                    .filter(|d| d.settings.https.as_ref().is_some_and(|tls| Some(&tls.cert) == cert.binding.as_ref()))
                    .map(|d| d.settings.name.clone())
                    .collect();
                info.used_by.sort();
            }
        }
        for row in &mut self.overview.sites {
            if let Some(tls) = &mut row.tls
                && let Some(cert) = list.certs.iter().find(|c| c.binding == tls.cert)
            {
                tls.not_before = Some(cert.not_before);
                tls.not_after = Some(cert.not_after);
                tls.path = cert.paths.first().cloned().unwrap_or_default();
            }
        }
    }

    fn file(&mut self, path: &str, content: &str, sites: Vec<String>) {
        self.files.insert(
            path.into(),
            SiteFile {
                path: path.into(),
                content: content.into(),
                sites,
                digest: Uuid::new_v4().to_string(),
                backups: vec![],
            },
        );
    }

    fn update(&mut self, mut site: SiteSettings, enabled: bool, action: SiteAction, list: &mut CertList) -> u64 {
        for user in &mut site.users {
            user.password = None;
        }
        let name = site.name.clone();
        let old = self.details.remove(&name);
        let revision = old.as_ref().map_or(1, |s| s.revision + 1);
        let mut history = old.map(|s| s.history).unwrap_or_default();
        let id = Uuid::new_v4().to_string();
        self.versions.insert(id.clone(), site.clone());
        history.insert(0, SiteVersion { id, at: now(), action });
        if history.len() > 5
            && let Some(last) = history.pop()
        {
            self.versions.remove(&last.id);
        }
        let file = format!("/etc/nginx/conf.d/rokan-{name}.conf");
        let listen: Vec<_> = site
            .http
            .into_iter()
            .chain(site.https.as_ref().map(|t| t.port))
            .map(|p| p.to_string())
            .collect();
        let config = format!(
            "# Generated by Rokan\nserver {{\n    listen {};\n    server_name {};\n{}\n}}\n",
            listen.join(";\n    listen "),
            site.domains.join(" "),
            site.custom
        );
        let tls = site.https.as_ref().map(|t| SiteTlsInfo {
            cert: Some(t.cert.clone()),
            path: String::new(),
            not_before: None,
            not_after: None,
        });
        self.overview.sites.retain(|r| r.name.as_ref() != Some(&name));
        self.overview.sites.push(SiteRow {
            name: Some(name.clone()),
            kind: Some(site.kind),
            condition: if enabled { SiteCondition::Enabled } else { SiteCondition::Disabled },
            revision: Some(revision),
            domains: site.domains.clone(),
            listen,
            tls,
            target: site
                .proxies
                .first()
                .map(|p| p.target.clone())
                .or_else(|| site.root.clone())
                .or_else(|| site.redirect.as_ref().map(|r| r.target.clone())),
            file,
            line: 1,
            siblings: vec![],
            access_log: Some(format!("/var/log/nginx/rokan-{name}.access.log")),
        });
        let owns_root = site.root == Some(format!("/var/www/{name}"));
        self.details.insert(
            name,
            SiteDetail {
                settings: site,
                revision,
                enabled,
                owns_root,
                config,
                history,
            },
        );
        self.bindings(list);
        revision
    }

    fn save(&mut self, site: SiteSettings, revision: Option<u64>, list: &mut CertList) -> Result<u64, ManageError> {
        site.validate().map_err(|fault| ManageError::Site { fault })?;
        let old = self.details.get(&site.name);
        if revision.is_none() && old.is_some() {
            return Err(ManageError::Site { fault: SiteFault::NameTaken });
        }
        if old.map(|s| s.revision) != revision {
            return Err(ManageError::Conflict);
        }
        if old.is_some_and(|s| s.settings.kind != site.kind) {
            return Err(ManageError::Invalid);
        }
        if site
            .https
            .as_ref()
            .is_some_and(|t| !list.certs.iter().any(|c| c.binding.as_ref() == Some(&t.cert)))
        {
            return Err(ManageError::Site { fault: SiteFault::Cert });
        }
        Ok(self.update(
            site,
            old.is_none_or(|s| s.enabled),
            if revision.is_none() { SiteAction::Created } else { SiteAction::Saved },
            list,
        ))
    }

    fn change(&mut self, name: String, revision: u64, change: SiteChange, list: &mut CertList) -> Result<Option<u64>, ManageError> {
        let old = self.details.get(&name).ok_or(ManageError::NotFound)?;
        if old.revision != revision {
            return Err(ManageError::Conflict);
        }
        let mut settings = old.settings.clone();
        let mut enabled = old.enabled;
        let action = match change {
            SiteChange::Enable => {
                enabled = true;
                SiteAction::Enabled
            }
            SiteChange::Disable => {
                enabled = false;
                SiteAction::Disabled
            }
            SiteChange::Overwrite => SiteAction::Overwritten,
            SiteChange::Restore { version } => {
                if !old.history.iter().any(|v| v.id == version) {
                    return Err(ManageError::NotFound);
                }
                settings = self.versions.get(&version).ok_or(ManageError::NotFound)?.clone();
                settings.users.clone_from(&old.settings.users);
                SiteAction::Restored
            }
            SiteChange::Detach | SiteChange::Delete { .. } => {
                let old = self.details.remove(&name).unwrap();
                for v in old.history {
                    self.versions.remove(&v.id);
                }
                if change == SiteChange::Detach {
                    let row = self
                        .overview
                        .sites
                        .iter_mut()
                        .find(|r| r.name.as_ref() == Some(&name))
                        .ok_or(ManageError::NotFound)?;
                    row.name = None;
                    row.revision = None;
                    row.kind = None;
                    row.condition = SiteCondition::Enabled;
                    let file = row.file.clone();
                    self.file(&file, &old.config, old.settings.domains);
                } else {
                    self.overview.sites.retain(|r| r.name.as_ref() != Some(&name));
                }
                self.bindings(list);
                return Ok(None);
            }
        };
        Ok(Some(self.update(settings, enabled, action, list)))
    }

    pub(super) fn package(
        &mut self,
        package: Package,
        action: PackageAction,
        security: &mut SecurityState,
        firewall: Option<&mut FirewallState>,
    ) -> Result<Vec<u8>, ManageError> {
        let installer = self.overview.installer.ok_or(ManageError::UNAVAILABLE)?;
        if (action == PackageAction::InstallWithUpgrade && installer != Installer::Pacman)
            || (package == Package::Firewalld && installer != Installer::Dnf)
            || (package == Package::Ufw && installer == Installer::Dnf)
        {
            return Err(ManageError::Invalid);
        }
        let checking = action == PackageAction::Check;
        let (installed, latest) = match package {
            Package::Nginx => {
                if !checking {
                    self.overview.status = NginxStatus::Running;
                    self.overview.version = Some("1.30.9".into());
                    if self.overview.nginx_source.is_none() {
                        self.overview.nginx_source = Some(PackageSource::Official);
                        self.overview.directory = Some("/etc/nginx/conf.d".into());
                        self.overview.read = NginxRead::Read;
                        self.overview.worker_group = true;
                        self.overview.realip = true;
                        self.file("/etc/nginx/nginx.conf", "http { include /etc/nginx/conf.d/*.conf; }", vec![]);
                    }
                }
                (self.overview.version.clone(), "1.30.9")
            }
            Package::Fail2ban { .. } => {
                let Fail2banState::Ready { version, .. } = &mut security.fail2ban else {
                    return Err(ManageError::UNAVAILABLE);
                };
                if !checking {
                    *version = "1.1.1".into();
                }
                (Some(version.clone()), "1.1.1")
            }
            Package::Ufw | Package::Firewalld => {
                let fw = firewall.ok_or(ManageError::UNAVAILABLE)?;
                let (kind, latest) = if package == Package::Ufw {
                    (FirewallKind::Ufw, "0.36.2")
                } else {
                    (FirewallKind::Firewalld, "2.3.1")
                };
                if !checking {
                    fw.kind = Some(kind);
                    fw.version = latest.into();
                }
                (fw.kind.as_ref().map(|_| fw.version.clone()), latest)
            }
            Package::WireGuard => (Some("1.0.20250521".into()), "1.0.20250521"),
        };
        let service = !checking && matches!(package, Package::Nginx | Package::Fail2ban { .. });
        let version = checking.then(|| {
            let available = (installer != Installer::Pacman && installed.as_deref() != Some(latest)).then(|| latest.into());
            PackageVersion {
                installed: if installer == Installer::Pacman { None } else { installed },
                available,
            }
        });
        self.install = vec![
            InstallChunk::Started { package, installer, action },
            InstallChunk::Done {
                installed: true,
                enabled: service,
                started: service,
                code: Some(0),
                failure: None,
                notes: vec![],
                version,
            },
        ];
        data(())
    }

    pub(super) fn apply(&mut self, request: ManageRequest, certs: Option<&mut CertList>) -> Result<Vec<u8>, ManageError> {
        use ManageRequest as R;
        #[cfg(test)]
        if matches!(request, R::CertUpload { .. }) {
            self.debug = format!("{request:?}");
        }
        if let Some(e) = self.failure.take() {
            return Err(e);
        }
        let outcome = if self.overview.status == NginxStatus::Stopped {
            ApplyOutcome::NotRunning
        } else {
            ApplyOutcome::Applied
        };
        let revision = match request {
            R::SiteStats { query } => return data(statistics(self.stats_weight(query.site.as_deref())?, query.range)),
            R::SiteStatsErrors { site, limit } => {
                let count = self.stats_weight(site.as_deref())? * 5;
                let time = crate::monitor::now() as i64;
                return data(
                    (0..count.min(u64::from(limit)))
                        .map(|i| {
                            let (path, status) = match i % 4 {
                                0 => ("/api/orders", 502),
                                1 => ("/admin", 403),
                                2 => ("/assets/icon.png", 404),
                                _ => ("/docs/install", 404),
                            };
                            StatsError {
                                at_ms: time - ((i + 1) * 82000) as i64,
                                ip: format!("203.0.113.{}", 17 + i),
                                method: "GET".into(),
                                path: path.into(),
                                status,
                                ua: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Version/18.0 Safari/605.1.15".into(),
                            }
                        })
                        .collect::<Vec<_>>(),
                );
            }
            R::SiteStatsSettings => return data(self.stats_settings),
            R::SiteStatsSettingsSave { settings } => {
                if !(1..=365).contains(&settings.retention_days) {
                    return Err(ManageError::Invalid);
                }
                self.stats_settings = settings;
                return data(());
            }
            R::SiteList => return data(&self.overview),
            R::SiteGet { name } => return data(self.details.get(&name).ok_or(ManageError::NotFound)?),
            R::SiteSave { site, revision, .. } => Some(self.save(site, revision, certs.ok_or(ManageError::UNAVAILABLE)?)?),
            R::SiteBanCleanup { name } => {
                if self.details.contains_key(&name) {
                    return Err(ManageError::Conflict);
                }
                return data(SiteApplied {
                    outcome: ApplyOutcome::Applied,
                    revision: None,
                    ban_pending: false,
                    ban_error: None,
                    added_self: None,
                });
            }
            R::SiteState { name, revision, change, .. } => self.change(name, revision, change, certs.ok_or(ManageError::UNAVAILABLE)?)?,
            R::SiteRestore => {
                self.overview.pending = Pending::Restored { at: now() };
                return data(());
            }
            R::SiteFileRead { path } => return data(self.files.get(&path).ok_or(ManageError::NotFound)?),
            R::SiteFileWrite { path, digest, change } => {
                let file = self.files.get_mut(&path).ok_or(ManageError::NotFound)?;
                if file.digest != digest {
                    return Err(ManageError::Conflict);
                }
                let content = match change {
                    FileChange::Save { content } => content,
                    FileChange::Restore { backup } if file.backups.iter().any(|v| v.id == backup) => {
                        self.backups.get(&backup).ok_or(ManageError::NotFound)?.clone()
                    }
                    _ => return Err(ManageError::NotFound),
                };
                let id = Uuid::new_v4().to_string();
                self.backups.insert(id.clone(), std::mem::replace(&mut file.content, content));
                file.backups.insert(0, FileBackup { id, at: now() });
                if file.backups.len() > 5
                    && let Some(last) = file.backups.pop()
                {
                    self.backups.remove(&last.id);
                }
                file.digest = Uuid::new_v4().to_string();
                None
            }
            R::CertUpload { id, .. } => {
                let list = certs.ok_or(ManageError::UNAVAILABLE)?;
                let id = if let Some(id) = id {
                    let c = list.certs.iter_mut().find(|c| c.binding == Some(binding(&id))).ok_or(ManageError::NotFound)?;
                    c.rokan = Some(uploaded(&id));
                    c.fingerprint = Uuid::new_v4().to_string();
                    c.not_after = now() + 365 * 86400;
                    id
                } else {
                    let id = Uuid::new_v4().simple().to_string();
                    list.certs.push(Cert {
                        dns_names: None,
                        names: vec!["docs.example.com".into()],
                        issuer: "ZeroSSL ECC Domain Secure Site CA".into(),
                        not_before: now(),
                        not_after: now() + 340 * 86400,
                        serial: "01".into(),
                        fingerprint: Uuid::new_v4().to_string(),
                        key: "ECDSA P-256".into(),
                        paths: vec![format!("/etc/nginx/rokan/certs/{id}/fullchain.pem")],
                        binding: Some(binding(&id)),
                        rokan: Some(uploaded(&id)),
                        certbot: None,
                        sites: vec![],
                    });
                    id
                };
                self.bindings(list);
                return data(CertStored { id, outcome });
            }
            R::CertDelete { id } => {
                let list = certs.ok_or(ManageError::UNAVAILABLE)?;
                let index = list.certs.iter().position(|c| c.binding == Some(binding(&id))).ok_or(ManageError::NotFound)?;
                if let Some(info) = &list.certs[index].rokan
                    && !info.used_by.is_empty()
                {
                    return Err(ManageError::InUse { sites: info.used_by.clone() });
                }
                list.certs.remove(index);
                return data(());
            }
            R::NginxInclude if matches!(self.overview.include, IncludeState::Needed { .. }) => {
                self.overview.include = IncludeState::Present;
                self.overview.directory = Some("/etc/nginx/conf.d".into());
                self.file("/etc/nginx/nginx.conf", "http { include /etc/nginx/conf.d/*.conf; }", vec![]);
                return data(IncludeResult {
                    backup: "/etc/nginx/rokan/backup/nginx.conf.1796220120".into(),
                });
            }
            R::SelinuxAllow if self.overview.selinux == Selinux::Blocked => {
                self.overview.selinux = Selinux::Allowed;
                return data(());
            }
            _ => return Err(ManageError::Invalid),
        };
        data(SiteApplied {
            outcome,
            revision,
            ban_pending: false,
            ban_error: None,
            added_self: None,
        })
    }
}

impl Fixture {
    pub(super) fn install_view(&self) -> Result<Vec<(tokio::time::Instant, Vec<u8>)>, ManageFault> {
        let state = self.sites.as_ref().ok_or(ManageFault::Unavailable)?;
        state
            .install
            .iter()
            .map(|chunk| Ok((tokio::time::Instant::now(), data(chunk).map_err(|_| ManageFault::Invalid)?)))
            .collect()
    }
}

impl MockBackend {
    #[cfg(test)]
    pub(crate) fn fail_package_result(&self, host: Uuid) {
        let mut state = self.lock();
        let sites = state.management.get_mut(&host).unwrap().sites.as_mut().unwrap();
        let Some(InstallChunk::Done { failure, code, .. }) = sites.install.last_mut() else {
            panic!()
        };
        *failure = Some(InstallFailure::Other);
        *code = Some(1);
    }
    pub fn fail_site(&self, host: Uuid, error: ManageError) {
        self.lock().management.get_mut(&host).unwrap().sites.as_mut().unwrap().failure = Some(error);
    }
    pub fn set_sites(&self, host: Uuid, overview: SiteOverview) {
        self.lock().management.get_mut(&host).unwrap().sites.as_mut().unwrap().overview = overview;
    }
    #[cfg(test)]
    pub(crate) fn sites(&self, host: Uuid) -> SiteOverview {
        self.lock().management[&host].sites.as_ref().unwrap().overview.clone()
    }
    #[cfg(test)]
    pub(crate) fn site_debug(&self, host: Uuid) -> String {
        self.lock().management[&host].sites.as_ref().unwrap().debug.clone()
    }
}

impl Fixture {
    pub(super) fn issue(&mut self, request: ManageRequest) -> Result<Vec<u8>, ManageError> {
        use ManageRequest as R;
        match request {
            r @ R::CertIssue { .. } => {
                if self.waiting.is_some() {
                    return Err(ManageError::Busy);
                }
                self.issue_id = Uuid::new_v4().simple().to_string();
                if let R::CertIssue {
                    domains,
                    validation: Validation::Dns,
                    ..
                } = &r
                {
                    let records = domains
                        .iter()
                        .enumerate()
                        .map(|(i, name)| DnsRecord {
                            name: if self.wrong_dns {
                                "_acme-challenge.other.org".into()
                            } else {
                                format!("_acme-challenge.{}", name.trim_start_matches("*."))
                            },
                            value: format!("example-{i}"),
                        })
                        .collect();
                    self.waiting = Some(r);
                    self.issue.send_replace(IssueState::WaitingDns {
                        records,
                        deadline: now() + 1200,
                    });
                } else if matches!(&r, R::CertIssue { site: Some(_), .. }) {
                    self.waiting = Some(r);
                    self.issue.send_replace(IssueState::Running { step: IssueStep::Probe });
                } else {
                    self.finish_issue(r)?;
                }
                data(self.issue_id.clone())
            }
            R::CertIssueContinue { id, abort } if id == self.issue_id => {
                if let Some(R::CertIssue {
                    site,
                    validation: Validation::Http,
                    ..
                }) = &mut self.waiting
                {
                    if !abort || site.take().is_none() {
                        return Err(ManageError::Invalid);
                    }
                    return data(());
                }
                let r = self.waiting.take().ok_or(ManageError::Invalid)?;
                if abort {
                    self.issue.send_replace(IssueState::Failed { reason: IssueFault::Aborted });
                } else {
                    self.finish_issue(r)?
                }
                data(())
            }
            R::CertIssueDeploy { cert } => {
                self.issue_id = Uuid::new_v4().simple().to_string();
                self.issue.send_replace(IssueState::Done {
                    cert,
                    staging: false,
                    bound: None,
                });
                data(self.issue_id.clone())
            }
            _ => Err(ManageError::Invalid),
        }
    }
    pub(super) fn finish_issue(&mut self, r: ManageRequest) -> Result<(), ManageError> {
        let ManageRequest::CertIssue {
            domains,
            validation,
            renew,
            site,
            staging,
            ..
        } = r
        else {
            return Err(ManageError::Invalid);
        };
        let cert = renew.unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let mut bound = None;
        if !staging {
            let (sites, list) = (
                self.sites.as_mut().ok_or(ManageError::UNAVAILABLE)?,
                self.certs.as_mut().ok_or(ManageError::UNAVAILABLE)?,
            );
            let mut meta = uploaded(&cert);
            meta.origin = CertOrigin::Issued;
            meta.issued = Some(IssuedMeta {
                validation,
                auto_renew: validation == Validation::Http,
                staging_account: false,
                last_attempt: Some(Attempt {
                    at: now(),
                    ok: true,
                    reason: None,
                }),
                next_attempt: None,
            });
            list.certs.retain(|c| c.binding != Some(binding(&cert)));
            list.certs.push(Cert {
                names: domains.clone(),
                dns_names: Some(domains),
                issuer: "Let's Encrypt".into(),
                not_before: now(),
                not_after: now() + 90 * 86400,
                serial: Uuid::new_v4().to_string(),
                fingerprint: Uuid::new_v4().to_string(),
                key: "ECDSA P-256".into(),
                paths: vec![format!("/etc/nginx/rokan/certs/{cert}/fullchain.pem")],
                binding: Some(binding(&cert)),
                rokan: Some(meta),
                certbot: None,
                sites: vec![],
            });
            if let Some(s) = site {
                bound = Some(BindOutcome::Conflict);
                if let Some(detail) = sites.details.get(&s.name) {
                    let mut settings = detail.settings.clone();
                    settings.https = Some(SiteTls {
                        port: s.port,
                        redirect: s.redirect,
                        hsts: s.hsts,
                        http2: s.http2,
                        cert: binding(&cert),
                    });
                    if sites.save(settings, Some(s.revision), list).is_ok() {
                        bound = Some(BindOutcome::Bound)
                    }
                }
            }
            sites.bindings(list);
        }
        self.issue.send_replace(IssueState::Done { cert, staging, bound });
        Ok(())
    }
}
