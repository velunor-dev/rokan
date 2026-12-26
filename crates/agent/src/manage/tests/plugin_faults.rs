//! What a plugin task leaves behind when a save fails, a cancel comes at a bad moment or the agent stops or is upgraded
//! meanwhile. On top of the fake host of `plugin_tasks`: `state.fail-write` beside a plugin's `state.json` keeps it from
//! being replaced, `state.fail-sync` lets it be replaced and then fails, `state.hold` marks `state.holding` and waits
//! once it is replaced (`files.rs`); `commit.hold` in the data directory waits before a long action is over.
use super::plugin_tasks::*;
use super::*;
use rokan_collect::plugins::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::atomic::Ordering;
use std::sync::mpsc;

fn data(f: &Fixture, name: &str) -> String {
    f.server.manager.plugins.data.join(name).to_str().unwrap().to_owned()
}

fn remove(f: &Fixture, name: &str) {
    fs::remove_file(f.dir.path().join(name)).unwrap();
}

fn cancelled() -> PluginCause {
    script(ScriptErrorKind::Cancelled, "cancelled")
}

fn backup(f: &Fixture) -> Result<(), ManageError> {
    let body = json!({ "id": "demo", "action": "backup", "args": { "password": "x" } }).to_string();
    match ManageReply::<Value>::decode(&f.ask("manage.plugin_action", &body)).unwrap() {
        ManageReply::Data { .. } => Ok(()),
        ManageReply::Error(e) => Err(e),
    }
}

fn ready() -> Fixture {
    let f = host();
    install(&f, &archive("demo", "1.0.0")).unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    f
}

fn stopping(f: &Fixture) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f.server.manager.limits.stopping.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn releases(f: &Fixture) -> usize {
    f.server.manager.plugins.root.join("demo").read_dir().unwrap().count()
}

#[test]
fn a_request_whose_state_cannot_be_saved_changes_nothing() {
    type Request = fn(&Fixture) -> Result<(), ManageError>;
    let requests: [(&str, Request); 4] = [
        ("retry", |f| retry(f, "demo")),
        ("uninstall", |f| uninstall(f, "demo", [true, true, true, false])),
        ("force", |f| uninstall(f, "demo", [false, false, true, true])),
        ("update", |f| install(f, &archive("demo", "1.2.0"))),
    ];
    for (what, request) in requests {
        for fault in ["fail-write", "fail-sync"] {
            let f = ready();
            file(&f, "js-fail-update", "no");
            install(&f, &archive("demo", "1.1.0")).unwrap();
            done(&f);
            let state = fs::read(data(&f, "demo/state.json")).unwrap();
            let (ran, fault_file) = (calls(&f), data(&f, &format!("demo/state.{fault}")));
            file(&f, &fault_file, "");
            assert!(matches!(request(&f), Err(ManageError::Failed { .. })), "{what} {fault}");
            assert_eq!(fs::read(data(&f, "demo/state.json")).unwrap(), state, "{what} {fault}");
            assert_eq!(calls(&f), ran, "{what} {fault}");
            assert!(!f.server.manager.plugins.job.running(), "{what} {fault}");
            if fault == "fail-write" {
                assert_eq!(releases(&f), 2, "{what}");
            }
            remove(&f, &fault_file);
            remove(&f, "js-fail-update");
            request(&f).unwrap();
            assert!(matches!(done(&f), PluginChunk::Done { failure: None, .. }), "{what} {fault}");
        }
    }
}

#[test]
fn a_failure_that_cannot_be_stored_is_told_and_does_not_block_the_plugin() {
    type Request = fn(&Fixture) -> Result<(), ManageError>;
    let requests: [(&str, Request); 3] = [
        ("retry", |f| retry(f, "demo")),
        ("install", |f| install(f, &archive("demo", "1.1.0"))),
        ("uninstall", |f| uninstall(f, "demo", [false, false, false, false])),
    ];
    for (what, request) in requests {
        for (fault, stored) in [("fail-write", PluginState::Installing), ("fail-sync", PluginState::InstallFailed)] {
            let f = host();
            hang(&f, "prepare");
            file(&f, "js-fail-prepare", "it broke");
            install(&f, &archive("demo", "1.0.0")).unwrap();
            until(&f, "js-hanging-prepare");
            let fault_file = data(&f, &format!("demo/state.{fault}"));
            file(&f, &fault_file, "");
            remove(&f, "js-hang-prepare");
            let PluginChunk::Done {
                state,
                failure:
                    Some(PluginFailure {
                        step: PluginStep::Prepare,
                        cause: PluginCause::System { message },
                    }),
                ..
            } = done(&f)
            else {
                panic!("{what} {fault}")
            };
            assert_eq!(state, Some(stored), "{what}: what is on disk is told");
            let before = fs::read(data(&f, "demo/state.json")).unwrap();
            let plugin = &listed(&f)[0];
            assert_eq!(
                (plugin.state, plugin.step),
                (PluginState::InstallFailed, Some(PluginStep::Prepare)),
                "{what} {fault}"
            );
            assert_eq!(
                plugin.failure.as_ref().unwrap().cause == PluginCause::Interrupted,
                fault == "fail-write",
                "{what}: nobody works on it"
            );
            assert!(plugin.output.is_some(), "{what} {fault}");
            assert_eq!(fs::read(data(&f, "demo/state.json")).unwrap(), before, "listing writes nothing");
            assert!(message.contains("could not be stored") && message.ends_with("it broke"), "{message}");
            remove(&f, &fault_file);
            remove(&f, "js-fail-prepare");
            request(&f).unwrap();
            assert!(matches!(done(&f), PluginChunk::Done { failure: None, .. }), "{what} {fault}");
        }
    }
}

#[test]
fn agent_stop_during_admission_puts_the_registration_back() {
    let f = ready();
    let (state, ran) = (fs::read(data(&f, "demo/state.json")).unwrap(), calls(&f));
    file(&f, &data(&f, "demo/state.hold"), "");
    let bytes = archive("demo", "1.1.0");
    let upload = f.dir.path().join("upload.tar.gz");
    fs::write(&upload, &bytes).unwrap();
    let body = json!({ "path": upload, "expected_sha256":listed(&f)[0].current.as_ref().unwrap().sha256, "sha256": hex::encode(Sha256::digest(&bytes)), "source": "file", "scripts_ok": true });
    let _client = f.stream("manage.plugin_install", &body.to_string());
    until(&f, &data(&f, "demo/state.holding"));
    std::thread::scope(|s| {
        let stop = s.spawn(|| f.server.shutdown());
        stopping(&f);
        assert_eq!(listed(&f)[0].state, PluginState::Updating, "saved, not published yet");
        remove(&f, &data(&f, "demo/state.hold"));
        stop.join().unwrap();
    });
    assert_eq!(fs::read(data(&f, "demo/state.json")).unwrap(), state);
    assert_eq!((calls(&f), releases(&f)), (ran, 1));
}

#[test]
fn every_way_to_stop_waits_for_the_package_manager() {
    let f = host();
    file(&f, "wait", "");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    until(&f, "installing");
    let (ended, order) = mpsc::channel();
    let (client, agent) = UnixStream::pair().unwrap();
    crate::serve::admit(&f.server, agent);
    (&client).write_all(b"agent.stop 0\n").unwrap();
    stopping(&f);
    std::thread::scope(|s| {
        for signal in [false, true, true] {
            let (f, client, ended) = (&f, &client, ended.clone());
            s.spawn(move || {
                if signal {
                    f.server.shutdown();
                } else {
                    let _ = (&mut &*client).read_to_string(&mut String::new());
                }
                ended.send(f.dir.path().join("wait").exists()).unwrap();
            });
        }
        let early = order.recv_timeout(Duration::from_millis(500));
        remove(&f, "wait");
        assert!(early.is_err(), "nobody returns while it installs");
        assert_eq!(order.iter().take(3).collect::<Vec<_>>(), [false; 3]);
    });
    assert_eq!(listed(&f)[0].added, ["redis-server", "redis-tools"]);
}

#[test]
fn a_cancel_in_the_service_step_ends_the_install_there() {
    for (unit, enabled) in [("a.service", 1), ("b.service", 2)] {
        let f = host();
        file(&f, &format!("hold-enable-{unit}"), "");
        install(&f, &archive("demo", "1.0.0")).unwrap();
        until(&f, &format!("enabling-{unit}"));
        cancel(&f).unwrap();
        remove(&f, &format!("hold-enable-{unit}"));
        assert_eq!(done(&f), failed(PluginState::InstallFailed, PluginStep::Services, cancelled()), "{unit}");
        assert_eq!(args(&f).matches("systemctl enable").count(), enabled, "{unit}");
        assert!(listed(&f)[0].current.is_none(), "{unit}: not installed after an accepted cancel");
    }
}

#[test]
fn a_task_that_commits_refuses_a_cancel() {
    let f = host();
    file(&f, "hold-enable-a.service", "");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    until(&f, "enabling-a.service");
    let commits = |f: &Fixture, release: &str, result: PluginChunk| {
        let _ = fs::remove_file(data(f, "demo/state.holding"));
        file(f, &data(f, "demo/state.hold"), "");
        remove(f, release);
        until(f, &data(f, "demo/state.holding"));
        assert_eq!(cancel(f), Err(ManageError::Busy), "{result:?}");
        remove(f, &data(f, "demo/state.hold"));
        assert_eq!(done(f), result);
    };
    commits(&f, "hold-enable-a.service", installed(PluginTask::Install));
    hang(&f, "update");
    install(&f, &archive("demo", "1.1.0")).unwrap();
    until(&f, "js-hanging-update");
    commits(&f, "js-hang-update", installed(PluginTask::Update));
    hang(&f, "uninstall");
    uninstall(&f, "demo", [false, false, false, false]).unwrap();
    until(&f, "js-hanging-uninstall");
    commits(&f, "js-hang-uninstall", removed());
    assert!(!audit(&f).iter().any(|line| line.starts_with("cancel")), "a refused cancel is not recorded");
}

#[test]
fn a_long_action_cancelled_at_its_end_does_not_succeed() {
    let f = ready();
    file(&f, &data(&f, "commit.hold"), "");
    backup(&f).unwrap();
    until(&f, &data(&f, "commit.holding"));
    cancel(&f).unwrap();
    remove(&f, &data(&f, "commit.hold"));
    assert!(matches!(done(&f), PluginChunk::Done { failure: Some(PluginFailure { cause, .. }), .. } if cause == cancelled()));
    assert!(audit(&f).ends_with(&["cancel backup ok".into(), "action backup cancelled".into()]));
}

#[test]
fn an_upgrade_and_a_plugin_task_never_overlap() {
    let f = ready();
    let upload = f.dir.path().join("next");
    let d = f.dir.path().display();
    let text = format!("#!/bin/sh\n: > '{d}/checking'\nwhile [ -e '{d}/hold-check' ]; do /bin/sleep 0.03; done\necho 0.0.1\n");
    fs::write(&upload, &text).unwrap();
    fs::create_dir_all(f.dir.path().join("bin")).unwrap();
    let body = json!({ "sha256": hex::encode(Sha256::digest(&text)), "path": upload }).to_string();
    file(&f, "hold-check", "");
    let mut upgrade = f.stream("agent.upgrade", &body);
    until(&f, "checking");
    assert_eq!(backup(&f), Err(ManageError::Busy));
    assert_eq!(install(&f, &archive("demo", "1.1.0")), Err(ManageError::Busy));
    remove(&f, "hold-check");
    let mut header = String::new();
    upgrade.read_line(&mut header).unwrap();
    assert_eq!(header, "error older\n");
    backup(&f).unwrap();
    assert!(matches!(done(&f), PluginChunk::Done { failure: None, .. }));

    file(&f, &data(&f, "demo/state.hold"), "");
    std::thread::scope(|s| {
        let admitted = s.spawn(|| uninstall(&f, "demo", [false, false, false, false]));
        until(&f, &data(&f, "demo/state.holding"));
        let mut header = String::new();
        f.stream("agent.upgrade", &body).read_line(&mut header).unwrap();
        remove(&f, &data(&f, "demo/state.hold"));
        assert_eq!(header, "error busy\n", "answered while the uninstall is being admitted");
        admitted.join().unwrap().unwrap();
    });
    assert_eq!(done(&f), removed());
}

#[test]
fn a_new_task_drops_the_output_of_the_last() {
    let f = ready();
    assert!(fs::exists(data(&f, "demo/output")).unwrap());
    hang(&f, "prepare");
    install(&f, &archive("demo", "1.1.0")).unwrap();
    until(&f, "js-hanging-prepare");
    assert!(
        !fs::exists(data(&f, "demo/output")).unwrap(),
        "an interrupted first step does not show old output"
    );
    remove(&f, "js-hang-prepare");
    assert_eq!(done(&f), installed(PluginTask::Update));
}

#[test]
fn switch_checks_the_target_again_and_each_step_that_ran_is_audited() {
    let f = host();
    let (old, new) = (without_scripts("demo", "1.0.0"), archive("demo", "1.1.0"));
    install(&f, &old).unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    assert_eq!(audit(&f), ["install packages ok", "install services ok"], "no script ran");
    hang(&f, "update");
    install(&f, &new).unwrap();
    until(&f, "js-hanging-update");
    fs::set_permissions(release(&f, "1.1.0", &new), fs::Permissions::from_mode(0o775)).unwrap();
    remove(&f, "js-hang-update");
    assert!(matches!(
        done(&f),
        PluginChunk::Done {
            state: Some(PluginState::Damaged),
            failure: Some(PluginFailure { step: PluginStep::Switch, .. }),
            ..
        }
    ));
    assert!(release(&f, "1.0.0", &old).is_dir(), "nothing is deleted");
    fs::set_permissions(release(&f, "1.1.0", &new), fs::Permissions::from_mode(0o755)).unwrap();
    let plugin = &listed(&f)[0];
    assert_eq!(
        (plugin.state, plugin.current.as_ref().unwrap().version.as_str()),
        (PluginState::UpdateFailed, "1.0.0")
    );
    retry(&f, "demo").unwrap();
    let chunks = result(&f);
    assert_eq!(steps(&chunks), [PluginStep::Switch]);
    assert_eq!(chunks.last(), Some(&installed(PluginTask::Update)));
    assert!(audit(&f).ends_with(&["update update ok".into(), "update switch fail".into(), "retry switch ok".into()]));
}

#[test]
fn a_stop_starts_no_further_package_change() {
    let stopped_at = |f: &Fixture, wait: &str, mark: &str| {
        until(f, mark);
        let stopping = &f.server.manager.limits.stopping;
        stopping.store(true, Ordering::Release);
        remove(f, wait);
        let deadline = Instant::now() + Duration::from_secs(10);
        while f.server.manager.plugins.job.running() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        stopping.store(false, Ordering::Release);
    };
    let f = host();
    file(&f, "wait-update", "");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    stopped_at(&f, "wait-update", "updating");
    assert_eq!(done(&f), failed(PluginState::InstallFailed, PluginStep::Packages, cancelled()));
    assert!(!args(&f).contains("apt-get install"), "{}", args(&f));
    retry(&f, "demo").unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    assert_eq!(listed(&f)[0].added, ["redis-server", "redis-tools"]);

    file(&f, "wait-check", "");
    uninstall(&f, "demo", [false, true, false, false]).unwrap();
    stopped_at(&f, "wait-check", "checking");
    assert_eq!(done(&f), failed(PluginState::UninstallFailed, PluginStep::RemovePackages, cancelled()));
    assert!(!args(&f).contains("dpkg --remove"), "{}", args(&f));
    retry(&f, "demo").unwrap();
    assert_eq!(done(&f), removed());
}

#[test]
fn a_failure_that_is_being_recorded_refuses_a_cancel() {
    let f = host();
    hang(&f, "prepare");
    file(&f, "js-fail-prepare", "it broke");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    until(&f, "js-hanging-prepare");
    let _ = fs::remove_file(data(&f, "demo/state.holding"));
    file(&f, &data(&f, "demo/state.hold"), "");
    remove(&f, "js-hang-prepare");
    until(&f, &data(&f, "demo/state.holding"));
    let answer = cancel(&f);
    remove(&f, &data(&f, "demo/state.hold"));
    assert_eq!(answer, Err(ManageError::Busy));
    let cause = script(ScriptErrorKind::Fail, "it broke");
    assert_eq!(done(&f), failed(PluginState::InstallFailed, PluginStep::Prepare, cause));
    assert_eq!(audit(&f), ["install prepare fail"]);
}

#[test]
fn only_the_plugin_a_task_works_on_is_listed_as_in_progress() {
    let f = ready();
    hang(&f, "prepare");
    file(&f, "js-fail-prepare", "it broke");
    install(&f, &archive("demo", "1.1.0")).unwrap();
    until(&f, "js-hanging-prepare");
    file(&f, &data(&f, "demo/state.fail-write"), "");
    remove(&f, "js-hang-prepare");
    let PluginChunk::Done { state, .. } = done(&f) else { panic!() };
    assert_eq!(state, Some(PluginState::Updating), "the failure could not be stored");

    let interrupted = |when: &str| {
        let list = listed(&f);
        let demo = &list[0];
        let cause = demo.failure.as_ref().map(|failure| &failure.cause);
        assert_eq!((demo.state, cause), (PluginState::UpdateFailed, Some(&PluginCause::Interrupted)), "{when}");
        list
    };
    hang(&f, "actions.backup");
    backup(&f).unwrap();
    until(&f, "js-hanging-actions.backup");
    interrupted("while its long action runs");
    remove(&f, "js-hang-actions.backup");
    done(&f);
    hang(&f, "prepare");
    install(&f, &archive("other", "1.0.0")).unwrap();
    until(&f, "js-hanging-prepare");
    let list = interrupted("while another plugin is installed");
    assert_eq!(list[1].state, PluginState::Installing);
    remove(&f, "js-hang-prepare");
    done(&f);
}
