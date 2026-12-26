//! Reuse the versioned XChaCha envelope. Only the decimal ID travels to the server.
//! The last base32 digit carries three bits and two zero padding bits.

use super::CloudError::{self, Format};
use crate::vault::{
    envelope,
    kdf::{Purpose, RootKey, derive_from_secret},
};
use uuid::Uuid;
use zeroize::Zeroizing;

pub type Secret16 = Zeroizing<[u8; 16]>;
const AAD: &[u8] = b"rokan-pair-v1";
const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn seal(root: &RootKey, vault_id: Uuid) -> (Secret16, Vec<u8>) {
    let mut secret = Zeroizing::new([0; 16]);
    getrandom::fill(&mut *secret).expect("OS randomness unavailable");
    let mut plain = Zeroizing::new([0; 48]);
    plain[..16].copy_from_slice(vault_id.as_bytes());
    plain[16..].copy_from_slice(root.as_bytes());
    let key = derive_from_secret(&*secret, &Purpose::Pair);
    let blob = envelope::seal_with(&key, AAD, &plain[..]).expect("pairing encryption failed");
    (secret, blob)
}

pub fn open(secret: &[u8; 16], ciphertext: &[u8]) -> Result<(Uuid, RootKey), CloudError> {
    if ciphertext.len() != 48 + envelope::OVERHEAD {
        return Err(Format);
    }
    let key = derive_from_secret(secret, &Purpose::Pair);
    let plain = envelope::open_with(&key, AAD, ciphertext).map_err(|_| Format)?;
    let id = Uuid::from_slice(&plain[..16]).map_err(|_| Format)?;
    Ok((id, RootKey::from_bytes(plain[16..].try_into().map_err(|_| Format)?)))
}

pub fn format_code(id: &str, secret: &[u8; 16]) -> String {
    let mut bits = u128::from_be_bytes(*secret);
    let mut out = String::new();
    for (i, ch) in id
        .chars()
        .chain((0..26).map(|_| {
            let ch = ALPHABET[(bits >> 123) as usize];
            bits <<= 5;
            char::from(ch)
        }))
        .enumerate()
    {
        if i > 0 && i % 5 == 0 {
            out.push('-');
        }
        out.push(ch);
    }
    out
}

pub fn parse_code(code: &str) -> Result<(String, [u8; 16]), CloudError> {
    let code = Zeroizing::new(code.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'-').collect::<Vec<_>>());
    if code.len() != 34 || !valid_id(&code[..8]) {
        return Err(Format);
    }
    let mut bits = 0u128;
    for (i, c) in code[8..].iter().enumerate() {
        let n = ALPHABET.iter().position(|b| *b == c.to_ascii_uppercase()).ok_or(Format)? as u128;
        if i == 25 {
            if n & 3 != 0 {
                return Err(Format);
            }
            bits = (bits << 3) | (n >> 2);
        } else {
            bits = (bits << 5) | n;
        }
    }
    Ok((String::from_utf8(code[..8].to_vec()).map_err(|_| Format)?, bits.to_be_bytes()))
}

pub(super) fn valid_id(id: &[u8]) -> bool {
    id.len() == 8 && id.iter().all(u8::is_ascii_digit)
}
