#![allow(dead_code)]

use super::Countries;
use std::fs;

pub fn string(out: &mut Vec<u8>, s: &str) {
    if s.len() < 29 {
        out.push(0x40 + s.len() as u8);
    } else {
        out.extend([0x5d, (s.len() - 29) as u8]);
    }
    out.extend(s.as_bytes());
}
pub fn asn(number: u32, name: &str) -> Vec<u8> {
    let mut data = vec![0xe2];
    string(&mut data, "autonomous_system_number");
    data.push(0xc4);
    data.extend(number.to_be_bytes());
    string(&mut data, "autonomous_system_organization");
    string(&mut data, name);
    data
}
pub fn fixture(kind: &str) -> Vec<u8> {
    let mut first = vec![0xe1];
    string(&mut first, "country");
    first.push(0xe1);
    string(&mut first, "iso_code");
    string(&mut first, "US");
    let mut second = vec![0xe1, 0x20, 1, 0xe1, 0x20, 10];
    string(&mut second, "DE");
    database(kind, &first, &second)
}

pub fn database(kind: &str, first: &[u8], second: &[u8]) -> Vec<u8> {
    let mut db = vec![];
    for node in 0..97u32 {
        let left = if node == 96 { 113 } else { node + 1 };
        let right = if node == 2 { 113 + first.len() as u32 } else { 97 };
        db.extend(&left.to_be_bytes()[1..]);
        db.extend(&right.to_be_bytes()[1..]);
    }
    db.extend([0; 16]);
    db.extend(first);
    db.extend(second);
    db.extend(b"\xab\xcd\xefMaxMind.com");
    db.push(0xe5);
    string(&mut db, "database_type");
    string(&mut db, kind);
    for (key, n) in [("ip_version", 6), ("record_size", 24), ("node_count", 97), ("binary_format_major_version", 2)] {
        string(&mut db, key);
        db.extend([0xa1, n]);
    }
    db
}
pub fn reader() -> Countries {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    fs::write(&path, fixture("DBIP-Country-Lite")).unwrap();
    Countries::open(&path).unwrap()
}
