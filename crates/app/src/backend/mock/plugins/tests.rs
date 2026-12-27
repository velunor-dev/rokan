//! `mock_follows_the_plugin_protocol` is one story: a run excludes other tasks and everything of its plugin, a viewer
//! gets it whole, live or afterwards, and a plugin removed without its packages adopts them the next time.

use super::*;
use crate::app::App;
use crate::backend::Backend;
use crate::backend::mock::{LINUX_X86_64, MockScenario};
use crate::plugins::testing::{bundle, manifest as plugin_json};
use crate::testing::make;
use rokan_core::collect::manage::{ManageReply, ServiceAction};
use rokan_core::collect::plugins::PluginArgs;
use rokan_core::ssh::Line;
use serde::de::DeserializeOwned;

use ManageRequest as R;
use PluginState as St;
use PluginStep as Step;

const APT: Uuid = SHOWCASE_HOSTS[0];
const DNF: Uuid = SHOWCASE_HOSTS[4];
const PACMAN: Uuid = SHOWCASE_HOSTS[6];

async fn mock() -> (Arc<App>, Arc<MockBackend>) {
    let (app, mock, _) = make(MockScenario::Management).await;
    (app, mock)
}

fn embedded(id: &str) -> &'static Arc<Bundle> {
    official().iter().find(|b| b.package.manifest.id == id).unwrap()
}

async fn ask<T: DeserializeOwned>(mock: &MockBackend, host: Uuid, request: ManageRequest) -> Result<T, ManageError> {
    let body = mock.manage(host, Line(1), request, None).await.unwrap();
    match ManageReply::decode(&body).unwrap() {
        ManageReply::Data { data, .. } => Ok(data),
        ManageReply::Error(e) => Err(e),
    }
}

async fn list(mock: &MockBackend, host: Uuid) -> Vec<InstalledPlugin> {
    ask(mock, host, R::PluginList).await.unwrap()
}

async fn install(mock: &MockBackend, host: Uuid, b: &Bundle, scripts_ok: bool) -> Result<u64, ManageError> {
    let upload = mock.upload(host, Line(1), b.bytes.clone()).await.unwrap();
    let request = R::PluginInstall {
        path: upload.path.clone(),
        sha256: b.sha256.clone(),
        source: b.origin,
        scripts_ok,
        expected_sha256: mock
            .plugins(host)
            .into_iter()
            .find(|p| p.id == b.package.manifest.id)
            .and_then(|p| p.current.or(p.target))
            .map(|r| r.sha256),
        source_version: None,
    };
    let reply = ask::<PluginStarted>(mock, host, request).await;
    mock.remove_upload(host, Line(1), upload).await;
    reply.map(|started| started.run)
}

fn uninstall(id: &str, [stop_services, remove_packages, remove_data, force]: [bool; 4]) -> ManageRequest {
    R::PluginUninstall {
        id: id.into(),
        stop_services,
        remove_packages,
        remove_data,
        force,
    }
}

fn query(id: &str, query: &str) -> ManageRequest {
    R::PluginQuery {
        id: id.into(),
        query: query.into(),
    }
}

fn action(id: &str, action: &str, args: Value) -> ManageRequest {
    R::PluginAction {
        id: id.into(),
        action: action.into(),
        args: PluginArgs(args.as_object().unwrap().clone()),
    }
}

async fn view(mock: &MockBackend, host: Uuid) -> (Vec<PluginChunk>, Result<(), ManageFault>) {
    let (tx, mut rx) = mpsc::channel(64);
    let end = mock.manage(host, Line(1), R::PluginView, Some(tx)).await.map(drop);
    let mut chunks = vec![];
    while let Ok(body) = rx.try_recv() {
        match ManageReply::decode(&body).unwrap() {
            ManageReply::Data { data, .. } => chunks.push(data),
            ManageReply::Error(e) => panic!("{e:?}"),
        }
    }
    (chunks, end)
}

fn went(chunks: &[PluginChunk]) -> Vec<PluginStep> {
    let step = |chunk: &PluginChunk| match chunk {
        PluginChunk::Step { step } => Some(*step),
        _ => None,
    };
    chunks.iter().filter_map(step).collect()
}

fn said(chunks: &[PluginChunk]) -> String {
    let text = |chunk: &PluginChunk| match chunk {
        PluginChunk::Output { text } => Some(text.clone()),
        _ => None,
    };
    chunks.iter().filter_map(text).collect()
}

fn ended(chunks: &[PluginChunk]) -> (Option<PluginState>, Option<PluginFailure>) {
    match chunks.last() {
        Some(PluginChunk::Done { state, failure, .. }) => (*state, failure.clone()),
        other => panic!("{other:?}"),
    }
}

fn state(p: &[InstalledPlugin]) -> Vec<(&str, PluginState, Option<PluginStep>)> {
    p.iter().map(|p| (p.id.as_str(), p.state, p.step)).collect()
}

#[tokio::test(start_paused = true)]
async fn hosts_start_with_their_plugins() {
    let (_app, mock) = mock().await;
    for (host, expected) in [
        (APT, ("postgresql", St::Installed, None)),
        (DNF, ("redis", St::Installed, None)),
        (PACMAN, ("redis", St::InstallFailed, Some(Step::Packages))),
    ] {
        assert_eq!(state(&list(&mock, host).await), [expected]);
        assert_eq!(view(&mock, host).await, (vec![PluginChunk::Idle], Ok(())));
    }
    let current = list(&mock, APT).await[0].current.clone().unwrap();
    assert_eq!(current.sha256, embedded("postgresql").sha256);
    let old = list(&mock, DNF).await[0].current.clone().unwrap();
    assert!(newer(&embedded("redis").package.manifest.version, &old.version));
    let m = manifest(Some(&old)).unwrap();
    assert_eq!((m.version, m.id.as_str()), (old.version, "redis"));
    let failed = list(&mock, PACMAN).await.remove(0);
    assert!(failed.current.is_none() && failed.output.unwrap().contains("unable to lock"));
    for (host, units) in [(APT, &["postgresql.service", "postgresql@15-main.service"][..]), (DNF, &["valkey.service"])] {
        let services: Vec<Service> = ask(&mock, host, R::ServiceList { scope: Scope::System }).await.unwrap();
        assert!(units.iter().all(|unit| services.iter().any(|s| s.unit == *unit && s.active == "active")));
    }
    assert_eq!(ask::<Vec<InstalledPlugin>>(&mock, SHOWCASE_HOSTS[5], R::PluginList).await, Ok(vec![]));
}

#[tokio::test(start_paused = true)]
async fn every_embedded_query_has_whole_rows() {
    for manager in [Installer::Apt, Installer::Dnf, Installer::Pacman] {
        for b in official() {
            let m = &b.package.manifest;
            for q in &m.queries {
                let name = format!("{manager:?} {} {}", m.id, q.id);
                let rows = match fixed(&m.id, &q.id, Some(manager)) {
                    Some(rows) => checked(m, q, &rows).unwrap_or_else(|e| panic!("{name}: {e}")),
                    None => checked(m, q, &sample(m, q)).unwrap(),
                };
                assert!(rows.rows.iter().all(|row| row.len() == q.columns.len()), "{name}");
                let refused = usize::from((m.id.as_str(), q.id.as_str()) == ("postgresql", "databases"));
                assert_eq!(rows.invalid.len(), refused, "{name}");
                assert!(!rows.rows.is_empty() || feeds(m, &q.id), "{name}");
            }
        }
    }
    let (_app, mock) = mock().await;
    let b = bundle(
        plugin_json(json!({"queries": [
            {"id": "state", "kind": "status", "label": {"en": "S"}, "columns": [{"id": "used", "kind": "bytes", "label": {"en": "U"}}]},
            {"id": "items", "label": {"en": "I"}, "columns": [{"id": "name", "label": {"en": "N"}, "chars": "a-z0-9_", "max": 20}, {"id": "on", "kind": "bool", "label": {"en": "O"}}]},
        ]})),
        &[("server.js", b"")],
        PluginSource::File,
    );
    install(&mock, APT, &b, true).await.unwrap();
    view(&mock, APT).await.1.unwrap();
    let rows = |id: &'static str| ask::<PluginRows>(&mock, APT, query("demo", id));
    assert_eq!(rows("state").await.unwrap().rows.len(), 1);
    let items = rows("items").await.unwrap();
    assert_eq!((items.rows.len(), items.invalid), (3, vec![]));
}

#[tokio::test(start_paused = true)]
async fn mock_follows_the_plugin_protocol() {
    let (_app, mock) = mock().await;
    let redis = embedded("redis");
    let run = install(&mock, APT, redis, true).await.unwrap();
    assert_eq!(state(&list(&mock, APT).await)[1], ("redis", St::Installing, Some(Step::Prepare)));
    let ran = list(&mock, APT).await[1].target.clone().unwrap();
    assert_eq!(
        (ran.sha256.as_str(), ran.source, ran.scripts_ok),
        (redis.sha256.as_str(), PluginSource::Official, true)
    );

    let busy = Err(ManageError::Busy);
    assert_eq!(install(&mock, APT, embedded("postgresql"), true).await, busy);
    for request in [
        R::PluginRetry { id: "postgresql".into() },
        uninstall("postgresql", [false; 4]),
        query("redis", "settings"),
        action("redis", "memory", json!({})),
        R::CertDelete { id: "a".into() },
    ] {
        assert_eq!(ask::<Value>(&mock, APT, request).await, Err(ManageError::Busy));
    }
    ask::<PluginRows>(&mock, APT, query("postgresql", "roles")).await.unwrap();
    let refused = mock.agent_upgrade(APT, Line(1), LINUX_X86_64).await;
    assert_eq!(refused, Err(crate::backend::AgentFault::Failed(rokan_core::ssh::AgentFailure::Busy)));

    let (live, end) = view(&mock, APT).await;
    assert_eq!(end, Ok(()));
    let started = PluginChunk::Started {
        run,
        id: "redis".into(),
        version: redis.package.manifest.version.clone(),
        task: PluginTask::Install,
        retry: false,
    };
    assert_eq!(live[0], started);
    assert_eq!(went(&live), [Step::Prepare, Step::Packages, Step::Install, Step::Services]);
    assert_eq!(ended(&live), (Some(St::Installed), None));
    assert_eq!(view(&mock, APT).await.0, live);
    let p = list(&mock, APT).await.remove(1);
    assert_eq!((p.state, p.step, p.target, p.output), (St::Installed, None, None, None));
    assert_eq!((p.current, p.added.as_slice(), p.adopted), (Some(ran), &["redis-server".to_owned()][..], false));
    assert_eq!(ask::<()>(&mock, APT, R::PluginCancel { run }).await, Err(ManageError::NotFound));
    mock.agent_upgrade(APT, Line(1), LINUX_X86_64).await.unwrap();
    assert_eq!(view(&mock, APT).await.0, [PluginChunk::Idle], "another process");

    ask::<PluginStarted>(&mock, APT, uninstall("redis", [true, false, false, false])).await.unwrap();
    let (chunks, _) = view(&mock, APT).await;
    assert_eq!(went(&chunks), [Step::StopServices, Step::Uninstall, Step::Remove]);
    assert_eq!(ended(&chunks), (None, None));
    assert_eq!(list(&mock, APT).await.len(), 1);
    assert_eq!(ask::<Value>(&mock, APT, query("redis", "settings")).await, Err(ManageError::NotFound));
    install(&mock, APT, redis, true).await.unwrap();
    assert!(!said(&view(&mock, APT).await.0).contains("redis-server ..."), "nothing was installed");
    let p = list(&mock, APT).await.remove(1);
    assert!(p.adopted && p.added.is_empty());
}

#[tokio::test(start_paused = true)]
async fn packages_are_refused_as_by_the_agent() {
    let (_app, mock) = mock().await;
    let redis = embedded("redis");
    let old = |version: &str, origin| bundle(plugin_json(json!({"id": "redis", "version": version})), &[("server.js", b"")], origin);
    let faulty = |b: Arc<Bundle>, expected| (b, true, expected);
    let version = |b: &Bundle| b.package.manifest.version.clone();
    install(&mock, DNF, redis, true).await.unwrap();
    assert_eq!(went(&view(&mock, DNF).await.0), [Step::Prepare, Step::Packages, Step::Update, Step::Switch]);
    for (b, scripts_ok, expected) in [
        faulty(old("0.1.0", PluginSource::File), PluginFault::Older { installed: version(redis) }),
        faulty(old("9.0.0", PluginSource::File), PluginFault::Official),
        (redis.clone(), false, PluginFault::ScriptsNotConfirmed),
        faulty(
            bundle(plugin_json(json!({"agent": "99.0.0"})), &[], PluginSource::File),
            PluginFault::Unsupported {
                reason: PluginUnsupported::AgentVersion { needs: "99.0.0".into() },
            },
        ),
        faulty(
            bundle(plugin_json(json!({"packages": {"apt": ["demo"]}})), &[], PluginSource::File),
            PluginFault::Unsupported {
                reason: PluginUnsupported::PackageManager,
            },
        ),
    ] {
        assert_eq!(install(&mock, DNF, &b, scripts_ok).await, Err(fault(expected)));
    }
    let upload = mock.upload(DNF, Line(1), Arc::from(&b"nothing"[..])).await.unwrap();
    let send = |path: &str, sha256: String| R::PluginInstall {
        path: path.into(),
        sha256,
        source: PluginSource::File,
        scripts_ok: true,
        expected_sha256: None,
        source_version: None,
    };
    let reply = ask::<Value>(&mock, DNF, send(&upload.path, sha256(b"nothing"))).await;
    assert!(
        matches!(
            reply,
            Err(ManageError::Plugin {
                fault: PluginFault::Package { .. }
            })
        ),
        "{reply:?}"
    );
    let whole = mock.upload(DNF, Line(1), redis.bytes.clone()).await.unwrap();
    let message = "the uploaded file does not match its SHA-256".into();
    let reply = ask::<Value>(&mock, DNF, send(&whole.path, "00".into())).await;
    assert_eq!(reply, Err(fault(PluginFault::Package { message })));
    assert_eq!(ask::<Value>(&mock, DNF, send("/tmp/other", "00".into())).await, Err(ManageError::Invalid));

    for (host, request, expected) in [
        (DNF, R::PluginRetry { id: "redis".into() }, refused(St::Installed)),
        (DNF, uninstall("redis", [false, false, false, true]), refused(St::Installed)),
        (DNF, uninstall("redis", [true, false, false, true]), ManageError::Invalid),
        (DNF, R::PluginRetry { id: "nothing".into() }, ManageError::NotFound),
        (DNF, R::PluginRetry { id: "../x".into() }, ManageError::Invalid),
        (PACMAN, query("redis", "settings"), refused(St::InstallFailed)),
    ] {
        assert_eq!(ask::<Value>(&mock, host, request).await, Err(expected));
    }
    for request in [
        query("redis", "nothing"),
        action("redis", "nothing", json!({})),
        action("redis", "memory", json!({})),
    ] {
        let reply = ask::<Value>(&mock, DNF, request).await;
        let args = |f: &PluginFault| {
            matches!(
                f,
                PluginFault::Script {
                    kind: ScriptErrorKind::Args,
                    ..
                }
            )
        };
        assert!(matches!(&reply, Err(ManageError::Plugin { fault }) if args(fault)), "{reply:?}");
    }
    mock.refuse_plugin_request(DNF, ManageError::Busy);
    assert_eq!(install(&mock, DNF, redis, true).await, Err(ManageError::Busy));
    install(&mock, DNF, redis, true).await.unwrap();
}

fn with_backup() -> Arc<Bundle> {
    bundle(
        plugin_json(json!({"actions": [{"id": "backup", "label": {"en": "Back up"}, "long": true}]})),
        &[("server.js", b"")],
        PluginSource::File,
    )
}

fn packaged(id: &str, packages: &[&str]) -> Arc<Bundle> {
    let services: Vec<Value> = packages.iter().map(|name| json!({"unit": format!("{name}.service")})).collect();
    let parts = json!({"id": id, "packages": {"apt": packages}, "services": services});
    bundle(plugin_json(parts), &[], PluginSource::File)
}

async fn units(mock: &MockBackend, host: Uuid) -> Vec<String> {
    let services: Vec<Service> = ask(mock, host, R::ServiceList { scope: Scope::System }).await.unwrap();
    services.into_iter().map(|s| s.unit).collect()
}

#[tokio::test(start_paused = true)]
async fn packages_the_host_has_are_taken_over_and_stay() {
    let (_app, mock) = mock().await;
    let find = async |id: &str| list(&mock, APT).await.into_iter().find(|p| p.id == id).unwrap();
    install(&mock, APT, &packaged("web", &["nginx"]), true).await.unwrap();
    assert!(!said(&view(&mock, APT).await.0).contains("nginx ..."));
    let p = find("web").await;
    assert_eq!((p.adopted, p.added.len()), (true, 0));

    install(&mock, APT, &packaged("both", &["nginx", "extra"]), true).await.unwrap();
    tokio::time::advance(STEP * 20).await;
    assert!(
        units(&mock, APT).await.contains(&"extra.service".into()),
        "a list of services alone moves the run on"
    );
    let p = find("both").await;
    assert_eq!((p.adopted, p.added), (false, vec!["extra".to_owned()]));
    ask::<PluginStarted>(&mock, APT, uninstall("both", [true, true, false, false])).await.unwrap();
    let removed = said(&view(&mock, APT).await.0);
    assert!(removed.contains("Removing extra") && !removed.contains("Removing nginx"));
    let left = units(&mock, APT).await;
    assert!(left.contains(&"nginx.service".into()) && !left.contains(&"extra.service".into()));

    let step = Step::Packages;
    let cause = PluginCause::Package {
        failure: InstallFailure::Locked,
    };
    let script = MockRun {
        output: vec![],
        failure: Some(PluginFailure { step, cause }),
    };
    mock.script_plugin_run(APT, script);
    for id in ["late", "early"] {
        install(&mock, APT, &packaged(id, &["shared"]), true).await.unwrap();
        view(&mock, APT).await.1.unwrap();
    }
    ask::<PluginStarted>(&mock, APT, R::PluginRetry { id: "late".into() }).await.unwrap();
    view(&mock, APT).await.1.unwrap();
    let p = find("late").await;
    assert_eq!((p.state, p.adopted, p.added.len()), (St::Installed, false, 0), "the first answer stays");
}

#[tokio::test(start_paused = true)]
async fn an_uninstalled_agent_leaves_the_software() {
    let (_app, mock) = mock().await;
    let gate = mock.gate_after(method::MANAGE, 1);
    let (_, next) = tokio::join!(ask::<PluginRows>(&mock, APT, query("postgresql", "roles")), async {
        gate.entered().await;
        mock.restart_agent(APT);
        let next = ask::<PluginRows>(&mock, APT, query("postgresql", "roles")).await;
        gate.release();
        next
    });
    next.unwrap();
    mock.agent_uninstall(APT, Line(1), None).await.unwrap();
    assert!(list(&mock, APT).await.is_empty() && view(&mock, APT).await.0 == [PluginChunk::Idle]);
    assert!(units(&mock, APT).await.contains(&"postgresql.service".into()));
    install(&mock, APT, embedded("postgresql"), true).await.unwrap();
    view(&mock, APT).await.1.unwrap();
    assert!(list(&mock, APT).await[0].adopted);
}

#[tokio::test(start_paused = true)]
async fn a_run_is_held_released_and_cancelled() {
    let backup = PluginTask::Action { action: "backup".into() };
    for (step, task, open) in [
        (Step::Prepare, PluginTask::Install, true),
        (Step::Packages, PluginTask::Install, false),
        (Step::Install, PluginTask::Install, true),
        (Step::Services, PluginTask::Install, true),
        (Step::Update, PluginTask::Update, true),
        (Step::Switch, PluginTask::Update, false),
        (Step::StopServices, PluginTask::Uninstall, true),
        (Step::Uninstall, PluginTask::Uninstall, true),
        (Step::RemovePackages, PluginTask::Uninstall, false),
        (Step::Remove, PluginTask::Uninstall, false),
        (Step::Action, backup, true),
    ] {
        let (_app, mock) = mock().await;
        let (host, id, failed) = match task {
            PluginTask::Install => (APT, "redis", St::InstallFailed),
            PluginTask::Update => (DNF, "redis", St::UpdateFailed),
            PluginTask::Uninstall => (APT, "postgresql", St::UninstallFailed),
            PluginTask::Action { .. } => (APT, "demo", St::Installed),
        };
        if step == Step::Action {
            install(&mock, host, &with_backup(), true).await.unwrap();
            view(&mock, host).await.1.unwrap();
        }
        mock.hold_plugin_run(host, step);
        let run = if task == PluginTask::Uninstall {
            let request = uninstall(id, [true, true, false, false]);
            ask::<PluginStarted>(&mock, host, request).await.unwrap().run
        } else {
            mock.start_foreign_run(host, id, task)
        };
        tokio::time::advance(STEP * 20).await;
        let cancel = || ask::<()>(&mock, host, R::PluginCancel { run });
        assert_eq!(cancel().await, if open { Ok(()) } else { Err(ManageError::Busy) }, "{step:?}");
        assert_eq!(ask::<()>(&mock, host, R::PluginCancel { run: run + 1 }).await, Err(ManageError::NotFound));
        if open {
            assert_eq!(cancel().await, Err(ManageError::Busy), "a second time");
            let (state, failure) = ended(&view(&mock, host).await.0);
            assert_eq!(state, Some(failed));
            let failure = failure.unwrap();
            assert_eq!(failure.step, step);
            let kind = ScriptErrorKind::Cancelled;
            assert!(matches!(failure.cause, PluginCause::Script { kind: k, .. } if k == kind));
        } else {
            let (seen, released) = tokio::join!(view(&mock, host), async {
                tokio::time::sleep(STEP).await;
                mock.release_plugin_run(host)
            });
            assert!(released && !mock.release_plugin_run(host));
            assert_eq!((went(&seen.0).contains(&step), ended(&seen.0).1), (true, None));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_scripted_run_fails_and_is_retried() {
    let (_app, mock) = mock().await;
    let failure = PluginFailure {
        step: Step::Update,
        cause: PluginCause::Script {
            kind: ScriptErrorKind::Fail,
            message: "no".into(),
        },
    };
    mock.script_plugin_run(
        DNF,
        MockRun {
            output: vec![(Step::Packages, String::new()), (Step::Update, "half\n".into())],
            failure: Some(failure.clone()),
        },
    );
    install(&mock, DNF, embedded("redis"), true).await.unwrap();
    let (chunks, _) = view(&mock, DNF).await;
    assert_eq!(ended(&chunks), (Some(St::UpdateFailed), Some(failure.clone())));
    let p = list(&mock, DNF).await.remove(0);
    assert_eq!((p.failure, p.output.as_deref()), (Some(failure), Some("half\n")));
    assert!(p.current.is_some() && p.target.is_some());
    ask::<PluginRows>(&mock, DNF, query("redis", "settings")).await.unwrap();
    ask::<PluginStarted>(&mock, DNF, R::PluginRetry { id: "redis".into() }).await.unwrap();
    let (chunks, _) = view(&mock, DNF).await;
    assert!(matches!(chunks[0], PluginChunk::Started { retry: true, .. }));
    assert_eq!(went(&chunks), [Step::Update, Step::Switch]);
    let p = list(&mock, DNF).await.remove(0);
    assert_eq!((p.state, p.current.unwrap().sha256), (St::Installed, embedded("redis").sha256.clone()));
}

#[tokio::test(start_paused = true)]
async fn streams_replies_and_the_agent_can_be_lost() {
    let (_app, mock) = mock().await;
    mock.hold_plugin_run(DNF, Step::Update);
    mock.start_foreign_run(DNF, "redis", PluginTask::Update);
    let lose = |how: fn(&MockBackend)| {
        let mock = &mock;
        async move {
            tokio::join!(view(mock, DNF), async {
                tokio::time::sleep(STEP * 4).await;
                how(mock);
            })
            .0
        }
    };
    let (chunks, end) = lose(|mock| mock.drop_plugin_views(DNF)).await;
    assert_eq!((went(&chunks).last(), end), (Some(&Step::Update), Err(ManageFault::Unavailable)));
    assert_eq!(list(&mock, DNF).await[0].state, St::Updating);
    let (again, end) = lose(|mock| mock.restart_agent(DNF)).await;
    assert_eq!((again, end), (chunks, Err(ManageFault::Unavailable)));
    assert_eq!(view(&mock, DNF).await.0, [PluginChunk::Idle]);
    let p = list(&mock, DNF).await.remove(0);
    assert_eq!((p.state, p.failure.unwrap().cause), (St::UpdateFailed, PluginCause::Interrupted));
    assert_eq!(p.output, None, "no step that ended said anything");

    mock.release_plugin_run(DNF);
    mock.lose_plugin_reply(DNF);
    let lost = mock.manage(DNF, Line(1), R::PluginRetry { id: "redis".into() }, None).await;
    assert_eq!(lost, Err(ManageFault::Unavailable));
    let (chunks, _) = view(&mock, DNF).await;
    assert!(matches!(chunks[0], PluginChunk::Started { retry: true, .. }));

    mock.edit_plugins(DNF, |list| {
        list[0].state = St::Uninstalling;
        list[0].step = Some(Step::Uninstall);
        list[0].uninstall = Some(UninstallOptions {
            stop_services: true,
            remove_packages: false,
            remove_data: false,
        });
    });
    assert_eq!(list(&mock, DNF).await[0].state, St::UninstallFailed, "no task works on it");
    mock.forget_plugin_requests(DNF);
    assert_eq!(mock.manage(DNF, Line(1), R::PluginList, None).await, Err(ManageFault::Invalid));
    assert_eq!(view(&mock, DNF).await.1, Err(ManageFault::Invalid));
}

#[tokio::test(start_paused = true)]
async fn a_plugin_answers_one_question_at_a_time() {
    let (_app, mock) = mock().await;
    let gate = mock.gate_after(method::MANAGE, 1);
    let (first, second) = tokio::join!(ask::<PluginRows>(&mock, APT, query("postgresql", "roles")), async {
        gate.entered().await;
        let second = ask::<PluginRows>(&mock, APT, query("postgresql", "databases")).await;
        let task = ask::<Value>(&mock, APT, uninstall("postgresql", [false; 4])).await;
        gate.release();
        (second, task.unwrap_err())
    });
    assert_eq!(first.unwrap().rows.len(), 4);
    assert_eq!(second, (Err(ManageError::Busy), ManageError::Busy));
    ask::<PluginRows>(&mock, APT, query("postgresql", "databases")).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn actions_change_what_the_queries_answer() {
    let (_app, mock) = mock().await;
    let names = |rows: PluginRows| rows.rows.iter().map(|row| row["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let done = PluginActionReply::Done;
    let new = |name: &str| action("postgresql", "create_role", json!({"name": name, "password": "long enough"}));
    assert_eq!(ask(&mock, APT, new("orders")).await, Ok(done));
    let refused = ask::<Value>(&mock, APT, new("billing")).await;
    assert_eq!(refused, Err(script(ScriptErrorKind::Fail, r#"role "billing" already exists"#.into())));
    assert_eq!(ask(&mock, APT, action("postgresql", "drop_role", json!({"row": "app"}))).await, Ok(done));
    let roles = ask::<PluginRows>(&mock, APT, query("postgresql", "roles")).await.unwrap();
    assert!(!format!("{roles:?}").contains("long enough"));
    assert_eq!(names(roles), ["billing", "postgres", "readonly", "orders"]);

    let access = json!({"bind": "127.0.0.1", "port": 6380, "password_required": true, "password": ""});
    assert_eq!(ask(&mock, DNF, action("redis", "access", access)).await, Ok(done));
    let settings = ask::<PluginRows>(&mock, DNF, query("redis", "settings")).await.unwrap().rows.remove(0);
    assert_eq!((&settings["port"], &settings["max_memory"]), (&json!(6380), &json!("2gb")));

    let answer = script(ScriptErrorKind::Timeout, "30 s".into());
    mock.plugin_rows(DNF, "redis", "status", Err(answer.clone()));
    assert_eq!(ask::<Value>(&mock, DNF, query("redis", "status")).await, Err(answer));
    let stop = R::ServiceAction {
        scope: Scope::System,
        unit: "valkey.service".into(),
        action: ServiceAction::Stop,
    };
    ask::<()>(&mock, DNF, stop).await.unwrap();
    let stopped = ask::<Value>(&mock, DNF, query("redis", "settings")).await.unwrap_err();
    assert!(format!("{stopped:?}").contains("valkey.service is inactive"));
    ask::<PluginRows>(&mock, DNF, query("redis", "logs")).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_long_action_leaves_the_plugin_as_it_is() {
    let (_app, mock) = mock().await;
    install(&mock, APT, &with_backup(), true).await.unwrap();
    view(&mock, APT).await.1.unwrap();
    let started = ask::<PluginActionReply>(&mock, APT, action("demo", "backup", json!({}))).await.unwrap();
    assert!(matches!(started, PluginActionReply::Started { .. }));
    assert_eq!(state(&list(&mock, APT).await)[0], ("demo", St::Installed, None));
    assert_eq!(ask::<Value>(&mock, APT, action("demo", "backup", json!({}))).await, Err(ManageError::Busy));
    let (chunks, _) = view(&mock, APT).await;
    assert_eq!((went(&chunks), ended(&chunks)), (vec![Step::Action], (Some(St::Installed), None)));
}

#[tokio::test(start_paused = true)]
async fn mock_records_no_argument_values() {
    let (_app, mock) = mock().await;
    mock.expect_secret("plugin_action.password", "hunter2-secret");
    let args = json!({"name": "orders", "password": "hunter2-secret"});
    ask::<Value>(&mock, APT, action("postgresql", "create_role", args)).await.unwrap();
    assert_eq!(mock.secret_matched("plugin_action.password"), Some(true));
    let calls = mock.calls();
    assert_eq!(
        *calls.last().unwrap(),
        format!("manage {APT} manage.plugin_action postgresql create_role name password")
    );
    assert!(!format!("{calls:?}").contains("hunter2") && !format!("{calls:?}").contains("orders"));
}

#[tokio::test(start_paused = true)]
async fn scenes_show_their_state() {
    use PluginScene as S;
    let (_app, mock) = mock().await;
    for (scene, host, id, expected, step) in [
        (S::Stopped, DNF, "redis", St::Installed, None),
        (S::Running, APT, "postgresql", St::Installing, Some(Step::Packages)),
        (S::Done, APT, "postgresql", St::Installed, None),
        (S::InstallFailed, PACMAN, "redis", St::InstallFailed, Some(Step::Packages)),
        (S::InstallFailed, APT, "postgresql", St::InstallFailed, Some(Step::Packages)),
        (S::UpdateFailed, DNF, "redis", St::UpdateFailed, Some(Step::Update)),
        (S::UninstallFailed, DNF, "redis", St::UninstallFailed, Some(Step::StopServices)),
        (S::Damaged, APT, "postgresql", St::Damaged, None),
        (S::Refused, DNF, "redis", St::Installed, None),
    ] {
        assert!(mock.set_plugin_scene(host, scene));
        tokio::time::advance(STEP * 20).await;
        let list = list(&mock, host).await;
        assert_eq!(state(&list), [(id, expected, step)], "{scene:?}");
        let failed = matches!(expected, St::InstallFailed | St::UpdateFailed | St::UninstallFailed);
        assert_eq!(list[0].output.is_some(), failed || expected == St::Damaged, "{scene:?}");
        assert_eq!(list[0].failure.is_some(), failed, "{scene:?}");
        let running = matches!(scene, S::Running | S::RunningScript);
        assert_eq!(mock.release_plugin_run(host), running, "{scene:?}");
        if running || scene == S::Done {
            assert_eq!(ended(&view(&mock, host).await.0), (Some(St::Installed), None));
        } else {
            assert_eq!(view(&mock, host).await.0, [PluginChunk::Idle]);
        }
    }
    mock.set_plugin_scene(APT, S::RunningScript);
    let both = list(&mock, APT).await;
    assert_eq!(
        state(&both),
        [("node-exporter", St::Installing, Some(Step::Install)), ("postgresql", St::Installed, None)]
    );
    let m = manifest(subject(&both[0])).unwrap();
    assert_eq!((m.author.as_str(), subject(&both[0]).unwrap().source), ("example-ops", PluginSource::File));
    assert!(m.validate().is_empty() && mock.release_plugin_run(APT));
    assert_eq!(ended(&view(&mock, APT).await.0), (Some(St::Installed), None));
    mock.set_plugin_scene(DNF, S::Stopped);
    let redis = embedded("redis");
    let version = |p: &InstalledPlugin| p.current.as_ref().unwrap().version.clone();
    assert!(newer(&redis.package.manifest.version, &version(&list(&mock, DNF).await[0])));
    mock.set_plugin_scene(DNF, S::Refused);
    let before = list(&mock, DNF).await.remove(0);
    assert_eq!(install(&mock, DNF, redis, true).await, Err(refused(St::UninstallFailed)));
    let p = list(&mock, DNF).await.remove(0);
    assert_eq!((p.state, p.current, p.added), (St::UninstallFailed, before.current, before.added));
    mock.set_plugin_scene(DNF, S::NoDocker);
    assert!(list(&mock, DNF).await.is_empty());
    let reason = PluginUnsupported::Docker;
    assert_eq!(install(&mock, DNF, redis, true).await, Err(fault(PluginFault::Unsupported { reason })));
    mock.set_plugin_scene(APT, S::Many);
    let many = list(&mock, APT).await;
    assert_eq!(many.len(), 11);
    assert!(many.iter().all(|p| manifest(subject(p)).unwrap().validate().is_empty()));
    assert_eq!(many.iter().filter(|p| p.state == St::Installed).count(), 10);
    assert_eq!(many[10].state, St::InstallFailed);
    mock.set_plugin_scene(APT, S::Damaged);
    ask::<PluginStarted>(&mock, APT, uninstall("postgresql", [false, false, false, true]))
        .await
        .unwrap();
    let (chunks, _) = view(&mock, APT).await;
    assert_eq!((went(&chunks), ended(&chunks)), (vec![Step::Remove], (None, None)));
    mock.set_plugin_scene(APT, S::None);
    assert!(list(&mock, APT).await.is_empty());
    let services: Vec<Service> = ask(&mock, APT, R::ServiceList { scope: Scope::System }).await.unwrap();
    assert!(services.iter().all(|s| !s.unit.starts_with("postgresql")));
    assert!(!mock.set_plugin_scene(SHOWCASE_HOSTS[5], S::Done), "no package manager");
}

#[cfg(feature = "mock")]
#[tokio::test(start_paused = true)]
async fn an_app_sets_and_releases_a_scene() {
    let (app, mock) = mock().await;
    let _ = app.mock.set(mock.clone());
    assert!(app.mock_plugins(APT.to_string(), PluginScene::Running));
    assert_eq!(mock.plugins(APT)[0].step, Some(Step::Packages));
    assert!(app.mock_plugin_release(APT.to_string()) && !app.mock_plugin_release(APT.to_string()));
    assert!(!app.mock_plugins(Uuid::nil().to_string(), PluginScene::None));
}
