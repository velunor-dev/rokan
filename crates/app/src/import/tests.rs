use super::*;
use crate::app::App;
use crate::backend::Backend;
use crate::backend::mock::{MockBackend, MockScenario, method};
use crate::testing::{cover, make, settle};
use rokan_core::connections::{AuthRef, ConnectionDraft, ProxyConfig, SecretChange};
use rokan_core::import::{
    AuthPreview, Change, Duplicate, ImportError, ImportPreview, ImportReport, Incomplete, KeyPreview, KeyProblem, KeyState, Origin, PreviewItem, SkipReason,
    Skipped,
};
use rokan_core::ssh::ProxyKind;

const CONFIG: &str = "/h/.ssh/config";

fn item(index: usize, name: &str, duplicate: Option<Duplicate>) -> PreviewItem {
    PreviewItem {
        index,
        name: name.into(),
        host: format!("{name}.example"),
        port: 22,
        user: "root".into(),
        group: Vec::new(),
        notes: String::new(),
        has_password: false,
        has_proxy_password: false,
        auth: vec![AuthPreview::Agent],
        jump: Vec::new(),
        proxy: None,
        incomplete: Vec::new(),
        blocked_by: Vec::new(),
        ignored: Vec::new(),
        origin: Origin {
            file: CONFIG.into(),
            line: Some(u32::try_from(index).unwrap() + 1),
        },
        default_action: if duplicate.is_none() { Action::Create } else { Action::Skip },
        duplicate,
    }
}

fn existing(id: u128, revision: u64, edit_version: u64, changes: Vec<Change>) -> Option<Duplicate> {
    Some(Duplicate::Existing {
        id: Uuid::from_u128(id),
        revision,
        edit_version,
        name: format!("old-{id}"),
        changes,
    })
}

fn importable(path: &str, fingerprint: &str, encrypted: bool) -> KeyPreview {
    KeyPreview {
        path: path.into(),
        state: KeyState::Importable {
            fingerprint: fingerprint.into(),
            encrypted,
        },
    }
}

fn in_vault(path: &str, id: u128, fingerprint: &str) -> KeyPreview {
    KeyPreview {
        path: path.into(),
        state: KeyState::InVault {
            id: Uuid::from_u128(id),
            fingerprint: fingerprint.into(),
        },
    }
}

fn preview(items: Vec<PreviewItem>, keys: Vec<KeyPreview>) -> ImportPreview {
    ImportPreview {
        items,
        keys,
        skipped: Vec::new(),
    }
}

fn draft(name: &str) -> ConnectionDraft {
    crate::testing::draft(name, &format!("{name}.example"), vec![AuthRef::Agent], Vec::new())
}

fn spawn_commit(import: &Arc<Import>) -> tokio::task::JoinHandle<Result<(), AppError>> {
    let import = import.clone();
    tokio::spawn(async move { import.commit(ImportTarget::Keep, None).await })
}

async fn setup() -> (Arc<App>, Arc<MockBackend>, Arc<Import>) {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let import = app.import();
    (app, mock, import)
}

async fn loaded(mock: &MockBackend, import: &Import, preview: ImportPreview) {
    import.begin().await.unwrap();
    mock.push_preview(preview);
    import.read(SourceKind::SshConfig, None).await.unwrap();
    assert_eq!(import.state().step, ImportStep::Preview);
}

fn actions(import: &Import) -> Vec<RowAction> {
    import.state().rows.into_iter().map(|row| row.action).collect()
}

fn count(mock: &MockBackend, op: &str) -> usize {
    mock.calls().iter().filter(|call| call.split(' ').next() == Some(op)).count()
}

fn last_commit(mock: &MockBackend) -> String {
    mock.calls().into_iter().rev().find(|call| call.starts_with(method::COMMIT_IMPORT)).unwrap()
}

#[tokio::test]
async fn source_discovery_and_read_failures_keep_the_picker_available() {
    let (_app, mock, import) = setup().await;
    assert_eq!(import.state().step, ImportStep::Choose);
    import.begin().await.unwrap();
    let sources = import.state().sources;
    let available: Vec<_> = sources.iter().map(|source| (source.kind, source.available)).collect();
    assert_eq!(
        available,
        [
            (SourceKind::SshConfig, true),
            (SourceKind::FinalShell, false),
            (SourceKind::Csv, true),
            (SourceKind::Json, true)
        ]
    );
    assert_eq!(sources[0].path.as_deref(), Some("/nonexistent/rokan-mock-home/.ssh/config"));
    assert_eq!(sources[2].path, None);
    let shown = |import: &Import| (import.state().kind, import.state().path);
    assert_eq!(shown(&import), (SourceKind::SshConfig, sources[0].path.clone()));
    mock.fail_next(method::READ_IMPORT, BackendError::Source(ImportError::TooLarge("/h/hosts.csv".into())));
    assert!(import.read(SourceKind::Csv, Some("/h/hosts.csv".into())).await.is_err());
    let state = import.state();
    assert_eq!(state.step, ImportStep::Choose);
    assert!(state.error.as_deref().is_some_and(|error| error.contains("hosts.csv")), "{:?}", state.error);
    import.read(SourceKind::Json, None).await.unwrap();
    assert_eq!((import.state().step, import.state().error), (ImportStep::Choose, None));
    assert_eq!(shown(&import), (SourceKind::Json, None));
    assert_eq!(count(&mock, method::READ_IMPORT), 1);
    import.read(SourceKind::Csv, None).await.unwrap();
    assert_eq!(import.state().step, ImportStep::Preview);
    assert_eq!(shown(&import), (SourceKind::Csv, Some("/h/hosts.csv".into())));
    import.begin().await.unwrap();
    assert_eq!(shown(&import), (SourceKind::SshConfig, sources[0].path.clone()));
}

#[tokio::test]
async fn preview_rows_and_actions() {
    let (_app, mock, import) = setup().await;
    let mut fresh = item(0, "fresh", None);
    fresh.notes = "rack 4".into();
    fresh.group = vec!["prod".into(), "web".into()];
    fresh.jump = vec![1];
    fresh.proxy = Some(ProxyConfig {
        kind: ProxyKind::Socks5,
        host: "proxy.example".into(),
        port: 1080,
        user: Some("u".into()),
    });
    fresh.has_proxy_password = true;
    fresh.has_password = true;
    fresh.ignored = vec!["ForwardAgent".into(), "LocalForward".into()];
    fresh.incomplete = vec![Incomplete::KeyAuthUnsupported];
    let mut dup = item(1, "dup", existing(7, 3, 2, vec![Change::Jump, Change::Auth]));
    dup.proxy = Some(ProxyConfig {
        kind: ProxyKind::Http,
        host: "fd00::1".into(),
        port: 3128,
        user: None,
    });
    let mut shown = preview(vec![fresh, dup, item(2, "again", Some(Duplicate::InBatch { first: 0 }))], Vec::new());
    shown.skipped = vec![
        Skipped {
            name: "trash".into(),
            origin: Origin {
                file: "/h/fs/conn.json".into(),
                line: None,
            },
            reason: SkipReason::Trashed,
        },
        Skipped {
            name: "bad".into(),
            origin: Origin {
                file: CONFIG.into(),
                line: Some(9),
            },
            reason: SkipReason::InvalidHost,
        },
    ];
    loaded(&mock, &import, shown).await;

    let counts = import.state().summary.counts;
    assert_eq!(counts, ["Configurations 5", "To import 2", "Existing 1", "Cannot import 3"]);
    let rows = import.state().rows;
    assert_eq!(rows.iter().map(|row| row.selectable).collect::<Vec<_>>(), [true, true, false]);
    assert_eq!(actions(&import), [RowAction::Create, RowAction::Skip, RowAction::Skip]);
    assert!(rows[1].details.len() == 3 && rows[1].details[0].contains("old-7"), "{:?}", rows[1].details);
    assert_eq!(rows[1].help, format!("Already exists, will skip · {}", rows[1].details.join(" · ")));
    assert!(rows[2].details.len() == 1 && rows[2].details[0].contains("fresh"), "{:?}", rows[2].details);
    let first = &rows[0];
    assert_eq!(first.origin, "/h/.ssh/config:1");
    assert_eq!(first.status, "Will import");
    assert_eq!(rows[1].status, "Already exists, will skip");
    assert_eq!(rows[2].status, "Will skip");
    assert_eq!(first.notes, "rack 4");
    assert_eq!(first.jump, ["dup"]);
    assert_eq!(first.proxy.as_deref(), Some("socks5://u@proxy.example:1080"));
    assert_eq!(rows[1].proxy.as_deref(), Some("http://[fd00::1]:3128"));
    assert!(first.proxy_password);
    assert_eq!(first.auth, "Local ssh-agent");
    let incomplete = "Private key authentication not imported, key to be linked manually";
    assert_eq!(first.details, [incomplete, "Ignored: ForwardAgent, LocalForward"]);
    assert_eq!(
        first.help,
        format!("Will import · {incomplete} · Password read\nIgnored: ForwardAgent, LocalForward")
    );
    let skipped = import.state().skipped;
    assert_eq!(skipped[0].origin, "/h/fs/conn.json");
    assert_eq!(skipped[1].origin, "/h/.ssh/config:9");
    assert_eq!(skipped[0].reason, "In the trash · Unsupported");

    assert!(import.set_selected(2, true).is_err());
    assert!(import.set_selected(9, false).is_err());
    import.set_selected(0, false).unwrap();
    assert_eq!(actions(&import), [RowAction::Skip; 3]);
    import.select_all(true);
    assert_eq!(actions(&import), [RowAction::Create, RowAction::Overwrite, RowAction::Skip]);
    import.select_all(false);
    assert_eq!(actions(&import), [RowAction::Skip; 3]);
}

#[tokio::test]
async fn sections_follow_the_file_or_the_group_in_order_of_appearance() {
    let (_app, mock, import) = setup().await;
    let shown = || {
        let mut items: Vec<_> = ["A", "B", "A", "", "B"]
            .iter()
            .enumerate()
            .map(|(i, _)| item(i, &format!("h{i}"), None))
            .collect();
        for (item, group) in items.iter_mut().zip(["A", "B", "A", "", "B"]) {
            item.group = group.split_terminator('/').map(str::to_owned).collect();
        }
        items[3].origin.file = "/h/.ssh/more".into();
        let mut shown = preview(items, Vec::new());
        shown.skipped = [CONFIG, "/h/.ssh/last"]
            .map(|file| Skipped {
                name: "bad".into(),
                origin: Origin { file: file.into(), line: None },
                reason: SkipReason::InvalidHost,
            })
            .into();
        shown
    };
    for (kind, expected) in [
        (
            SourceKind::SshConfig,
            vec![
                (CONFIG, vec![0, 1, 2, 4], vec![0]),
                ("/h/.ssh/more", vec![3], vec![]),
                ("/h/.ssh/last", vec![], vec![1]),
            ],
        ),
        (
            SourceKind::Csv,
            vec![("A", vec![0, 2], vec![]), ("B", vec![1, 4], vec![]), ("", vec![3], vec![0, 1])],
        ),
    ] {
        mock.push_preview(shown());
        import.read(kind, Some("/h/source".into())).await.unwrap();
        let sections = import.state().sections;
        let sections: Vec<_> = sections.iter().map(|s| (s.group.as_str(), s.rows.clone(), s.skipped.clone())).collect();
        assert_eq!(sections, expected);
    }
}

#[tokio::test]
async fn rows_of_one_existing_connection_overwrite_it_one_at_a_time() {
    use RowAction::{Create, Overwrite, Skip};
    let summary = |import: &Import| {
        let summary = import.state().summary;
        (summary.selected, summary.ready, summary.duplicates)
    };
    let (_app, mock, import) = setup().await;
    let items = vec![
        item(0, "a", existing(7, 1, 1, Vec::new())),
        item(1, "b", existing(7, 1, 1, vec![Change::Jump])),
        item(2, "c", existing(8, 1, 1, Vec::new())),
        item(3, "d", None),
    ];
    loaded(&mock, &import, preview(items, Vec::new())).await;
    let lang = i18n::current();
    let shared = |others: &str| {
        Text::new("import-duplicate-shared")
            .arg("name", Arg::Str("old-7".into()))
            .arg("others", Arg::Str(others.into()))
            .render(&lang)
    };
    let rows = import.state().rows;
    assert_eq!((&rows[0].details[0], &rows[1].details[0]), (&shared("b"), &shared("a")));
    assert!(rows[2].details[0].contains("old-8") && !rows[2].details[0].contains(", "));
    assert_eq!(
        import.state().summary.counts,
        ["Configurations 4", "To import 3", "Existing 3", "Cannot import 0"]
    );
    assert_eq!(import.state().summary.selection, "Selected 1 · Importable 3");
    assert_eq!(summary(&import), (1, 3, Some(DuplicateMode::Skip)));

    import.set_selected(1, true).unwrap();
    assert_eq!(summary(&import), (2, 3, Some(DuplicateMode::Mixed)));
    import.overwrite_duplicates(true);
    assert_eq!(actions(&import), [Skip, Overwrite, Overwrite, Create]);
    assert_eq!(summary(&import), (3, 3, Some(DuplicateMode::Overwrite)));
    import.set_selected(0, true).unwrap();
    assert_eq!(actions(&import), [Overwrite, Skip, Overwrite, Create]);
    import.select_all(true);
    assert_eq!(actions(&import), [Overwrite, Skip, Overwrite, Create]);
    import.overwrite_duplicates(false);
    assert_eq!(actions(&import), [Skip, Skip, Skip, Create]);
}

#[tokio::test]
async fn commit_builds_choices() {
    let (app, mock, import) = setup().await;
    let mut row = item(0, "web", None);
    row.auth = vec![AuthPreview::Key { key: 0, explicit: true }, AuthPreview::Key { key: 1, explicit: true }];
    let keys = vec![
        importable("/h/.ssh/id_a", "SHA256:a", false),
        importable("/h/.ssh/id_b", "SHA256:b", true),
        in_vault("/h/.ssh/id_c", 9, "SHA256:c"),
        in_vault("", 10, "SHA256:d"),
        KeyPreview {
            path: "/h/.ssh/id_e".into(),
            state: KeyState::Unusable(KeyProblem::Format),
        },
    ];
    loaded(&mock, &import, preview(vec![row], keys)).await;
    assert_eq!(import.state().rows[0].auth, "Key id_a · Key id_b");
    let rows = import.state().keys;
    assert_eq!(rows[3].path, None);
    assert_eq!(rows[2].vault_key, Some(Uuid::from_u128(9).to_string()));
    assert!(rows[1].encrypted && !rows[0].encrypted);
    assert_eq!(rows.iter().map(|key| key.usable).collect::<Vec<_>>(), [true, true, true, true, false]);
    assert!(import.set_key_import(3, false).is_err());
    assert!(import.set_key_import(4, true).is_err());
    assert!(import.set_passphrase(3, Some("x".into())).is_err());
    assert!(import.set_passphrase(0, Some("x".into())).is_err());
    import.set_key_import(0, false).unwrap();
    import.set_passphrase(1, Some("pw-b".into())).unwrap();
    assert!(import.state().keys[1].passphrase_set);
    import.set_key_import(1, false).unwrap();
    assert!(!import.state().keys[1].passphrase_set);
    import.set_key_import(1, true).unwrap();
    import.set_passphrase(1, Some("pw-b".into())).unwrap();
    assert!(!import.state().keys[0].import);

    let web = mock
        .save_connection(None, draft("web"), None, SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    assert_eq!(app.hosts().state().total, 0);
    mock.push_commit(Ok(ImportReport {
        created: vec![(0, web.id)],
        keys_imported: vec![("/h/.ssh/id_b".into(), Uuid::from_u128(11))],
        ..ImportReport::default()
    }));
    mock.expect_secret("commit_import.passphrase./h/.ssh/id_b", "pw-b");
    import.commit(ImportTarget::Keep, None).await.unwrap();
    assert_eq!(mock.secret_matched("commit_import.passphrase./h/.ssh/id_b"), Some(true));
    assert_eq!(
        last_commit(&mock),
        format!(
            "commit_import passphrase=set actions=[0:Create] keys=[/h/.ssh/id_a SHA256:a vault=none import=false passphrase=none; \
                 /h/.ssh/id_b SHA256:b vault=none import=true passphrase=set; /h/.ssh/id_c SHA256:c vault={} import=true passphrase=none]",
            Uuid::from_u128(9)
        )
    );
    let state = import.state();
    assert_eq!(state.step, ImportStep::Done);
    let report = state.report.unwrap();
    assert_eq!((report.created, report.overwritten, report.keys), (1, 0, 1));
    assert!(state.rows.is_empty() && state.keys.is_empty());
    assert_eq!(app.hosts().state().total, 1);
}

#[tokio::test]
async fn stale_preview_keeps_only_unchanged() {
    let (_app, mock, import) = setup().await;
    let first = preview(
        vec![
            item(0, "a", existing(1, 1, 1, vec![Change::Auth])),
            item(1, "b", existing(2, 1, 1, vec![Change::Auth])),
            item(2, "c", existing(3, 1, 1, vec![Change::Jump])),
            item(3, "d", existing(4, 1, 1, vec![Change::Jump])),
        ],
        vec![importable("/k/1", "SHA256:1", true), importable("/k/2", "SHA256:2", true)],
    );
    loaded(&mock, &import, first).await;
    import.overwrite_duplicates(true);
    import.set_passphrase(0, Some("p1".into())).unwrap();
    import.set_passphrase(1, Some("p2".into())).unwrap();

    mock.push_commit(Err(BackendError::Import(ImportFailure::Choice(RejectedChoice::StalePreview))));
    mock.push_preview(preview(
        vec![
            item(1, "b", existing(5, 1, 1, vec![Change::Auth])),
            item(0, "a", existing(1, 1, 1, vec![Change::Auth])),
            item(2, "c", existing(3, 2, 1, vec![Change::Jump])),
            item(3, "d", existing(4, 1, 2, vec![Change::Jump])),
        ],
        vec![importable("/k/2", "SHA256:2b", true), importable("/k/1", "SHA256:1", true)],
    ));
    assert!(import.commit(ImportTarget::Keep, None).await.is_err());
    let state = import.state();
    assert_eq!(state.step, ImportStep::Preview);
    assert!(state.notice.as_deref().is_some_and(|notice| !notice.is_empty()));
    assert_eq!(state.error, None);
    assert_eq!(actions(&import), [RowAction::Skip, RowAction::Overwrite, RowAction::Skip, RowAction::Skip]);
    assert_eq!(state.keys.iter().map(|key| key.passphrase_set).collect::<Vec<_>>(), [false, true]);
    assert_eq!(count(&mock, method::COMMIT_IMPORT), 1);
    assert_eq!(count(&mock, method::PREVIEW_IMPORT), 2);

    mock.expect_secret("commit_import.passphrase./k/1", "p1");
    import.commit(ImportTarget::Keep, None).await.unwrap();
    assert_eq!(mock.secret_matched("commit_import.passphrase./k/1"), Some(true));
    let overwrite = format!("0:Overwrite {{ id: {}, revision: 1, edit_version: 1 }}", Uuid::from_u128(1));
    assert!(last_commit(&mock).contains(&overwrite), "{}", last_commit(&mock));
    assert_eq!(import.state().notice, None);
}

#[tokio::test]
async fn stale_commit_rebases_the_original_batch_for_each_source() {
    use rokan_core::import::Source;
    for (kind, source) in [
        (SourceKind::SshConfig, Source::SshConfig),
        (SourceKind::FinalShell, Source::FinalShell),
        (SourceKind::Csv, Source::Csv),
        (SourceKind::Json, Source::Json),
    ] {
        let (app, mock, _rec) = make(MockScenario::Showcase).await;
        let import = app.import();
        let id = mock.connections().await.unwrap()[9].id;
        import.begin().await.unwrap();
        import.read(kind, Some("/fixture".into())).await.unwrap();
        import.commit(ImportTarget::Keep, None).await.unwrap();
        import.read(kind, Some("/fixture".into())).await.unwrap();
        import.overwrite_duplicates(true);
        import.set_passphrase(0, Some("test".into())).unwrap();
        assert_eq!(actions(&import)[..3], [RowAction::Overwrite; 3]);
        mock.set_favorite(vec![id], true).await.unwrap();
        assert!(import.commit(ImportTarget::Keep, None).await.is_err());
        assert_eq!(import.inner.lock().loaded.as_ref().unwrap().batch.source, source);
        assert_eq!(
            actions(&import)[..3],
            [RowAction::Overwrite, RowAction::Overwrite, RowAction::Skip],
            "{source:?}"
        );
        assert!(import.state().keys[0].passphrase_set, "{source:?}");
    }
}

#[tokio::test]
async fn secrets_not_exposed() {
    let (_app, mock, import) = setup().await;
    loaded(&mock, &import, preview(vec![item(0, "a", None)], vec![importable("/k/1", "SHA256:1", true)])).await;
    import.set_passphrase(0, Some("s3cret".into())).unwrap();
    assert!(import.state().keys[0].passphrase_set);
    assert!(!format!("{:?}", import.state()).contains("s3cret"));
    import.commit(ImportTarget::Keep, None).await.unwrap();
    assert!(!format!("{:?}", import.state()).contains("s3cret"));
    assert!(!format!("{:?}", mock.calls()).contains("s3cret"));
}

#[tokio::test]
async fn picker_sources_without_probe() {
    let (_app, mock, import) = setup().await;
    let available = |import: &Import| import.state().sources.iter().map(|source| (source.kind, source.available)).collect::<Vec<_>>();
    let fallback = [
        (SourceKind::SshConfig, false),
        (SourceKind::FinalShell, false),
        (SourceKind::Csv, true),
        (SourceKind::Json, true),
    ];
    assert_eq!((available(&import), import.state().kind), (fallback.into(), SourceKind::SshConfig));
    mock.fail_next(method::IMPORT_SOURCES, BackendError::Unavailable);
    assert!(import.begin().await.is_err());
    assert_eq!(available(&import), fallback);
    mock.push_preview(preview(vec![item(0, "a", None)], Vec::new()));
    import.read(SourceKind::Csv, Some("/h/hosts.csv".into())).await.unwrap();
    assert_eq!(import.state().step, ImportStep::Preview);
}

#[tokio::test]
async fn late_probe_leaves_newer_flow() {
    let (_app, mock, import) = setup().await;
    let gate = mock.gate(method::IMPORT_SOURCES, 1);
    mock.fail_next(method::IMPORT_SOURCES, BackendError::Unavailable);
    let beginning = tokio::spawn({
        let import = import.clone();
        async move { import.begin().await }
    });
    gate.entered().await;
    mock.push_preview(preview(vec![item(0, "a", None)], Vec::new()));
    import.read(SourceKind::Csv, Some("/h/hosts.csv".into())).await.unwrap();
    gate.release();
    beginning.await.unwrap().unwrap();
    let state = import.state();
    assert_eq!((state.step, state.error), (ImportStep::Preview, None));
}

#[tokio::test]
async fn commit_failures_clear_passphrases_and_pathless_reads_discard_the_preview() {
    let (_app, mock, import) = setup().await;
    let shown = || preview(vec![item(0, "a", None)], vec![importable("/k/1", "SHA256:1", true)]);
    loaded(&mock, &import, shown()).await;
    import.set_selected(0, false).unwrap();
    import.set_key_import(0, false).unwrap();
    for stale in [false, true] {
        import.set_passphrase(0, Some("p1".into())).unwrap();
        if stale {
            mock.push_commit(Err(BackendError::Import(ImportFailure::Choice(RejectedChoice::StalePreview))));
            mock.fail_next(method::PREVIEW_IMPORT, BackendError::Unavailable);
        } else {
            mock.fail_next(method::COMMIT_IMPORT, BackendError::Unavailable);
        }
        assert!(import.commit(ImportTarget::Keep, None).await.is_err());
        let state = import.state();
        assert_eq!(state.step, ImportStep::Preview, "stale preview: {stale}");
        assert!(state.error.is_some());
        assert_eq!(actions(&import), [RowAction::Skip]);
        assert!(!state.keys[0].import && !state.keys[0].passphrase_set);
    }
    import.set_passphrase(0, Some("p1".into())).unwrap();
    import.read(SourceKind::Json, None).await.unwrap();
    let state = import.state();
    assert_eq!((state.step, state.error), (ImportStep::Choose, None));
    assert!(state.rows.is_empty() && state.keys.is_empty());
    assert_eq!(count(&mock, method::READ_IMPORT), 1);
}

#[tokio::test]
async fn report_entries() {
    let (_app, mock, import) = setup().await;
    let plain = mock
        .save_connection(None, draft("a"), None, SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    let mut broken = draft("b");
    broken.incomplete = vec![Incomplete::KeyUnusable {
        path: "/k/x".into(),
        problem: KeyProblem::BadPassphrase,
    }];
    let broken = mock.save_connection(None, broken, None, SecretChange::Keep, SecretChange::Keep).await.unwrap();
    let fallen = mock
        .save_connection(None, draft("c"), None, SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    let mut guessed = vec![item(0, "a", None), item(1, "b", None), item(2, "c", None), item(3, "d", None)];
    for row in &mut guessed {
        row.incomplete = vec![Incomplete::MissingUser];
    }
    loaded(&mock, &import, preview(guessed, Vec::new())).await;
    mock.push_commit(Ok(ImportReport {
        created: vec![(0, plain.id), (1, broken.id), (2, fallen.id), (3, Uuid::from_u128(999))],
        password_failed: vec![0],
        incomplete: vec![2, 1, 3],
        ..ImportReport::default()
    }));
    mock.fail_next(method::CONNECTION, BackendError::Unavailable);
    import.commit(ImportTarget::Keep, None).await.unwrap();
    let report = import.state().report.unwrap();
    assert_eq!(report.password_failed.len(), 1);
    assert_eq!(report.password_failed[0].id, plain.id.to_string());
    assert_eq!(report.password_failed[0].name, "a");
    assert!(!report.password_failed[0].reason.is_empty());
    let warnings: Vec<_> = report.warnings.iter().map(|entry| (entry.id.clone(), entry.reason.as_str())).collect();
    assert_eq!(
        warnings,
        [
            (fallen.id.to_string(), "Reason not available"),
            (broken.id.to_string(), "Private key /k/x: wrong passphrase"),
            (Uuid::from_u128(999).to_string(), "Reason not available"),
        ]
    );
}

#[tokio::test]
async fn busy_during_preview_or_commit() {
    for (method, step) in [(method::PREVIEW_IMPORT, ImportStep::Reading), (method::COMMIT_IMPORT, ImportStep::Committing)] {
        let (_app, mock, import) = setup().await;
        let gate = mock.gate(method, 1);
        let task = if step == ImportStep::Reading {
            import.begin().await.unwrap();
            tokio::spawn({
                let import = import.clone();
                async move { import.read(SourceKind::SshConfig, None).await }
            })
        } else {
            loaded(&mock, &import, preview(vec![item(0, "a", None)], Vec::new())).await;
            spawn_commit(&import)
        };
        gate.entered().await;
        assert_eq!(import.state().step, step, "{method}");
        assert!(!import.close(import.state().form));
        let mut beginning = std::pin::pin!(import.begin());
        assert!(
            beginning
                .as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        assert!(import.read(SourceKind::SshConfig, None).await.is_err());
        if step == ImportStep::Committing {
            assert!(import.commit(ImportTarget::Keep, None).await.is_err());
            assert!(import.set_selected(0, false).is_err());
        }
        gate.release();
        task.await.unwrap().unwrap();
        beginning.await.unwrap();
        assert_eq!((import.state().step, import.state().report), (ImportStep::Choose, None));
        assert_eq!(count(&mock, method::COMMIT_IMPORT), usize::from(step == ImportStep::Committing));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_waits_for_commit() {
    let (app, mock, import) = setup().await;
    loaded(&mock, &import, preview(vec![item(0, "a", None)], Vec::new())).await;
    let gate = mock.gate(method::COMMIT_IMPORT, 1);
    let committing = spawn_commit(&import);
    gate.entered().await;
    let (entered, waiting) = std::sync::mpsc::channel();
    *app.core.busy.waiting.lock().unwrap() = Some(entered);
    let shut = std::thread::spawn({
        let app = app.clone();
        move || app.shutdown()
    });
    waiting
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("shutdown did not wait for the running commit");
    assert_eq!((import.state().step, import.state().rows.len()), (ImportStep::Committing, 1));
    gate.release();
    shut.join().unwrap();
    committing.await.unwrap().unwrap();
    assert_eq!(count(&mock, method::COMMIT_IMPORT), 1);
    let state = import.state();
    assert_eq!(state.step, ImportStep::Choose);
    assert!(state.rows.is_empty() && state.report.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finished_commit_leaves_newer_import_at_shutdown() {
    let (app, mock, import) = setup().await;
    loaded(&mock, &import, preview(vec![item(0, "a", None)], Vec::new())).await;
    let refresh = mock.gate(method::GROUPS, u32::try_from(count(&mock, method::GROUPS)).unwrap() + 2);
    let first = spawn_commit(&import);
    refresh.entered().await;
    assert_eq!(import.state().step, ImportStep::Done);

    mock.push_preview(preview(vec![item(0, "b", None), item(1, "c", None)], Vec::new()));
    import.read(SourceKind::SshConfig, None).await.unwrap();
    let gate = mock.gate(method::COMMIT_IMPORT, 2);
    let second = spawn_commit(&import);
    gate.entered().await;
    assert_eq!(import.state().step, ImportStep::Committing);
    std::thread::spawn({
        let app = app.clone();
        move || app.shutdown()
    })
    .join()
    .unwrap();
    refresh.release();
    let _ = first.await.unwrap();
    let state = import.state();
    assert_eq!(state.step, ImportStep::Committing);
    assert_eq!(state.rows.len(), 2);
    gate.release();
    let _ = second.await.unwrap();
    assert_eq!(import.state().step, ImportStep::Choose);
}

type Retry = std::pin::Pin<Box<dyn Future<Output = Result<(), AppError>> + Send>>;

#[derive(Default)]
struct RetryOnFailure {
    app: std::sync::OnceLock<std::sync::Weak<App>>,
    armed: std::sync::atomic::AtomicBool,
    retry: std::sync::Mutex<Option<Retry>>,
}

impl crate::app::Listener for RetryOnFailure {
    fn changed(&self, model: ModelId) {
        let Some(app) = self.app.get().and_then(std::sync::Weak::upgrade) else {
            return;
        };
        if model != ModelId::Import || app.import().state().step != ImportStep::Preview {
            return;
        }
        if !self.armed.swap(false, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let ticket = app.import().begin_commit(ImportTarget::Keep, None).unwrap();
        let mut retry: std::pin::Pin<Box<dyn Future<Output = Result<(), AppError>> + Send>> = Box::pin(async move { ticket.finish().await });
        assert!(retry.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())).is_pending());
        app.shutdown();
        *self.retry.lock().unwrap() = Some(retry);
    }

    fn clipboard(&self, _: String, _: u64, _: String) {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_commit_leaves_retry_at_shutdown() {
    let mock = MockBackend::new(MockScenario::FirstRun);
    let listener = Arc::new(RetryOnFailure::default());
    let app = App::with_backend(mock.clone(), listener.clone(), tokio::runtime::Handle::current());
    let _ = listener.app.set(Arc::downgrade(&app));
    app.start(crate::testing::system("en-US"));
    settle(&app).await;
    let import = app.import();
    loaded(&mock, &import, preview(vec![item(0, "a", None)], Vec::new())).await;
    mock.fail_next(method::COMMIT_IMPORT, BackendError::Io(std::io::Error::other("injected")));
    let gate = mock.gate(method::COMMIT_IMPORT, 2);
    listener.armed.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(import.commit(ImportTarget::Keep, None).await.is_err());
    let retry = listener.retry.lock().unwrap().take().expect("the retry claimed during the failure");
    assert_eq!(import.state().step, ImportStep::Committing);
    assert_eq!(import.state().rows.len(), 1);
    gate.release();
    let _ = retry.await;
    assert_eq!(import.state().step, ImportStep::Choose);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn owned_runtime_shutdown_closes_dropped_commit() {
    let mock = MockBackend::new(MockScenario::FirstRun);
    let rec = Arc::new(crate::testing::Recorder::default());
    let app = App::owned(
        {
            let mock = mock.clone();
            move |_| mock
        },
        rec.clone(),
    );
    app.start(crate::testing::system("en-US"));
    rec.until(|_| app.state().boot != crate::app::BootState::Starting).await;
    let import = app.import();
    loaded(&mock, &import, preview(vec![item(0, "a", None)], Vec::new())).await;
    let gate = mock.gate(method::COMMIT_IMPORT, 1);
    let committing = spawn_commit(&import);
    gate.entered().await;
    std::thread::spawn({
        let app = app.clone();
        move || app.shutdown()
    })
    .join()
    .unwrap();
    assert!(committing.await.unwrap().is_err());
    gate.assert_not_timed_out();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while import.state().step == ImportStep::Committing && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let state = import.state();
    assert_eq!(state.step, ImportStep::Choose);
    assert!(state.rows.is_empty());
}

#[tokio::test]
async fn commit_puts_every_row_into_the_target_group() {
    let (app, mock, _rec) = make(MockScenario::Showcase).await;
    let import = app.import();
    import.begin().await.unwrap();
    let ids = async || mock.connections().await.unwrap().into_iter().map(|profile| profile.id).collect::<HashSet<_>>();
    let groups_of = async |ids: &HashSet<Uuid>| {
        let profiles = mock.connections().await.unwrap().into_iter().filter(|profile| ids.contains(&profile.id));
        profiles.map(|profile| profile.group).collect::<HashSet<_>>().into_iter().collect::<Vec<_>>()
    };
    let groups = mock.groups().await.unwrap();
    let before = ids().await;
    import.read(SourceKind::SshConfig, None).await.unwrap();
    let listed = import.state().groups;
    assert_eq!(listed.len(), groups.len());
    assert!(listed.iter().any(|choice| choice.title.contains(" / ")), "{listed:?}");
    assert!(import.commit(ImportTarget::Existing { id: "nope".into() }, None).await.is_err());
    assert_eq!(import.state().step, ImportStep::Preview);
    import.commit(ImportTarget::New { name: "Imported".into() }, None).await.unwrap();
    let after = mock.groups().await.unwrap();
    assert_eq!(after.len(), groups.len() + 1);
    let imported = after.iter().find(|group| group.name == "Imported").unwrap();
    assert_eq!(imported.parent, None);
    let created: HashSet<_> = ids().await.difference(&before).copied().collect();
    assert!(!created.is_empty());
    assert_eq!(groups_of(&created).await, [Some(imported.id)]);

    import.read(SourceKind::SshConfig, None).await.unwrap();
    assert!(import.state().groups.iter().any(|choice| choice.id == imported.id.to_string()));
    let nested = listed.iter().find(|choice| choice.title.contains(" / ")).unwrap();
    import.overwrite_duplicates(true);
    let target = ImportTarget::Existing { id: nested.id.clone() };
    let approval = import.approval(target.clone()).await.unwrap().unwrap().approval;
    import.commit(target, Some(approval)).await.unwrap();
    assert_eq!(groups_of(&created).await, [Some(nested.id.parse().unwrap())]);

    import.read(SourceKind::SshConfig, None).await.unwrap();
    import.overwrite_duplicates(true);
    import.commit(ImportTarget::New { name: "Imported".into() }, None).await.unwrap();
    assert_eq!(mock.groups().await.unwrap(), after);
    assert_eq!(groups_of(&created).await, [Some(imported.id)]);
}

#[tokio::test]
async fn import_close() {
    let (app, mock, _rec) = make(MockScenario::Showcase).await;
    let import = app.import();
    import.begin().await.unwrap();
    import.read(SourceKind::SshConfig, None).await.unwrap();
    import.set_passphrase(0, Some("1".into())).unwrap();
    assert!(import.state().keys[0].passphrase_set);
    assert!(import.close(import.state().form));
    let state = import.state();
    assert_eq!(state.step, ImportStep::Choose);
    assert!(state.rows.is_empty() && state.keys.is_empty());
    import.read(SourceKind::SshConfig, None).await.unwrap();
    assert!(!import.state().keys[0].passphrase_set);

    let gate = mock.gate(method::COMMIT_IMPORT, 1);
    let committing = spawn_commit(&import);
    gate.entered().await;
    assert!(!import.close(import.state().form));
    assert_eq!(import.state().step, ImportStep::Committing);
    gate.release();
    committing.await.unwrap().unwrap();
    assert_eq!(import.state().step, ImportStep::Done);
    assert!(import.close(import.state().form));
    assert_eq!(import.state().report, None);
}

#[tokio::test]
async fn import_group_coverage_follows_actual_destinations() {
    let (app, mock, _rec) = make(MockScenario::Showcase).await;
    let import = app.import();
    let groups = mock.groups().await.unwrap();
    let parent = &groups[0];
    let child = groups.iter().find(|g| g.parent == Some(parent.id)).unwrap();
    let mut row = item(0, "new", None);
    row.group = vec![parent.name.clone(), child.name.clone(), "new".into()];
    let mut second = item(1, "other", None);
    second.group = vec![parent.name.clone()];
    loaded(&mock, &import, preview(vec![row, second], vec![])).await;
    for target in [
        ImportTarget::Keep,
        ImportTarget::Existing { id: child.id.to_string() },
        ImportTarget::New { name: parent.name.clone() },
    ] {
        assert!(import.approval(target).await.unwrap().unwrap().text.message.contains("Codex"));
    }
    assert!(import.approval(ImportTarget::New { name: "unused".into() }).await.unwrap().is_none());
    mock.fail_next(method::KEYS_COVERING_GROUP, BackendError::Unavailable);
    assert!(import.approval(ImportTarget::Keep).await.is_err());
    import.select_all(false);
    for target in [ImportTarget::Keep, ImportTarget::Existing { id: child.id.to_string() }] {
        assert!(import.approval(target).await.unwrap().is_none());
    }
}

#[tokio::test]
async fn covered_groups_are_not_filled_unasked() {
    let (_app, mock, import) = setup().await;
    let mut rows = vec![];
    for (index, name) in ["ops", "lab"].into_iter().enumerate() {
        let group = mock.create_group(None, name.into()).await.unwrap().id;
        cover(&mock, &format!("{name} key"), group).await;
        let mut row = item(index, name, None);
        row.group = vec![name.into(), "new".into()];
        rows.push(row);
    }
    loaded(&mock, &import, preview(rows, vec![importable("/h/id", "SHA256:a", true)])).await;
    import.set_passphrase(0, Some("secret".into())).unwrap();
    let approval = async || Some(import.approval(ImportTarget::Keep).await.unwrap().unwrap().approval);
    let refused = async |approval| {
        let result = import.commit(ImportTarget::Keep, approval).await;
        assert!(matches!(result, Err(AppError::Unapproved { .. })), "{result:?}");
        let state = import.state();
        assert_eq!((state.step, state.error, state.keys[0].passphrase_set), (ImportStep::Preview, None, true));
        assert_eq!(mock.count(method::COMMIT_IMPORT), 0);
    };
    refused(None).await;
    let agreed = approval().await;
    let lab = mock.groups().await.unwrap().into_iter().find(|g| g.name == "lab").unwrap().id;
    cover(&mock, "Newcomer", lab).await;
    refused(agreed).await;
    mock.push_commit(Ok(ImportReport::default()));
    import.commit(ImportTarget::Keep, approval().await).await.unwrap();
}

#[tokio::test]
async fn commit_runs_without_a_waiter() {
    let (_app, mock, import) = setup().await;
    loaded(&mock, &import, preview(vec![item(0, "a", None)], vec![])).await;
    let gate = mock.gate(method::COMMIT_IMPORT, 1);
    drop(import.begin_commit(ImportTarget::Keep, None).unwrap());
    assert!(import.state().committing);
    assert!(!import.close(import.state().form));
    gate.entered().await;
    gate.release();
    import.settled().await;
    assert!(!import.state().committing);
    assert_eq!(import.state().step, ImportStep::Done);
}

#[tokio::test]
async fn dismissed_read_cannot_close_the_next_form() {
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    let import = app.import();
    import.begin().await.unwrap();
    let first = import.state().form;
    let gate = mock.gate(method::READ_IMPORT, 1);
    let reading = import.begin_read(SourceKind::SshConfig, None).unwrap().unwrap();
    gate.entered().await;
    import.dismiss(first);
    import.forget();
    import.begin().await.unwrap();
    import.read(SourceKind::SshConfig, None).await.unwrap();
    import.select_all(false);
    import.set_passphrase(0, Some("demo".into())).unwrap();
    let before = import.state();
    let notifications = rec.changed().len();
    gate.release();
    reading.finish().await.unwrap();
    import.dismiss(first);
    assert!(!import.close(first));
    assert!(before == import.state());
    assert_eq!(notifications, rec.changed().len());
    assert!(!import.busy());
}

#[tokio::test]
async fn repeated_choices_and_busy_close_do_not_notify() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let import = app.import();
    loaded(&mock, &import, preview(vec![item(0, "a", None)], Vec::new())).await;
    let before = rec.changed().len();
    import.select_all(true);
    assert!(!rec.changed()[before..].contains(&ModelId::Import));
    let gate = mock.gate(method::COMMIT_IMPORT, 1);
    let commit = spawn_commit(&import);
    gate.entered().await;
    let before = rec.changed().len();
    assert!(!import.close(import.state().form));
    gate.release();
    assert!(!rec.changed()[before..].contains(&ModelId::Import));
    let _ = commit.await.unwrap();
}
