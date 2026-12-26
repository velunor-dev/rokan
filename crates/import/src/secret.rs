//! Imported secrets and FinalShell password decoding.
//!
//! FinalShell stores `Base64(head || DES-ECB-PKCS5(password))`. The 8 head bytes are signed Java
//! bytes that seed `java.util.Random` streams; the DES key is the first 8 bytes of the MD5 of 64
//! bytes derived from them. The stored value contains everything needed to decode it.
//!
//! Decoded bytes, key material, the digest and the plaintext live in `Zeroizing` buffers; the DES
//! key schedule is wiped by the `des` crate's `zeroize` feature. FinalShell ciphertext is kept
//! encoded inside `Secret` and decoded only by `reveal`.

use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use des::Des;
use des::cipher::consts::U8;
use des::cipher::{Array, BlockCipherDecrypt, KeyInit};
use md5::digest::Output;
use md5::{Digest, Md5};
use zeroize::Zeroizing;

#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Kind);

#[derive(Clone, PartialEq, Eq)]
enum Kind {
    Plain(Zeroizing<String>),
    FinalShell(Zeroizing<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Undecryptable;

impl Secret {
    pub fn plain(value: Zeroizing<String>) -> Secret {
        Secret(Kind::Plain(value))
    }

    pub(crate) fn finalshell(encoded: Zeroizing<String>) -> Secret {
        Secret(Kind::FinalShell(encoded))
    }

    pub fn reveal(&self) -> Result<Zeroizing<String>, Undecryptable> {
        match &self.0 {
            Kind::Plain(value) => Ok(value.clone()),
            Kind::FinalShell(encoded) => decode_finalshell(encoded),
        }
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

impl fmt::Display for Undecryptable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("password could not be decrypted")
    }
}

impl std::error::Error for Undecryptable {}

pub(crate) fn decode_finalshell(encoded: &str) -> Result<Zeroizing<String>, Undecryptable> {
    let mut buf = Zeroizing::new(Vec::new());
    STANDARD.decode_vec(encoded, &mut buf).map_err(|_| Undecryptable)?;
    let Some((head, ct)) = buf.split_first_chunk_mut::<8>() else {
        return Err(Undecryptable);
    };
    if ct.is_empty() || ct.len() % 8 != 0 {
        return Err(Undecryptable);
    }
    let (blocks, _) = Array::slice_as_chunks_mut(ct);
    cipher(head)?.decrypt_blocks(blocks);
    let pad = usize::from(ct[ct.len() - 1]);
    if !(1..=8).contains(&pad) || ct[ct.len() - pad..].iter().any(|&b| usize::from(b) != pad) {
        return Err(Undecryptable);
    }
    let plain = std::str::from_utf8(&ct[..ct.len() - pad]).map_err(|_| Undecryptable)?;
    Ok(Zeroizing::new(plain.to_owned()))
}

fn cipher(head: &[u8; 8]) -> Result<Des, Undecryptable> {
    let head = head.map(|b| i64::from(b as i8));
    let divisor = JavaRandom::new(head[5]).next_int(127);
    if divisor == 0 {
        return Err(Undecryptable);
    }
    let mut r = JavaRandom::new(3680984568597093857 / i64::from(divisor));
    for _ in 0..head[0].max(0) {
        r.next_long();
    }
    let mut r2 = JavaRandom::new(r.next_long());
    let mut material = Zeroizing::new([[0u8; 8]; 8]);
    material[0] = head[4].to_be_bytes();
    material[1] = r2.next_long().to_be_bytes();
    material[2] = head[7].to_be_bytes();
    material[3] = head[3].to_be_bytes();
    material[4] = r2.next_long().to_be_bytes();
    material[5] = head[1].to_be_bytes();
    material[6] = r.next_long().to_be_bytes();
    material[7] = head[2].to_be_bytes();
    let mut digest = Zeroizing::new(Output::<Md5>::default());
    Md5::new_with_prefix(material.as_flattened()).finalize_into(&mut digest);
    Ok(Des::new(digest.split_ref::<U8>().0))
}

struct JavaRandom {
    seed: i64,
}

impl JavaRandom {
    const MULTIPLIER: i64 = 0x5DEECE66D;
    const MASK: i64 = (1 << 48) - 1;

    fn new(seed: i64) -> JavaRandom {
        JavaRandom {
            seed: (seed ^ Self::MULTIPLIER) & Self::MASK,
        }
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.seed = self.seed.wrapping_mul(Self::MULTIPLIER).wrapping_add(0xB) & Self::MASK;
        (self.seed >> (48 - bits)) as i32
    }

    fn next_int(&mut self, bound: i32) -> i32 {
        if bound & (bound - 1) == 0 {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let val = bits % bound;
            if bits.wrapping_sub(val).wrapping_add(bound - 1) >= 0 {
                return val;
            }
        }
    }

    fn next_long(&mut self) -> i64 {
        (i64::from(self.next(32)) << 32).wrapping_add(i64::from(self.next(32)))
    }
}

#[cfg(test)]
mod tests {
    use des::cipher::BlockCipherEncrypt;

    use super::*;

    const HEAD: [i8; 8] = [3, 7, 11, 13, 17, 19, 23, 29];

    fn encode_padded(head: [i8; 8], padded: &[u8]) -> String {
        let head = head.map(|b| b as u8);
        let mut buf = head.to_vec();
        buf.extend_from_slice(padded);
        let (blocks, _) = Array::slice_as_chunks_mut(&mut buf[8..]);
        cipher(&head).unwrap().encrypt_blocks(blocks);
        STANDARD.encode(buf)
    }

    fn encode(head: [i8; 8], plain: &str) -> String {
        let pad = 8 - plain.len() % 8;
        let mut padded = plain.as_bytes().to_vec();
        padded.resize(plain.len() + pad, pad as u8);
        encode_padded(head, &padded)
    }

    fn decode(encoded: &str) -> Result<String, Undecryptable> {
        decode_finalshell(encoded).map(|plain| plain.to_string())
    }

    #[test]
    fn decodes_public_vectors() {
        for encoded in [
            "UU8hWV51DmVNgmX/pUd0LlaEo53VTa6s",
            "OGNqLj1Le11Br3AIelAiPaDJpfhBzmEN",
            "LABpMVJ5IAufWGUiMDLFm1KLFStvYimb",
        ] {
            assert_eq!(decode(encoded).as_deref(), Ok("beac3d85988e"));
        }
        assert_eq!(decode("AwcLDRETFx1OXQgZJNatCplesw+x/P04").as_deref(), Ok("meatshell-test"));
        assert_eq!(decode("P0ozS3J4AWkNuqb4kAgtdw==").as_deref(), Ok("centos"));
    }

    #[test]
    fn rejects_malformed() {
        let mut zero_divisor = [1u8; 16];
        zero_divisor[5] = 52;
        assert_eq!(JavaRandom::new(52).next_int(127), 0);
        let samples = [
            String::new(),
            "abc".to_owned(),
            "!!!!".to_owned(),
            STANDARD.encode([1u8; 8]),
            STANDARD.encode([1u8; 15]),
            STANDARD.encode([1u8; 20]),
            STANDARD.encode(zero_divisor),
            encode_padded(HEAD, b"abcdefg\x00"),
            encode_padded(HEAD, &[9; 8]),
            encode_padded(HEAD, b"abcdef\x01\x02"),
            encode_padded(HEAD, &[0xff, 7, 7, 7, 7, 7, 7, 7]),
        ];
        for encoded in samples {
            assert_eq!(decode(&encoded), Err(Undecryptable), "{encoded}");
        }
    }

    #[test]
    fn negative_head_bytes() {
        let encoded = encode([-3, 7, -11, 13, -17, 19, -23, 29], "p@ss 中文");
        assert_eq!(decode(&encoded).as_deref(), Ok("p@ss 中文"));
    }

    #[test]
    fn roundtrip_with_test_encoder() {
        for plain in ["", "p@ss 中文", "1234567", "12345678", "123456789"] {
            assert_eq!(decode(&encode(HEAD, plain)).as_deref(), Ok(plain));
        }
    }

    #[test]
    fn secret_debug_hides_value() {
        let plain = Secret::plain(Zeroizing::new("hunter2".to_owned()));
        let encoded = Secret::finalshell(Zeroizing::new("UU8hWV51DmVNgmX/pUd0LlaEo53VTa6s".to_owned()));
        assert_eq!(format!("{plain:?}"), "Secret(..)");
        assert_eq!(format!("{encoded:?}"), "Secret(..)");
    }
}
