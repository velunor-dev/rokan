//! Language switching and model notifications. Hold `LOCK` across each test because the
//! current language is process-wide and Cargo can run this binary's tests concurrently.

use jiff::{
    civil::date,
    tz::{TimeZone, offset},
};
use rokan_app::format::{duration, relative_time, relative_time_in};
use rokan_app::i18n::{Arg, LanguageChoice, current, current_language, label, set_language, t, tf};

static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(target_os = "linux")]
const UNAVAILABLE: [&str; 2] = ["系统密钥环不可用", "System keyring unavailable"];
#[cfg(not(target_os = "linux"))]
const UNAVAILABLE: [&str; 2] = ["钥匙串不可用", "Keychain unavailable"];

fn tz() -> TimeZone {
    TimeZone::fixed(offset(8))
}

fn at(year: i16, month: i8, day: i8, hour: i8, minute: i8) -> i64 {
    date(year, month, day)
        .at(hour, minute, 0, 0)
        .to_zoned_datetime(tz())
        .unwrap()
        .timestamp()
        .as_second()
}

fn system(locale: &str) -> rokan_app::app::SystemInfo {
    rokan_app::app::SystemInfo {
        locale: locale.into(),
        preferred_scale: 100,
    }
}

fn tag(tag: &str) -> LanguageChoice {
    LanguageChoice::Tag { tag: tag.into() }
}

#[test]
fn i18n_system_locale_matching() {
    let _guard = LOCK.blocking_lock();
    let system = LanguageChoice::System;
    for (choice, locale, expected) in [
        (&system, "zh_CN", "zh-Hans"),
        (&system, "en-US", "en"),
        (&system, "zh-Hans-CN", "zh-Hans"),
        (&system, "zh-TW", "zh-Hans"),
        (&system, "zh-Hant-TW", "zh-Hans"),
        (&system, "zh", "zh-Hans"),
        (&system, "zh-HK", "zh-Hans"),
        (&system, "ja-JP", "ja"),
        (&system, "ko-KR", "ko"),
        (&system, "ru-RU", "ru"),
        (&system, "zh-SG", "zh-Hans"),
        (&system, "fr-FR", "en"),
        (&tag("zh-Hans"), "en-US", "zh-Hans"),
        (&tag("xx"), "fr-FR", "en"),
        (&tag("xx"), "zh_CN", "zh-Hans"),
    ] {
        set_language(choice, locale);
        assert_eq!(current(), expected, "{choice:?} {locale}");
        let now = match expected {
            "zh-Hans" => "刚刚",
            "ja" => "たった今",
            "ko" => "방금",
            "ru" => "только что",
            _ => "just now",
        };
        assert_eq!(t("time-just-now"), now);
    }

    let hosts = |n| tf("hosts-count", &[("n", Arg::Num(n))]);
    set_language(&tag("en"), "");
    assert_eq!((hosts(1), hosts(2)), ("1 host".into(), "2 hosts".into()));
    set_language(&tag("ru"), "");
    for (n, expected) in [(1, "1 хост"), (2, "2 хоста"), (5, "5 хостов"), (11, "11 хостов"), (21, "21 хост")] {
        assert_eq!(hosts(n), expected);
    }
    set_language(&tag("zh-Hans"), "");
    assert_eq!((hosts(1), hosts(2)), ("主机 1".into(), "主机 2".into()));
}

#[test]
fn i18n_numbers_follow_the_language() {
    let _guard = LOCK.blocking_lock();
    for (lang, count, rate) in [
        ("ru", "10\u{a0}000", "1,5 MB/s"),
        ("en", "10,000", "1.5 MB/s"),
        ("zh-Hans", "10,000", "1.5 MB/s"),
        ("ja", "10,000", "1.5 MB/s"),
        ("ko", "10,000", "1.5 MB/s"),
    ] {
        set_language(&tag(lang), "");
        assert_eq!(rokan_app::format::count(10_000), count);
        assert_eq!(rokan_app::format::rate(1536 * 1024), rate);
    }
}

#[test]
fn label_switches_without_english_fallback() {
    let _guard = LOCK.blocking_lock();
    set_language(&tag("en"), "en");
    assert_eq!((label("language-name".into()), current_language()), ("English".into(), "en".into()));
    let sudo = || tf("prompt-sudo-uninstall", &[("host", Arg::Str("db".into())), ("user", Arg::Str("alex".into()))]);
    assert_eq!(
        sudo(),
        "Uninstalling the agent on db requires root privileges. Enter the sudo password for alex."
    );
    set_language(&tag("zh-Hans"), "en");
    assert_eq!((label("language-name".into()), current_language()), ("简体中文".into(), "zh-Hans".into()));
    assert_eq!(sudo(), "在「db」上卸载 agent 需要 root 权限。请输入「alex」的 sudo\u{a0}密码。");
    set_language(&tag("ru"), "en");
    assert_eq!(label("ui-no-such-id".into()), "ui-no-such-id");
    assert_eq!(label("error-key-unsupported".into()), "Тип ключа {$algorithm} не поддерживается");
}

#[test]
fn relative_and_dates_in_chinese() {
    let _guard = LOCK.blocking_lock();
    set_language(&tag("zh-Hans"), "");
    let now = at(2026, 11, 30, 10, 0);
    let rel = |ts| relative_time_in(ts, now, &tz(), &current());
    assert_eq!(rel(now - 59), "刚刚");
    assert_eq!(rel(now - 60), "1 分钟前");
    assert_eq!(rel(now - 59 * 60 - 59), "59 分钟前");
    assert_eq!(rel(at(2026, 11, 30, 0, 0)), "10 小时前");
    assert_eq!(rel(at(2026, 11, 29, 23, 59)), "昨天 23:59");
    assert_eq!(rel(at(2026, 11, 28, 23, 59)), "11 月 28 日");
    assert_eq!(rel(at(2026, 1, 1, 0, 0)), "1 月 1 日");
    assert_eq!(rel(at(2025, 12, 31, 23, 59)), "2025-12-31");
    assert_eq!(rel(now + 60), "刚刚");
    assert_eq!(rel(now + 301), "2026-11-30 10:05");
    assert_eq!(rel(i64::MAX), "—");
    assert_eq!(
        relative_time_in(at(2026, 11, 30, 23, 55), at(2026, 12, 1, 0, 10), &tz(), &current()),
        "15 分钟前"
    );
    assert_eq!(
        relative_time_in(at(2026, 11, 30, 22, 0), at(2026, 12, 1, 8, 0), &tz(), &current()),
        "昨天 22:00"
    );
    assert_eq!(relative_time(now - 120, Some(now)), "2 分钟前");
    assert_eq!(duration(59), "59 秒");
    assert_eq!(duration(3599), "59 分 59 秒");
    assert_eq!(duration(25 * 3600 + 61), "25 小时 1 分");
}

#[cfg(feature = "mock")]
mod mock_app {
    use super::{LOCK, UNAVAILABLE, set_language, system, tag};
    use rokan_app::app::{App, AppError, BootState, Listener, ModelId};
    use rokan_app::backend::mock::{MockBackend, MockMonitor, MockScenario, MockSignalled, method};
    use rokan_app::backend::{Backend, LocalEntry, SourceKind};
    use rokan_app::i18n::{current, current_language};
    use rokan_app::import::ImportTarget;
    use rokan_app::monitor::{MonitorSlot, MonitorStatus};
    use rokan_app::processes::ProcessAction;
    use rokan_app::sessions::SessionStatus;
    use rokan_app::transfers::TransferState;
    use rokan_core::collect::Signalled;
    use rokan_core::connections::{AuthRef, ConnectionDraft, SecretChange};
    use rokan_core::import::{Action, AuthPreview, ImportPreview, ImportReport, PreviewItem};
    use rokan_core::import::{Incomplete, Origin};
    use rokan_core::ssh::{FileError, Kind, SftpError, TransferEvent};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use tokio::runtime::Handle;

    #[derive(Default)]
    struct Changes(Mutex<Vec<ModelId>>);

    impl Changes {
        fn take(&self) -> Vec<ModelId> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    impl Listener for Changes {
        fn changed(&self, model: ModelId) {
            self.0.lock().unwrap().push(model);
        }

        fn clipboard(&self, _: String, _: u64, _: String) {}
    }

    async fn populated() -> (Arc<App>, Arc<MockBackend>) {
        let mock = MockBackend::new(MockScenario::Populated { connections: 1, groups: 0 });
        let app = App::with_backend(mock.clone(), Arc::new(Changes::default()), Handle::current());
        app.start(system("en-US"));
        until("boot finished", || app.state().boot == BootState::Ready).await;
        (app, mock)
    }

    #[tokio::test]
    async fn texts_read_before_the_start_are_told_to_be_old() {
        let _guard = LOCK.lock().await;
        for (saved, locale) in [("system", "zh-CN"), ("zh-Hans", "en-US")] {
            set_language(&tag("en"), "");
            let mock = MockBackend::new(MockScenario::FirstRun);
            mock.set_settings(Some(format!(r#"{{"format":1,"language":"{saved}"}}"#).into_bytes()));
            let changes = Arc::new(Changes::default());
            let app = App::with_backend(mock, changes.clone(), Handle::current());
            let transfers = app.transfers();
            let before = transfers.header().overview_summary;
            app.start(system(locale));
            until("boot finished", || app.state().boot == BootState::Ready).await;
            assert_ne!(transfers.header().overview_summary, before);
            let told = changes.take();
            for model in [ModelId::Transfers, ModelId::Activity, ModelId::Route, ModelId::Desktops] {
                assert!(told.contains(&model), "{saved}: {model:?}");
            }
            app.shutdown();
        }
    }

    #[tokio::test]
    async fn cloud_login_uses_current_language() {
        let _guard = LOCK.lock().await;
        let (app, _) = populated().await;
        for (language, code) in [("ru", "ru"), ("zh-Hans", "zh"), ("en", "en"), ("ja", "ja"), ("ko", "ko")] {
            app.settings().set_language(tag(language)).await.unwrap();
            use rokan_app::cloud::{CloudResult, CloudSheet};
            app.cloud().open_sheet(CloudSheet::Login, false);
            let CloudResult::Login { url, .. } = app.cloud().begin_login(None).unwrap().wait().await.unwrap() else {
                panic!()
            };
            assert!(url.ends_with(&format!("&lang={code}")), "{language}");
            app.cloud().close_sheet();
        }
        app.shutdown();
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn keystore_message(app: &App) -> String {
        match app.state().boot {
            BootState::KeyStoreUnavailable { message, .. } => message,
            other => panic!("{other:?}"),
        }
    }

    fn draft(name: &str) -> ConnectionDraft {
        ConnectionDraft {
            name: name.into(),
            host: format!("{name}.example"),
            port: 22,
            user: "root".into(),
            auth: vec![AuthRef::Agent],
            jump: Vec::new(),
            proxy: None,
            known_hosts: None,
            group: None,
            notes: String::new(),
            incomplete: Vec::new(),
            tags: Vec::new(),
            favorite: false,
            options: Default::default(),
        }
    }

    fn missing_user(name: &str) -> PreviewItem {
        PreviewItem {
            index: 0,
            name: name.into(),
            host: format!("{name}.example"),
            port: 22,
            user: String::new(),
            group: Vec::new(),
            notes: String::new(),
            has_password: true,
            has_proxy_password: false,
            auth: vec![AuthPreview::Password],
            jump: Vec::new(),
            proxy: None,
            incomplete: vec![Incomplete::MissingUser],
            blocked_by: Vec::new(),
            ignored: Vec::new(),
            origin: Origin {
                file: "/h/hosts.csv".into(),
                line: Some(2),
            },
            duplicate: None,
            default_action: Action::Create,
        }
    }

    #[tokio::test]
    async fn confirmed_stop_survives_a_language_switch() {
        use rokan_app::backend::mock::SHOWCASE_HOSTS;
        use rokan_app::containers::{ContainerAction, ContainerStatus};
        let _guard = LOCK.lock().await;
        let app = App::with_backend(MockBackend::new(MockScenario::Showcase), Arc::new(Changes::default()), Handle::current());
        app.start(system("en-US"));
        until("boot finished", || app.state().boot == BootState::Ready).await;
        app.hosts().reload().await.unwrap();
        let model = app.containers();
        model.watch_target(SHOWCASE_HOSTS[0].to_string(), None, false);
        until("containers", || model.state().status == ContainerStatus::Ready).await;
        let id = model.state().selected.unwrap();
        model.request_action(id.clone(), ContainerAction::Stop);
        let english = model.state().pending.unwrap();
        model.answer_request(english.id, false, false);
        app.settings().set_language(tag("zh-Hans")).await.unwrap();
        model.request_action(id, ContainerAction::Stop);
        let chinese = model.state().pending.unwrap();
        assert_ne!(chinese.confirmation.title, english.confirmation.title);
        assert_eq!(chinese.confirmation.key, english.confirmation.key);
        app.settings().set_language(tag("en")).await.unwrap();
        model.answer_request(chinese.id, true, false);
        until("stopped", || model.state().selected_row.is_some_and(|row| row.state == "exited")).await;
        assert!(model.state().activity[0].success);
    }

    #[tokio::test]
    async fn container_reasons_follow_the_language() {
        use rokan_app::backend::mock::SHOWCASE_HOSTS;
        use rokan_app::containers::ContainerStatus;
        let _guard = LOCK.lock().await;
        let app = App::with_backend(MockBackend::new(MockScenario::Showcase), Arc::new(Changes::default()), Handle::current());
        app.start(system("en-US"));
        until("boot finished", || app.state().boot == BootState::Ready).await;
        app.hosts().reload().await.unwrap();
        let (settings, model) = (app.settings(), app.containers());
        settings.set_language(tag("en")).await.unwrap();
        model.watch_target("gone".into(), None, false);
        assert_eq!(model.state().message, "The host is unavailable. Try connecting again.");
        let before = model.versions().revision;
        settings.set_language(tag("zh-Hans")).await.unwrap();
        assert_ne!(model.versions().revision, before);
        assert_eq!(model.state().message, "主机连接失败，请重试。");

        model.watch_target(SHOWCASE_HOSTS[0].to_string(), None, false);
        until("containers", || model.state().status == ContainerStatus::Ready).await;
        let pull = || model.pull_delta(0, 0).data;
        for (image, reason, chinese, english) in [
            ("-x", "failure", "请输入有效的镜像名。", "Enter a valid image name."),
            ("nginx", "ended", "已停止拉取", "Pull cancelled."),
        ] {
            settings.set_language(tag("zh-Hans")).await.unwrap();
            model.versions();
            model.pull(image.into());
            if reason == "ended" {
                model.cancel_pull();
            }
            let said = || {
                let pull = pull();
                assert_eq!(pull.image, image);
                match reason {
                    "ended" => (pull.ended, pull.failure),
                    _ => (pull.failure, pull.ended),
                }
            };
            assert_eq!(said(), (Some(chinese.into()), None));
            let before = model.versions().pull_version;
            settings.set_language(tag("en")).await.unwrap();
            assert_ne!(model.versions().pull_version, before);
            assert_eq!(said(), (Some(english.into()), None));
        }
    }

    #[tokio::test]
    async fn history_rerenders_after_language_switch() {
        let _guard = LOCK.lock().await;
        let (app, mock) = populated().await;
        app.hosts().reload().await.unwrap();
        app.sessions().connect(mock.connections().await.unwrap()[0].id.to_string());
        until("connected activity recorded", || !app.activity().state().entries.is_empty()).await;
        let local = app.sessions().open_local();
        app.sessions().set_watched(false);
        app.sessions().terminal(&local).unwrap().feed(b"\x07");
        until("local notice published", || app.sessions().state().sessions.iter().any(|s| s.notice.is_some())).await;
        let english = app.activity().state().entries;
        app.settings().set_language(tag("zh-Hans")).await.unwrap();
        let chinese = app.activity().state().entries;
        app.settings().set_language(tag("en")).await.unwrap();
        assert_eq!(english.len(), 2);
        assert_eq!(english[0].id, chinese[0].id);
        assert_eq!(english[0].text, "Local · Terminal bell");
        assert_eq!(chinese[0].text, "本机 · 终端响铃");
        assert_eq!(english[1].id, chinese[1].id);
        assert_ne!(english[1].text, chinese[1].text);
        assert!(english[1].text.contains("db-1") && chinese[1].text.contains("db-1"));
    }

    #[tokio::test]
    async fn lock_unlock_and_language_switch_notify_pins() {
        use rokan_app::backend::mock::MockKnownSource;
        use rokan_app::sessions::HostKeyKind;
        let _guard = LOCK.lock().await;
        let changes = Arc::new(Changes::default());
        let app = App::mock(MockScenario::Populated { connections: 1, groups: 0 }, changes.clone());
        app.start(system("en"));
        until("boot ready", || app.state().boot == BootState::Ready).await;
        assert!(app.mock_host_key_issue(HostKeyKind::Mismatch, MockKnownSource::Rokan, None));
        let p = app.pins();
        p.pin(uuid::Uuid::from_u128(1).to_string()).await.unwrap();
        let en = p.state().rows[0].reason.clone().unwrap();
        app.set_password(None, "pw".into()).await.unwrap();
        changes.take();
        app.lock().await;
        assert!(changes.take().contains(&ModelId::Pins));
        assert!(p.state().rows[0].reason.is_none());
        app.unlock("pw".into()).await;
        assert!(changes.take().contains(&ModelId::Pins));
        app.settings().set_language(tag("zh-Hans")).await.unwrap();
        assert!(changes.take().contains(&ModelId::Pins));
        assert_ne!(en, p.state().rows[0].reason.clone().unwrap());
    }

    #[tokio::test]
    async fn language_change_notifies_all() {
        let _guard = LOCK.lock().await;
        let changes = Arc::new(Changes::default());
        let mock = MockBackend::new(MockScenario::KeyStoreUnavailable);
        let app = App::with_backend(mock.clone(), changes.clone(), Handle::current());
        app.start(system("en-US"));
        until("boot finished", || matches!(app.state().boot, BootState::KeyStoreUnavailable { .. })).await;
        assert_eq!(keystore_message(&app), UNAVAILABLE[1]);
        let titles = || app.hosts().state().columns.into_iter().map(|column| column.title).collect::<Vec<_>>();
        assert_eq!(
            titles()[..9],
            ["Name", "Address", "System", "CPU", "Memory", "Disk", "Load", "Net ↓ / ↑", "Latency"]
        );
        assert_eq!(
            titles()[9..],
            [
                "Expires",
                "User",
                "Port",
                "Group",
                "Tags",
                "Last used",
                "Login Method",
                "Status",
                "Uptime",
                "Kernel version",
                "Actions"
            ]
        );
        changes.take();

        let settings = app.settings();
        assert!(
            settings.set_language(tag("zh-Hans")).await.is_err(),
            "the backend is unlocked after the failed open"
        );
        let seen = changes.take();
        assert!(seen.contains(&ModelId::Activity), "{seen:?}");
        assert!(seen.contains(&ModelId::Files) && seen.contains(&ModelId::Transfers), "{seen:?}");
        assert!(seen.contains(&ModelId::Monitor) && seen.contains(&ModelId::Processes), "{seen:?}");
        assert_eq!(settings.state().language, tag("zh-Hans"));
        assert_eq!(current(), "zh-Hans");
        assert_eq!(keystore_message(&app), UNAVAILABLE[0]);
        assert!(seen.contains(&ModelId::Hosts), "{seen:?}");
        assert_eq!(titles()[..9], ["名称", "地址", "系统", "CPU", "内存", "磁盘", "负载", "网络 下 / 上", "延迟"]);
        assert_eq!(
            titles()[9..],
            [
                "到期",
                "用户",
                "端口",
                "分组",
                "标签",
                "最近使用",
                "登录方式",
                "状态",
                "运行时长",
                "内核版本",
                "操作"
            ]
        );

        mock.set_keystore_available(true);
        app.retry().await.unwrap();
        let mut incomplete = draft("alpha");
        (incomplete.user, incomplete.incomplete) = (String::new(), vec![Incomplete::MissingUser]);
        let alpha = mock
            .save_connection(None, incomplete, None, SecretChange::Keep, SecretChange::Keep)
            .await
            .unwrap();
        let editor = app.editor();
        editor.open(Some(alpha.id.to_string()), None).await.unwrap();
        assert!(editor.save(None).await.is_err());
        assert_eq!(editor.state().errors[0].message, "缺少用户名");
        changes.take();
        settings.set_language(tag("en")).await.unwrap();
        let seen = changes.take();
        for model in [
            ModelId::App,
            ModelId::Hosts,
            ModelId::Editor,
            ModelId::Prompts,
            ModelId::Sessions,
            ModelId::Import,
            ModelId::Keys,
            ModelId::Settings,
            ModelId::Forwards,
            ModelId::Batch,
            ModelId::Commands,
            ModelId::Files,
            ModelId::Transfers,
            ModelId::Monitor,
            ModelId::CertAlerts,
            ModelId::Processes,
            ModelId::Activity,
            ModelId::Tray,
            ModelId::Pins,
            ModelId::Containers,
            ModelId::Manage,
            ModelId::Ai,
            ModelId::Cloud,
        ] {
            assert!(seen.contains(&model), "missing {model:?} in {seen:?}");
        }
        assert_eq!(editor.state().errors[0].message, "User missing");

        editor.duplicate(alpha.id.to_string()).await.unwrap();
        assert_eq!(editor.state().name, "alpha copy");
        settings.set_language(tag("zh-Hans")).await.unwrap();
        assert_eq!(editor.state().name, "alpha 副本");
        editor.set_text(rokan_app::editor::EditorField::User, "tester".into());
        let id = editor.save(None).await.unwrap();
        settings.set_language(tag("en")).await.unwrap();
        assert_eq!(editor.state().name, "alpha 副本", "a saved copy keeps the name it was saved with");
        assert_eq!(editor.state().id, Some(id));

        let import = app.import();
        import.begin().await.unwrap();
        mock.push_preview(ImportPreview {
            items: vec![missing_user("alpha")],
            keys: Vec::new(),
            skipped: Vec::new(),
        });
        import.read(SourceKind::Csv, Some("/h/hosts.csv".into())).await.unwrap();
        assert_eq!(import.state().rows[0].details, ["User missing"]);
        changes.take();
        settings.set_language(tag("zh-Hans")).await.unwrap();
        assert!(changes.take().contains(&ModelId::Import));
        assert_eq!(import.state().rows[0].details, ["缺少用户名"]);
        mock.push_commit(Ok(ImportReport {
            created: vec![(0, alpha.id)],
            password_failed: vec![0],
            incomplete: vec![0],
            ..ImportReport::default()
        }));
        import.commit(ImportTarget::Keep, None).await.unwrap();
        let reasons = || {
            let report = import.state().report.unwrap();
            (report.password_failed[0].reason.clone(), report.warnings[0].reason.clone())
        };
        assert_eq!(reasons(), ("密码无法解密，未导入".into(), "缺少用户名".into()));
        changes.take();
        settings.set_language(tag("en")).await.unwrap();
        assert!(changes.take().contains(&ModelId::Import));
        assert_eq!(reasons(), ("Password not decryptable, not imported".into(), "User missing".into()));
    }

    #[tokio::test]
    async fn failed_transfer_and_paused_host_follow_the_same_language_switch() {
        let _guard = LOCK.lock().await;
        let (app, mock) = populated().await;
        let connection = mock.connections().await.unwrap()[0].id;

        mock.set_monitor(connection, MockMonitor::Paused);

        let session = app.sessions().connect(connection.to_string());
        let connected = || app.sessions().state().sessions[0].status == SessionStatus::Connected;
        until("the session connected", connected).await;
        app.files().open(session.clone()).await.unwrap();
        let entry = LocalEntry {
            kind: Kind::File,
            link: false,
            size: 10,
            modified: None,
            nanos: 0,
        };
        mock.set_local("/l/a.bin".into(), entry);
        let transfers = app.transfers();
        let place = app.files().state(session.clone());
        transfers.upload(session, place.path, place.visit, vec!["/l/a.bin".into()], None).await.unwrap();
        until("the transfer started", || mock.transfer_links().len() == 1).await;
        let denied = Err(FileError::Remote(SftpError::PermissionDenied));
        mock.transfer_links()[0].emit(TransferEvent::Finished(denied));
        let failed = || transfers.state().rows[0].state == TransferState::Failed;
        until("the transfer failed", failed).await;

        let monitor = app.monitor();
        monitor.claim(MonitorSlot::Dock, "panel".into(), Some(connection.to_string()));
        let host = || monitor.detail(MonitorSlot::Dock, None).host;
        let status = || host().map(|host| host.text.status);
        let notes = || {
            let overview = monitor.usage_since(None).changed.into_iter().map(|usage| usage.note).collect::<Vec<_>>();
            (host().map(|host| host.usage.note), overview)
        };
        until("the host paused", || host().is_some_and(|host| host.usage.status == MonitorStatus::Paused)).await;

        let settings = app.settings();
        settings.set_language(tag("en")).await.unwrap();
        assert_eq!(transfers.state().rows[0].status, "Permission denied", "English transfer");
        let paused = "Paused: the host's session limit is reached";
        assert_eq!(status().as_deref(), Some(paused));
        assert_eq!(notes(), (Some(paused.to_owned()), vec![paused.to_owned()]));
        settings.set_language(tag("zh-Hans")).await.unwrap();
        assert_eq!(transfers.state().rows[0].status, "权限不足", "Chinese transfer");
        let paused = "已暂停：主机会话数已达上限";
        assert_eq!(status().as_deref(), Some(paused));
        assert_eq!(notes(), (Some(paused.to_owned()), vec![paused.to_owned()]));
        settings.set_language(tag("en")).await.unwrap();
    }

    #[tokio::test]
    async fn processes_follow_the_language() {
        let _guard = LOCK.lock().await;
        let (app, mock) = populated().await;
        let host = mock.connections().await.unwrap()[0].id;
        let connection = host.to_string();
        let (settings, processes, monitor) = (app.settings(), app.processes(), app.monitor());
        let memory = || processes.state().columns.into_iter().find(|column| column.id == "memory").unwrap().title;
        let row = || {
            let header = processes.state();
            let page = processes.rows(0, header.shown);
            assert_eq!(header.version, page.version);
            page.rows.into_iter().find(|row| row.name == "app-worker")
        };
        let worker = || row().map(|row| row.state);
        settings.set_language(tag("en")).await.unwrap();
        processes.claim("panel".into(), Some(connection.clone()));
        assert_eq!((processes.state().note.as_str(), memory().as_str()), ("Waiting for the connection", "Memory"));
        settings.set_language(tag("zh-Hans")).await.unwrap();
        assert_eq!((processes.state().note.as_str(), memory().as_str()), ("等待连接", "内存"));

        app.sessions().connect(connection.clone());
        monitor.claim(MonitorSlot::Dock, "panel".into(), Some(connection.clone()));
        until("the collector opened", || {
            let host = monitor.detail(MonitorSlot::Dock, None).host;
            host.is_some_and(|host| host.usage.status == MonitorStatus::Live)
        })
        .await;
        processes.release("panel".into());
        processes.claim("panel".into(), Some(connection));
        until("the processes were listed", || worker().is_some()).await;
        assert_eq!(worker().as_deref(), Some("运行"));
        let id = row().unwrap().id;
        let before = processes.state();
        let confirmation = |action| processes.confirmation(id.clone(), action).map(|asked| (asked.title, asked.message));
        assert_eq!(
            confirmation(ProcessAction::End),
            Some((
                "结束进程「app-worker」？".to_owned(),
                "进程号 1205，用户「app」。进程将收到退出请求（TERM），可在退出前执行清理操作。".to_owned()
            ))
        );
        assert_eq!(
            confirmation(ProcessAction::Kill),
            Some((
                "强制结束进程「app-worker」？".to_owned(),
                "进程号 1205，用户「app」。进程将被立即终止（KILL），未保存的数据将丢失。".to_owned()
            ))
        );
        mock.set_signalled(host, MockSignalled::Answer(Signalled::Denied));
        let refused = |message: &str| Err(AppError::Failed { message: message.into() });
        let signal = |id: &str| tokio::time::timeout(Duration::from_secs(5), processes.signal(id.into(), ProcessAction::End));
        assert_eq!(signal("gone").await.expect("answered"), refused("进程已不在列表中"));
        assert_eq!(signal(&id).await.expect("answered"), refused("主机拒绝结束此进程"));
        settings.set_language(tag("en")).await.unwrap();
        assert_eq!(worker().as_deref(), Some("Running"));
        assert_eq!(signal("gone").await.expect("answered"), refused("This process is no longer in the list"));
        assert_eq!(signal(&id).await.expect("answered"), refused("The host did not allow ending this process"));
        assert_ne!(processes.state().version, before.version);
        processes.release("panel".into());
    }

    #[tokio::test]
    async fn start_applies_system_language() {
        let _guard = LOCK.lock().await;
        set_language(&tag("en"), "en");
        let mock = MockBackend::new(MockScenario::FirstRun);
        let gate = mock.gate(method::LOCK_DATA_DIR, 1);
        let app = App::with_backend(mock, Arc::new(Changes::default()), Handle::current());
        app.start(system("zh_CN"));
        assert_eq!(current_language(), "zh-Hans");
        gate.release();
        until("boot finished", || app.state().boot != BootState::Starting).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn later_choice_wins_over_boot_language() {
        let _guard = LOCK.lock().await;
        for _ in 0..300 {
            let mock = MockBackend::new(MockScenario::FirstRun);
            mock.set_settings(Some(br#"{"format":1,"language":"zh-Hans"}"#.to_vec()));
            let app = App::with_backend(mock, Arc::new(Changes::default()), Handle::current());
            let settings = app.settings();
            app.start(system("en-US"));
            tokio::time::timeout(Duration::from_secs(5), async {
                while settings.set_language(tag("en")).await.is_err() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("could not set English during startup");
            until("boot finished", || app.state().boot != BootState::Starting).await;
            assert_eq!((current(), settings.state().language), ("en".to_owned(), tag("en")));
        }
    }
}

mod keystore_boot {
    use super::{LOCK, UNAVAILABLE, set_language, system, tag};
    use rokan_app::app::{App, BootState, Listener, ModelId};
    use rokan_app::backend::real::{RealBackend, RealConfig};
    use rokan_core::keystore::{KeyStore, KeyStoreError, MemoryKeyStore};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use tokio::runtime::Handle;

    struct Quiet;

    impl Listener for Quiet {
        fn changed(&self, _: ModelId) {}

        fn clipboard(&self, _: String, _: u64, _: String) {}
    }

    async fn cause(keystore: Result<Arc<dyn KeyStore>, KeyStoreError>) -> [String; 2] {
        let (data, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(data.path().join("settings.json"), br#"{"format":1,"language":"zh-Hans"}"#).unwrap();
        let config = RealConfig {
            tools_endpoint: data.path().join("tools.sock"),
            data_dir: data.path().to_owned(),
            home: home.path().to_owned(),
            agents: None,
            restore_item: keystore.clone(),
            keystore,
            local_user: None,
            shell: "/bin/sh".into(),
            shell_args: Vec::new(),
        };
        let app = App::with_backend(RealBackend::new(config, Handle::current()), Arc::new(Quiet), Handle::current());
        app.start(system("en-US"));
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.state().boot == BootState::Starting {
            assert!(Instant::now() < deadline, "boot did not finish");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let message = || match app.state().boot {
            BootState::KeyStoreDenied { message } | BootState::KeyStoreUnavailable { message, code: None } => message,
            other => panic!("{other:?}"),
        };
        let saved = message();
        set_language(&tag("en"), "");
        let messages = [saved, message()];
        app.shutdown();
        messages
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn keystore_errors_name_the_cause() {
        let _guard = LOCK.lock().await;
        let store = Arc::new(MemoryKeyStore::new());
        store.fail_next_load(KeyStoreError::Rejected("denied".into()));
        let unavailable: Result<Arc<dyn KeyStore>, _> = Err(KeyStoreError::Unavailable("no keychain".into()));
        let rejected = match cfg!(target_os = "linux") {
            true => ["系统密钥环拒绝访问", "System keyring access denied"],
            false => ["钥匙串拒绝访问", "Keychain access denied"],
        };
        for (store, texts) in [(unavailable, UNAVAILABLE), (Ok(store), rejected)] {
            assert_eq!(cause(store).await, texts);
        }
    }
}
