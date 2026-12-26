//! scripts/e2e.sh --run e2e_official_real gives each system its own host with access to distribution mirrors.
//! Arch runs under emulation without systemd. The systemctl fixture runs the real servers and tracks enablement,
//! but daemon-reload does nothing, and of the drop-in it applies UMask alone. This cannot prove that systemd reads the
//! drop-in, starts the services at boot or captures their journal entries.

mod plugin_host;

use plugin_host::Host;
use rokan_collect::manage::ManageError;
use rokan_collect::plugins::*;
use rokan_collect::sites::InstallFailure;
use serde_json::{Value, json};
use std::fs;

const REDIS_PASSWORD: &str = "e2e-secret-redis";
const FIRST: &str = "e2e-secret-first";
const SECOND: &str = "e2e-secret-second";

fn official(id: &str) -> Vec<u8> {
    let packages = fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../vendor/plugins/packages")).unwrap();
    let files: Vec<_> = packages
        .map(Result::unwrap)
        .filter(|entry| {
            let name = entry.file_name();
            let stem = name.to_str().unwrap().strip_suffix(".tar.gz");
            stem.and_then(|s| s.rsplit_once('-')).is_some_and(|(name, _)| name == id)
        })
        .map(|entry| entry.path())
        .collect();
    assert_eq!(files.len(), 1, "expected one official package for {id}, found {files:?}");
    fs::read(&files[0]).unwrap()
}

fn rows(h: &Host, query: &str) -> Vec<Value> {
    let reply = h.query(query).unwrap();
    assert!(!reply.truncated && reply.invalid.is_empty(), "{query}: {reply:?}");
    reply.rows.into_iter().map(Value::Object).collect()
}

fn one(h: &Host, query: &str) -> Value {
    let mut result = rows(h, query);
    assert_eq!(result.len(), 1, "{query}: {result:?}");
    result.pop().unwrap()
}

fn action(h: &Host, name: &str, args: Value) {
    assert_eq!(h.action(name, args), Ok(PluginActionReply::Done), "{name}");
}

fn refused(h: &Host, name: &str, args: Value, reason: &str) {
    let error = h.action(name, args).unwrap_err();
    let ManageError::Plugin {
        fault: PluginFault::Script {
            kind: ScriptErrorKind::Fail,
            message,
        },
    } = error
    else {
        panic!("{name}: {error:?}");
    };
    assert!(message.contains(reason), "{name}: {message}");
}

fn valkey_files(h: &Host, present: bool) {
    let test = if present { "-f" } else { "! -e" };
    h.sh(&format!(
        "test {test} /etc/tmpfiles.d/rokan-valkey.conf; test {test} /etc/systemd/system/valkey.service.d/rokan.conf"
    ));
}

fn redis(h: &Host, unit: &str, cli: &str, log: &str, arch: bool) {
    valkey_files(h, arch);
    if arch {
        assert_eq!(h.sh("stat -c '%a %U:%G' /etc/valkey"), "750 valkey:valkey");
        assert_eq!(
            h.sh("cat /etc/systemd/system/valkey.service.d/rokan.conf"),
            "[Service]\nReadWritePaths=/etc/valkey\nUMask=0027"
        );
    }
    let status = |port| {
        let row = one(h, "status");
        assert!(row["version"].as_str().is_some_and(|v| !v.is_empty()), "{row}");
        assert!(row["memory"].as_u64().unwrap() > 0 && row["clients"].as_u64().unwrap() > 0, "{row}");
        assert!(row["address"].as_str().unwrap().contains(&format!("127.0.0.1:{port}")), "{row}");
    };
    status(6379);
    let settings = one(h, "settings");
    assert_eq!(settings["port"], 6379);
    assert_eq!(settings["password_required"], false);
    for key in ["bind", "max_memory", "max_memory_policy"] {
        assert!(settings[key].as_str().is_some_and(|v| !v.is_empty()), "{settings}");
    }
    assert_eq!(one(h, "logs"), json!({"source": log}));
    action(h, "memory", json!({"max_memory":"64mb", "max_memory_policy":"allkeys-lru"}));
    action(
        h,
        "access",
        json!({"bind":"127.0.0.1 -::1", "port":6380, "password_required":true, "password":REDIS_PASSWORD}),
    );
    if arch {
        assert_eq!(h.sh("stat -c '%a %U:%G' /etc/valkey/valkey.conf"), "640 valkey:valkey");
        h.sh("runuser -u nobody -- test ! -r /etc/valkey/valkey.conf");
    }
    let check = || {
        status(6380);
        assert_eq!(
            one(h, "settings"),
            json!({
                "bind":"127.0.0.1 -::1", "port":6380, "password_required":true,
                "max_memory":"64mb", "max_memory_policy":"allkeys-lru"
            })
        );
        let cli = format!("{cli} --raw -p 6380");
        assert!(h.sh(&format!("{cli} PING")).starts_with("NOAUTH"));
        let auth = format!("{cli} --no-auth-warning -a {REDIS_PASSWORD}");
        assert_eq!(h.sh(&format!("{auth} PING")), "PONG");
        for (key, value) in [
            ("maxmemory", "67108864"),
            ("maxmemory-policy", "allkeys-lru"),
            ("port", "6380"),
            ("bind", "127.0.0.1 -::1"),
        ] {
            assert_eq!(h.sh(&format!("{auth} CONFIG GET {key}")), format!("{key}\n{value}"));
        }
    };
    check();
    h.sh(&format!("systemctl restart {unit}"));
    h.until(&format!("{cli} -p 6380 PING | grep -q ^NOAUTH"));
    check();
    valkey_files(h, arch);
}

fn postgresql(h: &Host, debian: bool) {
    let version = h.sh("runuser -u postgres -- psql -Atc 'show server_version_num'");
    let major = version.parse::<u32>().unwrap() / 10000;
    assert!(major > 0);
    let units = rows(h, "units");
    if debian {
        assert_eq!(units, [json!({"unit":format!("postgresql@{major}-main.service")})]);
        assert_eq!(one(h, "logs"), json!({"source":format!("/var/log/postgresql/postgresql-{major}-main.log")}));
    } else {
        assert!(units.is_empty());
        assert_eq!(one(h, "logs"), json!({"source":"postgresql.service"}));
    }
    let check = |created| {
        let dbs = rows(h, "databases");
        let roles = rows(h, "roles");
        let count = if created { 2 } else { 1 };
        assert_eq!(dbs.len(), count, "{dbs:?}");
        assert_eq!(roles.len(), count, "{roles:?}");
        for (db, owner, admin) in [("postgres", "postgres", true), ("appdb", "app", false)].into_iter().take(count) {
            assert!(
                dbs.iter().any(|r| r["name"] == db && r["owner"] == owner && r["size"].as_u64().unwrap() > 0),
                "{dbs:?}"
            );
            assert!(roles.contains(&json!({"name":owner,"login":true,"superuser":admin})), "{roles:?}");
        }
    };
    check(false);
    let role = json!({"name":"app", "password":FIRST});
    action(h, "create_role", role.clone());
    refused(h, "create_role", role, "role \"app\" already exists");
    action(h, "create_database", json!({"name":"appdb","owner":"app"}));
    let login = "psql -w -h 127.0.0.1 -U app -Atc 'select current_user' appdb";
    assert_eq!(h.sh(&format!("PGPASSWORD={FIRST} {login}")), "app");
    action(h, "set_password", json!({"row":"app","password":SECOND}));
    check(true);
    assert_eq!(h.sh(&format!("PGPASSWORD={SECOND} {login}")), "app");
    for (command, why) in [
        (format!("PGPASSWORD={FIRST} {login}"), "password authentication failed"),
        (
            "runuser -u nobody -- psql -w -U postgres -Atc 'select current_user' postgres".into(),
            "Peer authentication failed",
        ),
    ] {
        let out = h.command(&["sh", "-c", &command]).output().unwrap();
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && error.contains(why), "{error}");
    }
    refused(h, "drop_role", json!({"row":"app"}), "owner of database appdb");
    action(h, "drop_database", json!({"row":"appdb"}));
    action(h, "drop_role", json!({"row":"app"}));
    refused(h, "drop_database", json!({"row":"postgres"}), "cannot be deleted here");
    check(false);
}

fn no_passwords(h: &Host) {
    h.sh(&format!(
        "journalctl -a --no-pager >/tmp/journal
         if grep -arlF -e {REDIS_PASSWORD} -e {FIRST} -e {SECOND} /tmp/journal /var/log /var/lib /opt/rokan-agent; then exit 1; else test $? = 1; fi"
    ));
}

#[test]
#[ignore = "scripts/e2e.sh --run e2e_official_real"]
fn e2e_official_real() {
    use PluginStep::*;
    let image = std::env::var("ROKAN_E2E_IMAGE").unwrap();
    let debian = matches!(image.as_str(), "12" | "13");
    let arch = image == "arch";
    let (cache, cli, log) = match image.as_str() {
        "12" | "13" => ("redis-server", "redis-cli", "/var/log/redis/redis-server.log"),
        "rocky10" => ("valkey", "valkey-cli", "/var/log/valkey/valkey.log"),
        "arch" => ("valkey", "valkey-cli", "valkey.service"),
        _ => panic!("{image}"),
    };
    let pg = if image == "rocky10" { "postgresql-server" } else { "postgresql" };
    for (id, package, unit) in [("postgresql", pg, "postgresql.service".into()), ("redis", cache, format!("{cache}.service"))] {
        println!("== {id}: install {package}");
        let h = Host::new(id, PluginSource::Official);
        let bytes = official(id);
        let mut expected = &[Prepare, Packages, Install, Services][..];
        if arch && id == "postgresql" && h.holds("pacman -Qu") {
            h.install(&bytes).unwrap();
            let (steps, state, failure) = h.done();
            assert_eq!(steps, [Prepare, Packages]);
            assert_eq!(state, Some(PluginState::InstallFailed));
            assert_eq!(
                failure.unwrap().cause,
                PluginCause::Package {
                    failure: InstallFailure::UpgradeRequired
                }
            );
            println!("== partial upgrade refused, upgrading Arch");
            h.sh("pacman -Su --noconfirm");
            h.retry().unwrap();
            expected = &expected[1..];
        } else {
            h.install(&bytes).unwrap();
        }
        assert_eq!(h.succeeds(Some(PluginState::Installed)), expected);
        let plugin = h.plugin();
        assert_eq!(plugin.id, id);
        assert_eq!(plugin.added, [package]);
        let current = plugin.current.unwrap();
        assert!(current.scripts_ok && current.source == PluginSource::Official && !current.version.is_empty());
        assert_eq!(h.sh(&format!("systemctl is-active {unit}; systemctl is-enabled {unit}")), "active\nenabled");
        println!("== {id}: queries and actions");
        if id == "redis" {
            redis(&h, &unit, cli, log, arch);
        } else {
            postgresql(&h, debian);
        }
        no_passwords(&h);
        println!("== {id}: uninstall");
        h.uninstall([true; 3]).unwrap();
        assert_eq!(h.succeeds(None), [StopServices, Uninstall, RemovePackages, Remove]);
        valkey_files(&h, false);
        if arch && id == "redis" {
            assert_eq!(h.sh("stat -c '%a %U:%G' /etc/valkey"), "755 root:valkey");
        }
        assert!(h.ask::<Vec<InstalledPlugin>>("manage.plugin_list", Value::Null).unwrap().is_empty());
        let load = h.sh(&format!("systemctl show -p LoadState --value {unit}"));
        if arch || load != "not-found" {
            assert_eq!(h.sh(&format!("systemctl is-active {unit} || test $? = 3")), "inactive");
            assert_eq!(h.sh(&format!("systemctl is-enabled {unit} || test $? = 1")), "disabled");
        }
        if debian {
            let status = h.sh(&format!("dpkg-query -W -f '${{db:Status-Abbrev}}' {package} 2>/dev/null || test $? = 1"));
            assert!(matches!(status.as_str(), "" | "rc"), "{package}: {status}");
        } else {
            let (query, missing) = if arch {
                ("pacman -Q", format!("error: package '{package}' was not found"))
            } else {
                ("rpm -q", format!("package {package} is not installed"))
            };
            assert_eq!(h.sh(&format!("LC_ALL=C {query} {package} 2>&1 || test $? = 1")), missing);
        }
        no_passwords(&h);
    }
}
