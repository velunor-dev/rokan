//! Who we are and whom we accept. Both sides present a raw Ed25519 public key (RFC 7250) in TLS 1.3 and prove that they
//! hold its private key; a key that is not expected ends the handshake. There are no certificates, names or tickets:
//! resumption is off on both sides, so a removed peer has nothing to come back with.
//! `Keys` is read at each handshake, so a reload applies to the next one.
//! rustls lets a TCP connection through whose other side names no protocol at all, so `spoken` checks what was agreed.
//! QUIC requires an agreement by itself.
//! Reuse the agent's ring backend. It lacks post-quantum algorithms and rustls deprecated its provider in 0.23.48.

use std::collections::HashSet;
use std::io;
use std::sync::{Arc, RwLock};

use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use rokan_collect::tunnel::PublicKey;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{AlwaysResolvesClientRawPublicKeys, Resumption};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms, ring as provider, verify_tls13_signature_with_raw_key};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::server::{AlwaysResolvesServerRawPublicKeys, NoServerSessionStorage};
use rustls::sign::CertifiedKey;
use rustls::version::TLS13;
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig, SignatureScheme};

pub(crate) const ALPN: &[u8] = b"rokan-tunnel/1";

pub(crate) type Keys = Arc<RwLock<HashSet<PublicKey>>>;

/// A new private key as PKCS #8, and its public key.
pub fn generate() -> (Vec<u8>, PublicKey) {
    let document = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).expect("the system has randomness");
    let key = public(document.as_ref()).expect("a generated key is valid");
    (document.as_ref().to_vec(), key)
}

/// The public key of a private key that `generate` made.
pub fn public(document: &[u8]) -> Option<PublicKey> {
    let pair = Ed25519KeyPair::from_pkcs8(document).ok()?;
    PublicKey::from_raw(pair.public_key().as_ref())
}

pub(crate) fn spoken(protocol: Option<&[u8]>) -> io::Result<()> {
    (protocol == Some(ALPN))
        .then_some(())
        .ok_or_else(|| io::Error::other("the other side speaks another protocol"))
}

#[derive(Debug)]
struct Pinned {
    keys: Keys,
    algorithms: WebPkiSupportedAlgorithms,
}

impl Pinned {
    fn check(&self, key: &CertificateDer<'_>) -> Result<(), Error> {
        PublicKey::from_spki(key)
            .is_some_and(|key| self.keys.read().is_ok_and(|keys| keys.contains(&key)))
            .then_some(())
            .ok_or(Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure))
    }
}

macro_rules! raw_keys {
    () => {
        fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
            Err(Error::General("TLS 1.3 only".into()))
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            key: &CertificateDer<'_>,
            signature: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, Error> {
            verify_tls13_signature_with_raw_key(message, &SubjectPublicKeyInfoDer::from(key.as_ref()), signature, &self.algorithms)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.algorithms.supported_schemes()
        }

        fn requires_raw_public_keys(&self) -> bool {
            true
        }
    };
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        key: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.check(key).map(|()| ServerCertVerified::assertion())
    }

    raw_keys!();
}

impl ClientCertVerifier for Pinned {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(&self, key: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: UnixTime) -> Result<ClientCertVerified, Error> {
        self.check(key).map(|()| ClientCertVerified::assertion())
    }

    raw_keys!();
}

pub(crate) struct Identity {
    pub public: PublicKey,
    pub document: Vec<u8>,
    key: Arc<CertifiedKey>,
    provider: Arc<CryptoProvider>,
}

impl Identity {
    pub fn new(document: &[u8]) -> io::Result<Self> {
        let invalid = || io::Error::other("the key is not a valid private key");
        #[expect(deprecated)]
        let provider = Arc::new(provider::default_provider());
        let key = provider
            .key_provider
            .load_private_key(PrivatePkcs8KeyDer::from(document.to_vec()).into())
            .map_err(|_| invalid())?;
        let public = public(document).ok_or_else(invalid)?;
        let spki = key.public_key().ok_or_else(invalid)?.to_vec();
        Ok(Self {
            public,
            document: document.to_vec(),
            key: Arc::new(CertifiedKey::new(vec![CertificateDer::from(spki)], key)),
            provider,
        })
    }

    fn verifier(&self, keys: Keys) -> Arc<Pinned> {
        Arc::new(Pinned {
            keys,
            algorithms: self.provider.signature_verification_algorithms,
        })
    }

    pub fn client(&self, peer: &PublicKey) -> ClientConfig {
        let keys = Arc::new(RwLock::new(HashSet::from([peer.clone()])));
        let mut config = ClientConfig::builder_with_provider(self.provider.clone())
            .with_protocol_versions(&[&TLS13])
            .expect("ring has TLS 1.3")
            .dangerous()
            .with_custom_certificate_verifier(self.verifier(keys))
            .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(self.key.clone())));
        config.enable_sni = false;
        config.resumption = Resumption::disabled();
        config.alpn_protocols = vec![ALPN.to_vec()];
        config
    }

    pub fn server(&self, keys: Keys) -> ServerConfig {
        let mut config = ServerConfig::builder_with_provider(self.provider.clone())
            .with_protocol_versions(&[&TLS13])
            .expect("ring has TLS 1.3")
            .with_client_cert_verifier(self.verifier(keys))
            .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(self.key.clone())));
        config.session_storage = Arc::new(NoServerSessionStorage {});
        config.send_tls13_tickets = 0;
        config.alpn_protocols = vec![ALPN.to_vec()];
        config
    }
}
