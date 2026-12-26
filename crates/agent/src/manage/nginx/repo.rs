//! Signing fingerprints from https://nginx.org/en/linux_packages.html.
//! Probe stable metadata before fetching keys. Only a missing target or failed
//! metadata probe permits fallback. Publish the source last and never replace it.
use super::{Manager, Program, exec, pgp};
use crate::manage::{file_error, files, job::Output, packages};
use rokan_collect::{
    manage::ManageError,
    sites::{InstallFailure, InstallNote, Installer, PackageSource},
};
use rokan_https::{Client, Method, Request};
use std::{fs, path::Path};

pub(crate) const FINGERPRINTS: &[&str] = &[
    "8540A6F18833A80E9C1653A42FD21310B49F6B46",
    "573BFD6B3D8FBC641079A6ABABF5BD827BD9BF62",
    "9E9BE90EACBCDE69FE9B204CBCDCD8A38D88A2B3",
];
const BASE: &str = "https://nginx.org";
const LIST: &str = "apt/sources.list.d/nginx.list";
const REPO: &str = "yum.repos.d/nginx.repo";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RepoTarget {
    Apt { distro: &'static str, codename: String },
    Dnf { major: String, arch: String },
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Prepared {
    Official,
    Existing,
    System(InstallNote),
}

pub(crate) fn target(os_release: &str, arch: &str) -> Option<RepoTarget> {
    let field = |key: &str| {
        os_release
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|v| v.trim_matches(['"', '\'']))
            .filter(|s| !s.is_empty())
    };
    match field("ID=")? {
        id @ ("ubuntu" | "debian") => {
            let codename = field("VERSION_CODENAME=")?;
            if !codename.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                return None;
            }
            Some(RepoTarget::Apt {
                distro: if id == "ubuntu" { "ubuntu" } else { "debian" },
                codename: codename.into(),
            })
        }
        "rhel" | "rocky" | "almalinux" | "centos" | "ol" => {
            let major = field("VERSION_ID=")?.split('.').next()?;
            if major.is_empty() || !major.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(RepoTarget::Dnf {
                major: major.into(),
                arch: arch.into(),
            })
        }
        _ => None,
    }
}

#[cfg(not(test))]
fn client() -> Result<Client, ManageError> {
    use std::time::Duration;
    #[cfg(feature = "net-test")]
    if std::env::var_os("ROKAN_NGINX_REPO").is_some() {
        let roots = crate::manage::acme::test_roots().map_err(|_| ManageError::Invalid)?;
        return Ok(Client::new(roots, Duration::from_secs(20)));
    }
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    Ok(Client::new(roots, Duration::from_secs(20)))
}

fn allowed(key: [u8; 20]) -> bool {
    let hex = hex::encode_upper(key);
    #[cfg(feature = "net-test")]
    if let Ok(value) = std::env::var("ROKAN_NGINX_FINGERPRINT") {
        return hex.eq_ignore_ascii_case(&value);
    }
    FINGERPRINTS.contains(&hex.as_str())
}

fn official_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let Some((authority, path)) = rest.split_once('/') else { return false };
    let host = match authority.split_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => host,
        _ => authority,
    };
    matches!(scheme, "http" | "https") && host.eq_ignore_ascii_case("nginx.org") && path.starts_with("packages/")
}

fn configured(path: &Path) -> std::io::Result<bool> {
    if path.metadata().is_ok_and(|m| !m.is_file()) {
        return Ok(false);
    }
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut uris = false;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default();
        let value = match path.extension().and_then(|e| e.to_str()) {
            Some("repo") => line.split_once('=').filter(|(k, _)| k.trim().eq_ignore_ascii_case("baseurl")).map(|(_, v)| v),
            Some("sources") => {
                if line.starts_with(char::is_whitespace) && uris {
                    Some(line)
                } else {
                    uris = line.split_once(':').is_some_and(|(k, _)| k.eq_ignore_ascii_case("URIs"));
                    uris.then(|| &line[5..])
                }
            }
            _ => line
                .trim()
                .split_once(char::is_whitespace)
                .filter(|(k, _)| matches!(*k, "deb" | "deb-src"))
                .map(|(_, v)| v),
        };
        if value.is_some_and(|v| v.split_whitespace().any(official_url)) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn existing(etc: &Path, apt: bool) -> std::io::Result<bool> {
    if apt && configured(&etc.join("apt/sources.list"))? {
        return Ok(true);
    }
    let dir = etc.join(if apt { "apt/sources.list.d" } else { "yum.repos.d" });
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let path = entry?.path();
        let ext = path.extension().and_then(|s| s.to_str());
        if matches!((apt, ext), (true, Some("list" | "sources")) | (false, Some("repo"))) && configured(&path)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn publish(outputs: &[(std::path::PathBuf, Vec<u8>)], output: &Output) -> Result<(), InstallFailure> {
    use std::os::unix::fs::MetadataExt;
    let mut created = Vec::new();
    for (path, bytes) in outputs {
        let result = (|| {
            files::walk(path.parent().ok_or(std::io::ErrorKind::InvalidInput)?, Some(0o755))?;
            files::under_parent(path, |p| {
                match p.symlink_metadata() {
                    Ok(meta) if meta.is_file() && meta.len() == bytes.len() as u64 && fs::read(p)? == *bytes => return Ok(()),
                    Ok(_) => return Err(std::io::ErrorKind::AlreadyExists.into()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e),
                }
                let file = files::publish(p, bytes, 0o644, None, true)?;
                created.push((path, bytes, file));
                files::sync_parent(p)
            })
        })();
        if let Err(e) = result {
            output.append(format!("Cannot create {}: {e}\n", path.display()).as_bytes());
            for (path, bytes, file) in created.into_iter().rev() {
                let cleanup = files::under_parent(path, |p| {
                    let now = p.symlink_metadata()?;
                    let original = file.metadata()?;
                    if (now.dev(), now.ino()) == (original.dev(), original.ino()) && fs::read(p)? == *bytes {
                        fs::remove_file(p)?;
                        files::sync_parent(p)?;
                    }
                    Ok(())
                });
                if let Err(err) = cleanup {
                    output.append(format!("Cannot roll back {}: {err}\n", path.display()).as_bytes());
                }
            }
            return Err(InstallFailure::Other);
        }
    }
    Ok(())
}

pub(crate) fn prepare(manager: &Manager, output: &Output) -> Result<Prepared, InstallFailure> {
    let fail = |message: &str| {
        output.append(message.as_bytes());
        InstallFailure::Other
    };
    let error = |err: ManageError| match err {
        ManageError::Failed { message } => fail(&message),
        _ => fail(err.word()),
    };

    let etc = &manager.etc;
    let installer = packages::installer(&manager.limits);
    let file = match installer {
        Some(Installer::Apt) => etc.join(LIST),
        Some(Installer::Dnf) => etc.join(REPO),
        _ => return Err(InstallFailure::Other),
    };
    if existing(etc, installer == Some(Installer::Apt)).map_err(file_error).map_err(error)? {
        return Ok(Prepared::Existing);
    }
    if file.symlink_metadata().is_ok() {
        return Err(fail(&format!("Conflicting repository file: {}\n", file.display())));
    }
    let fallback = || {
        output.append(b"nginx.org does not support this system. Using the system repository.\n");
        Ok(Prepared::System(InstallNote::RepoUnsupported))
    };
    let os = fs::read_to_string(etc.join("os-release")).unwrap_or_default();
    let Some(target) = target(&os, std::env::consts::ARCH) else {
        return fallback();
    };
    let metadata = match (&target, installer) {
        (RepoTarget::Apt { distro, codename }, Some(Installer::Apt)) => format!("/packages/{distro}/dists/{codename}/Release"),
        (RepoTarget::Dnf { major, arch }, Some(Installer::Dnf)) => format!("/packages/centos/{major}/{arch}/repodata/repomd.xml"),
        _ => return fallback(),
    };
    #[cfg(feature = "net-test")]
    let replacement = std::env::var("ROKAN_NGINX_REPO").ok();
    #[cfg(feature = "net-test")]
    let base = replacement.as_deref().unwrap_or(BASE).trim_end_matches('/');
    #[cfg(not(feature = "net-test"))]
    let base = BASE;
    #[cfg(test)]
    let (client, url) = (Client::plain_local(manager.probe_port), "http://127.0.0.1");
    #[cfg(not(test))]
    let (client, url) = (client().map_err(error)?, base);
    let get = |path: &str| {
        client.request(Request {
            method: Method::Get,
            url: &format!("{url}{path}"),
            headers: &[],
            body: &[],
        })
    };
    match get(&metadata) {
        Ok(res) if res.status == 200 => {}
        Ok(_) => return fallback(),
        Err(_) => {
            output.append(b"Cannot reach nginx.org. Using the system repository.\n");
            return Ok(Prepared::System(InstallNote::RepoUnreachable));
        }
    }
    let response = get("/keys/nginx_signing.key").map_err(|_| fail("Failed to download nginx.org signing key"))?;
    if response.status != 200 {
        return Err(fail("Failed to download nginx.org signing key"));
    }
    let armored = std::str::from_utf8(&response.body).map_err(|_| fail("Invalid nginx signing key"))?;
    if !pgp::fingerprints(armored).map_err(error)?.into_iter().all(allowed) {
        output.append(b"Unrecognized nginx.org signing key fingerprint\n");
        return Err(InstallFailure::UntrustedKey);
    }
    let mut outputs = Vec::new();
    let source = match target {
        RepoTarget::Apt { distro, codename } => {
            let keyring = etc.with_file_name("usr/share/keyrings/nginx-archive-keyring.gpg");
            outputs.push((keyring, pgp::dearmor(armored).map_err(error)?));
            outputs.push((
                etc.join("apt/preferences.d/99nginx"),
                b"Package: *\nPin: origin nginx.org\nPin: release o=nginx\nPin-Priority: 900\n".to_vec(),
            ));
            format!("deb [signed-by=/usr/share/keyrings/nginx-archive-keyring.gpg] {base}/packages/{distro} {codename} nginx\n")
        }
        RepoTarget::Dnf { .. } => {
            outputs.push((etc.join("pki/rpm-gpg/RPM-GPG-KEY-nginx"), response.body));
            format!(
                "[nginx-stable]\nname=nginx stable repo\nbaseurl={base}/packages/centos/$releasever/$basearch/\ngpgcheck=1\nenabled=1\ngpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-nginx\nmodule_hotfixes=true\n"
            )
        }
    };
    outputs.push((file, source.into_bytes()));
    publish(&outputs, output)?;
    Ok(Prepared::Official)
}

pub(crate) fn source(manager: &Manager, limits: &exec::Limits<'_>) -> PackageSource {
    let etc = &manager.etc;
    let query = |program, args: &[&str]| {
        let args: Vec<_> = args.iter().map(std::ffi::OsStr::new).collect();
        exec::run(program, &args, limits.clone())
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| String::from_utf8(out.stdout).ok())
    };
    let official = match packages::installer(limits) {
        Some(Installer::Apt) if existing(etc, true).unwrap_or(false) => query(Program::AptCache, &["policy", "nginx"]).is_some_and(|policy| {
            let mut lines = policy.lines();
            lines.any(|line| line.trim_start().starts_with("*** "))
                && lines
                    .map(|line| line.split_whitespace().nth(1).unwrap_or_default())
                    .take_while(|field| field.parse::<i32>().is_err())
                    .any(official_url)
        }),
        Some(Installer::Dnf) if etc.join(REPO).is_file() => {
            query(Program::Dnf, &["-q", "repoquery", "--installed", "--qf", "%{from_repo}", "nginx"]).is_some_and(|repo| repo.trim() == "nginx-stable")
        }
        _ => false,
    };
    if official { PackageSource::Official } else { PackageSource::System }
}
