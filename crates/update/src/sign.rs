//! Sparkle signs every byte preceding the trailing comment, including any newline. The plugin catalog has the same
//! format around JSON and a key of its own. `verify_strict` also refuses weak keys, all zeros among them, for which
//! anyone can make a signature.

use crate::UpdateError::{self, Feed, Length, Signature};
use base64::{Engine, prelude::BASE64_STANDARD as BASE64};
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};

const BLOCK: &[u8] = b"<!-- sparkle-signatures:\nedSignature: ";

pub fn public_key(seed: &[u8; 32]) -> String {
    BASE64.encode(SigningKey::from_bytes(seed).verifying_key().as_bytes())
}

fn signature(seed: &[u8; 32], bytes: &[u8]) -> String {
    BASE64.encode(SigningKey::from_bytes(seed).sign(bytes).to_bytes())
}

pub fn sign_file(seed: &[u8; 32], bytes: &[u8]) -> String {
    format!(r#"sparkle:edSignature="{}" length="{}""#, signature(seed, bytes), bytes.len())
}

pub fn sign_feed(seed: &[u8; 32], content: &[u8]) -> Vec<u8> {
    let tail = format!("{}\nlength: {}\n-->\n", signature(seed, content), content.len());
    [content, BLOCK, tail.as_bytes()].concat()
}

pub(crate) fn decode_signature(text: &str) -> Result<[u8; 64], UpdateError> {
    BASE64.decode(text).map_err(|_| Signature)?.try_into().map_err(|_| Signature)
}

pub fn verify_feed<'a>(signed: &'a [u8], key: &[u8; 32]) -> Result<&'a [u8], UpdateError> {
    let offset = signed.windows(BLOCK.len()).rposition(|w| w == BLOCK).ok_or(Feed)?;
    let (content, block) = signed.split_at(offset);
    let tail = str::from_utf8(&block[BLOCK.len()..]).map_err(|_| Feed)?;
    let (signature, length) = tail.strip_suffix("\n-->\n").and_then(|s| s.split_once("\nlength: ")).ok_or(Feed)?;
    if length.parse::<usize>() != Ok(content.len()) {
        return Err(Length);
    }
    let signature = ed25519_dalek::Signature::from_bytes(&decode_signature(signature)?);
    VerifyingKey::from_bytes(key)
        .and_then(|k| k.verify_strict(content, &signature))
        .map_err(|_| Signature)?;
    Ok(content)
}
