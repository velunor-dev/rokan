//! Persist registers indexed by the high bits of SHA-256. The IP is canonical
//! text and cannot contain the zero byte separating it from the user agent.
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::io;

pub(super) fn hash(ip: &str, ua: &str) -> u64 {
    let digest = Sha256::new().chain_update(ip).chain_update([0]).chain_update(ua).finalize();
    u64::from_be_bytes(digest[..8].try_into().unwrap())
}

#[derive(Clone, Default)]
pub(super) struct Hll<const P: usize>(Vec<u8>);
impl<const P: usize> Hll<P> {
    pub fn insert(&mut self, h: u64) {
        if self.0.is_empty() {
            self.0.resize(1 << P, 0);
        }
        let r = &mut self.0[(h >> (64 - P)) as usize];
        *r = (*r).max(((h << P) | (1 << (P - 1))).leading_zeros() as u8 + 1);
    }
    pub fn merge(&mut self, other: &Self) {
        if self.0.is_empty() {
            self.0.clone_from(&other.0);
        } else {
            for (a, b) in self.0.iter_mut().zip(&other.0) {
                *a = (*a).max(*b);
            }
        }
    }
    pub fn count(&self) -> u64 {
        if self.0.is_empty() {
            return 0;
        }
        let m = self.0.len() as f64;
        let raw = 0.7213 / (1.0 + 1.079 / m) * m * m / self.0.iter().map(|&r| 2f64.powi(-i32::from(r))).sum::<f64>();
        let empty = self.0.iter().filter(|&&r| r == 0).count();
        let estimate = if raw <= 2.5 * m && empty > 0 { m * (m / empty as f64).ln() } else { raw };
        estimate.round() as u64
    }
    pub fn encode(&self) -> String {
        STANDARD.encode(&self.0)
    }
    pub fn decode(s: &str) -> io::Result<Self> {
        let data = STANDARD.decode(s).map_err(|_| io::ErrorKind::InvalidData)?;
        if !data.is_empty() && (data.len() != 1 << P || data.iter().any(|&r| r as usize > 65 - P)) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self(data))
    }
}
