//! Management has its own showcase so the production host names and agent states do
//! not change other screenshots. The old agent stays old across automatic update attempts. Fixtures change only in memory, separately per host.
//! Seed firewall comments once when this app resolves its settings, before
//! another mock can change the process language or a user edits the rules.
//! shortcut: next runs are fixed screenshot times, and any other schedule the editor can build gets placeholder daily
//! runs so it can be tried; compute real runs if the mock needs exact previews.

use super::{AgentInfo, Installed, MockAgent, SHOWCASE_HOSTS, State};
use rokan_core::collect::{manage::*, sites::Installer};
use rokan_core::ssh::ManageFault;

const NOW: u64 = 1_795_932_120;
const LOG: &str = "2026/11/29 13:20:14 [warn] 1190#1190: *87811 an upstream response is buffered to a temporary file\n2026/11/29 14:01:12 [info] 1190#1190: *88395 client 198.51.100.77 closed keepalive connection\n2026/11/29 14:01:58 [error] 1190#1190: *88411 upstream timed out (110: Connection timed out) while reading response header from upstream\n";

impl State {
    pub(super) fn initialize_firewalls(&mut self, language: &str) {
        for i in [0, 4] {
            if let Some(fixture) = self.management.get_mut(&SHOWCASE_HOSTS[i])
                && fixture.sites.is_some()
            {
                fixture.firewall.get_or_insert_with(|| firewall(i == 4, language));
            }
        }
    }

    pub(super) fn management(&mut self) {
        self.showcase();
        use rokan_bench::Item::*;
        self.bench_results[0].outcome.network = super::demo_network(1282.4, 570.1, false);
        for (id, connection, single, score) in [(6, SHOWCASE_HOSTS[1], 690, 1302.0), (7, uuid::Uuid::nil(), 1000, 2960.0)] {
            let mut outcome = super::demo_bench(&[Cpu, Memory, Disk], rokan_bench::BENCH_VERSION, single, score);
            if connection == SHOWCASE_HOSTS[1] {
                outcome.disk = rokan_bench::Disk::Skipped(rokan_bench::Skip::Network);
            } else {
                outcome.network = super::demo_network(885.7, 241.3, true);
            }
            self.bench_results.insert(
                1,
                rokan_core::vault::secrets::BenchResult {
                    id,
                    connection,
                    at: super::NOW - (8 - id) * 14400,
                    outcome,
                    info: super::demo_info(connection),
                },
            );
        }
        let arch = SHOWCASE_HOSTS[6];
        self.connections[6].name = "arch-web-01".into();
        let fixture = self.management.entry(arch).or_default();
        fixture.sites = Some(super::sites::Sites::new(6, None));
        fixture.security.installer = Some(Installer::Pacman);
        fixture.firewall = Some(FirewallState {
            installer: Some(Installer::Pacman),
            ..Default::default()
        });
        self.monitor(arch).agent = Some(MockAgent {
            probe: Ok(Some(AgentInfo::linux(Installed::Running))),
            install: Ok(()),
            root_check: Ok(()),
            upgrade: Ok(()),
            uninstall: Ok(()),
            past: None,
        });
        let host = SHOWCASE_HOSTS[5];
        self.management.entry(host).or_default().sites = Some(super::sites::Sites::new(5, None));
        self.monitor(host).agent = Some(MockAgent {
            probe: Ok(Some(AgentInfo::linux(Installed::Running))),
            install: Ok(()),
            root_check: Ok(()),
            upgrade: Ok(()),
            uninstall: Ok(()),
            past: None,
        });
        for (i, name) in ["prod-web-01", "prod-db-01", "test-api-01", "nas-home", "test-worker-01"]
            .into_iter()
            .enumerate()
        {
            let host = SHOWCASE_HOSTS[i];
            self.connections[i].name = name.into();
            self.connections[i].user = if i == 3 { "admin" } else { "deploy" }.into();
            let installed = match i {
                1 => Installed::Absent,
                2 => Installed::Outdated,
                _ => Installed::Running,
            };
            if i == 0 || i == 4 {
                let fixture = self.management.entry(host).or_default();
                fixture.security.installer = Some(if i == 4 { Installer::Dnf } else { Installer::Apt });
                fixture.seed_sites(i);
            }
            if i == 4 {
                self.management.entry(host).or_default().user_unavailable = true;
            }
            if i == 3 {
                self.monitor(host).script = super::MockMonitor::SlowDemo;
            }
            let info = AgentInfo::linux(installed);
            self.monitor(host).agent = Some(MockAgent {
                probe: Ok((i != 3).then_some(info)),
                install: Ok(()),
                root_check: Ok(()),
                upgrade: if i == 2 { Err(super::AgentFault::Other) } else { Ok(()) },
                uninstall: Ok(()),
                past: None,
            });
        }
        self.seed_plugins();
    }
}

fn denied() -> ManageError {
    ManageError::Failed {
        message: "Permission denied".into(),
    }
}

fn services() -> Vec<Service> {
    [
        ("nginx", "A high performance web server and a reverse proxy server"),
        ("docker", "Docker Application Container Engine"),
        ("ssh", "OpenBSD Secure Shell server"),
        ("cron", "Regular background program processing daemon"),
        ("fail2ban", "Fail2Ban Service"),
        ("systemd-journald", "Journal Service"),
        ("systemd-resolved", "Network Name Resolution"),
        ("ufw", "Uncomplicated firewall"),
        ("unattended-upgrades", "Unattended Upgrades Shutdown"),
        ("certbot", "Certbot"),
        ("syncthing", "Syncthing - Open Source Continuous File Synchronization"),
        ("backup-upload", "Upload nightly backup to object storage"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (name, description))| {
        let (active, sub) = match name {
            "fail2ban" => ("failed", "failed"),
            "ufw" => ("active", "exited"),
            "certbot" | "backup-upload" => ("inactive", "dead"),
            _ => ("active", "running"),
        };
        let state = match name {
            "certbot" | "systemd-journald" => "static",
            "backup-upload" => "disabled",
            _ => "enabled",
        };
        Service {
            scope: if i < 10 { Scope::System } else { Scope::User },
            unit: format!("{name}.service"),
            active: active.into(),
            sub: sub.into(),
            unit_file_state: state.into(),
            description: description.into(),
        }
    })
    .collect()
}

fn windows_services() -> Vec<Service> {
    [
        ("Spooler", "Print Spooler", "running", "enabled"),
        ("sshd", "OpenSSH SSH Server", "running", "enabled"),
        ("wuauserv", "Windows Update", "dead", "manual"),
    ]
    .map(|(unit, description, sub, state)| Service {
        scope: Scope::System,
        unit: unit.into(),
        active: if sub == "running" { "active" } else { "inactive" }.into(),
        sub: sub.into(),
        unit_file_state: state.into(),
        description: description.into(),
    })
    .into()
}

fn journal(unit: Option<&str>) -> Vec<JournalEntry> {
    [
        ("ssh", 6, 20388, "Accepted publickey for deploy from 198.51.100.77 port 52110 ssh2"),
        ("CRON", 6, 20402, "(deploy) CMD (/opt/app/bin/sync-orders.sh >> /var/log/app/sync.log 2>&1)"),
        (
            "fail2ban",
            3,
            20431,
            "ERROR Failed during configuration: Have not found any log file for sshd jail",
        ),
        ("fail2ban", 4, 1, "fail2ban.service: Failed with result 'exit-code'."),
        (
            "nginx",
            6,
            1184,
            "Started nginx.service - A high performance web server and a reverse proxy server.",
        ),
        ("nginx", 3, 1190, "[error] upstream timed out (110: Connection timed out)"),
        ("nginx", 3, 1190, "[error] no live upstreams while connecting to upstream"),
        ("nginx", 4, 1190, "[warn] upstream server temporarily disabled"),
    ]
    .into_iter()
    .enumerate()
    .filter(|(_, (name, ..))| unit.is_none_or(|u| u.strip_suffix(".service") == Some(*name)))
    .map(|(i, (name, p, pid, message))| JournalEntry {
        timestamp: Some((NOW - 420 + i as u64 * 60) * 1_000_000),
        priority: Some(p),
        identifier: name.into(),
        pid: Some(pid),
        message: message.into(),
    })
    .collect()
}

pub(super) async fn follow_journal(filter: JournalFilter, chunks: tokio::sync::mpsc::Sender<Vec<u8>>) -> Result<Vec<u8>, ManageFault> {
    let Some(mut entry) = journal(filter.unit.as_deref()).pop() else {
        let error = ManageReply::<()>::Error(ManageError::NotFound).encode().map_err(|_| ManageFault::Invalid)?;
        let _ = chunks.send(error).await;
        return Ok(Vec::new());
    };
    entry.message = "Connection restored".into();
    let matches = filter.keyword.as_ref().is_none_or(|k| entry.message.contains(k)) && filter.priority.is_none_or(|p| entry.priority <= Some(p));
    let mut page = JournalPage {
        entries: if matches { vec![entry] } else { vec![] },
        cursor: None,
    };
    let mut time = NOW;
    loop {
        time += 1;
        if let Some(row) = page.entries.first_mut() {
            row.timestamp = Some(time * 1_000_000);
        }
        if chunks.send(data(&page).map_err(|_| ManageFault::Invalid)?).await.is_err() {
            break;
        }
        tokio::select! {
            _ = chunks.closed() => break,
            _ = tokio::time::sleep(std::time::Duration::from_secs(1)), if matches => {}
        }
    }
    Ok(Vec::new())
}

fn preview(expression: &str) -> Result<Vec<u64>, ManageError> {
    if expression.contains(['\r', '\n', '\0']) {
        return Err(ManageError::Invalid);
    }
    let (first, step) = match expression.trim() {
        "@reboot" => return Ok(vec![]),
        "*/15 * * * *" => (780, 900),
        "*/30 * * * *" => (1680, 1800),
        "0 4 * * *" => (50280, 86400),
        "30 2 * * *" => (44880, 86400),
        "0 9 * * 1" => (68280, 604800),
        "30 3 * * 0" => (566880, 604800),
        "0 3 * * *" => (46680, 86400),
        "10 3 * * *" => (47280, 86400),
        "@hourly" => (3480, 3600),
        "@daily" | "@midnight" | "0 0 * * *" => (35880, 86400),
        other if crate::manage::parse_cron(other.into()).frequency != crate::manage::CronFrequency::Custom => (3600, 86400),
        _ => return Err(ManageError::Invalid),
    };
    Ok((0..3).map(|i| NOW + first + i * step).collect())
}

fn entries(source: &CronSource, content: &str) -> Vec<CronEntry> {
    let mut comment = "";
    let mut entries = Vec::new();
    for (line, raw) in content.lines().enumerate() {
        let original = raw.strip_prefix("#rokan-paused# ");
        let text = original.unwrap_or(raw);
        if let Some(c) = text.strip_prefix('#') {
            comment = c.trim();
            continue;
        }
        let count = if text.starts_with('@') { 1 } else { 5 };
        let mut rest = text;
        let mut word = || {
            let trimmed = rest.trim_start_matches([' ', '\t']);
            let (field, tail) = trimmed.split_once([' ', '\t']).unwrap_or((trimmed, ""));
            rest = tail;
            field
        };
        let expression = (0..count).map(|_| word()).collect::<Vec<_>>().join(" ");
        let user = matches!(source, CronSource::File(_)).then(|| word().to_owned());
        let command = rest.trim_start_matches([' ', '\t']).to_owned();
        if command.is_empty() {
            continue;
        }
        let next_runs = if original.is_some() {
            vec![]
        } else {
            preview(&expression).unwrap_or_default()
        };
        entries.push(CronEntry {
            line,
            expression,
            user,
            command,
            comment: comment.into(),
            next_runs,
            state: if original.is_some() { ScheduleState::Paused } else { ScheduleState::Enabled },
        });
        comment = "";
    }
    entries
}

struct Table {
    source: CronSource,
    content: String,
    revision: u64,
    backups: Vec<(CronBackup, String)>,
}

impl Table {
    fn new(source: CronSource, content: &str) -> Self {
        Self {
            source,
            content: content.into(),
            revision: 0,
            backups: Vec::new(),
        }
    }

    fn save(&mut self, content: String) {
        self.revision += 1;
        let added = content.lines().filter(|s| !self.content.lines().any(|v| v == *s)).count();
        let removed = self.content.lines().filter(|s| !content.lines().any(|v| v == *s)).count();
        let info = CronBackup {
            id: self.revision.to_string(),
            time: NOW + self.revision,
            added,
            removed,
        };
        self.backups.insert(0, (info, std::mem::replace(&mut self.content, content)));
        self.backups.truncate(5);
    }
}

pub(super) struct Fixture {
    pub(super) issue: tokio::sync::watch::Sender<rokan_core::collect::sites::IssueState>,
    pub(super) issue_id: String,
    pub(super) waiting: Option<ManageRequest>,
    pub(super) wrong_dns: bool,
    pub(super) link: Option<SshLink>,
    pub(super) reachable: std::collections::VecDeque<bool>,
    pub(super) sites: Option<super::sites::Sites>,
    pub(super) certs: Option<CertList>,
    pub(super) plugins: super::plugins::Plugins,
    renewal: Option<Renewal>,
    reload_error: Option<String>,
    pub(super) security: SecurityState,
    bans: Vec<Ban>,
    pub(super) firewall: Option<FirewallState>,
    restore: Option<FirewallState>,
    failure: Option<ManageError>,
    refusal: Option<(&'static str, ManageError)>,
    next_change: u64,
    deadline: Option<tokio::time::Instant>,
    user_unavailable: bool,
    #[cfg(test)]
    partial_services: Option<Scope>,
    #[cfg(test)]
    earlier_journal: bool,
    log: String,
    logs: Vec<LogFile>,
    pub(super) services: Vec<Service>,
    tables: Vec<Table>,
    timers: Vec<Timer>,
}

impl Default for Fixture {
    fn default() -> Self {
        let name = crate::i18n::t("manage-sync-orders");
        let current = format!(
            "# {name}\n*/15 * * * * /opt/app/bin/sync-orders.sh >> /var/log/app/sync.log 2>&1\n30 2 * * * /opt/app/bin/backup.sh --upload\n#rokan-paused# 0 9 * * 1 /opt/app/bin/weekly-report.sh\n@reboot /opt/app/bin/warmup.sh\n"
        );
        let older = current.replace("*/15", "*/30");
        let active = older.replace("#rokan-paused# ", "");
        let initial = active.lines().take(2).map(|s| format!("{s}\n")).collect::<String>();
        let mut user = Table::new(CronSource::User, "# Retired\n@daily /opt/app/bin/legacy.sh\n@weekly /opt/app/bin/archive.sh\n");
        for (content, age) in [
            (String::new(), 1_286_280),
            (initial, 698_520),
            (active, 189_720),
            (older, 91_800),
            (current, 1320),
        ] {
            user.save(content);
            user.backups[0].0.time = NOW - age;
        }
        let tables = vec![
            user,
            Table::new(CronSource::Root, "@daily /opt/app/bin/backup.sh\n"),
            Table::new(
                CronSource::File("app-cleanup".into()),
                "0 3 * * * deploy find /opt/app/uploads/tmp -type f -mtime +7 -delete\n",
            ),
            Table::new(
                CronSource::File("e2scrub_all".into()),
                concat!(
                    "30 3 * * 0 root test -e /run/systemd/system || SERVICE_MODE=1 /usr/lib/x86_64-linux-gnu/e2fsprogs/e2scrub_all_cron\n",
                    "10 3 * * * root test -e /run/systemd/system || SERVICE_MODE=1 /sbin/e2scrub_all -A -r\n"
                ),
            ),
        ];
        let timers = [
            ("certbot", "*-*-* 00,12:00:00", "Mon 2026-11-30 00:00:00 CST"),
            ("apt-daily", "*-*-* 6,18:00", "Sun 2026-11-29 18:00:00 CST"),
            ("logrotate", "daily", "Mon 2026-11-30 00:00:00 CST"),
            ("fstrim", "weekly", "Mon 2026-11-30 00:00:00 CST"),
        ]
        .into_iter()
        .map(|(name, expression, next)| Timer {
            unit: format!("{name}.timer"),
            service: format!("{name}.service"),
            expression: expression.into(),
            next: Some(next.into()),
            last_result: "success".into(),
            state: if name == "fstrim" { ScheduleState::Disabled } else { ScheduleState::Enabled },
        })
        .collect();
        Self {
            user_unavailable: false,
            #[cfg(test)]
            partial_services: None,
            #[cfg(test)]
            earlier_journal: false,
            link: Some(SshLink {
                user: "root".into(),
                method: LoginMethod::Publickey,
                port: 22,
                client: "192.0.2.1".into(),
            }),
            reachable: Default::default(),
            sites: None,
            issue: tokio::sync::watch::Sender::new(rokan_core::collect::sites::IssueState::Idle),
            issue_id: String::new(),
            waiting: None,
            wrong_dns: false,
            certs: None,
            plugins: Default::default(),
            renewal: None,
            reload_error: None,
            security: SecurityState {
                installer: None,
                ssh: Some(SshState {
                    effective: SshSettings {
                        ports: vec![22],
                        password: true,
                        pubkey: true,
                        root: RootLogin::ProhibitPassword,
                    },
                    kbd_interactive: true,
                    matches: false,
                    socket: SocketMode::None,
                    selinux: false,
                    semanage: false,
                }),
                fail2ban: Fail2banState::Ready {
                    version: "1.1.0".into(),
                    running: true,
                    banned: 0,
                    allow: vec!["192.0.2.1".into()],
                    rules: [
                        ("sshd", JailKind::Sshd, SecuritySettings::default().sshd),
                        ("recidive", JailKind::Recidive, SecuritySettings::default().recidive),
                    ]
                    .into_iter()
                    .map(|(name, kind, settings)| JailInfo {
                        name: name.into(),
                        kind,
                        managed: true,
                        enabled: true,
                        settings: Some(settings),
                        banned: 0,
                    })
                    .collect(),
                },
            },
            bans: vec![],
            firewall: None,
            restore: None,
            failure: None,
            refusal: None,
            next_change: 0,
            deadline: None,
            log: LOG.into(),
            logs: vec![
                log_file("nginx/error.log", 1363149, true, false),
                log_file("btmp", 1258291, false, false),
                log_file("syslog.2.gz", 2202010, true, true),
            ],
            services: services(),
            tables,
            timers,
        }
    }
}

pub(super) fn data<T: serde::Serialize>(data: T) -> Result<Vec<u8>, ManageError> {
    ManageReply::Data { data, truncated: false }.encode()
}

pub(super) fn answer(reply: Result<Vec<u8>, ManageError>) -> Result<Vec<u8>, ManageFault> {
    reply.or_else(|e| ManageReply::<()>::Error(e).encode()).map_err(|_| ManageFault::Invalid)
}

impl Fixture {
    pub(super) fn seed_sites(&mut self, index: usize) {
        self.certs = Some(certificates(index == 4));
        self.sites = Some(super::sites::Sites::new(index, self.certs.as_mut()));
    }

    pub(super) fn mac() -> Self {
        let user = concat!(
            "*/30 * * * * /Users/alex/bin/sync-builds.sh >> /Users/alex/Library/Logs/sync.log 2>&1\n",
            "0 4 * * * /opt/homebrew/bin/brew update\n",
        );
        Self {
            tables: vec![Table::new(CronSource::User, user), Table::new(CronSource::Root, "")],
            timers: vec![],
            plugins: super::plugins::Plugins::mac(),
            logs: vec![
                log_file("DiagnosticMessages/2026.12.08.asl", 8, true, false),
                log_file("current", 8, true, false),
                log_file("system.log", LOG.len() as u64, true, false),
            ],
            ..Self::default()
        }
    }

    pub(super) fn set_windows(&mut self, on: bool) {
        self.services = if on { windows_services() } else { services() };
    }

    pub(super) fn reply(&mut self, request: ManageRequest) -> Result<Vec<u8>, ManageFault> {
        let refused = |refusal: &mut (&str, ManageError)| request.encode().is_ok_and(|request| request.name() == refusal.0);
        if let Some((_, error)) = self.refusal.take_if(refused) {
            return answer(Err(error));
        }
        answer(self.apply(request))
    }

    fn table(&mut self, source: &CronSource) -> Result<&mut Table, ManageError> {
        self.tables.iter_mut().find(|t| t.source == *source).ok_or(ManageError::NotFound)
    }

    fn apply(&mut self, request: ManageRequest) -> Result<Vec<u8>, ManageError> {
        use ManageRequest as R;
        self.advance_plugins();
        if let Some(deadline) = self.deadline
            && let Some(pending) = self.firewall.as_mut().and_then(|f| f.pending.as_mut())
        {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            pending.seconds = remaining.as_millis().div_ceil(1000) as u32;
            if remaining.is_zero()
                && let Some(mut original) = self.restore.take()
            {
                original.last = Some(LastOutcome {
                    id: pending.id.clone(),
                    at: NOW,
                    change: pending.change.clone(),
                    kind: LastKind::AutoReverted { other_changes: false },
                });
                self.firewall = Some(original);
                self.deadline = None;
            }
        }
        if super::plugins::excluded(&request) && self.plugin_running() {
            return Err(ManageError::Busy);
        }
        match request {
            R::ServiceList { scope: Scope::User } if self.user_unavailable => Err(ManageError::UserUnavailable),
            R::ServiceList { scope } => {
                let rows = self.services.iter().filter(|s| s.scope == scope).collect::<Vec<_>>();
                #[cfg(test)]
                if self.partial_services == Some(scope) {
                    return ManageReply::Data { data: rows, truncated: true }.encode();
                }
                data(rows)
            }
            R::ServiceDetail { scope, unit } => {
                let service = self
                    .services
                    .iter()
                    .find(|s| s.scope == scope && s.unit == unit)
                    .ok_or(ManageError::NotFound)?
                    .clone();
                let running = service.sub == "running";
                data(ServiceDetail {
                    service,
                    main_pid: running.then_some(1184),
                    command: if unit == "ssh.service" {
                        "/usr/sbin/sshd -D".into()
                    } else if unit == "nginx.service" {
                        "nginx: master process /usr/sbin/nginx".into()
                    } else {
                        String::new()
                    },
                    started: "Mon 2026-11-23 09:12:00 CST".into(),
                    memory: running.then_some(19_293_798),
                    fragment_path: format!("/usr/lib/systemd/system/{unit}"),
                    recent: journal(Some(&unit)),
                    recent_error: (unit == "fail2ban.service").then(denied),
                })
            }
            R::ServiceAction { scope, unit, action } => {
                let service = self
                    .services
                    .iter_mut()
                    .find(|s| s.scope == scope && s.unit == unit)
                    .ok_or(ManageError::NotFound)?;
                if unit == "nginx.service" && action == ServiceAction::Restart {
                    return Err(denied());
                }
                match action {
                    ServiceAction::Enable => service.unit_file_state = "enabled".into(),
                    ServiceAction::Disable => service.unit_file_state = "disabled".into(),
                    ServiceAction::Stop => {
                        service.active = "inactive".into();
                        service.sub = "dead".into();
                    }
                    ServiceAction::Start | ServiceAction::Restart => {
                        service.active = "active".into();
                        service.sub = "running".into();
                    }
                    ServiceAction::Reload => {}
                }
                data(())
            }
            R::CronPreview { expression } => data(preview(&expression)?),
            R::CronList => {
                let groups = self
                    .tables
                    .iter()
                    .map(|t| CronGroup {
                        source: t.source.clone(),
                        entries: entries(&t.source, &t.content),
                        error: None,
                    })
                    .collect();
                if self.timers.is_empty() {
                    return data(CronList { groups, timers: vec![] });
                }
                data(CronList {
                    groups,
                    timers: vec![
                        TimerGroup {
                            scope: Scope::System,
                            timers: self.timers.clone(),
                            error: None,
                        },
                        TimerGroup {
                            scope: Scope::User,
                            timers: vec![],
                            error: None,
                        },
                    ],
                })
            }
            R::CronRead { source } => {
                let t = self.table(&source)?;
                data(CronTable {
                    entries: entries(&source, &t.content),
                    source,
                    digest: t.revision.to_string(),
                    content: t.content.clone(),
                })
            }
            R::CronSave { source, digest, content } => {
                let t = self.table(&source)?;
                if t.revision.to_string() != digest {
                    return Err(ManageError::Conflict);
                }
                t.save(content);
                data(())
            }
            R::CronBackups { source } => data(self.table(&source)?.backups.iter().map(|(item, _)| item).collect::<Vec<_>>()),
            R::CronRollback { source, backup } => {
                let t = self.table(&source)?;
                let (_, text) = t.backups.iter().find(|(b, _)| b.id == backup).ok_or(ManageError::NotFound)?;
                t.save(text.clone());
                data(())
            }
            R::TimerAction { unit, scope, action } => {
                let timer = self
                    .timers
                    .iter_mut()
                    .find(|t| scope == Scope::System && t.unit == unit)
                    .ok_or(ManageError::NotFound)?;
                match action {
                    TimerAction::Enable => timer.state = ScheduleState::Enabled,
                    TimerAction::Disable => timer.state = ScheduleState::Disabled,
                    TimerAction::Run => timer.last_result = "success".into(),
                }
                data(())
            }
            R::JournalQuery { filter, .. } => {
                let mut items = journal(filter.unit.as_deref());
                items.retain(|e| {
                    filter.keyword.as_ref().is_none_or(|k| e.message.contains(k))
                        && filter.priority.is_none_or(|p| e.priority <= Some(p))
                        && filter.since.is_none_or(|s| e.timestamp.unwrap_or_default() / 1_000_000 >= s)
                        && filter.until.is_none_or(|s| e.timestamp.unwrap_or_default() / 1_000_000 <= s)
                });
                #[cfg(test)]
                if self.earlier_journal {
                    let page = JournalPage {
                        entries: items,
                        cursor: Some("earlier".into()),
                    };
                    return ManageReply::Data { data: page, truncated: true }.encode();
                }
                data(JournalPage { entries: items, cursor: None })
            }
            R::LogList => data(&self.logs),
            R::LogRead { path, offset, length } => {
                let bytes = log(&path, &self.log)?.as_bytes();
                let count = (length as usize).min(256 << 10);
                let start = offset.map_or_else(|| bytes.len().saturating_sub(count), |v| (v as usize).min(bytes.len()));
                data(LogRange {
                    identity: path,
                    offset: start as u64,
                    bytes: bytes[start..(start + count).min(bytes.len())].to_vec(),
                })
            }
            R::LogFollow { path, offset, identity } => {
                let end = log(&path, &self.log)?.len() as u64;
                let mut bytes = Vec::new();
                if offset.is_none_or(|o| o == end) && identity.is_none_or(|id| id == path) {
                    let line = "2026/11/29 14:02:01 [info] connection recovered\n";
                    self.log.push_str(line);
                    bytes.extend_from_slice(line.as_bytes());
                }
                data(LogRange {
                    identity: path,
                    offset: end,
                    bytes,
                })
            }
            R::LogSearch { path, keyword } => data(log(&path, &self.log)?.lines().filter(|l| l.contains(&keyword)).collect::<Vec<_>>()),
            R::FirewallState { link } => {
                let mut state = self.firewall.clone().ok_or(ManageError::UNAVAILABLE)?;
                if state.kind == Some(FirewallKind::Firewalld) && !state.enabled {
                    state.entries.clear();
                    state.other_zones.clear();
                    state.zone = None;
                    state.notes.clear();
                }
                mark(&mut state, link.as_ref());
                data(state)
            }
            R::SecurityLogins => data(Logins {
                days: vec![DayCount {
                    day: "2026-12-16".into(),
                    ok: 1,
                    failed: 0,
                }],
                attackers: vec![],
                recent: vec![Login {
                    at: NOW,
                    user: "audit-showcase".into(),
                    address: "2001:db8::a91".into(),
                    method: LoginMethod::Publickey,
                }],
                scanned: 1,
                truncated: false,
            }),
            R::SecurityState => {
                if let Fail2banState::Ready { banned, .. } = &mut self.security.fail2ban {
                    *banned = self.bans.len() as u32;
                }
                data(&self.security)
            }
            R::SecurityBans { rule } => {
                let bans: Vec<_> = self
                    .bans
                    .iter()
                    .filter(|b| rule.as_ref().is_none_or(|r| b.rules.contains(r)))
                    .cloned()
                    .collect();
                data(BanList {
                    total: bans.len() as u32,
                    bans,
                    truncated: false,
                })
            }
            R::SecurityUnban { address } => {
                self.bans.retain(|b| b.address != address);
                data(())
            }
            R::SecurityBan { address, hours, link } => {
                if address == link.client {
                    return Err(ManageError::BanRefused { reason: BanReason::Current });
                }
                if matches!(&self.security.fail2ban,Fail2banState::Ready{allow,..} if allow.contains(&address)) {
                    return Err(ManageError::BanRefused { reason: BanReason::Allowed });
                }
                self.bans.push(Ban {
                    address,
                    rules: vec![if hours == 1 { "rokan-manual" } else { "rokan-manual-alt" }.into()],
                    at: NOW,
                    until: Some(NOW + u64::from(hours) * 3600),
                    in_nginx: false,
                });
                data(SecurityApplied { added_self: None })
            }
            R::SecurityAllow { addresses } => {
                let Fail2banState::Ready { allow, .. } = &mut self.security.fail2ban else {
                    return Err(ManageError::UNAVAILABLE);
                };
                *allow = addresses;
                data(SecurityApplied { added_self: None })
            }
            R::SecurityJail { jail, settings, enabled, .. } => {
                let Fail2banState::Ready { rules, .. } = &mut self.security.fail2ban else {
                    return Err(ManageError::UNAVAILABLE);
                };
                let info = rules.iter_mut().find(|r| r.kind == jail).ok_or(ManageError::Invalid)?;
                info.settings = Some(settings);
                info.enabled = enabled;
                data(SecurityApplied { added_self: None })
            }
            R::GuardedApply {
                change: change @ GuardedChange::Ssh { .. },
                ..
            } => {
                let state = self.firewall.clone().ok_or(ManageError::UNAVAILABLE)?;
                self.pending(state, change)
            }
            R::GuardedApply {
                change: GuardedChange::Firewall { change },
                link,
                force,
            } => self.apply_firewall(change, link.as_ref(), force),
            R::GuardedConfirm { id } => self.settle(&id, true),
            R::GuardedRevert { id } => self.settle(&id, false),
            R::CertList => {
                self.finish_renewal();
                data(self.certs.as_ref().ok_or(ManageError::UNAVAILABLE)?)
            }
            R::CertRenew { name, mode } => self.renew(name, mode),
            R::Package { package, action, .. } => {
                self.sites
                    .as_mut()
                    .ok_or(ManageError::UNAVAILABLE)?
                    .package(package, action, &mut self.security, self.firewall.as_mut())
            }
            req @ (R::SiteStats { .. }
            | R::SiteStatsSettings
            | R::SiteStatsErrors { .. }
            | R::SiteStatsSettingsSave { .. }
            | R::SiteList
            | R::SiteGet { .. }
            | R::SiteSave { .. }
            | R::SiteBanCleanup { .. }
            | R::SiteState { .. }
            | R::NginxInclude
            | R::SiteRestore
            | R::SiteFileRead { .. }
            | R::SiteFileWrite { .. }
            | R::CertUpload { .. }
            | R::CertDelete { .. }
            | R::PackageView
            | R::SelinuxAllow) => self.sites.as_mut().ok_or(ManageError::UNAVAILABLE)?.apply(req, self.certs.as_mut()),
            req @ (R::CertIssue { .. } | R::CertIssueView { .. } | R::CertIssueContinue { .. } | R::CertIssueDeploy { .. }) => self.issue(req),
            R::JournalFollow { .. } | R::CertRenewView => Err(ManageError::Invalid),
            R::Heartbeat => Err(ManageError::Invalid),
            R::PluginList
            | R::PluginCheck { .. }
            | R::PluginInstall { .. }
            | R::PluginRetry { .. }
            | R::PluginUninstall { .. }
            | R::PluginQuery { .. }
            | R::PluginAction { .. }
            | R::PluginView
            | R::PluginCancel { .. }
            | R::RouteTest { .. }
            | R::LatencyList { .. }
            | R::LatencyHistory { .. }
            | R::LatencySet { .. }
            | R::TunnelList
            | R::TunnelPrepare { .. }
            | R::TunnelApply { .. }
            | R::TunnelRemove { .. }
            | R::ListenList => Err(ManageError::Invalid),
        }
    }
}

fn log_file(path: &str, size: u64, readable: bool, compressed: bool) -> LogFile {
    LogFile {
        path: path.into(),
        size,
        readable,
        compressed,
        modified: NOW - 60,
    }
}

fn log<'a>(path: &str, content: &'a str) -> Result<&'a str, ManageError> {
    match path {
        "postgresql/postgresql-15-main.log" => Ok("LOG: database system is ready to accept connections\n"),
        "nginx/error.log" | "system.log" => Ok(content),
        "current" | "DiagnosticMessages/2026.12.08.asl" => Ok("ASL DB\0\0"),
        "btmp" => Err(denied()),
        "syslog.2.gz" => Err(ManageError::Invalid),
        _ => Err(ManageError::NotFound),
    }
}

fn tcp(port: u16) -> Rule {
    Rule {
        direction: Direction::In,
        action: RuleAction::Allow,
        ports: vec![PortRange { from: port, to: port }],
        protocol: Some(RuleProtocol::Tcp),
        source: None,
        label: None,
        comment: None,
    }
}

fn entry(rule: Rule) -> FirewallEntry {
    let listener = match rule.ports.first().map(|p| p.from) {
        Some(22) => Some("sshd"),
        Some(80 | 443) => Some("nginx"),
        Some(5432) => Some("postgres"),
        Some(9100) => Some("node_exporter"),
        _ => None,
    };
    FirewallEntry::Rule {
        rule,
        listener: listener.map(String::from),
        current: false,
        sole: false,
    }
}

fn firewall(firewalld: bool, language: &str) -> FirewallState {
    use RuleAction::*;
    let address = |action, source: &str| Rule {
        direction: Direction::In,
        action,
        ports: vec![],
        protocol: None,
        source: Some(source.into()),
        label: None,
        comment: None,
    };
    let db = Rule {
        source: Some("10.0.0.0/8".into()),
        ..tcp(5432)
    };
    let entries = if firewalld {
        vec![
            entry(Rule {
                label: Some("ssh".into()),
                ..tcp(22)
            }),
            entry(Rule {
                label: Some("dhcpv6-client".into()),
                protocol: Some(RuleProtocol::Udp),
                ..tcp(546)
            }),
            entry(db),
            entry(Rule {
                source: Some("10.0.3.7".into()),
                ..tcp(9100)
            }),
            entry(address(Reject, "203.0.113.45")),
            entry(address(Drop, "198.51.100.0/24")),
            FirewallEntry::Raw {
                text: r#"rule family="ipv4" source address="10.9.0.0/24" service name="mysql" log prefix="mysql " level="info" accept"#.into(),
            },
        ]
    } else {
        vec![
            entry(Rule {
                comment: Some(crate::i18n::Text::new("manage-firewall-scan").render(language)),
                ..address(Deny, "203.0.113.45")
            }),
            entry(tcp(22)),
            entry(Rule {
                direction: Direction::In,
                ports: vec![PortRange { from: 80, to: 80 }, PortRange { from: 443, to: 443 }],
                ..tcp(80)
            }),
            entry(Rule {
                comment: Some(crate::i18n::Text::new("manage-firewall-database").render(language)),
                ..db
            }),
            entry(Rule {
                action: Limit,
                comment: Some(crate::i18n::Text::new("manage-firewall-backup-ssh").render(language)),
                ..tcp(2222)
            }),
            entry(Rule {
                direction: Direction::In,
                ports: vec![PortRange { from: 8000, to: 8010 }],
                protocol: Some(RuleProtocol::Udp),
                ..tcp(8000)
            }),
            entry(Rule {
                action: Reject,
                protocol: None,
                ..tcp(25)
            }),
            FirewallEntry::Raw {
                text: "ufw route allow in on eth0 out on docker0 to 172.17.0.2 port 8443 proto tcp".into(),
            },
        ]
    };
    FirewallState {
        installer: Some(if firewalld { Installer::Dnf } else { Installer::Apt }),
        kind: Some(if firewalld { FirewallKind::Firewalld } else { FirewallKind::Ufw }),
        version: if firewalld { "2.3.1" } else { "0.36.2" }.into(),
        enabled: true,
        incoming: (!firewalld).then_some(Deny),
        outgoing: (!firewalld).then_some(Allow),
        zone: firewalld.then(|| "public".into()),
        other_zones: if firewalld { vec!["docker".into()] } else { vec![] },
        entries,
        notes: vec![],
        ping_blocked: Some(false),
        outbound: true,
        forwards: if firewalld {
            [80, 443]
                .map(|p| Forward {
                    protocol: RuleProtocol::Tcp,
                    port: p + 8000,
                    source: (p == 443).then(|| "10.0.0.0/8".into()),
                    to_port: p,
                    to_address: None,
                })
                .to_vec()
        } else {
            vec![]
        },
        docker: true,
        pending: None,
        last: None,
    }
}

fn mark(state: &mut FirewallState, link: Option<&SshLink>) -> bool {
    let mut matches = 0;
    let mut last = None;
    for entry in &mut state.entries {
        if let FirewallEntry::Rule { rule, current, sole, .. } = entry {
            *current = rule.direction == Direction::In
                && state.other_zones.is_empty()
                && link.is_some_and(|link| {
                    matches!(rule.action, RuleAction::Allow | RuleAction::Limit)
                        && rule.protocol != Some(RuleProtocol::Udp)
                        && (rule.ports.is_empty() || rule.ports.iter().any(|p| (p.from..=p.to).contains(&link.port)))
                        && rule.source.as_ref().is_none_or(|s| s == &link.client)
                });
            *sole = false;
            if *current {
                matches += 1;
                last = Some(sole);
            }
        }
    }
    if matches == 1
        && state.enabled
        && state.incoming != Some(RuleAction::Allow)
        && let Some(sole) = last
    {
        *sole = true;
    }
    matches > 0
}

impl Fixture {
    pub(super) fn plugin_firewall(&mut self) {
        if let Some(fw) = &mut self.firewall {
            fw.entries
                .retain(|entry| matches!(entry,FirewallEntry::Rule{rule,..} if !rule.ports.is_empty()));
        }
    }

    fn apply_firewall(&mut self, change: FirewallChange, link: Option<&SshLink>, force: bool) -> Result<Vec<u8>, ManageError> {
        use FirewallChange::*;
        let mut state = self.firewall.clone().ok_or(ManageError::UNAVAILABLE)?;
        if self.restore.is_some() {
            return Err(ManageError::Busy);
        }
        if matches!(self.failure, Some(ManageError::SshLockout)) {
            self.failure = None;
            return Err(ManageError::SshLockout);
        }
        let was_allowed = mark(&mut state, link);
        let find = |entries: &[FirewallEntry], old: &Rule| entries.iter().position(|e| matches!(e, FirewallEntry::Rule { rule, .. } if rule == old));
        if let Delete { rule: old } | Replace { old, .. } = &change {
            let index = find(&state.entries, old).ok_or(ManageError::Conflict)?;
            state.entries.remove(index);
        }
        match &change {
            Add { rule, first } | Replace { new: rule, first, .. } => {
                if find(&state.entries, rule).is_some() {
                    return Err(ManageError::Conflict);
                }
                let index = if *first { 0 } else { state.entries.len() };
                state.entries.insert(index, entry(rule.clone()));
            }
            Enable { allow_ssh } if !state.enabled => {
                state.enabled = true;
                if *allow_ssh && state.kind == Some(FirewallKind::Ufw) && !was_allowed {
                    state.entries.insert(0, entry(tcp(link.ok_or(ManageError::Invalid)?.port)));
                }
            }
            Policy { direction, action } => {
                let target = if *direction == Direction::In {
                    &mut state.incoming
                } else {
                    &mut state.outgoing
                };
                let zone = state.kind == Some(FirewallKind::Firewalld);
                *target = match action {
                    PolicyAction::Allow => Some(RuleAction::Allow),
                    PolicyAction::Deny => Some(if zone { RuleAction::Drop } else { RuleAction::Deny }),
                    PolicyAction::Reject => Some(RuleAction::Reject),
                    PolicyAction::Default if zone => None,
                    PolicyAction::Default => return Err(ManageError::Invalid),
                };
            }
            AddForward { forward } => state.forwards.push(forward.clone()),
            DeleteForward { forward } => state.forwards.retain(|f| f != forward),
            Ping { block } => state.ping_blocked = Some(*block),
            Disable if state.enabled => state.enabled = false,
            Delete { .. } => {}
            _ => return Err(ManageError::Conflict),
        }
        let allowed = mark(&mut state, link);
        if !force && matches!(change, Delete { .. } | Replace { .. }) && state.enabled && state.incoming != Some(RuleAction::Allow) && was_allowed && !allowed {
            return Err(ManageError::SshLockout);
        }
        self.pending(state, GuardedChange::Firewall { change })
    }
    fn pending(&mut self, mut state: FirewallState, change: GuardedChange) -> Result<Vec<u8>, ManageError> {
        if self.restore.is_some() {
            return Err(ManageError::Busy);
        }
        self.next_change += 1;
        let pending = PendingChange {
            id: self.next_change.to_string(),
            seconds: 60,
            change,
        };
        state.pending = Some(pending.clone());
        state.last = None;
        self.restore = self.firewall.replace(state);
        self.deadline = Some(tokio::time::Instant::now() + std::time::Duration::from_secs(60));
        data(pending)
    }

    fn settle(&mut self, id: &str, confirm: bool) -> Result<Vec<u8>, ManageError> {
        let state = self.firewall.as_mut().ok_or(ManageError::UNAVAILABLE)?;
        let pending = state.pending.as_ref().filter(|p| p.id == id).ok_or(ManageError::Conflict)?;
        self.deadline = None;
        if let Some(error) = self.failure.take() {
            if let ManageError::RevertFailed { message } = &error {
                state.last = Some(LastOutcome {
                    id: id.into(),
                    at: NOW,
                    change: pending.change.clone(),
                    kind: LastKind::RevertFailed { message: message.clone() },
                });
            } else {
                self.firewall = self.restore.take();
            }
            return Err(error);
        }
        let original = self.restore.take().ok_or(ManageError::Conflict)?;
        if confirm {
            if let GuardedChange::Ssh { change } = &pending.change
                && let Some(ssh) = &mut self.security.ssh
            {
                ssh.effective = change.settings.clone();
                ssh.kbd_interactive = change.settings.password;
            }
            state.pending = None;
            data(())
        } else {
            let other_changes = state.last.as_ref().is_some_and(|last| matches!(last.kind, LastKind::RevertFailed { .. }));
            self.firewall = Some(original);
            data(Reverted { other_changes })
        }
    }
}

#[cfg(test)]
impl super::MockBackend {
    pub(crate) fn partial_services(&self, host: uuid::Uuid, scope: Scope) {
        self.lock().management.get_mut(&host).unwrap().partial_services = Some(scope);
    }

    pub(crate) fn earlier_journal(&self, host: uuid::Uuid) {
        self.lock().management.get_mut(&host).unwrap().earlier_journal = true;
    }

    pub(crate) fn pending_dns(&self) {
        self.lock().dns_pending = true;
    }
    pub(crate) fn replay_dns(&self, host: uuid::Uuid, change: bool) {
        self.lock().management.get_mut(&host).unwrap().issue.send_modify(|state| {
            if let rokan_core::collect::sites::IssueState::WaitingDns { records, .. } = state {
                if change {
                    records[0].value.push('x')
                }
            } else {
                panic!("expected waiting task")
            }
        });
    }
    pub(crate) fn wrong_dns(&self, host: uuid::Uuid) {
        self.lock().management.get_mut(&host).unwrap().wrong_dns = true;
    }
    pub(crate) fn edit_certs(&self, host: uuid::Uuid, edit: impl FnOnce(&mut CertList)) {
        edit(self.lock().management.get_mut(&host).unwrap().certs.as_mut().unwrap());
    }

    pub(crate) fn fail_reload(&self, host: uuid::Uuid, message: &str) {
        self.lock().management.get_mut(&host).unwrap().reload_error = Some(message.into());
    }

    pub(crate) fn set_ssh_link(&self, host: uuid::Uuid, link: Option<SshLink>) {
        self.lock().management.entry(host).or_default().link = link;
    }

    pub(crate) fn set_reachable(&self, host: uuid::Uuid, results: Vec<bool>) {
        self.lock().management.entry(host).or_default().reachable = results.into();
    }

    pub(crate) fn fail_firewall(&self, host: uuid::Uuid, error: ManageError) {
        self.lock().management.entry(host).or_default().failure = Some(error);
    }

    pub(crate) fn refuse(&self, host: uuid::Uuid, request: &'static str, error: ManageError) {
        self.lock().management.entry(host).or_default().refusal = Some((request, error));
    }

    pub(crate) fn edit_firewall(&self, host: uuid::Uuid, edit: impl FnOnce(&mut FirewallState)) {
        edit(self.lock().management.get_mut(&host).unwrap().firewall.as_mut().unwrap());
    }
}

const DAY: u64 = 86_400;

fn certificates(worker: bool) -> CertList {
    let now = crate::monitor::now() / 1000;
    let cert = |names: &[&str], issuer: &str, days: i64, path: &str, bot: bool, nginx: bool| {
        let not_after = now.saturating_add_signed(days * DAY as i64 + if days > 0 { 3600 } else { 0 });
        let name = names[0];
        let sites = if nginx {
            names
                .iter()
                .map(|s| Site {
                    names: vec![(*s).into()],
                    listen: if *s == "static.example.com" {
                        vec!["443".into(), "8443".into()]
                    } else {
                        vec!["443".into()]
                    },
                    global: false,
                })
                .collect()
        } else {
            vec![]
        };
        Cert {
            dns_names: None,
            names: names.iter().map(|s| (*s).into()).collect(),
            issuer: issuer.into(),
            not_before: not_after.saturating_sub(if bot || name == "api.example.com" { 90 } else { 365 } * DAY),
            not_after,
            serial: format!("04:9a:3f:{:02x}:c1:7e", days.unsigned_abs()),
            fingerprint: format!("7c:21:0b:{:02x}:e4:92", days.unsigned_abs()),
            key: "ECDSA P-256".into(),
            paths: vec![path.into()],
            sites,
            binding: bot.then(|| rokan_core::collect::sites::CertRef::Certbot { name: name.into() }),
            rokan: None,
            certbot: bot.then(|| Certbot {
                name: name.into(),
                authenticator: match name {
                    "shop.example.com" => "standalone",
                    "intra.example.org" => "manual",
                    _ => "nginx",
                }
                .into(),
                hooks: name == "shop.example.com",
                test_available: name != "intra.example.org",
                auto: match name {
                    "shop.example.com" => AutoRenew::NotFound,
                    "intra.example.org" => AutoRenew::Impossible,
                    _ => AutoRenew::Enabled { by: "certbot.timer".into() },
                },
            }),
        }
    };
    let le = "Let's Encrypt E7";
    if worker {
        return CertList {
            pending: vec![],
            certs: vec![
                cert(
                    &["shop.example.com"],
                    le,
                    9,
                    "/etc/letsencrypt/live/shop.example.com/fullchain.pem",
                    true,
                    false,
                ),
                cert(
                    &["intra.example.org"],
                    "acme.intra.example.org",
                    62,
                    "/etc/letsencrypt/live/intra.example.org/fullchain.pem",
                    true,
                    false,
                ),
            ],
            certbot: Some("2.11.0".into()),
            nginx: NginxRead::Failed {
                file: "/etc/nginx/sites-enabled/api".into(),
                line: 14,
                problem: NginxProblem::Syntax,
            },
            unreadable: vec![("/etc/nginx/ssl/legacy.pem".into(), CertProblem::NotCertificate)],
        };
    }
    CertList {
        pending: vec![],
        certs: vec![
            cert(
                &["old.example.net"],
                "ZeroSSL RSA Domain Secure Site CA",
                -3,
                "/etc/nginx/ssl/old.example.net.pem",
                false,
                true,
            ),
            cert(&["api.example.com"], le, 9, "/etc/nginx/ssl/api.example.com.pem", false, true),
            cert(
                &["example.com", "www.example.com", "static.example.com"],
                le,
                62,
                "/etc/letsencrypt/live/example.com/fullchain.pem",
                true,
                true,
            ),
            cert(
                &["admin.example.com"],
                "Let's Encrypt R12",
                71,
                "/etc/letsencrypt/live/admin.example.com/cert.pem",
                true,
                false,
            ),
            cert(
                &["mail.example.com", "smtp.example.com"],
                "Sectigo RSA Domain Validation Secure Server CA",
                218,
                "/etc/nginx/ssl/mail.example.com.pem",
                false,
                true,
            ),
        ],
        certbot: Some("2.11.0".into()),
        nginx: NginxRead::Read,
        unreadable: vec![],
    }
}

struct Renewal {
    end: tokio::time::Instant,
    chunks: Vec<RenewChunk>,
    replacement: Option<(usize, Cert)>,
}

impl Fixture {
    fn finish_renewal(&mut self) {
        if let Some(job) = &mut self.renewal
            && tokio::time::Instant::now() >= job.end
            && let Some((index, cert)) = job.replacement.take()
            && let Some(list) = &mut self.certs
        {
            list.certs[index] = cert;
        }
    }

    fn renew(&mut self, name: String, mode: RenewMode) -> Result<Vec<u8>, ManageError> {
        self.finish_renewal();
        let start = tokio::time::Instant::now();
        if self.renewal.as_ref().is_some_and(|job| job.end > start) {
            return Err(ManageError::Busy);
        }
        let list = self.certs.as_ref().ok_or(ManageError::UNAVAILABLE)?;
        let (index, cert) = list
            .certs
            .iter()
            .enumerate()
            .find(|(_, c)| c.certbot.as_ref().is_some_and(|b| b.name == name))
            .ok_or(ManageError::NotFound)?;
        let now = crate::monitor::now() / 1000;
        let outcome = match mode {
            RenewMode::Test if cert.certbot.as_ref().is_some_and(|b| !b.test_available) => return Err(ManageError::Invalid),
            RenewMode::Test => RenewOutcome::Passed,
            RenewMode::Normal if cert.not_after > now + 30 * DAY => RenewOutcome::NotDue,
            _ => RenewOutcome::Renewed,
        };
        let mut text = "Saving debug log to /var/log/letsencrypt/letsencrypt.log\n".to_string();
        if name == "example.com" {
            text.push_str("Processing /etc/letsencrypt/renewal/example.com.conf\n");
            if outcome == RenewOutcome::Renewed {
                text.push_str("Renewing an existing certificate for example.com and 2 more domains\n");
            }
        }
        let mut chunks = vec![RenewChunk::Started { name: name.clone(), mode }, RenewChunk::Output { text }];
        let mut reload = None;
        let mut replacement = None;
        let text = match outcome {
            RenewOutcome::Passed => "Congratulations, all simulated renewals succeeded\n",
            RenewOutcome::NotDue => "Certificate not yet due for renewal\n",
            _ => {
                let mut next = cert.clone();
                next.not_before = now;
                next.not_after = now + 90 * DAY + 3600;
                next.fingerprint = format!("7c:21:0b:{now:x}:ef:02");
                next.serial = format!("04:9a:3f:{now:x}:c1:7f");
                replacement = Some((index, next));
                if !cert.sites.is_empty() {
                    reload = Some(self.reload_error.take().map_or(Reload::Done, |message| Reload::Failed { message }));
                }
                if name == "example.com" {
                    "Reloading nginx server after certificate renewal\n\nCongratulations, all renewals succeeded:\n  /etc/letsencrypt/live/example.com/fullchain.pem (success)\n"
                } else {
                    "Congratulations, all renewals succeeded:\n"
                }
            }
        };
        chunks.push(RenewChunk::Output { text: text.into() });
        chunks.push(RenewChunk::Done {
            name,
            mode,
            outcome,
            code: Some(0),
            reload,
        });
        self.renewal = Some(Renewal {
            end: start + std::time::Duration::from_secs(2),
            chunks,
            replacement,
        });
        data(())
    }

    pub(super) fn renewal_view(&self) -> Result<Vec<(tokio::time::Instant, Vec<u8>)>, ManageFault> {
        let now = tokio::time::Instant::now();
        let Some(job) = &self.renewal else {
            return Ok(vec![(now, data(RenewChunk::Idle).map_err(|_| ManageFault::Invalid)?)]);
        };
        job.chunks
            .iter()
            .enumerate()
            .map(|(i, chunk)| {
                let when = if i < 2 { now } else { job.end };
                Ok((when, data(chunk).map_err(|_| ManageFault::Invalid)?))
            })
            .collect()
    }
}
