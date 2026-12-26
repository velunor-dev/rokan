//! ES256 uses fixed-width R || S. The thumbprint includes only required JWK
//! members, in lexical order, with no whitespace.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    rand::SystemRandom,
    signature::{self, EcdsaKeyPair, KeyPair},
};
use serde_json::json;
use sha2::{Digest, Sha256};

pub struct AccountKey(EcdsaKeyPair);
pub fn thumbprint(data: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(data))
}
impl AccountKey {
    pub fn generate() -> (Self, Vec<u8>) {
        let doc = EcdsaKeyPair::generate_pkcs8(&signature::ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new()).expect("P-256 generation failed");
        (Self::from_pkcs8(doc.as_ref()).expect("invalid generated P-256 key"), doc.as_ref().to_vec())
    }
    pub fn from_pkcs8(bytes: &[u8]) -> Result<Self, ring::error::KeyRejected> {
        EcdsaKeyPair::from_pkcs8(&signature::ECDSA_P256_SHA256_FIXED_SIGNING, bytes, &SystemRandom::new()).map(Self)
    }
    fn jwk(&self) -> serde_json::Value {
        let point = self.0.public_key().as_ref();
        json!({"crv":"P-256","kty":"EC","x":URL_SAFE_NO_PAD.encode(&point[1..33]),"y":URL_SAFE_NO_PAD.encode(&point[33..])})
    }
    pub fn jwk_thumbprint(&self) -> String {
        thumbprint(self.jwk().to_string().as_bytes())
    }
    pub fn sign(&self, url: &str, nonce: &str, kid: Option<&str>, payload: Option<&[u8]>) -> Vec<u8> {
        let mut header = json!({"alg":"ES256","url":url,"nonce":nonce});
        if let Some(kid) = kid {
            header["kid"] = kid.into()
        } else {
            header["jwk"] = self.jwk()
        }
        let protected = URL_SAFE_NO_PAD.encode(header.to_string());
        let payload = URL_SAFE_NO_PAD.encode(payload.unwrap_or_default());
        let signature = self
            .0
            .sign(&SystemRandom::new(), format!("{protected}.{payload}").as_bytes())
            .expect("ES256 signing failed");
        json!({"protected":protected,"payload":payload,"signature":URL_SAFE_NO_PAD.encode(signature.as_ref())})
            .to_string()
            .into_bytes()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rfc7638() {
        let jwk = r#"{"e":"AQAB","kty":"RSA","n":"0vx7agoebGcQSuuPiLJXZptN9nndrQmbXEps2aiAFbWhM78LhWx4cbbfAAtVT86zwu1RK7aPFFxuhDR1L6tSoc_BJECPebWKRXjBZCiFV4n3oknjhMstn64tZ_2W-5JsGY4Hc5n9yBXArwl93lqt7_RN5w6Cf0h4QyQ5v-65YGjQR0_FDW2QvzqY368QQMicAtaSqzs8KJZgnYb9c7d0zgdAZHzu6qMQvRL5hajrn1n91CbOpbISD08qNLyrdkt-bFTWhAI4vMQFh6WeZu0fM4lFd2NcRwr3XPksINHaQ-G_xBniIqbw0Ls1jF44-csFCur-kEgU8awapJzKnqDKgw"}"#;
        assert_eq!(thumbprint(jwk.as_bytes()), "NzbLsXh8uDCcd-6MNwXF4W_7noWXFZAfHkxZsRGC9Xs");
    }
    #[test]
    fn verify_post_as_get() {
        let (key, der) = AccountKey::generate();
        let restored = AccountKey::from_pkcs8(&der).unwrap();
        assert_eq!(key.jwk_thumbprint(), restored.jwk_thumbprint());
        let signed: serde_json::Value = serde_json::from_slice(&restored.sign("https://ca/order", "nonce", Some("kid"), None)).unwrap();
        assert_eq!(signed["payload"], "");
        let input = format!("{}.", signed["protected"].as_str().unwrap());
        signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, key.0.public_key())
            .verify(input.as_bytes(), &URL_SAFE_NO_PAD.decode(signed["signature"].as_str().unwrap()).unwrap())
            .unwrap();
    }
}
