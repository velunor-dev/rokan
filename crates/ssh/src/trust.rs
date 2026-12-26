//! Combine Rokan and OpenSSH host trust. Revocation overrides every other result. Missing
//! explicit files, unreadable files and unparsed matches prevent trust. A missing default file
//! is empty.
//!
//! Even an exact match cannot override differing nonempty key sets for the presented algorithm.
//! Compare key data so all RSA signature hashes share one type. A matching CA alone cannot
//! establish trust. Preserve source order when reporting conflicts.

use std::path::{Path, PathBuf};

use russh::Preferred;
use russh::keys::{Algorithm, HashAlg, PublicKey};

use crate::Endpoint;
use crate::known_hosts::{KnownHostsFile, Lookup};

#[derive(Debug)]
pub enum OpenSshFile {
    Missing { path: PathBuf, explicit: bool },
    Unreadable { path: PathBuf, error: String },
    Parsed { path: PathBuf, file: KnownHostsFile },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySource {
    Rokan,
    OpenSsh(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownKey {
    pub key: PublicKey,
    pub source: KeySource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustState {
    Trusted,
    Unknown,
    Mismatch { known: Vec<KnownKey> },
    Revoked,
    Undecidable(Undecidable),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Undecidable {
    CertAuthorityOnly,
    FileMissing(Box<Path>),
    FileUnreadable(Box<Path>),
    UnparsedEntry(Box<Path>),
}

pub fn decide(endpoint: &Endpoint, presented: &PublicKey, rokan: &[PublicKey], openssh: &[OpenSshFile]) -> TrustState {
    let lookups: Vec<(&Path, Lookup)> = openssh
        .iter()
        .filter_map(|file| match file {
            OpenSshFile::Parsed { path, file } => Some((path.as_path(), file.lookup(endpoint))),
            _ => None,
        })
        .collect();
    if lookups
        .iter()
        .any(|(_, found)| found.revoked.iter().any(|key| key.key_data() == presented.key_data()))
    {
        return TrustState::Revoked;
    }
    for file in openssh {
        let problem = match file {
            OpenSshFile::Unreadable { path, .. } => Undecidable::FileUnreadable(path.as_path().into()),
            OpenSshFile::Missing { path, explicit: true } => Undecidable::FileMissing(path.as_path().into()),
            OpenSshFile::Parsed { path, .. } if lookups.iter().any(|(p, found)| *p == path && found.unparsed_match) => {
                Undecidable::UnparsedEntry(path.as_path().into())
            }
            _ => continue,
        };
        return TrustState::Undecidable(problem);
    }

    let candidates = rokan.iter().map(|key| (key, KeySource::Rokan)).chain(
        lookups
            .iter()
            .flat_map(|(path, found)| found.keys.iter().map(|key| (key, KeySource::OpenSsh(path.to_path_buf())))),
    );
    let mut known: Vec<KnownKey> = Vec::new();
    for (key, source) in candidates {
        if !known.iter().any(|k| k.source == source && k.key.key_data() == key.key_data()) {
            known.push(KnownKey { key: key.clone(), source });
        }
    }

    let algorithm = presented.key_data().algorithm();
    let of_type: Vec<KnownKey> = known.iter().filter(|k| k.key.key_data().algorithm() == algorithm).cloned().collect();
    let (ours, theirs): (Vec<&KnownKey>, Vec<&KnownKey>) = of_type.iter().partition(|k| k.source == KeySource::Rokan);
    let covers = |a: &[&KnownKey], b: &[&KnownKey]| a.iter().all(|x| b.iter().any(|y| x.key.key_data() == y.key.key_data()));
    if !ours.is_empty() && !theirs.is_empty() && !(covers(&ours, &theirs) && covers(&theirs, &ours)) {
        return TrustState::Mismatch { known: of_type };
    }
    if known.iter().any(|k| k.key.key_data() == presented.key_data()) {
        return TrustState::Trusted;
    }
    if lookups.iter().any(|(_, found)| found.cert_authority) {
        return TrustState::Undecidable(Undecidable::CertAuthorityOnly);
    }
    if !known.is_empty() {
        return TrustState::Mismatch { known };
    }
    TrustState::Unknown
}

pub fn preferred_host_key_algorithms(known: &[PublicKey]) -> Vec<Algorithm> {
    let default = &Preferred::DEFAULT.key;
    let wanted = known.iter().flat_map(|key| match key.key_data().algorithm() {
        Algorithm::Rsa { .. } => vec![Algorithm::Rsa { hash: Some(HashAlg::Sha512) }, Algorithm::Rsa { hash: Some(HashAlg::Sha256) }],
        algorithm => vec![algorithm],
    });
    let mut order = Vec::with_capacity(default.len());
    for algorithm in wanted.chain(default.iter().cloned()) {
        if default.contains(&algorithm) && !order.contains(&algorithm) {
            order.push(algorithm);
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use russh::keys::EcdsaCurve;

    use super::*;

    const A: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFdCXxn/CM3dZoQDR6re9hkCyfR2GISd3qsgieYfV7e1";
    const B: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILt6WW/3kO4EKRsMJyOwqQ5FpbjqbWpnMKrPzAkYi9Fj";
    const C: &str = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBImrlgFnLS31kN4hpJRXLOOXpRoKJsDmHRAnh7UMZ9s7lFdIL+qzzkn23MUbI30Hg9+iBdbkVnU92ZbWVb45L30=";
    const R: &str = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAAAgQCwL+r8yKKTLOQYZ2hj1VBhMCBffBpuwN6KSpYdQE4XSCkxj0epPaqnB37HmrssPeIgxRp/UgFUhFU6tKpN1w4eC0Mo6mgqzEzA96AKtXdsuXFIqiDmKMRBkeSvQDXjyCkj+YuFX6NYY0KOzn2g5QLhXm65nMw55nDjiSXDHSivww==";

    fn key(line: &str) -> PublicKey {
        PublicKey::from_openssh(line).unwrap()
    }

    fn endpoint() -> Endpoint {
        Endpoint {
            host: "example.com".to_owned(),
            port: 22,
        }
    }

    fn parsed(path: &str, lines: &[String]) -> OpenSshFile {
        OpenSshFile::Parsed {
            path: PathBuf::from(path),
            file: KnownHostsFile::parse(&lines.join("\n")),
        }
    }

    fn entry(key: &str) -> String {
        format!("example.com {key}")
    }

    fn rokan(key: &str) -> KnownKey {
        KnownKey {
            key: self::key(key),
            source: KeySource::Rokan,
        }
    }

    fn openssh(key: &str, path: &str) -> KnownKey {
        KnownKey {
            key: self::key(key),
            source: KeySource::OpenSsh(PathBuf::from(path)),
        }
    }

    fn run(presented: &str, rokan: &[&str], openssh: &[OpenSshFile]) -> TrustState {
        let rokan: Vec<PublicKey> = rokan.iter().map(|k| key(k)).collect();
        decide(&endpoint(), &key(presented), &rokan, openssh)
    }

    #[test]
    fn revoked_beats_trusted() {
        let files = [
            OpenSshFile::Unreadable {
                path: PathBuf::from("/a"),
                error: "denied".to_owned(),
            },
            parsed("/b", &[entry(A), format!("@revoked example.com {A}")]),
        ];
        assert_eq!(run(A, &[A], &files), TrustState::Revoked);
    }

    #[test]
    fn default_file_missing_is_empty() {
        let missing = || OpenSshFile::Missing {
            path: PathBuf::from("/a"),
            explicit: false,
        };
        assert_eq!(run(A, &[A], &[missing()]), TrustState::Trusted);
        assert_eq!(run(A, &[], &[missing()]), TrustState::Unknown);
    }

    #[test]
    fn explicit_file_missing_is_undecidable() {
        let files = [OpenSshFile::Missing {
            path: PathBuf::from("/a"),
            explicit: true,
        }];
        assert_eq!(run(A, &[A], &files), TrustState::Undecidable(Undecidable::FileMissing(Path::new("/a").into())));
    }

    #[test]
    fn unreadable_is_undecidable() {
        let files = [
            parsed("/a", &[entry(A)]),
            OpenSshFile::Unreadable {
                path: PathBuf::from("/b"),
                error: "denied".to_owned(),
            },
            OpenSshFile::Missing {
                path: PathBuf::from("/c"),
                explicit: true,
            },
        ];
        assert_eq!(
            run(A, &[A], &files),
            TrustState::Undecidable(Undecidable::FileUnreadable(Path::new("/b").into()))
        );
    }

    #[test]
    fn unparsed_match_is_undecidable() {
        let files = [parsed("/a", &[entry(A), "example.com ssh-ed25519 AAAA".to_owned()])];
        assert_eq!(
            run(A, &[A], &files),
            TrustState::Undecidable(Undecidable::UnparsedEntry(Path::new("/a").into()))
        );
        let other_host = [parsed("/a", &[entry(A), "other.example ssh-ed25519 AAAA".to_owned()])];
        assert_eq!(run(A, &[], &other_host), TrustState::Trusted);
    }

    #[test]
    fn new_type_for_known_endpoint_is_mismatch() {
        let expected = TrustState::Mismatch { known: vec![rokan(A)] };
        assert_eq!(run(C, &[A], &[]), expected);
    }

    #[test]
    fn conflicting_sources_are_mismatch() {
        let files = [parsed("/a", &[entry(B)])];
        let expected = TrustState::Mismatch {
            known: vec![rokan(A), openssh(B, "/a")],
        };
        assert_eq!(run(A, &[A], &files), expected);
        assert_eq!(run(A, &[A, C], &files), expected);
    }

    #[test]
    fn same_set_both_sources_trusted() {
        let files = [parsed("/a", &[entry(A)])];
        assert_eq!(run(A, &[A], &files), TrustState::Trusted);
        assert_eq!(run(A, &[], &files), TrustState::Trusted);
        assert_eq!(run(R, &[R, A], &[parsed("/a", &[entry(R)])]), TrustState::Trusted);
    }

    #[test]
    fn cert_authority_with_old_other_type() {
        let files = [parsed("/a", &[entry(R), format!("@cert-authority example.com {B}")])];
        assert_eq!(run(A, &[], &files), TrustState::Undecidable(Undecidable::CertAuthorityOnly));
    }

    #[test]
    fn other_known_key_is_mismatch_deduplicated_in_order() {
        let files = [parsed("/a", &[entry(B), entry(A), entry(B)]), parsed("/b", &[entry(B)])];
        let expected = TrustState::Mismatch {
            known: vec![rokan(A), openssh(B, "/a"), openssh(A, "/a"), openssh(B, "/b")],
        };
        assert_eq!(run(C, &[A, A], &files), expected);
    }

    #[test]
    fn nothing_recorded_is_unknown() {
        let files = [parsed("/a", &[format!("other.example {B}")])];
        assert_eq!(run(A, &[], &files), TrustState::Unknown);
    }

    #[test]
    fn algorithm_order() {
        let default = Preferred::DEFAULT.key.to_vec();
        let same_set = |order: &[Algorithm]| order.len() == default.len() && default.iter().all(|a| order.contains(a));

        let ecdsa = preferred_host_key_algorithms(&[key(C)]);
        assert_eq!(ecdsa[0], Algorithm::Ecdsa { curve: EcdsaCurve::NistP256 });
        assert!(same_set(&ecdsa));

        let rsa = preferred_host_key_algorithms(&[key(R), key(A), key(R)]);
        let rsa_hash = |hash| Algorithm::Rsa { hash: Some(hash) };
        assert_eq!(rsa[..3], [rsa_hash(HashAlg::Sha512), rsa_hash(HashAlg::Sha256), Algorithm::Ed25519]);
        assert_eq!(rsa.last(), Some(&Algorithm::Rsa { hash: None }));
        assert!(same_set(&rsa));

        assert_eq!(preferred_host_key_algorithms(&[]), default);
    }
}
