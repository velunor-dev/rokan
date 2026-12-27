//! Plugin packages as this app holds them. The confirmation, its hash and the upload all come from one `Bundle`, so
//! what is agreed to is what reaches the host. The official ones are embedded at build time from
//! `vendor/plugins/packages/`; the app's own signature covers them. `embedded` lists them by id.
//! The vendored library does not check `icon.svg`; the test here applies the rules of the plugin repository's
//! docs/package.md.

use std::fmt;
use std::sync::{Arc, LazyLock};

use rokan_core::collect::plugins::PluginSource;
use rokan_plugin_core::package::{self, Package};
use sha2::{Digest as _, Sha256};

include!(concat!(env!("OUT_DIR"), "/packages.rs"));

pub struct Bundle {
    pub origin: PluginSource,
    pub sha256: String,
    pub bytes: Arc<[u8]>,
    pub package: Package,
}

impl fmt::Debug for Bundle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bundle")
            .field("id", &self.package.manifest.id)
            .field("version", &self.package.manifest.version)
            .field("sha256", &self.sha256)
            .finish()
    }
}

impl Bundle {
    pub(crate) fn read(bytes: Vec<u8>, origin: PluginSource) -> Result<Arc<Self>, String> {
        let package = package::read(&bytes)?;
        Ok(Arc::new(Self {
            origin,
            sha256: sha256(&bytes),
            bytes: bytes.into(),
            package,
        }))
    }

    pub(crate) fn scripts(&self) -> bool {
        self.package.files.iter().any(|f| f.path == "server.js")
    }
}

pub(crate) fn sha256(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub(crate) fn embedded() -> &'static [Arc<Bundle>] {
    static EMBEDDED: LazyLock<Vec<Arc<Bundle>>> = LazyLock::new(|| {
        let mut bundles: Vec<_> = PACKAGES
            .iter()
            .map(|(_, bytes)| Bundle::read(bytes.to_vec(), PluginSource::Official).expect("embedded plugin package"))
            .collect();
        bundles.sort_by(|a, b| a.package.manifest.id.cmp(&b.package.manifest.id));
        bundles
    });
    &EMBEDDED
}

/// Those of them that are installed on hosts, for tests and the mock. The app takes what `Library` offers.
#[cfg(any(test, feature = "mock"))]
pub fn official() -> &'static [Arc<Bundle>] {
    static OFFICIAL: LazyLock<Vec<Arc<Bundle>>> = LazyLock::new(|| embedded().iter().filter(|b| !b.package.manifest.is_local()).cloned().collect());
    &OFFICIAL
}

#[cfg(test)]
mod tests {
    use super::*;
    use rokan_core::collect::{AGENT_VERSION, newer};
    use std::collections::BTreeSet;

    #[test]
    fn official_packages_are_whole() {
        assert_eq!(embedded().len(), PACKAGES.len());
        assert!(embedded().is_sorted_by_key(|b| &b.package.manifest.id));
        let ids: BTreeSet<_> = embedded().iter().map(|b| b.package.manifest.id.as_str()).collect();
        assert_eq!(ids.len(), PACKAGES.len(), "{ids:?}");
        for (name, bytes) in PACKAGES {
            let bundle = embedded().iter().find(|b| *b.bytes == **bytes).unwrap();
            let m = &bundle.package.manifest;
            assert_eq!(*name, format!("{}-{}.tar.gz", m.id, m.version));
            assert_eq!(bundle.origin, PluginSource::Official);
            assert!(!newer(&m.agent, AGENT_VERSION), "{name} needs agent {}", m.agent);
            let shown = format!("{bundle:?}");
            assert!(shown.contains(&m.id) && shown.contains(&bundle.sha256) && shown.len() < 200, "{shown}");
            if let Some(icon) = bundle.package.files.iter().find(|f| f.path == "icon.svg") {
                check_icon(name, &icon.data);
            }
        }
        let lock = include_str!("../../../../vendor/plugins/LOCK");
        for bundle in embedded() {
            assert!(lock.contains(&format!("{}  packages/{}-", bundle.sha256, bundle.package.manifest.id)));
        }
    }

    fn check_icon(name: &str, data: &[u8]) {
        assert!(data.len() <= 32 << 10, "{name}");
        let svg = std::str::from_utf8(data).unwrap();
        assert!(svg.contains("<svg"), "{name}");
        for banned in ["<script", "<image", "<foreignObject", "<style", "style=", "href=", "url("] {
            assert!(!svg.contains(banned), "{name}: {banned}");
        }
        for attribute in ["fill=\"", "stroke=\"", "color=\""] {
            for (_, rest) in svg.match_indices(attribute).map(|(i, a)| svg.split_at(i + a.len())) {
                let value = rest.split('"').next().unwrap();
                assert!(["currentColor", "none"].contains(&value), "{name}: {attribute}{value}");
            }
        }
    }

    #[test]
    fn a_file_that_is_no_package_says_why() {
        assert!(Bundle::read(b"nothing".to_vec(), PluginSource::File).unwrap_err().contains("gzip"));
    }
}
