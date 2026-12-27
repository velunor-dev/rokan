//! The official plugins published between two versions of Rokan: a signed `index.json` and the packages it lists, kept
//! under `catalog/` with the names they have on the server. The signature is that of an update feed (`verify_feed`)
//! with a key of its own. An index that does not verify counts as none, and a package that is not the one listed is
//! left out, at a check as at every start.
//! A check takes an index only if its serial is not below the one held, and puts it in place after every package it
//! needs has arrived whole: any failure leaves what is held as it was. Only the newest version of a plugin that this
//! Rokan can run is fetched, and none that the app already carries. `checked` is the time of the last success, and
//! unknown while a needed package is missing, so that the next check fetches it.

use super::library::ARCHIVE;
use super::official::{Bundle, embedded, sha256};
use crate::backend::Backend;
use rokan_core::collect::plugins::PluginSource;
use rokan_core::collect::{AGENT_VERSION, newer};
use rokan_plugin_core::manifest::{plugin_id, version};
use rokan_plugin_core::package::MAX_ARCHIVE;
use rokan_update::verify_feed;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;

pub(super) const KEY: [u8; 32] = [
    0x74, 0xcf, 0xc7, 0x49, 0x41, 0x16, 0xe0, 0xfd, 0x04, 0xda, 0x1d, 0x80, 0x59, 0x35, 0x1d, 0xec, 0x88, 0xbc, 0xb7, 0x73, 0x90, 0xfa, 0xe0, 0x45, 0x63, 0x07,
    0x68, 0x17, 0xee, 0xec, 0xce, 0x23,
];
const MAX_INDEX: u64 = 1 << 20;
const DIR: &str = "catalog/";
const INDEX: &str = "index.json";
const CHECKED: &str = "checked";

#[derive(Deserialize)]
struct Index {
    serial: u64,
    packages: Vec<Listed>,
}

#[derive(Deserialize)]
struct Listed {
    agent: String,
    id: String,
    sha256: String,
    size: u64,
    version: String,
}

impl Index {
    fn read(signed: &[u8], key: &[u8; 32]) -> Option<Self> {
        let index: Self = serde_json::from_slice(verify_feed(signed, key).ok()?).ok()?;
        let valid = |p: &Listed| plugin_id(&p.id) && version(&p.version) && p.size <= MAX_ARCHIVE;
        index.packages.iter().all(valid).then_some(index)
    }

    fn needed(&self) -> impl Iterator<Item = &Listed> {
        let mut newest: BTreeMap<&str, &Listed> = BTreeMap::new();
        for p in self.packages.iter().filter(|p| !newer(&p.agent, AGENT_VERSION)) {
            let best = newest.entry(&p.id).or_insert(p);
            if newer(&p.version, &best.version) {
                *best = p;
            }
        }
        let carried = |p: &Listed| {
            embedded()
                .iter()
                .map(|b| &b.package.manifest)
                .any(|m| m.id == p.id && !newer(&p.version, &m.version))
        };
        newest.into_values().filter(move |p| !carried(p))
    }
}

impl Listed {
    fn file(&self) -> String {
        format!("{}-{}{ARCHIVE}", self.id, self.version)
    }

    fn read(&self, bytes: Vec<u8>) -> Option<Arc<Bundle>> {
        if bytes.len() as u64 != self.size || sha256(&bytes) != self.sha256 {
            return None;
        }
        let b = Bundle::read(bytes, PluginSource::Official).ok()?;
        let m = &b.package.manifest;
        ([&m.id, &m.version, &m.agent] == [&self.id, &self.version, &self.agent]).then_some(b)
    }
}

#[derive(Clone, Default)]
pub(super) struct Catalog {
    serial: u64,
    pub packages: Vec<Arc<Bundle>>,
    pub checked: Option<i64>,
}

impl Catalog {
    pub(super) fn read(files: &[(String, Vec<u8>)], key: &[u8; 32]) -> Self {
        let file = |name: &str| files.iter().find(|(path, _)| path.strip_prefix(DIR) == Some(name)).map(|(_, bytes)| bytes);
        let Some(index) = file(INDEX).and_then(|signed| Index::read(signed, key)) else {
            return Self::default();
        };
        let packages: Vec<_> = index.packages.iter().filter_map(|p| p.read(file(&p.file())?.clone())).collect();
        let whole = index.needed().all(|p| packages.iter().any(|b| b.sha256 == p.sha256));
        Self {
            serial: index.serial,
            packages,
            checked: file(CHECKED).filter(|_| whole).and_then(|at| std::str::from_utf8(at).ok()?.parse().ok()),
        }
    }

    pub(super) async fn renew(&self, backend: &dyn Backend, key: &[u8; 32], now: i64) -> Result<Self, &'static str> {
        let unsaved = |_| "not saved";
        let save = |name: &str, bytes: &[u8]| backend.save_plugin_file(format!("{DIR}{name}"), Some(bytes.to_vec()));
        let signed = backend.plugin_download(INDEX.into(), MAX_INDEX).await.map_err(|_| "no index")?;
        let index = Index::read(&signed, key).ok_or("index not valid")?;
        if index.serial < self.serial {
            return Err("index older than the one held");
        }
        let (mut packages, mut fetched) = (Vec::new(), Vec::new());
        for p in index.needed() {
            if let Some(held) = self.packages.iter().find(|b| b.sha256 == p.sha256) {
                packages.push(held.clone());
                continue;
            }
            let bytes = backend.plugin_download(p.file(), p.size).await.map_err(|_| "no package")?;
            let b = p.read(bytes).ok_or("package not the one listed")?;
            packages.push(b.clone());
            fetched.push((p.file(), b));
        }
        for (name, b) in &fetched {
            save(name, &b.bytes).await.map_err(unsaved)?;
        }
        save(INDEX, &signed).await.map_err(unsaved)?;
        let checked = save(CHECKED, now.to_string().as_bytes()).await.is_ok().then_some(now);
        let kept: Vec<_> = index.needed().map(Listed::file).chain([INDEX.into(), CHECKED.into()]).collect();
        for (path, _) in backend.plugin_files().await.unwrap_or_default() {
            if path.strip_prefix(DIR).is_some_and(|name| !kept.iter().any(|k| k == name)) {
                let _ = backend.save_plugin_file(path, None).await;
            }
        }
        Ok(Self {
            serial: index.serial,
            packages,
            checked,
        })
    }
}

#[cfg(test)]
mod tests;
