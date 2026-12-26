//! SHA-512-crypt accepts at most 16 encoded salt characters. Twelve random bytes
//! encode to exactly 16. The existing ring provider is deprecated for TLS key
//! exchange but supplies the system random source here.

use sha_crypt::{PasswordHasher, ShaCrypt};
use std::io;

pub(super) fn hash(password: &str) -> io::Result<String> {
    let mut salt = [0; 12];
    #[expect(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    provider
        .secure_random
        .fill(&mut salt)
        .map_err(|_| io::Error::other("random salt unavailable"))?;
    ShaCrypt::default()
        .hash_password_with_salt(password.as_bytes(), &salt)
        .map(|hash| hash.as_str().to_owned())
        .map_err(|_| io::Error::other("password hashing failed"))
}

#[test]
fn crypt_uses_distinct_salts() {
    let first = hash("sample").unwrap();
    assert!(first.starts_with("$6$") && first != hash("sample").unwrap());
}
