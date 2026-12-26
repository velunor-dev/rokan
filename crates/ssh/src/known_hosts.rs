//! OpenSSH known_hosts lookup. Match the ASCII-lowercase host at port 22 and `[host]:port`
//! elsewhere, including for salted HMAC-SHA1 names. A negative pattern vetoes the line. Flag
//! malformed matching entries and unparseable host fields for trust.rs so they cannot silently
//! become unknown hosts.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use ssh_key::PublicKey;

use crate::Endpoint;

#[derive(Debug)]
pub struct KnownHostsFile {
    lines: Vec<Line>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Lookup {
    pub keys: Vec<PublicKey>,
    pub revoked: Vec<PublicKey>,
    pub cert_authority: bool,
    pub unparsed_match: bool,
}

#[derive(Debug)]
struct Line {
    hosts: Option<Vec<Pattern>>,
    kind: Kind,
}

#[derive(Debug)]
enum Kind {
    Bad,
    Key(PublicKey),
    Revoked(PublicKey),
    CertAuthority,
}

#[derive(Debug)]
struct Pattern {
    negated: bool,
    name: Name,
}

#[derive(Debug)]
enum Name {
    Glob(Vec<char>),
    Hashed { salt: Vec<u8>, hash: Vec<u8> },
}

impl KnownHostsFile {
    pub fn parse(text: &str) -> KnownHostsFile {
        let lines = text
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let first = fields.next().filter(|f| !f.starts_with('#'))?;
                let (marker, hosts) = match first.strip_prefix('@') {
                    Some(marker) => (Some(marker), fields.next()),
                    None => (None, Some(first)),
                };
                let hosts = hosts.and_then(parse_hosts);
                let kind = match hosts {
                    Some(_) => parse_kind(marker, fields).unwrap_or(Kind::Bad),
                    None => Kind::Bad,
                };
                Some(Line { hosts, kind })
            })
            .collect();
        KnownHostsFile { lines }
    }

    pub fn lookup(&self, endpoint: &Endpoint) -> Lookup {
        let host = endpoint.host.to_ascii_lowercase();
        let name = match endpoint.port {
            22 => host,
            port => format!("[{host}]:{port}"),
        };
        let mut found = Lookup::default();
        for line in &self.lines {
            if !line.hosts.as_ref().is_none_or(|hosts| matches(hosts, &name)) {
                continue;
            }
            match &line.kind {
                Kind::Bad => found.unparsed_match = true,
                Kind::Key(key) => found.keys.push(key.clone()),
                Kind::Revoked(key) => found.revoked.push(key.clone()),
                Kind::CertAuthority => found.cert_authority = true,
            }
        }
        found
    }
}

fn parse_kind<'a>(marker: Option<&str>, mut fields: impl Iterator<Item = &'a str>) -> Option<Kind> {
    let (ty, data) = (fields.next()?, fields.next()?);
    let key = PublicKey::from_openssh(&format!("{ty} {data}")).ok()?;
    match marker {
        None => Some(Kind::Key(key)),
        Some("revoked") => Some(Kind::Revoked(key)),
        Some("cert-authority") => Some(Kind::CertAuthority),
        Some(_) => None,
    }
}

fn parse_hosts(field: &str) -> Option<Vec<Pattern>> {
    field
        .split(',')
        .map(|pattern| {
            let (negated, pattern) = match pattern.strip_prefix('!') {
                Some(rest) => (true, rest),
                None => (false, pattern),
            };
            let name = if pattern.starts_with('|') {
                let (salt, hash) = pattern.strip_prefix("|1|")?.split_once('|')?;
                let (salt, hash) = (STANDARD.decode(salt).ok()?, STANDARD.decode(hash).ok()?);
                (hash.len() == 20).then_some(Name::Hashed { salt, hash })?
            } else {
                Name::Glob(pattern.to_ascii_lowercase().chars().collect())
            };
            Some(Pattern { negated, name })
        })
        .collect()
}

fn matches(hosts: &[Pattern], name: &str) -> bool {
    let chars: Vec<char> = name.chars().collect();
    let mut hit = false;
    for pattern in hosts {
        let matched = match &pattern.name {
            Name::Glob(glob) => glob_match(glob, &chars),
            Name::Hashed { salt, hash } => Hmac::<Sha1>::new_from_slice(salt).is_ok_and(|mac| mac.chain_update(name).verify_slice(hash).is_ok()),
        };
        if matched && pattern.negated {
            return false;
        }
        hit |= matched;
    }
    hit
}

fn glob_match(glob: &[char], text: &[char]) -> bool {
    let (mut g, mut t) = (0, 0);
    let mut star = None;
    while t < text.len() {
        if g < glob.len() && glob[g] == '*' {
            star = Some((g, t));
            g += 1;
        } else if g < glob.len() && (glob[g] == '?' || glob[g] == text[t]) {
            g += 1;
            t += 1;
        } else if let Some((sg, st)) = star {
            g = sg + 1;
            t = st + 1;
            star = Some((sg, st + 1));
        } else {
            return false;
        }
    }
    glob[g..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    const K1: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIE+4+nhT5GKF66GkjRQ82OBRaHwBi4P9csPQd+DyQuue";
    const K2: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIOAt/gkxjf1jAUXvy2SZGIEDdxbMkvYhxDrsLavloNy5";
    const K3: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIN200Ap19G94L/fVSuJmTjuYfl+15HUq/q0BO4CDuk27";
    const HASHED_22: &str = "|1|Qexs9C+AqWwwotgFIRulGjarwd4=|0GSDZCHUvvVBwjHuM7/rMgV2HS4=";
    const HASHED_2222: &str = "|1|pTYvCxnNTZd2SVSYLMPHfhyhd7M=|yg46Y6w7+Usegg7DuNIaHsYbMoo=";

    fn key(b64: &str) -> PublicKey {
        PublicKey::from_openssh(&format!("ssh-ed25519 {b64}")).unwrap()
    }

    fn lookup(text: &str, host: &str, port: u16) -> Lookup {
        KnownHostsFile::parse(text).lookup(&Endpoint { host: host.to_owned(), port })
    }

    #[test]
    fn parses_comments_blank_lines_and_line_endings() {
        let text = format!(
            "# comment\n\n   \n  example.com ssh-ed25519 {K1} user@laptop\r\n\
             other.example\tssh-ed25519 {K2}\r\n#example.com ssh-ed25519 {K3}\n"
        );
        assert_eq!(lookup(&text, "example.com", 22).keys, [key(K1)]);
        assert_eq!(lookup(&text, "other.example", 22).keys, [key(K2)]);
        assert_eq!(lookup(&text, "missing.example", 22), Lookup::default());
    }

    #[test]
    fn matches_host_patterns() {
        let cases = [
            ("example.com", "example.com", 22, true),
            ("example.com", "example.com", 2222, false),
            ("[example.com]:2222", "example.com", 2222, true),
            ("[example.com]:2222", "example.com", 22, false),
            ("*.example.com", "a.example.com", 22, true),
            ("*.example.com", "example.com", 22, false),
            ("host?", "host1", 22, true),
            ("host?", "host12", 22, false),
            ("*.example.com,!bad.example.com", "bad.example.com", 22, false),
            ("*.example.com,!bad.example.com", "good.example.com", 22, true),
            ("a.example,b.example", "b.example", 22, true),
            ("EXAMPLE.com", "example.com", 22, true),
            ("::1", "::1", 22, true),
            ("::1", "::1", 2222, false),
            ("[::1]:2222", "::1", 2222, true),
            ("[::1]:2222", "::1", 22, false),
            (HASHED_22, "hashed.example", 22, true),
            (HASHED_22, "hashed.example", 2222, false),
            (HASHED_22, "HASHED.example", 22, true),
            (HASHED_2222, "hashed.example", 2222, true),
            (HASHED_2222, "hashed.example", 22, false),
        ];
        for (hosts, host, port, hit) in cases {
            let found = lookup(&format!("{hosts} ssh-ed25519 {K1}"), host, port);
            let expected = Lookup {
                keys: if hit { vec![key(K1)] } else { vec![] },
                ..Lookup::default()
            };
            assert_eq!(found, expected, "{hosts} vs {host}:{port}");
        }
    }

    #[test]
    fn sorts_markers() {
        let text = format!(
            "@revoked example.com ssh-ed25519 {K1}\n\
             @cert-authority *.example.com ssh-ed25519 {K2}\n\
             example.com ssh-ed25519 {K3}\n"
        );
        let plain = lookup(&text, "example.com", 22);
        assert_eq!(plain.keys, [key(K3)]);
        assert_eq!(plain.revoked, [key(K1)]);
        assert!(!plain.cert_authority);
        let sub = lookup(&text, "a.example.com", 22);
        assert_eq!(
            sub,
            Lookup {
                cert_authority: true,
                ..Lookup::default()
            }
        );
    }

    #[test]
    fn bad_lines_flag_only_their_hosts() {
        let cases = [
            ("other.example garbage".to_owned(), "example.com", false),
            ("other.example garbage".to_owned(), "other.example", true),
            ("other.example ssh-ed25519".to_owned(), "example.com", false),
            ("example.com".to_owned(), "example.com", true),
            ("example.com ssh-ed25519 !!!notbase64".to_owned(), "example.com", true),
            (format!("example.com ssh-rsa {K1}"), "example.com", true),
            (format!("@unknown example.com ssh-ed25519 {K1}"), "example.com", true),
            (format!("@unknown other.example ssh-ed25519 {K1}"), "example.com", false),
            (format!("|1|!!!!|0GSDZCHUvvVBwjHuM7/rMgV2HS4= ssh-ed25519 {K1}"), "hashed.example", true),
            (format!("|1|Qexs9C+AqWwwotgFIRulGjarwd4=|AAAA ssh-ed25519 {K1}"), "example.com", true),
            (format!("other.example,|1|x ssh-ed25519 {K1}"), "example.com", true),
        ];
        for (bad, host, unparsed) in cases {
            let text = format!("{bad}\nexample.com ssh-ed25519 {K2}\nother.example ssh-ed25519 {K3}\n");
            assert_eq!(lookup(&text, host, 22).unparsed_match, unparsed, "{bad:?} vs {host}");
            assert_eq!(lookup(&text, "example.com", 22).keys, [key(K2)], "{bad:?}");
            assert_eq!(lookup(&text, "other.example", 22).keys, [key(K3)], "{bad:?}");
        }
    }
}
