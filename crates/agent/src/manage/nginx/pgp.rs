//! Only v4 public primary keys with definite packet lengths are accepted.
//! Decode every armor block, including additional keys after a valid block.
//! SHA-1 is part of the v4 fingerprint format. Package signatures remain
//! the package manager's responsibility.
//! `key_ids` has the subkeys too: rpm names the one that signed a package.
use base64::{Engine, engine::general_purpose::STANDARD};
use rokan_collect::manage::ManageError::{self, Invalid};
use sha1::{Digest, Sha1};

pub(crate) fn dearmor(armored: &str) -> Result<Vec<u8>, ManageError> {
    let mut bytes = Vec::new();
    let mut lines = armored.lines().map(str::trim);
    while let Some(line) = lines.find(|s| !s.is_empty()) {
        if line != "-----BEGIN PGP PUBLIC KEY BLOCK-----" {
            return Err(Invalid);
        }
        for header in lines.by_ref() {
            if header.is_empty() {
                break;
            }
            if !header.contains(':') {
                return Err(Invalid);
            }
        }
        let mut body = String::new();
        loop {
            let line = lines.next().ok_or(Invalid)?;
            if line == "-----END PGP PUBLIC KEY BLOCK-----" {
                break;
            }
            if let Some(checksum) = line.strip_prefix('=') {
                if checksum.len() != 4 || lines.next() != Some("-----END PGP PUBLIC KEY BLOCK-----") {
                    return Err(Invalid);
                }
                break;
            }
            body.push_str(line);
        }
        if body.is_empty() {
            return Err(Invalid);
        }
        STANDARD.decode_vec(body, &mut bytes).map_err(|_| Invalid)?;
    }
    if bytes.is_empty() {
        return Err(Invalid);
    }
    Ok(bytes)
}

fn packet(input: &mut &[u8]) -> Option<(u8, usize)> {
    let header = input.split_off_first()?;
    let length = |input: &mut &[u8], size| {
        input
            .split_off(..size)
            .map(|bytes| bytes.iter().fold(0usize, |n, &b| (n << 8) | usize::from(b)))
    };
    match header {
        0x80..=0xbf if header & 3 != 3 => Some(((header >> 2) & 15, length(input, 1 << (header & 3))?)),
        0xc0..=0xff => {
            let n = match *input.split_off_first()? {
                first @ 0..=191 => usize::from(first),
                first @ 192..=223 => (usize::from(first - 192) << 8) + length(input, 1)? + 192,
                255 => length(input, 4)?,
                _ => return None,
            };
            Some((header & 63, n))
        }
        _ => None,
    }
}

pub(crate) fn fingerprints(armored: &str) -> Result<Vec<[u8; 20]>, ManageError> {
    Ok(keys(armored)?.into_iter().filter(|key| !key.0).map(|key| key.1).collect())
}

pub(crate) fn key_ids(armored: &str) -> Result<Vec<String>, ManageError> {
    Ok(keys(armored)?.into_iter().map(|(_, key)| hex::encode(&key[12..])).collect())
}

fn keys(armored: &str) -> Result<Vec<(bool, [u8; 20])>, ManageError> {
    let data = dearmor(armored)?;
    let mut input = data.as_slice();
    let mut keys = Vec::new();
    while !input.is_empty() {
        let (tag, size) = packet(&mut input).ok_or(Invalid)?;
        let body = input.split_off(..size).ok_or(Invalid)?;
        match tag {
            6 | 14 if body.first() == Some(&4) && (tag == 6 || !keys.is_empty()) => {
                let len = u16::try_from(size).map_err(|_| Invalid)?;
                keys.push((
                    tag == 14,
                    Sha1::new()
                        .chain_update([0x99])
                        .chain_update(len.to_be_bytes())
                        .chain_update(body)
                        .finalize()
                        .into(),
                ));
            }
            2 | 13 | 14 | 17 if !keys.is_empty() => {}
            _ => return Err(Invalid),
        }
    }
    Ok(keys)
}
