//! Official package sources of plugins: what each choice answers, the files, and the step in its task, against fake
//! package managers. One fake serves every program and records its arguments in `args`. `$PATH/versions` has the
//! installed packages, a name and a version in each line; `$PATH/candidate` the version that an installation brings.
//! A refresh of one source also records which source files are there; with `$PATH/refuse` it prints that file and fails.
//! `$PATH/recommended` has packages that apt adds to an installation, `$PATH/depends` what a package depends on; dpkg
//! does not remove a package that another needs. `$PATH/signer` is the id of the key that signed every rpm.
//! `$PATH/wait-refresh` holds it, after it marked `$PATH/refreshing`.
//! The keys are blocks of the nginx key file: `KEYS` has three keys and `KEY` the first of them.
use super::plugin_tasks::{
    args, audit, calls, cancel, done, failed, file, host, install_version, installed, listed, reply, result, retry, script, steps, uninstall, until,
};
use super::*;
use crate::manage::plugin::source::{self, files};
use crate::manage::plugin::store;
use crate::manage::repository::RepoTarget;
use rokan_collect::plugins::*;
use rokan_collect::sites::InstallFailure;
use rokan_plugin_core::manifest::Manifest;
use rokan_plugin_core::package::{self, Entry};
use serde_json::{Value, json};

const KEYS: &str = include_str!("fixtures/nginx_signing.key");
const DEBIAN: &str = "ID=debian\nVERSION_ID=\"12\"\nVERSION_CODENAME=bookworm";
const ROCKY: &str = "ID=\"rocky\"\nVERSION_ID=\"9.4\"";
const APT_LIST: &str = "etc/apt/sources.list.d/rokan-redis.list";
const APT: [&str; 3] = ["usr/share/keyrings/rokan-redis.asc", "etc/apt/preferences.d/rokan-redis", APT_LIST];
const REPO: &str = "etc/yum.repos.d/rokan-redis.repo";
const DNF: [&str; 2] = ["etc/pki/rpm-gpg/RPM-GPG-KEY-rokan-redis", REPO];
const REFRESH: &str = "-o Dir::Etc::sourceparts=- -o APT::Get::List-Cleanup=0 --error-on=any\n";

const FAKE: &str = r#"
printf '%s\n' "${0##*/} $*" >> "$PATH/args"
version() {
    while read -r p v; do [ "$p" != "$1" ] || { echo "$v"; return 0; }; done < "$PATH/versions"
    return 1
}
refresh() {
    for f in "$PATH"/etc/apt/sources.list.d/rokan* "$PATH"/etc/yum.repos.d/rokan*; do [ ! -e "$f" ] || echo "with ${f##*/}" >> "$PATH/args"; done
    : > "$PATH/refreshing"
    while [ -e "$PATH/wait-refresh" ]; do /bin/sleep 0.03; done
    [ ! -e "$PATH/refuse" ] || { /bin/cat "$PATH/refuse"; exit 100; }
    exit 0
}
drop() {
    for gone in "$@"; do
        while read -r p v; do [ "$p" = "$gone" ] || echo "$p $v"; done < "$PATH/versions" > "$PATH/left"
        /bin/mv "$PATH/left" "$PATH/versions"
    done
    exit 0
}
depends() {
    while read -r p d; do [ "$p" != "$1" ] || echo "$d"; done < "$PATH/depends"
}
case "${0##*/} $1 $2" in
'dpkg-query -W -f=${db:Status-Status}\t${Package}\t${Depends}\n')
    shift 2
    while read -r p v; do
        for pattern in "$@"; do
            case "$p" in $pattern) printf 'installed\t%s\t%s\n' "$p" "$(depends "$p")"; break ;; esac
        done
    done < "$PATH/versions"
    exit 1 ;;
'rpm -q --qf')
    case "$3" in *pgpsig*)
        read -r id < "$PATH/signer"
        printf 'RSA/SHA256, Wed May 21 13:18:25 2025, Key ID %s\n(none)\n(none)\n(none)\n' "$id"; exit 0 ;;
    esac
    version "$4"; exit ;;
"dpkg --no-act --remove")
    shift 2
    while read -r p v; do
        case " $* " in *" $p "*) continue ;; esac
        for gone in "$@"; do
            case " $(depends "$p") " in *" $gone "*) echo "dpkg: dependency problems prevent removal of $gone: $p depends on $gone."; exit 1 ;; esac
        done
    done < "$PATH/versions"
    exit 0 ;;
"dpkg-query -W -f=\${db:Status-Abbrev}")
    version "$3" > /dev/null && printf 'ii ' && exit 0
    echo "dpkg-query: no packages found matching $3" >&2; exit 1 ;;
"dpkg-query -W "*) version "$3"; exit ;;
"rpm -q "*) version "$2" > /dev/null && exit 0; echo "package $2 is not installed"; exit 1 ;;
"rpm -e --allmatches") drop "$3" ;;
"rpm -e "*) shift; drop "$@" ;;
"dpkg --remove "*) shift; drop "$@" ;;
"apt-get update -o" | "dnf -y makecache") refresh ;;
"apt-get update "*) exit 0 ;;
"apt-cache policy "*) read -r v < "$PATH/candidate"; printf '%s:\n  Installed: (none)\n  Candidate: %s\n' "$2" "$v"; exit 0 ;;
"dnf -q repoquery") read -r v < "$PATH/candidate"; v=${v#*:}; echo "${v%%-*}"; exit 0 ;;
esac
read -r v < "$PATH/candidate"
for p in "$@"; do
    case "$p" in -* | install | *::*) continue ;; esac
    echo "$p $v" >> "$PATH/versions"
done
[ "${0##*/}" != apt-get ] || /bin/cat "$PATH/recommended" >> "$PATH/versions""#;

fn key() -> &'static str {
    KEYS.split_inclusive("-----END PGP PUBLIC KEY BLOCK-----").next().unwrap()
}

fn prepared(f: Fixture, os: &str) -> Fixture {
    let programs: &[&str] = if os == ROCKY {
        &["dnf", "rpm"]
    } else {
        &["apt-get", "apt-cache", "dpkg", "dpkg-query"]
    };
    for name in ["apt-get", "apt-cache", "dpkg", "dpkg-query"] {
        fs::remove_file(f.dir.path().join(name)).unwrap();
    }
    for name in programs {
        fake(&f.dir, name, FAKE);
    }
    fs::create_dir_all(f.dir.path().join("etc")).unwrap();
    file(&f, "etc/os-release", os);
    for name in ["versions", "recommended", "depends"] {
        file(&f, name, "");
    }
    let signer = crate::manage::nginx::pgp::key_ids(key()).unwrap().remove(0);
    file(&f, "signer", &format!("{signer}\n"));
    file(&f, "candidate", "6:8.10.2-1rl1~bookworm1\n");
    f
}

fn machine(os: &str) -> Fixture {
    prepared(host(), os)
}

fn redis(version: &str) -> Value {
    json!({
        "api": 1, "id": "redis", "version": version, "name": {"en": "Redis"}, "summary": {"en": "Redis"}, "author": "Rokan", "agent": "0.1.1",
        "packages": {"apt": ["redis-server"], "dnf": ["valkey"]},
        "services": [{"unit": {"apt": "redis-server.service", "dnf": "valkey.service"}}],
        "sources": [
            {
                "manager": "apt", "url": "https://packages.redis.io/deb", "suite": "{release}", "component": "main", "key": "apt.asc",
                "packages": ["redis-server"], "take": ["redis", "redis-server", "redis-sentinel", "redis-tools"], "pin": "6:{version}.*",
                "releases": {"bookworm": ["8.10", "8.8", "8.1"], "trixie": ["8.12"]}
            },
            {
                "manager": "dnf", "url": "https://packages.redis.io/rpm/rockylinux{release}", "key": "dnf.asc",
                "packages": ["redis"], "take": ["redis-{version}.*"], "services": ["redis.service"], "releases": {"9": ["8.10", "8.8"]}
            }
        ]
    })
}

fn postgresql() -> Value {
    json!({
        "api": 1, "id": "postgresql", "version": "1.1.0", "name": {"en": "PostgreSQL"}, "summary": {"en": "PostgreSQL"}, "author": "Rokan",
        "agent": "0.1.1", "packages": {"apt": ["postgresql"], "dnf": ["postgresql-server"]},
        "sources": [
            {
                "manager": "apt", "url": "https://apt.postgresql.org/pub/repos/apt", "suite": "{release}-pgdg", "component": "main", "key": "apt.asc",
                "packages": ["postgresql-{version}"], "take": ["postgresql-{version}", "postgresql-{version}-*", "libpq5"],
                "releases": {"bookworm": ["18", "17", "9"]}
            },
            {
                "manager": "dnf", "url": "https://download.postgresql.org/pub/repos/yum/{version}/redhat/rhel-{release}-$basearch", "key": "dnf.asc",
                "signed_metadata": true, "packages": ["postgresql{version}-server"], "take": ["postgresql{version}*"],
                "releases": {"9": ["18", "17"]}
            }
        ]
    })
}

fn packed(manifest: &Value, key: &str) -> Vec<u8> {
    let entry = |path: &str, data: &str| Entry {
        path: path.into(),
        executable: false,
        data: data.into(),
    };
    package::write(
        manifest.to_string().as_bytes(),
        &[entry("apt.asc", key), entry("dnf.asc", key), entry("server.js", "export function install() {}")],
    )
}

fn asked(manifest: &str) -> String {
    json!({"manifest": manifest, "keys": {"apt.asc": KEYS, "dnf.asc": KEYS}}).to_string()
}

fn parsed(manifest: &Value) -> Manifest {
    let m = Manifest::from_json(manifest.to_string().as_bytes()).unwrap();
    assert_eq!(m.validate(), Vec::<String>::new());
    m
}

fn read(f: &Fixture, name: &str) -> Option<String> {
    fs::read_to_string(f.dir.path().join(name)).ok()
}

fn put(f: &Fixture, name: &str, text: &str) {
    fs::create_dir_all(f.dir.path().join(name).parent().unwrap()).unwrap();
    file(f, name, text);
}

fn present(f: &Fixture, names: &[&str]) -> Vec<bool> {
    names.iter().map(|name| f.dir.path().join(name).exists()).collect()
}

fn refused(refusal: PluginRefusal) -> ManageError {
    ManageError::Plugin {
        fault: PluginFault::Refused { refusal },
    }
}

fn refusal(state: PluginState, failure: InstallFailure) -> PluginChunk {
    of_redis(failed(state, PluginStep::Repository, PluginCause::Package { failure }))
}

fn of_redis(mut chunk: PluginChunk) -> PluginChunk {
    if let PluginChunk::Done { id, .. } = &mut chunk {
        *id = "redis".into();
    }
    chunk
}

fn at(f: &Fixture, state: PluginState, step: PluginStep) {
    let p = &f.server.manager.plugins;
    let mut s = store::load(p, "redis").unwrap().unwrap().stored;
    (s.state, s.step, s.failure) = (state, Some(step), None);
    store::save(p, &s).unwrap();
}

fn begins(f: &Fixture, bytes: &[u8], version: Option<&str>) {
    install_version(f, bytes, version).unwrap();
    assert_eq!(done(f), of_redis(installed(PluginTask::Install)));
}

#[test]
fn source_files_are_fixed_text() {
    let apt = RepoTarget::Apt {
        distro: "debian",
        codename: "bookworm".into(),
    };
    let dnf = RepoTarget::Dnf {
        major: "9".into(),
        arch: "x86_64".into(),
    };
    for (manifest, version, target, expected) in [
        (
            redis("1.1.0"),
            "8.10",
            &apt,
            vec![
                ("/usr/share/keyrings/rokan-redis.asc", "key"),
                (
                    "/etc/apt/preferences.d/rokan-redis",
                    "Package: *\nPin: origin packages.redis.io\nPin-Priority: 1\n\n\
                     Package: redis redis-server redis-sentinel redis-tools\nPin: version 6:8.10.*\nPin-Priority: 900\n",
                ),
                (
                    "/etc/apt/sources.list.d/rokan-redis.list",
                    "deb [signed-by=/usr/share/keyrings/rokan-redis.asc] https://packages.redis.io/deb bookworm main\n",
                ),
            ],
        ),
        (
            postgresql(),
            "17",
            &apt,
            vec![
                ("/usr/share/keyrings/rokan-postgresql.asc", "key"),
                (
                    "/etc/apt/preferences.d/rokan-postgresql",
                    "Package: *\nPin: origin apt.postgresql.org\nPin-Priority: 1\n\n\
                     Package: postgresql-17 postgresql-17-* libpq5\nPin: origin apt.postgresql.org\nPin-Priority: 900\n",
                ),
                (
                    "/etc/apt/sources.list.d/rokan-postgresql.list",
                    "deb [signed-by=/usr/share/keyrings/rokan-postgresql.asc] https://apt.postgresql.org/pub/repos/apt bookworm-pgdg main\n",
                ),
            ],
        ),
        (
            redis("1.1.0"),
            "8.10",
            &dnf,
            vec![
                ("/etc/pki/rpm-gpg/RPM-GPG-KEY-rokan-redis", "key"),
                (
                    "/etc/yum.repos.d/rokan-redis.repo",
                    "[rokan-redis]\nname=rokan-redis\nbaseurl=https://packages.redis.io/rpm/rockylinux9\nenabled=1\npriority=1\ngpgcheck=1\nrepo_gpgcheck=0\n\
                     gpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-rokan-redis\nmodule_hotfixes=true\nincludepkgs=redis-8.10.*\n",
                ),
            ],
        ),
        (
            postgresql(),
            "18",
            &dnf,
            vec![
                ("/etc/pki/rpm-gpg/RPM-GPG-KEY-rokan-postgresql", "key"),
                (
                    "/etc/yum.repos.d/rokan-postgresql.repo",
                    "[rokan-postgresql]\nname=rokan-postgresql\n\
                     baseurl=https://download.postgresql.org/pub/repos/yum/18/redhat/rhel-9-$basearch\nenabled=1\npriority=1\ngpgcheck=1\nrepo_gpgcheck=1\n\
                     gpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-rokan-postgresql\nmodule_hotfixes=true\nincludepkgs=postgresql18*\n",
                ),
            ],
        ),
    ] {
        let m = parsed(&manifest);
        let source = m.repository(if matches!(target, RepoTarget::Apt { .. }) { "apt" } else { "dnf" }).unwrap();
        let made = files(Path::new("/etc"), &m.id, source, b"key".to_vec(), version, target);
        let made: Vec<_> = made
            .iter()
            .map(|(path, text)| (path.to_str().unwrap(), std::str::from_utf8(text).unwrap()))
            .collect();
        assert_eq!(made, expected);
    }
}

#[test]
fn every_choice_says_why_not() {
    use PluginRefusal::*;
    let have = |name: &str, version: &str| {
        Some(Installed {
            name: name.into(),
            version: version.into(),
        })
    };
    let arch = std::env::consts::ARCH;
    let user_pgdg = format!("[pgdg17]\nbaseurl=https://download.postgresql.org/pub/repos/yum/17/redhat/rhel-$releasever-{arch}/\n");
    let same = "/etc/apt/sources.list.d/pgdg.list";
    let kept = "/etc/apt/sources.list.d/rokan-redis.list";
    let ours = "deb [signed-by=/usr/share/keyrings/rokan-redis.asc] https://packages.redis.io/deb bookworm main\n";
    let pin = "Package: *\nPin: origin packages.redis.io\nPin-Priority: 1\n\n\
               Package: redis redis-server redis-sentinel redis-tools\nPin: version 6:8.8.*\nPin-Priority: 900\n";
    type Case<'a> = (
        &'a str,
        Value,
        &'a str,
        &'a str,
        Vec<(&'a str, &'a str)>,
        Vec<(Option<&'a str>, Option<PluginRefusal>)>,
    );
    let cases: Vec<Case> = vec![
        (
            "a clean host, and a version of another release",
            redis("1.1.0"),
            DEBIAN,
            "",
            vec![],
            vec![
                (None, None),
                (Some("8.12"), Some(Release)),
                (Some("8.10"), None),
                (Some("8.8"), None),
                (Some("8.1"), None),
            ],
        ),
        (
            "a distribution without the source",
            redis("1.1.0"),
            "ID=linuxmint\nVERSION_CODENAME=bookworm",
            "",
            vec![],
            vec![
                (None, None),
                (Some("8.12"), Some(Release)),
                (Some("8.10"), Some(Release)),
                (Some("8.8"), Some(Release)),
                (Some("8.1"), Some(Release)),
            ],
        ),
        (
            "PostgreSQL 17 from a source the user added",
            postgresql(),
            DEBIAN,
            "postgresql-17 17.6-1.pgdg12+1\n",
            vec![(same, "deb https://apt.postgresql.org/pub/repos/apt bookworm-pgdg main\n")],
            vec![
                (None, have("postgresql-17", "17.6")),
                (Some("18"), have("postgresql-17", "17.6")),
                (Some("17"), None),
                (Some("9"), have("postgresql-17", "17.6")),
            ],
        ),
        (
            "PostgreSQL of the distribution with its version package",
            postgresql(),
            DEBIAN,
            "postgresql 17+278\npostgresql-17 17.6-0+deb13u1\n",
            vec![],
            vec![
                (None, None),
                (Some("18"), have("postgresql", "17")),
                (Some("17"), None),
                (Some("9"), have("postgresql", "17")),
            ],
        ),
        (
            "Redis of the distribution under the same name",
            redis("1.1.0"),
            DEBIAN,
            "redis-server 5:7.0.15-1~deb12u5\n",
            vec![],
            vec![
                (None, None),
                (Some("8.12"), Some(Release)),
                (Some("8.10"), have("redis-server", "7.0.15")),
                (Some("8.8"), have("redis-server", "7.0.15")),
                (Some("8.1"), have("redis-server", "7.0.15")),
            ],
        ),
        (
            "8.10 is not a version of 8.1, and a source that was left names the choice",
            redis("1.1.0"),
            DEBIAN,
            "redis-server 6:8.10.2-1rl1~bookworm1\n",
            vec![(kept, ours)],
            vec![
                (None, Some(Kept { path: kept.into() })),
                (Some("8.12"), Some(Release)),
                (Some("8.10"), None),
                (Some("8.8"), have("redis-server", "8.10.2")),
                (Some("8.1"), have("redis-server", "8.10.2")),
            ],
        ),
        (
            "only the files of 8.8 are left",
            redis("1.1.0"),
            DEBIAN,
            "",
            vec![(kept, ours), ("/etc/apt/preferences.d/rokan-redis", pin)],
            vec![
                (None, Some(Kept { path: kept.into() })),
                (Some("8.12"), Some(Release)),
                (
                    Some("8.10"),
                    Some(Kept {
                        path: "/etc/apt/preferences.d/rokan-redis".into(),
                    }),
                ),
                (Some("8.8"), None),
                (
                    Some("8.1"),
                    Some(Kept {
                        path: "/etc/apt/preferences.d/rokan-redis".into(),
                    }),
                ),
            ],
        ),
        (
            "the same source over http, without the software",
            postgresql(),
            DEBIAN,
            "",
            vec![(same, "deb http://apt.postgresql.org/pub/repos/apt/ bookworm-pgdg main\n")],
            vec![
                (None, None),
                (Some("18"), Some(Repository { path: same.into() })),
                (Some("17"), Some(Repository { path: same.into() })),
                (Some("9"), Some(Repository { path: same.into() })),
            ],
        ),
        (
            "a dnf source is its whole address",
            postgresql(),
            ROCKY,
            "",
            vec![("/etc/yum.repos.d/pgdg.repo", &user_pgdg)],
            vec![
                (None, None),
                (Some("18"), None),
                (
                    Some("17"),
                    Some(Repository {
                        path: "/etc/yum.repos.d/pgdg.repo".into(),
                    }),
                ),
                (Some("9"), Some(Release)),
            ],
        ),
        (
            "Valkey where the source has Redis",
            redis("1.1.0"),
            ROCKY,
            "valkey 8.0.7\n",
            vec![],
            vec![
                (None, None),
                (Some("8.12"), Some(Release)),
                (Some("8.10"), have("valkey", "8.0.7")),
                (Some("8.8"), have("valkey", "8.0.7")),
                (Some("8.1"), Some(Release)),
            ],
        ),
    ];
    for (what, manifest, os, versions, foreign, expected) in cases {
        let f = machine(os);
        file(&f, "versions", versions);
        for (path, text) in foreign {
            put(&f, &path[1..], text);
        }
        let reply = f.ask("manage.plugin_check", &asked(&manifest.to_string()));
        let ManageReply::Data { data, .. } = ManageReply::<PluginOptions>::decode(&reply).unwrap() else {
            panic!("{what}: {}", String::from_utf8_lossy(&reply))
        };
        let root = f.dir.path().to_str().unwrap().to_owned();
        let short = |refusal| match refusal {
            Repository { path } => Repository { path: path.replace(&root, "") },
            Kept { path } => Kept { path: path.replace(&root, "") },
            other => other,
        };
        let options: Vec<_> = data.options.into_iter().map(|o| (o.source_version, o.refusal.map(short))).collect();
        let expected: Vec<_> = expected.into_iter().map(|(version, refusal)| (version.map(str::to_owned), refusal)).collect();
        assert_eq!(options, expected, "{what}");
    }
}

#[test]
fn a_package_of_the_same_name_from_the_system_is_another() {
    let f = machine(ROCKY);
    file(&f, "versions", "redis 8.10.2\n");
    let own = read(&f, "signer").unwrap();
    for (signer, refusal) in [
        (own.as_str(), None),
        (
            "5b106c736fedfc85\n",
            Some(PluginRefusal::Installed {
                name: "redis".into(),
                version: "8.10.2".into(),
            }),
        ),
    ] {
        file(&f, "signer", signer);
        let options = source::options(&f.server.manager, &parsed(&redis("1.1.0")), KEYS.as_bytes()).unwrap();
        let chosen = options.into_iter().find(|o| o.source_version.as_deref() == Some("8.10")).unwrap();
        assert_eq!(chosen.refusal, refusal);
    }
    assert!(install_version(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10")).is_err() && listed(&f).is_empty());
    file(&f, "signer", &own);
    begins(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10"));
    assert!(listed(&f)[0].adopted && !args(&f).contains("dnf"));
}

#[test]
fn recommended_packages_that_need_ours_go_with_them() {
    let recommended = "redis-sentinel 6:8.10.2\nredis-tools 6:8.10.2\nredis-extra 1\n";
    let depends = "redis redis-server\nredis-sentinel libc6 (>= 2.34), redis-server (= 6:8.10.2), adduser\nredis-tools libc6\nredis-extra redis-server\n";
    let prepare = |source| {
        let f = machine(DEBIAN);
        file(&f, "recommended", recommended);
        file(&f, "depends", depends);
        begins(&f, &packed(&redis("1.1.0"), KEYS), source);
        f
    };
    assert_eq!(listed(&prepare(None))[0].added, ["redis-server"]);

    let f = prepare(Some("8.10"));
    assert_eq!(listed(&f)[0].added, ["redis-server", "redis-sentinel"]);
    let versions = read(&f, "versions").unwrap();
    file(&f, "versions", &format!("{}redis 6:8.10.2\n", versions.replace("redis-extra 1\n", "")));
    uninstall(&f, "redis", [false, true, true, false]).unwrap();
    let cause = PluginCause::Package {
        failure: InstallFailure::Other,
    };
    assert_eq!(done(&f), of_redis(failed(PluginState::UninstallFailed, PluginStep::RemovePackages, cause)));
    assert!(listed(&f)[0].output.as_ref().unwrap().contains("redis depends on redis-server"));
    assert_eq!(present(&f, &APT), [true; 3]);
    file(&f, "versions", &versions.replace("redis-extra 1\n", ""));
    retry(&f, "redis").unwrap();
    assert!(matches!(
        done(&f),
        PluginChunk::Done {
            state: None,
            failure: None,
            ..
        }
    ));
    assert_eq!(read(&f, "versions").unwrap(), "redis-tools 6:8.10.2\n");
    assert_eq!(present(&f, &APT), [false; 3]);
}

#[test]
fn a_check_refuses_what_cannot_run_here() {
    let f = machine(DEBIAN);
    let check = |manifest: &str| {
        let body = f.ask("manage.plugin_check", &asked(manifest));
        ManageReply::<PluginOptions>::decode(&body).unwrap()
    };
    let mut old = redis("1.1.0");
    old["agent"] = "99.0.0".into();
    let ManageReply::Data { data, .. } = check(&old.to_string()) else { panic!() };
    let reason = PluginUnsupported::AgentVersion { needs: "99.0.0".into() };
    assert_eq!(data.options.len(), 5);
    assert!(
        data.options
            .iter()
            .all(|o| o.refusal == Some(PluginRefusal::Unsupported { reason: reason.clone() }))
    );
    let local = json!({
        "api": 1, "id": "docker-commands", "version": "1.0.0", "name": {"en": "Docker"}, "summary": {"en": "Docker"}, "author": "Rokan", "agent": "0.1.1",
        "commands": [{"name": {"en": "Containers"}, "command": "docker ps"}]
    });
    for manifest in ["{", r#"{"api":1}"#, &local.to_string()] {
        let ManageReply::Error(ManageError::Plugin {
            fault: PluginFault::Package { .. },
        }) = check(manifest)
        else {
            panic!("{manifest}")
        };
    }
    let bytes = package::write(local.to_string().as_bytes(), &[]);
    let Err(ManageError::Plugin {
        fault: PluginFault::Package { message },
    }) = install_version(&f, &bytes, None)
    else {
        panic!()
    };
    assert!(message.contains("user's computer"), "{message}");
    assert!(listed(&f).is_empty() && args(&f).is_empty());
}

#[test]
fn an_install_adds_the_source_before_the_packages() {
    let f = machine(DEBIAN);
    install_version(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10")).unwrap();
    let chunks = result(&f);
    assert_eq!(
        steps(&chunks),
        [
            PluginStep::Prepare,
            PluginStep::Repository,
            PluginStep::Packages,
            PluginStep::Install,
            PluginStep::Services
        ]
    );
    assert_eq!(chunks.last(), Some(&of_redis(installed(PluginTask::Install))));
    let args = args(&f);
    let changes: Vec<&str> = args.lines().filter(|line| !line.starts_with("dpkg-query")).collect();
    let list = f.server.manager.etc.join("apt/sources.list.d/rokan-redis.list");
    assert_eq!(
        changes,
        [
            &format!("apt-get update -o Dir::Etc::sourcelist={} {}", list.display(), REFRESH.trim_end()),
            "with rokan-redis.list",
            "apt-get update --error-on=any",
            "apt-cache policy redis-server",
            "apt-get install -y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold --no-remove -o APT::Cmd::Pattern-Only=true redis-server",
            "systemctl enable --now redis-server.service",
        ]
    );
    assert_eq!(read(&f, APT[0]).unwrap(), KEYS);
    assert_eq!(f.dir.path().join(APT_LIST).metadata().unwrap().permissions().mode() & 0o777, 0o644);
    let plugin = &listed(&f)[0];
    assert_eq!(plugin.current.as_ref().unwrap().source_version.as_deref(), Some("8.10"));
    assert_eq!((plugin.adopted, plugin.added.as_slice()), (false, &["redis-server".to_owned()][..]));
    let sent: Vec<Value> = read(&f, "calls").unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert!(!sent.is_empty() && sent.iter().all(|call| call["ctx"]["source_version"] == "8.10"));
    assert!(audit(&f).contains(&"install repository ok".to_owned()));

    let f = machine(ROCKY);
    begins(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10"));
    let args = self::args(&f);
    assert!(
        args.contains("dnf -y makecache --refresh --repo rokan-redis\nwith rokan-redis.repo\n") && args.ends_with("systemctl enable --now redis.service\n"),
        "{args}"
    );
    assert!(args.contains("dnf install -y --setopt=install_weak_deps=False redis\n"), "{args}");
}

#[test]
fn the_systems_packages_need_no_source_step() {
    let f = machine(DEBIAN);
    install_version(&f, &packed(&redis("1.1.0"), KEYS), None).unwrap();
    assert!(!steps(&result(&f)).contains(&PluginStep::Repository));
    assert_eq!(present(&f, &APT), [false; 3]);
    assert_eq!(listed(&f)[0].current.as_ref().unwrap().source_version, None);
    assert!(!args(&f).contains("apt-cache"));
}

#[test]
fn a_refused_source_leaves_no_files_and_installs_nothing() {
    for (os, files, message, failure) in [
        (
            DEBIAN,
            &APT[..],
            "W: OpenPGP signature verification failed: https://packages.redis.io/deb bookworm InRelease: Sub-process /usr/bin/sqv returned an error code (1), error message is: Missing key 7D18B3118601AE8E7164060C1DAFBC586C45B649, which is needed to verify signature.\nE: The repository 'https://packages.redis.io/deb bookworm InRelease' is not signed.\n",
            InstallFailure::Signature,
        ),
        (
            DEBIAN,
            &APT[..],
            "W: GPG error: The following signatures couldn't be verified because the public key is not available: NO_PUBKEY 1DAFBC586C45B649\nE: The repository is not signed.\n",
            InstallFailure::Signature,
        ),
        (
            ROCKY,
            &DNF[..],
            "Error: Failed to download metadata for repo 'rokan-redis': repomd.xml GPG signature verification error: Signing key not found\n",
            InstallFailure::Signature,
        ),
        (
            ROCKY,
            &DNF[..],
            "Error: Failed to download metadata for repo 'rokan-redis'\n",
            InstallFailure::Other,
        ),
    ] {
        let f = machine(os);
        file(&f, "refuse", message);
        install_version(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10")).unwrap();
        assert_eq!(done(&f), refusal(PluginState::InstallFailed, failure));
        assert_eq!(present(&f, files), vec![false; files.len()]);
        assert_eq!(read(&f, "versions").unwrap(), "");
        assert!(listed(&f)[0].output.as_ref().unwrap().contains(message));
        retry(&f, "redis").unwrap();
        assert_eq!(done(&f), refusal(PluginState::InstallFailed, failure));
        assert_eq!(present(&f, files), vec![false; files.len()]);
        fs::remove_file(f.dir.path().join("refuse")).unwrap();
        retry(&f, "redis").unwrap();
        assert_eq!(done(&f), of_redis(installed(PluginTask::Install)));
        assert_eq!(present(&f, files), vec![true; files.len()]);
    }
}

#[test]
fn a_retry_does_not_take_over_another_version() {
    let f = machine(DEBIAN);
    file(&f, "refuse", "E: x\n");
    install_version(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10")).unwrap();
    done(&f);
    fs::remove_file(f.dir.path().join("refuse")).unwrap();
    file(&f, "versions", "redis-server 5:7.0.15-1~deb12u5\n");
    retry(&f, "redis").unwrap();
    assert_eq!(done(&f), refusal(PluginState::InstallFailed, InstallFailure::Other));
    assert_eq!(present(&f, &APT), [false; 3]);
    let output = listed(&f)[0].output.clone().unwrap();
    assert!(output.contains("redis-server 7.0.15 is installed"), "{output}");
}

#[test]
fn a_file_that_cannot_be_written_takes_the_others_back() {
    let f = machine(DEBIAN);
    let lists = f.dir.path().join("etc/apt/sources.list.d");
    fs::create_dir_all(&lists).unwrap();
    fs::set_permissions(&lists, fs::Permissions::from_mode(0o775)).unwrap();
    install_version(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10")).unwrap();
    assert_eq!(done(&f), refusal(PluginState::InstallFailed, InstallFailure::Other));
    assert_eq!(present(&f, &APT), [false; 3]);
    assert!(!args(&f).contains("apt-get"));
}

#[test]
fn software_that_is_there_is_taken_over_without_a_source() {
    let f = machine(DEBIAN);
    let user = "etc/apt/sources.list.d/redis.list";
    put(&f, user, "deb https://packages.redis.io/deb bookworm main\n");
    file(&f, "versions", "redis-server 6:8.10.2-1rl1~bookworm1\n");
    begins(&f, &packed(&redis("1.1.0"), key()), Some("8.10"));
    let plugin = &listed(&f)[0];
    assert_eq!((plugin.adopted, plugin.added.len()), (true, 0));
    assert_eq!(plugin.current.as_ref().unwrap().source_version.as_deref(), Some("8.10"));
    begins_update(&f, &packed(&redis("1.2.0"), KEYS));
    assert_eq!(present(&f, &APT), [false; 3]);
    uninstall(&f, "redis", [false; 4]).unwrap();
    done(&f);
    assert!(listed(&f).is_empty() && read(&f, user).is_some());
    assert!(!args(&f).contains("apt-get"), "{}", args(&f));
}

fn begins_update(f: &Fixture, bytes: &[u8]) {
    install_version(f, bytes, None).unwrap();
    assert_eq!(done(f), of_redis(installed(PluginTask::Update)));
}

#[test]
fn nothing_is_installed_when_the_source_lost_the_version() {
    for (os, candidate) in [(DEBIAN, "5:7.0.15-1~deb12u5\n"), (ROCKY, "7.2.10-1.el9\n")] {
        let f = machine(os);
        file(&f, "candidate", candidate);
        install_version(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10")).unwrap();
        let cause = PluginCause::Package {
            failure: InstallFailure::Other,
        };
        assert_eq!(done(&f), of_redis(failed(PluginState::InstallFailed, PluginStep::Packages, cause)));
        assert_eq!(read(&f, "versions").unwrap(), "");
        uninstall(&f, "redis", [false; 4]).unwrap();
        done(&f);
        assert_eq!((present(&f, &APT), present(&f, &DNF)), (vec![false; 3], vec![false; 2]));
    }
}

#[test]
fn a_crash_while_adding_leaves_no_source() {
    let f = machine(DEBIAN);
    file(&f, "refuse", "E: x\n");
    install_version(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10")).unwrap();
    done(&f);
    fs::remove_file(f.dir.path().join("refuse")).unwrap();
    let m = &f.server.manager;
    let manifest = parsed(&redis("1.1.0"));
    let target = RepoTarget::Apt {
        distro: "debian",
        codename: "bookworm".into(),
    };
    let made = files(&m.etc, "redis", manifest.repository("apt").unwrap(), KEYS.into(), "8.10", &target);
    for written in 1..=3 {
        for (path, bytes) in &made[..written] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        at(&f, PluginState::Installing, PluginStep::Repository);
        store::recover(m);
        assert_eq!(present(&f, &APT), [false; 3]);
        assert_eq!(listed(&f)[0].state, PluginState::InstallFailed);
    }
    retry(&f, "redis").unwrap();
    assert_eq!(done(&f), of_redis(installed(PluginTask::Install)));
    assert_eq!(present(&f, &APT), [true; 3]);
}

#[test]
fn an_update_replaces_only_what_differs_and_is_unchanged() {
    let f = machine(DEBIAN);
    begins(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10"));
    let list = read(&f, APT_LIST).unwrap();

    let mut dropped = redis("1.2.0");
    dropped["sources"][0]["releases"] = json!({"bookworm": ["8.12"]});
    file(&f, "args", "");
    file(&f, "refuse", "E: offline\n");
    begins_update(&f, &packed(&dropped, KEYS));
    assert!(!args(&f).contains("apt-get"), "{}", args(&f));
    assert_eq!(listed(&f)[0].current.as_ref().unwrap().source_version.as_deref(), Some("8.10"));

    install_version(&f, &packed(&redis("1.3.0"), key()), None).unwrap();
    assert_eq!(
        done(&f),
        of_redis(failed(
            PluginState::UpdateFailed,
            PluginStep::Repository,
            PluginCause::Package {
                failure: InstallFailure::Other
            }
        ))
    );
    assert_eq!((read(&f, APT[0]).unwrap().as_str(), read(&f, APT_LIST).unwrap()), (KEYS, list));
    fs::remove_file(f.dir.path().join("refuse")).unwrap();
    retry(&f, "redis").unwrap();
    assert_eq!(done(&f), of_redis(installed(PluginTask::Update)));
    assert_eq!(read(&f, APT[0]).unwrap(), key());

    let mirror = "deb [signed-by=/usr/share/keyrings/rokan-redis.asc] https://mirror.example.com/redis bookworm main\n";
    put(&f, APT_LIST, mirror);
    let mut moved = redis("1.4.0");
    moved["sources"][0]["component"] = "extra".into();
    install_version(&f, &packed(&moved, KEYS), None).unwrap();
    let chunks = result(&f);
    assert_eq!(chunks.last(), Some(&of_redis(installed(PluginTask::Update))));
    let said = |c: &PluginChunk| matches!(c, PluginChunk::Output { text } if text.contains("rokan-redis.list was changed on this host and stays as it is."));
    assert!(chunks.iter().any(said), "{chunks:?}");
    assert_eq!((read(&f, APT[0]).unwrap().as_str(), read(&f, APT_LIST).unwrap().as_str()), (KEYS, mirror));
}

#[test]
fn a_crash_while_replacing_puts_the_old_source_back() {
    let f = machine(DEBIAN);
    begins(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10"));
    file(&f, "js-fail-update", "migration failed");
    install_version(&f, &packed(&redis("1.2.0"), key()), None).unwrap();
    done(&f);
    assert_eq!(read(&f, APT[0]).unwrap(), key(), "a later step keeps the source it was given");
    at(&f, PluginState::Updating, PluginStep::Repository);
    store::recover(&f.server.manager);
    assert_eq!(read(&f, APT[0]).unwrap(), KEYS);
    assert_eq!(present(&f, &APT), [true; 3]);
    fs::remove_file(f.dir.path().join("js-fail-update")).unwrap();
    retry(&f, "redis").unwrap();
    assert_eq!(done(&f), of_redis(installed(PluginTask::Update)));
    assert_eq!(read(&f, APT[0]).unwrap(), key());
}

#[test]
fn a_package_that_follows_a_failed_one_still_knows_its_files() {
    for current in [false, true] {
        let f = machine(DEBIAN);
        if current {
            begins(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10"));
        }
        file(&f, if current { "js-fail-update" } else { "js-fail-install" }, "no");
        install_version(&f, &packed(&redis("1.2.0"), key()), Some("8.10")).unwrap();
        done(&f);
        assert_eq!(read(&f, APT[0]).unwrap(), key());
        fs::remove_file(f.dir.path().join(if current { "js-fail-update" } else { "js-fail-install" })).unwrap();
        let second = &KEYS[key().len()..].trim_start();
        install_version(&f, &packed(&redis("1.3.0"), second), None).unwrap();
        let task = if current { PluginTask::Update } else { PluginTask::Install };
        assert_eq!(done(&f), of_redis(installed(task)));
        assert_eq!(read(&f, APT[0]).unwrap(), *second);
    }
}

#[test]
fn rpm_forgets_a_replaced_key() {
    let f = machine(ROCKY);
    begins(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10"));
    let names: Vec<String> = crate::manage::nginx::repo::FINGERPRINTS
        .iter()
        .map(|key| format!("gpg-pubkey-{}", key[32..].to_lowercase()))
        .collect();
    let first = crate::manage::nginx::pgp::fingerprints(key()).unwrap()[0];
    let kept = format!("gpg-pubkey-{}", hex::encode(&first[16..]));
    let imported: Vec<&String> = names.iter().filter(|name| **name != kept).take(1).chain([&kept]).collect();
    let mut versions = read(&f, "versions").unwrap();
    imported.iter().for_each(|name| versions.push_str(&format!("{name} 1\n")));
    file(&f, "versions", &versions);
    begins_update(&f, &packed(&redis("1.2.0"), key()));
    let left = read(&f, "versions").unwrap();
    assert!(left.contains(&kept) && !left.contains(imported[0].as_str()), "{left}");
    assert_eq!(args(&f).matches("rpm -e").count(), 1, "a key that was never imported is no error");
}

#[test]
fn the_choice_of_an_installed_plugin_stays() {
    let f = machine(DEBIAN);
    assert_eq!(
        install_version(&f, &packed(&redis("1.1.0"), KEYS), Some("8.12")),
        Err(refused(PluginRefusal::Release))
    );
    assert!(listed(&f).is_empty() && !f.server.manager.plugins.root.join("redis").exists());
    begins(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10"));
    let changed = ManageError::Plugin {
        fault: PluginFault::State {
            state: Some(PluginState::Installed),
        },
    };
    assert_eq!(install_version(&f, &packed(&redis("1.2.0"), KEYS), Some("8.8")), Err(changed));
    let mut without = redis("1.2.0");
    without["sources"].as_array_mut().unwrap().remove(0);
    let bytes = package::write(
        without.to_string().as_bytes(),
        &[Entry {
            path: "dnf.asc".into(),
            executable: false,
            data: KEYS.into(),
        }],
    );
    assert_eq!(install_version(&f, &bytes, None), Err(refused(PluginRefusal::Release)));
    assert_eq!(listed(&f)[0].state, PluginState::Installed);
}

#[test]
fn uninstall_takes_the_source_with_the_software() {
    let bytes = packed(&redis("1.1.0"), KEYS);
    for (os, files) in [(DEBIAN, &APT[..]), (ROCKY, &DNF[..])] {
        for remove in [true, false] {
            let f = machine(os);
            begins(&f, &bytes, Some("8.10"));
            uninstall(&f, "redis", [false, remove, true, false]).unwrap();
            assert!(matches!(
                done(&f),
                PluginChunk::Done {
                    state: None,
                    failure: None,
                    ..
                }
            ));
            assert_eq!(present(&f, files), vec![!remove; files.len()]);
            if !remove {
                let options = source::options(&f.server.manager, &parsed(&redis("1.1.0")), KEYS.as_bytes()).unwrap();
                let open: Vec<_> = options.iter().filter(|o| o.refusal.is_none()).map(|o| o.source_version.as_deref()).collect();
                assert_eq!(open, [Some("8.10")]);
                begins(&f, &bytes, Some("8.10"));
                assert!(listed(&f)[0].adopted);
            }
        }
    }
}

#[test]
fn a_refresh_is_not_cancelled() {
    let f = machine(DEBIAN);
    file(&f, "wait-refresh", "");
    install_version(&f, &packed(&redis("1.1.0"), KEYS), Some("8.10")).unwrap();
    until(&f, "refreshing");
    assert_eq!(cancel(&f), Err(ManageError::Busy));
    fs::remove_file(f.dir.path().join("wait-refresh")).unwrap();
    assert_eq!(done(&f), of_redis(installed(PluginTask::Install)));
    file(&f, "js-fail-uninstall", "no");
    uninstall(&f, "redis", [false; 4]).unwrap();
    let cause = script(ScriptErrorKind::Fail, "no");
    assert_eq!(done(&f), of_redis(failed(PluginState::UninstallFailed, PluginStep::Uninstall, cause)));
    assert!(calls(&f).contains(&"uninstall".to_owned()) && reply(&f.ask("manage.plugin_list", "")).is_ok());
}
