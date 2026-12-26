//! Versioned JSON storage for vault root slots. Check the size, list version
//! and all slot types before decoding fields. Never echo arbitrary types or key
//! material in errors. Only a single direct or password slot is usable. Verify
//! direct roots against root_key_id and bound password costs before hashing.
//!
//! Only fixed text, UUIDs, hex and numbers are safe in the manual encoder. Compute
//! the exact length with saturating arithmetic and allocate once so growth cannot
//! leave root bytes behind in an unwiped buffer.
//! shortcut: serde_json's parse buffers and `Value` strings holding the root hex are not wiped.
//! The threat model excludes same-user processes that can read process memory. Revisit wiping
//! if that changes.

use std::fmt;

use serde_json::Value;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::kdf::{RootKey, root_key_id};
use super::open::VaultError;
use super::password::{self, Params, PasswordSlot};

pub const MAX_SLOT_LIST_BYTES: usize = 2048;

pub(super) const VERSION: u16 = 1;
const DIRECT_PREFIX: &[u8] = br#"{"type":"direct","root":""#;
const DIRECT_SUFFIX: &[u8] = br#""}"#;
const DIRECT_LEN: usize = DIRECT_PREFIX.len() + 64 + DIRECT_SUFFIX.len();
const PASSWORD_FIXED_LEN: usize = r#"{"type":"password","v":1,"m":,"t":,"p":,"salt":"","nonce":"","ct":""}"#.len();
const PASSWORD_HEX_LEN: usize = 2 * (16 + 24 + 48);

pub struct SlotList {
    pub vault_id: Uuid,
    pub root_key_id: [u8; 16],
    pub slots: Vec<Slot>,
}

pub enum Slot {
    Direct { root: RootKey },
    Password(PasswordSlot),
}

#[derive(Debug, PartialEq, Eq)]
pub enum SlotError {
    Malformed,
    UnsupportedVersion(u64),
    UnsupportedSlot(String),
    TooLarge(usize),
    IdMismatch,
    NoUsableSlot,
}

impl fmt::Display for SlotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SlotError::Malformed => f.write_str("malformed slot list"),
            SlotError::UnsupportedVersion(v) => write!(f, "unsupported slot list version {v}"),
            SlotError::UnsupportedSlot(kind) => write!(f, "unsupported slot type {kind:?}"),
            SlotError::TooLarge(len) => write!(f, "slot list is {len} bytes, limit is {MAX_SLOT_LIST_BYTES}"),
            SlotError::IdMismatch => f.write_str("root key does not match the slot list's root key id"),
            SlotError::NoUsableSlot => f.write_str("no usable slot"),
        }
    }
}

impl std::error::Error for SlotError {}

impl SlotList {
    pub fn new_direct(vault_id: Uuid, root: RootKey) -> SlotList {
        SlotList {
            vault_id,
            root_key_id: root_key_id(&root),
            slots: vec![Slot::Direct { root }],
        }
    }

    pub fn new_password(vault_id: Uuid, root: &RootKey, password: &[u8], params: Params) -> Result<SlotList, VaultError> {
        Ok(SlotList {
            vault_id,
            root_key_id: root_key_id(root),
            slots: vec![Slot::Password(password::wrap(vault_id, root, password, params)?)],
        })
    }

    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>, SlotError> {
        let header = format!(
            r#"{{"v":{VERSION},"vault_id":"{}","root_key_id":"{}","slots":["#,
            self.vault_id,
            hex::encode(self.root_key_id)
        );
        let len = self
            .slots
            .iter()
            .fold(header.len(), |len, slot| len.saturating_add(slot.encoded_len()))
            .saturating_add(self.slots.len().saturating_sub(1))
            .saturating_add(2);
        if len > MAX_SLOT_LIST_BYTES {
            return Err(SlotError::TooLarge(len));
        }
        let mut out = Zeroizing::new(Vec::with_capacity(len));
        out.extend_from_slice(header.as_bytes());
        for (i, slot) in self.slots.iter().enumerate() {
            if i > 0 {
                out.push(b',');
            }
            match slot {
                Slot::Direct { root } => {
                    out.extend_from_slice(DIRECT_PREFIX);
                    out.extend_from_slice(Zeroizing::new(hex::encode(root.as_bytes())).as_bytes());
                    out.extend_from_slice(DIRECT_SUFFIX);
                }
                Slot::Password(slot) => out.extend_from_slice(encode_password(slot).as_bytes()),
            }
        }
        out.extend_from_slice(b"]}");
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<SlotList, SlotError> {
        if bytes.len() > MAX_SLOT_LIST_BYTES {
            return Err(SlotError::TooLarge(bytes.len()));
        }
        let value: Value = serde_json::from_slice(bytes).map_err(|_| SlotError::Malformed)?;
        let version = value.get("v").and_then(Value::as_u64).ok_or(SlotError::Malformed)?;
        if version != u64::from(VERSION) {
            return Err(SlotError::UnsupportedVersion(version));
        }
        let slots = value.get("slots").and_then(Value::as_array).ok_or(SlotError::Malformed)?;
        slots.iter().try_for_each(check_type)?;
        let vault_id = Uuid::try_parse(str_field(&value, "vault_id")?).map_err(|_| SlotError::Malformed)?;
        let mut id = [0; 16];
        hex::decode_to_slice(str_field(&value, "root_key_id")?, &mut id).map_err(|_| SlotError::Malformed)?;
        let slots = slots.iter().map(decode_slot).collect::<Result<_, _>>()?;
        Ok(SlotList {
            vault_id,
            root_key_id: id,
            slots,
        })
    }

    pub fn direct_root(&self) -> Result<RootKey, SlotError> {
        let Slot::Direct { root } = self.usable_slot()? else {
            return Err(SlotError::NoUsableSlot);
        };
        if root_key_id(root) != self.root_key_id {
            return Err(SlotError::IdMismatch);
        }
        Ok(root.clone())
    }

    pub fn password_slot(&self) -> Option<&PasswordSlot> {
        match self.usable_slot() {
            Ok(Slot::Password(slot)) => Some(slot),
            _ => None,
        }
    }

    pub(crate) fn usable_slot(&self) -> Result<&Slot, SlotError> {
        match self.slots.as_slice() {
            [slot] => Ok(slot),
            _ => Err(SlotError::NoUsableSlot),
        }
    }
}

impl Slot {
    fn encoded_len(&self) -> usize {
        match self {
            Slot::Direct { .. } => DIRECT_LEN,
            Slot::Password(PasswordSlot { params, .. }) => PASSWORD_FIXED_LEN + digits(params.m_kib) + digits(params.t) + digits(params.p) + PASSWORD_HEX_LEN,
        }
    }
}

fn digits(n: u32) -> usize {
    n.checked_ilog10().map_or(1, |log| log as usize + 1)
}

fn encode_password(slot: &PasswordSlot) -> String {
    let Params { m_kib, t, p } = slot.params;
    format!(
        r#"{{"type":"password","v":1,"m":{m_kib},"t":{t},"p":{p},"salt":"{}","nonce":"{}","ct":"{}"}}"#,
        hex::encode(slot.salt),
        hex::encode(slot.nonce),
        hex::encode(slot.ct)
    )
}

fn str_field<'a>(value: &'a Value, key: &str) -> Result<&'a str, SlotError> {
    value.get(key).and_then(Value::as_str).ok_or(SlotError::Malformed)
}

fn u32_field(value: &Value, key: &str) -> Result<u32, SlotError> {
    let n = value.get(key).and_then(Value::as_u64).ok_or(SlotError::Malformed)?;
    u32::try_from(n).map_err(|_| SlotError::Malformed)
}

fn hex_field<const N: usize>(value: &Value, key: &str) -> Result<[u8; N], SlotError> {
    let mut out = [0; N];
    hex::decode_to_slice(str_field(value, key)?, &mut out).map_err(|_| SlotError::Malformed)?;
    Ok(out)
}

fn check_type(slot: &Value) -> Result<(), SlotError> {
    match str_field(slot, "type")? {
        "direct" | password::SLOT_TYPE => Ok(()),
        "biometric" => Err(SlotError::UnsupportedSlot("biometric".to_owned())),
        _ => Err(SlotError::UnsupportedSlot("unknown".to_owned())),
    }
}

fn decode_slot(slot: &Value) -> Result<Slot, SlotError> {
    if str_field(slot, "type")? == password::SLOT_TYPE {
        return decode_password(slot).map(Slot::Password);
    }
    let mut root = RootKey::from_bytes([0; 32]);
    hex::decode_to_slice(str_field(slot, "root")?, root.as_mut_bytes()).map_err(|_| SlotError::Malformed)?;
    Ok(Slot::Direct { root })
}

fn decode_password(slot: &Value) -> Result<PasswordSlot, SlotError> {
    if slot.get("v").and_then(Value::as_u64) != Some(u64::from(password::SLOT_VERSION)) {
        return Err(SlotError::Malformed);
    }
    Ok(PasswordSlot {
        params: Params {
            m_kib: u32_field(slot, "m")?,
            t: u32_field(slot, "t")?,
            p: u32_field(slot, "p")?,
        },
        salt: hex_field(slot, "salt")?,
        nonce: hex_field(slot, "nonce")?,
        ct: hex_field(slot, "ct")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::password::{TEST_PARAMS, wrap};

    const ENCODED: &str = concat!(
        r#"{"v":1,"vault_id":"00000000-0000-0000-0000-000000000001","root_key_id":"116858d94b46054faf0b0c4a03976a27","#,
        r#""slots":[{"type":"direct","root":"0101010101010101010101010101010101010101010101010101010101010101"}]}"#
    );

    fn sample() -> SlotList {
        SlotList::new_direct(Uuid::from_u128(1), RootKey::from_bytes([1; 32]))
    }

    #[test]
    fn roundtrip() {
        let encoded = sample().encode().unwrap();
        assert_eq!(std::str::from_utf8(&encoded).unwrap(), ENCODED);
        let decoded = SlotList::decode(&encoded).unwrap();
        assert_eq!(decoded.vault_id, Uuid::from_u128(1));
        assert_eq!(hex::encode(decoded.root_key_id), "116858d94b46054faf0b0c4a03976a27");
        assert_eq!(decoded.direct_root().unwrap().as_bytes(), &[1; 32]);
    }

    #[test]
    fn password_slot_roundtrip() {
        let list = SlotList::new_password(Uuid::from_u128(1), &RootKey::from_bytes([1; 32]), b"pw", TEST_PARAMS).unwrap();
        let encoded = list.encode().unwrap();
        assert_eq!(encoded.len(), encoded.capacity());
        assert!(std::str::from_utf8(&encoded).unwrap().starts_with(concat!(
            r#"{"v":1,"vault_id":"00000000-0000-0000-0000-000000000001","root_key_id":"116858d94b46054faf0b0c4a03976a27","#,
            r#""slots":[{"type":"password","v":1,"m":64,"t":1,"p":1,"salt":""#
        )));
        let decoded = SlotList::decode(&encoded).unwrap();
        assert!(decoded.password_slot().is_some());
        assert_eq!(decoded.password_slot(), list.password_slot());
        assert_eq!(decoded.direct_root().err(), Some(SlotError::NoUsableSlot));
    }

    #[test]
    fn password_slot_fields_are_strict() {
        let list = SlotList::new_password(Uuid::from_u128(1), &RootKey::from_bytes([1; 32]), b"pw", TEST_PARAMS).unwrap();
        let json = String::from_utf8(list.encode().unwrap().to_vec()).unwrap();
        let salt = json.find(r#""salt":""#).unwrap() + r#""salt":""#.len();
        let mut short_salt = json.clone();
        short_salt.replace_range(salt..salt + 2, "");
        let cases = [
            json.replace(r#""v":1,"m""#, r#""v":2,"m""#),
            short_salt,
            json.replace(r#""ct":""#, r#""ct":"00"#),
            json.replace(r#""m":64"#, r#""m":"64""#),
        ];
        assert!(SlotList::decode(json.as_bytes()).is_ok());
        for case in cases {
            assert_ne!(case, json);
            assert_eq!(SlotList::decode(case.as_bytes()).err(), Some(SlotError::Malformed), "{case}");
        }
    }

    #[test]
    fn slot_list_shapes() {
        let direct = || Slot::Direct {
            root: RootKey::from_bytes([1; 32]),
        };
        let password = || Slot::Password(wrap(Uuid::from_u128(1), &RootKey::from_bytes([1; 32]), b"pw", TEST_PARAMS).unwrap());
        let shapes = [vec![], vec![direct(), direct()], vec![direct(), password()], vec![password(), password()]];
        for slots in shapes {
            let count = slots.len();
            let list = SlotList { slots, ..sample() };
            let decoded = SlotList::decode(&list.encode().unwrap()).unwrap();
            assert_eq!(decoded.slots.len(), count);
            assert_eq!(decoded.direct_root().err(), Some(SlotError::NoUsableSlot));
            assert_eq!(decoded.password_slot(), None);
        }
    }

    #[test]
    fn unsupported_versions_and_malformed_slot_lists_are_distinct() {
        assert_eq!(SlotList::decode(br#"{"v":2}"#).err(), Some(SlotError::UnsupportedVersion(2)));
        let short_root = ENCODED.replace(r#""root":"01"#, r#""root":""#);
        let long_id = ENCODED.replace("6a27", "6a2700");
        let bad_uuid = ENCODED.replace("00000000-", "zz");
        for (name, bytes) in [
            ("missing version", br#"{"vault_id":"x"}"#.as_slice()),
            ("garbage", b"\xff\x00not json"),
            ("array", b"[1,2]"),
            ("root", short_root.as_bytes()),
            ("id", long_id.as_bytes()),
            ("uuid", bad_uuid.as_bytes()),
        ] {
            assert_eq!(SlotList::decode(bytes).err(), Some(SlotError::Malformed), "{name}");
        }
    }

    #[test]
    fn slot_types_are_checked_before_fields_without_echoing_unknown_names() {
        for (name, json, want) in [
            (
                "biometric",
                ENCODED.replace(r#"{"type":"direct","root":"#, r#"{"type":"biometric","salt":"#),
                "biometric",
            ),
            (
                "opaque",
                ENCODED.replace(r#""type":"direct""#, &format!(r#""type":"{}""#, "ab".repeat(32))),
                "unknown",
            ),
            (
                "mixed",
                ENCODED.replace(
                    r#"[{"type":"direct","root":"0101010101010101010101010101010101010101010101010101010101010101"}]"#,
                    r#"[{"type":"direct"},{"type":"biometric"}]"#,
                ),
                "biometric",
            ),
        ] {
            assert_eq!(SlotList::decode(json.as_bytes()).err(), Some(SlotError::UnsupportedSlot(want.into())), "{name}");
        }
    }

    #[test]
    fn id_mismatch() {
        let json = ENCODED.replace("116858d9", "016858d9");
        assert_eq!(SlotList::decode(json.as_bytes()).unwrap().direct_root().err(), Some(SlotError::IdMismatch));
    }

    #[test]
    fn size_limit() {
        let with_slots = |n| SlotList {
            slots: (0..n)
                .map(|_| Slot::Direct {
                    root: RootKey::from_bytes([1; 32]),
                })
                .collect(),
            ..sample()
        };
        let full = with_slots(21).encode().unwrap();
        assert_eq!((full.len(), full.capacity()), (MAX_SLOT_LIST_BYTES, MAX_SLOT_LIST_BYTES));
        assert_eq!(with_slots(22).encode().err(), Some(SlotError::TooLarge(2140)));
        let password = SlotList::new_password(Uuid::from_u128(1), &RootKey::from_bytes([1; 32]), b"pw", TEST_PARAMS).unwrap();
        assert!(password.encode().unwrap().len() < 1024);
        let oversize = vec![b' '; MAX_SLOT_LIST_BYTES + 1];
        assert_eq!(SlotList::decode(&oversize).err(), Some(SlotError::TooLarge(MAX_SLOT_LIST_BYTES + 1)));
    }
}
