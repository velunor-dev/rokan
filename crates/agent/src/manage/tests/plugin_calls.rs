//! Plugin queries and actions through the management requests, against the fake engine and host of `plugin_tasks`;
//! `js-answer-<function>` there holds a function's result. The result rules themselves are pinned by the contract
//! cases; these tests pin dispatch, state, locking, audit and the reply limit.
use super::plugin_tasks::*;
use super::*;
use crate::manage::plugin::task::cut;
use rokan_collect::REPLY_LIMIT;
use rokan_collect::plugins::*;
use serde_json::{Value, json};

const SECRET: &str = "hunter2-secret";

fn query(f: &Fixture, id: &str, query: &str) -> Result<PluginRows, ManageError> {
    let body = f.ask("manage.plugin_query", &json!({ "id": id, "query": query }).to_string());
    assert!(body.len() <= REPLY_LIMIT);
    match ManageReply::<PluginRows>::decode(&body).unwrap() {
        ManageReply::Data { data, .. } => Ok(data),
        ManageReply::Error(e) => Err(e),
    }
}

fn action(f: &Fixture, id: &str, action: &str, args: Value) -> Result<PluginActionReply, ManageError> {
    let body = f.ask("manage.plugin_action", &json!({ "id": id, "action": action, "args": args }).to_string());
    assert!(!String::from_utf8_lossy(&body).contains(SECRET), "a reply never carries the arguments");
    match ManageReply::<PluginActionReply>::decode(&body).unwrap() {
        ManageReply::Data {
            data: PluginActionReply::Started { .. },
            ..
        } => Ok(PluginActionReply::Started { run: 0 }),
        ManageReply::Data { data, .. } => Ok(data),
        ManageReply::Error(e) => Err(e),
    }
}

fn password() -> Value {
    json!({ "password": SECRET })
}

fn ready(f: &Fixture, id: &str) {
    install(f, &archive(id, "1.0.0")).unwrap();
    assert!(matches!(
        done(f),
        PluginChunk::Done {
            state: Some(PluginState::Installed),
            ..
        }
    ));
}

fn state(state: PluginState) -> ManageError {
    ManageError::Plugin {
        fault: PluginFault::State { state: Some(state) },
    }
}

fn answer(f: &Fixture, function: &str, rows: &Value) {
    file(f, &format!("js-answer-{function}"), &rows.to_string());
}

fn size(rows: &PluginRows) -> usize {
    serde_json::to_vec(&ManageReply::Data { data: rows, truncated: false }).unwrap().len()
}

#[test]
fn a_cut_keeps_as_many_rows_as_fit() {
    for truncated in [false, true] {
        let all = PluginRows {
            rows: (0..12)
                .map(|i| {
                    if i % 3 == 0 {
                        Default::default()
                    } else {
                        json!({ "name": "x".repeat(i) }).as_object().unwrap().clone()
                    }
                })
                .collect(),
            truncated,
            invalid: vec![0, 3, 9, 10, 11],
        };
        let first = |n: usize| PluginRows {
            rows: all.rows[..n].to_vec(),
            truncated: truncated || n < all.rows.len(),
            invalid: all.invalid.iter().copied().filter(|&i| i < n).collect(),
        };
        for limit in size(&first(0))..=size(&all) {
            let mut rows = all.clone();
            cut(&mut rows, limit);
            let n = rows.rows.len();
            assert_eq!(rows, first(n), "{limit}");
            assert!(size(&rows) <= limit, "{limit}: {n} rows do not fit");
            assert!(n == all.rows.len() || size(&first(n + 1)) > limit, "{limit}: one more than {n} fits");
        }
    }
}

#[test]
fn a_release_without_a_confirmed_script_runs_none() {
    let f = host();
    let bytes = without_scripts("demo", "1.0.0");
    install(&f, &bytes).unwrap();
    assert!(matches!(done(&f), PluginChunk::Done { failure: None, .. }));
    fs::write(release(&f, "1.0.0", &bytes).join("server.js"), "planted").unwrap();
    let missing = |function: &str| PluginCause::Script {
        kind: ScriptErrorKind::Script,
        message: format!("server.js does not export {function}"),
    };
    let refused = |function: &str| {
        let PluginCause::Script { kind, message } = missing(function) else { panic!() };
        ManageError::Plugin {
            fault: PluginFault::Script { kind, message },
        }
    };
    assert_eq!(query(&f, "demo", "units"), Err(refused("queries.units")));
    assert_eq!(action(&f, "demo", "flush", password()), Err(refused("actions.flush")));
    assert_eq!(action(&f, "demo", "backup", password()), Ok(PluginActionReply::Started { run: 0 }));
    assert!(matches!(done(&f), PluginChunk::Done { failure: Some(PluginFailure { cause, .. }), .. } if cause == missing("actions.backup")));
    uninstall(&f, "demo", [false, false, false, false]).unwrap();
    assert!(matches!(done(&f), PluginChunk::Done { failure: None, .. }));
    assert!(calls(&f).is_empty());
}

#[test]
fn queries_and_actions_look_at_a_plugin_only_once_they_hold_it() {
    let f = host();
    ready(&f, "demo");
    let path = f.server.manager.plugins.data.join("demo/state.json");
    let healthy = fs::read_to_string(&path).unwrap();
    fs::write(&path, "{").unwrap();
    let held = f.server.manager.plugins.hold("demo").unwrap();
    for name in ["flush", "backup", "nope"] {
        assert_eq!(action(&f, "demo", name, password()), Err(ManageError::Busy), "{name}");
    }
    assert_eq!(query(&f, "demo", "units"), Err(ManageError::Busy));
    drop(held);
    assert_eq!(query(&f, "demo", "units"), Err(state(PluginState::Damaged)));

    let current: Value = serde_json::from_str(&healthy).unwrap();
    let mut stuck = current.clone();
    (stuck["state"], stuck["step"], stuck["target"], stuck["current"]) = (json!("installing"), json!("prepare"), current["current"].clone(), Value::Null);
    fs::write(&path, stuck.to_string()).unwrap();
    let held = f.server.manager.plugins.hold("demo").unwrap();
    let shown = &listed(&f)[0];
    let cause = &shown.failure.as_ref().unwrap().cause;
    assert_eq!(
        (shown.state, cause),
        (PluginState::InstallFailed, &PluginCause::Interrupted),
        "held, but by no task"
    );
    drop(held);
    assert_eq!(query(&f, "demo", "units"), Err(state(PluginState::InstallFailed)), "no task runs: interrupted");
    assert_eq!(listed(&f)[0].failure.as_ref().unwrap().cause, PluginCause::Interrupted);
}

#[test]
fn query_reply_is_cut_to_the_reply_limit() {
    let f = host();
    ready(&f, "demo");
    let rows: Vec<Value> = (0..1000)
        .map(|i| {
            let name = if i == 3 || i == 990 { "Bad!".to_string() } else { format!("r{i}") };
            json!({ "name": name, "a": "x".repeat(1000), "b": "y".repeat(1000) })
        })
        .collect();
    answer(&f, "queries.big", &Value::Array(rows));
    let rows = query(&f, "demo", "big").unwrap();
    assert!((500..1000).contains(&rows.rows.len()), "{}", rows.rows.len());
    assert!(rows.truncated);
    assert_eq!(rows.invalid, [3]);
    assert!(rows.invalid.iter().all(|&i| i < rows.rows.len()));
    assert_eq!(rows.rows[0]["a"], "x".repeat(1000), "rows are dropped whole, from the end");
    let kept = size(&rows);
    assert!(
        kept <= REPLY_LIMIT && kept + serde_json::to_vec(&rows.rows[0]).unwrap().len() + 1 > REPLY_LIMIT,
        "{kept}"
    );

    answer(&f, "queries.big", &json!([{ "name": "r1", "a": "x" }, { "name": "r1" }]));
    assert_eq!(
        query(&f, "demo", "big").unwrap(),
        PluginRows {
            rows: vec![
                json!({ "name": "r1", "a": "x" }).as_object().unwrap().clone(),
                json!({ "name": "r1" }).as_object().unwrap().clone()
            ],
            truncated: false,
            invalid: vec![0, 1],
        }
    );
    answer(&f, "queries.big", &json!({ "not": "rows" }));
    assert!(matches!(
        query(&f, "demo", "big"),
        Err(ManageError::Plugin {
            fault: PluginFault::Script {
                kind: ScriptErrorKind::Script,
                ..
            }
        })
    ));
    assert!(matches!(
        query(&f, "demo", "nope"),
        Err(ManageError::Plugin {
            fault: PluginFault::Script {
                kind: ScriptErrorKind::Args,
                ..
            }
        })
    ));
    file(&f, "js-fail-queries.units", &"z".repeat(3000));
    let Err(ManageError::Plugin {
        fault: PluginFault::Script { kind, message },
    }) = query(&f, "demo", "units")
    else {
        panic!()
    };
    assert_eq!(kind, ScriptErrorKind::Fail);
    assert!(message.len() <= 2048 && message.ends_with('…'));
    assert_eq!(audit(&f).iter().filter(|line| line.starts_with("query")).count(), 0, "queries are not audited");
    assert_eq!(audit(&f).len(), 4, "the install's four steps only");
}

#[test]
fn queries_and_actions_need_an_installed_release() {
    let f = host();
    answer(&f, "queries.units", &json!([]));
    let refused = |f: &Fixture, expected: ManageError| {
        let before = calls(f).len();
        assert_eq!(query(f, "demo", "units"), Err(expected.clone()));
        assert_eq!(action(f, "demo", "flush", password()), Err(expected.clone()));
        assert_eq!(calls(f).len(), before, "nothing runs");
    };
    refused(&f, ManageError::NotFound);
    assert_eq!(query(&f, "../demo", "units"), Err(ManageError::Invalid));
    assert_eq!(action(&f, "Demo", "flush", password()), Err(ManageError::Invalid));

    hang(&f, "prepare");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    until(&f, "js-hanging-prepare");
    refused(&f, ManageError::Busy);
    fs::write(f.dir.path().join("js-fail-prepare"), "no").unwrap();
    fs::remove_file(f.dir.path().join("js-hang-prepare")).unwrap();
    done(&f);
    refused(&f, state(PluginState::InstallFailed));
    assert_eq!(action(&f, "demo", "backup", password()), Err(state(PluginState::InstallFailed)));
    fs::remove_file(f.dir.path().join("js-fail-prepare")).unwrap();
    assert_eq!(reply(&f.ask("manage.plugin_retry", r#"{"id":"demo"}"#)), Ok(()));
    done(&f);

    query(&f, "demo", "units").unwrap();
    hang(&f, "prepare");
    install(&f, &archive("demo", "1.1.0")).unwrap();
    until(&f, "js-hanging-prepare");
    refused(&f, ManageError::Busy);
    fs::write(f.dir.path().join("js-fail-prepare"), "no").unwrap();
    fs::remove_file(f.dir.path().join("js-hang-prepare")).unwrap();
    done(&f);
    let ran = calls(&f).len();
    answer(&f, "queries.units", &json!([{ "name": "x.service" }]));
    assert_eq!(query(&f, "demo", "units").unwrap().rows.len(), 1, "update failed: the current release answers");
    assert_eq!(action(&f, "demo", "flush", password()), Ok(PluginActionReply::Done));
    assert_eq!(action(&f, "demo", "backup", password()), Ok(PluginActionReply::Started { run: 0 }));
    assert!(matches!(
        done(&f),
        PluginChunk::Done {
            state: Some(PluginState::UpdateFailed),
            failure: None,
            ..
        }
    ));
    let old = release(&f, "1.0.0", &archive("demo", "1.0.0"));
    let last: Vec<(String, String, String)> = fs::read_to_string(f.dir.path().join("calls"))
        .unwrap()
        .lines()
        .skip(ran)
        .map(|line| {
            let call: Value = serde_json::from_str(line).unwrap();
            let text = |v: &Value| v.as_str().unwrap().to_owned();
            (text(&call["function"]), text(&call["ctx"]["version"]), text(&call["dir"]))
        })
        .collect();
    let expected = ["queries.units", "actions.flush", "actions.backup"].map(|function| (function.into(), "1.0.0".into(), old.to_str().unwrap().into()));
    assert_eq!(last, expected);

    hang(&f, "uninstall");
    uninstall(&f, "demo", [false, false, false, false]).unwrap();
    until(&f, "js-hanging-uninstall");
    refused(&f, ManageError::Busy);
    fs::write(f.dir.path().join("js-fail-uninstall"), "no").unwrap();
    fs::remove_file(f.dir.path().join("js-hang-uninstall")).unwrap();
    done(&f);
    refused(&f, state(PluginState::UninstallFailed));

    fs::write(f.server.manager.plugins.data.join("demo/state.json"), "{").unwrap();
    refused(&f, state(PluginState::Damaged));
}

#[test]
fn same_plugin_is_busy_other_plugin_is_not() {
    let f = host();
    ready(&f, "demo");
    ready(&f, "other");
    answer(&f, "queries.units", &json!([]));
    hang(&f, "actions.flush");
    std::thread::scope(|s| {
        let running = s.spawn(|| action(&f, "demo", "flush", password()));
        until(&f, "js-hanging-actions.flush");
        assert_eq!(query(&f, "demo", "units"), Err(ManageError::Busy));
        assert_eq!(action(&f, "demo", "backup", password()), Err(ManageError::Busy));
        assert_eq!(uninstall(&f, "demo", [false, false, false, false]), Err(ManageError::Busy));
        query(&f, "other", "units").unwrap();
        assert_eq!(action(&f, "other", "backup", password()), Ok(PluginActionReply::Started { run: 0 }));
        assert!(matches!(done(&f), PluginChunk::Done { failure: None, .. }));
        fs::remove_file(f.dir.path().join("js-hang-actions.flush")).unwrap();
        assert_eq!(running.join().unwrap(), Ok(PluginActionReply::Done));
    });

    hang(&f, "actions.backup");
    assert_eq!(action(&f, "demo", "backup", password()), Ok(PluginActionReply::Started { run: 0 }));
    until(&f, "js-hanging-actions.backup");
    assert_eq!(query(&f, "demo", "units"), Err(ManageError::Busy));
    query(&f, "other", "units").unwrap();
    assert_eq!(action(&f, "other", "backup", password()), Err(ManageError::Busy), "one long task at a time");
    assert_eq!(install(&f, &archive("third", "1.0.0")), Err(ManageError::Busy));
    let directory = fs::File::open(&f.server.manager.directory).unwrap();
    assert!(!crate::flock(&directory).unwrap(), "a long action holds the data-directory flock");
    let mut header = String::new();
    f.stream("agent.upgrade", "{}").read_line(&mut header).unwrap();
    assert_eq!(header, "error busy\n");
    cancel(&f).unwrap();
    done(&f);
}

#[test]
fn long_action_runs_as_the_task_and_can_be_cancelled() {
    let f = host();
    ready(&f, "demo");
    let output = fs::read(f.server.manager.plugins.data.join("demo/output")).unwrap();
    hang(&f, "actions.backup");
    assert_eq!(action(&f, "demo", "backup", password()), Ok(PluginActionReply::Started { run: 0 }));
    until(&f, "js-hanging-actions.backup");
    assert!(matches!(
        &listed(&f)[0],
        InstalledPlugin {
            state: PluginState::Installed,
            step: None,
            ..
        }
    ));
    cancel(&f).unwrap();
    let task = PluginTask::Action { action: "backup".into() };
    let chunks = result(&f);
    assert_eq!(
        chunks[0],
        PluginChunk::Started {
            run: 0,
            id: "demo".into(),
            version: "1.0.0".into(),
            task: task.clone(),
            retry: false
        }
    );
    assert_eq!(chunks[1], PluginChunk::Step { step: PluginStep::Action });
    assert!(matches!(&chunks[2], PluginChunk::Output { text } if text.starts_with("started actions.backup\n")));
    assert_eq!(
        chunks.last(),
        Some(&PluginChunk::Done {
            run: 0,
            id: "demo".into(),
            task: task.clone(),
            state: Some(PluginState::Installed),
            failure: Some(PluginFailure {
                step: PluginStep::Action,
                cause: PluginCause::Script {
                    kind: ScriptErrorKind::Cancelled,
                    message: "cancelled".into()
                }
            })
        })
    );
    crate::exec::tests::assert_gone(&f.dir);
    let plugin = &listed(&f)[0];
    assert_eq!(
        (plugin.state, plugin.step, plugin.failure.clone()),
        (PluginState::Installed, None, None),
        "an action leaves the state"
    );
    assert_eq!(fs::read(f.server.manager.plugins.data.join("demo/output")).unwrap(), output);
    assert!(audit(&f).ends_with(&["cancel backup ok".into(), "action backup cancelled".into()]));

    fs::remove_file(f.dir.path().join("js-hang-actions.backup")).unwrap();
    assert_eq!(action(&f, "demo", "backup", password()), Ok(PluginActionReply::Started { run: 0 }));
    assert_eq!(
        done(&f),
        PluginChunk::Done {
            run: 0,
            id: "demo".into(),
            task,
            state: Some(PluginState::Installed),
            failure: None
        }
    );
    assert!(audit(&f).ends_with(&["action backup ok".into()]));

    file(&f, "js-fail-actions.backup", &"z".repeat(3000));
    assert_eq!(action(&f, "demo", "backup", password()), Ok(PluginActionReply::Started { run: 0 }));
    let PluginChunk::Done { failure: Some(failure), .. } = done(&f) else {
        panic!()
    };
    assert!(matches!(failure.cause, PluginCause::Script { message, .. } if message.len() <= 2048 && message.ends_with('…')));
}

#[test]
fn agent_stop_ends_any_script_through_the_stopping_flag_alone() {
    let f = host();
    let stopping = &f.server.manager.limits.stopping;
    let ended = |what: &str| {
        stopping.store(true, std::sync::atomic::Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(5);
        while f.server.manager.plugins.job.running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let ended = !f.server.manager.plugins.job.running();
        stopping.store(false, std::sync::atomic::Ordering::Release);
        if !ended {
            f.server.manager.plugins.job.finish(true);
        }
        assert!(ended, "{what}: a task the stop did not see in the job slot must still end");
        crate::exec::tests::assert_gone(&f.dir);
        let PluginChunk::Done { failure: Some(failure), .. } = done(&f) else {
            panic!()
        };
        assert!(
            matches!(
                failure.cause,
                PluginCause::Script {
                    kind: ScriptErrorKind::Cancelled,
                    ..
                }
            ),
            "{failure:?}"
        );
    };
    hang(&f, "prepare");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    until(&f, "js-hanging-prepare");
    ended("lifecycle");
    fs::remove_file(f.dir.path().join("js-hang-prepare")).unwrap();
    reply(&f.ask("manage.plugin_retry", r#"{"id":"demo"}"#)).unwrap();
    assert!(matches!(done(&f), PluginChunk::Done { failure: None, .. }));

    hang(&f, "actions.backup");
    assert_eq!(action(&f, "demo", "backup", password()), Ok(PluginActionReply::Started { run: 0 }));
    until(&f, "js-hanging-actions.backup");
    ended("long action");

    for (name, body, function) in [
        ("manage.plugin_query", json!({ "id": "demo", "query": "units" }), "queries.units"),
        (
            "manage.plugin_action",
            json!({ "id": "demo", "action": "flush", "args": password() }),
            "actions.flush",
        ),
    ] {
        hang(&f, function);
        let mut client = f.stream(name, &body.to_string());
        until(&f, &format!("js-hanging-{function}"));
        stopping.store(true, std::sync::atomic::Ordering::Release);
        f.server.manager.plugins.stop();
        crate::exec::tests::assert_gone(&f.dir);
        stopping.store(false, std::sync::atomic::Ordering::Release);
        assert!(
            matches!(
                reply(&frame(&mut client)),
                Err(ManageError::Plugin {
                    fault: PluginFault::Script {
                        kind: ScriptErrorKind::Cancelled,
                        ..
                    }
                })
            ),
            "{function}"
        );
    }
    assert!(audit(&f).ends_with(&["action flush cancelled".into()]));
}

#[test]
fn a_result_that_beats_the_script_limit_is_answered() {
    let mut f = host();
    let limit = Duration::from_secs(1);
    f.server_mut().manager.limits.timeout = limit;
    ready(&f, "demo");
    answer(&f, "queries.units", &json!([]));
    for (name, body, function) in [
        ("manage.plugin_query", json!({ "id": "demo", "query": "units" }), "queries.units"),
        (
            "manage.plugin_action",
            json!({ "id": "demo", "action": "flush", "args": password() }),
            "actions.flush",
        ),
    ] {
        hang(&f, function);
        let mut client = f.stream(name, &body.to_string());
        until(&f, &format!("js-hanging-{function}"));
        std::thread::sleep(limit);
        fs::remove_file(f.dir.path().join(format!("js-hang-{function}"))).unwrap();
        let body = frame(&mut client);
        assert!(
            matches!(ManageReply::<Value>::decode(&body), Ok(ManageReply::Data { .. })),
            "{function}: {}",
            String::from_utf8_lossy(&body)
        );
    }
}

#[test]
fn actions_are_audited_without_arguments() {
    let f = host();
    ready(&f, "demo");
    assert_eq!(action(&f, "demo", "flush", password()), Ok(PluginActionReply::Done));
    assert_eq!(action(&f, "demo", "backup", password()), Ok(PluginActionReply::Started { run: 0 }));
    let chunks = result(&f);
    assert!(!format!("{chunks:?}").contains(SECRET));
    for args in [
        json!({ "password": format!("{SECRET}\u{1}") }),
        json!({ "password": SECRET, "extra": SECRET }),
        json!({}),
    ] {
        assert!(matches!(
            action(&f, "demo", "flush", args),
            Err(ManageError::Plugin {
                fault: PluginFault::Script {
                    kind: ScriptErrorKind::Args,
                    ..
                }
            })
        ));
    }
    assert!(matches!(
        action(&f, "demo", "drop_all", password()),
        Err(ManageError::Plugin {
            fault: PluginFault::Script {
                kind: ScriptErrorKind::Args,
                ..
            }
        })
    ));
    let failure = |args: Value| {
        assert_eq!(action(&f, "demo", "backup", args), Ok(PluginActionReply::Started { run: 0 }));
        let chunks = result(&f);
        assert!(!format!("{chunks:?}").contains(SECRET));
        match chunks.last() {
            Some(PluginChunk::Done {
                failure: Some(PluginFailure {
                    cause: PluginCause::Script { kind, .. },
                    ..
                }),
                ..
            }) => *kind,
            _ => panic!("{chunks:?}"),
        }
    };
    assert_eq!(failure(json!({ "password": SECRET, "extra": SECRET })), ScriptErrorKind::Args);
    file(&f, "js-timeout-actions.backup", "");
    assert_eq!(failure(password()), ScriptErrorKind::Timeout);
    file(&f, "js-fail-actions.flush", "it broke");
    assert!(matches!(
        action(&f, "demo", "flush", password()),
        Err(ManageError::Plugin {
            fault: PluginFault::Script {
                kind: ScriptErrorKind::Fail,
                ..
            }
        })
    ));
    assert_eq!(
        audit(&f)[4..],
        [
            "action flush ok",
            "action backup ok",
            "action flush args",
            "action flush args",
            "action flush args",
            "action backup args",
            "action backup timeout",
            "action flush fail"
        ]
    );
    let log = fs::read_to_string(f.server.manager.plugins.data.join("audit.log")).unwrap();
    assert!(!log.contains(SECRET) && !log.contains("password"), "{log}");
    let sent = fs::read_to_string(f.dir.path().join("calls")).unwrap();
    assert_eq!(sent.matches(SECRET).count(), 4, "the script itself gets them");
}

#[test]
fn from_names_never_reach_systemctl_or_files_unchecked() {
    let f = host();
    let names = |names: &[&str]| Value::Array(names.iter().map(|name| json!({ "name": name })).collect());
    let hostile = ["-x.service", "../x.service", "/var/log/../etc/shadow", "/var/log/link", "x.service"];
    answer(&f, "queries.units", &names(&hostile));
    answer(&f, "queries.files", &names(&hostile));
    ready(&f, "demo");
    let systemctl = |f: &Fixture| args(f).lines().filter(|l| l.starts_with("systemctl")).map(Into::into).collect::<Vec<String>>();
    assert_eq!(systemctl(&f), ["systemctl enable --now a.service", "systemctl enable --now b.service"]);
    assert_eq!(query(&f, "demo", "units").unwrap().invalid, [0, 1, 2, 3]);
    assert_eq!(query(&f, "demo", "files").unwrap().invalid, [0, 1, 2]);
    for unit in ["-x.service", "../x.service"] {
        let body = json!({ "scope": "system", "unit": unit, "action": "restart" }).to_string();
        assert_eq!(reply(&f.ask("manage.service_action", &body)), Err(ManageError::Invalid), "{unit}");
    }
    fs::write(f.dir.path().join("outside"), "forbidden").unwrap();
    std::os::unix::fs::symlink(f.dir.path().join("outside"), f.logs.join("link")).unwrap();
    assert_eq!(reply(&f.ask("manage.log_read", r#"{"path":"link","length":10}"#)), Err(ManageError::Invalid));
    fs::remove_file(f.dir.path().join("args")).unwrap();
    uninstall(&f, "demo", [true, false, false, false]).unwrap();
    assert!(matches!(
        done(&f),
        PluginChunk::Done {
            state: None,
            failure: None,
            ..
        }
    ));
    assert_eq!(
        args(&f),
        concat!(
            "systemctl show -p LoadState --value a.service\n",
            "systemctl disable --now a.service\n",
            "systemctl show -p LoadState --value b.service\n",
            "systemctl disable --now b.service\n"
        )
    );
}

#[test]
fn short_action_secret_echo_is_hidden() {
    let f = host();
    ready(&f, "demo");
    file(&f, "js-fail-actions.flush", &format!("denied {SECRET}"));
    let err = action(&f, "demo", "flush", password()).unwrap_err();
    assert!(matches!(err,ManageError::Plugin{fault:PluginFault::Script{message,..}} if message=="denied •••"));
    assert!(!fs::read_to_string(f.server.manager.plugins.data.join("audit.log")).unwrap().contains(SECRET));
}

#[test]
fn long_action_secret_echo_is_hidden() {
    let f = host();
    ready(&f, "demo");
    file(
        &f,
        "js-log-actions.backup",
        &format!("echo {SECRET} {SECRET}{}{SECRET}", "x".repeat(1024 - 7 - 2 * SECRET.len() - 6)),
    );
    file(&f, "js-fail-actions.backup", &format!("denied {SECRET}"));
    action(&f, "demo", "backup", password()).unwrap();
    let chunks = result(&f);
    assert!(chunks.iter().any(|c| matches!(c,PluginChunk::Output{text} if text.contains("echo ••• •••"))));
    assert!(matches!(chunks.last(),Some(PluginChunk::Done{failure:Some(PluginFailure{cause:PluginCause::Script{message,..},..}),..}) if message=="denied •••"));
    assert!(!format!("{chunks:?}").contains("hunter2"));
    assert!(!fs::read_to_string(f.server.manager.plugins.data.join("audit.log")).unwrap().contains(SECRET));
}

fn paired_secrets() -> Fixture {
    let f = host();
    let mut spec: Value = serde_json::from_str(&manifest("demo", "1.0.0")).unwrap();
    for action in spec["actions"].as_array_mut().unwrap() {
        let fields = action["fields"].as_array_mut().unwrap();
        let mut other = fields[0].clone();
        other["id"] = json!("other");
        fields.push(other);
    }
    install(&f, &scripted_archive(&spec.to_string())).unwrap();
    done(&f);
    f
}

#[test]
fn action_secrets_cover_overlaps_including_the_cut() {
    let f = paired_secrets();
    let prefix = "x".repeat(1024 - 6);
    file(&f, "js-log-actions.backup", &format!("{prefix}abcdefg"));
    file(&f, "js-fail-actions.backup", "abcdefg abcdeabcde");
    action(&f, "demo", "backup", json!({"password":"abcde","other":"defg"})).unwrap();
    let chunks = result(&f);
    assert!(
        chunks
            .iter()
            .any(|c| matches!(c, PluginChunk::Output{text} if text.contains(&format!("{prefix}•••…"))))
    );
    assert!(matches!(chunks.last(),Some(PluginChunk::Done{failure:Some(PluginFailure{cause:PluginCause::Script{message,..},..}),..}) if message=="••• ••••••"));
}

#[test]
fn action_secrets_do_not_rescan_the_marker() {
    let f = paired_secrets();
    file(&f, "js-fail-actions.flush", "value •");
    let err = action(&f, "demo", "flush", json!({"password":"•","other":"•"})).unwrap_err();
    assert!(matches!(err, ManageError::Plugin{fault:PluginFault::Script{message,..}} if message=="value •••"));
}

#[test]
fn action_secrets_include_self_overlaps() {
    let f = host();
    ready(&f, "demo");
    file(&f, "js-fail-actions.flush", "abababa");
    let err = action(&f, "demo", "flush", json!({"password":"aba"})).unwrap_err();
    assert!(matches!(err, ManageError::Plugin{fault:PluginFault::Script{message,..}} if message=="•••"));
}
