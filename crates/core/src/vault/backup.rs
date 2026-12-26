//! Seal portable preferences and a SQLite snapshot in a .rokanbackup file.
//!
//! The 52-byte header is ROKANBAK, version 1 and reserved 0 (u16 each), vault and root
//! ids (16 bytes each), then Unix seconds (u64). Integers are big-endian. Use the
//! exact header as envelope AAD. The root id selects a key before authentication.
//! Apply raw DEFLATE to the u32 preferences length, preferences JSON and snapshot together
//! before sealing. See restore.rs for vault identity and database checks after decryption.
//!
//! The header, DEFLATE stream, AEAD envelope, preferences JSON and SQLite snapshot
//! are portable. Keep connections.auth AgentPath and connections.known_hosts unchanged
//! on disk. SSH falls back to native defaults at use time for foreign paths.
//!
//! Open nonblocking on Unix to avoid hanging on FIFOs. Check the opened handle and
//! bound the read even if the file grows. Keep decrypted data out of diagnostics.
//! shortcut: compressed and inflated buffers can each reach 512 MiB, switch to a streaming
//! envelope if vaults ever grow near that.

use std::fmt;
use std::fs::OpenOptions;
use std::io::{self, Read};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use miniz_oxide::deflate::compress_to_vec;
use miniz_oxide::inflate::{TINFLStatus, decompress_to_vec_with_limit};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use super::envelope::{self, EnvelopeError, OVERHEAD};

pub const MAGIC: &[u8; 8] = b"ROKANBAK";
pub const VERSION: u16 = 1;
pub const HEADER_LEN: usize = 52;
pub const MAX_FILE: u64 = 512 * 1024 * 1024;
const MAX_PLAIN: usize = MAX_FILE as usize - HEADER_LEN - OVERHEAD;
pub const MAX_PREFS: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub vault_id: Uuid,
    pub root_key_id: [u8; 16],
    pub created: u64,
}

pub struct Opened {
    pub header: Header,
    pub prefs: Zeroizing<Vec<u8>>,
    pub snapshot: Zeroizing<Vec<u8>>,
}

#[derive(Debug)]
pub enum BackupError {
    NotABackup,
    TooLarge,
    OtherRoot,
    OtherVault,
    Damaged,
    Unsafe,
    Rng,
    Io(io::Error),
}

impl Header {
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut out = [0; HEADER_LEN];
        out[..8].copy_from_slice(MAGIC);
        out[8..10].copy_from_slice(&VERSION.to_be_bytes());
        out[12..28].copy_from_slice(self.vault_id.as_bytes());
        out[28..44].copy_from_slice(&self.root_key_id);
        out[44..].copy_from_slice(&self.created.to_be_bytes());
        out
    }
}

pub fn read_header(file: &[u8]) -> Result<Header, BackupError> {
    let Some(head) = file.first_chunk::<HEADER_LEN>() else {
        return Err(BackupError::NotABackup);
    };
    if head[..8] != MAGIC[..] || head[8..10] != VERSION.to_be_bytes() {
        return Err(BackupError::NotABackup);
    }
    Ok(Header {
        vault_id: Uuid::from_bytes(field(head, 12)),
        root_key_id: field(head, 28),
        created: u64::from_be_bytes(field(head, 44)),
    })
}

pub fn seal(key: &[u8; 32], header: &Header, prefs: &[u8], snapshot: &[u8]) -> Result<Vec<u8>, BackupError> {
    let plain_len = 4 + prefs.len() + snapshot.len();
    if prefs.len() > MAX_PREFS || plain_len > MAX_PLAIN {
        return Err(BackupError::TooLarge);
    }
    let mut plain = Zeroizing::new(Vec::with_capacity(plain_len));
    plain.extend_from_slice(&(prefs.len() as u32).to_be_bytes());
    plain.extend_from_slice(prefs);
    plain.extend_from_slice(snapshot);
    let compressed = Zeroizing::new(compress_to_vec(&plain, 6));
    drop(plain);
    if compressed.len() > MAX_PLAIN {
        return Err(BackupError::TooLarge);
    }
    let head = header.encode();
    let blob = envelope::seal_with(key, &head, &compressed).map_err(|e| match e {
        EnvelopeError::Rng => BackupError::Rng,
        _ => BackupError::Damaged,
    })?;
    Ok([&head[..], &blob].concat())
}

pub fn open(key: &[u8; 32], file: &[u8]) -> Result<Opened, BackupError> {
    let header = read_header(file)?;
    let (head, blob) = file.split_at(HEADER_LEN);
    let compressed = envelope::open_with(key, head, blob).map_err(|_| BackupError::Damaged)?;
    let mut snapshot = Zeroizing::new(decompress_to_vec_with_limit(&compressed, MAX_PLAIN).map_err(|mut e| {
        e.output.zeroize();
        match e.status {
            TINFLStatus::HasMoreOutput => BackupError::TooLarge,
            _ => BackupError::Damaged,
        }
    })?);
    let len = u32::from_be_bytes(*snapshot.first_chunk::<4>().ok_or(BackupError::Damaged)?) as usize;
    if len > MAX_PREFS {
        return Err(BackupError::TooLarge);
    }
    let Some(prefs) = snapshot.get(4..4 + len) else {
        return Err(BackupError::Damaged);
    };
    let prefs = Zeroizing::new(prefs.to_vec());
    snapshot.drain(..4 + len);
    Ok(Opened { header, prefs, snapshot })
}

pub fn read_bounded(path: &Path) -> Result<Vec<u8>, BackupError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NONBLOCK);
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(BackupError::NotABackup);
    }
    let len = metadata.len();
    if len > MAX_FILE {
        return Err(BackupError::TooLarge);
    }
    let mut out = Vec::with_capacity(len as usize);
    file.take(MAX_FILE + 1).read_to_end(&mut out)?;
    if out.len() as u64 > MAX_FILE {
        return Err(BackupError::TooLarge);
    }
    Ok(out)
}

fn field<const N: usize>(head: &[u8; HEADER_LEN], at: usize) -> [u8; N] {
    head[at..at + N].try_into().expect("header fields lie inside the fixed header")
}

impl fmt::Debug for Opened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Opened").field("header", &self.header).finish_non_exhaustive()
    }
}

impl From<io::Error> for BackupError {
    fn from(e: io::Error) -> Self {
        BackupError::Io(e)
    }
}

impl fmt::Display for BackupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BackupError::NotABackup => f.write_str("not a Rokan backup file"),
            BackupError::TooLarge => f.write_str("backup file is too large"),
            BackupError::OtherRoot => f.write_str("backup was made under another root key"),
            BackupError::OtherVault => f.write_str("backup belongs to another vault with the same root key"),
            BackupError::Damaged => f.write_str("backup file is damaged"),
            BackupError::Unsafe => f.write_str("backup database failed its checks"),
            BackupError::Rng => f.write_str("random source unavailable"),
            BackupError::Io(e) => write!(f, "backup file I/O error: {e}"),
        }
    }
}

impl std::error::Error for BackupError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            BackupError::Io(e) => Some(e),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use super::*;

    use crate::vault::kdf::{Purpose, RootKey, derive_key, root_key_id};

    fn key() -> Zeroizing<[u8; 32]> {
        derive_key(&root(), &Purpose::Backup)
    }

    fn root() -> RootKey {
        RootKey::from_bytes([1; 32])
    }

    fn header() -> Header {
        Header {
            vault_id: Uuid::from_u128(7),
            root_key_id: root_key_id(&root()),
            created: 1_800_000_000,
        }
    }

    fn sealed() -> Vec<u8> {
        seal(&key(), &header(), br#"{"theme":"dark"}"#, b"SQLite format 3\0...").unwrap()
    }

    fn damaged(file: &[u8]) -> bool {
        matches!(open(&key(), file), Err(BackupError::Damaged))
    }

    #[test]
    fn backup_round_trip_hides_contents_in_debug() {
        let opened = open(&key(), &sealed()).unwrap();
        assert_eq!(opened.header, header());
        assert_eq!(opened.prefs.as_slice(), br#"{"theme":"dark"}"#);
        assert_eq!(opened.snapshot.as_slice(), b"SQLite format 3\0...");
        assert_eq!(read_header(&sealed()).unwrap(), header());

        let debug = format!("{opened:?}");
        assert!(debug.starts_with("Opened { header: Header {"), "{debug}");
        assert!(!debug.contains("dark") && !debug.contains("SQLite") && !debug.contains("prefs"), "{debug}");
        for e in [BackupError::Damaged, BackupError::OtherRoot, BackupError::Unsafe] {
            assert!(!e.to_string().contains("dark"));
        }
        let empty = seal(&key(), &header(), b"", b"").unwrap();
        let opened = open(&key(), &empty).unwrap();
        assert!(opened.prefs.is_empty() && opened.snapshot.is_empty());
    }

    #[test]
    fn header_encoding_is_fixed() {
        assert_eq!(
            hex::encode(header().encode()),
            concat!(
                "524f4b414e42414b",
                "0001",
                "0000",
                "00000000000000000000000000000007",
                "116858d94b46054faf0b0c4a03976a27",
                "000000006b49d200"
            )
        );
    }

    #[test]
    fn deflate_compresses_both_sections_and_rejects_invalid_streams() {
        let prefs = vec![b' '; 32 * 1024];
        let snapshot = vec![42; 128 * 1024];
        let file = seal(&key(), &header(), &prefs, &snapshot).unwrap();
        assert!(file.len() < 1024, "{} bytes", file.len());
        let opened = open(&key(), &file).unwrap();
        assert_eq!(*opened.prefs, prefs);
        assert_eq!(*opened.snapshot, snapshot);

        let head = header().encode();
        let blob = envelope::seal_with(&key(), &head, &[0xff]).unwrap();
        assert!(damaged(&[&head[..], &blob].concat()));
    }

    #[test]
    fn backup_rejects_tampered_headers_nonces_ciphertext_and_lengths() {
        let file = sealed();
        let flipped = |at: usize| {
            let mut file = file.clone();
            file[at] ^= 1;
            file
        };
        for at in [0, 7, 8, 9] {
            assert!(matches!(open(&key(), &flipped(at)), Err(BackupError::NotABackup)), "byte {at}");
            assert!(matches!(read_header(&flipped(at)), Err(BackupError::NotABackup)), "byte {at}");
        }
        for at in [28, 43] {
            assert!(matches!(open(&key(), &flipped(at)), Err(BackupError::Damaged)), "byte {at}");
        }
        for at in [
            10,
            11,
            12,
            27,
            44,
            51,
            HEADER_LEN,
            HEADER_LEN + 1,
            HEADER_LEN + 24,
            HEADER_LEN + 25,
            file.len() - 17,
            file.len() - 1,
        ] {
            assert!(damaged(&flipped(at)), "byte {at}");
        }
        assert!(matches!(open(&[2; 32], &file), Err(BackupError::Damaged)));
        for len in [HEADER_LEN, HEADER_LEN + 1, HEADER_LEN + OVERHEAD - 1, file.len() - 1] {
            assert!(damaged(&file[..len]), "length {len}");
        }
        for len in [0, HEADER_LEN - 1] {
            assert!(matches!(open(&key(), &file[..len]), Err(BackupError::NotABackup)), "length {len}");
        }
        let mut longer = file.clone();
        longer.push(0);
        assert!(damaged(&longer));
    }

    #[test]
    fn too_large_is_refused_by_length() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("big.rokanbackup");
        File::create(&path).unwrap().set_len(MAX_FILE + 1).unwrap();
        assert!(matches!(read_bounded(&path), Err(BackupError::TooLarge)));
        let path_small = tmp.path().join("small.rokanbackup");
        let file = sealed();
        std::fs::write(&path_small, &file).unwrap();
        assert_eq!(read_bounded(&path_small).unwrap(), file);
        assert!(matches!(read_bounded(&tmp.path().join("missing")), Err(BackupError::Io(_))));
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_refused_without_blocking() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("fifo.rokanbackup");
        assert!(std::process::Command::new("/usr/bin/mkfifo").arg(&path).status().unwrap().success());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(read_bounded(&path)).unwrap());
        let read = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("read_bounded blocked on a FIFO");
        assert!(matches!(read, Err(BackupError::NotABackup)), "{read:?}");
        assert!(matches!(read_bounded(tmp.path()), Err(BackupError::NotABackup)));
    }

    #[test]
    fn prefs_over_1_mib_are_refused() {
        let big = vec![b' '; MAX_PREFS + 1];
        assert!(matches!(seal(&key(), &header(), &big, b""), Err(BackupError::TooLarge)));
        assert!(seal(&key(), &header(), &big[..MAX_PREFS], b"").is_ok());
        let head = header().encode();
        let mut plain = ((MAX_PREFS + 1) as u32).to_be_bytes().to_vec();
        plain.extend_from_slice(&big);
        let blob = envelope::seal_with(&key(), &head, &compress_to_vec(&plain, 6)).unwrap();
        assert!(matches!(open(&key(), &[&head[..], &blob].concat()), Err(BackupError::TooLarge)));
        let past_end = envelope::seal_with(&key(), &head, &compress_to_vec(&[0, 0, 0, 9, b'{'], 6)).unwrap();
        assert!(damaged(&[&head[..], &past_end].concat()));
    }
}
