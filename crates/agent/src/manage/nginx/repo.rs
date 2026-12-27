//! Signing fingerprints from https://nginx.org/en/linux_packages.html.
//! Probe stable metadata before fetching keys. Only a missing target or failed
//! metadata probe permits fallback. Publish the source last and never replace it.
use super::{Manager, Program, exec, pgp};
pub(crate) use crate::manage::repository::{RepoTarget, target};
use crate::manage::{
    file_error,
    job::Output,
    packages,
    repository::{existing, publish},
};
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
pub(crate) enum Prepared {
    Official,
    Existing,
    System(InstallNote),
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

fn configured(etc: &Path, apt: bool) -> std::io::Result<bool> {
    Ok(existing(etc, apt, None, official_url)?.is_some())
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
    if configured(etc, installer == Some(Installer::Apt)).map_err(file_error).map_err(error)? {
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
        Some(Installer::Apt) if configured(etc, true).unwrap_or(false) => query(Program::AptCache, &["policy", "nginx"]).is_some_and(|policy| {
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
