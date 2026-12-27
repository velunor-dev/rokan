//! scripts/e2e.sh --run e2e_official_real gives each system its own host with access to distribution mirrors and, except
//! Arch, to the plugins' official package sources. On each, the packages of the system come first; what they leave is
//! purged, and the same checks run with `VERSIONS` from the official source, after an attempt with another key. Without
//! signed metadata (Redis on dnf) that attempt gets past the refresh and has to fail at the package.
//! Arch runs under emulation without systemd. The systemctl fixture runs the real servers and tracks enablement,
//! but daemon-reload does nothing, and of the drop-in it applies UMask alone. This cannot prove that systemd reads the
//! drop-in, starts the services at boot or captures their journal entries.

mod plugin_host;

use plugin_host::Host;
use rokan_collect::manage::ManageError;
use rokan_collect::plugins::*;
use rokan_collect::sites::InstallFailure;
use rokan_plugin_core::package;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;

const REDIS_PASSWORD: &str = "e2e-secret-redis";
const FIRST: &str = "e2e-secret-first";
const SECOND: &str = "e2e-secret-second";
const VERSIONS: [(&str, &str); 2] = [("postgresql", "18"), ("redis", "8.10")];
const SOURCES: &str = "find /etc/apt /etc/yum.repos.d /etc/pki /usr/share/keyrings -name '*rokan-*' 2>/dev/null | sort";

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

fn with_foreign_key(id: &str, manager: &str, besides: Option<&str>) -> Vec<u8> {
    let of = |id: &str| {
        let p = package::read(&official(id)).unwrap();
        let key = p.manifest.repository(manager).unwrap().key.clone();
        (p, key)
    };
    let (mut p, key) = of(id);
    let (other, foreign) = of(if id == "redis" { "postgresql" } else { "redis" });
    let foreign = other.files.into_iter().find(|f| f.path == foreign).unwrap();
    let own = &mut p.files.iter_mut().find(|f| f.path == key).unwrap().data;
    let Some(version) = besides else {
        *own = foreign.data;
        return package::write(&p.manifest_json, &p.files);
    };
    own.extend(foreign.data);
    let mut manifest: Value = serde_json::from_slice(&p.manifest_json).unwrap();
    manifest["version"] = version.into();
    package::write(manifest.to_string().as_bytes(), &p.files)
}

fn options(h: &Host, id: &str) -> Vec<PluginOption> {
    let p = package::read(&official(id)).unwrap();
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
    let keys: BTreeMap<_, _> = p
        .manifest
        .sources
        .iter()
        .map(|s| (&s.key, p.files.iter().find(|f| f.path == s.key).unwrap()))
        .collect();
    let keys: BTreeMap<_, _> = keys.into_iter().map(|(path, f)| (path, text(&f.data))).collect();
    let body = json!({ "manifest": text(&p.manifest_json), "keys": keys });
    let reply: PluginOptions = h.ask("manage.plugin_check", body).unwrap();
    reply.options
}

fn missing(h: &Host, manager: &str, package: &str) {
    let query = match manager {
        "apt" => format!("dpkg-query -W -f '${{db:Status-Abbrev}}' {package} 2>/dev/null | grep -v ^.[cn] || true"),
        "dnf" => format!("rpm -q {package} | grep -v 'is not installed' || true"),
        _ => format!("pacman -Q {package} 2>/dev/null || true"),
    };
    assert_eq!(h.sh(&query), "", "{package}");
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

fn postgresql(h: &Host, debian: bool, unit: &str, source: Option<&str>) {
    let version = h.sh("runuser -u postgres -- psql -Atc 'show server_version_num'");
    let major = version.parse::<u32>().unwrap() / 10000;
    assert!(major > 0 && source.is_none_or(|v| v == major.to_string()));
    let units = rows(h, "units");
    if debian {
        assert_eq!(units, [json!({"unit":format!("postgresql@{major}-main.service")})]);
        assert_eq!(one(h, "logs"), json!({"source":format!("/var/log/postgresql/postgresql-{major}-main.log")}));
    } else {
        assert!(units.is_empty());
        assert_eq!(one(h, "logs"), json!({ "source": unit }));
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

fn round(h: &Host, id: &str, image: &str, source: Option<&str>) {
    use PluginStep::*;
    let (debian, arch) = (matches!(image, "12" | "13"), image == "arch");
    let manager = match image {
        "12" | "13" => "apt",
        "rocky10" => "dnf",
        "arch" => "pacman",
        _ => panic!("{image}"),
    };
    let (package, unit, cli, log) = match (id, manager, source) {
        ("postgresql", "dnf", Some(v)) => (format!("postgresql{v}-server"), format!("postgresql-{v}.service"), "", ""),
        ("postgresql", "dnf", None) => ("postgresql-server".into(), "postgresql.service".into(), "", ""),
        ("postgresql", _, Some(v)) => (format!("postgresql-{v}"), "postgresql.service".into(), "", ""),
        ("postgresql", _, None) => ("postgresql".into(), "postgresql.service".into(), "", ""),
        (_, "apt", _) => (
            "redis-server".into(),
            "redis-server.service".into(),
            "redis-cli",
            "/var/log/redis/redis-server.log",
        ),
        (_, "dnf", Some(_)) => ("redis".into(), "redis.service".into(), "redis-cli", "/var/log/redis/redis-server.log"),
        (_, "dnf", None) => ("valkey".into(), "valkey.service".into(), "valkey-cli", "/var/log/valkey/valkey.log"),
        _ => ("valkey".into(), "valkey.service".into(), "valkey-cli", "valkey.service"),
    };
    println!("== {id}: install {package} {}", source.unwrap_or("of the system"));
    let bytes = official(id);
    let mut expected = vec![Prepare, Repository, Packages, Install, Services];
    if source.is_none() {
        expected.remove(1);
    } else {
        let open = options(h, id).into_iter().find(|o| o.source_version.as_deref() == source).unwrap();
        assert_eq!(open.refusal, None);
        h.install_version(&with_foreign_key(id, manager, None), source).unwrap();
        let (steps, state, failure) = h.done();
        let failure = failure.unwrap();
        println!("== {id}: another key: {failure:?}");
        assert_eq!(state, Some(PluginState::InstallFailed));
        assert_eq!(
            failure.cause,
            PluginCause::Package {
                failure: InstallFailure::Signature
            }
        );
        if id == "redis" && manager == "dnf" {
            assert_eq!(steps, [Prepare, Repository, Packages]);
        } else {
            assert_eq!(steps, [Prepare, Repository]);
            assert_eq!(h.sh(SOURCES), "");
        }
        missing(h, manager, &package);
    }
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
        expected.remove(0);
    } else {
        h.install_version(&bytes, source).unwrap();
    }
    assert_eq!(h.succeeds(Some(PluginState::Installed)), expected);
    let plugin = h.plugin();
    assert_eq!(plugin.id, id);
    let mut added = vec![package.clone()];
    if debian && let ("postgresql", Some(v)) = (id, source) {
        added.push(format!("postgresql-{v}-jit"));
    }
    assert_eq!(plugin.added, added);
    let current = plugin.current.unwrap();
    assert!(current.scripts_ok && current.source == PluginSource::Official && !current.version.is_empty());
    assert_eq!(current.source_version.as_deref(), source);
    let files = h.sh(SOURCES);
    let count = match (source, debian) {
        (None, _) => 0,
        (_, true) => 3,
        (_, false) => 2,
    };
    assert_eq!(files.lines().count(), count, "{files}");
    assert_eq!(h.sh(&format!("systemctl is-active {unit}; systemctl is-enabled {unit}")), "active\nenabled");
    println!("== {id}: queries and actions");
    if id == "redis" {
        redis(h, &unit, cli, log, arch);
    } else {
        postgresql(h, debian, &unit, source);
    }
    no_passwords(h);
    println!("== {id}: uninstall");
    h.uninstall([true; 3]).unwrap();
    assert_eq!(h.succeeds(None), [StopServices, Uninstall, RemovePackages, Remove]);
    assert_eq!(h.sh(SOURCES), "");
    valkey_files(h, false);
    if arch && id == "redis" {
        assert_eq!(h.sh("stat -c '%a %U:%G' /etc/valkey"), "755 root:valkey");
    }
    assert!(h.ask::<Vec<InstalledPlugin>>("manage.plugin_list", Value::Null).unwrap().is_empty());
    let load = h.sh(&format!("systemctl show -p LoadState --value {unit}"));
    if arch || load != "not-found" {
        assert_eq!(h.sh(&format!("systemctl is-active {unit} || test $? = 3")), "inactive");
        assert_eq!(h.sh(&format!("systemctl is-enabled {unit} || test $? = 1")), "disabled");
    }
    added.iter().for_each(|package| missing(h, manager, package));
    no_passwords(h);
}

fn a_replaced_key_is_forgotten(h: &Host, version: &str) {
    use PluginStep::*;
    let keys = || h.sh("rpm -q gpg-pubkey --qf '%{VERSION}\\n' | sort");
    h.install_version(&with_foreign_key("redis", "dnf", Some("1.0.0")), Some(version)).unwrap();
    h.succeeds(Some(PluginState::Installed));
    let before = keys();
    h.install(&official("redis")).unwrap();
    assert_eq!(h.succeeds(Some(PluginState::Installed)), [Prepare, Repository, Packages, Update, Switch]);
    let after = keys();
    println!("== redis: keys before {before:?} and after {after:?}");
    for key in ["08b40d20", "b9738825"] {
        assert!(before.contains(key) && !after.contains(key));
    }
    assert!(after.contains("e9392ab4"));
    h.uninstall([true; 3]).unwrap();
    h.succeeds(None);
    assert_eq!(h.sh(SOURCES), "");
}

fn refused_as_installed(h: &Host, id: &str, version: &str) {
    let option = options(h, id).into_iter().find(|o| o.source_version.as_deref() == Some(version)).unwrap();
    assert!(matches!(option.refusal, Some(PluginRefusal::Installed { .. })), "{option:?}");
    println!("== {id}: {version} beside the packages of the system: {option:?}");
}

#[test]
#[ignore = "scripts/e2e.sh --run e2e_official_real"]
fn e2e_official_real() {
    let image = std::env::var("ROKAN_E2E_IMAGE").unwrap();
    if matches!(image.as_str(), "12" | "13") {
        Host::new("", PluginSource::Official).sh("apt-get update && apt-get -y install ca-certificates");
    }
    for (id, version) in VERSIONS {
        let h = Host::new(id, PluginSource::Official);
        round(&h, id, &image, None);
        match image.as_str() {
            "arch" => continue,
            "rocky10" => {
                if id == "postgresql" {
                    h.sh("dnf -y -q remove 'postgresql*'; dnf -y -q install postgresql18-server");
                    refused_as_installed(&h, id, version);
                }
                h.sh("dnf -y -q remove 'postgresql*' 'valkey*'; rm -rf /var/lib/pgsql")
            }
            _ => {
                if id == "postgresql" {
                    refused_as_installed(&h, id, version);
                }
                h.sh("DEBIAN_FRONTEND=noninteractive apt-get -y purge 'postgresql*' 'redis*' libpq5; rm -rf /var/lib/postgresql /etc/postgresql")
            }
        };
        round(&h, id, &image, Some(version));
        if (id, image.as_str()) == ("redis", "rocky10") {
            a_replaced_key_is_forgotten(&h, version);
        }
    }
}
