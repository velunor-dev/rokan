//! Bind by stable live paths. Parse the entire upload before writing anything.
//! Subject/issuer order is distinct from public trust: private chains are valid
//! uploads. Only the ring provider loads secret keys, never the list operation.
//! Unbound changes use the same durable backups without requiring a live nginx.
//! Index both key and chain references once per inventory. Unresolved paths
//! prevent deletion, including variables whose runtime value is unknown.

use super::{Manager, Sources, x509};
use crate::manage::{
    Operation, Reply, file_error,
    files::{dir_mode, sync_parent, timestamp, trusted, under_parent},
    nginx,
    sites::{
        self,
        apply::{self, Edit, Kind},
    },
};
use rokan_collect::{
    manage::{ManageError, ManageReply, NginxRead},
    sites::*,
};
use rustls::{
    RootCertStore,
    client::verify_server_cert_signed_by_trust_anchor,
    crypto::ring,
    pki_types::{CertificateDer, PrivateKeyDer, UnixTime},
    server::ParsedCertificate,
};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};
use x509_cert::{
    Certificate,
    der::{Decode, Encode, pem},
};

const LIMIT: usize = 64 * 1024;

pub(in crate::manage) fn directory(manager: &Manager, id: &str) -> Result<PathBuf, ManageError> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ManageError::Invalid);
    }
    Ok(apply::root(manager).join("certs").join(id))
}

pub(crate) fn paths(manager: &Manager, cert: &CertRef) -> Option<(PathBuf, PathBuf)> {
    let dir = match cert {
        CertRef::Certbot { name } => {
            if name.is_empty() || name == "." || name == ".." || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) {
                return None;
            }
            manager.etc.join("letsencrypt/live").join(name)
        }
        CertRef::Rokan { id } => {
            let dir = directory(manager, id).ok()?;
            trusted(&dir).ok()?;
            dir
        }
    };
    let chain = dir.join("fullchain.pem");
    let key = dir.join("privkey.pem");
    (chain.is_file() && key.is_file()).then_some((chain, key))
}

fn chain_der(mut chain: &str) -> Result<Vec<CertificateDer<'static>>, CertFault> {
    const END: &str = "-----END CERTIFICATE-----";
    let mut certs = Vec::new();
    chain = chain.trim();
    while !chain.is_empty() {
        if !chain.starts_with("-----BEGIN CERTIFICATE-----") {
            return Err(CertFault::Chain);
        }
        let end = chain.find(END).ok_or(CertFault::Chain)? + END.len();
        let (_, der) = pem::decode_vec(&chain.as_bytes()[..end]).map_err(|_| CertFault::Chain)?;
        certs.push(CertificateDer::from(der));
        chain = chain[end..].trim_start();
    }
    if certs.is_empty() {
        return Err(CertFault::Chain);
    }
    Ok(certs)
}

fn public(path: &Path) -> bool {
    let Ok(bytes) = super::read_file(path, LIMIT) else { return false };
    let Some(chain) = std::str::from_utf8(&bytes).ok().and_then(|s| chain_der(s).ok()) else {
        return false;
    };
    trusted_chain(&chain, public_roots())
}
fn public_roots() -> RootCertStore {
    RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
}
fn trusted_chain(chain: &[CertificateDer<'_>], roots: RootCertStore) -> bool {
    let Ok(leaf) = ParsedCertificate::try_from(&chain[0]) else { return false };
    #[expect(deprecated)]
    let provider = ring::default_provider();
    verify_server_cert_signed_by_trust_anchor(&leaf, &roots, &chain[1..], UnixTime::now(), provider.signature_verification_algorithms.all).is_ok()
}

fn validate(chain: &str, key: &Secret) -> Result<rokan_collect::manage::Cert, CertFault> {
    use CertFault::*;
    let certs = chain_der(chain)?
        .iter()
        .map(|der| Certificate::from_der(der).map_err(|_| Chain))
        .collect::<Result<Vec<_>, _>>()?;
    if certs
        .windows(2)
        .any(|pair| pair[0].tbs_certificate().issuer() != pair[1].tbs_certificate().subject())
    {
        return Err(Order);
    }
    let leaf = certs[0].tbs_certificate();
    let now = crate::now();
    if leaf.validity().not_before.to_unix_duration().as_secs() > now {
        return Err(NotYetValid);
    }
    if leaf.validity().not_after.to_unix_duration().as_secs() < now {
        return Err(Expired);
    }
    let key = key.expose().trim();
    if key.contains("ENCRYPTED PRIVATE KEY") || key.contains("Proc-Type: 4,ENCRYPTED") {
        return Err(KeyEncrypted);
    }
    if !key.starts_with("-----BEGIN ") {
        return Err(Key);
    }
    let (label, der) = pem::decode_vec(key.as_bytes()).map_err(|_| Key)?;
    let private = PrivateKeyDer::try_from(der).map_err(|_| Key)?;
    if !matches!(
        (label, &private),
        ("PRIVATE KEY", PrivateKeyDer::Pkcs8(_)) | ("RSA PRIVATE KEY", PrivateKeyDer::Pkcs1(_)) | ("EC PRIVATE KEY", PrivateKeyDer::Sec1(_))
    ) {
        return Err(Key);
    }
    let signing = ring::sign::any_supported_type(&private).map_err(|_| Key)?;
    if !matches!(signing.algorithm(), rustls::SignatureAlgorithm::RSA | rustls::SignatureAlgorithm::ECDSA) {
        return Err(KeyKind);
    }
    if signing.public_key().ok_or(KeyKind)?.as_ref() != leaf.subject_public_key_info().to_der().map_err(|_| Chain)? {
        return Err(Mismatch);
    }
    x509::parse(chain.as_bytes()).ok_or(Chain)
}

pub(in crate::manage) fn inventory(manager: &Manager) -> Result<Vec<(String, PathBuf)>, ManageError> {
    let parent = apply::root(manager).join("certs");
    let entries = match trusted(&parent).and_then(|_| fs::read_dir(&parent)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(file_error(e)),
    };
    let mut dirs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(file_error)?;
        if !entry.file_type().map_err(file_error)?.is_dir() {
            continue;
        }
        let dir = entry.path();
        trusted(&dir).map_err(file_error)?;
        if dir.join("meta.json").try_exists().map_err(file_error)? || pending(&dir).is_some() {
            let id = entry.file_name().into_string().map_err(|_| ManageError::Invalid)?;
            dirs.push((id.clone(), directory(manager, &id)?));
        }
    }
    Ok(dirs)
}

pub(in crate::manage) fn pending(dir: &Path) -> Option<DeployFault> {
    let path = dir.join("pending");
    trusted(&path).ok()?;
    if path.join("fullchain.pem").is_file() {
        Some(
            super::read_file(&path.join("fault.json"), LIMIT)
                .ok()
                .and_then(|data| serde_json::from_slice(&data).ok())
                .unwrap_or(DeployFault::Restarted),
        )
    } else if path.join("order.json").is_file() {
        Some(DeployFault::Download)
    } else {
        None
    }
}
pub(in crate::manage) fn plan(dir: &Path) -> Result<(CertMeta, Option<IssueSite>), ManageError> {
    trusted(dir).map_err(file_error)?;
    let bytes = super::read_file(&dir.join("meta.json"), LIMIT).map_err(|_| ManageError::Invalid)?;
    serde_json::from_slice(&bytes).map_err(|_| ManageError::Invalid)
}
pub(super) fn collect(manager: &Manager, sources: &mut Sources, scan: &nginx::Scan) -> Result<Vec<PendingCert>, ManageError> {
    let mut index = usage(manager, scan);
    let mut retries = vec![];
    for (id, dir) in inventory(manager)? {
        let mut path = dir.join("fullchain.pem");
        let mut original = None;
        if let Some(deploy) = pending(&dir) {
            let pending = dir.join("pending");
            let (meta, _) = plan(&pending)?;
            let issued = meta.issued.as_ref().ok_or(ManageError::Invalid)?;
            retries.push(PendingCert {
                cert: id.clone(),
                domains: meta.domains.clone(),
                deploy,
                validation: issued.validation,
            });
            if !path.is_file() {
                path = pending.join("fullchain.pem");
                if !path.is_file() {
                    continue;
                }
                original = Some(meta)
            }
        }
        let meta = match original {
            Some(meta) => meta,
            None => metadata(&dir)?,
        };
        let used = index.by_id.remove(&id).unwrap_or_default();
        sources.entry(path.clone()).or_default().rokan = Some(RokanCert {
            id,
            origin: meta.origin,
            issued: meta.issued,
            public: public(&path),
            used_by: used.sites,
            incomplete: index.incomplete,
        });
    }
    Ok(retries)
}

#[derive(Default)]
struct Usage {
    sites: Vec<String>,
    domains: Vec<String>,
}

#[derive(Default)]
struct Index {
    by_id: HashMap<String, Usage>,
    incomplete: bool,
}

fn usage(manager: &Manager, scan: &nginx::Scan) -> Index {
    let mut index = Index {
        incomplete: matches!(scan.read, NginxRead::Failed { .. }) || scan.dynamic_tls,
        ..Index::default()
    };
    let mut generated = HashMap::new();
    match sites::store::all(manager) {
        Ok(sites) => {
            for site in sites {
                if let Some(SiteTls {
                    cert: CertRef::Rokan { id }, ..
                }) = &site.settings.https
                {
                    if let Ok(path) = sites::store::file(&site).canonicalize() {
                        generated.insert((path, id.clone()), site.settings.name.clone());
                    }
                    let used = index.by_id.entry(id.clone()).or_default();
                    used.sites.push(site.settings.name);
                    used.domains.extend(site.settings.domains);
                }
            }
        }
        Err(_) => index.incomplete = true,
    }
    let base = apply::root(manager).join("certs");
    let real = base.canonicalize().unwrap_or_else(|_| base.clone());
    for (owner, path) in &scan.tls_paths {
        let resolved = match path.canonicalize() {
            Ok(p) => p,
            Err(_) => {
                index.incomplete = true;
                path.clone()
            }
        };
        let Ok(rest) = resolved.strip_prefix(&real).or_else(|_| path.strip_prefix(&base)) else {
            continue;
        };
        let Some(id) = rest.iter().next().and_then(|v| v.to_str()) else { continue };
        let used = index.by_id.entry(id.into()).or_default();
        let mut label = None;
        if let Some(i) = owner {
            let site = &scan.certificates[*i].0;
            let file = &scan.origins[*i];
            label = generated
                .get(&(file.clone(), id.to_owned()))
                .cloned()
                .or_else(|| site.names.first().cloned())
                .or_else(|| Some(file.display().to_string()));
            used.domains.extend_from_slice(&site.names);
            if site.global {
                for server in &scan.servers {
                    if !server.explicit_tls {
                        used.sites
                            .push(server.names.first().cloned().unwrap_or_else(|| server.file.display().to_string()));
                        used.domains.extend_from_slice(&server.names);
                    }
                }
            }
        }
        used.sites.push(label.unwrap_or_else(|| "nginx.conf".into()));
    }
    for used in index.by_id.values_mut() {
        used.sites.sort();
        used.sites.dedup();
    }
    index
}

pub(in crate::manage) fn covered(domain: &str, names: &[String]) -> bool {
    let key = domain_key(domain);
    names.iter().any(|name| {
        name == &key
            || name
                .strip_prefix("*.")
                .is_some_and(|suffix| key.split_once('.').is_some_and(|(_, rest)| rest == suffix))
    })
}

pub(crate) fn upload(op: &mut Operation<'_>, id: Option<String>, chain: &str, key: &Secret, confirm: bool) -> Reply {
    let manager = op.manager;
    let _guard = apply::lock(manager)?;
    if chain.len() > LIMIT || key.expose().len() > LIMIT {
        return Err(ManageError::Invalid);
    }
    let cert = validate(chain, key).map_err(|fault| ManageError::Cert { fault })?;
    let names: Vec<_> = cert.dns_names.as_ref().unwrap_or(&cert.names).iter().map(|s| domain_key(s)).collect();
    for (existing, dir) in inventory(manager)? {
        if x509::read(&dir.join("fullchain.pem")).is_ok_and(|c| c.fingerprint == cert.fingerprint) {
            return ManageReply::Data {
                data: CertStored {
                    id: existing,
                    outcome: ApplyOutcome::Applied,
                },
                truncated: false,
            }
            .encode();
        }
    }
    let replacing = id.is_some();
    let id = id.unwrap_or_else(|| format!("{:x}", timestamp()));
    let dir = directory(manager, &id)?;
    if replacing && dir.join("pending").try_exists().map_err(file_error)? {
        return Err(ManageError::Busy);
    }
    let active = if replacing {
        if !dir.join("meta.json").is_file() {
            return Err(ManageError::NotFound);
        }
        trusted(&dir).map_err(file_error)?;
        let mut index = usage(manager, &nginx::scan(manager));
        let used = index.by_id.remove(&id).unwrap_or_default();
        if !confirm {
            let mut domains: Vec<_> = used.domains.into_iter().filter(|d| !covered(d, &names)).collect();
            domains.sort();
            domains.dedup();
            if !domains.is_empty() {
                return Err(ManageError::Cert {
                    fault: CertFault::Uncovered { domains },
                });
            }
        }
        index.incomplete || !used.sites.is_empty()
    } else {
        dir_mode(&apply::root(manager), 0o755, None).map_err(file_error)?;
        dir_mode(dir.parent().unwrap(), 0o700, None).map_err(file_error)?;
        under_parent(&dir, |p| fs::create_dir(p)).map_err(file_error)?;
        false
    };
    dir_mode(&dir, 0o700, None).map_err(file_error)?;
    let meta = format!(r#"{{"origin":"uploaded","uploaded_at":{}}}"#, crate::now());
    let outcome = install(manager, &dir, chain, key, meta.into_bytes(), active)?;
    ManageReply::Data {
        data: CertStored { id, outcome },
        truncated: false,
    }
    .encode()
}

pub(in crate::manage) fn metadata(dir: &Path) -> Result<CertMeta, ManageError> {
    trusted(dir).map_err(file_error)?;
    let bytes = super::read_file(&dir.join("meta.json"), LIMIT).map_err(|_| ManageError::Invalid)?;
    serde_json::from_slice(&bytes).map_err(|_| ManageError::Invalid)
}

pub(in crate::manage) fn validate_issued(chain: &str, key: &Secret, domains: &[String]) -> Result<(), ManageError> {
    if chain.len() > LIMIT {
        return Err(ManageError::Invalid);
    }
    let cert = validate(chain, key).map_err(|fault| ManageError::Cert { fault })?;
    let names = cert.dns_names.ok_or(ManageError::Invalid)?;
    if domains.len() != names.len() || !domains.iter().all(|d| names.iter().any(|n| domain_key(n) == *d)) {
        return Err(ManageError::Invalid);
    }
    Ok(())
}

pub(in crate::manage) fn check_trust(_manager: &Manager, chain: &str) -> Result<(), ManageError> {
    let roots = public_roots();
    #[cfg(any(test, feature = "net-test"))]
    let roots = {
        #[cfg(test)]
        let issuer = _manager.test_ca.as_ref().map(|_| _manager.etc.parent().unwrap().join("ca.pem"));
        #[cfg(not(test))]
        let issuer = std::env::var_os("ROKAN_ACME_DIRECTORY").map(|_| PathBuf::from("/etc/pebble-issuer.pem"));
        if let Some(path) = issuer {
            let pem = fs::read_to_string(path).map_err(file_error)?;
            let mut ca = RootCertStore::empty();
            for cert in chain_der(&pem).map_err(|_| ManageError::Invalid)? {
                ca.add(cert).map_err(|_| ManageError::Invalid)?;
            }
            ca
        } else {
            roots
        }
    };
    let chain = chain_der(chain).map_err(|_| ManageError::Invalid)?;
    trusted_chain(&chain, roots).then_some(()).ok_or(ManageError::Invalid)
}
pub(in crate::manage) fn issued(manager: &Manager, id: &str, chain: &str, key: &Secret, meta: &CertMeta) -> Result<(), ManageError> {
    let dir = directory(manager, id)?;
    validate_issued(chain, key, &meta.domains)?;
    check_trust(manager, chain)?;
    let index = usage(manager, &nginx::scan(manager));
    let active = index.incomplete || index.by_id.contains_key(id);
    let bytes = serde_json::to_vec(meta).map_err(|_| ManageError::Invalid)?;
    install(manager, &dir, chain, key, bytes, active)?;
    Ok(())
}
fn install(manager: &Manager, dir: &Path, chain: &str, key: &Secret, meta: Vec<u8>, active: bool) -> Result<ApplyOutcome, ManageError> {
    let edits = vec![
        Edit::write(dir.join("fullchain.pem"), chain.as_bytes().to_vec()),
        Edit::write(dir.join("privkey.pem"), key.expose().as_bytes().to_vec()),
        Edit::write(dir.join("meta.json"), meta),
    ];
    let outcome = if active {
        apply::locked(manager, Kind::Form, edits, &[], vec![], || Ok(()))?
    } else {
        apply::persist(manager, edits)?;
        ApplyOutcome::Applied
    };
    Ok(outcome)
}

pub(crate) fn delete(op: &mut Operation<'_>, id: &str) -> Reply {
    let manager = op.manager;
    let _guard = apply::lock(manager)?;
    let dir = directory(manager, id)?;
    if dir.join("pending").try_exists().map_err(file_error)? {
        return Err(ManageError::Busy);
    }
    if !dir.join("meta.json").is_file() {
        return Err(ManageError::NotFound);
    }
    trusted(&dir).map_err(file_error)?;
    let mut index = usage(manager, &nginx::scan(manager));
    let used = index.by_id.remove(id).unwrap_or_default();
    if index.incomplete || !used.sites.is_empty() {
        return Err(ManageError::InUse {
            sites: if index.incomplete { vec![] } else { used.sites },
        });
    }
    apply::persist(
        manager,
        ["fullchain.pem", "privkey.pem", "meta.json"]
            .into_iter()
            .map(|name| Edit::Remove { path: dir.join(name) })
            .collect(),
    )?;
    under_parent(&dir, |p| fs::remove_dir(p).and_then(|()| sync_parent(p))).map_err(file_error)?;
    ManageReply::Data { data: (), truncated: false }.encode()
}
