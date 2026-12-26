//! PKCS#10 uses DER-encoded ECDSA signatures. Inputs are a freshly generated
//! P-256 key and the validated, nonempty order identifiers.
use ring::{
    rand::SystemRandom,
    signature::{self, KeyPair},
};
use x509_cert::{
    AlgorithmIdentifier, SubjectPublicKeyInfo,
    der::{
        Encode,
        asn1::{Any, BitString, Ia5String, ObjectIdentifier},
    },
    ext::{
        ToExtension,
        pkix::{SubjectAltName, name::GeneralName},
    },
    request::{CertReq, CertReqInfo, ExtensionReq},
};

pub fn build(key_pkcs8: &[u8], domains: &[String]) -> Vec<u8> {
    let rng = SystemRandom::new();
    let key = signature::EcdsaKeyPair::from_pkcs8(&signature::ECDSA_P256_SHA256_ASN1_SIGNING, key_pkcs8, &rng).expect("invalid generated key");
    let subject = format!("CN={}", domains[0]).parse().expect("validated DNS name");
    let names = domains
        .iter()
        .map(|d| GeneralName::DnsName(Ia5String::new(d).expect("ASCII DNS name")))
        .collect();
    let extension = SubjectAltName(names).to_extension(&subject, &[]).unwrap();
    let info = CertReqInfo {
        version: Default::default(),
        subject,
        public_key: SubjectPublicKeyInfo {
            algorithm: AlgorithmIdentifier {
                oid: ObjectIdentifier::new_unwrap("1.2.840.10045.2.1"),
                parameters: Some(Any::encode_from(&ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7")).unwrap()),
            },
            subject_public_key: BitString::from_bytes(key.public_key().as_ref()).unwrap(),
        },
        attributes: vec![ExtensionReq(vec![extension]).try_into().unwrap()].try_into().unwrap(),
    };
    let sig = key.sign(&rng, &info.to_der().unwrap()).expect("CSR signing failed");
    CertReq {
        info,
        algorithm: AlgorithmIdentifier {
            oid: ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.2"),
            parameters: None,
        },
        signature: BitString::from_bytes(sig.as_ref()).unwrap(),
    }
    .to_der()
    .unwrap()
}
#[test]
fn request_contains_all_names() {
    use x509_cert::der::Decode;
    let (_, der) = super::jws::AccountKey::generate();
    let req = CertReq::from_der(&build(&der, &["example.org".into(), "*.example.org".into()])).unwrap();
    assert_eq!(req.info.subject.to_string(), "CN=example.org");
    assert_eq!(req.algorithm.oid.to_string(), "1.2.840.10045.4.3.2");
    let extensions = req
        .info
        .attributes
        .iter()
        .next()
        .unwrap()
        .values
        .iter()
        .next()
        .unwrap()
        .decode_as::<Vec<x509_cert::ext::Extension>>()
        .unwrap();
    let san = SubjectAltName::from_der(extensions[0].extn_value.as_bytes()).unwrap();
    assert_eq!(
        san.0,
        ["example.org", "*.example.org"].map(|d| GeneralName::DnsName(Ia5String::new(d).unwrap()))
    );
    signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_ASN1, req.info.public_key.subject_public_key.raw_bytes())
        .verify(&req.info.to_der().unwrap(), req.signature.raw_bytes())
        .unwrap();
}
