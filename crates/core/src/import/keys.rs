//! Classify imported SSH identities using rokan_import's bounded regular-file reader.
//! A public file alone can imply agent use and a sibling certificate changes which
//! identity OpenSSH offers. Neither can be treated as a missing optional key.
//! Use the public half for fingerprint checks before decryption and enforce the
//! bcrypt limit for new imports. ssh-key can retain unwiped internal parse copies.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rokan_import::{ImportError, KeyProblem};
use ssh_key::{Algorithm, HashAlg, PrivateKey};

use super::KeyState;
use crate::keys::{KeyInfo, too_many_rounds};

const MAX_KEY_FILE: u64 = 64 << 10;

pub(crate) fn read(path: &Path, vault_keys: &[KeyInfo]) -> (KeyState, Option<PrivateKey>) {
    classify(path, vault_keys).unwrap_or_else(|problem| (KeyState::Unusable(problem), None))
}

fn classify(path: &Path, vault_keys: &[KeyInfo]) -> Result<(KeyState, Option<PrivateKey>), KeyProblem> {
    let bytes = rokan_import::file::read(path, MAX_KEY_FILE, true).map_err(|error| match error {
        ImportError::NotFound(_) if sibling(path, ".pub").exists() => KeyProblem::Format,
        ImportError::NotFound(_) => KeyProblem::Missing,
        ImportError::TooLarge(_) => KeyProblem::TooLarge,
        _ => KeyProblem::Unreadable,
    })?;
    let key = PrivateKey::from_openssh(&*bytes).map_err(|error| match error {
        ssh_key::Error::AlgorithmUnsupported { .. } => KeyProblem::Unsupported,
        _ => KeyProblem::Format,
    })?;
    if !matches!(key.algorithm(), Algorithm::Ed25519 | Algorithm::Rsa { .. } | Algorithm::Ecdsa { .. }) {
        return Err(KeyProblem::Unsupported);
    }
    if sibling(path, "-cert.pub").exists() {
        return Err(KeyProblem::Certificate);
    }
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    Ok(match vault_keys.iter().find(|info| info.fingerprint == fingerprint) {
        Some(info) => (KeyState::InVault { id: info.id, fingerprint }, None),
        None if too_many_rounds(&key) => return Err(KeyProblem::TooManyRounds),
        None => (
            KeyState::Importable {
                fingerprint,
                encrypted: key.is_encrypted(),
            },
            Some(key),
        ),
    })
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}
