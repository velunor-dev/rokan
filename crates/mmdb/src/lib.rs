//! MMDB search records use a node-relative data offset including the 16-byte
//! separator. Encoded value pointers are relative to the start of their own
//! section. Validate and cache referenced country records once, off the socket
//! thread. Decode ASN records only for the addresses requested. Bound recursion
//! and pointer expansion independently of file size.
use std::io::Read;
use std::{collections::HashMap, fs, io, net::IpAddr, path::Path};

pub const LIMIT: usize = 64 << 20;
const MARKER: &[u8] = b"\xab\xcd\xefMaxMind.com";
const BAD: io::ErrorKind = io::ErrorKind::InvalidData;

enum Value<'a> {
    Map(Vec<(&'a str, Self)>),
    Text(&'a str),
    Number(u64),
    Other,
}
impl<'a> Value<'a> {
    fn get(&self, key: &str) -> Option<&Self> {
        let Self::Map(fields) = self else { return None };
        fields.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }
    fn number(&self, key: &str) -> io::Result<usize> {
        match self.get(key) {
            Some(Self::Number(n)) => usize::try_from(*n).map_err(|_| BAD.into()),
            _ => Err(BAD.into()),
        }
    }
    fn text(&self) -> io::Result<&'a str> {
        match self {
            Self::Text(s) => Ok(s),
            _ => Err(BAD.into()),
        }
    }
}
fn take<'a>(src: &mut &'a [u8], n: usize) -> io::Result<&'a [u8]> {
    src.split_off(..n).ok_or(BAD.into())
}
fn int(src: &mut &[u8], n: usize) -> io::Result<usize> {
    Ok(take(src, n)?.iter().fold(0, |a, &b| (a << 8) | usize::from(b)))
}
fn decode<'a>(base: &'a [u8], src: &mut &'a [u8], depth: u8, budget: &mut u32) -> io::Result<Value<'a>> {
    if depth > 32 || *budget == 0 {
        return Err(BAD.into());
    }
    *budget -= 1;
    let head = int(src, 1)?;
    let mut kind = head >> 5;
    if kind == 1 {
        let size = ((head >> 3) & 3) + 1;
        let extra = if size == 4 { 0 } else { (head & 7) << (8 * size) };
        let offset = extra + int(src, size)? + [0, 0, 2048, 526336, 0][size];
        return decode(base, &mut base.get(offset..).ok_or(BAD)?, depth + 1, budget);
    }
    if kind == 0 {
        kind = 7 + int(src, 1)?;
    }
    let size = match head & 31 {
        29 => 29 + int(src, 1)?,
        30 => 285 + int(src, 2)?,
        31 => 65821 + int(src, 3)?,
        n => n,
    };
    match kind {
        2 if size <= 1024 => Ok(Value::Text(std::str::from_utf8(take(src, size)?).map_err(|_| BAD)?)),
        5 | 6 | 9 if size <= 8 => Ok(Value::Number(int(src, size)? as u64)),
        7 => {
            let mut entries = vec![];
            for _ in 0..size {
                let key = decode(base, src, depth + 1, budget)?.text()?;
                let value = decode(base, src, depth + 1, budget)?;
                entries.push((key, value));
            }
            Ok(Value::Map(entries))
        }
        11 => {
            for _ in 0..size {
                decode(base, src, depth + 1, budget)?;
            }
            Ok(Value::Other)
        }
        14 if size <= 1 => Ok(Value::Other),
        3 | 4 | 8 | 10 | 15 => {
            take(src, size)?;
            Ok(Value::Other)
        }
        _ => Err(BAD.into()),
    }
}
fn record(base: &[u8], offset: usize) -> io::Result<Value<'_>> {
    decode(base, &mut base.get(offset..).ok_or(BAD)?, 0, &mut 16384)
}

struct Tree {
    bytes: Vec<u8>,
    size: usize,
    nodes: usize,
    version: usize,
    data_start: usize,
}

impl Tree {
    fn open(path: &Path, kind: &str) -> io::Result<(Self, Option<i64>)> {
        let file = fs::File::open(path)?;
        let limit = LIMIT as u64;
        if file.metadata()?.len() > limit {
            return Err(BAD.into());
        }
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() > LIMIT {
            return Err(BAD.into());
        }
        let marker = bytes.windows(MARKER.len()).rposition(|s| s == MARKER).ok_or(BAD)?;
        let meta = record(&bytes[marker + MARKER.len()..], 0)?;
        let nodes = meta.number("node_count")?;
        let size = meta.number("record_size")?;
        let version = meta.number("ip_version")?;
        if !meta.get("database_type").ok_or(BAD)?.text()?.contains(kind)
            || meta.number("binary_format_major_version")? != 2
            || nodes == 0
            || !matches!(size, 24 | 28 | 32)
            || !matches!(version, 4 | 6)
        {
            return Err(BAD.into());
        }
        let epoch = meta
            .number("build_epoch")
            .ok()
            .and_then(|n| i64::try_from(n).ok())
            .filter(|&n| n > 0 && n < 253402300800);
        let tree = nodes.checked_mul(size / 4).ok_or(BAD)?;
        if tree > marker || marker - tree < 16 || bytes[tree..tree + 16] != [0; 16] {
            return Err(BAD.into());
        }
        bytes.truncate(marker);
        Ok((
            Self {
                bytes,
                size,
                nodes,
                version,
                data_start: tree + 16,
            },
            epoch,
        ))
    }

    fn record(&self, node: usize) -> io::Result<Value<'_>> {
        let offset = node.checked_sub(self.nodes + 16).ok_or(BAD)?;
        record(&self.bytes[self.data_start..], offset)
    }

    fn children(&self, i: usize) -> [usize; 2] {
        let width = self.size / 4;
        let row = &self.bytes[i * width..(i + 1) * width];
        let word = |bytes: &[u8]| bytes.iter().fold(0, |n, &b| n << 8 | usize::from(b));
        if width == 7 {
            [word(&row[..3]) | (usize::from(row[3] >> 4) << 24), word(&row[3..]) & 0x0fff_ffff]
        } else {
            [word(&row[..width / 2]), word(&row[width / 2..])]
        }
    }
    fn lookup(&self, ip: IpAddr) -> Option<usize> {
        let bits = match ip.to_canonical() {
            IpAddr::V4(v4) if !(v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() || v4.is_multicast() || v4.is_broadcast()) => {
                u128::from(u32::from(v4))
            }
            IpAddr::V6(v6)
                if self.version == 6
                    && !(v6.is_unique_local() || v6.is_unicast_link_local() || v6.is_loopback() || v6.is_unspecified() || v6.is_multicast()) =>
            {
                u128::from(v6)
            }
            _ => return None,
        };
        let mut node = 0;
        let width = if self.version == 4 { 32 } else { 128 };
        for shift in (0..width).rev() {
            node = self.children(node)[((bits >> shift) & 1) as usize];
            if node >= self.nodes {
                return (node > self.nodes).then_some(node);
            }
        }
        None
    }
}

pub struct Countries {
    tree: Tree,
    countries: HashMap<usize, Option<[u8; 2]>>,
    pub epoch: Option<i64>,
}

impl Countries {
    pub fn open(path: &Path) -> io::Result<Self> {
        let (tree, epoch) = Tree::open(path, "Country")?;
        let mut countries = HashMap::new();
        for i in 0..tree.nodes {
            for child in tree.children(i) {
                if child <= tree.nodes || countries.contains_key(&child) {
                    continue;
                }
                let value = tree.record(child)?;
                if !matches!(value, Value::Map(_)) {
                    return Err(BAD.into());
                }
                let code = match value.get("country").and_then(|v| v.get("iso_code")) {
                    Some(v) => {
                        let code: [u8; 2] = v.text()?.as_bytes().try_into().map_err(|_| BAD)?;
                        if !code.iter().all(u8::is_ascii_uppercase) {
                            return Err(BAD.into());
                        }
                        Some(code)
                    }
                    None => None,
                };
                countries.insert(child, code);
            }
        }
        Ok(Self { tree, countries, epoch })
    }

    pub fn country(&self, ip: IpAddr) -> Option<[u8; 2]> {
        self.countries.get(&self.tree.lookup(ip)?).copied().flatten()
    }
}

pub struct Networks {
    tree: Tree,
    pub epoch: Option<i64>,
}

pub struct Network {
    pub number: u32,
    pub name: String,
}

impl Networks {
    pub fn open(path: &Path) -> io::Result<Self> {
        let (tree, epoch) = Tree::open(path, "ASN")?;
        Ok(Self { tree, epoch })
    }

    pub fn network(&self, ip: IpAddr) -> Option<Network> {
        let value = self.tree.record(self.tree.lookup(ip)?).ok()?;
        Some(Network {
            number: value.number("autonomous_system_number").ok()?.try_into().ok()?,
            name: value.get("autonomous_system_organization")?.text().ok()?.to_owned(),
        })
    }
}

#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;

#[cfg(test)]
mod geo {
    use super::{
        Countries, Networks,
        support::{asn, database, fixture, reader},
    };
    use std::{fs, net::IpAddr};
    #[test]
    fn mmdb_lookup_v4_and_v6() {
        let db = reader();
        for (ip, expected) in [("8.8.8.8", Some(*b"US")), ("2001:4860::1", Some(*b"DE")), ("150.0.0.1", None)] {
            assert_eq!(db.country(ip.parse::<IpAddr>().unwrap()), expected);
        }
    }
    #[test]
    fn mmdb_rejects_city_or_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut pointer = fixture("Country");
        pointer[0] = 255;
        let mut inner = fixture("Country");
        inner[97 * 6 + 16 + 24] = 250;
        for bytes in [fixture("City"), fixture("Country")[..600].to_vec(), pointer, inner] {
            fs::write(&path, bytes).unwrap();
            assert!(Countries::open(&path).is_err());
        }
    }

    fn networks(first: &[u8], second: &[u8]) -> Networks {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        fs::write(&path, database("GeoLite2-ASN", first, second)).unwrap();
        Networks::open(&path).unwrap()
    }

    #[test]
    fn network_lookup_v4_and_v6() {
        let db = networks(&asn(64500, "Example"), &asn(65551, "Other"));
        for (ip, number, name) in [("1.1.1.1", 64500, "Example"), ("2001:db8::1", 65551, "Other")] {
            let network = db.network(ip.parse().unwrap()).unwrap();
            assert_eq!((network.number, network.name.as_str()), (number, name));
        }
        for ip in ["10.0.0.1", "127.0.0.1", "169.254.1.1", "224.0.0.1", "::1", "fe80::1", "fc00::1", "ff02::1"] {
            assert!(db.network(ip.parse().unwrap()).is_none(), "{ip}");
        }
    }

    #[test]
    fn networks_reject_a_country_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        fs::write(&path, fixture("Country")).unwrap();
        assert!(Networks::open(&path).is_err());
        fs::write(&path, fixture("ASN")).unwrap();
        assert!(Countries::open(&path).is_err());
    }

    #[test]
    fn damaged_network_record_is_unknown() {
        let good = asn(64500, "Example");
        let mut cut = good.clone();
        cut.pop();
        let mut long = good[..good.len() - "Example".len() - 1].to_vec();
        long.extend([0x5e, 2, 228]);
        long.extend([b'a'; 1025]);
        for (first, second, bad, ok) in [
            (&[0x20, 0][..], good.as_slice(), "1.1.1.1", "2001:db8::1"),
            (&good[..], cut.as_slice(), "2001:db8::1", "1.1.1.1"),
            (&good[..], long.as_slice(), "2001:db8::1", "1.1.1.1"),
        ] {
            let db = networks(first, second);
            assert!(db.network(bad.parse().unwrap()).is_none());
            assert_eq!(db.network(ok.parse().unwrap()).unwrap().number, 64500);
        }
    }
}
