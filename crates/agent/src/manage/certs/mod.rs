//! Open through live symlinks before checking the descriptor. Never block on a FIFO.
//! All sources share one index so an nginx fullchain can match a certbot leaf.

mod certbot;
mod renew;
pub(crate) mod store;
pub(super) mod x509;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rokan_collect::manage::{Cert, CertList, CertProblem, Certbot, ManageError, NginxRead, Site};

use super::Manager;
pub(crate) use renew::Renewal;

pub(super) fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>, CertProblem> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|_| CertProblem::Unreadable)?;
    let meta = file.metadata().map_err(|_| CertProblem::Unreadable)?;
    if !meta.is_file() {
        return Err(CertProblem::NotRegular);
    }
    if meta.len() > limit as u64 {
        return Err(CertProblem::TooLarge);
    }
    let mut data = Vec::new();
    file.take(limit as u64).read_to_end(&mut data).map_err(|_| CertProblem::Unreadable)?;
    Ok(data)
}

#[derive(Default)]
struct Source {
    certbot: Option<Certbot>,
    rokan: Option<rokan_collect::sites::RokanCert>,
    sites: Vec<Rc<Site>>,
}
type Sources = BTreeMap<PathBuf, Source>;

fn nginx_sources(scan: super::nginx::Scan, sources: &mut Sources) -> NginxRead {
    if scan.read == NginxRead::Read {
        for (site, paths) in scan.certificates {
            let site = Rc::new(site);
            for path in paths {
                sources.entry(path).or_default().sites.push(site.clone());
            }
        }
    }
    scan.read
}

pub(crate) fn list(manager: &Manager) -> Result<CertList, ManageError> {
    manager.limits.check()?;
    let mut sources = Sources::new();
    certbot::collect(manager, &mut sources)?;
    let scan = super::nginx::scan(manager);
    let pending = store::collect(manager, &mut sources, &scan)?;
    let nginx = nginx_sources(scan, &mut sources);
    let mut remaining = rokan_collect::REPLY_LIMIT;
    let mut unreadable = Vec::new();
    let mut certs = BTreeMap::new();
    for (path, source) in sources {
        manager.limits.check()?;
        let path_text = path.display().to_string();
        remaining = remaining.checked_sub(path_text.len()).ok_or(ManageError::Invalid)?;
        let cert = match x509::read(&path) {
            Ok(c) => c,
            Err(problem) => {
                unreadable.push((path_text, problem));
                continue;
            }
        };
        let item: &mut Cert = certs
            .entry((cert.fingerprint.clone(), source.rokan.as_ref().map(|r| r.id.clone())))
            .or_insert(cert);
        item.paths.push(path_text);
        if item.certbot.is_none() && source.certbot.is_some() {
            item.binding = source
                .certbot
                .as_ref()
                .map(|bot| rokan_collect::sites::CertRef::Certbot { name: bot.name.clone() });
            item.certbot = source.certbot;
        }
        if let Some(info) = source.rokan {
            item.rokan = Some(info);
        }
        if let Some(info) = &item.rokan {
            item.binding = Some(rokan_collect::sites::CertRef::Rokan { id: info.id.clone() });
        }
        for site in source.sites {
            if !item.sites.contains(&site) {
                let bytes = site.names.iter().chain(&site.listen).map(String::len).sum();
                remaining = remaining.checked_sub(bytes).ok_or(ManageError::Invalid)?;
                item.sites.push(Rc::unwrap_or_clone(site));
            }
        }
    }
    let mut certs: Vec<_> = certs.into_values().collect();
    certs.sort_by_key(|c| c.not_after);
    Ok(CertList {
        pending,
        certs,
        unreadable,
        certbot: certbot::version(manager),
        nginx,
    })
}
