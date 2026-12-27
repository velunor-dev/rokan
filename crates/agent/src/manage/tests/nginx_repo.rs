//! Route only HTTP transport to a loopback fixture. Repository files keep the public base URL.
use super::*;
use crate::manage::{
    job::Output,
    nginx::{
        pgp,
        repo::{self, Prepared, RepoTarget},
    },
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rokan_collect::sites::{InstallChunk, InstallFailure, InstallNote, PackageSource};
use std::net::TcpListener;

const KEY: &str = include_str!("fixtures/nginx_signing.key");
const DEBIAN: &str = "ID=debian\nVERSION_ID=\"12\"\nVERSION_CODENAME=bookworm";
const ROCKY: &str = "ID=\"rocky\"\nVERSION_ID=\"9.4\"";
const LIST: &str = "etc/apt/sources.list.d/nginx.list";
const PIN: &str = "etc/apt/preferences.d/99nginx";
const KEYRING: &str = "usr/share/keyrings/nginx-archive-keyring.gpg";
const RELEASE: &str = "/packages/debian/dists/bookworm/Release";

fn host(os: &str) -> Fixture {
    let f = Fixture::new();
    fs::create_dir_all(&f.server.manager.etc).unwrap();
    fs::write(f.server.manager.etc.join("os-release"), os).unwrap();
    fake(&f.dir, if os == ROCKY { "dnf" } else { "apt-get" }, "exit 0");
    f
}

fn serve(f: &mut Fixture, path: String, key: Option<String>) -> std::thread::JoinHandle<()> {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    f.server_mut().manager.probe_port = socket.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let reply = |path: &str, status: u16, body: &str| {
            let mut conn = BufReader::new(socket.accept().unwrap().0);
            let mut line = String::new();
            conn.read_line(&mut line).unwrap();
            assert_eq!(line.split_whitespace().nth(1), Some(path));
            for header in conn.by_ref().lines() {
                if header.unwrap().is_empty() {
                    break;
                }
            }
            // In one write: the client can hang up on an error status without reading the body.
            let reply = format!("HTTP/1.1 {status} OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            conn.get_mut().write_all(reply.as_bytes()).unwrap();
        };
        reply(&path, if key.is_some() { 200 } else { 404 }, "");
        if let Some(key) = key {
            reply("/keys/nginx_signing.key", 200, &key);
        }
    })
}

fn prepare(f: &Fixture) -> Result<Prepared, InstallFailure> {
    repo::prepare(&f.server.manager, &Output::default())
}

fn no_files(f: &Fixture) {
    for name in [LIST, PIN, KEYRING, "etc/yum.repos.d/nginx.repo", "etc/pki/rpm-gpg/RPM-GPG-KEY-nginx"] {
        assert!(!f.dir.path().join(name).exists(), "{name}");
    }
}

#[test]
fn fingerprint_of_known_key() {
    let keys = pgp::fingerprints(KEY).unwrap();
    assert_eq!(keys.len(), repo::FINGERPRINTS.len());
    for key in keys {
        assert!(repo::FINGERPRINTS.contains(&hex::encode_upper(key).as_str()));
    }
}

#[test]
fn key_ids_name_subkeys_too() {
    let mut bytes = pgp::dearmor(KEY.split_inclusive("-----END PGP PUBLIC KEY BLOCK-----").next().unwrap()).unwrap();
    assert_eq!(bytes[0], 0x99, "an old packet with a length of two bytes");
    let mut sub = bytes[..3 + usize::from(u16::from_be_bytes([bytes[1], bytes[2]]))].to_vec();
    sub[0] = 0xb9;
    sub[6] ^= 1;
    let primary = pgp::fingerprints(&armor(&bytes)).unwrap();
    bytes.extend(&sub);
    assert_eq!(pgp::fingerprints(&armor(&bytes)).unwrap(), primary);
    let ids = pgp::key_ids(&armor(&bytes)).unwrap();
    sub[0] = 0x99;
    let subkey = pgp::fingerprints(&armor(&sub)).unwrap();
    assert_eq!(ids, [primary, subkey].map(|key| hex::encode(&key[0][12..])));
}

fn armor(bytes: &[u8]) -> String {
    format!(
        "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\n{}\n-----END PGP PUBLIC KEY BLOCK-----\n",
        STANDARD.encode(bytes)
    )
}

#[test]
fn rejects_invalid_packets() {
    for packet in [&[][..], &[0xc6, 1, 5], &[0xc6, 4, 4], &[0xc6, 255, 255, 255, 255, 255], &[0xce, 1, 4]] {
        assert_eq!(pgp::fingerprints(&armor(packet)), Err(ManageError::Invalid));
    }
    assert!(pgp::fingerprints(&format!("{KEY}garbage")).is_err());
}

#[test]
fn foreign_key_aborts_without_writes() {
    let mut f = host(DEBIAN);
    let mut foreign = pgp::dearmor(KEY.split_inclusive("-----END PGP PUBLIC KEY BLOCK-----").next().unwrap()).unwrap();
    foreign[6] ^= 1;
    let mixed = format!("{KEY}{}", armor(&foreign));
    assert_eq!(pgp::fingerprints(&mixed).unwrap().len(), 4);
    let server = serve(&mut f, RELEASE.into(), Some(mixed));
    assert!(prepare(&f).is_err());
    server.join().unwrap();
    no_files(&f);
}

#[test]
fn apt_repo_files() {
    let mut f = host(DEBIAN);
    let server = serve(&mut f, RELEASE.into(), Some(KEY.into()));
    assert_eq!(prepare(&f), Ok(Prepared::Official));
    server.join().unwrap();
    let root = f.dir.path();
    assert_eq!(
        fs::read_to_string(root.join(LIST)).unwrap(),
        "deb [signed-by=/usr/share/keyrings/nginx-archive-keyring.gpg] https://nginx.org/packages/debian bookworm nginx\n"
    );
    assert_eq!(
        fs::read_to_string(root.join(PIN)).unwrap(),
        "Package: *\nPin: origin nginx.org\nPin: release o=nginx\nPin-Priority: 900\n"
    );
    assert_eq!(fs::read(root.join(KEYRING)).unwrap(), pgp::dearmor(KEY).unwrap());
    assert_eq!(fs::metadata(root.join(KEYRING)).unwrap().permissions().mode() & 0o777, 0o644);
}

#[test]
fn dnf_repo_file() {
    let mut f = host(ROCKY);
    let server = serve(
        &mut f,
        format!("/packages/centos/9/{}/repodata/repomd.xml", std::env::consts::ARCH),
        Some(KEY.into()),
    );
    assert_eq!(prepare(&f), Ok(Prepared::Official));
    server.join().unwrap();
    let text = fs::read_to_string(f.server.manager.etc.join("yum.repos.d/nginx.repo")).unwrap();
    for line in [
        "[nginx-stable]",
        "baseurl=https://nginx.org/packages/centos/$releasever/$basearch/",
        "gpgcheck=1",
        "gpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-nginx",
        "module_hotfixes=true",
    ] {
        assert!(text.lines().any(|l| l == line));
    }
    assert_eq!(fs::read_to_string(f.server.manager.etc.join("pki/rpm-gpg/RPM-GPG-KEY-nginx")).unwrap(), KEY);
}

#[test]
fn unsupported_falls_back() {
    for os in [DEBIAN, "ID=arch", ROCKY] {
        let mut f = host(os);
        let server = match os {
            DEBIAN => Some(serve(&mut f, RELEASE.into(), None)),
            ROCKY => Some(serve(
                &mut f,
                format!("/packages/centos/9/{}/repodata/repomd.xml", std::env::consts::ARCH),
                None,
            )),
            _ => None,
        };
        let output = Output::default();
        assert_eq!(repo::prepare(&f.server.manager, &output), Ok(Prepared::System(InstallNote::RepoUnsupported)));
        if let Some(server) = server {
            server.join().unwrap();
        }
        assert!(output.since(0).contains("nginx.org does not support this system"));
        no_files(&f);
    }
    let mut f = host(DEBIAN);
    f.server_mut().manager.probe_port = 0;
    let output = Output::default();
    assert_eq!(repo::prepare(&f.server.manager, &output), Ok(Prepared::System(InstallNote::RepoUnreachable)));
    assert!(output.since(0).contains("Cannot reach"));
    no_files(&f);
}

#[test]
fn fallback_note_is_structured() {
    for (os, note) in [("ID=arch", InstallNote::RepoUnsupported), (DEBIAN, InstallNote::RepoUnreachable)] {
        let mut f = host(os);
        f.server_mut().manager.probe_port = 0;
        fake(&f.dir, "systemctl", "exit 0");
        packages::start(&f).unwrap();
        let (text, done) = packages::result(&f);
        assert!(text.is_ascii());
        assert!(matches!(done,InstallChunk::Done{notes,failure:None,..} if notes==[note]));
    }
}

#[test]
fn untrusted_key_failure() {
    let mut f = host(DEBIAN);
    let mut bytes = pgp::dearmor(KEY).unwrap();
    bytes[6] ^= 1;
    let server = serve(&mut f, RELEASE.into(), Some(armor(&bytes)));
    packages::start(&f).unwrap();
    assert!(matches!(
        packages::result(&f).1,
        InstallChunk::Done {
            failure: Some(InstallFailure::UntrustedKey),
            ..
        }
    ));
    server.join().unwrap();
    no_files(&f);
}

#[test]
fn existing_user_repo_is_kept() {
    let f = host(DEBIAN);
    let list = f.dir.path().join(LIST);
    fs::create_dir_all(list.parent().unwrap()).unwrap();
    fs::write(&list, "deb [signed-by=/other] https://nginx.org/packages/debian bookworm nginx").unwrap();
    assert_eq!(prepare(&f), Ok(Prepared::Existing));
    assert_eq!(
        fs::read_to_string(list).unwrap(),
        "deb [signed-by=/other] https://nginx.org/packages/debian bookworm nginx"
    );
    assert!(!f.dir.path().join(KEYRING).exists());
}

#[test]
fn source_detection() {
    let f = host(DEBIAN);
    let m = &f.server.manager;
    let source = || repo::source(m, &m.limits);
    assert_eq!(source(), PackageSource::System);
    let list = f.dir.path().join(LIST);
    fs::create_dir_all(list.parent().unwrap()).unwrap();
    fs::write(list, "deb [signed-by=/other] https://nginx.org/packages/debian bookworm nginx").unwrap();
    fake(
        &f.dir,
        "apt-cache",
        r#"test "$*" = "policy nginx" || exit 1
echo ' *** 1.28 900
        900 https://nginx.org/packages/debian bookworm/nginx amd64 Packages'"#,
    );
    assert_eq!(source(), PackageSource::Official);
    fake(
        &f.dir,
        "apt-cache",
        "echo ' *** 1.26 100\n        100 /var/lib/dpkg/status\n     1 900\n        900 https://nginx.org/packages/debian'",
    );
    assert_eq!(source(), PackageSource::System);
    fs::remove_file(f.dir.path().join("apt-get")).unwrap();
    fake(&f.dir, "pacman", "exit 0");
    assert_eq!(source(), PackageSource::System);
    let f = host(ROCKY);
    let m = &f.server.manager;
    fs::create_dir_all(m.etc.join("yum.repos.d")).unwrap();
    fs::write(
        m.etc.join("yum.repos.d/nginx.repo"),
        "[nginx-stable]\nbaseurl=https://nginx.org/packages/centos/$releasever/$basearch/",
    )
    .unwrap();
    fake(
        &f.dir,
        "dnf",
        r#"test "$*" = "-q repoquery --installed --qf %{from_repo} nginx" && echo nginx-stable"#,
    );
    assert_eq!(repo::source(m, &m.limits), PackageSource::Official);
}

#[test]
fn targets() {
    assert_eq!(
        repo::target("ID=ubuntu\nVERSION_CODENAME=noble", "x86_64"),
        Some(RepoTarget::Apt {
            distro: "ubuntu",
            codename: "noble".into()
        })
    );
    for id in ["rhel", "rocky", "almalinux", "centos", "ol"] {
        assert_eq!(
            repo::target(&format!("ID={id}\nVERSION_ID=9.1"), "aarch64"),
            Some(RepoTarget::Dnf {
                major: "9".into(),
                arch: "aarch64".into()
            })
        );
    }
    assert_eq!(repo::target("ID=debian\nVERSION_CODENAME=../../bad", "x86_64"), None);
}

#[test]
fn custom_sources_are_reused() {
    for (path, content) in [
        (
            "etc/apt/sources.list",
            "deb [signed-by=/custom] https://nginx.org/packages/debian bookworm nginx",
        ),
        ("etc/apt/sources.list.d/custom.list", "deb http://nginx.org/packages/debian bookworm nginx"),
        (
            "etc/apt/sources.list.d/custom.sources",
            "Types: deb\nURIs:\n https://nginx.org/packages/debian\nSigned-By: /another",
        ),
        (
            "etc/yum.repos.d/custom.repo",
            "[other]\nbaseurl = https://nginx.org/packages/centos/$releasever/",
        ),
    ] {
        let f = host(if path.ends_with(".repo") { ROCKY } else { DEBIAN });
        let file = f.dir.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, content).unwrap();
        assert_eq!(prepare(&f), Ok(Prepared::Existing));
        assert_eq!(fs::read_to_string(file).unwrap(), content);
        no_files(&f);
    }
}

#[test]
fn conflicting_repository_files_are_preserved() {
    for (name, link) in [(KEYRING, false), (PIN, false), (PIN, true), ("etc/pki/rpm-gpg/RPM-GPG-KEY-nginx", false)] {
        let rpm = name.contains("rpm");
        let mut f = host(if rpm { ROCKY } else { DEBIAN });
        let file = f.dir.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        if link {
            std::os::unix::fs::symlink("absent", &file).unwrap();
        } else {
            fs::write(&file, "original").unwrap();
        }
        let url = if rpm {
            format!("/packages/centos/9/{}/repodata/repomd.xml", std::env::consts::ARCH)
        } else {
            RELEASE.into()
        };
        let server = serve(&mut f, url, Some(KEY.into()));
        let output = Output::default();
        assert_eq!(repo::prepare(&f.server.manager, &output), Err(InstallFailure::Other));
        assert!(output.since(0).contains(name));
        server.join().unwrap();
        if link {
            assert!(file.is_symlink());
        } else {
            assert_eq!(fs::read_to_string(&file).unwrap(), "original");
        }
        fs::remove_file(file).unwrap();
        no_files(&f);
    }
}

#[test]
fn apt_source_matches_only_official_host_and_path() {
    let f = host(DEBIAN);
    let list = f.dir.path().join(LIST);
    fs::create_dir_all(list.parent().unwrap()).unwrap();
    fs::write(list, "deb https://nginx.org/packages/debian bookworm nginx").unwrap();
    for url in [
        "https://mirror.example/nginx.org/packages/debian",
        "https://nginx.org/packages-fake/",
        "https://nginx.org.invalid/packages/debian",
    ] {
        fake(
            &f.dir,
            "apt-cache",
            &format!("echo ' *** 1.28 900\n        900 {url} bookworm/nginx amd64 Packages'"),
        );
        let m = &f.server.manager;
        assert_eq!(repo::source(m, &m.limits), PackageSource::System);
    }
}

#[test]
fn repository_rollback_retains_matching_keyring() {
    let mut f = host(DEBIAN);
    let dir = f.dir.path();
    let key = dir.join(KEYRING);
    let list = dir.join(LIST);
    fs::create_dir_all(key.parent().unwrap()).unwrap();
    fs::create_dir_all(list.parent().unwrap()).unwrap();
    fs::write(&key, pgp::dearmor(KEY).unwrap()).unwrap();
    let original = fs::metadata(&key).unwrap();
    fs::write(list.with_extension("fail-sync"), "").unwrap();
    let server = serve(&mut f, RELEASE.into(), Some(KEY.into()));
    assert_eq!(prepare(&f), Err(InstallFailure::Other));
    server.join().unwrap();
    use std::os::unix::fs::MetadataExt;
    assert_eq!(fs::metadata(&key).unwrap().ino(), original.ino());
    assert!(!list.exists() && !f.dir.path().join(PIN).exists());
}

#[test]
fn unrelated_source_conflicts_before_fallback() {
    for link in [false, true] {
        let f = host(DEBIAN);
        let path = f.dir.path().join(LIST);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        if link {
            std::os::unix::fs::symlink("missing", &path).unwrap();
        } else {
            fs::write(path, "deb https://mirror.example/nginx.org/packages/debian bookworm nginx").unwrap();
        }
        let output = Output::default();
        assert_eq!(repo::prepare(&f.server.manager, &output), Err(InstallFailure::Other));
        assert!(output.since(0).contains(LIST));
    }
}
