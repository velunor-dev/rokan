//! Mock app scenarios and screenshot data. Keep showcase IDs synchronized with Swift's
//! `Fixture`. The population rule for numbered hosts and groups also supplies the expected
//! ordering in `bench_app.rs`.

use super::connections::{ed25519, endpoint_of};
use super::*;
use rokan_core::connections::ProxyConfig;
use rokan_core::forwards::ForwardKind;
use rokan_core::import::{Origin, SkipReason};
use rokan_core::ssh::ProxyKind;
use ssh_key::public::EcdsaPublicKey;
use ssh_key::sec1::{EncodedPoint, consts::U32};

pub(super) const fn showcase(kind: u16, n: u16) -> Uuid {
    Uuid::from_u128(((kind as u128) << 112) | 0x4000_8000_0000_0000_0000 | n as u128)
}

pub const SHOWCASE_PRODUCTION: Uuid = showcase(0x5c01, 0);
pub const SHOWCASE_DATABASES: Uuid = showcase(0x5c01, 1);
pub const SHOWCASE_STAGING: Uuid = showcase(0x5c01, 2);
pub const SHOWCASE_HOSTS: [Uuid; 20] = [
    showcase(0x5c02, 0),
    showcase(0x5c02, 1),
    showcase(0x5c02, 2),
    showcase(0x5c02, 3),
    showcase(0x5c02, 4),
    showcase(0x5c02, 5),
    showcase(0x5c02, 6),
    showcase(0x5c02, 7),
    showcase(0x5c02, 8),
    showcase(0x5c02, 9),
    showcase(0x5c02, 10),
    showcase(0x5c02, 11),
    showcase(0x5c02, 12),
    showcase(0x5c02, 13),
    showcase(0x5c02, 14),
    showcase(0x5c02, 15),
    showcase(0x5c02, 16),
    showcase(0x5c02, 17),
    showcase(0x5c02, 18),
    showcase(0x5c02, 19),
];
pub const SHOWCASE_DEPLOY_KEY: Uuid = showcase(0x5c03, 0);
#[cfg(feature = "mock")]
pub(super) const KEPT: Uuid = showcase(0x5c06, 0);
pub const SHOWCASE_SPARE_KEY: Uuid = showcase(0x5c03, 1);
pub const SHOWCASE_DEPLOYMENTS: [Uuid; 4] = [showcase(0x5c04, 0), showcase(0x5c04, 1), showcase(0x5c04, 2), showcase(0x5c04, 3)];
pub const SHOWCASE_FORWARDS: [Uuid; 8] = [
    showcase(0x5c05, 0),
    showcase(0x5c05, 1),
    showcase(0x5c05, 2),
    showcase(0x5c05, 3),
    showcase(0x5c05, 4),
    showcase(0x5c05, 5),
    showcase(0x5c05, 6),
    showcase(0x5c05, 7),
];

type OverviewHost = (usize, (&'static str, &'static str), &'static str, u64, MockUsage, u64);

const fn usage(cpu: u64, memory: u64, swap: u64, load: u32, rx: u64, tx: u64) -> MockUsage {
    MockUsage {
        cpu,
        memory,
        swap,
        load,
        rx,
        tx,
    }
}

pub(super) const OVERVIEW: [OverviewHost; 5] = [
    (
        0,
        ("Ubuntu 24.04 LTS", "Ubuntu 24.04"),
        "6.8.0-48-generic",
        32,
        usage(230, 640, 100, 92, 1_200_000, 340_000),
        61,
    ),
    (
        8,
        ("Ubuntu 24.04 LTS", "Ubuntu 24.04"),
        "6.8.0-48-generic",
        31,
        usage(190, 580, 0, 71, 980_000, 290_000),
        47,
    ),
    (
        1,
        ("Debian GNU/Linux 12 (bookworm)", "Debian 12"),
        "6.1.0-26-amd64",
        34,
        usage(410, 780, 0, 214, 420_000, 1_800_000),
        86,
    ),
    (
        10,
        ("Ubuntu 22.04.5 LTS", "Ubuntu 22.04"),
        "5.15.0-122-generic",
        118,
        usage(60, 380, 0, 8, 12_000, 8_000),
        29,
    ),
    (
        7,
        ("Debian GNU/Linux 12 (bookworm)", "Debian 12"),
        "6.1.0-26-amd64",
        6,
        usage(30, 440, 0, 2, 4_000, 2_000),
        76,
    ),
];

const OVERVIEW_LOCAL: &str = if cfg!(windows) { "C:/Users/mock/Overview" } else { "/Users/mock/Overview" };
const OVERVIEW_UPLOADS: [(&str, u64, usize, Option<u64>); 3] = [
    ("release-2.4.1.tar.gz", 84_000_000, 8, None),
    ("nginx.conf", 2_150, 0, None),
    ("dump-1129.sql.gz", 64_000_000, 10, Some(31)),
];
#[cfg(feature = "mock")]
const OVERVIEW_DOWNLOAD: (&str, usize, u64) = ("backup.tar.gz", 1, 68);
#[cfg(feature = "mock")]
pub(super) const OVERVIEW_DOWNLOAD_RATE: u64 = 2_400_000;
#[cfg(feature = "mock")]
pub(super) const OVERVIEW_UPLOAD_RATE: u64 = 1_100_000;

#[cfg(feature = "mock")]
type Models = (
    Arc<crate::sessions::Sessions>,
    Arc<crate::forwards::Forwards>,
    Arc<crate::files::Files>,
    Arc<crate::transfers::Transfers>,
    Arc<crate::monitor::Monitor>,
);

#[cfg(feature = "mock")]
fn overview_history(usage: &MockUsage, now: u64) -> Vec<(u64, bool, crate::monitor::Values)> {
    (0..300u64)
        .map(|i| {
            let t = i as f64;
            let swing = (usage.cpu as f64 * 0.6).max(40.0);
            let burst = (1.0 - ((t % 97.0) - 6.0).abs() / 6.0).max(0.0);
            let cpu = usage.cpu as f64 + swing * ((t / 31.0).sin() * 0.6 + (t / 9.0).sin() * 0.4 + burst);
            let values = crate::monitor::Values {
                gpu: None,
                cpu: Some(cpu.clamp(0.0, 1000.0) as u16),
                memory: Some(usage.memory as u16),
                swap: Some(usage.swap as u16),
                load: Some(usage.load),
                rx: Some(usage.rx),
                tx: Some(usage.tx),
                read: Some(1 << 20),
                written: Some(2 << 20),
            };
            (now - (300 - i) * 1000, i == 0, values)
        })
        .collect()
}

#[cfg(feature = "mock")]
pub(super) async fn overview(mock: Arc<MockBackend>, (sessions, forwards, files, transfers, monitor): Models) -> bool {
    async fn reached(done: impl Fn() -> bool) -> bool {
        for _ in 0..500 {
            if done() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }
    let opened: Vec<(usize, String)> = OVERVIEW.iter().map(|&(n, ..)| (n, sessions.connect(SHOWCASE_HOSTS[n].to_string()))).collect();
    let session = |host: usize| opened.iter().find(|(n, _)| *n == host).map(|(_, id)| id.clone()).unwrap_or_default();
    let connected = || {
        let views = sessions.state().sessions;
        opened.iter().all(|(_, id)| {
            views
                .iter()
                .any(|view| view.id == *id && view.status == crate::sessions::SessionStatus::Connected)
        })
    };
    if !reached(connected).await {
        return false;
    }
    let now = crate::monitor::now();
    for (n, _, _, _, usage, _) in &OVERVIEW {
        monitor.backfill(SHOWCASE_HOSTS[*n], &overview_history(usage, now));
    }
    for forward in [SHOWCASE_FORWARDS[0], SHOWCASE_FORWARDS[3]] {
        if forwards.start(forward.to_string()).await.is_err() {
            return false;
        }
    }
    let panel = |host: usize| {
        let (files, id) = (files.clone(), session(host));
        async move {
            files.open(id.clone()).await.ok()?;
            reached(|| files.state(id.clone()).actionable).await.then_some(())?;
            let state = files.state(id.clone());
            Some((id, state.path, state.visit))
        }
    };
    let step = |index: usize, total: u64, percent: Option<u64>| {
        let mock = mock.clone();
        async move {
            if !reached(|| mock.transfer_links().len() > index).await {
                return false;
            }
            let link = mock.transfer_links()[index].clone();
            let offset = percent.map_or(total, |percent| total / 100 * percent);
            link.set_progress(offset, total);
            link.emit(TransferEvent::Started {
                total,
                offset,
                discarded: None,
            });
            match percent {
                None => link.emit(TransferEvent::Finished(Ok(()))),
                Some(_) => link.hold(match link.request.direction {
                    Direction::Download => OVERVIEW_DOWNLOAD_RATE,
                    Direction::Upload => OVERVIEW_UPLOAD_RATE,
                }),
            }
            true
        }
    };
    let upload = |index: usize, (name, size, host, percent): (&str, u64, usize, Option<u64>)| {
        let local = vec![format!("{OVERVIEW_LOCAL}/{name}")];
        let (transfers, panel, step) = (transfers.clone(), &panel, &step);
        async move {
            let Some((id, dir, visit)) = panel(host).await else { return false };
            transfers.upload(id, dir, visit, local, None).await.is_ok() && step(index, size, percent).await
        }
    };
    for (index, sent) in OVERVIEW_UPLOADS.into_iter().take(2).enumerate() {
        if !upload(index, sent).await {
            return false;
        }
    }
    let (name, host, percent) = OVERVIEW_DOWNLOAD;
    let Some((id, dir, visit)) = panel(host).await else { return false };
    let row = files.rows(id.clone(), 0, 100).rows.into_iter().find(|row| row.name == name);
    let Some((row, size)) = row.and_then(|row| Some((row.id, row.size?))) else {
        return false;
    };
    let local = format!("{OVERVIEW_LOCAL}/{name}");
    if transfers.download_to(id, dir, visit, row, local).await.is_err() || !step(2, size, Some(percent)).await || !upload(3, OVERVIEW_UPLOADS[2]).await {
        return false;
    }
    if !reached(|| {
        transfers
            .state()
            .rows
            .iter()
            .filter(|row| row.rates.iter().flatten().any(|rate| *rate > 0))
            .count()
            == 2
    })
    .await
    {
        return false;
    }
    transfers.backfill_rates();
    let feed = |host: usize, bytes: &[u8]| {
        sessions.terminal(&session(host)).is_some_and(|terminal| {
            terminal.feed(bytes);
            terminal.flush_pending();
            true
        })
    };
    feed(OVERVIEW[0].0, b"\x07") && feed(OVERVIEW[1].0, b"tail -f /var/log/app/app.log\r\n")
}

const EXAMPLE_CONF: &str = r#"server {
    listen 443 ssl;
    server_name example.com www.example.com;
    root /var/www/example;

    # 静态文件缓存 30 天
    location ~* \.(js|css|png)$ {
        expires 30d;
        add_header Cache-Control "public";
    }

    location / {
        try_files $uri $uri/ /index.php?$args;
    }

    location ~ \.php$ {
        fastcgi_pass unix:/run/php/php8.2-fpm.sock;
        include fastcgi_params;
    }
}
"#;

impl State {
    pub(super) fn skipped_rows(&self, source: Source) -> Vec<Skipped> {
        let mut skipped = self.import_skipped.clone();
        if source == Source::FinalShell && !self.import_records.is_empty() {
            skipped.extend(["deleted-itself", "in-trashed-folder"].map(|name| Skipped {
                name: name.into(),
                origin: Origin {
                    file: format!("{name}_connect_config.json").into(),
                    line: None,
                },
                reason: SkipReason::Trashed,
            }));
        }
        skipped
    }
}

pub(super) fn showcase_records(existing: &ConnectionProfile, config: &str) -> Vec<Record> {
    let record = |name: &str, host: &str, user: &str, auth: AuthSpec, line: u32| Record {
        name: name.into(),
        host: host.into(),
        port: 22,
        user: user.into(),
        group: vec!["Imported".into()],
        notes: String::new(),
        auth: vec![auth],
        jump: Vec::new(),
        proxy: None,
        known_hosts: None,
        password: None,
        proxy_password: None,
        incomplete: Vec::new(),
        ignored: Vec::new(),
        origin: Origin {
            file: config.into(),
            line: Some(line),
        },
    };
    let key = PathBuf::from(HOME).join(".ssh/id_ed25519");
    vec![
        record("edge-1", "203.0.113.10", "ops", AuthSpec::Agent, 1),
        record("edge-2", "203.0.113.11", "ops", AuthSpec::KeyFile { path: key, explicit: true }, 5),
        Record {
            port: existing.port,
            notes: "imported".into(),
            ..record(&existing.name, &existing.host, &existing.user, AuthSpec::Password, 9)
        },
        record("edge-1 copy", "203.0.113.10", "ops", AuthSpec::Agent, 13),
        Record {
            incomplete: vec![Incomplete::MissingUser],
            ..record("no-user", "203.0.113.12", "", AuthSpec::Agent, 17)
        },
        Record {
            password: Some(rokan_core::import::Secret::plain(Zeroizing::new("mock".into()))),
            ..record("legacy", "203.0.113.13", "admin", AuthSpec::Password, 21)
        },
    ]
}

impl State {
    pub(super) fn showcase(&mut self) {
        self.populate(SHOWCASE_HOSTS.len() as u32, 0);
        let group = |id, parent, name: &str| Group {
            id,
            parent,
            name: name.into(),
            updated_at: NOW,
        };
        self.groups = vec![
            group(SHOWCASE_PRODUCTION, None, "Production"),
            group(SHOWCASE_DATABASES, Some(SHOWCASE_PRODUCTION), "Databases"),
            group(SHOWCASE_STAGING, None, "Staging"),
        ];
        let groups = [Some(SHOWCASE_PRODUCTION), Some(SHOWCASE_DATABASES), Some(SHOWCASE_STAGING), None];
        for (i, profile) in self.connections.iter_mut().enumerate() {
            profile.id = SHOWCASE_HOSTS[i];
            profile.group = groups[i % groups.len()];
        }
        let config = format!("{HOME}/.ssh/config");
        let hosts = &mut self.connections;
        hosts[11].user = "mock".into();
        hosts[12].name = "Mac mini".into();
        hosts[12].user = "alex".into();
        hosts[12].tags = vec!["macOS".into()];
        hosts[0].favorite = true;
        hosts[1].favorite = true;
        hosts[1].options = ConnectionOptions {
            keepalive: 60,
            startup: "tmux new -A -s main".into(),
            encoding: "gb18030".into(),
            forward_agent: true,
            shell_integration: false,
            ..Default::default()
        };
        hosts[2].incomplete = vec![Incomplete::UnsupportedOption {
            option: "ProxyCommand".into(),
            file: config.clone(),
            line: 12,
        }];
        hosts[3].jump = vec![SHOWCASE_HOSTS[0]];
        hosts[3].proxy = Some(ProxyConfig {
            kind: ProxyKind::Socks5,
            host: "127.0.0.1".into(),
            port: 1080,
            user: None,
        });
        hosts[4].auth = vec![AuthRef::Password];
        hosts[5].auth = vec![AuthRef::KeyboardInteractive];
        hosts[6].auth = vec![AuthRef::Key(SHOWCASE_DEPLOY_KEY)];
        self.passwords.insert(SHOWCASE_HOSTS[4]);
        let key = |id, name: &str| KeyInfo {
            id,
            name: name.into(),
            algorithm: "ssh-ed25519".into(),
            public_openssh: format!("ssh-ed25519 AAAAmock{name} rokan"),
            fingerprint: format!("SHA256:mock{name}"),
            created_at: NOW,
            updated_at: NOW,
        };
        self.keys = vec![key(SHOWCASE_DEPLOY_KEY, "deploy"), key(SHOWCASE_SPARE_KEY, "spare")];
        let records = [
            (6, WriteStatus::Pending, VerifyStatus::NotRun),
            (7, WriteStatus::AlreadyPresentRestricted, VerifyStatus::Verified),
            (8, WriteStatus::Unsupported, VerifyStatus::NotRun),
            (9, WriteStatus::AlreadyPresent, VerifyStatus::Pending),
        ];
        self.deployments = records
            .into_iter()
            .zip(SHOWCASE_DEPLOYMENTS)
            .map(|((n, write, verify), id)| {
                let profile = &self.connections[n];
                Deployment {
                    id,
                    connection: profile.id,
                    key: SHOWCASE_DEPLOY_KEY,
                    fingerprint: self.keys[0].fingerprint.clone(),
                    target: endpoint_of(profile),
                    user: profile.user.clone(),
                    revision: profile.revision,
                    write,
                    verify,
                    updated_at: NOW,
                    line: super::deployment::tagged(&self.keys[0], id),
                    revoke: None,
                }
            })
            .collect();
        let p256 = EcdsaPublicKey::NistP256(EncodedPoint::<U32>::from_affine_coordinates(&P256_X.into(), &P256_Y.into(), false));
        let trusted = vec![ed25519(0xb7), PublicKey::new(KeyData::Ecdsa(p256), "")];
        self.trusted.insert(endpoint_of(&self.connections[7]), trusted);
        self.import_records = showcase_records(&self.connections[9], &config);
        self.import_skipped = vec![Skipped {
            name: "telnet-box".into(),
            origin: Origin {
                file: config.into(),
                line: Some(25),
            },
            reason: SkipReason::NotSsh,
        }];
        use ForwardKind::{Dynamic, Local, Remote};
        let forwards = [
            (0, "Grafana", Local, "127.0.0.1", 3000, "127.0.0.1", 3000),
            (0, "SOCKS proxy", Dynamic, "127.0.0.1", 1080, "", 0),
            (4, "Webhook receiver", Remote, "", 9000, "127.0.0.1", 8080),
            (1, "Postgres", Local, "127.0.0.1", 15432, "127.0.0.1", 5432),
            (5, "Redis", Local, "127.0.0.1", 16379, "127.0.0.1", 6379),
            (6, "Admin panel", Local, "127.0.0.1", 8443, "admin.staging.internal", 443),
            (6, "Dev server", Remote, "localhost", 8081, "127.0.0.1", 5173),
            (7, "Jupyter", Local, "::1", 8888, "127.0.0.1", 8888),
        ];
        self.forwards = forwards
            .into_iter()
            .zip(SHOWCASE_FORWARDS)
            .map(|((host, name, kind, bind, port, target_host, target_port), id)| Forward {
                id,
                draft: ForwardDraft {
                    connection: SHOWCASE_HOSTS[host],
                    name: name.into(),
                    kind,
                    bind: bind.into(),
                    port,
                    target_host: target_host.into(),
                    target_port,
                    auto_start: name == "Admin panel",
                },
                created_at: NOW,
                updated_at: NOW,
            })
            .collect();
        for (i, version, single, score) in [
            (0, 1, 750, 1425.0),
            (4, 1, 630, 1198.0),
            (0, 0, 470, 901.0),
            (2, 0, 410, 780.0),
            (0, 1, 710, 1340.0),
        ] {
            use rokan_bench::Item::*;
            let connection = SHOWCASE_HOSTS[i];
            let offset = self.bench_results.len() as i64;
            self.bench_results.push(rokan_core::vault::secrets::BenchResult {
                id: 5 - offset,
                connection,
                at: NOW - offset * 86400,
                outcome: demo_bench(&[Cpu, Memory, Disk], version, single, score),
                info: demo_info(connection),
            });
        }
        let mac = AgentTarget {
            system: AgentSystem::Mac,
            arch: AgentArch::Aarch64,
        };
        for (index, installed) in [
            Installed::Running,
            Installed::Absent,
            Installed::Stopped,
            Installed::Denied,
            Installed::AppOutdated,
            Installed::Absent,
            Installed::Installing,
            Installed::Upgrading,
            Installed::Removing,
        ]
        .into_iter()
        .enumerate()
        {
            let index = index + 11;
            let mut info = AgentInfo::linux(installed);
            if index >= 13 {
                self.connections[index].tags = vec!["agent".into()];
                self.connections[index].name = ["worker-02", "ops-01", "edge-03", "alpine-01", "worker-03", "node-03", "staging-04"][index - 13].into();
            }
            if index == 11 {
                info.others = 2;
            }
            if index == 14 {
                self.connections[index].user = "deploy".into();
                info.root = rokan_core::ssh::RootAccess::Password;
            }
            info.init = index != 16;
            let monitor = self.monitor(SHOWCASE_HOSTS[index]);
            if index == 12 {
                info.target = mac;
                monitor.script = MockMonitor::Unsupported;
            }
            monitor.agent = Some(MockAgent {
                probe: Ok(Some(info)),
                install: Ok(()),
                uninstall: Ok(()),
                upgrade: Ok(()),
                root_check: Ok(()),
                past: None,
            });
        }
        self.costs = super::costs::board();
        self.management.entry(SHOWCASE_HOSTS[11]).or_default().seed_sites(0);
        self.management.insert(SHOWCASE_HOSTS[12], manage::Fixture::mac());
        let modified = NOW as u64;
        for host in SHOWCASE_HOSTS {
            let remote = self.remote(host);
            remote.put_file("/home/mock/.bashrc", 220, modified, 0o644);
            remote.put_dir("/home/mock/.config");
            remote.put_dir("/home/mock/logs");
            remote.put_file("/home/mock/logs/app.log", 1_048_576, modified, 0o644);
            remote.put_file("/home/mock/logs/error.log", 2_048, modified, 0o644);
            remote.put_dir("/home/mock/releases");
            remote.put_dir("/home/mock/releases/41");
            remote.put_dir("/home/mock/releases/42");
            remote.put_link("/home/mock/current", "releases/42");
            remote.put_file("/home/mock/deploy.sh", 1_536, modified, 0o755);
            remote.put_file("/home/mock/notes.txt", 12, modified, 0o644);
            remote.put_file("/home/mock/backup.tar.gz", 734_003_200, modified, 0o600);
            remote.put_other("/home/mock/app.sock");
            remote.put_content("/etc/nginx/conf.d/example.conf", EXAMPLE_CONF, modified, 0o644);
            remote.put_content("/etc/nginx/conf.d/legacy.conf", encoding_rs::GBK.encode(EXAMPLE_CONF).0, modified, 0o644);
            remote.put_content("/usr/local/bin/app", b"\x7fELF\x02\x01\x01\0".repeat(2_048), modified, 0o755);
            remote.put_file("/var/log/nginx/access.log", 3_435_973_836, modified, 0o644);
        }
    }

    pub(super) fn populate(&mut self, connections: u32, groups: u32) {
        for n in 0..groups {
            let id = self.next_id();
            self.groups.push(Group {
                id,
                parent: None,
                name: format!("group-{n}"),
                updated_at: NOW,
            });
        }
        for n in 1..=connections {
            let kind = ["web", "db", "cache"][n as usize % 3];
            let id = self.next_id();
            self.connections.push(ConnectionProfile {
                id,
                revision: 1,
                name: format!("{kind}-{n}"),
                host: format!("10.{}.{}.{}", n / 65536, n / 256 % 256, n % 256),
                port: 22,
                user: "root".into(),
                auth: vec![AuthRef::Agent],
                jump: Vec::new(),
                proxy: None,
                known_hosts: None,
                group: (groups > 0).then(|| self.groups[(n % groups) as usize].id),
                notes: String::new(),
                incomplete: Vec::new(),
                tags: vec![kind.into(), if n % 2 == 0 { "prod" } else { "staging" }.into()],
                favorite: false,
                last_used_at: Some(NOW - 60 * i64::from(n)),
                created_at: NOW,
                updated_at: NOW,
                edit_version: 1,
                options: ConnectionOptions::default(),
            });
        }
        self.settings = Some(br#"{"format":1,"welcome_done":true}"#.to_vec());
    }

    pub(super) fn overview(&mut self) {
        self.showcase();
        self.settings = Some(br#"{"format":1,"welcome_done":true,"monitor_disk_limit":85}"#.to_vec());
        let gib = 1 << 30;
        for &(n, (os, short), kernel, ms, usage, disk) in &OVERVIEW {
            let monitored = self.monitor(SHOWCASE_HOSTS[n]);
            monitored.script = MockMonitor::Steady(usage);
            monitored.system = Some(System {
                os: os.into(),
                short: short.into(),
                distro_id: if short.starts_with("Ubuntu") { "ubuntu" } else { "debian" }.into(),
                kernel: kernel.into(),
            });
            monitored.latency = Some(Duration::from_millis(ms));
            let root = Filesystem {
                display_name: None,
                path: "/".into(),
                total: 100 * gib,
                used: disk * gib,
                available: (100 - disk) * gib,
            };
            let mut filesystems = vec![root];
            if n == 0 {
                filesystems.push(Filesystem {
                    display_name: None,
                    path: "/data".into(),
                    total: 500 * gib,
                    used: 318 * gib,
                    available: 182 * gib,
                });
                filesystems.push(Filesystem {
                    display_name: None,
                    path: "/boot".into(),
                    total: gib,
                    used: gib / 5,
                    available: gib * 4 / 5,
                });
            }
            monitored.filesystems = Some(Some(filesystems));
        }
        if let Some(profile) = self.connections.iter_mut().find(|profile| profile.id == SHOWCASE_HOSTS[0]) {
            profile.options.keep = true;
        }
        let modified = NOW as u64;
        let remote = self.remote(SHOWCASE_HOSTS[0]);
        remote.put_dir("/root/app/logs");
        remote.put_dir("/root/app/src");
        remote.put_file("/root/app/compose.yaml", 1_843, modified, 0o644);
        remote.put_file("/root/app/.env.production", 612, modified, 0o600);
        remote.put_file("/root/app/Cargo.toml", 2_355, modified, 0o644);
        for (name, size, _, _) in OVERVIEW_UPLOADS {
            let entry = LocalEntry {
                kind: Kind::File,
                link: false,
                size,
                modified: None,
                nanos: 0,
            };
            self.locals.insert(format!("{OVERVIEW_LOCAL}/{name}").into(), entry);
        }
    }
}
