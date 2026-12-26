//! Stored SSH keys.
//!
//! Seal passphrase-free OpenSSH material in the vault. Never persist an import
//! passphrase. Bound bcrypt work before asking for one, including in preview.
//! Keep secrets and untrusted algorithm names out of diagnostics.
//! The keys under `tests/fixtures/` were made with `ssh-keygen` for these tests only and protect nothing.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use ssh_key::private::{Ed25519Keypair, KeypairData};
use ssh_key::{Algorithm, HashAlg, Kdf, LineEnding, PrivateKey};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::connections::key_users;
use crate::store::{StoreError, delete_key_in, insert_key_in};
use crate::vault::open::{Vault, VaultError, random_uuid};
use crate::vault::secrets::{FIELD_PRIVATE, RECORD_KEY};

const GENERATED_COMMENT: &str = "rokan";
pub(crate) const MAX_BCRYPT_ROUNDS: u32 = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInfo {
    pub id: Uuid,
    pub name: String,
    pub algorithm: String,
    pub public_openssh: String,
    pub fingerprint: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug)]
pub enum KeyError {
    NeedPassphrase,
    BadPassphrase,
    TooManyRounds,
    InvalidName,
    Unsupported(String),
    Malformed,
    NotFound,
    InUse { by: Vec<Uuid> },
    Deploying,
    Vault(VaultError),
}

impl Vault {
    pub fn generate_ed25519(&self, name: &str) -> Result<KeyInfo, KeyError> {
        let mut seed = Zeroizing::new([0; 32]);
        getrandom::fill(&mut *seed).map_err(|_| VaultError::Rng)?;
        self.store_key(name, &from_seed(&seed)?)
    }

    pub fn import_private_key(&self, name: &str, openssh: &str, passphrase: Option<&str>) -> Result<KeyInfo, KeyError> {
        self.active_store()?;
        let key = PrivateKey::from_openssh(openssh)?;
        match key.algorithm() {
            Algorithm::Ed25519 | Algorithm::Rsa { .. } | Algorithm::Ecdsa { .. } => {}
            other => return Err(unsupported(other)),
        }
        if !key.is_encrypted() {
            return self.store_key(name, &key);
        }
        if too_many_rounds(&key) {
            return Err(KeyError::TooManyRounds);
        }
        let passphrase = passphrase.ok_or(KeyError::NeedPassphrase)?;
        let key = key.decrypt(passphrase).map_err(|_| KeyError::BadPassphrase)?;
        self.store_key(name, &key)
    }

    pub fn list_keys(&self) -> Result<Vec<KeyInfo>, KeyError> {
        Ok(self.active_store()?.list_keys()?)
    }

    pub fn private_key(&self, id: Uuid) -> Result<PrivateKey, KeyError> {
        let plaintext = self.get_secret(RECORD_KEY, &id.to_string(), FIELD_PRIVATE)?.ok_or(KeyError::NotFound)?;
        Ok(PrivateKey::from_openssh(&*plaintext)?)
    }

    pub fn rename_key(&self, id: Uuid, name: &str) -> Result<KeyInfo, KeyError> {
        let store = self.active_store()?;
        if !(1..=64).contains(&name.chars().count()) || name.contains(char::is_control) {
            return Err(KeyError::InvalidName);
        }
        let renamed = store.conn.execute(
            "UPDATE keys SET name = ?2, updated_at = unixepoch() WHERE id = ?1",
            params![id.to_string(), name],
        )?;
        if renamed == 0 {
            return Err(KeyError::NotFound);
        }
        self.list_keys()?.into_iter().find(|key| key.id == id).ok_or(KeyError::NotFound)
    }

    pub fn delete_key(&mut self, id: Uuid) -> Result<(), KeyError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let by = key_users(&tx, id)?;
        if !by.is_empty() {
            return Err(KeyError::InUse { by });
        }
        if !delete_key_in(&tx, id)? {
            return Err(KeyError::NotFound);
        }
        tx.commit()?;
        Ok(())
    }

    fn store_key(&self, name: &str, key: &PrivateKey) -> Result<KeyInfo, KeyError> {
        let (info, blob) = self.seal_key(name, key)?;
        self.active_store()?.insert_key(&info, &blob)?;
        Ok(info)
    }

    pub(crate) fn store_key_in(&self, conn: &Connection, name: &str, key: &PrivateKey) -> Result<KeyInfo, KeyError> {
        let (info, blob) = self.seal_key(name, key)?;
        insert_key_in(conn, &info, &blob)?;
        Ok(info)
    }

    fn seal_key(&self, name: &str, key: &PrivateKey) -> Result<(KeyInfo, Vec<u8>), KeyError> {
        let info = key_info(random_uuid()?, name, key)?;
        let plaintext = key.to_openssh(LineEnding::LF)?;
        let blob = self.seal_secret(RECORD_KEY, &info.id.to_string(), FIELD_PRIVATE, plaintext.as_bytes())?;
        Ok((info, blob))
    }
}

fn from_seed(seed: &[u8; 32]) -> Result<PrivateKey, ssh_key::Error> {
    PrivateKey::new(KeypairData::from(Ed25519Keypair::from_seed(seed)), GENERATED_COMMENT)
}

pub(crate) fn too_many_rounds(key: &PrivateKey) -> bool {
    matches!(key.kdf(), Kdf::Bcrypt { rounds, .. } if *rounds > MAX_BCRYPT_ROUNDS)
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn key_info(id: Uuid, name: &str, key: &PrivateKey) -> Result<KeyInfo, KeyError> {
    let now = now();
    Ok(KeyInfo {
        id,
        name: name.to_owned(),
        algorithm: key.algorithm().as_str().to_owned(),
        public_openssh: key.public_key().to_openssh()?,
        fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
        created_at: now,
        updated_at: now,
    })
}

pub(crate) fn key_exists(conn: &Connection, id: Uuid) -> rusqlite::Result<bool> {
    conn.query_row("SELECT 1 FROM keys WHERE id = ?1", [id.to_string()], |_| Ok(()))
        .optional()
        .map(|found| found.is_some())
}

fn unsupported(algorithm: Algorithm) -> KeyError {
    match algorithm {
        Algorithm::Other(_) => KeyError::Unsupported("unknown".to_owned()),
        known => KeyError::Unsupported(known.as_str().to_owned()),
    }
}

impl From<ssh_key::Error> for KeyError {
    fn from(e: ssh_key::Error) -> Self {
        match e {
            ssh_key::Error::AlgorithmUnsupported { algorithm } => unsupported(algorithm),
            _ => KeyError::Malformed,
        }
    }
}

impl From<VaultError> for KeyError {
    fn from(e: VaultError) -> Self {
        KeyError::Vault(e)
    }
}

impl From<StoreError> for KeyError {
    fn from(e: StoreError) -> Self {
        KeyError::Vault(VaultError::Store(e))
    }
}

impl From<rusqlite::Error> for KeyError {
    fn from(e: rusqlite::Error) -> Self {
        KeyError::Vault(VaultError::Store(StoreError::Sqlite(e)))
    }
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyError::NeedPassphrase => f.write_str("private key is encrypted and needs a passphrase"),
            KeyError::BadPassphrase => f.write_str("wrong passphrase for private key"),
            KeyError::TooManyRounds => f.write_str("private key encryption rounds too high"),
            KeyError::InvalidName => f.write_str("unsupported key algorithm: name"),
            KeyError::Unsupported(algorithm) => write!(f, "unsupported key algorithm: {algorithm}"),
            KeyError::Malformed => f.write_str("not a valid OpenSSH private key"),
            KeyError::NotFound => f.write_str("key not found"),
            KeyError::InUse { by } => write!(f, "key is used by {} connections", by.len()),
            KeyError::Deploying => f.write_str("key has a deployment in progress"),
            KeyError::Vault(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for KeyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            KeyError::Vault(e) => Some(e),
            _ => None,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use rusqlite::Connection;

    use super::*;
    use crate::datadir::DB_FILE;
    use crate::testing::vault;
    use crate::vault::kdf::RootKey;
    use crate::vault::keychain::Unlock;

    const RSA: &str = include_str!("../tests/fixtures/rsa");
    const ECDSA: &str = include_str!("../tests/fixtures/ecdsa");
    const ED25519_PASS: &str = include_str!("../tests/fixtures/ed25519_pass");

    #[test]
    fn generate_ed25519() {
        let (_tmp, vault) = vault();
        let info = vault.generate_ed25519("laptop").unwrap();
        assert_eq!(info.name, "laptop");
        assert_eq!(info.algorithm, "ssh-ed25519");
        assert!(info.public_openssh.starts_with("ssh-ed25519 "));
        assert!(info.public_openssh.ends_with(" rokan"));
        assert!(info.fingerprint.starts_with("SHA256:"));
        let key = vault.private_key(info.id).unwrap();
        assert_eq!(key.public_key().to_openssh().unwrap(), info.public_openssh);
        assert_eq!(vault.list_keys().unwrap(), vec![info]);
    }

    #[test]
    fn import_rsa_and_ecdsa() {
        let (_tmp, vault) = vault();
        let rsa = vault.import_private_key("rsa", RSA, None).unwrap();
        let ecdsa = vault.import_private_key("ecdsa", ECDSA, None).unwrap();
        assert_eq!(rsa.algorithm, "ssh-rsa");
        assert_eq!(ecdsa.algorithm, "ecdsa-sha2-nistp256");
        assert!(rsa.public_openssh.ends_with(" fixture"));
        let original = ssh_key::PrivateKey::from_openssh(RSA).unwrap();
        assert_eq!(vault.private_key(rsa.id).unwrap().public_key(), original.public_key());
        let listed = vault.list_keys().unwrap();
        assert_eq!(listed.len(), 2);
        assert!(listed.contains(&rsa) && listed.contains(&ecdsa));
    }

    #[test]
    fn import_with_passphrase() {
        let (_tmp, vault) = vault();
        assert!(matches!(vault.import_private_key("k", ED25519_PASS, None), Err(KeyError::NeedPassphrase)));
        assert!(matches!(
            vault.import_private_key("k", ED25519_PASS, Some("wrong")),
            Err(KeyError::BadPassphrase)
        ));
        assert!(vault.list_keys().unwrap().is_empty());
        let info = vault.import_private_key("k", ED25519_PASS, Some("test-pass")).unwrap();
        assert!(info.public_openssh.ends_with(" fixture"));
        let key = vault.private_key(info.id).unwrap();
        assert!(!key.is_encrypted());
        assert_eq!(key.public_key().to_openssh().unwrap(), info.public_openssh);
    }

    pub(crate) fn with_rounds(key: &PrivateKey, rounds: u32) -> String {
        let salt = [0x5a; 16];
        let kdf = Kdf::Bcrypt {
            salt: salt.to_vec(),
            rounds: 1,
        };
        let mut bytes = key
            .encrypt_with(ssh_key::Cipher::Aes256Ctr, kdf, 7, "pass")
            .unwrap()
            .to_bytes()
            .unwrap()
            .to_vec();
        let pattern = [&salt[..], &1u32.to_be_bytes()].concat();
        let at = bytes.windows(pattern.len()).position(|window| window == pattern).unwrap() + salt.len();
        bytes[at..at + 4].copy_from_slice(&rounds.to_be_bytes());
        PrivateKey::from_bytes(&bytes).unwrap().to_openssh(LineEnding::LF).unwrap().to_string()
    }

    #[test]
    fn import_refuses_too_many_rounds_before_decrypting() {
        let (_tmp, vault) = vault();
        let key = from_seed(&[3; 32]).unwrap();
        for rounds in [MAX_BCRYPT_ROUNDS + 1, u32::MAX] {
            let openssh = with_rounds(&key, rounds);
            assert!(matches!(PrivateKey::from_openssh(&openssh).unwrap().kdf(), Kdf::Bcrypt { rounds: r, .. } if *r == rounds));
            let started = std::time::Instant::now();
            for passphrase in [None, Some("pass")] {
                assert!(matches!(vault.import_private_key("k", &openssh, passphrase), Err(KeyError::TooManyRounds)));
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(1));
        }
        assert!(vault.list_keys().unwrap().is_empty());
        let info = vault.import_private_key("k", &with_rounds(&key, 1), Some("pass")).unwrap();
        assert_eq!(vault.private_key(info.id).unwrap().public_key().key_data(), key.public_key().key_data());
    }

    #[test]
    fn malformed_and_unsupported_keys_are_rejected_without_disclosing_algorithm_names() {
        use ssh_key::AlgorithmName;
        use ssh_key::private::OpaqueKeypair;
        use ssh_key::public::OpaquePublicKey;
        let algorithm = Algorithm::Other(AlgorithmName::new("hunter2-secret@example.com").unwrap());
        let keypair = OpaqueKeypair::new(vec![1; 32], OpaquePublicKey::new(vec![2; 32], algorithm));
        let openssh = PrivateKey::new(KeypairData::Other(keypair), "c").unwrap().to_openssh(LineEnding::LF).unwrap();
        let (_tmp, vault) = vault();

        assert!(matches!(vault.import_private_key("k", "not a key", None), Err(KeyError::Malformed)));
        let err = vault.import_private_key("k", &openssh, None).unwrap_err();
        assert!(matches!(&err, KeyError::Unsupported(a) if a == "unknown"), "{err:?}");
        assert!(!format!("{err} {err:?}").contains("hunter2"));
        assert!(vault.list_keys().unwrap().is_empty());
    }

    #[test]
    fn rename_and_delete_in_use() {
        use crate::connections::{AuthRef, ConnectionDraft};
        let (_tmp, mut vault) = vault();
        let info = vault.generate_ed25519("k").unwrap();
        let renamed = vault.rename_key(info.id, "laptop").unwrap();
        assert_eq!(renamed.name, "laptop");
        assert_eq!(
            (&renamed.fingerprint, &renamed.public_openssh, renamed.id),
            (&info.fingerprint, &info.public_openssh, info.id)
        );
        assert_eq!(vault.list_keys().unwrap(), vec![renamed.clone()]);
        for bad in [String::new(), "a\nb".to_owned(), "k".repeat(65)] {
            let result = vault.rename_key(info.id, &bad);
            assert!(matches!(&result, Err(KeyError::InvalidName)), "{bad:?}: {result:?}");
        }
        assert_eq!(vault.rename_key(info.id, &"鍵".repeat(64)).unwrap().name.chars().count(), 64);
        assert!(matches!(vault.rename_key(Uuid::from_u128(1), "x"), Err(KeyError::NotFound)));

        let c = vault
            .create_connection(ConnectionDraft {
                auth: vec![AuthRef::Password, AuthRef::Key(info.id)],
                ..crate::testing::draft("c", "c.example")
            })
            .unwrap();
        match vault.delete_key(info.id) {
            Err(KeyError::InUse { by }) => assert_eq!(by, vec![c.id]),
            other => panic!("expected InUse, got {other:?}"),
        }
        assert_eq!(vault.list_keys().unwrap().len(), 1);
        assert!(vault.private_key(info.id).is_ok());
    }

    pub(crate) fn root_of(vault: &Vault) -> RootKey {
        vault.keychain().unlock(Unlock::Stored).unwrap().root().clone()
    }

    #[test]
    fn deleting_a_key_removes_only_its_own_secret() {
        let (tmp, mut vault) = vault();
        let info = vault.generate_ed25519("k").unwrap();
        let kept = vault.generate_ed25519("other").unwrap();
        vault.delete_key(info.id).unwrap();
        assert_eq!(vault.list_keys().unwrap(), vec![kept]);
        let rows: i64 = Connection::open(tmp.path().join(DB_FILE))
            .unwrap()
            .query_row("SELECT count(*) FROM secrets WHERE record_id = ?1", [info.id.to_string()], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0);
        assert!(matches!(vault.private_key(info.id), Err(KeyError::NotFound)));
        assert!(matches!(vault.delete_key(info.id), Err(KeyError::NotFound)));

        let id = Uuid::from_u128(42);
        let sealed = vault.seal_secret(RECORD_KEY, &id.to_string(), FIELD_PRIVATE, b"orphan").unwrap();
        vault.store.put_secret(RECORD_KEY, &id.to_string(), FIELD_PRIVATE, &sealed).unwrap();
        assert!(matches!(vault.delete_key(id), Err(KeyError::NotFound)));
        assert!(vault.get_secret(RECORD_KEY, &id.to_string(), FIELD_PRIVATE).unwrap().is_some());
    }
}
