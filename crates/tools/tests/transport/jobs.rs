//! Background jobs. The server holds each command and answers as the test says, except where a real shell has to end
//! what it started, in a session of its own as sshd would give it. The first command on a connection is its control, so
//! the first job is the command with the number 1.

use super::*;
use rokan_core::vault::keychain::Unlock;
use rokan_tools_proto::ErrorCode::InvalidArguments;

async fn holding() -> Env {
    with_gate(true, true, None, true).await
}

impl Env {
    async fn job(&self, args: Value) -> Value {
        self.call(Job, args).await.unwrap()
    }

    async fn background(&self, command: &str) -> String {
        let reply = self.call(Exec, json!({"connection":"web","command":command,"background":true})).await.unwrap();
        assert_eq!(reply["state"], "running");
        reply["job"].as_str().unwrap().to_owned()
    }

    async fn script(&self, n: usize) -> String {
        until(|| self.server.inputs().get(n).is_some_and(|input| !input.is_empty())).await;
        String::from_utf8(self.server.inputs()[n].clone()).unwrap()
    }

    async fn named_group(&self, n: usize, group: &str) {
        let script = self.script(n).await;
        let mark = script.lines().next().unwrap().split(['"', ' ']).find(|word| word.len() == 32).unwrap();
        self.print(n, &format!("{mark} {group}\n")).await;
    }

    async fn killed(&self, group: &str, code: u32) {
        let asks = |input: &[u8]| Some(String::from_utf8_lossy(input).split_once(&format!("kill -TERM -{group}\n"))?.1.to_owned());
        until(|| self.server.inputs().iter().any(|input| asks(input).is_some())).await;
        let (n, rest) = self.server.inputs().iter().enumerate().find_map(|(n, input)| Some((n, asks(input)?))).unwrap();
        let mark = rest.split(['"', ' ']).find(|word| word.len() == 32).unwrap();
        self.print(n, &format!("{mark} {code}\n")).await;
    }

    async fn print(&self, n: usize, text: &str) {
        self.server.output(n, Output::Stdout(text.into())).await;
    }

    async fn exit(&self, n: usize, code: u32) {
        self.server.output(n, Output::Exit(code)).await;
        self.server.output(n, Output::End).await;
    }

    async fn arrived(&self, job: &str, end: u64) {
        for _ in 0..1000 {
            let after = end.saturating_sub(1);
            if self.job(json!({"job":job,"after":after})).await["next"] == end {
                return;
            }
            sleep(Duration::from_millis(5)).await;
        }
        panic!("the output did not arrive");
    }
}

async fn until(met: impl Fn() -> bool) {
    timeout(Duration::from_secs(10), async {
        while !met() {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_returns_at_once_and_is_read_by_offset() {
    let e = holding().await;
    let id = e.background("make").await;
    let row = &e.rows()[0];
    let args: Value = serde_json::from_str(&e.v().call_args(row.id).unwrap()).unwrap();
    assert_eq!((row.exit_code, args), (None, json!({"connection":"web","command":"make","background":true})));
    assert!(e.script(1).await.ends_with("\nmake"));
    e.print(1, "welcome\n").await;
    e.named_group(1, "77").await;
    e.print(1, "one\n中").await;
    e.arrived(&id, 15).await;
    let all = json!({"job":id,"state":"running","exit_code":null,"output":"welcome\none\n中","next":15,"missed":0,"more":false});
    assert_eq!(e.job(json!({"job":id})).await, all);
    e.server.output(1, Output::Stderr(b"two".to_vec())).await;
    e.arrived(&id, 18).await;
    let reply = e.job(json!({"job":id,"after":15})).await;
    assert_eq!((&reply["output"], &reply["next"]), (&json!("two"), &json!(18)));
    assert_eq!(e.job(json!({"job":id,"after":99})).await["output"], "");
    let row = &e.rows()[0];
    let args: Value = serde_json::from_str(&e.v().call_args(row.id).unwrap()).unwrap();
    assert_eq!((row.tool.as_str(), row.connection_id), ("job", Some(e.id)));
    assert_eq!(args, json!({"job":id,"after":99,"wait_secs":0,"stop":false,"state":"running"}));
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_ends_with_the_job() {
    let e = holding().await;
    let id = e.background("make").await;
    e.named_group(1, "77").await;
    let waited = e.job(json!({"job":id,"wait_secs":1})).await;
    assert_eq!(waited["state"], "running");
    let (reply, ()) = tokio::join!(e.job(json!({"job":id,"wait_secs":45})), async {
        e.print(1, "done").await;
        e.exit(1, 3).await;
    });
    assert_eq!(
        reply,
        json!({"job":id,"state":"exited","exit_code":3,"output":"done","next":4,"missed":0,"more":false})
    );
    assert_eq!(e.rows()[0].exit_code, Some(3));
    let listed = e.job(json!({})).await;
    assert_eq!(listed, json!([{"job":id,"state":"exited","exit_code":3,"connection":e.id}]));
}

#[tokio::test(flavor = "multi_thread")]
async fn old_output_is_dropped_and_counted() {
    const MIB: u64 = 1024 * 1024;
    let e = holding().await;
    let id = e.background("flood").await;
    e.named_group(1, "77").await;
    e.print(1, "12345").await;
    for _ in 0..32 {
        e.print(1, &"x".repeat(MIB as usize / 32)).await;
    }
    e.arrived(&id, MIB + 5).await;
    let reply = e.job(json!({"job":id,"after":2})).await;
    assert_eq!(
        (&reply["missed"], &reply["next"], &reply["more"]),
        (&json!(3), &json!(5 + 64 * 1024), &json!(true))
    );
    assert_eq!(reply["output"].as_str().unwrap().len(), 64 * 1024);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_job_hides_secrets() {
    let e = holding().await;
    e.grant(&[e.platform_secret("cloud", &[("TOKEN", "private-value")])]);
    let args = json!({"connection":"web","command":"deploy","background":true,"secrets":["cloud"]});
    let id = e.call(Exec, args).await.unwrap()["job"].as_str().unwrap().to_owned();
    assert!(e.script(1).await.ends_with("\nexport TOKEN='private-value'\ndeploy"));
    e.named_group(1, "77").await;
    e.print(1, "token private-").await;
    e.server.output(1, Output::Stderr(b"private-value".to_vec())).await;
    e.print(1, "value end").await;
    e.exit(1, 0).await;
    let output = e.job(json!({"job":id,"wait_secs":10})).await["output"].as_str().unwrap().to_owned();
    assert!(
        !output.contains("private") && output.matches("***").count() == 2 && output.contains(" end"),
        "{output}"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn stopping_ends_the_whole_group() {
    let home = tempfile::tempdir().unwrap();
    let config = ServerConfig {
        exec_home: Some(home.path().to_owned()),
        ..Default::default()
    };
    let e = serving(true, true, config).await;
    let id = e.background("sh -c 'sleep 60 & echo $!; sleep 60 & echo $!; wait'").await;
    let mut output = String::new();
    while output.lines().count() < 2 {
        sleep(Duration::from_millis(20)).await;
        output = e.job(json!({"job":id})).await["output"].as_str().unwrap().to_owned();
    }
    let runs = |pid: &str| std::process::Command::new("/bin/kill").args(["-0", pid]).output().unwrap().status.success();
    let pids: Vec<_> = output.lines().collect();
    assert!(pids.iter().all(|pid| runs(pid)), "{output}");
    let reply = e.job(json!({"job":id,"stop":true})).await;
    assert_eq!((&reply["state"], reply.get("note")), (&json!("stopped"), None));
    until(|| !pids.iter().any(|pid| runs(pid))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_that_is_not_ours_is_not_killed() {
    let e = holding().await;
    let id = e.background("make").await;
    e.named_group(1, "").await;
    let reply = e.job(json!({"job":id,"stop":true})).await;
    assert_eq!(
        (&reply["state"], &reply["note"]),
        (&json!("stopped"), &json!("the command may still be running"))
    );
    until(|| !e.server.client_closes().is_empty()).await;
    assert!(e.server.inputs()[0].is_empty());
    assert_eq!(e.job(json!({"job":id,"stop":true})).await, reply);
}

#[tokio::test(flavor = "multi_thread")]
async fn windows_jobs_stop_the_tree() {
    for (code, note) in [(0, None), (128, None), (1, Some("the command may still be running"))] {
        let config = ServerConfig {
            hold_exec: true,
            ..windows_server()
        };
        let e = serving(true, true, config).await;
        let (id, ()) = tokio::join!(e.background("build"), async {
            until(|| e.server.commands().len() == 2).await;
            e.print(1, "Windows_NT$PSHOME\r\n").await;
            e.exit(1, 0).await;
        });
        assert_eq!(e.server.commands()[0], b"cmd /q /d");
        let input = e.script(2).await;
        let script = String::from_utf8(STANDARD.decode(input.lines().next().unwrap()).unwrap()).unwrap();
        let mark = script.split(['"', ' ']).nth(1).unwrap().to_owned();
        assert_eq!(script, format!("[Console]::WriteLine(\"{mark} $PID\")\nbuild"));
        e.print(2, &format!("{mark} 4242\r\nstarted")).await;
        e.print(0, "Microsoft Windows\r\n(c) Microsoft Corporation\r\n\r\nC:\\Users\\li>").await;
        let (reply, ()) = tokio::join!(e.job(json!({"job":id,"stop":true})), async {
            let stop = e.script(0).await;
            let mark = stop.split(' ').find(|word| word.len() == 32).unwrap();
            let told = format!("taskkill /PID 4242 /T /F >nul 2>&1 & echo.& echo {mark} !errorlevel!");
            assert_eq!(stop, format!("start \"\" /b cmd /d /v:on /c \"{told}\" <nul\r\n"));
            e.print(0, &format!("C:\\Users\\li>\r\n{mark} {code} \r\n")).await;
            if note.is_none() {
                e.exit(2, 1).await;
            }
        });
        let exit_code = note.is_none().then_some(1);
        let mut stopped = json!({"job":id,"state":"stopped","exit_code":exit_code,"output":"started","next":7,"missed":0,"more":false});
        if let Some(note) = note {
            stopped["note"] = note.into();
        }
        assert_eq!(reply, stopped);
        let row = e.rows()[0].id;
        let args: Value = serde_json::from_str(&e.v().call_args(row).unwrap()).unwrap();
        assert_eq!(args.get("may_run"), note.map(|_| json!(true)).as_ref());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn jobs_survive_the_lock_but_not_a_revocation() {
    let e = holding().await;
    let id = e.background("make").await;
    e.named_group(1, "77").await;
    e.print(1, "one").await;
    e.arrived(&id, 3).await;
    let manager = e.engine.ready().unwrap().manager;
    let keychain = e.v().keychain().unlock(Unlock::Stored).unwrap();
    manager.lock_vault();
    assert_eq!(e.call(Job, json!({"job":id})).await.unwrap_err().code, Locked);
    e.print(1, "two").await;
    sleep(Duration::from_millis(1500)).await;
    assert!(e.server.client_closes().is_empty());
    manager.unlock_vault(keychain.root()).unwrap();
    e.arrived(&id, 6).await;
    e.tools.revoked(e.key.id);
    assert_eq!(e.call(Job, json!({"job":id})).await.unwrap_err().code, InvalidArguments);
    e.killed("77", 0).await;
    until(|| e.server.client_closes().len() == 2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_that_expires_while_locked_ends_its_jobs() {
    let e = holding().await;
    let at = unix_now() + 3;
    let scope = e.key.scope.clone();
    let (_, secret) = e.v().create_access_key("short", Tier::Full, DesktopTier::None, scope, Some(at)).unwrap();
    let args = json!({"connection":"web","command":"make","background":true});
    e.tools.call(&secret, Exec, args).await.unwrap();
    e.named_group(1, "77").await;
    e.engine.ready().unwrap().manager.lock_vault();
    e.killed("77", 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edited_or_deleted_host_loses_its_jobs() {
    for (deleted, locked) in [(false, false), (true, false), (true, true)] {
        let e = holding().await;
        e.background("make").await;
        e.named_group(1, "77").await;
        if locked {
            e.engine.ready().unwrap().manager.lock_vault();
        }
        if deleted {
            e.v().delete_connection(e.id).unwrap();
        } else {
            e.v().update_connection(e.id, draft("web", e.server.port() + 1)).unwrap();
        }
        sleep(Duration::from_millis(1500)).await;
        e.killed("77", 0).await;
        until(|| e.server.client_closes().len() == 2).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_goes_on_when_its_host_is_edited_within_reach() {
    let e = holding().await;
    let id = e.background("make").await;
    e.named_group(1, "77").await;
    let mut host = draft("web", e.server.port());
    host.options.keepalive += 1;
    e.v().update_connection(e.id, host).unwrap();
    sleep(Duration::from_millis(1500)).await;
    assert_eq!(e.job(json!({"job":id})).await["state"], "running");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_nothing_can_stop_is_lost() {
    let e = holding().await;
    let id = e.background("make").await;
    e.named_group(1, "77").await;
    e.exit(0, 0).await;
    let reply = e.job(json!({"job":id,"wait_secs":10})).await;
    assert_eq!((&reply["state"], &reply["note"]), (&json!("lost"), &json!("the command may still be running")));
}

#[tokio::test(flavor = "multi_thread")]
async fn jobs_belong_to_their_key() {
    let e = holding().await;
    let id = e.background("make").await;
    let scope = e.key.scope.clone();
    let (_, other) = e.v().create_access_key("other", Tier::Full, DesktopTier::None, scope, None).unwrap();
    let refused = e.tools.call(&other, Job, json!({"job":id})).await.unwrap_err();
    assert_eq!(refused.code, InvalidArguments);
    assert!(refused.message.starts_with("There is no such job."));
    assert_eq!(e.tools.call(&other, Job, json!({})).await.unwrap(), json!([]));
    assert_eq!(e.call(Job, json!({"stop":true})).await.unwrap_err().code, InvalidArguments);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ninth_job_is_busy() {
    let e = holding().await;
    for n in 1..=8 {
        e.background("make").await;
        e.script(n).await;
    }
    let ninth = json!({"connection":"web","command":"make","background":true});
    assert_eq!(e.call(Exec, ninth).await.unwrap_err().code, Busy);
    assert_eq!(e.server.commands().len(), 9);
    e.exit(1, 0).await;
    let first = e.job(json!({})).await[0]["job"].clone();
    e.job(json!({"job":first,"wait_secs":10})).await;
    e.background("make").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_line_says_so() {
    let e = holding().await;
    let id = e.background("make").await;
    e.named_group(1, "77").await;
    e.print(1, "half").await;
    e.arrived(&id, 4).await;
    e.server.disconnect_all("cut").await;
    let reply = e.job(json!({"job":id,"wait_secs":10})).await;
    assert_eq!((&reply["state"], &reply["output"]), (&json!("lost"), &json!("half")));
    assert_eq!(reply["note"], "the command may still be running");
}

fn second(e: &Env, group: Uuid) -> Uuid {
    let password = SecretChange::Set(Zeroizing::new(e.server.exec_password().unwrap().to_owned()));
    let mut host = draft("second", e.server.port());
    host.group = Some(group);
    e.v().save_connection(None, host, None, password, SecretChange::Keep).unwrap().id
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_leaves_the_scope_loses_its_jobs() {
    let e = holding().await;
    let [granted, other] = ["granted", "other"].map(|name| e.v().create_group(None, name).unwrap().id);
    let moved = |group| {
        let mut host = draft("web", e.server.port());
        host.group = Some(group);
        e.v().update_connection(e.id, host).unwrap();
    };
    moved(granted);
    second(&e, granted);
    let scope = Scope::Groups(vec![granted]);
    e.v().update_access_key(e.key.id, "full", Tier::Full, DesktopTier::None, scope, None).unwrap();
    e.background("make").await;
    e.named_group(1, "70").await;
    let args = json!({"connection":"second","command":"make","background":true});
    let kept = e.call(Exec, args).await.unwrap()["job"].clone();
    e.named_group(3, "71").await;
    assert_eq!(e.job(json!({})).await.as_array().unwrap().len(), 2);
    moved(other);
    e.killed("70", 0).await;
    moved(granted);
    let left = e.job(json!({})).await;
    assert_eq!(
        (left.as_array().unwrap().len(), &left[0]["job"], &left[0]["state"]),
        (1, &kept, &json!("running"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn every_job_stops_on_a_connection_without_room() {
    let config = ServerConfig {
        hold_exec: true,
        max_sessions: Some(9),
        ..Default::default()
    };
    let e = serving(true, true, config).await;
    for n in 1..=8 {
        e.background("make").await;
        e.named_group(n, &format!("7{n}")).await;
    }
    e.tools.revoked(e.key.id);
    for n in 1..=8 {
        e.killed(&format!("7{n}"), 0).await;
    }
    until(|| e.server.client_closes().len() == 9).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_does_not_start_without_room_for_its_control() {
    let config = ServerConfig {
        hold_exec: true,
        max_sessions: Some(1),
        ..Default::default()
    };
    let e = serving(true, true, config).await;
    let args = json!({"connection":"web","command":"make","background":true});
    let refused = e.call(Exec, args).await.unwrap_err();
    assert!(refused.code == Busy && refused.message.contains("no more sessions"));
    assert!(e.server.inputs().iter().all(Vec::is_empty));
    until(|| e.server.client_closes().len() == 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_only_starts_can_be_stopped() {
    let (gate, opened) = tokio::sync::watch::channel(false);
    let e = with_gate(true, true, Some(opened), true).await;
    let args = json!({"connection":"web","command":"make","background":true});
    let (refused, reply) = tokio::join!(e.call(Exec, args), async {
        let id = loop {
            if let Some(job) = e.job(json!({})).await.get(0) {
                break job["job"].clone();
            }
            sleep(Duration::from_millis(5)).await;
        };
        timeout(Duration::from_secs(3), e.job(json!({"job":id,"stop":true}))).await.unwrap()
    });
    assert_eq!((&reply["state"], reply.get("note")), (&json!("stopped"), None));
    assert_eq!(refused.unwrap_err().code, Cancelled);
    gate.send_replace(true);
    sleep(Duration::from_millis(300)).await;
    assert!(e.server.inputs().iter().all(Vec::is_empty));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_leaves_its_key_while_a_job_starts_runs_nothing() {
    let (gate, opened) = tokio::sync::watch::channel(false);
    let e = with_gate(true, true, Some(opened), true).await;
    let group = e.v().create_group(None, "group").unwrap().id;
    let inner = e.v().create_group(Some(group), "inner").unwrap().id;
    let mut host = draft("web", e.server.port());
    host.group = Some(inner);
    e.v().update_connection(e.id, host).unwrap();
    let scope = Scope::Groups(vec![group]);
    let (_, secret) = e.v().create_access_key("group", Tier::Full, DesktopTier::None, scope, None).unwrap();
    let args = json!({"connection":"web","command":"make","background":true});
    let (refused, ()) = tokio::join!(timeout(Duration::from_secs(10), e.tools.call(&secret, Exec, args)), async {
        until(|| e.server.accepted_connections() == 1).await;
        e.v().move_group(inner, None).unwrap();
    });
    assert_eq!(refused.unwrap().unwrap_err().code, Cancelled);
    gate.send_replace(true);
    sleep(Duration::from_millis(300)).await;
    assert!(e.server.inputs().iter().all(Vec::is_empty));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_whose_secret_cannot_be_marked_as_used_is_stopped() {
    let e = holding().await;
    e.grant(&[e.platform_secret("cloud", &[("TOKEN", "private-value")])]);
    refusing(&e, "UPDATE ON platform_secrets");
    let args = json!({"connection":"web","command":"make","background":true,"secrets":["cloud"]});
    let (refused, ()) = tokio::join!(e.call(Exec, args), e.named_group(1, "77"));
    assert_eq!(refused.unwrap_err().code, Internal);
    e.killed("77", 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_cannot_be_recorded_is_stopped() {
    let e = holding().await;
    refusing(&e, "INSERT ON tool_calls");
    let (refused, ()) = tokio::join!(
        e.call(Exec, json!({"connection":"web","command":"make","background":true})),
        e.named_group(1, "77")
    );
    assert_eq!(refused.unwrap_err().code, Internal);
    e.killed("77", 0).await;
}
