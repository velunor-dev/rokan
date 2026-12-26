//! Wrap the vault root with Argon2id and XChaCha20-Poly1305.
//!
//! Bound untrusted costs before hashing. Only authentication failure means wrong
//! password. Calibration varies passes only. Slots store fields separately from
//! record envelopes. Authenticate list version, vault id, password type, slot
//! version, memory, passes, lanes and salt in order. Use big-endian integers and
//! prefix each field with its u32 byte length. Keep slot data out of diagnostics.
//! shortcut: argon2 allocates its memory blocks internally and frees them without wiping, and stack
//! copies inside the hash and the cipher are not wiped. The threat model excludes same-user
//! processes that can read process memory. Revisit wiping if that changes.

use std::fmt;
use std::time::{Duration, Instant};

use argon2::{Algorithm, Argon2, Version};
use chacha20poly1305::XChaCha20Poly1305;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::kdf::RootKey;
use super::open::VaultError;
use super::slots::{self, SlotError};

pub(crate) const SLOT_TYPE: &str = "password";
pub(crate) const SLOT_VERSION: u16 = 1;

const MAX_M_KIB: u32 = 1_048_576;
const MAX_T: u32 = 10;
const MAX_P: u32 = 8;
const TARGET: Duration = Duration::from_millis(500);

#[cfg(test)]
pub(crate) const TEST_PARAMS: Params = Params { m_kib: 64, t: 1, p: 1 };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Params {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}

#[derive(PartialEq, Eq)]
pub struct PasswordSlot {
    pub(crate) params: Params,
    pub(crate) salt: [u8; 16],
    pub(crate) nonce: [u8; 24],
    pub(crate) ct: [u8; 48],
}

impl fmt::Debug for PasswordSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasswordSlot").field("params", &self.params).finish_non_exhaustive()
    }
}

impl Params {
    pub const START: Params = Params { m_kib: 65536, t: 3, p: 4 };

    pub fn check(&self) -> Result<(), SlotError> {
        let within = (1..=MAX_P).contains(&self.p) && (1..=MAX_T).contains(&self.t) && (8 * self.p..=MAX_M_KIB).contains(&self.m_kib);
        if within { Ok(()) } else { Err(SlotError::Malformed) }
    }

    pub fn calibrate() -> Params {
        let start = Instant::now();
        match wrapping_key(b"", Params::START, &[0; 16]) {
            Ok(_) => Params::scaled(start.elapsed()),
            Err(_) => Params::START,
        }
    }

    pub(crate) fn scaled(elapsed: Duration) -> Params {
        if elapsed >= TARGET {
            return Params::START;
        }
        let t = f64::from(Params::START.t) * TARGET.as_secs_f64() / elapsed.as_secs_f64();
        Params {
            t: t.round().clamp(f64::from(Params::START.t), f64::from(MAX_T)) as u32,
            ..Params::START
        }
    }
}

pub(crate) fn wrap(vault_id: Uuid, root: &RootKey, password: &[u8], params: Params) -> Result<PasswordSlot, VaultError> {
    let mut salt = [0; 16];
    let mut nonce = [0; 24];
    getrandom::fill(&mut salt)
        .and_then(|()| getrandom::fill(&mut nonce))
        .map_err(|_| VaultError::Rng)?;
    wrap_with(vault_id, root, password, params, salt, nonce)
}

fn wrap_with(vault_id: Uuid, root: &RootKey, password: &[u8], params: Params, salt: [u8; 16], nonce: [u8; 24]) -> Result<PasswordSlot, VaultError> {
    let ct = cipher(password, params, &salt)?
        .encrypt(
            (&nonce).into(),
            Payload {
                msg: root.as_bytes(),
                aad: &slot_aad(vault_id, params, &salt),
            },
        )
        .map_err(|_| SlotError::Malformed)?;
    Ok(PasswordSlot {
        params,
        salt,
        nonce,
        ct: ct.try_into().map_err(|_| SlotError::Malformed)?,
    })
}

pub(crate) fn unwrap(vault_id: Uuid, slot: &PasswordSlot, password: &[u8]) -> Result<RootKey, VaultError> {
    let plaintext = cipher(password, slot.params, &slot.salt)?
        .decrypt(
            (&slot.nonce).into(),
            Payload {
                msg: &slot.ct,
                aad: &slot_aad(vault_id, slot.params, &slot.salt),
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| VaultError::WrongPassword)?;
    let mut root = RootKey::from_bytes([0; 32]);
    root.as_mut_bytes().copy_from_slice(&plaintext);
    Ok(root)
}

pub(crate) fn slot_aad(vault_id: Uuid, params: Params, salt: &[u8; 16]) -> Vec<u8> {
    let items: [&[u8]; 8] = [
        &slots::VERSION.to_be_bytes(),
        vault_id.as_bytes(),
        SLOT_TYPE.as_bytes(),
        &SLOT_VERSION.to_be_bytes(),
        &params.m_kib.to_be_bytes(),
        &params.t.to_be_bytes(),
        &params.p.to_be_bytes(),
        salt,
    ];
    let mut out = Vec::with_capacity(items.iter().map(|item| 4 + item.len()).sum());
    for item in items {
        out.extend_from_slice(&(item.len() as u32).to_be_bytes());
        out.extend_from_slice(item);
    }
    out
}

fn cipher(password: &[u8], params: Params, salt: &[u8; 16]) -> Result<XChaCha20Poly1305, SlotError> {
    let key = wrapping_key(password, params, salt)?;
    Ok(XChaCha20Poly1305::new((&*key).into()))
}

fn wrapping_key(password: &[u8], params: Params, salt: &[u8; 16]) -> Result<Zeroizing<[u8; 32]>, SlotError> {
    params.check()?;
    let argon = argon2::Params::new(params.m_kib, params.t, params.p, Some(32)).map_err(|_| SlotError::Malformed)?;
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, argon)
        .hash_password_into(password, salt, &mut *key)
        .map_err(|_| SlotError::Malformed)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::slots::SlotList;

    const FIXED_CT: &str = "c4360898cd1029a07a5ecd60545f94e644107125df47e2c17cee8917fde2eb01817e4cb170f94f9ff2ea95189ce7e67b";

    fn root() -> RootKey {
        RootKey::from_bytes([1; 32])
    }

    #[test]
    fn slot_aad_is_fixed() {
        let aad = slot_aad(Uuid::from_u128(1), Params { m_kib: 65536, t: 3, p: 4 }, &[2; 16]);
        assert_eq!(
            hex::encode(&aad),
            concat!(
                "00000002000100000010000000000000000000000000000000010000000870617373776f726400000002000100000004",
                "00010000000000040000000300000004000000040000001002020202020202020202020202020202"
            )
        );
        assert_eq!(aad.len(), 88);
    }

    #[test]
    fn wrap_then_unwrap_returns_the_root() {
        let id = Uuid::from_u128(1);
        let slot = wrap(id, &root(), b"pw", TEST_PARAMS).unwrap();
        assert_eq!(unwrap(id, &slot, b"pw").unwrap().as_bytes(), &[1; 32]);
        assert!(matches!(unwrap(id, &slot, b"other"), Err(VaultError::WrongPassword)));
        assert!(matches!(unwrap(Uuid::from_u128(2), &slot, b"pw"), Err(VaultError::WrongPassword)));
        let changed = PasswordSlot {
            params: Params { t: 2, ..TEST_PARAMS },
            ..slot
        };
        assert!(matches!(unwrap(id, &changed, b"pw"), Err(VaultError::WrongPassword)));
    }

    #[test]
    fn limits_are_checked_before_hashing() {
        let id = Uuid::from_u128(1);
        let slot = wrap(id, &root(), b"pw", TEST_PARAMS).unwrap();
        let out_of_range = [
            Params { m_kib: 1048577, ..TEST_PARAMS },
            Params {
                m_kib: u32::MAX,
                ..TEST_PARAMS
            },
            Params { t: 0, ..TEST_PARAMS },
            Params { t: 11, ..TEST_PARAMS },
            Params { p: 0, ..TEST_PARAMS },
            Params { p: 9, ..TEST_PARAMS },
            Params { m_kib: 16, t: 1, p: 4 },
        ];
        for params in out_of_range {
            assert_eq!(params.check(), Err(SlotError::Malformed), "{params:?}");
            let bad = PasswordSlot {
                params,
                salt: slot.salt,
                nonce: slot.nonce,
                ct: slot.ct,
            };
            assert!(matches!(unwrap(id, &bad, b"pw"), Err(VaultError::Slots(SlotError::Malformed))), "{params:?}");
        }
        let list = SlotList::new_password(id, &root(), b"pw", TEST_PARAMS).unwrap();
        let json = std::str::from_utf8(&list.encode().unwrap())
            .unwrap()
            .replace(r#""m":64,"#, r#""m":4294967296,"#);
        assert_eq!(SlotList::decode(json.as_bytes()).err(), Some(SlotError::Malformed));
    }

    #[test]
    fn fixed_password_slot_round_trips_and_hides_its_bytes() {
        let params = Params { m_kib: 64, t: 1, p: 1 };
        let id = Uuid::from_u128(1);
        let slot = wrap_with(id, &root(), b"correct horse", params, [2; 16], [3; 24]).unwrap();
        assert_eq!(hex::encode(slot.ct), FIXED_CT);
        assert_eq!(unwrap(id, &slot, b"correct horse").unwrap().as_bytes(), &[1; 32]);

        let debug = format!("{slot:?}");
        assert_eq!(debug, "PasswordSlot { params: Params { m_kib: 64, t: 1, p: 1 }, .. }");
        for hidden in [hex::encode(slot.salt), hex::encode(slot.nonce), hex::encode(slot.ct)] {
            assert!(!debug.contains(&hidden), "{debug}");
        }
    }

    #[test]
    fn scaled_params() {
        assert_eq!(Params::scaled(Duration::from_millis(100)), Params { m_kib: 65536, t: 10, p: 4 });
        assert_eq!(Params::scaled(Duration::from_millis(250)), Params { m_kib: 65536, t: 6, p: 4 });
        assert_eq!(Params::scaled(Duration::from_millis(500)), Params::START);
        assert_eq!(Params::scaled(Duration::from_secs(2)), Params::START);
    }

    #[test]
    fn calibrate_stays_within_limits() {
        let params = Params::calibrate();
        assert_eq!(params.check(), Ok(()));
        assert!(params.m_kib == 65536 && params.p == 4 && (3..=10).contains(&params.t), "{params:?}");
    }
}
