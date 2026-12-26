//! Derive purpose-specific vault keys with unsalted HKDF-SHA-256. Never encrypt
//! directly with the root. The v1 labels and algorithm are persistent format.
//! The labels `rokan/v1/sync` and `rokan/v1/identity` are reserved. No keys are
//! derived from them yet.
//!
//! The root id is public. Fixed outputs stay within HKDF's 255-block limit.
//! shortcut: temporaries inside `hkdf` (the PRK and the expand output block) and compiler stack
//! copies are not wiped. The threat model excludes same-user processes that can read process
//! memory. Revisit wiping if that changes.

use std::fmt;

use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct RootKey(Zeroizing<[u8; 32]>);

impl RootKey {
    pub fn from_bytes(bytes: [u8; 32]) -> RootKey {
        RootKey(Zeroizing::new(bytes))
    }

    pub fn generate() -> Result<RootKey, getrandom::Error> {
        let mut key = RootKey::from_bytes([0; 32]);
        getrandom::fill(&mut *key.0)?;
        Ok(key)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) fn as_mut_bytes(&mut self) -> &mut [u8; 32] {
        &mut self.0
    }
}

impl fmt::Debug for RootKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RootKey(..)")
    }
}

pub enum Purpose {
    Vault,
    RootId,
    Backup,
    Pair,
}

impl Purpose {
    pub fn info(&self) -> String {
        match self {
            Purpose::Vault => "rokan/v1/vault".to_owned(),
            Purpose::RootId => "rokan/v1/root-id".to_owned(),
            Purpose::Pair => "rokan/v1/pair".to_owned(),
            Purpose::Backup => "rokan/v1/backup".to_owned(),
        }
    }
}

pub fn derive_key(root: &RootKey, purpose: &Purpose) -> Zeroizing<[u8; 32]> {
    derive_from_secret(root.as_bytes(), purpose)
}

pub fn derive_from_secret(secret: &[u8], purpose: &Purpose) -> Zeroizing<[u8; 32]> {
    let mut okm = Zeroizing::new([0; 32]);
    expand(secret, purpose, &mut *okm);
    okm
}

pub fn root_key_id(root: &RootKey) -> [u8; 16] {
    let mut id = [0; 16];
    expand(root.as_bytes(), &Purpose::RootId, &mut id);
    id
}

fn expand(secret: &[u8], purpose: &Purpose, okm: &mut [u8]) {
    Hkdf::<Sha256>::new(None, secret)
        .expand(purpose.info().as_bytes(), okm)
        .expect("HKDF output length is fixed and within limits");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_strings() {
        assert_eq!(Purpose::Vault.info(), "rokan/v1/vault");
        assert_eq!(Purpose::RootId.info(), "rokan/v1/root-id");
        assert_eq!(Purpose::Backup.info(), "rokan/v1/backup");
    }

    #[test]
    fn pair_purpose_vector() {
        assert_eq!(
            hex::encode(*derive_from_secret(&[1; 16], &Purpose::Pair)),
            "5a32dee17a91d579208ffcf4e41f5ae242a7a127c132188ceca5c88ab448ea1e"
        );
    }

    #[test]
    fn vectors() {
        let root = RootKey::from_bytes([1; 32]);
        assert_eq!(
            hex::encode(*derive_key(&root, &Purpose::Vault)),
            "569a7fda510b6a9fec81e58591ca43d7a7f2c31b8c836227cefbf8d156e671a1"
        );
        assert_eq!(hex::encode(root_key_id(&root)), "116858d94b46054faf0b0c4a03976a27");
        assert_eq!(
            hex::encode(*derive_key(&root, &Purpose::Backup)),
            "17818aa52166098b038dd37f22af3656d76324f1c5f92783b02d54a78d42b7bf"
        );
    }

    #[test]
    fn debug_hides_bytes() {
        assert_eq!(format!("{:?}", RootKey::from_bytes([1; 32])), "RootKey(..)");
    }
}
