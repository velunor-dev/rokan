//! Credential envelope: XChaCha20-Poly1305 over one record field.
//!
//! Blob layout: `[0x01][24-byte nonce][ciphertext || 16-byte tag]`. Every `seal` draws a fresh
//! nonce from the OS random source and refuses to encrypt if that fails.
//! The AAD binds the ciphertext to its location: `FORMAT_VERSION` (u16 BE), `vault_id` (16 bytes),
//! record type, record ID and field name (UTF-8), each preceded by a 4-byte BE length; a part
//! longer than `u32::MAX` bytes is rejected as `Malformed` instead of truncating its prefix.
//! `seal_with` / `open_with` take the AAD as raw bytes for other formats built on the same blob
//! (`backup`, whose AAD is its file header).
//! Callers pass a key from `kdf::derive_key`, never the root key. The cipher state is wiped on
//! drop (chacha20poly1305's `zeroize` feature) and `open` returns the plaintext in `Zeroizing`.
//! Errors carry no plaintext or key material.

use std::fmt;

use chacha20poly1305::XChaCha20Poly1305;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use uuid::Uuid;
use zeroize::Zeroizing;

pub const FORMAT_VERSION: u16 = 1;

const BLOB_VERSION: u8 = 0x01;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
pub(crate) const OVERHEAD: usize = 1 + NONCE_LEN + TAG_LEN;

pub struct Aad<'a> {
    pub vault_id: Uuid,
    pub record_type: &'a str,
    pub record_id: &'a str,
    pub field: &'a str,
}

impl Aad<'_> {
    pub fn encode(&self) -> Result<Vec<u8>, EnvelopeError> {
        let items: [&[u8]; 5] = [
            &FORMAT_VERSION.to_be_bytes(),
            self.vault_id.as_bytes(),
            self.record_type.as_bytes(),
            self.record_id.as_bytes(),
            self.field.as_bytes(),
        ];
        let mut out = Vec::new();
        for item in items {
            let len = u32::try_from(item.len()).map_err(|_| EnvelopeError::Malformed)?;
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(item);
        }
        Ok(out)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum EnvelopeError {
    Rng,
    Malformed,
    Auth,
}

impl fmt::Display for EnvelopeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EnvelopeError::Rng => "random source unavailable",
            EnvelopeError::Malformed => "malformed envelope",
            EnvelopeError::Auth => "envelope authentication failed",
        })
    }
}

impl std::error::Error for EnvelopeError {}

pub fn seal(key: &[u8; 32], aad: &Aad, plaintext: &[u8]) -> Result<Vec<u8>, EnvelopeError> {
    seal_with(key, &aad.encode()?, plaintext)
}

pub fn open(key: &[u8; 32], aad: &Aad, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, EnvelopeError> {
    open_with(key, &aad.encode()?, blob)
}

pub(crate) fn seal_with(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, EnvelopeError> {
    let mut nonce = [0; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|_| EnvelopeError::Rng)?;
    let ciphertext = XChaCha20Poly1305::new(key.into())
        .encrypt((&nonce).into(), Payload { msg: plaintext, aad })
        .map_err(|_| EnvelopeError::Malformed)?;
    Ok([&[BLOB_VERSION], &nonce[..], &ciphertext].concat())
}

pub(crate) fn open_with(key: &[u8; 32], aad: &[u8], blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, EnvelopeError> {
    let [BLOB_VERSION, rest @ ..] = blob else {
        return Err(EnvelopeError::Malformed);
    };
    let Some((nonce, ciphertext)) = rest.split_first_chunk::<NONCE_LEN>() else {
        return Err(EnvelopeError::Malformed);
    };
    if ciphertext.len() < TAG_LEN {
        return Err(EnvelopeError::Malformed);
    }
    XChaCha20Poly1305::new(key.into())
        .decrypt(nonce.into(), Payload { msg: ciphertext, aad })
        .map(Zeroizing::new)
        .map_err(|_| EnvelopeError::Auth)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aad() -> Aad<'static> {
        Aad {
            vault_id: Uuid::from_u128(9),
            record_type: "key",
            record_id: "k1",
            field: "private",
        }
    }

    #[test]
    fn aad_encoding_is_fixed() {
        let a = Aad {
            vault_id: Uuid::nil(),
            record_type: "key",
            record_id: "k1",
            field: "private",
        };
        assert_eq!(
            hex::encode(a.encode().unwrap()),
            concat!(
                "00000002",
                "0001",
                "00000010",
                "00000000000000000000000000000000",
                "00000003",
                "6b6579",
                "00000002",
                "6b31",
                "00000007",
                "70726976617465"
            )
        );
    }

    #[test]
    fn fresh_nonces_bind_ciphertext_to_every_aad_field_and_version() {
        let k = [7u8; 32];
        let a = aad();
        let b1 = seal(&k, &a, b"secret").unwrap();
        let b2 = seal(&k, &a, b"secret").unwrap();
        assert_ne!(b1[1..25], b2[1..25]);
        assert_eq!(&*open(&k, &a, &b1).unwrap(), b"secret");

        let changed = [
            Aad {
                vault_id: Uuid::from_u128(10),
                ..aad()
            },
            Aad { record_type: "kez", ..aad() },
            Aad { record_id: "k2", ..aad() },
            Aad { field: "public", ..aad() },
        ];
        for a in &changed {
            assert_eq!(open(&k, a, &b1), Err(EnvelopeError::Auth));
        }

        let mut wrong_version = b2;
        wrong_version[0] = 0x02;
        let short = [0x01; 1 + 24 + 15];
        for blob in [&[][..], &wrong_version[..], &short[..]] {
            assert_eq!(open(&k, &aad(), blob), Err(EnvelopeError::Malformed));
        }
    }

    #[test]
    fn open_fixed_v1_blob() {
        let blob = hex::decode(concat!(
            "01",
            "111111111111111111111111111111111111111111111111",
            "91a58e216dd8",
            "d8723aed8d41def8883abc0bbd4f73d1"
        ))
        .unwrap();
        assert_eq!(&*open(&[7u8; 32], &aad(), &blob).unwrap(), b"secret");
    }
}
