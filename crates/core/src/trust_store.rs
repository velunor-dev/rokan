//! Rokan host trust records survive vault reset and never modify OpenSSH files.
//! Normalize hosts on reads and writes so case and IPv6 brackets cannot split
//! trust for one endpoint. Compare key data without comments. Judge conditional
//! adds and replacements against records read inside the write transaction.

use rokan_ssh::Endpoint;
use rusqlite::types::Type;
use rusqlite::{Connection, params};
use ssh_key::{HashAlg, PublicKey};

use crate::connections::{ConnectionError, ConnectionField, endpoint_host};
use crate::vault::open::Vault;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedHostKey {
    pub endpoint: Endpoint,
    pub key: PublicKey,
    pub added_at: i64,
}

impl Vault {
    pub fn all_trusted_host_keys(&self) -> Result<Vec<TrustedHostKey>, ConnectionError> {
        let store = self.active_store()?;
        let mut stmt = store
            .conn
            .prepare("SELECT host, port, key, added_at FROM trusted_host_keys ORDER BY host, port, added_at, rowid")?;
        let rows = stmt.query_map([], |row| {
            let text: String = row.get(2)?;
            Ok(TrustedHostKey {
                endpoint: Endpoint {
                    host: row.get(0)?,
                    port: row.get(1)?,
                },
                key: PublicKey::from_openssh(&text).map_err(|e| rusqlite::Error::FromSqlConversionFailure(2, Type::Text, Box::new(e)))?,
                added_at: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn trusted_host_keys(&self, endpoint: &Endpoint) -> Result<Vec<PublicKey>, ConnectionError> {
        let store = self.active_store()?;
        let host = endpoint_host(endpoint)?;
        let mut stmt = store
            .conn
            .prepare("SELECT key FROM trusted_host_keys WHERE host = ?1 AND port = ?2 ORDER BY added_at, rowid")?;
        let rows = stmt.query_map(params![host, endpoint.port], |row| {
            let text: String = row.get(0)?;
            PublicKey::from_openssh(&text).map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(e)))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn trust_host_key_if_unknown(&self, endpoint: &Endpoint, key: &PublicKey) -> Result<bool, ConnectionError> {
        let store = self.active_store()?;
        let host = endpoint_host(endpoint)?;
        let tx = store.conn.unchecked_transaction()?;
        let known: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM trusted_host_keys WHERE host = ?1 AND port = ?2)",
            params![host, endpoint.port],
            |row| row.get(0),
        )?;
        if known {
            return Ok(false);
        }
        insert_host_key(&tx, &host, endpoint.port, key)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn trust_host_key_if(&self, endpoint: &Endpoint, key: &PublicKey, accept: impl FnOnce(&[PublicKey]) -> bool) -> Result<bool, ConnectionError> {
        let store = self.active_store()?;
        let host = endpoint_host(endpoint)?;
        let tx = store.conn.unchecked_transaction()?;
        if !accept(&self.trusted_host_keys(endpoint)?) {
            return Ok(false);
        }
        insert_host_key(&tx, &host, endpoint.port, key)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn replace_host_key(&self, endpoint: &Endpoint, key: &PublicKey) -> Result<(), ConnectionError> {
        self.replace_host_key_if(endpoint, key, |_| true).map(drop)
    }

    pub fn replace_host_key_if(&self, endpoint: &Endpoint, key: &PublicKey, accept: impl FnOnce(&[PublicKey]) -> bool) -> Result<bool, ConnectionError> {
        let store = self.active_store()?;
        let host = endpoint_host(endpoint)?;
        let tx = store.conn.unchecked_transaction()?;
        if !accept(&self.trusted_host_keys(endpoint)?) {
            return Ok(false);
        }
        tx.execute("DELETE FROM trusted_host_keys WHERE host = ?1 AND port = ?2", params![host, endpoint.port])?;
        insert_host_key(&tx, &host, endpoint.port, key)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn remove_host_key(&self, endpoint: &Endpoint, key: &PublicKey) -> Result<(), ConnectionError> {
        self.active_store()?.conn.execute(
            "DELETE FROM trusted_host_keys WHERE host = ?1 AND port = ?2 AND key = ?3",
            params![endpoint_host(endpoint)?, endpoint.port, bare_openssh(key)?],
        )?;
        Ok(())
    }
}

pub(crate) fn insert_host_key(conn: &Connection, host: &str, port: u16, key: &PublicKey) -> Result<(), ConnectionError> {
    conn.execute(
        "INSERT INTO trusted_host_keys (host, port, algorithm, key, fingerprint, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, unixepoch())",
        params![
            host,
            port,
            key.algorithm().as_str(),
            bare_openssh(key)?,
            key.fingerprint(HashAlg::Sha256).to_string(),
        ],
    )?;
    Ok(())
}

fn bare_openssh(key: &PublicKey) -> Result<String, ConnectionError> {
    PublicKey::from(key.key_data().clone())
        .to_openssh()
        .map_err(|_| ConnectionError::Invalid(ConnectionField::HostKey))
}

#[cfg(test)]
mod tests {
    use rokan_ssh::Endpoint;
    use rusqlite::Connection;
    use ssh_key::private::{Ed25519Keypair, KeypairData};
    use ssh_key::{HashAlg, PrivateKey, PublicKey};

    use super::*;
    use crate::datadir::DB_FILE;
    use crate::testing::vault;

    const RSA: &str = include_str!("../tests/fixtures/rsa");

    fn ed25519(seed: u8) -> PublicKey {
        PrivateKey::new(KeypairData::from(Ed25519Keypair::from_seed(&[seed; 32])), "comment")
            .unwrap()
            .public_key()
            .clone()
    }

    fn endpoint(host: &str, port: u16) -> Endpoint {
        Endpoint { host: host.to_owned(), port }
    }

    fn data(keys: &[PublicKey]) -> Vec<&ssh_key::public::KeyData> {
        keys.iter().map(PublicKey::key_data).collect()
    }

    #[test]
    fn trust_store_by_endpoint() {
        let (tmp, vault) = vault();
        let mixed = endpoint("Host.Example", 22);
        let lower = endpoint("host.example", 22);
        let other_port = endpoint("host.example", 2222);
        let ed = ed25519(1);
        let rsa = PrivateKey::from_openssh(RSA).unwrap().public_key().clone();
        let new = ed25519(2);

        assert!(vault.trusted_host_keys(&lower).unwrap().is_empty());
        assert!(vault.trust_host_key_if_unknown(&mixed, &ed).unwrap());
        insert_host_key(&vault.store.conn, "host.example", 22, &rsa).unwrap();
        let trusted = vault.trusted_host_keys(&mixed).unwrap();
        assert_eq!(data(&trusted), vec![ed.key_data(), rsa.key_data()]);
        assert!(trusted.iter().all(|k| k.comment().is_empty()));

        assert!(!vault.trust_host_key_if_unknown(&lower, &new).unwrap());
        assert_eq!(vault.trusted_host_keys(&lower).unwrap().len(), 2);

        assert!(vault.trust_host_key_if_unknown(&other_port, &rsa).unwrap());
        assert_eq!(data(&vault.trusted_host_keys(&other_port).unwrap()), vec![rsa.key_data()]);

        vault.replace_host_key(&mixed, &new).unwrap();
        assert_eq!(data(&vault.trusted_host_keys(&lower).unwrap()), vec![new.key_data()]);
        assert_eq!(data(&vault.trusted_host_keys(&other_port).unwrap()), vec![rsa.key_data()]);

        let conn = Connection::open(tmp.path().join(DB_FILE)).unwrap();
        let row: (String, String, String, String) = conn
            .query_row("SELECT host, algorithm, key, fingerprint FROM trusted_host_keys WHERE port = 2222", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap();
        let bare = PublicKey::new(rsa.key_data().clone(), "").to_openssh().unwrap();
        assert_eq!(
            row,
            (
                "host.example".to_owned(),
                "ssh-rsa".to_owned(),
                bare,
                rsa.fingerprint(HashAlg::Sha256).to_string()
            )
        );

        let listed: Vec<(String, u16, ssh_key::public::KeyData, bool)> = vault
            .all_trusted_host_keys()
            .unwrap()
            .into_iter()
            .map(|t| (t.endpoint.host, t.endpoint.port, t.key.key_data().clone(), t.added_at > 0))
            .collect();
        let host = || "host.example".to_owned();
        assert_eq!(
            listed,
            [(host(), 22, new.key_data().clone(), true), (host(), 2222, rsa.key_data().clone(), true)]
        );

        vault.remove_host_key(&lower, &rsa).unwrap();
        assert_eq!(vault.trusted_host_keys(&lower).unwrap().len(), 1);
        vault.remove_host_key(&mixed, &new).unwrap();
        assert!(vault.trusted_host_keys(&lower).unwrap().is_empty());
        assert_eq!(vault.trusted_host_keys(&other_port).unwrap().len(), 1);
    }

    #[test]
    fn conditional_trust_keeps_existing_records() {
        let (_tmp, vault) = vault();
        let at = endpoint("host.example", 22);
        let rsa = PrivateKey::from_openssh(RSA).unwrap().public_key().clone();
        assert!(vault.trust_host_key_if_unknown(&at, &rsa).unwrap());
        let mut seen = Vec::new();
        assert!(
            !vault
                .trust_host_key_if(&at, &ed25519(1), |keys| {
                    seen = keys.iter().map(|k| k.key_data().clone()).collect();
                    false
                })
                .unwrap()
        );
        assert_eq!(seen, vec![rsa.key_data().clone()]);
        assert_eq!(data(&vault.trusted_host_keys(&at).unwrap()), vec![rsa.key_data()]);
        assert!(vault.trust_host_key_if(&at, &ed25519(1), |_| true).unwrap());
        assert_eq!(data(&vault.trusted_host_keys(&at).unwrap()), vec![rsa.key_data(), ed25519(1).key_data()]);

        assert!(!vault.replace_host_key_if(&at, &ed25519(2), |keys| keys.len() == 1).unwrap());
        assert_eq!(vault.trusted_host_keys(&at).unwrap().len(), 2);
        assert!(vault.replace_host_key_if(&at, &ed25519(2), |keys| keys.len() == 2).unwrap());
        assert_eq!(data(&vault.trusted_host_keys(&at).unwrap()), vec![ed25519(2).key_data()]);
    }

    #[test]
    fn trust_store_normalizes_hosts() {
        let (_tmp, vault) = vault();
        let bracketed = endpoint("[::1]", 22);
        let bare = endpoint("::1", 22);
        assert!(vault.trust_host_key_if_unknown(&bracketed, &ed25519(1)).unwrap());
        assert_eq!(data(&vault.trusted_host_keys(&bare).unwrap()), vec![ed25519(1).key_data()]);
        assert!(!vault.trust_host_key_if_unknown(&bare, &ed25519(2)).unwrap());
        vault.replace_host_key(&bare, &ed25519(2)).unwrap();
        assert_eq!(data(&vault.trusted_host_keys(&bracketed).unwrap()), vec![ed25519(2).key_data()]);
        vault.remove_host_key(&bracketed, &ed25519(2)).unwrap();
        assert!(vault.trusted_host_keys(&bare).unwrap().is_empty());

        for host in ["a b", "[host]", ""] {
            let bad = endpoint(host, 22);
            assert!(matches!(vault.trusted_host_keys(&bad), Err(ConnectionError::Invalid(_))), "{host:?}");
            assert!(matches!(vault.trust_host_key_if_unknown(&bad, &ed25519(1)), Err(ConnectionError::Invalid(_))));
            assert!(matches!(vault.replace_host_key(&bad, &ed25519(1)), Err(ConnectionError::Invalid(_))));
            assert!(matches!(vault.remove_host_key(&bad, &ed25519(1)), Err(ConnectionError::Invalid(_))));
        }
        let rows: i64 = vault
            .store
            .conn
            .query_row("SELECT count(*) FROM trusted_host_keys", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0);
    }
}
