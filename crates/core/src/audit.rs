//! Tool call audit log. Seal arguments to the public recipient installed at unlock
//! so locked writers can log calls. Store byte counts without output. Keep arguments
//! out of listings and serialize writes with vault replacement. Rotate boxes and
//! recipient in one transaction. See vault::kdf for temporary key material limits.
//!
//! Version 1 stores ephemeral public key, nonce and authenticated ciphertext after
//! the version byte. Bind the call UUID as 16 raw AAD bytes. Both HKDFs use SHA-256
//! without salt. Derive the box key with empty info over the X25519 shared secret,
//! ephemeral public key and recipient public key in that order. Budget truncated
//! previews after JSON escaping, preserving ordered secret names when they fit.

use chacha20poly1305::XChaCha20Poly1305;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use curve25519_dalek::montgomery::MontgomeryPoint;
use hkdf::Hkdf;
use rusqlite::{Connection, params};
use sha2::Sha256;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::connections::{opt_uuid_at, uuid_at};
use crate::store::{Store, StoreError};
use crate::vault::envelope::EnvelopeError;
use crate::vault::open::{Vault, VaultError};

type Secret = Zeroizing<[u8; 32]>;

fn derive(input: &[u8], info: &[u8]) -> Secret {
    let mut key = Zeroizing::new([0; 32]);
    Hkdf::<Sha256>::new(None, input).expand(info, &mut *key).expect("32-byte HKDF output");
    key
}

fn private_key(vault_key: &[u8; 32]) -> Secret {
    derive(vault_key, b"rokan-audit-v1")
}

fn public_key(private: &Secret) -> [u8; 32] {
    MontgomeryPoint::mul_base_clamped(**private).to_bytes()
}

fn box_key(private: &Secret, peer: &[u8; 32], ephemeral: &[u8; 32], recipient: &[u8; 32]) -> Result<Secret, EnvelopeError> {
    let shared = Zeroizing::new(MontgomeryPoint(*peer).mul_clamped(**private));
    if *shared == MontgomeryPoint([0; 32]) {
        return Err(EnvelopeError::Auth);
    }
    let mut input = Zeroizing::new([0; 96]);
    input[..32].copy_from_slice(shared.as_bytes());
    input[32..64].copy_from_slice(ephemeral);
    input[64..].copy_from_slice(recipient);
    Ok(derive(&*input, b""))
}

fn seal(recipient: &[u8; 32], id: Uuid, args: &[u8]) -> Result<Vec<u8>, EnvelopeError> {
    let mut ephemeral = Zeroizing::new([0; 32]);
    let mut nonce = [0; 24];
    getrandom::fill(&mut *ephemeral).map_err(|_| EnvelopeError::Rng)?;
    getrandom::fill(&mut nonce).map_err(|_| EnvelopeError::Rng)?;
    seal_with(recipient, id, args, &ephemeral, &nonce)
}

fn seal_with(recipient: &[u8; 32], id: Uuid, args: &[u8], ephemeral: &Secret, nonce: &[u8; 24]) -> Result<Vec<u8>, EnvelopeError> {
    let public = public_key(ephemeral);
    let key = box_key(ephemeral, recipient, &public, recipient)?;
    let ciphertext = XChaCha20Poly1305::new((&*key).into())
        .encrypt(nonce.into(), Payload { msg: args, aad: id.as_bytes() })
        .map_err(|_| EnvelopeError::Malformed)?;
    Ok([&[1], &public[..], nonce, &ciphertext].concat())
}

fn open(private: &Secret, id: Uuid, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, EnvelopeError> {
    let [1, rest @ ..] = blob else { return Err(EnvelopeError::Malformed) };
    let (ephemeral, rest) = rest.split_first_chunk::<32>().ok_or(EnvelopeError::Malformed)?;
    let (nonce, ciphertext) = rest.split_first_chunk::<24>().ok_or(EnvelopeError::Malformed)?;
    let key = box_key(private, ephemeral, ephemeral, &public_key(private))?;
    XChaCha20Poly1305::new((&*key).into())
        .decrypt(
            nonce.into(),
            Payload {
                msg: ciphertext,
                aad: id.as_bytes(),
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| EnvelopeError::Auth)
}

pub(crate) fn install_public(conn: &Connection, vault_id: Uuid, key: &[u8; 32]) -> Result<[u8; 32], StoreError> {
    let public = public_key(&private_key(key));
    conn.execute(
        "INSERT INTO audit_key (vault_id, public) VALUES (?1, ?2)
         ON CONFLICT(vault_id) DO UPDATE SET public=excluded.public WHERE public != excluded.public",
        params![vault_id.to_string(), public],
    )?;
    Ok(public)
}

pub(crate) fn check_public(conn: &Connection, vault_id: Uuid, key: &[u8; 32]) -> Result<(), StoreError> {
    let mut stmt = conn.prepare("SELECT vault_id, public FROM audit_key")?;
    let mut rows = stmt.query([])?;
    let row = rows.next()?.ok_or(StoreError::Malformed)?;
    if row.get::<_, String>(0)? != vault_id.to_string() || row.get::<_, [u8; 32]>(1)? != public_key(&private_key(key)) || rows.next()?.is_some() {
        return Err(StoreError::Malformed);
    }
    Ok(())
}

pub(crate) fn walk_calls(conn: &Connection, vault_id: Uuid, from: &[u8; 32], to: Option<&[u8; 32]>) -> Result<(), StoreError> {
    let private = private_key(from);
    let recipient = to.map(|key| install_public(conn, vault_id, key)).transpose()?;
    let mut read = conn.prepare("SELECT seq, id, args FROM tool_calls WHERE seq >= ?1 ORDER BY seq LIMIT 1")?;
    let mut write = conn.prepare("UPDATE tool_calls SET args=?2 WHERE seq=?1")?;
    let mut next = i64::MIN;
    while let Some(row) = read.query([next])?.next()? {
        let seq: i64 = row.get(0)?;
        let id = uuid_at(row, 1)?;
        let args = open(&private, id, &row.get::<_, Vec<u8>>(2)?).map_err(StoreError::Crypto)?;
        if let Some(public) = &recipient {
            write.execute(params![seq, seal(public, id, &args).map_err(StoreError::Crypto)?])?;
        }
        let Some(after) = seq.checked_add(1) else { break };
        next = after;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallResult {
    Completed,
    Denied,
    TimedOut,
    Cancelled,
    RemoteStateUnknown,
    Failed,
}

impl CallResult {
    fn name(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Denied => "denied",
            Self::TimedOut => "timed_out",
            Self::Cancelled => "cancelled",
            Self::RemoteStateUnknown => "remote_state_unknown",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallRow {
    pub id: Uuid,
    pub at: i64,
    pub key_id: Option<Uuid>,
    pub connection_id: Option<Uuid>,
    pub tool: String,
    pub result: CallResult,
    pub error: Option<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub out_bytes: u64,
}

pub struct CallRecord<'a> {
    pub row: CallRow,
    pub args: &'a str,
}

#[derive(Default, Clone, Copy)]
pub struct CallFilter {
    pub key_id: Option<Uuid>,
    pub connection_id: Option<Uuid>,
    pub result: Option<CallResult>,
}

fn bounded_args<'a>(tool: &str, args: &'a str) -> std::borrow::Cow<'a, str> {
    use serde_json::{Value, json};
    use std::borrow::Cow;

    const LIMIT: usize = 16 * 1024;
    if args.len() <= LIMIT {
        return args.into();
    }
    let mut record = json!({"preview":"","truncated":true});
    let mut field = "preview";
    let mut text = Cow::Borrowed(args);
    let names = if tool == "exec" { "secrets" } else { "names" };
    if matches!(tool, "exec" | "secret_env")
        && let Ok(mut object) = serde_json::from_str::<Value>(args)
        && object[names].is_array()
        && let Value::String(command) = object["command"].take()
    {
        object["command"] = "".into();
        object["truncated"] = true.into();
        if object.to_string().len() > LIMIT {
            object = json!({"command":"",(names):object[names].take(),"truncated":true});
        }
        if object.to_string().len() <= LIMIT {
            record = object;
            field = "command";
            text = Cow::Owned(command);
        }
    }
    let budget = LIMIT - record.to_string().len();
    let mut end = budget.min(text.len());
    loop {
        let preview = &text[..text.floor_char_boundary(end)];
        record[field] = preview.into();
        let json = record.to_string();
        if json.len() <= LIMIT {
            return json.into();
        }
        end = preview.len() * budget / (budget + json.len() - LIMIT);
    }
}

impl Store {
    pub fn record_call(&self, vault_id: Uuid, call: CallRecord<'_>) -> Result<(), VaultError> {
        let tx = self.immediate_transaction()?;
        let public = tx.query_row("SELECT public FROM audit_key WHERE vault_id=?1", [vault_id.to_string()], |r| r.get(0))?;
        let row = call.row;
        let args = seal(&public, row.id, bounded_args(&row.tool, call.args).as_bytes())?;
        let key_id = row.key_id.map(|id| id.to_string());
        tx.execute(
            "INSERT INTO tool_calls (id, at, key_id, connection_id, tool, args, result, error, exit_code, duration_ms, out_bytes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                row.id.to_string(),
                row.at,
                key_id,
                row.connection_id.map(|id| id.to_string()),
                row.tool,
                args,
                row.result.name(),
                row.error,
                row.exit_code,
                row.duration_ms,
                row.out_bytes
            ],
        )?;
        tx.execute(
            "UPDATE access_keys SET last_used_at=?2, updated_at=unixepoch() WHERE id=?1 AND (last_used_at IS NULL OR last_used_at < ?2)",
            params![key_id, row.at],
        )?;
        tx.execute(
            "DELETE FROM tool_calls WHERE seq <= (SELECT seq FROM tool_calls ORDER BY seq DESC LIMIT 1 OFFSET 10000)",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_calls(&self, filter: CallFilter) -> Result<Vec<CallRow>, VaultError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, at, key_id, connection_id, tool, result, error, exit_code, duration_ms, out_bytes FROM tool_calls
             WHERE (?1 IS NULL OR key_id=?1) AND (?2 IS NULL OR connection_id=?2) AND (?3 IS NULL OR result=?3) ORDER BY seq DESC",
        )?;
        let rows = stmt.query_map(
            params![
                filter.key_id.map(|id| id.to_string()),
                filter.connection_id.map(|id| id.to_string()),
                filter.result.map(CallResult::name)
            ],
            |r| {
                Ok(CallRow {
                    id: uuid_at(r, 0)?,
                    at: r.get(1)?,
                    key_id: opt_uuid_at(r, 2)?,
                    connection_id: opt_uuid_at(r, 3)?,
                    tool: r.get(4)?,
                    result: match r.get_ref(5)?.as_str()? {
                        "completed" => CallResult::Completed,
                        "denied" => CallResult::Denied,
                        "timed_out" => CallResult::TimedOut,
                        "cancelled" => CallResult::Cancelled,
                        "remote_state_unknown" => CallResult::RemoteStateUnknown,
                        "failed" => CallResult::Failed,
                        _ => return Err(rusqlite::Error::InvalidQuery),
                    },
                    error: r.get(6)?,
                    exit_code: r.get(7)?,
                    duration_ms: r.get(8)?,
                    out_bytes: r.get(9)?,
                })
            },
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn clear_calls(&self) -> Result<(), VaultError> {
        self.conn.execute("DELETE FROM tool_calls", [])?;
        Ok(())
    }
}

impl Vault {
    pub fn record_call(&self, call: CallRecord<'_>) -> Result<(), VaultError> {
        self.active_store()?.record_call(self.vault_id(), call)
    }

    pub fn list_calls(&self, filter: CallFilter) -> Result<Vec<CallRow>, VaultError> {
        self.active_store()?.list_calls(filter)
    }

    pub fn call_args(&self, id: Uuid) -> Result<String, VaultError> {
        let private = private_key(self.key()?);
        let blob: Vec<u8> = self
            .active_store()?
            .conn
            .query_row("SELECT args FROM tool_calls WHERE id=?1", [id.to_string()], |r| r.get(0))?;
        let args = open(&private, id, &blob)?;
        Ok(std::str::from_utf8(&args).map_err(|_| EnvelopeError::Malformed)?.to_owned())
    }

    pub fn clear_calls(&self) -> Result<(), VaultError> {
        self.active_store()?.clear_calls()
    }
}

#[cfg(test)]
pub(crate) fn test_call() -> CallRecord<'static> {
    CallRecord {
        row: CallRow {
            id: crate::vault::open::random_uuid().unwrap(),
            at: 123,
            key_id: Some(Uuid::from_u128(4)),
            connection_id: Some(Uuid::from_u128(5)),
            tool: "exec".into(),
            result: CallResult::Completed,
            error: None,
            exit_code: Some(0),
            duration_ms: 17,
            out_bytes: 99,
        },
        args: "sensitive command arguments",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::vault;
    use crate::vault::keychain::Unlock;

    #[test]
    fn sealed_box_vector() {
        let key = private_key(&Zeroizing::new([7; 32]));
        let public = public_key(&key);
        let ephemeral = Zeroizing::new([9; 32]);
        let id = Uuid::nil();
        let blob = seal_with(&public, id, b"test args", &ephemeral, &[11; 24]).unwrap();
        assert_eq!(
            hex::encode(&blob),
            concat!(
                "0157db4b359f23ae5e146e4e2512056704722506348c150c14753d0c933d04d421",
                "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b",
                "8a8c6dbe17dada1ebf171ae19746b51be8bdc1c2bb62e97da6"
            )
        );
        assert_eq!(&**open(&key, id, &blob).unwrap(), b"test args");
        assert!(open(&key, Uuid::from_u128(1), &blob).is_err());
        assert!(seal(&[0; 32], id, b"args").is_err());
        let mut bad = blob;
        bad[1..33].fill(0);
        assert!(open(&key, id, &bad).is_err());
    }

    #[test]
    fn audit_arguments_are_sealed_and_calls_recorded_while_locked_open_after_unlock() {
        let (_tmp, mut v) = vault();
        let root = v.keychain().unlock(Unlock::Stored).unwrap().root().clone();
        let call = test_call();
        let row = call.row.clone();
        let args = call.args;
        v.record_call(call).unwrap();
        let sealed: Vec<u8> = v.store.conn.query_row("SELECT args FROM tool_calls", [], |r| r.get(0)).unwrap();
        assert_eq!(sealed.len(), 1 + 32 + 24 + args.len() + 16);
        assert!(!sealed.windows(args.len()).any(|w| w == args.as_bytes()));
        v.clear_key();
        assert!(matches!(v.call_args(row.id), Err(VaultError::Locked)));
        assert_eq!(v.list_calls(CallFilter::default()).unwrap(), std::slice::from_ref(&row));
        assert!(
            v.list_calls(CallFilter {
                key_id: Some(Uuid::nil()),
                ..Default::default()
            })
            .unwrap()
            .is_empty()
        );
        v.set_key(&root).unwrap();
        assert_eq!(v.call_args(row.id).unwrap(), args);
        v.clear_calls().unwrap();
        assert!(v.list_calls(CallFilter::default()).unwrap().is_empty());

        let (key, _) = v
            .create_access_key(
                "test",
                crate::access::Tier::ReadOnly,
                crate::access::DesktopTier::None,
                crate::access::Scope::Groups(vec![]),
                None,
            )
            .unwrap();
        v.clear_key();
        let mut call = test_call();
        call.row.key_id = Some(key.id);
        let id = call.row.id;
        let args = call.args;
        v.record_call(call).unwrap();
        assert_eq!(v.list_access_keys().unwrap()[0].last_used_at, Some(123));
        v.set_key(&root).unwrap();
        assert_eq!(v.call_args(id).unwrap(), args);
    }

    #[test]
    fn separate_store_records_and_filters_without_unlocking() {
        let (tmp, mut v) = vault();
        v.clear_key();
        let store = crate::store::Store::open_at(&tmp.path().join(crate::datadir::DB_FILE)).unwrap();
        let call = test_call();
        let row = call.row.clone();
        store.record_call(v.vault_id(), call).unwrap();
        for result in [
            CallResult::Denied,
            CallResult::TimedOut,
            CallResult::Cancelled,
            CallResult::RemoteStateUnknown,
            CallResult::Failed,
        ] {
            let mut other = test_call();
            other.row.result = result;
            store.record_call(v.vault_id(), other).unwrap();
        }
        let mut filter = CallFilter {
            key_id: row.key_id,
            connection_id: row.connection_id,
            result: Some(row.result),
        };
        assert_eq!(store.list_calls(filter).unwrap(), [row]);
        filter.connection_id = Some(Uuid::nil());
        assert!(v.list_calls(filter).unwrap().is_empty());
        store.clear_calls().unwrap();
        assert!(v.list_calls(CallFilter::default()).unwrap().is_empty());
    }

    #[test]
    fn calls_capped_at_10000() {
        let (_tmp, v) = vault();
        let first = test_call();
        let old = first.row.id;
        v.record_call(first).unwrap();
        v.store
            .conn
            .execute_batch(
                "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i < 9999)
             INSERT INTO tool_calls(id, at, tool, args, result, duration_ms, out_bytes)
             SELECT printf('%032x', i), 500, 'exec', x'00', 'denied', 0, 0 FROM n",
            )
            .unwrap();
        let last = test_call();
        let new = last.row.id;
        v.record_call(last).unwrap();
        let rows = v.list_calls(CallFilter::default()).unwrap();
        assert_eq!(rows.len(), 10000);
        assert_eq!(rows[0].id, new);
        assert!(!rows.iter().any(|r| r.id == old));
    }
}
