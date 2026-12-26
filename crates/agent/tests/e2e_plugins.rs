//! Plugins on a real host: `scripts/e2e.sh --run e2e_plugins_real` starts Debian with systemd and no network, runs the
//! agent as `rokan-agent.service` and names the container in ROKAN_E2E_CONTAINER. This test talks to that agent as root,
//! through `rokan-agent connect`, and checks the host itself: systemd, dpkg, files and processes.
//! The packages are built in the container and served from /srv/repo: `rokan-fixture` ships a service whose unit it
//! stops when it is removed, as Debian packages do, and its postinst marks /srv/configuring and waits while
//! /srv/hold-configure exists, and leaves a process behind that holds the package manager's output; an apt hook does the
//! same for `apt-get update` with /srv/updating and /srv/hold-update. `rokan-dependent` depends on it. /srv/hang names the script function that hangs
//! (`fixtures/plugins/fixture/server.js`).
//! The agent starts its engine as `/proc/self/exe __js`, so that is what a search for one looks for; `hanging` proves that
//! the search finds it before `gone` relies on it.
//! The scenarios share one container and one plugin, and each starts from what the one before left.
//! `largest_queries_and_memory` prints the memory of the idle agent and that of the queries with the largest result a
//! script may return, in few large rows and in many small ones: the agent's own peak and that of its whole unit, with
//! the engine and the page cache.

mod plugin_host;

use std::time::{Duration, Instant};

use plugin_host::{Host, decode};
use rokan_collect::REPLY_LIMIT;
use rokan_collect::manage::ManageError;
use rokan_collect::plugins::*;
use rokan_collect::sites::InstallFailure;
use rokan_plugin_core::package::{self, Entry};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const SECRET: &str = "hunter2-e2e";
const UNIT: &str = "rokan-fixture.service";

const REPOSITORY: &str = r#"
rm -rf /etc/apt/sources.list /etc/apt/sources.list.d/*
mkdir -p /srv/repo
deb() {
    chmod 755 "$1/DEBIAN"
    dpkg-deb --root-owner-group -b "$1" "/srv/repo/$1_1.0_all.deb"
    { cat "$1/DEBIAN/control"; echo "Filename: ./$1_1.0_all.deb"
      echo "Size: $(stat -c %s "/srv/repo/$1_1.0_all.deb")"; echo "SHA256: $(sha256sum "/srv/repo/$1_1.0_all.deb" | cut -d ' ' -f 1)"; echo
    } >> /srv/repo/Packages
}
control() { printf 'Package: %s\nVersion: 1.0\nArchitecture: all\nMaintainer: Rokan <dev@rokan.dev>\nDescription: fixture\n' "$1"; }
cd "$(mktemp -d)"
mkdir -p rokan-fixture/DEBIAN rokan-fixture/usr/lib/systemd/system rokan-dependent/DEBIAN
control rokan-fixture > rokan-fixture/DEBIAN/control
{ control rokan-dependent; echo 'Depends: rokan-fixture'; } > rokan-dependent/DEBIAN/control
cat > rokan-fixture/usr/lib/systemd/system/rokan-fixture.service <<'END'
[Service]
ExecStart=/bin/sleep infinity
[Install]
WantedBy=multi-user.target
END
cat > rokan-fixture/DEBIAN/postinst <<'END'
#!/bin/sh
: > /srv/configuring
while [ -e /srv/hold-configure ]; do sleep 0.1; done
rm /srv/configuring
sleep 30119 &
END
cat > rokan-fixture/DEBIAN/prerm <<'END'
#!/bin/sh
[ "$1" != remove ] || systemctl stop rokan-fixture.service
END
chmod 755 rokan-fixture/DEBIAN/postinst rokan-fixture/DEBIAN/prerm
deb rokan-fixture
deb rokan-dependent
echo 'deb [trusted=yes] file:/srv/repo ./' > /etc/apt/sources.list
cat > /etc/apt/apt.conf.d/99hold <<'END'
APT::Update::Pre-Invoke { ": > /srv/updating; while [ -e /srv/hold-update ]; do sleep 0.1; done; rm /srv/updating"; };
END
"#;

impl Host {
    fn failed(&self) -> (PluginState, PluginStep, PluginCause) {
        let plugin = self.plugin();
        (plugin.state, plugin.step.unwrap(), plugin.failure.unwrap().cause)
    }

    fn cancel(&self, run: u64) -> Result<(), ManageError> {
        self.ask("manage.plugin_cancel", json!({ "run": run }))
    }

    fn hang(&self, function: &str) {
        self.write("/srv/hang", function.as_bytes());
    }

    fn hanging(&self) {
        for process in [ENGINE, CHILDREN[0], CHILDREN[1]] {
            self.until(&running(process));
        }
    }

    fn gone(&self, when: &str) {
        for process in [ENGINE, CHILDREN[0], CHILDREN[1]] {
            assert!(!self.holds(&running(process)), "{when}: {}", self.sh(PROCESSES));
        }
        self.sh("rm -f /srv/hang");
    }

    fn ready(&self) {
        self.until("/opt/rokan-agent/bin/rokan-agent status");
    }

    fn start(&self) {
        self.sh("systemctl start rokan-agent");
        self.ready();
    }

    fn package(&self) -> String {
        self.sh("dpkg-query -W -f '${db:Status-Abbrev}' rokan-fixture 2>/dev/null || true")
    }
}

const PROCESSES: &str = r#"for p in /proc/[0-9]*; do tr '\0' ' ' < "$p/cmdline"; echo; done 2>/dev/null"#;
const ENGINE: &str = "/proc/self/exe __js";
const CHILDREN: [&str; 2] = ["sleep 30117", "sleep 30118"];
const LEFT: &str = "sleep 30119";

fn running(command: &str) -> String {
    format!("{PROCESSES} | grep -q '^{command}'")
}

fn status(h: &Host) -> Value {
    let rows = h.query("status").unwrap();
    assert!(!rows.truncated && rows.invalid.is_empty() && rows.rows.len() == 1, "{rows:?}");
    Value::Object(rows.rows[0].clone())
}

fn plugin(version: &str) -> Vec<u8> {
    let manifest = include_str!("fixtures/plugins/fixture/plugin.json").replace("1.0.0", version);
    package::write(
        manifest.as_bytes(),
        &[Entry {
            path: "server.js".into(),
            executable: false,
            data: include_bytes!("fixtures/plugins/fixture/server.js").to_vec(),
        }],
    )
}

fn directory(version: &str) -> String {
    format!("/opt/rokan-agent/plugins/fixture/{version}-{}", hex::encode(Sha256::digest(plugin(version))))
}

fn cancelled() -> PluginCause {
    PluginCause::Script {
        kind: ScriptErrorKind::Cancelled,
        message: "cancelled".into(),
    }
}

fn a_stop_during_a_script_ends_it_and_retry_resumes(h: &Host) {
    h.hang("install");
    h.install(&plugin("1.0.0")).unwrap();
    h.hanging();
    assert!(h.holds(&running(LEFT)), "the package left its process behind and the task went on");
    let asked = Instant::now();
    h.sh("systemctl stop rokan-agent");
    println!("systemctl stop during a script: {:?}", asked.elapsed());
    h.gone("after systemctl stop");
    assert_eq!(h.sh("systemctl show -p Result --value rokan-agent"), "success");
    h.start();
    assert_eq!(h.failed(), (PluginState::InstallFailed, PluginStep::Install, cancelled()));
    assert!(h.plugin().output.unwrap().contains("began install"));
    h.retry().unwrap();
    assert_eq!(h.succeeds(Some(PluginState::Installed)), [PluginStep::Install, PluginStep::Services]);
    let plugin = h.plugin();
    assert_eq!(
        (plugin.state, plugin.adopted, plugin.added),
        (PluginState::Installed, false, vec!["rokan-fixture".into()])
    );
    assert_eq!(h.sh(&format!("systemctl is-active {UNIT}; systemctl is-enabled {UNIT}")), "active\nenabled");
    assert_eq!(h.sh("cat /etc/rokan-fixture.conf"), "version=1.0.0");
    let release = directory("1.0.0");
    assert_eq!(
        h.sh(&format!(
            "cd {release}; stat -c '%u:%g %a %n' . plugin.json server.js /opt/rokan-agent/data/plugins/fixture/data"
        )),
        "0:0 755 .\n0:0 644 plugin.json\n0:0 644 server.js\n0:0 700 /opt/rokan-agent/data/plugins/fixture/data"
    );
}

fn queries_and_actions_run_in_the_real_engine(h: &Host) {
    let action = |name| h.action(name, json!({"password": SECRET}));
    assert_eq!(status(h), json!({ "name": UNIT, "state": "active", "version": "1.0.0" }));
    assert_eq!(action("note"), Ok(PluginActionReply::Done));
    let data = "/opt/rokan-agent/data/plugins/fixture/data";
    assert_eq!(h.sh(&format!("cat {data}/note; stat -c ' %a' {data}/note")), format!("{SECRET} 600"));
    h.hang("work");
    let Ok(PluginActionReply::Started { run }) = action("work") else { panic!() };
    h.hanging();
    assert_eq!(h.query("status"), Err(ManageError::Busy));
    assert_eq!(h.install(&plugin("1.1.0")), Err(ManageError::Busy));
    let upgrade = json!({ "sha256": "0".repeat(64), "path": "/root/none" }).to_string();
    assert_eq!(h.send("agent.upgrade", &upgrade).frame(), Err("busy".into()));
    assert_eq!(h.cancel(run - 1), Err(ManageError::NotFound));
    h.cancel(run).unwrap();
    let (steps, state, failure) = h.done();
    assert_eq!((steps, state), (vec![PluginStep::Action], Some(PluginState::Installed)));
    assert_eq!(failure.unwrap().cause, cancelled());
    h.gone("after a cancel");
    assert!(matches!(action("work"), Ok(PluginActionReply::Started { .. })));
    h.succeeds(Some(PluginState::Installed));
}

fn largest_queries_and_memory(h: &Host) {
    for query in ["wide", "tiny"] {
        h.sh("systemctl restart rokan-agent");
        h.ready();
        std::thread::sleep(Duration::from_secs(2));
        let shown = |script: &str| h.sh(&format!("p=$(systemctl show -p MainPID --value rokan-agent); {script}"));
        let unit = |file: &str| shown(&format!("cat /sys/fs/cgroup$(cut -d : -f 3 /proc/$p/cgroup)/memory.{file}"));
        println!(
            "idle with a plugin installed: {}, unit {} bytes",
            shown("grep -h '^VmRSS:\\|^Pss:' /proc/$p/status /proc/$p/smaps_rollup | tr -s ' \\t\\n' ' '"),
            unit("current")
        );
        let body = h
            .send("manage.plugin_query", &json!({ "id": "fixture", "query": query }).to_string())
            .frame()
            .unwrap();
        let rows: PluginRows = decode(&body).unwrap();
        println!(
            "query {query}: {} rows, {} bytes, agent {}, unit peak {} bytes",
            rows.rows.len(),
            body.len(),
            shown("grep ^VmHWM: /proc/$p/status"),
            unit("peak")
        );
        assert!(rows.truncated && rows.invalid.is_empty() && body.len() <= REPLY_LIMIT, "{query}");
        let row = serde_json::to_string(rows.rows.last().unwrap()).unwrap();
        assert!(
            rows.rows.len() == 1000 || body.len() + row.len() + 1 > REPLY_LIMIT,
            "{query}: one more would fit"
        );
        assert!(query == "wide" || rows.rows.len() == 1000, "{query}");
    }
}

fn a_killed_agent_leaves_an_interrupted_update_that_retry_finishes(h: &Host) {
    h.hang("update");
    h.install(&plugin("1.1.0")).unwrap();
    h.hanging();
    let main = h.sh("systemctl show -p MainPID --value rokan-agent");
    h.sh("systemctl kill -s KILL --kill-who=main rokan-agent");
    h.until(&format!(
        "p=$(systemctl show -p MainPID --value rokan-agent); [ \"$p\" != 0 ] && [ \"$p\" != {main} ]"
    ));
    h.ready();
    h.gone("after the agent was killed");
    assert_eq!(h.failed(), (PluginState::UpdateFailed, PluginStep::Update, PluginCause::Interrupted));
    assert_eq!(status(h)["version"], "1.0.0", "the old version still answers");
    h.retry().unwrap();
    assert_eq!(h.succeeds(Some(PluginState::Installed)), [PluginStep::Update, PluginStep::Switch]);
    assert_eq!(h.sh("cat /etc/rokan-fixture.conf"), "version=1.1.0 old=1.0.0");
    assert_eq!(status(h)["version"], "1.1.0");
    assert_eq!(h.sh("echo /opt/rokan-agent/plugins/fixture/*"), directory("1.1.0"));
    assert_eq!(h.sh("echo /opt/rokan-agent/plugins/fixture/.new-*"), "/opt/rokan-agent/plugins/fixture/.new-*");
}

fn uninstall_stops_at_what_the_host_refuses(h: &Host) {
    let override_dir = format!("/run/systemd/system/{UNIT}.d");
    h.sh(&format!(
        "mkdir -p {override_dir}; printf '[Unit]\\nRefuseManualStop=yes\\n' > {override_dir}/refuse.conf; systemctl daemon-reload"
    ));
    h.sh("dpkg -i /srv/repo/rokan-dependent_1.0_all.deb");
    h.uninstall([true, true, true]).unwrap();
    let (steps, state, failure) = h.done();
    assert_eq!((steps, state), (vec![PluginStep::StopServices], Some(PluginState::UninstallFailed)));
    let cause = failure.unwrap().cause;
    assert!(
        matches!(&cause, PluginCause::Service { unit, message } if unit == UNIT && message.contains("refused")),
        "{cause:?}"
    );
    assert_eq!(h.sh(&format!("systemctl is-active {UNIT}")), "active");
    assert!(h.holds("[ -e /etc/rokan-fixture.conf ]"), "the script did not run");

    h.sh(&format!("rm -r {override_dir}; systemctl daemon-reload"));
    h.retry().unwrap();
    let (steps, state, failure) = h.done();
    assert_eq!(
        (steps, state),
        (
            vec![PluginStep::StopServices, PluginStep::Uninstall, PluginStep::RemovePackages],
            Some(PluginState::UninstallFailed)
        )
    );
    assert_eq!(
        failure.unwrap().cause,
        PluginCause::Package {
            failure: InstallFailure::Other
        }
    );
    assert!(h.plugin().output.unwrap().contains("rokan-dependent"), "the package manager says why");
    assert_eq!(
        h.sh("dpkg-query -W -f '${db:Status-Abbrev}' rokan-fixture rokan-dependent"),
        "ii ii",
        "neither removed nor marked"
    );
    assert!(!h.holds(&format!("systemctl is-active -q {UNIT} || systemctl is-enabled -q {UNIT}")));

    h.sh("dpkg --purge rokan-dependent");
    h.retry().unwrap();
    assert_eq!(h.succeeds(None), [PluginStep::RemovePackages, PluginStep::Remove]);
    assert_ne!(h.package(), "ii");
    for path in [
        "/opt/rokan-agent/plugins/fixture",
        "/opt/rokan-agent/data/plugins/fixture",
        "/etc/rokan-fixture.conf",
    ] {
        assert!(!h.holds(&format!("[ -e {path} ]")), "{path}");
    }
    assert!(!h.holds(&format!("systemctl cat {UNIT}")), "the unit is gone");
}

fn stop_during(h: &Host, run: u64, hold: &str, mark: &str) {
    h.until(&format!("[ -e {mark} ]"));
    assert_eq!(h.cancel(run), Err(ManageError::Busy));
    let mut stop = h.command(&["systemctl", "stop", "rokan-agent"]).spawn().unwrap();
    h.until("[ \"$(systemctl show -p ActiveState --value rokan-agent)\" = deactivating ]");
    std::thread::sleep(Duration::from_secs(7));
    assert!(stop.try_wait().unwrap().is_none(), "the stop ended before the package manager");
    assert!(h.holds(&format!("[ -e {mark} ]")), "the package manager still works");
    h.sh(&format!("rm {hold}"));
    assert!(stop.wait().unwrap().success());
    assert_eq!(h.sh("systemctl show -p Result --value rokan-agent"), "success");
}

fn a_stop_waits_for_the_package_manager_and_starts_no_other(h: &Host) {
    h.sh("touch /srv/hold-update /srv/hold-configure");
    let run = h.install(&plugin("1.0.0")).unwrap();
    stop_during(h, run, "/srv/hold-update", "/srv/updating");
    assert_ne!(h.package(), "ii", "apt-get install never began");
    h.start();
    assert_eq!(h.failed(), (PluginState::InstallFailed, PluginStep::Packages, cancelled()));
    assert!(h.plugin().added.is_empty());

    let run = h.retry().unwrap();
    stop_during(h, run, "/srv/hold-configure", "/srv/configuring");
    assert_eq!(h.package(), "ii", "it finished");
    h.start();
    assert_eq!(h.failed(), (PluginState::InstallFailed, PluginStep::Install, cancelled()));
    assert_eq!((h.plugin().adopted, h.plugin().added), (false, vec!["rokan-fixture".to_owned()]));
    h.retry().unwrap();
    assert_eq!(h.succeeds(Some(PluginState::Installed)), [PluginStep::Install, PluginStep::Services]);
}

fn each_uninstall_choice_does_only_its_part(h: &Host) {
    let data = "/opt/rokan-agent/data/plugins/fixture/data";
    let host = || {
        (
            h.holds(&format!("systemctl is-active -q {UNIT}")),
            h.package() == "ii",
            h.holds(&format!("[ -d {data} ]")),
        )
    };
    let installs = |adopted: bool| {
        h.install(&plugin("1.0.0")).unwrap();
        h.succeeds(Some(PluginState::Installed));
        let plugin = h.plugin();
        assert_eq!((plugin.adopted, plugin.added.is_empty()), (adopted, adopted));
        assert_eq!(host(), (true, true, true));
    };
    h.uninstall([false, false, false]).unwrap();
    h.succeeds(None);
    assert_eq!(host(), (true, true, true), "nothing asked");
    installs(true);
    h.uninstall([true, true, true]).unwrap();
    h.succeeds(None);
    assert_eq!(host(), (false, true, false), "a package that was there before stays");
    h.sh("dpkg --purge rokan-fixture");
    installs(false);
    h.uninstall([false, true, false]).unwrap();
    h.succeeds(None);
    assert_eq!(host(), (false, false, true), "its own removal stops the service");
}

fn audited(h: &Host) {
    let log = h.sh("cat /opt/rokan-agent/data/plugins/audit.log");
    assert!(!log.contains(SECRET) && !log.contains("password"), "{log}");
    let lines: Vec<String> = log
        .lines()
        .map(|line| {
            let v: Value = serde_json::from_str(line).unwrap();
            assert_eq!((v["id"].as_str(), v["uid"].as_u64()), (Some("fixture"), Some(0)), "{line}");
            ["event", "script", "result"].map(|key| v[key].as_str().unwrap()).join(" ")
        })
        .collect();
    let whole = |event: &str, scripts: &[&str]| scripts.iter().map(|script| format!("{event} {script} ok")).collect::<Vec<_>>();
    let install = ["prepare", "packages", "install", "services"];
    let expected = vec![
        whole("install", &["prepare", "packages"]),
        vec!["install install cancelled".into()],
        whole("retry", &["install", "services"]),
        ["action note ok", "cancel work ok", "action work cancelled", "action work ok"]
            .map(Into::into)
            .into(),
        whole("update", &["prepare", "packages"]),
        whole("retry", &["update", "switch"]),
        vec!["uninstall services fail".into()],
        whole("retry", &["services", "uninstall"]),
        vec!["retry packages other".into()],
        whole("retry", &["packages", "remove"]),
        vec!["install prepare ok".into(), "install packages cancelled".into()],
        vec!["retry packages ok".into(), "retry install cancelled".into()],
        whole("retry", &["install", "services"]),
        whole("uninstall", &["uninstall", "remove"]),
        whole("install", &install),
        whole("uninstall", &["services", "uninstall", "packages", "remove"]),
        whole("install", &install),
        whole("uninstall", &["uninstall", "packages", "remove"]),
    ]
    .concat();
    assert_eq!(lines, expected);
}

#[test]
#[ignore = "scripts/e2e.sh --run e2e_plugins_real"]
fn e2e_plugins_real() {
    let h = Host::new("fixture", PluginSource::File);
    h.sh(REPOSITORY);
    type Scenario = fn(&Host);
    let scenarios: [(&str, Scenario); 8] = [
        ("a stop during a script", a_stop_during_a_script_ends_it_and_retry_resumes),
        ("queries and actions", queries_and_actions_run_in_the_real_engine),
        ("largest queries", largest_queries_and_memory),
        ("a killed agent", a_killed_agent_leaves_an_interrupted_update_that_retry_finishes),
        ("refused uninstall", uninstall_stops_at_what_the_host_refuses),
        ("a stop during packages", a_stop_waits_for_the_package_manager_and_starts_no_other),
        ("uninstall choices", each_uninstall_choice_does_only_its_part),
        ("audit log", audited),
    ];
    for (name, scenario) in scenarios {
        println!("== {name}");
        scenario(&h);
    }
}
