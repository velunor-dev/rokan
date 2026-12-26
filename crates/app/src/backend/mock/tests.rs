use super::connections::ed25519;
use super::*;
use crate::backend::Backend;
use crate::testing::make;
use std::io;

fn draft(name: &str) -> ConnectionDraft {
    crate::testing::draft(name, &format!("{name}.example"), vec![AuthRef::Agent], Vec::new())
}

async fn create(mock: &MockBackend, draft: ConnectionDraft) -> BResult<ConnectionProfile> {
    mock.save_connection(None, draft, None, SecretChange::Keep, SecretChange::Keep).await
}

#[tokio::test]
async fn bench_reports_hide_embedded_addresses_and_login_names() {
    let (app, mock, _) = make(MockScenario::Management).await;
    for name in ["prod:192.0.2.1", "prod (deploy)", "web:[2001:db8::1]:22", "web:2001:db8::1", "db:192.0.2.1:22"] {
        mock.lock().connections[0].name = name.into();
        app.hosts().reload().await.unwrap();
        let report = app.bench().report_text(5);
        assert!(report.contains("Host") && !report.contains(name), "{report}");
    }
}

#[test]
fn swift_fixture_method_names() {
    assert_eq!(method::AGENT_INSTALL, "agent_install");
    assert_eq!(method::AGENT_UNINSTALL, "agent_uninstall");
    assert_eq!(method::CANCEL_RESTORE, "cancel_restore");
    assert_eq!(method::CHANGE_ROOT, "change_root");
    assert_eq!(method::COMMANDS, "commands");
    assert_eq!(method::CONNECTION, "connection");
    assert_eq!(method::CONNECTIONS, "connections");
    assert_eq!(method::DEPLOY, "deploy");
    assert_eq!(method::DERIVE_ROOT, "derive_root");
    assert_eq!(method::END_KEPT, "end_kept");
    assert_eq!(method::EXPORT_BACKUP, "export_backup");
    assert_eq!(method::FILES_LIST, "files_list");
    assert_eq!(method::FILES_MAKE_DIR, "files_make_dir");
    assert_eq!(method::FILES_REMOVE, "files_remove");
    assert_eq!(method::FILES_RENAME, "files_rename");
    assert_eq!(method::FILES_SET_MODE, "files_set_mode");
    assert_eq!(method::IMPORT_SOURCES, "import_sources");
    assert_eq!(method::INSPECT_BACKUP, "inspect_backup");
    assert_eq!(method::INSTALL_ROOT, "install_root");
    assert_eq!(method::LOCK, "lock");
    assert_eq!(method::MONITOR_PROCESSES, "monitor_processes");
    assert_eq!(method::MONITOR_SIGNAL, "monitor_signal");
    assert_eq!(method::OPEN_FILES, "open_files");
    assert_eq!(method::OPEN_SSH_TERMINAL, "open_ssh_terminal");
    assert_eq!(method::ORPHAN_MATCHES, "orphan_matches");
    assert_eq!(method::RECORD_COMMAND, "record_command");
    assert_eq!(method::RECOVERY_WORDS, "recovery_words");
    assert_eq!(method::REMOVE_PASSWORD, "remove_password");
    assert_eq!(method::RESET_PASSWORD, "reset_password");
    assert_eq!(method::REVOKE, "revoke");
    assert_eq!(method::SAVE_CONNECTION, "save_connection");
    assert_eq!(method::SAVE_FORWARD, "save_forward");
    assert_eq!(method::SAVE_SETTINGS, "save_settings");
    assert_eq!(method::SET_PASSWORD, "set_password");
    assert_eq!(method::STAGE_RESTORE, "stage_restore");
    assert_eq!(method::START_PIN, "start_pin");
    assert_eq!(method::TEST_CONNECTION, "test_connection");
}

#[tokio::test]
async fn user_and_unreadable_themes() {
    let (app, _, _rec) = make(MockScenario::UserThemes).await;
    let themes = app.settings().state().themes;
    let valid = |name: &str| themes.iter().find(|theme| theme.name == name).map(|theme| theme.valid);
    assert_eq!((valid("alt"), valid("broken")), (Some(true), Some(false)), "{themes:?}");

    let (app, _, _rec) = make(MockScenario::ThemesUnreadable).await;
    let state = app.settings().state();
    assert!(state.themes_error.is_some());
    assert_eq!(state.themes.iter().map(|theme| theme.name.as_str()).collect::<Vec<_>>(), ["dark"]);
}

fn batch() -> Arc<Batch> {
    Arc::new(Batch {
        source: Source::Csv,
        records: Vec::new(),
        skipped: Vec::new(),
    })
}

fn choices(keys: Vec<KeyChoice>) -> ImportChoices {
    ImportChoices {
        actions: Vec::new(),
        keys,
        group: ImportGroup::Keep,
    }
}

fn key_choice(path: &str, passphrase: Option<&str>) -> KeyChoice {
    KeyChoice {
        path: path.into(),
        fingerprint: "SHA256:k".into(),
        vault_key: None,
        import: true,
        passphrase: passphrase.map(|value| Zeroizing::new(value.to_owned())),
    }
}

#[tokio::test]
async fn import_drops_an_oversized_socks5_user_in_preview_and_commit() {
    let (_app, mock, _rec) = make(MockScenario::FirstRun).await;
    let csv = format!("host,user,proxy,proxy_password\nweb,root,socks5://{}@p:1080,pw\n", "a".repeat(256));
    let batch = Arc::new(rokan_core::import::tabular::csv(csv.as_bytes(), Path::new("/import.csv")).unwrap());
    let preview = mock.preview_import(batch.clone()).await.unwrap();
    let item = &preview.items[0];
    assert!(item.proxy.is_none());
    assert_eq!(item.incomplete, [Incomplete::InvalidValue { field: "proxy".into() }]);
    assert!(!item.has_proxy_password);
    assert_eq!(item.default_action, Action::Create);

    let choices = ImportChoices {
        actions: vec![(item.index, item.default_action)],
        keys: vec![],
        group: ImportGroup::Keep,
    };
    let report = mock.commit_import(batch, choices).await.unwrap();
    assert_eq!(report.incomplete, [0]);
    assert_eq!(report.created.len(), 1);
    let stored = mock.connection(report.created[0].1).await.unwrap().unwrap();
    assert!(stored.proxy.is_none());
    assert_eq!(stored.incomplete, item.incomplete);
}

#[tokio::test]
async fn import_overwrite_clears_the_password_of_a_discarded_proxy() {
    let (_app, mock, _rec) = make(MockScenario::FirstRun).await;
    let mut web = draft("web");
    web.proxy = Some(rokan_core::connections::ProxyConfig {
        kind: rokan_core::ssh::ProxyKind::Socks5,
        host: "p".into(),
        port: 1080,
        user: Some("u".into()),
    });
    let secret = SecretChange::Set(Zeroizing::new("test".into()));
    let web = mock.save_connection(None, web, None, SecretChange::Keep, secret).await.unwrap();
    for (user, kept) in [("u".to_owned(), true), ("a".repeat(256), false)] {
        assert!(mock.has_proxy_password(web.id).await.unwrap());
        let csv = format!("host,user,proxy\nweb.example,root,socks5://{user}@p:1080\n");
        let batch = Arc::new(rokan_core::import::tabular::csv(csv.as_bytes(), Path::new("/import.csv")).unwrap());
        let current = mock.connection(web.id).await.unwrap().unwrap();
        let overwrite = Action::Overwrite {
            id: web.id,
            revision: current.revision,
            edit_version: current.edit_version,
        };
        let choices = ImportChoices {
            actions: vec![(0, overwrite)],
            keys: Vec::new(),
            group: ImportGroup::Keep,
        };
        mock.commit_import(batch, choices).await.unwrap();
        assert_eq!(mock.connection(web.id).await.unwrap().unwrap().proxy.is_some(), kept);
        assert_eq!(mock.has_proxy_password(web.id).await.unwrap(), kept);
    }
}

#[tokio::test]
async fn import_overwrite_keeps_options() {
    let (_app, mock, _rec) = make(MockScenario::FirstRun).await;
    let options = ConnectionOptions {
        keepalive: 0,
        startup: "cd /srv".into(),
        encoding: "Shift_JIS".into(),
        forward_agent: true,
        shell_integration: false,
        ..Default::default()
    };
    let web = ConnectionDraft {
        options: options.clone(),
        ..draft("web")
    };
    let web = create(&mock, web).await.unwrap();
    let batch = Arc::new(Batch {
        source: Source::Csv,
        records: showcase_records(&web, "/import.csv"),
        skipped: Vec::new(),
    });
    let overwrite = Action::Overwrite {
        id: web.id,
        revision: web.revision,
        edit_version: web.edit_version,
    };
    let choices = ImportChoices {
        actions: vec![(0, Action::Create), (2, overwrite)],
        keys: Vec::new(),
        group: ImportGroup::Keep,
    };
    let report = mock.commit_import(batch, choices).await.unwrap();
    assert_eq!(report.overwritten, [(2, web.id)]);
    let after = mock.connection(web.id).await.unwrap().unwrap();
    assert_eq!((after.notes.as_str(), &after.options), ("imported", &options));
    let fresh = mock.connection(report.created[0].1).await.unwrap().unwrap();
    assert_eq!(fresh.options, ConnectionOptions::default());
}

#[tokio::test]
async fn lifecycle_errors_come_first() {
    let mock = MockBackend::new(MockScenario::FirstRun);
    let endpoint = Endpoint {
        host: "a.example".into(),
        port: 22,
    };
    let key = PublicKey::new(ssh_key::public::KeyData::Ed25519(ssh_key::public::Ed25519PublicKey([7; 32])), "");
    let resolved = mock.resolve_host_key(Uuid::nil(), 1, endpoint, key, TrustKind::Unknown, Vec::new());
    assert!(matches!(resolved.await, Err(BackendError::Unavailable)));
    assert!(matches!(mock.set_favorite(Vec::new(), true).await, Err(BackendError::Unavailable)));
    assert!(matches!(mock.move_connections(Vec::new(), None).await, Err(BackendError::Unavailable)));
}

#[tokio::test]
async fn seeded_host_keys_deduplicate_by_key_data() {
    let (_app, mock, _rec) = make(MockScenario::FirstRun).await;
    let at = |host: &str| Endpoint { host: host.into(), port: 22 };
    let named = |comment: &str| PublicKey::new(ed25519(7).key_data().clone(), comment);
    mock.add_host_key(at("Db.Example"), named("one"));
    mock.add_host_key(at("db.example"), named("two"));
    mock.add_host_key(at("[::1]"), named(""));
    mock.add_host_key(at("::1"), named("other"));
    assert_eq!(mock.trusted_host_keys(at("db.example")).await.unwrap().len(), 1);
    assert_eq!(mock.trusted_host_keys(at("::1")).await.unwrap().len(), 1);
}

#[tokio::test]
async fn secrets_checked_by_operation_or_slot() {
    let (_app, mock, _rec) = make(MockScenario::FirstRun).await;
    mock.expect_secret(method::SAVE_CONNECTION, "hunter2");
    mock.expect_secret("save_connection.proxy_password", "other");
    let password = SecretChange::Set(Zeroizing::new("hunter2".into()));
    mock.save_connection(None, draft("a"), None, password, SecretChange::Keep).await.unwrap();
    assert_eq!(mock.secret_matched(method::SAVE_CONNECTION), Some(true));
    assert_eq!(mock.secret_matched("save_connection.proxy_password"), Some(false));
    assert!(!format!("{:?}", mock.calls()).contains("hunter2"));

    mock.expect_secret(method::COMMIT_IMPORT, "second");
    mock.expect_secret("commit_import.passphrase./k/b", "second");
    mock.expect_secret("commit_import.passphrase./k/c", "first");
    let keys = vec![key_choice("/k/a", None), key_choice("/k/b", Some("first")), key_choice("/k/c", Some("second"))];
    mock.commit_import(batch(), choices(keys)).await.unwrap();
    assert_eq!(mock.secret_matched(method::COMMIT_IMPORT), Some(false));
    assert_eq!(mock.secret_matched("commit_import.passphrase./k/b"), Some(false));
    assert_eq!(mock.secret_matched("commit_import.passphrase./k/c"), Some(false));
    mock.expect_secret(method::COMMIT_IMPORT, "first");
    mock.expect_secret("commit_import.passphrase./k/c", "second");
    let keys = vec![key_choice("/k/b", Some("first")), key_choice("/k/c", Some("second"))];
    mock.commit_import(batch(), choices(keys)).await.unwrap();
    assert_eq!(mock.secret_matched(method::COMMIT_IMPORT), Some(true));
    assert_eq!(mock.secret_matched("commit_import.passphrase./k/c"), Some(true));
    assert!(!format!("{:?}", mock.calls()).contains("second"));
}

#[tokio::test]
async fn showcase_import_updates_seeded_hosts_and_adds_a_key() {
    use crate::import::{ImportStep, RowAction};

    use crate::deployments::{DeploymentAction, DeploymentOutcome};
    let (app, mock, _) = make(MockScenario::Showcase).await;
    let connections = mock.connections().await.unwrap();
    assert!(mock.has_password(SHOWCASE_HOSTS[4]).await.unwrap());

    let keys = app.keys();
    keys.reload().await.unwrap();
    let names: Vec<String> = keys.state().keys.into_iter().map(|key| key.name).collect();
    assert_eq!(names, ["deploy", "spare"]);
    keys.select(SHOWCASE_DEPLOY_KEY.to_string());
    let deployments = keys.state().selected.unwrap().deployments;
    let outcomes: Vec<DeploymentOutcome> = deployments.iter().map(|d| d.status.outcome).collect();
    assert_eq!(
        outcomes,
        [
            DeploymentOutcome::Warning,
            DeploymentOutcome::Warning,
            DeploymentOutcome::Failed,
            DeploymentOutcome::Pending
        ]
    );
    assert_eq!(
        (deployments[0].status.action, deployments[2].status.action),
        (Some(DeploymentAction::Resume), None)
    );
    let message = keys.delete(SHOWCASE_DEPLOY_KEY.to_string(), Vec::new()).await.unwrap_err().to_string();
    assert!(message.contains(&connections[6].name), "{message}");

    let editor = app.editor();
    editor.open(Some(SHOWCASE_HOSTS[7].to_string()), None).await.unwrap();
    let algorithms: Vec<String> = editor.state().host_keys.into_iter().map(|key| key.algorithm).collect();
    assert_eq!(algorithms, ["ssh-ed25519", "ecdsa-sha2-nistp256"]);
    let import = app.import();
    import.read(SourceKind::Csv, Some("/any/where.csv".into())).await.unwrap();
    let state = import.state();
    use RowAction::{Create, Skip};
    let rows: Vec<_> = state.rows.iter().map(|row| (row.selectable, row.action)).collect();
    assert_eq!(
        rows,
        [(true, Create), (true, Create), (true, Skip), (false, Skip), (true, Create), (true, Create)]
    );
    assert!(state.rows[2].details.len() > 1);
    assert_eq!((state.rows[4].details.len(), state.rows[5].help.as_str()), (1, "Will import · Password read"));
    assert_eq!(state.keys.len(), 1);
    assert!(state.keys[0].encrypted && state.keys[0].import && !state.keys[0].passphrase_set);
    assert_eq!(state.skipped.len(), 1);

    let before = mock.connection(SHOWCASE_HOSTS[9]).await.unwrap().unwrap();
    import.set_selected(2, true).unwrap();
    import.set_key_import(0, true).unwrap();
    import.set_passphrase(0, Some("1".into())).unwrap();
    import.commit(crate::import::ImportTarget::Keep, None).await.unwrap();
    let state = import.state();
    assert_eq!(state.step, ImportStep::Done);
    let report = state.report.unwrap();
    assert_eq!(
        (
            report.created,
            report.overwritten,
            report.keys,
            report.password_failed.len(),
            report.warnings.len()
        ),
        (4, 1, 1, 1, 1)
    );
    assert_eq!(app.hosts().state().total, SHOWCASE_HOSTS.len() as u32 + 4);
    let after = mock.connection(SHOWCASE_HOSTS[9]).await.unwrap().unwrap();
    assert_ne!((&after.auth, &after.notes), (&before.auth, &before.notes));
    assert_eq!(after.edit_version, before.edit_version + 1);
    assert_eq!(mock.keys().await.unwrap().len(), 3, "after import");
}

#[tokio::test]
async fn showcase_seeds_remote_files() {
    use crate::files::FileKind;
    use crate::testing::settle;
    let (app, _mock, _rec) = make(MockScenario::Showcase).await;
    let (sessions, files) = (app.sessions(), app.files());
    for host in [SHOWCASE_HOSTS[0], SHOWCASE_HOSTS[11]] {
        let session = sessions.connect(host.to_string());
        settle(&app).await;
        files.open(session.clone()).await.unwrap();
        let state = files.state(session.clone());
        let rows = files.rows(session.clone(), 0, 100).rows;
        assert_eq!(rows[4].kind, FileKind::Link);
        assert_eq!(files.enter(session.clone(), state.path, state.visit, rows[4].id.clone()).await, Ok(true));
        assert_eq!(files.state(session).path, "/home/mock/current");
    }
}

#[cfg(feature = "mock")]
mod controls {
    use super::within;
    use crate::app::{App, AppError, BootState};
    use crate::backend::mock::{MockKnownSource, MockMonitorMode, MockPrompt, MockScenario, SHOWCASE_DEPLOY_KEY, SHOWCASE_DEPLOYMENTS, SHOWCASE_HOSTS};
    use crate::deployments::{DeploymentAction, DeploymentOutcome};
    use crate::i18n::Text;
    use crate::monitor::MonitorStatus;
    use crate::prompts::{KbdField, PromptKind};
    use crate::sessions::{HostKeyAction, HostKeyIssue, HostKeyKind, SessionStatus};
    use crate::testing::{Recorder, settle, system};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    async fn mock_app() -> (Arc<App>, String) {
        let rec = Arc::new(Recorder::default());
        let app = App::mock(MockScenario::Populated { connections: 3, groups: 0 }, rec.clone());
        app.start(system("en-US"));
        rec.until(|_| app.state().boot != BootState::Starting).await;
        app.hosts().reload().await.unwrap();
        let first = app.hosts().rows(0, 1).rows[0].id.clone();
        (app, first)
    }

    fn status(app: &App, id: &str) -> (SessionStatus, u64) {
        let view = app.sessions().state().sessions.into_iter().find(|s| s.id == id).unwrap();
        (view.status, view.generation)
    }

    async fn showcase_app() -> (Arc<App>, Arc<Recorder>) {
        let rec = Arc::new(Recorder::default());
        let app = App::mock(MockScenario::Showcase, rec.clone());
        app.start(system("en-US"));
        rec.until(|_| app.state().boot != BootState::Starting).await;
        app.hosts().reload().await.unwrap();
        (app, rec)
    }

    fn host(n: usize) -> String {
        SHOWCASE_HOSTS[n].to_string()
    }

    fn issue(app: &App, id: &str) -> HostKeyIssue {
        app.sessions().state().sessions.into_iter().find(|s| s.id == id).unwrap().host_key.unwrap()
    }

    #[tokio::test]
    async fn host_key_kinds() {
        let (app, _rec) = showcase_app().await;
        let sessions = app.sessions();
        let cases = [
            (8, HostKeyKind::Mismatch, MockKnownSource::Rokan, Some(HostKeyAction::Replace)),
            (9, HostKeyKind::Mismatch, MockKnownSource::Openssh, None),
            (10, HostKeyKind::Revoked, MockKnownSource::Rokan, None),
            (11, HostKeyKind::CertAuthority, MockKnownSource::Rokan, Some(HostKeyAction::Trust)),
            (0, HostKeyKind::Undecidable, MockKnownSource::Rokan, None),
        ];
        for (n, kind, source, action) in cases {
            assert!(app.mock_host_key_issue(kind, source, None));
            let id = sessions.connect(host(n));
            settle(&app).await;
            let issue = issue(&app, &id);
            assert_eq!((issue.kind, issue.action, issue.algorithm.as_str()), (kind, action, "ssh-ed25519"), "{issue:?}");
            if (kind, source) == (HostKeyKind::Mismatch, MockKnownSource::Openssh) {
                assert!(issue.known[0].source.ends_with("known_hosts"), "{issue:?}");
            }
            if action.is_some() {
                sessions.resolve_host_key(id.clone(), issue.issue).await.unwrap();
                settle(&app).await;
                assert_eq!(status(&app, &id), (SessionStatus::Connected, 2), "{kind:?}");
            }
        }

        assert!(!app.mock_host_key_issue(HostKeyKind::Unknown, MockKnownSource::Rokan, None));
        let id = sessions.connect(host(1));
        settle(&app).await;
        assert!(app.mock_host_key_issue(HostKeyKind::Unknown, MockKnownSource::Rokan, Some(id.clone())));
        settle(&app).await;
        let issue = issue(&app, &id);
        assert_eq!(
            (issue.kind, issue.action, issue.algorithm.as_str()),
            (HostKeyKind::Unknown, None, "ssh-ed25519")
        );
        assert!(!app.mock_host_key_issue(HostKeyKind::Revoked, MockKnownSource::Rokan, Some("missing".into())));
    }

    #[tokio::test]
    async fn stale_issue_rejected() {
        let (app, _rec) = showcase_app().await;
        let sessions = app.sessions();
        let id = sessions.connect(host(8));
        settle(&app).await;
        assert!(app.mock_host_key_issue(HostKeyKind::Mismatch, MockKnownSource::Rokan, Some(id.clone())));
        settle(&app).await;
        let a = issue(&app, &id);
        assert!(app.mock_host_key_issue(HostKeyKind::Mismatch, MockKnownSource::Rokan, None));
        sessions.reconnect(id.clone()).unwrap();
        settle(&app).await;
        let b = issue(&app, &id);
        assert_ne!(a.issue, b.issue);
        let stale = Err(AppError::Failed {
            message: Text::new("host-key-issue-stale").render("en"),
        });
        assert_eq!(sessions.resolve_host_key(id.clone(), a.issue).await, stale);
        sessions.resolve_host_key(id.clone(), b.issue).await.unwrap();
        settle(&app).await;
        assert_eq!(status(&app, &id), (SessionStatus::Connected, 2));
    }

    #[tokio::test]
    async fn prompt_scripts_are_consumed_once_and_publish_their_fields() {
        let (app, rec) = showcase_app().await;
        let (sessions, prompts) = (app.sessions(), app.prompts());
        app.mock_prompt_next(MockPrompt::Password);
        let first = sessions.connect(host(8));
        rec.until(|_| !prompts.state().pending.is_empty()).await;
        let prompt = prompts.state().pending[0].clone();
        assert!(matches!(prompt.kind, PromptKind::Password { .. }), "{prompt:?}");
        prompts.answer_password(prompt.id, Some("1".into())).unwrap();
        settle(&app).await;
        assert_eq!(status(&app, &first).0, SessionStatus::Connected);
        let second = sessions.connect(host(8));
        settle(&app).await;
        assert!(prompts.state().pending.is_empty());
        assert_eq!(status(&app, &second).0, SessionStatus::Connected);

        app.mock_prompt_next(MockPrompt::Keyboard);
        let id = app.sessions().connect(host(8));
        rec.until(|_| !prompts.state().pending.is_empty()).await;
        let prompt = prompts.state().pending[0].clone();
        let PromptKind::Keyboard { fields, .. } = prompt.kind else {
            panic!("{prompt:?}")
        };
        let field = |label: &str, echo| KbdField { label: label.into(), echo };
        assert_eq!(fields, [field("Verification code", true), field("Token", false)]);
        prompts.answer_keyboard(prompt.id, Some(vec!["1".into(), "2".into()])).unwrap();
        settle(&app).await;
        assert_eq!(status(&app, &id).0, SessionStatus::Connected, "keyboard reply");

        app.mock_prompt_next(MockPrompt::Banner {
            text: "Authorized use only".into(),
        });
        let id = app.sessions().connect(host(8));
        settle(&app).await;
        assert_eq!(app.prompts().state().banners[0].text, "Authorized use only");
        assert_eq!(status(&app, &id).0, SessionStatus::Connected, "banner");
    }

    #[tokio::test]
    async fn deploy_uses_prompt() {
        let (app, rec) = showcase_app().await;
        let (keys, prompts) = (app.keys(), app.prompts());
        keys.reload().await.unwrap();
        app.mock_prompt_next(MockPrompt::Password);
        let deploying = tokio::spawn({
            let keys = keys.clone();
            async move { keys.deployment_action(SHOWCASE_DEPLOYMENTS[0].to_string(), DeploymentAction::Resume).await }
        });
        rec.until(|_| !prompts.state().pending.is_empty()).await;
        let prompt = prompts.state().pending[0].clone();
        assert!(matches!(prompt.kind, PromptKind::Password { .. }), "{prompt:?}");
        prompts.answer_password(prompt.id, Some("1".into())).unwrap();
        deploying.await.unwrap().unwrap();
        keys.select(SHOWCASE_DEPLOY_KEY.to_string());
        let deployments = keys.state().selected.unwrap().deployments;
        assert_eq!(deployments[0].status.outcome, DeploymentOutcome::Done);
    }

    #[tokio::test]
    async fn mock_monitor_sets_the_mode_before_a_connect() {
        let run = async {
            let (app, rec) = showcase_app().await;
            assert!(!app.mock_monitor("not-a-uuid".into(), MockMonitorMode::Paused));
            assert!(app.mock_monitor(host(0), MockMonitorMode::Unsupported));
            assert!(app.mock_monitor(host(1), MockMonitorMode::Slow));
            app.sessions().connect(host(0));
            app.sessions().connect(host(1));
            let status = |n: usize| app.monitor().host(host(n)).map(|host| host.usage.status);
            rec.until(|_| status(0) == Some(MonitorStatus::Unsupported) && status(1) == Some(MonitorStatus::Slow))
                .await;
        };
        tokio::time::timeout(Duration::from_secs(10), run)
            .await
            .expect("the app booted and both hosts reached their mode");
    }

    #[tokio::test]
    async fn mock_settings_before_start_are_what_boot_loads() {
        let rec = Arc::new(Recorder::default());
        let app = App::mock(MockScenario::Showcase, rec.clone());
        let json = format!(
            r#"{{"format":1,"welcome_done":true,"restore_connections":true,"last_connections":["{}"]}}"#,
            host(0)
        );
        assert!(app.mock_settings(json));
        app.start(system("en-US"));
        rec.until(|_| app.state().boot != BootState::Starting).await;
        assert!(app.settings().state().restore_connections);
        assert_eq!(app.sessions().restore_last().await, 1);
        assert_eq!(app.sessions().state().tabs.len(), 1);
    }

    #[tokio::test]
    async fn the_overview_seed_connects_forwards_transfers_and_alerts() {
        let run = async {
            let rec = Arc::new(Recorder::default());
            let app = App::mock(MockScenario::Overview, rec.clone());
            app.start(system("en-US"));
            rec.until(|_| app.state().boot != BootState::Starting).await;
            app.hosts().reload().await.unwrap();
            assert!(app.mock_overview().await);
            let hosts = app.hosts();
            rec.until(|_| hosts.state().alerting == 1).await;
            let state = hosts.state();
            assert_eq!(
                (state.connected, state.total - state.connected, state.alerting),
                (5, SHOWCASE_HOSTS.len() as u32 - 5, 1)
            );
            hosts.set_status_filter(crate::hosts::HostStatusFilter::Alerting);
            assert_eq!(hosts.rows(0, 10).rows[0].id, host(1));
            let usage = |n: usize| app.monitor().host(host(n)).map(|host| host.usage);
            rec.until(|_| (0..SHOWCASE_HOSTS.len()).filter_map(usage).filter(|usage| usage.cpu.is_some()).count() == 5)
                .await;
            let db = usage(1).unwrap();
            assert_eq!((db.cpu_text.as_str(), db.memory_text.as_str(), db.disk_text.as_str()), ("41%", "78%", "86%"));
            assert_eq!((db.load_text.as_str(), db.latency_text.as_str()), ("2.14", "34 ms"));
            assert_eq!(
                (db.os_text.as_str(), db.os_short_text.as_str(), db.kernel_text.as_str()),
                ("Debian GNU/Linux 12 (bookworm)", "Debian 12", "6.1.0-26-amd64")
            );
            assert!(!db.network_text.is_empty());
            let minimum = crate::monitor::monitor_live_seconds() - 10;
            for &(n, .., usage, _) in &super::super::OVERVIEW {
                let live = app.monitor().history(host(n), crate::monitor::MonitorTier::Live).points;
                let cpu: std::collections::BTreeSet<u16> = live.iter().filter_map(|point| point.cpu).collect();
                assert!(live.len() >= minimum as usize, "{n}: {}", live.len());
                assert!(live.last().unwrap().at - live[0].at >= u64::from(minimum) * 1000, "{n}");
                assert!(cpu.len() > 10, "{n}: {cpu:?}");
                let spread = cpu.last().unwrap() - cpu.first().unwrap();
                assert!(u64::from(spread) >= usage.cpu, "{n}: {spread}");
            }
            let processes = app.processes();
            processes.claim("overview".into(), Some(host(0)));
            rec.until(|_| {
                let header = processes.state();
                let page = processes.rows(0, 1);
                page.version == header.version && page.rows.first().is_some_and(|row| !row.cpu.is_empty())
            })
            .await;
            processes.release("overview".into());

            let running = app
                .forwards()
                .state()
                .rows
                .iter()
                .filter(|row| row.state == crate::forwards::ForwardState::Running)
                .count();
            assert_eq!(running, 2);
            let rows = app.transfers().state().rows;
            let done = rows.iter().filter(|row| row.state == crate::transfers::TransferState::Done).count();
            let percents: Vec<Option<u32>> = rows
                .iter()
                .filter(|row| row.state != crate::transfers::TransferState::Done)
                .map(|row| row.percent)
                .collect();
            assert_eq!((rows.len(), done), (4, 2));
            assert_eq!(percents.len(), 2);
            let moving = |_: &_| {
                let rows = app.transfers().state().rows;
                let held = rows.iter().filter(|row| row.state != crate::transfers::TransferState::Done);
                held.clone().count() == 2 && held.clone().all(|row| !row.speed.is_empty() && !row.eta.is_empty())
            };
            rec.until(moving).await;
            let held = || {
                let rows = app.transfers().state().rows;
                let held = rows.into_iter().filter(|row| row.state != crate::transfers::TransferState::Done);
                held.map(|row| (row.percent.unwrap_or(0), row.speed, row.moved, row.note, row.total))
                    .collect::<Vec<_>>()
            };
            let resumed = |row: &(u32, String, u64, String, Option<u64>), percent: u64| {
                let offset = row.4.unwrap_or(0) / 100 * percent;
                let text = crate::i18n::Text::new("transfer-note-resumed").arg("size", crate::i18n::Arg::Str(crate::format::bytes(offset)));
                row.3 == text.render(&crate::i18n::current())
            };
            let speeds = [crate::backend::mock::OVERVIEW_DOWNLOAD_RATE, crate::backend::mock::OVERVIEW_UPLOAD_RATE]
                .map(|rate| format!("{}/s", crate::format::bytes(rate)));
            let first = held();
            assert!(first[0].0 >= 68 && first[1].0 >= 31, "{first:?}");
            assert_eq!(first.iter().map(|row| row.1.clone()).collect::<Vec<_>>(), speeds);
            tokio::time::sleep(Duration::from_millis(2500)).await;
            let later = held();
            assert_eq!(later.iter().map(|row| row.1.clone()).collect::<Vec<_>>(), speeds);
            assert!(later[0].2 > first[0].2 && later[1].2 > first[1].2, "{later:?}");
            assert!(resumed(&later[0], 68) && resumed(&later[1], 31), "{later:?}");
            let views = app.sessions().state().sessions;
            assert_eq!(views.len(), 5);
            assert_eq!(views.iter().filter(|view| view.notice.is_some()).count(), 1);
            let kept: Vec<bool> = views.iter().map(|view| view.keeping).collect();
            assert_eq!(kept, [true, false, false, false, false]);
            let first = views[0].id.clone();
            app.files().go(first.clone(), "/root/app".into()).await.unwrap();
            let mut names: Vec<String> = app.files().rows(first, 0, 10).rows.into_iter().map(|row| row.name).collect();
            names.sort();
            assert_eq!(names, ["Cargo.toml", "compose.yaml", "logs", "src"]);
            let entries = app.activity().state().entries;
            let alert = entries.iter().find(|entry| entry.kind == crate::activity::ActivityKind::AlertRaised).unwrap();
            assert_eq!((alert.text.as_str(), alert.detail.as_str()), ("cache-2 · / 86% used", "Alert"));
            let mut uploads: Vec<_> = entries
                .iter()
                .filter(|entry| entry.kind == crate::activity::ActivityKind::TransferDone)
                .map(|entry| (entry.text.as_str(), entry.detail.as_str()))
                .collect();
            uploads.sort_unstable();
            assert_eq!(
                uploads,
                [("Uploaded nginx.conf to db-1", "2.1 KB"), ("Uploaded release-2.4.1.tar.gz to web-9", "80.1 MB")]
            );
        };
        tokio::time::timeout(Duration::from_secs(20), run).await.expect("the overview seed settled");
    }

    #[tokio::test]
    async fn touch_hosts_revision() {
        let (app, _rec) = showcase_app().await;
        let before = app.hosts().state().revision;
        let revision = app.mock_touch_hosts(3);
        assert!(revision > before);
        assert_eq!(app.hosts().state().revision, revision);
        app.hosts().set_scope(crate::hosts::Scope::Recent);
        let recent: Vec<String> = app.hosts().rows(0, 3).rows.into_iter().map(|row| row.id).collect();
        let mut touched: Vec<String> = (0..3).map(host).collect();
        touched.sort();
        let mut recent = recent;
        recent.sort();
        assert_eq!(recent, touched);
    }

    #[tokio::test]
    async fn terminal_publishes_fed_text_and_stops_flood_on_close() {
        let (app, _) = mock_app().await;
        let id = app.sessions().open_local();
        settle(&app).await;
        assert!(app.mock_feed(id.clone(), b"hello".to_vec()));
        {
            let frame = app.sessions().terminal(&id).unwrap().acquire().unwrap();
            let row: String = frame.cells()[..5].iter().map(|cell| char::from_u32(cell.ch).unwrap()).collect();
            assert_eq!(row, "hello");
            assert!(!app.mock_feed("missing".into(), b"x".to_vec()));
        }
        assert!(!app.mock_flood("missing".into(), 0));
        assert!(app.mock_flood(id.clone(), 0));
        assert_eq!(app.mock_floods(), 1);
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.mock_flooded() == 0 {
            assert!(Instant::now() < deadline, "flood fed nothing in 10 s");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        app.sessions().close_session(id);
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.mock_floods() != 0 {
            assert!(Instant::now() < deadline, "flood still running 10 s after close");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn disconnect_reuses_the_terminal_but_exit_replaces_it() {
        let (app, first) = mock_app().await;
        let sessions = app.sessions();
        let local = sessions.open_local();
        let id = sessions.connect(first);
        settle(&app).await;
        assert!(!app.mock_disconnect(local.clone()));
        let terminal = sessions.terminal(&id).unwrap();
        assert!(app.mock_disconnect(id.clone()));
        settle(&app).await;
        assert!(matches!(status(&app, &id), (SessionStatus::Disconnected { .. }, 1)), "{:?}", status(&app, &id));
        sessions.reconnect(id.clone()).unwrap();
        settle(&app).await;
        assert_eq!(status(&app, &id).1, 1);
        assert!(Arc::ptr_eq(&terminal, &sessions.terminal(&id).unwrap()));
        assert!(!app.mock_reconnected(local));
        assert!(app.mock_reconnected(id.clone()));
        settle(&app).await;
        assert_eq!(status(&app, &id), (SessionStatus::Connected, 1));

        assert!(sessions.terminal(&id).unwrap().paste("ab"));
        let old = sessions.terminal_handle(id.clone()).unwrap();
        assert!(app.mock_exit(id.clone()));
        settle(&app).await;
        assert_eq!(
            status(&app, &id),
            (
                SessionStatus::Exited {
                    code: Some(0),
                    agent_removed: false
                },
                1
            )
        );
        sessions.reconnect(id.clone()).unwrap();
        settle(&app).await;
        assert_eq!(status(&app, &id), (SessionStatus::Connected, 2));
        let new = sessions.terminal_handle(id.clone()).unwrap();
        assert_ne!(new, old, "exit and reopen");
        assert_eq!(new as usize as *const _, Arc::as_ptr(&sessions.terminal(&id).unwrap()));
        for handle in [old, new] {
            unsafe { rokan_term::ffi::rokan_term_release(handle as usize as *mut rokan_term::ffi::RokanTerm) };
        }
        assert!(sessions.terminal(&id).unwrap().paste("cd"));
        assert_eq!(app.mock_outbound(id.clone()), b"abcd");
        assert!(app.mock_outbound(id).is_empty());
    }

    #[tokio::test]
    async fn mock_forward_step_drives_the_row() {
        use crate::backend::mock::{MockForwardStep, SHOWCASE_FORWARDS};
        use crate::forwards::ForwardState;
        let (app, rec) = showcase_app().await;
        let forwards = app.forwards();
        forwards.reload().await.unwrap();
        let id = SHOWCASE_FORWARDS[0].to_string();
        assert!(!app.mock_forward_step(id.clone(), MockForwardStep::Lost));
        forwards.start(id.clone()).await.unwrap();
        let row = || forwards.state().rows.into_iter().find(|row| row.id == id).unwrap();
        for (step, expected) in [
            (MockForwardStep::Lost, ForwardState::Reconnecting),
            (MockForwardStep::Reconnected, ForwardState::Running),
        ] {
            assert!(app.mock_forward_step(id.clone(), step));
            assert_eq!(row().state, expected);
        }
        let traffic = MockForwardStep::Traffic {
            open: 2,
            total: 3,
            sent: 40,
            received: 50,
        };
        assert!(app.mock_forward_step(id.clone(), traffic));
        within(rec.until(|_| {
            let row = row();
            (row.open, row.total, row.sent, row.received) == (2, 3, 40, 50)
        }))
        .await;
        assert!(app.mock_forward_step(id.clone(), MockForwardStep::GaveUp));
        let gave_up = row();
        assert_eq!(gave_up.state, ForwardState::Failed);
        assert!(gave_up.detail.is_some_and(|detail| !detail.is_empty()));
        assert!(!app.mock_forward_step("missing".into(), MockForwardStep::Lost));
    }

    #[tokio::test]
    async fn mock_put_adds_an_entry() {
        use crate::backend::mock::MockEntry;
        use crate::files::FileKind;
        let (app, _rec) = showcase_app().await;
        let (sessions, files) = (app.sessions(), app.files());
        let session = sessions.connect(host(0));
        settle(&app).await;
        files.open(session.clone()).await.unwrap();
        assert!(app.mock_put(host(0), "/home/mock/new-dir/bad".into(), MockEntry::Unusable));
        let entries = [
            (
                "new.txt",
                MockEntry::File {
                    size: 2048,
                    modified: 1_700_000_000,
                    mode: 0o644,
                },
            ),
            ("new-folder", MockEntry::Folder),
            ("new-link", MockEntry::Link { to: "notes.txt".into() }),
            ("new.fifo", MockEntry::Other),
            ("bad", MockEntry::Unusable),
        ];
        for (name, entry) in entries {
            assert!(app.mock_put(host(0), format!("/home/mock/{name}"), entry), "{name}");
        }
        files.refresh(session.clone()).await.unwrap();
        let rows = files.rows(session.clone(), 0, 100).rows;
        let row = |name: &str| rows.iter().find(|row| row.name == name).unwrap();
        assert_eq!(
            (row("new.txt").kind, row("new.txt").size_text.as_str()),
            (FileKind::File, crate::format::bytes(2048).as_str())
        );
        let kinds = ["new-folder", "new-link", "new.fifo"].map(|name| row(name).kind);
        assert_eq!(kinds, [FileKind::Folder, FileKind::Link, FileKind::Other]);
        assert!(row("new.txt").usable && !row("bad").usable);
        files.go(session.clone(), "/home/mock/new-dir".into()).await.unwrap();
        let nested = files.rows(session, 0, 100).rows;
        assert_eq!(nested.iter().map(|row| row.usable).collect::<Vec<_>>(), [false]);
        assert!(!app.mock_put("nope".into(), "/home/mock/x".into(), MockEntry::Folder));
    }

    #[tokio::test]
    async fn interactive_forward_start_asks_once() {
        use crate::backend::mock::SHOWCASE_FORWARDS;
        use crate::forwards::ForwardState;
        let (app, rec) = showcase_app().await;
        let (forwards, prompts) = (app.forwards(), app.prompts());
        forwards.reload().await.unwrap();
        let row = |id: &str| forwards.state().rows.into_iter().find(|row| row.id == id).unwrap();
        let start = |id: &str| {
            let (forwards, id) = (forwards.clone(), id.to_owned());
            tokio::spawn(async move { forwards.start(id).await })
        };
        let asked = || async {
            within(rec.until(|_| !prompts.state().pending.is_empty())).await;
            prompts.state().pending[0].clone()
        };

        let answered = SHOWCASE_FORWARDS[0].to_string();
        app.mock_prompt_next(MockPrompt::Password);
        let starting = start(&answered);
        let prompt = asked().await;
        assert!(matches!(prompt.kind, PromptKind::Password { .. }), "{prompt:?}");
        assert_eq!(row(&answered).state, ForwardState::Starting);
        prompts.answer_password(prompt.id, Some("1".into())).unwrap();
        within(starting).await.unwrap().unwrap();
        assert_eq!(row(&answered).state, ForwardState::Running);

        let unasked = SHOWCASE_FORWARDS[1].to_string();
        within(forwards.start(unasked.clone())).await.unwrap();
        assert_eq!(row(&unasked).state, ForwardState::Running);
        assert!(prompts.state().pending.is_empty());

        let cancelled = SHOWCASE_FORWARDS[3].to_string();
        app.mock_prompt_next(MockPrompt::Password);
        let events = forwards.details(cancelled.clone()).events;
        let starting = start(&cancelled);
        prompts.answer_password(asked().await.id, None).unwrap();
        within(starting).await.unwrap().unwrap();
        let row_cancelled = row(&cancelled);
        assert_eq!((row_cancelled.state, row_cancelled.detail), (ForwardState::Stopped, None));
        assert_eq!(forwards.details(cancelled).events, events);

        let stopped = SHOWCASE_FORWARDS[4].to_string();
        app.mock_prompt_next(MockPrompt::Password);
        let starting = start(&stopped);
        asked().await;
        within(forwards.stop(stopped.clone())).await;
        assert_eq!(row(&stopped).state, ForwardState::Stopped);
        within(rec.until(|_| prompts.state().pending.is_empty())).await;
        within(starting).await.unwrap().unwrap();
        assert_eq!(row(&stopped).state, ForwardState::Stopped);
    }
}

#[tokio::test]
async fn remote_and_local_file_operations_respect_routes_links_and_modes() {
    let (_app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
    let id = mock.connections().await.unwrap()[0].id;
    let remote = mock.remote(id);
    remote.put_file("/home/mock/b.txt", 3, 7, 0o644);
    remote.put_dir("/home/mock/a/c");
    remote.put_file("/home/mock/a/B.txt", 5, 7, 0o600);
    remote.put_link("/home/mock/link", "/home/mock/a");
    remote.put_other("/home/mock/fifo");
    let raw = Entry {
        name: "x\u{fffd}y".into(),
        addressable: false,
        meta: Metadata {
            kind: Kind::File,
            size: Some(1),
            modified: None,
            mode: None,
            ids: None,
        },
        owner: None,
    };
    remote.put_raw("/home/mock", raw);
    remote.put_link("/home/mock/dead", "/nowhere");
    let files = mock.open_files(id, false, None).await.unwrap();
    let fault = |result: BResult<()>| match result {
        Err(BackendError::File(FileError::Remote(e))) => e,
        other => panic!("{other:?}"),
    };

    assert_eq!(files.home().await.unwrap(), "/home/mock");
    let listed = files.list("/home/mock".into()).await.unwrap();
    let names: Vec<_> = listed.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["b.txt", "a", "link", "fifo", "x\u{fffd}y", "dead"]);
    assert_eq!(listed[2].meta.kind, Kind::Symlink);
    assert!(!listed[4].addressable);
    assert_eq!(files.resolve("/a/../b/./c".into()).await.unwrap(), "/b/c");
    assert_eq!(files.resolve("//home//mock/nope/".into()).await.unwrap(), "/home/mock/nope");
    assert_eq!(fault(files.list("/home/mock/nope".into()).await.map(drop)), SftpError::NotFound);

    assert_eq!(files.stat("/home/mock/link".into()).await.unwrap().kind, Kind::Dir);
    assert_eq!(files.lstat("/home/mock/link".into()).await.unwrap().kind, Kind::Symlink);
    assert_eq!(fault(files.stat("/home/mock/dead".into()).await.map(drop)), SftpError::NotFound);
    assert_eq!(files.lstat("/home/mock/dead".into()).await.unwrap().kind, Kind::Symlink);

    assert_eq!(fault(files.make_dir("/nope/x".into()).await), SftpError::NotFound);
    assert!(matches!(fault(files.make_dir("/home/mock/a".into()).await), SftpError::Failure(_)));
    files.make_dir("/home/mock/e".into()).await.unwrap();
    assert!(matches!(
        fault(files.rename("/home/mock/b.txt".into(), "/home/mock/a".into()).await),
        SftpError::Failure(_)
    ));
    assert_eq!(fault(files.rename("/home/mock/gone".into(), "/home/mock/f".into()).await), SftpError::NotFound);
    files.rename("/home/mock/b.txt".into(), "/home/mock/c.txt".into()).await.unwrap();
    assert_eq!(remote.names("/home/mock"), ["a", "c.txt", "dead", "e", "fifo", "link", "x\u{fffd}y"]);

    let entry = |path: &str, kind, size| TreeEntry { path: path.into(), kind, size };
    let tree = files.tree("/home/mock".into()).await.unwrap();
    assert_eq!(
        tree.entries,
        [
            entry("a", Kind::Dir, 0),
            entry("a/B.txt", Kind::File, 5),
            entry("a/c", Kind::Dir, 0),
            entry("c.txt", Kind::File, 3),
            entry("e", Kind::Dir, 0),
        ]
    );
    assert_eq!(tree.skipped, ["dead", "fifo", "link", "x\u{fffd}y"]);

    assert!(matches!(fault(files.remove("/home/mock/a".into(), false).await), SftpError::Failure(_)));
    files.remove("/home/mock/link".into(), true).await.unwrap();
    assert_eq!(remote.names("/home/mock/a"), ["B.txt", "c"]);
    files.remove("/home/mock/a".into(), true).await.unwrap();
    assert_eq!(remote.names("/home/mock"), ["c.txt", "dead", "e", "fifo", "x\u{fffd}y"]);
    assert!(remote.names("/home/mock/a").is_empty());

    assert_eq!(files.route(), Route(vec![(id, 0)]));
    remote.kill();
    assert_eq!(fault(files.list("/home/mock".into()).await.map(drop)), SftpError::Closed);
    remote.set_route(1);
    let fresh = mock.open_files(id, true, None).await.unwrap();
    assert_eq!(fresh.list("/home/mock".into()).await.unwrap().len(), 5);
    assert_eq!(fresh.route(), Route(vec![(id, 1)]));
    assert_eq!(files.route(), Route(vec![(id, 0)]));

    let made = fresh.make_private_dir("/nope/p".into()).await;
    assert!(matches!(made, Err(BackendError::File(FileError::Remote(SftpError::NotFound)))), "{made:?}");

    fresh.make_private_dir("/home/mock/p".into()).await.unwrap();
    assert_eq!(fresh.lstat("/home/mock/p".into()).await.unwrap().mode, Some(0o700));
    remote.ignore_modes();
    fresh.make_private_dir("/home/mock/q".into()).await.unwrap();
    assert_eq!(fresh.lstat("/home/mock/q".into()).await.unwrap().mode, Some(0o755));
    let again = fresh.make_private_dir("/home/mock/p".into()).await;
    assert!(matches!(again, Err(BackendError::File(FileError::Remote(SftpError::Failure(_))))), "{again:?}");
    let calls = mock.calls();
    for call in [
        format!("{} interactive=false", method::OPEN_FILES).as_str(),
        method::FILES_HOME,
        format!("{} /home/mock", method::FILES_LIST).as_str(),
        format!("{} /home/mock/a tree=true", method::FILES_REMOVE).as_str(),
        format!("{} interactive=true", method::OPEN_FILES).as_str(),
    ] {
        assert!(calls.iter().any(|recorded| recorded == call), "{call} not in {calls:?}");
    }

    let missing = mock.local_entry("/l/none".into()).await;
    assert!(
        matches!(missing, Err(BackendError::File(FileError::Local(io::ErrorKind::NotFound)))),
        "{missing:?}"
    );
    let file = LocalEntry {
        kind: Kind::File,
        link: false,
        size: 4,
        modified: Some(7),
        nanos: 0,
    };
    mock.set_local("/l/f".into(), file.clone());
    assert_eq!(mock.local_entry("/l/f".into()).await.unwrap(), file);
    let made = mock.make_local_dir("/l/f".into()).await;
    assert!(matches!(made, Err(BackendError::File(FileError::Exists))), "{made:?}");
    mock.make_local_dir("/l/new".into()).await.unwrap();
    assert_eq!(mock.local_dirs(), [PathBuf::from("/l/new")]);
    mock.set_local_tree("/l".into(), tree.clone());
    assert_eq!(mock.local_tree("/l".into()).await.unwrap(), tree);
}

#[tokio::test]
async fn a_local_path_is_removed_once() {
    let (_app, mock, _rec) = make(MockScenario::FirstRun).await;
    let (file, dir) = (PathBuf::from("/l/f"), PathBuf::from("/l/d"));
    mock.set_local(
        file.clone(),
        LocalEntry {
            kind: Kind::File,
            link: false,
            size: 1,
            modified: Some(7),
            nanos: 0,
        },
    );
    mock.make_local_dir(dir.clone()).await.unwrap();
    mock.remove_local(file.clone()).await.unwrap();
    mock.remove_local(dir.clone()).await.unwrap();
    assert_eq!(mock.local_removed(), [file.clone(), dir.clone()]);
    assert!(mock.local_dirs().is_empty());
    for path in [file, dir] {
        let missing = mock.local_entry(path.clone()).await;
        assert!(
            matches!(missing, Err(BackendError::File(FileError::Local(io::ErrorKind::NotFound)))),
            "{missing:?}"
        );
        let again = mock.remove_local(path).await;
        assert!(matches!(again, Err(BackendError::File(FileError::Local(io::ErrorKind::NotFound)))), "{again:?}");
    }
    assert_eq!(mock.edits_dir(), PathBuf::from("/mock/edits"));
}

#[tokio::test]
async fn a_mock_transfer_is_driven_by_the_test() {
    let mock = MockBackend::new(MockScenario::FirstRun);
    let request = |n: u128, direction: Direction| TransferRequest {
        id: Uuid::from_u128(n),
        connection: Uuid::from_u128(1),
        direction,
        local: PathBuf::from(format!("/l/{n}")),
        remote: format!("/r/{n}"),
        overwrite: false,
        route: None,
        expect: None,
    };
    let started = || TransferEvent::Started {
        total: 10,
        offset: 0,
        discarded: None,
    };
    let (sent, received) = std::sync::mpsc::channel();
    let events = move || -> TransferEvents {
        let sent = sent.clone();
        Box::new(move |event| sent.send(event).unwrap())
    };

    let link = mock.start_transfer(request(1, Direction::Upload), true, events());
    let transfer = mock.transfer_links()[0].clone();
    assert_eq!((transfer.request.clone(), transfer.interactive), (request(1, Direction::Upload), true));
    transfer.emit(started());
    assert!(matches!(received.try_recv(), Ok(TransferEvent::Started { .. })));
    transfer.set_progress(5, 10);
    assert_eq!(link.progress(), TransferProgress { moved: 5, total: 10 });
    let left = link.stop(true).await.expect("a started transfer leaves its part");
    assert_eq!(transfer.stops(), [true]);
    transfer.emit(TransferEvent::Verifying);
    assert!(matches!(received.try_recv(), Ok(TransferEvent::Verifying)));
    left.discard().await;
    assert_eq!(mock.discards(), [request(1, Direction::Upload)]);

    let unstarted = mock.start_transfer(request(2, Direction::Download), false, events());
    assert!(unstarted.stop(true).await.is_none());
    let published = mock.start_transfer(request(3, Direction::Upload), true, events());
    mock.transfer_links()[2].emit(started());
    mock.transfer_links()[2].emit(TransferEvent::Finished(Ok(())));
    assert!(published.stop(true).await.is_none());
    let removed = mock.start_transfer(request(4, Direction::Upload), true, events());
    mock.transfer_links()[3].emit(started());
    assert!(removed.stop(false).await.is_none());
    assert_eq!(mock.transfer_links()[3].stops(), [false]);
    assert_eq!(mock.discards(), [request(1, Direction::Upload)]);
}

fn script(uptimes: &[u64], slow: bool) -> MockMonitor {
    let readings = uptimes.iter().map(|&uptime| Reading {
        uptime: Some(uptime),
        ..NO_READING
    });
    MockMonitor::Script {
        readings: readings.collect(),
        slow,
    }
}

const HOST: Uuid = Uuid::from_u128(7);

fn terminal() -> (Arc<Terminal>, OutboundRx) {
    let (tx, rx) = rokan_term::session::outbound_channel(16);
    let size = rokan_term::session::TermSize {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    (Terminal::new(size, rokan_term::palette::Palette::default(), 100, tx, Box::new(|_| {})), rx)
}

async fn announced(mock: &MockBackend, connection: Uuid) -> Vec<Option<Line>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let events = seen.clone();
    let (term, outbound) = terminal();
    let record: SessionEvents = Box::new(move |event| {
        events.lock().unwrap().push(match event {
            SessionEvent::Bound(line) => Some(line),
            _ => None,
        })
    });
    let link = mock
        .open_ssh_terminal(connection, Uuid::from_u128(100), None, None, (term, outbound), record)
        .await
        .unwrap();
    let seen = seen.lock().unwrap().clone();
    drop(link);
    seen
}

#[tokio::test]
async fn an_ssh_open_announces_its_line() {
    let (_app, mock, _rec) = make(MockScenario::FirstRun).await;
    let profile = create(&mock, draft("web")).await.unwrap();
    let id = profile.id;
    let first = mock.line(id);
    assert_eq!(announced(&mock, id).await, [Some(first)]);
    let moved = ConnectionDraft {
        host: "new.example".into(),
        ..draft("web")
    };
    mock.save_connection(Some(id), moved, Some(profile.edit_version), SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    let second = mock.line(id);
    assert_ne!(second, first);
    assert_eq!(announced(&mock, id).await, [Some(second)]);
    let (term, outbound) = terminal();
    let _ = mock.open_local_terminal(term, outbound, crate::settings::LocalShell::Auto).await;
    assert_eq!(mock.lock().sessions.len(), 2);
}

#[tokio::test]
async fn a_scripted_monitor_repeats_its_last_reading_and_restarts_when_set() {
    let (_app, mock, _rec) = make(MockScenario::FirstRun).await;
    mock.set_monitor(HOST, script(&[1, 2], true));
    let link = mock.open_monitor(HOST, Line(1)).await.unwrap();
    assert!(link.slow());
    let mut taken = Vec::new();
    for _ in 0..3 {
        taken.push(link.sample().await.unwrap().uptime);
    }
    assert_eq!(taken, [Some(1), Some(2), Some(2)]);

    mock.set_monitor(HOST, script(&[5, 6], false));
    assert!(!link.slow());
    assert_eq!(link.sample().await.unwrap().uptime, Some(5));
    mock.set_monitor(HOST, script(&[5, 6], false));
    assert_eq!(link.sample().await.unwrap().uptime, Some(5));

    mock.set_monitor(HOST, script(&[], false));
    for _ in 0..2 {
        assert!(link.sample().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn demo_readings_are_repeatable_and_open_links_follow_disk_and_currency_changes() {
    let (_app, mock, _rec) = make(MockScenario::FirstRun).await;
    let link = mock.open_monitor(HOST, Line(1)).await.unwrap();
    assert!(!link.slow());
    let mut readings = Vec::new();
    for _ in 0..12 {
        readings.push(link.sample().await.unwrap());
    }
    for pair in readings.windows(2) {
        let sample = rokan_core::collect::sample(Some(&pair[0]), &pair[1]);
        assert!(sample.memory.is_some() && sample.load.is_some(), "{sample:?}");
        let (cpu, cores) = (sample.cpu.unwrap(), sample.cores.unwrap());
        assert_eq!(cores.len(), 4);
        assert!(
            [cpu]
                .iter()
                .chain(cores.iter().map(|(_, share)| share))
                .all(|&share| share > 0.0 && share < 1.0),
            "{cpu} {cores:?}"
        );
        let (net, io) = (sample.net.unwrap(), sample.io.unwrap());
        assert_eq!((net.len(), io.len()), (2, 2));
        assert!(net.iter().all(|rate| rate.received > 0 && rate.sent > 0), "{net:?}");
        assert!(io.iter().all(|rate| rate.read > 0 && rate.written > 0), "{io:?}");
    }
    let memory: HashSet<u64> = readings.iter().map(|reading| reading.memory.as_ref().unwrap().available).collect();
    let load: HashSet<u32> = readings.iter().map(|reading| reading.load.unwrap()[0].to_bits()).collect();
    assert!(memory.len() > 1 && load.len() > 1);

    let (_other, again, _rec) = make(MockScenario::FirstRun).await;
    let twin = again.open_monitor(HOST, Line(1)).await.unwrap();
    assert_eq!(twin.sample().await.unwrap(), readings[0]);
    assert_eq!(twin.sample().await.unwrap(), readings[1]);
    mock.set_monitor(HOST, MockMonitor::Demo);
    assert_eq!(link.sample().await.unwrap(), readings[0]);
    let elsewhere = mock.open_monitor(Uuid::from_u128(8), Line(1)).await.unwrap();
    assert_ne!(elsewhere.sample().await.unwrap(), readings[0]);
    assert_eq!(link.disks().await.unwrap().map(|disks| disks.len()), Some(2));

    let disks = vec![Filesystem {
        display_name: None,
        path: "/srv".into(),
        total: 10,
        used: 4,
        available: 6,
    }];
    mock.set_filesystems(HOST, Some(disks.clone()));
    assert_eq!(link.disks().await.unwrap(), Some(disks));
    mock.set_filesystems(HOST, None);
    assert_eq!(link.disks().await.unwrap(), None);

    assert!(link.current().await);
    mock.set_monitor_current(HOST, false);
    assert!(!link.current().await);
    mock.set_monitor_current(HOST, true);
    assert!(link.current().await);
}

#[cfg(feature = "mock")]
#[tokio::test]
async fn chart_samples_stay_smooth_across_demo_counter_wraps() {
    let (app, mock, _) = exported().await;
    for host in [Uuid::nil(), SHOWCASE_HOSTS[0]] {
        app.mock_chart(&host.to_string());
        let link = mock.open_monitor(host, Line(1)).await.unwrap();
        let mut previous = link.sample().await.unwrap();
        let mut last: Option<[f64; 3]> = None;
        for _ in 0..20 {
            let next = link.sample().await.unwrap();
            let sample = rokan_core::collect::sample(Some(&previous), &next);
            let net = sample.net.unwrap();
            let values = [sample.cpu.unwrap() as f64, net[0].received as f64, net[0].sent as f64];
            if let Some(last) = last {
                for (a, b) in last.into_iter().zip(values) {
                    assert!((a - b).abs() < 0.05 * a, "{a} -> {b}");
                }
            }
            last = Some(values);
            previous = next;
        }
    }
}

#[tokio::test]
async fn monitor_calls_are_gated_failed_recorded_and_dropped_links_counted() {
    let (_app, mock, _rec) = make(MockScenario::FirstRun).await;
    mock.fail_next(method::OPEN_MONITOR, BackendError::Io(io::Error::other("injected")));
    assert!(matches!(mock.open_monitor(HOST, Line(1)).await, Err(MonitorError::Failed(BackendError::Io(_)))));
    let link = mock.open_monitor(HOST, Line(1)).await.unwrap();

    let gate = mock.gate(method::MONITOR_SAMPLE, 1);
    let sampling = tokio::spawn({
        let link = link.clone();
        async move { link.sample().await.is_ok() }
    });
    gate.entered().await;
    assert!(!sampling.is_finished());
    gate.release();
    assert!(sampling.await.unwrap());

    mock.fail_next(method::MONITOR_SAMPLE, BackendError::Io(io::Error::other("injected")));
    assert!(matches!(link.sample().await, Err(MonitorError::Failed(BackendError::Io(_)))));
    mock.fail_next(method::MONITOR_DISKS, BackendError::Io(io::Error::other("injected")));
    assert!(matches!(link.disks().await, Err(MonitorError::Failed(BackendError::Io(_)))));
    mock.fail_next(method::MONITOR_CURRENT, BackendError::Io(io::Error::other("injected")));
    assert!(!link.current().await);
    assert!(link.current().await);

    let calls = mock.calls();
    for op in [method::OPEN_MONITOR, method::MONITOR_SAMPLE, method::MONITOR_DISKS, method::MONITOR_CURRENT] {
        let call = format!("{op} {HOST}");
        assert!(calls.contains(&call), "{call} not in {calls:?}");
    }
    assert_eq!(mock.monitors_dropped(), 0);
    drop(link);
    assert_eq!(mock.monitors_dropped(), 1);
}

#[tokio::test(start_paused = true)]
async fn scripted_listings_repeat_and_signals_do_not_kill_a_reused_pid() {
    let (_app, mock, _rec) = within(make(MockScenario::FirstRun)).await;
    let link = within(mock.open_monitor(HOST, Line(1))).await.unwrap();
    let demo = within(link.processes()).await.unwrap();
    let pid = demo.processes.iter().find(|process| process.name == "app-worker").unwrap().pid;
    let mut reused = demo.clone();
    reused.processes.iter_mut().find(|process| process.pid == pid).unwrap().started_ms += 1;
    let target = reused.target(pid).unwrap();
    assert_ne!(Some(&target), demo.target(pid).as_ref());
    assert_eq!(within(link.signal(target, Signal::Kill)).await.unwrap(), Signalled::Sent);
    let again = within(link.processes()).await.unwrap();
    assert!(again.processes.iter().any(|process| process.pid == pid), "{again:?}");
    let later = Listing {
        uptime_ms: demo.uptime_ms + 10,
        ..demo.clone()
    };
    mock.set_processes(HOST, vec![MockListing::Listing(demo.clone()), MockListing::Listing(later.clone())]);
    assert_eq!(within(link.processes()).await.unwrap(), demo);
    for _ in 0..2 {
        assert_eq!(within(link.processes()).await.unwrap(), later);
    }
    mock.set_processes(HOST, vec![]);
    assert_eq!(within(link.processes()).await.unwrap().boot, demo.boot);

    let target = demo.target(demo.processes[1].pid).unwrap();
    mock.set_signalled(HOST, MockSignalled::Answer(Signalled::Denied));
    for _ in 0..2 {
        assert_eq!(within(link.signal(target.clone(), Signal::Kill)).await.unwrap(), Signalled::Denied);
    }
    mock.set_signalled(HOST, MockSignalled::Paused);
    assert!(matches!(within(link.signal(target.clone(), Signal::Term)).await, Err(MonitorError::Paused)));
    mock.set_signalled(HOST, MockSignalled::Failed);
    assert!(matches!(
        within(link.signal(target.clone(), Signal::Term)).await,
        Err(MonitorError::Failed(BackendError::Unavailable))
    ));
    assert_eq!(mock.signals(HOST).len(), 5);
    assert!(within(link.processes()).await.unwrap().target(target.pid()).is_some());
}

#[tokio::test(start_paused = true)]
async fn paused_and_unsupported_monitors_reject_opens_reads_and_signals() {
    let (_app, mock, _rec) = within(make(MockScenario::FirstRun)).await;
    let link = within(mock.open_monitor(HOST, Line(1))).await.unwrap();
    let listed = within(link.processes()).await.unwrap();
    let target = listed.target(listed.processes[1].pid).unwrap();

    mock.set_monitor(HOST, MockMonitor::Paused);
    assert!(matches!(mock.open_monitor(HOST, Line(1)).await, Err(MonitorError::Paused)));
    assert!(matches!(link.sample().await, Err(MonitorError::Paused)));
    assert!(matches!(link.disks().await, Err(MonitorError::Paused)));

    assert!(matches!(within(link.processes()).await, Err(MonitorError::Paused)));
    assert!(matches!(within(link.signal(target.clone(), Signal::Term)).await, Err(MonitorError::Paused)));

    mock.set_monitor(HOST, MockMonitor::Unsupported);
    assert!(matches!(mock.open_monitor(HOST, Line(1)).await, Err(MonitorError::Unsupported)));
    assert!(matches!(link.sample().await, Err(MonitorError::Failed(BackendError::Unavailable))));

    assert!(matches!(within(link.processes()).await, Err(MonitorError::Failed(BackendError::Unavailable))));
    assert!(matches!(
        within(link.signal(target.clone(), Signal::Term)).await,
        Err(MonitorError::Failed(BackendError::Unavailable))
    ));
    assert!(mock.signals(HOST).is_empty());

    mock.set_monitor(HOST, MockMonitor::SlowDemo);
    assert!(within(link.processes()).await.is_ok());
    mock.set_monitor(HOST, MockMonitor::Demo);
    assert!(link.sample().await.is_ok());
    assert!(mock.open_monitor(HOST, Line(1)).await.is_ok());
}

#[cfg(feature = "mock")]
async fn exported() -> (Arc<App>, Arc<MockBackend>, Uuid) {
    let (app, mock, _rec) = within(make(MockScenario::Populated { connections: 1, groups: 0 })).await;
    let _ = app.mock.set(mock.clone());
    let host = within(mock.connections()).await.unwrap()[0].id;
    (app, mock, host)
}

#[cfg(feature = "mock")]
#[tokio::test(start_paused = true)]
async fn process_controls_validate_hosts_and_apply_scripted_answers() {
    let (app, mock, host) = exported().await;

    let monitors = mock.lock().monitors.len();
    let unknown = Uuid::from_u128(0xdead).to_string();
    for connection in ["not-a-uuid".to_owned(), unknown] {
        assert!(!app.mock_processes(connection.clone(), MockProcessesMode::Paused));
        assert!(!app.mock_signal_answer(connection, MockSignalAnswer::Denied));
    }
    assert_eq!(mock.lock().monitors.len(), monitors);
    let link = within(mock.open_monitor(host, Line(1))).await.unwrap();
    let demo = within(link.processes()).await.unwrap();
    for mode in [
        MockProcessesMode::TooMany,
        MockProcessesMode::Paused,
        MockProcessesMode::Unsupported,
        MockProcessesMode::Failed,
    ] {
        assert!(app.mock_processes(host.to_string(), mode));
        for _ in 0..2 {
            let answer = within(link.processes()).await;
            let matched = match mode {
                MockProcessesMode::TooMany => matches!(
                    answer,
                    Err(MonitorError::Failed(BackendError::Manager(ManagerError::CommandLimit(CommandLimit::Output))))
                ),
                MockProcessesMode::Paused => matches!(answer, Err(MonitorError::Paused)),
                MockProcessesMode::Unsupported => matches!(answer, Err(MonitorError::Unsupported)),
                MockProcessesMode::Failed => matches!(answer, Err(MonitorError::Failed(BackendError::Unavailable))),
                MockProcessesMode::Demo => unreachable!(),
            };
            assert!(matched, "{mode:?}");
        }
    }
    assert!(app.mock_processes(host.to_string(), MockProcessesMode::Demo));
    let again = within(link.processes()).await.unwrap();
    assert_eq!((again.boot.as_str(), again.processes.len()), (demo.boot.as_str(), demo.processes.len()));
    let pid = again.processes.iter().find(|process| process.name == "app-worker").unwrap().pid;
    let target = again.target(pid).unwrap();
    assert!(app.mock_signal_answer(host.to_string(), MockSignalAnswer::Denied));
    assert_eq!(within(link.signal(target.clone(), Signal::Kill)).await.unwrap(), Signalled::Denied);
    assert_eq!(mock.signals(host), [(target.clone(), Signal::Kill)]);
    assert!(within(link.processes()).await.unwrap().processes.iter().any(|process| process.pid == pid));
    assert!(app.mock_signal_answer(host.to_string(), MockSignalAnswer::Sent));
    assert_eq!(
        within(link.signal(target.clone(), Signal::Term)).await.unwrap(),
        Signalled::Sent,
        "after refused signal"
    );
    assert_eq!(mock.signals(host), [(target.clone(), Signal::Kill), (target, Signal::Term)]);
    assert!(within(link.processes()).await.unwrap().processes.iter().all(|process| process.pid != pid));
}

#[tokio::test(start_paused = true)]
async fn an_agent_answers_only_where_it_is_scripted() {
    let (_app, mock, _rec) = within(make(MockScenario::FirstRun)).await;
    let link = within(mock.open_monitor(HOST, Line(1))).await.unwrap();
    assert_eq!(within(mock.agent_probe(HOST, Line(1))).await, Ok(None));
    assert!(matches!(within(link.past()).await, Ok(None)));
    assert_eq!(mock.calls().last(), Some(&format!("{} {HOST}", method::OPEN_MONITOR)));

    let x86 = |installed| Ok(Some(AgentInfo::linux(installed)));
    mock.set_agent(
        HOST,
        MockAgent {
            probe: x86(Installed::Absent),
            install: Ok(()),
            uninstall: Ok(()),
            upgrade: Ok(()),
            root_check: Ok(()),
            past: None,
        },
    );
    assert_eq!(within(mock.agent_probe(HOST, Line(1))).await, x86(Installed::Absent));
    assert!(matches!(within(link.past()).await, Ok(None)));
    let arm = AgentTarget {
        system: AgentSystem::Mac,
        arch: AgentArch::Aarch64,
    };
    assert_eq!(within(mock.agent_install(HOST, Line(1), arm, None)).await, Ok(()));
    let current = Installed::Running;
    assert_eq!(
        within(mock.agent_probe(HOST, Line(1))).await,
        Ok(Some(AgentInfo {
            target: arm,
            ..AgentInfo::linux(current)
        }))
    );
    assert_eq!(within(link.past()).await.unwrap().map(|past| past.points.len()), Some(8640 - 360));
    mock.fail_next(method::AGENT_UNINSTALL, BackendError::Unavailable);
    assert_eq!(within(mock.agent_uninstall(HOST, Line(1), None)).await, Err(AgentFault::Other));
    assert_eq!(
        within(mock.agent_probe(HOST, Line(1))).await,
        Ok(Some(AgentInfo {
            target: arm,
            ..AgentInfo::linux(current)
        }))
    );
    assert_eq!(within(mock.agent_uninstall(HOST, Line(1), None)).await, Ok(()));
    assert_eq!(
        within(mock.agent_probe(HOST, Line(1))).await,
        Ok(Some(AgentInfo {
            target: arm,
            ..AgentInfo::linux(Installed::Absent)
        }))
    );
    let ops = [method::AGENT_PROBE, method::MONITOR_PAST, method::AGENT_INSTALL, method::AGENT_UNINSTALL];
    let counted = ops.map(|op| mock.calls().iter().filter(|call| **call == format!("{op} {HOST}")).count());
    assert_eq!(counted, [4, 2, 1, 2]);

    let [first, second] = [b"one".as_slice(), b"two"].map(Arc::<[u8]>::from);
    let sent = within(mock.upload(HOST, Line(1), first.clone())).await.unwrap();
    let kept = within(mock.upload(HOST, Line(1), second.clone())).await.unwrap();
    assert_eq!(mock.uploads(HOST), [(sent.clone(), first), (kept.clone(), second.clone())]);
    assert!(sent.path != kept.path && sent.path.contains("/.rokan-plugin.new."));
    within(mock.remove_upload(HOST, Line(1), sent)).await;
    assert_eq!(mock.uploads(HOST), [(kept, second.clone())]);
    mock.fail_next(method::UPLOAD, BackendError::Unavailable);
    assert_eq!(within(mock.upload(HOST, Line(1), second)).await, Err(AgentFault::Other));
}

#[cfg(feature = "mock")]
#[tokio::test(start_paused = true)]
async fn mock_agent_scripts_a_connection() {
    let (app, mock, host) = exported().await;
    assert!(!app.mock_agent("not a uuid".into(), MockAgentMode::Running));
    let probe = |mode| {
        assert!(app.mock_agent(host.to_string(), mode));
        mock.lock()
            .monitor(host)
            .agent
            .clone()
            .map(|agent| (agent.probe.clone(), agent.install, agent.past.is_some()))
    };
    let x86 = |installed| Ok(Some(AgentInfo::linux(installed)));
    assert_eq!(probe(MockAgentMode::Unavailable), Some((Ok(None), Ok(()), false)));
    assert_eq!(probe(MockAgentMode::Absent), Some((x86(Installed::Absent), Ok(()), false)));
    assert_eq!(probe(MockAgentMode::Stale), Some((x86(Installed::Outdated), Ok(()), false)));
    assert_eq!(probe(MockAgentMode::Stopped), Some((x86(Installed::Stopped), Ok(()), false)));
    assert_eq!(probe(MockAgentMode::Running), Some((x86(Installed::Running), Ok(()), true)));
    assert_eq!(probe(MockAgentMode::Denied), Some((x86(Installed::Denied), Ok(()), false)));
    let fails = Err(AgentFault::Failed(AgentFailure::Start));
    assert_eq!(probe(MockAgentMode::AbsentFails), Some((x86(Installed::Absent), fails, false)));
}

async fn within<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), work).await.expect("not done within 5 s")
}

#[cfg(feature = "mock")]
async fn kept_open(mock: &MockBackend, connection: Uuid, keep: Keep) -> (bool, Vec<String>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let events = seen.clone();
    let (term, outbound) = terminal();
    let record: SessionEvents = Box::new(move |event| events.lock().unwrap().push(format!("{event:?}")));
    let opened = within(mock.open_ssh_terminal(connection, Uuid::from_u128(100), Some(keep), None, (term, outbound), record)).await;
    let seen = seen.lock().unwrap().clone();
    (opened.is_ok(), seen)
}

#[cfg(feature = "mock")]
#[tokio::test(start_paused = true)]
async fn mock_hold_holds_the_next_call_and_kept_opens_are_exported() {
    let (app, mock, host) = exported().await;
    assert!(!app.mock_release(method::END_KEPT.into()));
    assert!(app.mock_hold(method::END_KEPT.into()));
    let ending = tokio::spawn({
        let mock = mock.clone();
        async move { mock.end_kept(Line(1), Uuid::from_u128(1)).await }
    });
    within(async {
        while mock.calls().iter().all(|call| call != method::END_KEPT) {
            tokio::task::yield_now().await;
        }
    })
    .await;
    tokio::task::yield_now().await;
    assert!(!ending.is_finished());
    assert!(app.mock_release(method::END_KEPT.into()));
    assert!(within(ending).await.unwrap().is_ok());
    assert!(!app.mock_release(method::END_KEPT.into()));
    assert!(within(mock.end_kept(Line(1), Uuid::from_u128(1))).await.is_ok());

    assert!(app.mock_kept_opens().is_empty());
    assert!(app.mock_keep(host.to_string(), true));
    let new = Keep {
        name: Uuid::from_u128(3),
        attach: false,
    };
    let attach = Keep { attach: true, ..new };
    kept_open(&mock, host, new).await;
    kept_open(&mock, host, attach).await;
    let name = Uuid::from_u128(3).to_string();
    assert_eq!(
        app.mock_kept_opens(),
        [
            MockKeptOpen {
                name: name.clone(),
                attach: false
            },
            MockKeptOpen { name, attach: true }
        ]
    );
}

#[cfg(feature = "mock")]
#[tokio::test(start_paused = true)]
async fn ending_on_one_host_leaves_the_other_hosts_sessions() {
    let (app, mock, _rec) = within(make(MockScenario::Populated { connections: 2, groups: 0 })).await;
    let _ = app.mock.set(mock.clone());
    let hosts: Vec<Uuid> = within(mock.connections()).await.unwrap().iter().map(|profile| profile.id).collect();
    for host in &hosts {
        assert!(app.mock_keep(host.to_string(), true));
        assert!(app.mock_kept(host.to_string(), 2));
    }
    let (a, b) = (mock.kept_sessions(hosts[0]), mock.kept_sessions(hosts[1]));
    assert!(a.iter().all(|kept| !b.contains(kept)));
    assert!(app.mock_kept(hosts[0].to_string(), 2));
    assert_eq!(mock.kept_sessions(hosts[0]), a);
    within(mock.end_kept(mock.line(hosts[1]), a[0].session)).await.unwrap();
    assert_eq!(mock.kept_sessions(hosts[0]), a);
    within(mock.end_kept(mock.line(hosts[0]), a[0].session)).await.unwrap();
    assert_eq!(mock.kept_sessions(hosts[0]), a[1..]);
    assert_eq!(mock.kept_sessions(hosts[1]), b);
    for kept in &b {
        let attach = Keep {
            name: kept.session,
            attach: true,
        };
        assert!(kept_open(&mock, hosts[1], attach).await.0);
    }
}

#[cfg(feature = "mock")]
#[tokio::test(start_paused = true)]
async fn mock_keeping_scripts_kept_opens() {
    let (app, mock, host) = exported().await;
    let bound = format!("{:?}", SessionEvent::Bound(mock.line(host)));
    let named = |name| Keep { name, attach: false };
    assert!(within(mock.kept(host)).await.unwrap().is_none());
    assert_eq!(kept_open(&mock, host, named(Uuid::from_u128(1))).await, (true, vec![bound.clone()]));
    assert!(mock.kept_opens().is_empty());

    assert!(app.mock_keep(host.to_string(), true));
    assert!(app.mock_kept(host.to_string(), 2));
    let listed = within(mock.kept(host)).await.unwrap().unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed[0].created < listed[1].created && listed[0].session != listed[1].session);
    let on = || vec!["Keeping(On)".to_owned(), bound.clone()];
    let attach = Keep {
        name: listed[0].session,
        attach: true,
    };
    assert_eq!(kept_open(&mock, host, attach).await, (true, on()));
    let gone = Keep {
        name: Uuid::from_u128(2),
        attach: true,
    };
    assert_eq!(kept_open(&mock, host, gone).await, (false, vec!["Exited(None)".to_owned()]));
    assert_eq!(kept_open(&mock, host, named(Uuid::from_u128(3))).await, (true, on()));
    assert_eq!(mock.kept_sessions(host).len(), 3);
    assert_eq!(
        mock.kept_opens(),
        [
            (listed[0].session, Open::Attach),
            (Uuid::from_u128(2), Open::Attach),
            (Uuid::from_u128(3), Open::New)
        ]
    );

    assert!(app.mock_keeping(host.to_string(), MockKeeping::NoAgent));
    assert_eq!(
        kept_open(&mock, host, named(Uuid::from_u128(4))).await,
        (true, vec!["Keeping(NoAgent)".to_owned(), bound.clone()])
    );
    assert_eq!(kept_open(&mock, host, attach).await, (false, vec!["Keeping(NoAgent)".to_owned()]));
    assert_eq!(mock.kept_sessions(host).len(), 3);

    within(mock.end_kept(mock.line(host), listed[0].session)).await.unwrap();
    assert!(mock.kept_sessions(host).iter().all(|kept| kept.session != listed[0].session));
    let calls = mock.calls();
    let count = |op: &str| calls.iter().filter(|call| *call == op).count();
    assert_eq!((count(method::KEPT), count(method::END_KEPT)), (2, 1));

    for connection in ["not-a-uuid".to_owned(), Uuid::from_u128(0xdead).to_string()] {
        assert!(!app.mock_keep(connection.clone(), false));
        assert!(!app.mock_kept(connection.clone(), 1));
        assert!(!app.mock_keeping(connection, MockKeeping::On));
    }
    assert!(app.mock_keep(host.to_string(), false));
    assert!(within(mock.kept(host)).await.unwrap().is_none());
}
