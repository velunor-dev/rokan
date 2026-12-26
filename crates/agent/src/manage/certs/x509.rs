//! Only the first certificate block reaches the PEM decoder. A bundle may contain
//! unrelated material before or after it, including a private key.

use std::collections::HashSet;
use std::path::Path;

use rokan_collect::manage::{Cert, CertProblem};
use sha2::{Digest, Sha256};
use x509_cert::{
    Certificate,
    der::{
        Decode,
        asn1::{AnyRef, ObjectIdentifier, UintRef},
        pem,
    },
    ext::pkix::{SubjectAltName, name::GeneralName},
};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

fn key(cert: &Certificate) -> Option<String> {
    let spki = cert.tbs_certificate().subject_public_key_info();
    let oid = spki.algorithm.oid.to_string();
    match oid.as_str() {
        "1.2.840.113549.1.1.1" | "1.2.840.113549.1.1.10" => {
            let rsa = AnyRef::from_der(spki.subject_public_key.as_bytes()?).ok()?;
            let n = rsa
                .sequence(|reader| -> x509_cert::der::Result<_> {
                    let n = UintRef::decode(reader)?;
                    UintRef::decode(reader)?;
                    Ok(n)
                })
                .ok()?;
            let bytes = n.as_bytes();
            let bits = bytes.len() * 8 - bytes.first()?.leading_zeros() as usize;
            Some(format!("RSA {bits}"))
        }
        "1.2.840.10045.2.1" => {
            let curve = spki.algorithm.parameters.as_ref()?.decode_as::<ObjectIdentifier>().ok()?.to_string();
            let label = match curve.as_str() {
                "1.2.840.10045.3.1.7" => "P-256",
                "1.3.132.0.34" => "P-384",
                "1.3.132.0.35" => "P-521",
                _ => &curve,
            };
            Some(format!("ECDSA {label}"))
        }
        "1.3.101.112" => Some("Ed25519".into()),
        _ => Some(oid),
    }
}

pub(super) fn parse(data: &[u8]) -> Option<Cert> {
    const BEGIN: &[u8] = b"-----BEGIN CERTIFICATE-----";
    const END: &[u8] = b"-----END CERTIFICATE-----";
    let block = &data[data.windows(BEGIN.len()).position(|s| s == BEGIN)?..];
    let end = block.windows(END.len()).position(|s| s == END)? + END.len();
    let (_, der) = pem::decode_vec(&block[..end]).ok()?;
    let cert = Certificate::from_der(&der).ok()?;
    let tbs = cert.tbs_certificate();
    let mut names: Vec<String> = tbs.subject().common_name().ok().flatten().map(String::from).into_iter().collect();
    let mut dns_names = None;
    if let Some((_, san)) = tbs.get_extension::<SubjectAltName>().ok()? {
        let mut seen = HashSet::new();
        let mut coverage = Vec::new();
        for name in san.0 {
            if let GeneralName::DnsName(dns) = name
                && seen.insert(dns.as_str().to_ascii_lowercase())
            {
                coverage.push(dns.as_str().to_owned());
                if !names.first().is_some_and(|cn| cn.eq_ignore_ascii_case(dns.as_str())) {
                    names.push(dns.as_str().to_owned());
                }
            }
        }
        dns_names = Some(coverage);
    }
    let issuer = tbs.issuer();
    let mut parts = Vec::<String>::new();
    for field in [issuer.organization(), issuer.common_name()] {
        if let Ok(Some(s)) = field {
            parts.push(s.into());
        }
    }
    parts.dedup();
    let serial = tbs.serial_number().as_bytes();
    Some(Cert {
        dns_names,
        names,
        issuer: parts.join(" "),
        not_before: tbs.validity().not_before.to_unix_duration().as_secs(),
        not_after: tbs.validity().not_after.to_unix_duration().as_secs(),
        serial: hex(match serial {
            [0, rest @ ..] if !rest.is_empty() => rest,
            _ => serial,
        }),
        fingerprint: hex(&Sha256::digest(der)),
        key: key(&cert)?,
        paths: Vec::new(),
        binding: None,
        rokan: None,
        certbot: None,
        sites: Vec::new(),
    })
}

pub(in crate::manage) fn read(path: &Path) -> Result<Cert, CertProblem> {
    parse(&super::read_file(path, rokan_collect::BODY_LIMIT)?).ok_or(CertProblem::NotCertificate)
}
