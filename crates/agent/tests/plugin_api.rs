//! The plugin engine inside the agent binary: `rokan-agent __js` runs one script call as the vendored contract says,
//! and the agent's own script call (`plugin_contract_call`, the agent re-executing itself) passes the vendored contract
//! cases with the algorithm of `vendor/plugins/core/tests/contract.rs`. Calls marked `host` act on the machine and run
//! only as root on Linux with ROKAN_CONTRACT_DISPOSABLE=1. The call counts and skips go directly to stderr
//! so the test harness cannot hide them on success.
//! Linux only, because only Linux agents link the engine; scripts/plugin-linux-tests.sh runs it as root in a container.
#![cfg(target_os = "linux")]

use rokan_plugin_core::call::{self, Ctx, Request};
use rokan_plugin_core::manifest::Manifest;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const AGENT: &str = env!("CARGO_BIN_EXE_rokan-agent");

fn api() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/plugins/tests/api")
}

#[test]
fn the_js_subcommand_runs_one_call() {
    let dir = tempfile::tempdir().unwrap();
    let (package, data) = (dir.path().join("package"), dir.path().join("data"));
    fs::create_dir(&package).unwrap();
    fs::create_dir(&data).unwrap();
    fs::copy(api().join("package/plugin.json"), package.join("plugin.json")).unwrap();
    fs::copy(api().join("cases/log_entries.js"), package.join("server.js")).unwrap();
    let manifest = Manifest::from_json(&fs::read(package.join("plugin.json")).unwrap()).unwrap();
    let request = Request {
        dir: package.clone(),
        function: "actions.run".into(),
        ctx: Ctx::new(&manifest, package, data, None, None),
        args: None,
        seconds: 30,
    };
    let mut child = Command::new(AGENT)
        .arg(call::ARG)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&serde_json::to_vec(&request).unwrap()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "{\"log\":\"first\\nsecond\"}\n{\"log\":\"3\"}\n{\"ok\":null}\n"
    );
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn disposable() -> bool {
    (unsafe { libc::geteuid() }) == 0 && std::env::var("ROKAN_CONTRACT_DISPOSABLE").as_deref() == Ok("1")
}

#[test]
fn contract_cases() {
    let api = api();
    let mut cases: Vec<PathBuf> = fs::read_dir(api.join("cases"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "js"))
        .collect();
    cases.sort();
    assert!(cases.len() >= 10, "cases found: {}", cases.len());
    let manager = call::package_manager().unwrap_or("none");
    let mut failures = Vec::new();
    let mut skipped = Vec::new();
    let mut ran = 0;
    for case in &cases {
        let name = case.file_stem().unwrap().to_str().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let unique = format!("{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos());
        let fill = |path: &Path| fs::read_to_string(path).unwrap().replace("@RUN@", &unique);
        let package = tmp.path().join("package");
        copy_dir(&api.join("package"), &package);
        let own = case.with_extension("plugin.json");
        let manifest = if own.exists() { own } else { api.join("package/plugin.json") };
        fs::write(package.join("plugin.json"), fill(&manifest)).unwrap();
        fs::write(package.join("server.js"), fill(case)).unwrap();
        let data = tmp.path().join("data");
        fs::create_dir(&data).unwrap();
        fs::set_permissions(&data, fs::Permissions::from_mode(0o700)).unwrap();
        let (package, data) = (package.canonicalize().unwrap(), data.canonicalize().unwrap());
        let calls: Vec<Value> = serde_json::from_str(&fill(&case.with_extension("json"))).unwrap();
        for (i, call) in calls.iter().enumerate() {
            let not_here = call["not_on"].as_array().is_some_and(|list| list.iter().any(|m| m == manager));
            if call["host"] == true && !disposable() || not_here {
                skipped.push(format!("{name}[{i}]"));
                continue;
            }
            let started = Instant::now();
            let (logs, reply) = rokan_agent::plugin_contract_call(
                Path::new(AGENT),
                &package,
                &data,
                call["call"].as_str().unwrap(),
                (!call["args"].is_null()).then(|| call["args"].clone()),
                call["old_version"].as_str().map(str::to_owned),
                call["source_version"].as_str().map(str::to_owned),
                call["stop_services"] == true,
            );
            let elapsed = started.elapsed().as_secs_f64();
            ran += 1;
            let mut wrong = Vec::new();
            if let Some(ok) = call.get("ok")
                && reply.get("ok") != Some(ok)
            {
                wrong.push(format!("expected ok {ok}"));
            }
            if let Some(error) = call.get("error") {
                let got = &reply["error"];
                if got["kind"] != error["kind"] || (error.get("message").is_some() && got["message"] != error["message"]) {
                    wrong.push(format!("expected error {error}"));
                }
            }
            if let Some(expected) = call.get("logs")
                && expected.as_array() != Some(&logs.iter().map(|l| Value::from(l.as_str())).collect())
            {
                wrong.push(format!("expected logs {expected}\n   got logs {logs:?}"));
            }
            if let Some(limit) = call["within"].as_f64()
                && elapsed > limit
            {
                wrong.push(format!("took {elapsed:.1} s, limit {limit} s"));
            }
            if !wrong.is_empty() {
                let mut shown = reply.to_string();
                if shown.len() > 4096 {
                    shown.truncate(shown.floor_char_boundary(4096));
                    shown.push('…');
                }
                failures.push(format!("{name}[{i}] got {shown}\n   {}", wrong.join("\n   ")));
                if call["setup"] == true {
                    failures.push(format!("{name}: setup failed, its remaining calls were not run"));
                    break;
                }
            }
        }
    }
    writeln!(
        std::io::stderr(),
        "agent contract cases: {ran} calls run, {} skipped (host calls need root and ROKAN_CONTRACT_DISPOSABLE=1; \
         not_on: package manager {manager}): {}",
        skipped.len(),
        skipped.join(" ")
    )
    .unwrap();
    assert!(ran > 0, "no contract call ran");
    assert!(failures.is_empty(), "{} of {ran} calls failed:\n{}", failures.len(), failures.join("\n"));
}
