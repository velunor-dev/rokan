//! CSV and JSON connection import. Reject duplicate normalized columns and catch duplicate JSON
//! keys before serde_json can overwrite them. Adjust CSV origins for CRLF and skipped blank
//! lines since record positions start at the previous record's end.
//!
//! Resolve jumps across the whole file. Skipped rows still count for ambiguity and even an
//! invalid route prevents nesting. Reject proxy users containing a colon to avoid retaining
//! passwords.
//!
//! Wipe partial parses as well as completed values. Callers own the input bytes. Internal csv
//! records and serde_json scratch buffers can retain copies.
//! shortcut: UTF-8 only, Excel's GBK exports fail with `NotUtf8`, add encoding detection if users
//! keep hitting it.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::error::Category;
use serde_json::{Map, Value};
use zeroize::{Zeroize, Zeroizing};

use crate::{
    AuthSpec, Batch, ImportError, Incomplete, Origin, ProxySpec, ProxyType, Record, Secret, SkipReason, Skipped, Source, clean_name, clean_user, push_new,
    record_name, unknown_field, valid_host,
};

const MAX_INPUT: usize = 16 << 20;
const FORMAT: &str = "rokan-connections";
const COLUMNS: [&str; 11] = [
    "name",
    "host",
    "port",
    "user",
    "group",
    "notes",
    "password",
    "auth",
    "jump",
    "proxy",
    "proxy_password",
];

enum Column {
    Known(&'static str),
    Unknown(String),
}

#[derive(Default)]
struct Row<'a> {
    known: HashMap<&'static str, &'a Value>,
    unknown: Vec<(&'a str, &'a Value)>,
}

struct Parsed {
    record: Record,
    jump: Vec<String>,
    routed: bool,
}

trait Wipe {
    fn wipe(&mut self);
}

struct Wiped<T: Wipe>(T);

struct Strict;

pub fn csv(bytes: &[u8], file: &Path) -> Result<Batch, ImportError> {
    let text = text(bytes, file)?;
    let malformed = |line, message| ImportError::Malformed {
        file: file.to_owned(),
        line,
        message,
    };
    let first = text.lines().next().unwrap_or("");
    let (body, offset) = match first.strip_prefix("#rokan-csv v").and_then(|version| version.parse().ok()) {
        Some(1) => (text.split_once('\n').map_or("", |(_, rest)| rest), 1),
        Some(version) => return Err(ImportError::UnsupportedVersion(version)),
        None => (text, 0),
    };
    let mut reader = ::csv::ReaderBuilder::new().has_headers(false).flexible(true).from_reader(body.as_bytes());
    let mut rows = reader.records();
    let Some(header) = rows.next().transpose().map_err(|_| malformed(None, "invalid CSV"))? else {
        return Err(malformed(None, "missing host column"));
    };
    let header_line = line(&header, body, offset).map(u64::from);
    let columns = columns(header.iter()).ok_or_else(|| malformed(header_line, "duplicate column"))?;
    if !columns.iter().any(|column| matches!(column, Column::Known("host"))) {
        return Err(malformed(header_line, "missing host column"));
    }

    let mut parsed = Vec::new();
    let mut skipped = Vec::new();
    for cells in rows {
        let cells = cells.map_err(|_| malformed(None, "invalid CSV"))?;
        if cells.iter().all(str::is_empty) {
            continue;
        }
        let origin = Origin {
            file: file.to_owned(),
            line: line(&cells, body, offset),
        };
        if cells.len() != columns.len() {
            skipped.push(Skipped {
                name: String::new(),
                origin,
                reason: SkipReason::InvalidRow,
            });
            continue;
        }
        let values = Wiped(
            columns
                .iter()
                .zip(&cells)
                .map(|(column, cell)| match column {
                    Column::Known("group") if !cell.is_empty() => split(cell, '/'),
                    Column::Known("auth" | "jump") if !cell.is_empty() => split(cell, ';'),
                    _ => Value::String(cell.to_owned()),
                })
                .collect::<Vec<_>>(),
        );
        let mut row = Row::default();
        for (column, value) in columns.iter().zip(&values.0) {
            row.add(column, value);
        }
        match record(row, origin) {
            Ok(found) => parsed.push(found),
            Err(skip) => skipped.push(skip),
        }
    }
    Ok(batch(Source::Csv, parsed, skipped))
}

pub fn json(bytes: &[u8], file: &Path) -> Result<Batch, ImportError> {
    let text = text(bytes, file)?;
    let malformed = |line, message| ImportError::Malformed {
        file: file.to_owned(),
        line,
        message,
    };
    let document = serde_json::from_str::<Wiped<Value>>(text).map_err(|error| {
        let message = if error.classify() == Category::Data {
            "duplicate column"
        } else {
            "invalid JSON"
        };
        malformed(u64::try_from(error.line()).ok(), message)
    })?;
    let not_rokan = || malformed(None, "not a rokan connections file");
    let Some(document) = document.0.as_object() else {
        return Err(not_rokan());
    };
    if document.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(not_rokan());
    }
    match document.get("version").and_then(Value::as_u64) {
        Some(1) => {}
        Some(version) => return Err(ImportError::UnsupportedVersion(version)),
        None => return Err(not_rokan()),
    }
    let Some(connections) = document.get("connections").and_then(Value::as_array) else {
        return Err(not_rokan());
    };

    let mut parsed = Vec::new();
    let mut skipped = Vec::new();
    for item in connections {
        let origin = Origin {
            file: file.to_owned(),
            line: None,
        };
        let Some(object) = item.as_object() else {
            skipped.push(Skipped {
                name: String::new(),
                origin,
                reason: SkipReason::InvalidRow,
            });
            continue;
        };
        let columns = columns(object.keys().map(String::as_str)).ok_or_else(|| malformed(None, "duplicate column"))?;
        let mut row = Row::default();
        for (column, value) in columns.iter().zip(object.values()) {
            row.add(column, value);
        }
        match record(row, origin) {
            Ok(found) => parsed.push(found),
            Err(skip) => skipped.push(skip),
        }
    }
    Ok(batch(Source::Json, parsed, skipped))
}

impl<'a> Row<'a> {
    fn add(&mut self, column: &'a Column, value: &'a Value) {
        match column {
            Column::Known(name) => {
                self.known.insert(name, value);
            }
            Column::Unknown(name) => self.unknown.push((name, value)),
        }
    }

    fn take(&mut self, key: &str) -> Option<&'a Value> {
        self.known.remove(key).filter(|value| !value.is_null() && value.as_str() != Some(""))
    }

    fn string(&mut self, key: &str, incomplete: &mut Vec<Incomplete>) -> String {
        match self.take(key) {
            None => String::new(),
            Some(Value::String(value)) => value.clone(),
            Some(_) => {
                invalid(incomplete, key);
                String::new()
            }
        }
    }

    fn strings(&mut self, key: &str, incomplete: &mut Vec<Incomplete>) -> Option<Vec<String>> {
        let items = match self.take(key)? {
            Value::Array(items) => items.iter().map(|item| item.as_str().map(str::to_owned)).collect(),
            _ => None,
        };
        if items.is_none() {
            invalid(incomplete, key);
        }
        items
    }

    fn secret(&mut self, key: &str, incomplete: &mut Vec<Incomplete>) -> Option<Secret> {
        match self.take(key)? {
            Value::String(value) => Some(Secret::plain(Zeroizing::new(value.clone()))),
            _ => {
                invalid(incomplete, key);
                None
            }
        }
    }
}

impl<T: Wipe> Wiped<T> {
    fn into_inner(mut self) -> T
    where
        T: Default,
    {
        std::mem::take(&mut self.0)
    }
}

impl<T: Wipe> Drop for Wiped<T> {
    fn drop(&mut self) {
        self.0.wipe();
    }
}

impl Wipe for Value {
    fn wipe(&mut self) {
        match self {
            Value::String(text) => text.zeroize(),
            Value::Array(items) => items.wipe(),
            Value::Object(map) => map.wipe(),
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
}

impl Wipe for Vec<Value> {
    fn wipe(&mut self) {
        self.iter_mut().for_each(Wipe::wipe);
    }
}

impl Wipe for Map<String, Value> {
    fn wipe(&mut self) {
        for (mut key, mut value) in std::mem::take(self) {
            key.zeroize();
            value.wipe();
        }
    }
}

impl<'de> Deserialize<'de> for Wiped<Value> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Strict)
    }
}

impl<'de> Visitor<'de> for Strict {
    type Value = Wiped<Value>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(Wiped(Value::Bool(value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(Wiped(Value::from(value)))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(Wiped(Value::from(value)))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
        Ok(Wiped(Value::from(value)))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(Wiped(Value::String(value.to_owned())))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(Wiped(Value::String(value)))
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(Wiped(Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
        let mut items = Wiped(Vec::new());
        while let Some(item) = access.next_element::<Wiped<Value>>()? {
            items.0.push(item.into_inner());
        }
        Ok(Wiped(Value::Array(items.into_inner())))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
        let mut map = Wiped(Map::new());
        while let Some(key) = access.next_key::<String>()? {
            let mut key = Zeroizing::new(key);
            if map.0.contains_key(key.as_str()) {
                return Err(de::Error::custom("duplicate key"));
            }
            let value = access.next_value::<Wiped<Value>>()?;
            map.0.insert(std::mem::take(&mut *key), value.into_inner());
        }
        Ok(Wiped(Value::Object(map.into_inner())))
    }
}

fn text<'a>(bytes: &'a [u8], file: &Path) -> Result<&'a str, ImportError> {
    if bytes.len() > MAX_INPUT {
        return Err(ImportError::TooLarge(file.to_owned()));
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    std::str::from_utf8(bytes).map_err(|_| ImportError::NotUtf8(file.to_owned()))
}

fn line(record: &::csv::StringRecord, body: &str, offset: u64) -> Option<u32> {
    let position = record.position()?;
    let rest = body.as_bytes().get(usize::try_from(position.byte()).ok()?..)?;
    let blank = rest
        .iter()
        .take_while(|byte| matches!(byte, b'\r' | b'\n'))
        .filter(|&&byte| byte == b'\n')
        .count();
    u32::try_from(position.line() + offset + blank as u64).ok()
}

fn columns<'k>(keys: impl Iterator<Item = &'k str>) -> Option<Vec<Column>> {
    let mut seen = HashSet::new();
    keys.map(|key| {
        let key = key.trim();
        let lower = key.to_lowercase();
        let column = match COLUMNS.iter().find(|column| **column == lower) {
            Some(column) => Column::Known(column),
            None => Column::Unknown(key.to_owned()),
        };
        seen.insert(lower).then_some(column)
    })
    .collect()
}

fn split(cell: &str, separator: char) -> Value {
    Value::Array(cell.split(separator).map(|item| Value::String(item.to_owned())).collect())
}

fn record(mut row: Row<'_>, origin: Origin) -> Result<Parsed, Skipped> {
    let mut incomplete = Vec::new();
    let password = row.secret("password", &mut incomplete);
    let proxy_password = row.secret("proxy_password", &mut incomplete);
    let host = row.string("host", &mut incomplete);
    let name = record_name(&row.string("name", &mut incomplete), &host);
    let reason = if host.is_empty() {
        Some(SkipReason::NoHost)
    } else if !valid_host(&host) {
        Some(SkipReason::InvalidHost)
    } else {
        None
    };
    if let Some(reason) = reason {
        return Err(Skipped { name, origin, reason });
    }

    let port = match row.take("port") {
        None => Some(22),
        Some(value) => port(value),
    }
    .unwrap_or_else(|| {
        invalid(&mut incomplete, "port");
        22
    });
    let user = clean_user(&row.string("user", &mut incomplete), &mut incomplete);
    let group = row
        .strings("group", &mut incomplete)
        .unwrap_or_default()
        .iter()
        .filter(|name| !name.is_empty())
        .map(|name| clean_name(name))
        .collect();
    let notes = row.string("notes", &mut incomplete);
    let auth = match row.strings("auth", &mut incomplete) {
        None if password.is_some() => vec![AuthSpec::Password, AuthSpec::KeyboardInteractive],
        None => vec![AuthSpec::Agent, AuthSpec::KeyboardInteractive, AuthSpec::Password],
        Some(items) => {
            let auth: Vec<_> = items
                .iter()
                .filter_map(|item| {
                    let spec = auth_spec(item);
                    if spec.is_none() {
                        invalid(&mut incomplete, "auth");
                    }
                    spec
                })
                .collect();
            if auth.is_empty() {
                incomplete.push(Incomplete::NoAuthMethod);
            }
            auth
        }
    };
    let jump: Vec<_> = row
        .strings("jump", &mut incomplete)
        .unwrap_or_default()
        .into_iter()
        .filter(|hop| !hop.is_empty())
        .collect();
    let proxy = row.take("proxy");
    let routed = !jump.is_empty() || proxy.is_some();
    let proxy = proxy.and_then(|value| {
        let proxy = match value {
            Value::String(url) => proxy_url(url),
            Value::Object(object) => proxy_object(object),
            _ => None,
        };
        if proxy.is_none() {
            invalid(&mut incomplete, "proxy");
        }
        proxy
    });
    let mut ignored = Vec::new();
    for (field, value) in &row.unknown {
        unknown_field(field, value, &mut incomplete, &mut ignored);
    }

    Ok(Parsed {
        record: Record {
            name,
            host,
            port,
            user,
            group,
            notes,
            auth,
            jump: Vec::new(),
            proxy,
            known_hosts: None,
            password,
            proxy_password,
            incomplete,
            ignored,
            origin,
        },
        jump,
        routed,
    })
}

fn invalid(incomplete: &mut Vec<Incomplete>, field: &str) {
    push_new(incomplete, Incomplete::InvalidValue { field: field.to_owned() });
}

fn port(value: &Value) -> Option<u16> {
    match value {
        Value::Number(number) => number.as_u64().and_then(|port| u16::try_from(port).ok()),
        Value::String(port) => port.parse().ok(),
        _ => None,
    }
    .filter(|&port| port != 0)
}

fn auth_spec(item: &str) -> Option<AuthSpec> {
    match item {
        "password" => Some(AuthSpec::Password),
        "agent" => Some(AuthSpec::Agent),
        "keyboard-interactive" => Some(AuthSpec::KeyboardInteractive),
        _ => {
            let fingerprint = item.strip_prefix("key:")?;
            let digest = STANDARD_NO_PAD.decode(fingerprint.strip_prefix("SHA256:")?).ok()?;
            (digest.len() == 32).then(|| AuthSpec::KeyFingerprint(fingerprint.to_owned()))
        }
    }
}

fn proxy_url(url: &str) -> Option<ProxySpec> {
    let (kind, rest) = match url.strip_prefix("socks5://") {
        Some(rest) => (ProxyType::Socks5, rest),
        None => (ProxyType::Http, url.strip_prefix("http://")?),
    };
    let (user, address) = rest.rsplit_once('@').map_or((None, rest), |(user, address)| (Some(user), address));
    let (host, port) = address.rsplit_once(':')?;
    proxy(kind, host, port.parse().ok()?, user)
}

fn proxy_object(object: &Map<String, Value>) -> Option<ProxySpec> {
    let kind = match object.get("type")?.as_str()? {
        "socks5" => ProxyType::Socks5,
        "http" => ProxyType::Http,
        _ => return None,
    };
    let user = match object.get("user") {
        None | Some(Value::Null) => None,
        Some(user) => Some(user.as_str()?).filter(|user| !user.is_empty()),
    };
    proxy(kind, object.get("host")?.as_str()?, port(object.get("port")?)?, user)
}

fn proxy(kind: ProxyType, host: &str, port: u16, user: Option<&str>) -> Option<ProxySpec> {
    let host = host.strip_prefix('[').and_then(|host| host.strip_suffix(']')).unwrap_or(host);
    let user_ok = user.is_none_or(|user| !user.is_empty() && !user.contains(':') && !user.chars().any(char::is_control));
    (!host.is_empty() && valid_host(host) && port != 0 && user_ok).then(|| ProxySpec {
        kind,
        host: host.to_owned(),
        port,
        user: user.map(str::to_owned),
    })
}

fn batch(source: Source, parsed: Vec<Parsed>, skipped: Vec<Skipped>) -> Batch {
    let mut names: HashMap<&str, (usize, Option<usize>)> = HashMap::new();
    for (index, row) in parsed.iter().enumerate() {
        let entry = names.entry(row.record.name.as_str()).or_default();
        *entry = (entry.0 + 1, Some(index));
    }
    for skip in &skipped {
        names.entry(skip.name.as_str()).or_default().0 += 1;
    }
    let links: Vec<_> = (0..parsed.len()).map(|target| hops(target, &parsed, &names)).collect();
    let records = parsed
        .into_iter()
        .zip(links)
        .map(|(row, link)| {
            let mut record = row.record;
            match link {
                Ok(jump) => record.jump = jump,
                Err(reasons) => record.incomplete.extend(reasons),
            }
            record
        })
        .collect();
    Batch { source, records, skipped }
}

fn hops(target: usize, parsed: &[Parsed], names: &HashMap<&str, (usize, Option<usize>)>) -> Result<Vec<usize>, Vec<Incomplete>> {
    let mut found = Vec::new();
    let mut reasons = Vec::new();
    let mut seen = HashSet::new();
    for hop in &parsed[target].jump {
        let (key, reason) = match names.get(hop.as_str()) {
            None | Some((1, None)) => (Some(hop.as_str()), Incomplete::JumpNotImported { hop: hop.clone() }),
            Some(&(1, Some(index))) if index != target && parsed[index].routed => (Some(hop.as_str()), Incomplete::NestedJump { hop: hop.clone() }),
            Some(&(1, Some(index))) if index != target => {
                found.push(index);
                continue;
            }
            Some(_) => (None, Incomplete::InvalidValue { field: "jump".to_owned() }),
        };
        if seen.insert(key) {
            reasons.push(reason);
        }
    }
    if reasons.is_empty() { Ok(found) } else { Err(reasons) }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use zeroize::Zeroizing;

    use super::*;
    use crate::{AuthSpec, Batch, ImportError, Incomplete, ProxySpec, ProxyType, Record, Secret, SkipReason, Source};

    const FINGERPRINT: &str = "SHA256:TE5GFLZOEnAHSTtgy+KW4ikml0gjFDYxmKe8rYpIkvo";

    fn path() -> PathBuf {
        PathBuf::from("/import/connections.csv")
    }

    fn parse_csv(text: &str) -> Batch {
        csv(text.as_bytes(), &path()).unwrap()
    }

    fn record<'a>(batch: &'a Batch, name: &str) -> &'a Record {
        batch.records.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no record {name}"))
    }

    fn index(batch: &Batch, name: &str) -> usize {
        batch.records.iter().position(|r| r.name == name).unwrap()
    }

    fn invalid(field: &str) -> Incomplete {
        Incomplete::InvalidValue { field: field.to_owned() }
    }

    fn malformed(result: Result<Batch, ImportError>) -> (Option<u64>, &'static str) {
        match result {
            Err(ImportError::Malformed { file, line, message }) => {
                assert_eq!(file, path());
                (line, message)
            }
            other => panic!("expected Malformed, got {other:?}"),
        }
    }

    #[test]
    fn csv_excel_export() {
        let text =
            "\u{feff}name,host,port,user,notes\r\n\"Web, primary\",10.0.0.1,22,root,\"line one\r\nline two\"\r\n生产库,10.0.0.2,2222,admin,\r\n,,,,\r\n\r\n";
        let batch = parse_csv(text);
        assert_eq!(batch.source, Source::Csv);
        assert!(batch.skipped.is_empty(), "{:?}", batch.skipped);
        let names: Vec<_> = batch.records.iter().map(|r| (r.name.as_str(), r.origin.line)).collect();
        assert_eq!(names, [("Web, primary", Some(2)), ("生产库", Some(4))]);
        let web = record(&batch, "Web, primary");
        assert_eq!(web.notes, "line one\r\nline two");
        assert_eq!(web.origin.file, path());
        let db = record(&batch, "生产库");
        assert_eq!((db.host.as_str(), db.port, db.user.as_str()), ("10.0.0.2", 2222, "admin"));
        assert_eq!(db.auth, [AuthSpec::Agent, AuthSpec::KeyboardInteractive, AuthSpec::Password]);
        assert!(db.incomplete.is_empty(), "{:?}", db.incomplete);
    }

    #[test]
    fn csv_gbk_rejected() {
        let bytes = b"name,host,user\n\xC9\xFA\xB2\xFA\xBF\xE2,10.0.0.1,root\n";
        assert_eq!(csv(bytes, &path()), Err(ImportError::NotUtf8(path())));
    }

    #[test]
    fn csv_version_line() {
        let batch = parse_csv("#rokan-csv v1\nname,host,user\na,10.0.0.1,root\n");
        assert_eq!(batch.records.len(), 1);
        assert_eq!(batch.records[0].origin.line, Some(3));
        assert_eq!(
            csv(b"#rokan-csv v2\nname,host,user\na,10.0.0.1,root\n", &path()),
            Err(ImportError::UnsupportedVersion(2))
        );
    }

    #[test]
    fn csv_fields() {
        let batch = parse_csv(concat!(
            "name,host,user,group,auth,proxy,jump\n",
            "bastion,10.0.0.9,root,A/B,key:SHA256:TE5GFLZOEnAHSTtgy+KW4ikml0gjFDYxmKe8rYpIkvo;agent,,\n",
            "proxied,10.0.0.2,root,,,socks5://u@127.0.0.1:1080,\n",
            "app,10.0.0.1,root,,,http://proxy.local:3128,bastion\n",
            "lost,10.0.0.3,root,,,,nowhere;nowhere;gone;\n",
            "odd,10.0.0.4,root,,password;telnet;;key:SHA256:abc;key:SHA256:TE5GFLZOEnAHSTtgy+KW4ikml0gjFDYxmKe8rYpIkvo=,,\n",
            "nested,10.0.0.5,root,,,,proxied\n",
            "self,10.0.0.6,root,,,,self\n",
            "dup,10.0.0.7,root,,,,\n",
            "dup,10.0.0.8,root,,,,\n",
            "twice,10.0.0.10,root,,,ftp://x:1,dup\n",
        ));
        let bastion = record(&batch, "bastion");
        assert_eq!(bastion.group, ["A", "B"]);
        assert_eq!(bastion.auth, [AuthSpec::KeyFingerprint(FINGERPRINT.to_owned()), AuthSpec::Agent]);
        assert!(bastion.incomplete.is_empty(), "{:?}", bastion.incomplete);
        let proxied = record(&batch, "proxied");
        assert_eq!(
            proxied.proxy,
            Some(ProxySpec {
                kind: ProxyType::Socks5,
                host: "127.0.0.1".to_owned(),
                port: 1080,
                user: Some("u".to_owned()),
            })
        );
        let app = record(&batch, "app");
        assert_eq!(app.jump, [index(&batch, "bastion")]);
        assert_eq!(
            app.proxy,
            Some(ProxySpec {
                kind: ProxyType::Http,
                host: "proxy.local".to_owned(),
                port: 3128,
                user: None,
            })
        );
        assert!(app.incomplete.is_empty(), "{:?}", app.incomplete);
        let lost = record(&batch, "lost");
        assert!(lost.jump.is_empty());
        assert_eq!(
            lost.incomplete,
            ["nowhere", "gone"].map(|hop| Incomplete::JumpNotImported { hop: hop.to_owned() })
        );
        let odd = record(&batch, "odd");
        assert_eq!(odd.auth, [AuthSpec::Password]);
        assert_eq!(odd.incomplete, [invalid("auth")]);
        assert_eq!(record(&batch, "nested").incomplete, [Incomplete::NestedJump { hop: "proxied".to_owned() }]);
        assert_eq!(record(&batch, "self").incomplete, [invalid("jump")]);
        let twice = record(&batch, "twice");
        assert!(twice.jump.is_empty() && twice.proxy.is_none());
        assert_eq!(twice.incomplete, [invalid("proxy"), invalid("jump")]);
    }

    #[test]
    fn csv_bad_rows() {
        assert_eq!(malformed(csv(b"name, Host,HOST \na,b,c\n", &path())), (Some(1), "duplicate column"));
        assert_eq!(malformed(csv(b"name,user\na,root\n", &path())), (Some(1), "missing host column"));
        assert_eq!(malformed(csv(b"", &path())), (None, "missing host column"));
        let batch = parse_csv(concat!(
            "name,host,user\n",
            "be\u{7}ll,10.0.0.1,root\n",
            "spacey,a b,root\n",
            "ctl,10.0.0.2,ro\u{1}ot\n",
            "short,10.0.0.3\n",
            "\n",
            "nohost,,root\n",
            "nul,10.0.0.4\u{0},root\n",
        ));
        assert_eq!(batch.records.len(), 2);
        assert_eq!(record(&batch, "be ll").origin.line, Some(2));
        let ctl = record(&batch, "ctl");
        assert_eq!(ctl.user, "");
        assert_eq!(ctl.incomplete, [invalid("user"), Incomplete::MissingUser]);
        let skipped: Vec<_> = batch.skipped.iter().map(|s| (s.name.as_str(), s.reason, s.origin.line)).collect();
        assert_eq!(
            skipped,
            [
                ("spacey", SkipReason::InvalidHost, Some(3)),
                ("", SkipReason::InvalidRow, Some(5)),
                ("nohost", SkipReason::NoHost, Some(7)),
                ("nul", SkipReason::InvalidHost, Some(8)),
            ]
        );
    }

    #[test]
    fn csv_unknown_columns() {
        let batch = parse_csv("zeta,name,host,user,tags,ssh_key_path,verify_host\nz,a,10.0.0.1,root,web,~/.ssh/id,false\n");
        let a = record(&batch, "a");
        assert_eq!(a.ignored, ["zeta", "tags"]);
        assert_eq!(
            a.incomplete,
            [
                Incomplete::UnknownField {
                    field: "ssh_key_path".to_owned()
                },
                Incomplete::UnknownField {
                    field: "verify_host".to_owned()
                },
            ]
        );
    }

    #[test]
    fn json_roundtrip_fields() {
        let csv_batch = parse_csv(concat!(
            "name,host,port,user,group,notes,password,auth,jump,proxy,proxy_password\n",
            "bastion,10.0.0.9,2222,root,A/B,jump box,hunter2,key:SHA256:TE5GFLZOEnAHSTtgy+KW4ikml0gjFDYxmKe8rYpIkvo;agent,,,\n",
            "app,10.0.0.1,,deploy,A,,,,bastion,http://pu@proxy.local:3128,pp\n",
            ",10.0.0.3,,,,,,,,socks5://[::1]:1080,\n",
        ));
        let json_batch = json(
            br#"{"format": "rokan-connections", "version": 1, "connections": [
                {"name": "bastion", "host": "10.0.0.9", "port": "2222", "user": "root", "group": ["A", "B"],
                 "notes": "jump box", "password": "hunter2", "auth": ["key:SHA256:TE5GFLZOEnAHSTtgy+KW4ikml0gjFDYxmKe8rYpIkvo", "agent"]},
                {"Name ": "app", "host": "10.0.0.1", "user": "deploy", "group": ["A"], "jump": ["bastion"],
                 "proxy": {"type": "http", "host": "proxy.local", "port": 3128, "user": "pu"}, "proxy_password": "pp"},
                {"host": "10.0.0.3", "proxy": "socks5://[::1]:1080"}
            ]}"#,
            &path(),
        )
        .unwrap();
        assert_eq!(json_batch.source, Source::Json);
        let strip = |batch: Batch| {
            batch
                .records
                .into_iter()
                .map(|mut record| {
                    record.origin.line = None;
                    record
                })
                .collect::<Vec<_>>()
        };
        assert!(!format!("{csv_batch:?}").contains("hunter2"));
        let csv_records = strip(csv_batch);
        assert_eq!(csv_records.len(), 3);
        assert_eq!(csv_records[1].jump, [0]);
        assert_eq!(csv_records[2].name, "10.0.0.3");
        assert_eq!(csv_records[2].proxy.as_ref().map(|p| p.host.as_str()), Some("::1"));
        assert_eq!(csv_records[0].password, Some(Secret::plain(Zeroizing::new("hunter2".to_owned()))));
        assert_eq!(csv_records[1].proxy_password, Some(Secret::plain(Zeroizing::new("pp".to_owned()))));
        assert_eq!(csv_records[0].auth, [AuthSpec::KeyFingerprint(FINGERPRINT.to_owned()), AuthSpec::Agent]);
        assert_eq!(strip(json_batch), csv_records);

        let batch = json(
            br#"{"format": "rokan-connections", "version": 1, "connections": [
                {"name": "a", "host": "10.0.0.1", "user": "root", "port": 2222, "auth": []},
                {"name": "b", "host": "10.0.0.2", "user": "root", "group": 5, "port": "x"},
                {"name": "c", "host": "10.0.0.3", "user": "root", "password": "pw", "auth": ["password", 7]},
                {"name": "d", "host": "10.0.0.4", "user": "root", "auth": ["agent", ""]},
                5
            ]}"#,
            &path(),
        )
        .unwrap();
        let a = record(&batch, "a");
        assert_eq!((a.port, a.auth.as_slice()), (2222, [].as_slice()));
        assert_eq!(a.incomplete, [Incomplete::NoAuthMethod]);
        let b = record(&batch, "b");
        assert_eq!((b.port, b.group.len()), (22, 0));
        assert_eq!(b.incomplete, [invalid("port"), invalid("group")]);
        let c = record(&batch, "c");
        assert_eq!(c.auth, [AuthSpec::Password, AuthSpec::KeyboardInteractive]);
        assert_eq!(c.incomplete, [invalid("auth")]);
        let d = record(&batch, "d");
        assert_eq!(
            (d.auth.as_slice(), d.incomplete.as_slice()),
            ([AuthSpec::Agent].as_slice(), [invalid("auth")].as_slice())
        );
        assert_eq!(batch.skipped.len(), 1);
        assert_eq!(batch.skipped[0].reason, SkipReason::InvalidRow);
    }

    #[test]
    fn json_version_and_format() {
        let version = br#"{"format": "rokan-connections", "version": 2, "connections": []}"#;
        assert_eq!(json(version, &path()), Err(ImportError::UnsupportedVersion(2)));
        assert_eq!(
            malformed(json(br#"{"version": 1, "connections": []}"#, &path())),
            (None, "not a rokan connections file")
        );
        let duplicate = br#"{"format": "rokan-connections", "version": 1, "connections": [{"host": "a", "HOST": "b"}]}"#;
        assert_eq!(malformed(json(duplicate, &path())), (None, "duplicate column"));
        let exact = b"{\"format\": \"rokan-connections\", \"version\": 1, \"connections\": [\n{\"host\": \"a\", \"host\": \"b\"}]}";
        assert_eq!(malformed(json(exact, &path())), (Some(2), "duplicate column"));
        let broken = b"{\"format\": \"rokan-connections\", \"version\": 1,\n\"connections\": [{\"password\": \"hunter2\",}]}";
        let error = json(broken, &path()).unwrap_err();
        assert!(matches!(error, ImportError::Malformed { line: Some(2), .. }), "{error:?}");
        assert!(!format!("{error} {error:?}").contains("hunter2"));
    }

    #[test]
    fn too_large() {
        let bytes = vec![b'a'; (16 << 20) + 1];
        assert_eq!(csv(&bytes, &path()), Err(ImportError::TooLarge(path())));
        assert_eq!(json(&bytes, &path()), Err(ImportError::TooLarge(path())));
    }

    #[test]
    fn proxy_password_rejected() {
        let batch = parse_csv("name,host,user,proxy\na,10.0.0.1,root,http://alice:s3cr3t-pw@proxy.local:3128\n");
        let json_batch = json(
            br#"{"format": "rokan-connections", "version": 1, "connections": [
                {"name": "b", "host": "10.0.0.2", "user": "root", "proxy": "socks5://alice:s3cr3t-pw@127.0.0.1:1080"},
                {"name": "c", "host": "10.0.0.3", "user": "root",
                 "proxy": {"type": "http", "host": "proxy.local", "port": 3128, "user": "alice:s3cr3t-pw"}}
            ]}"#,
            &path(),
        )
        .unwrap();
        for record in batch.records.iter().chain(&json_batch.records) {
            assert_eq!(record.proxy, None);
            assert_eq!(record.incomplete, [invalid("proxy")]);
        }
        assert_eq!(json_batch.records.len(), 2);
        let debug = format!("{batch:?} {json_batch:?}");
        assert!(!debug.contains("s3cr3t") && !debug.contains("alice"), "{debug}");
    }

    #[test]
    fn jump_names_count_skipped_rows() {
        let batch = parse_csv(concat!(
            "name,host,user,jump\n",
            "bastion,10.0.0.9,root,\n",
            "bastion,bad host,root,\n",
            "gone,bad host,root,\n",
            "app,10.0.0.1,root,bastion\n",
            "web,10.0.0.2,root,gone\n",
        ));
        assert_eq!(batch.skipped.len(), 2);
        let app = record(&batch, "app");
        assert!(app.jump.is_empty());
        assert_eq!(app.incomplete, [invalid("jump")]);
        assert_eq!(record(&batch, "web").incomplete, [Incomplete::JumpNotImported { hop: "gone".to_owned() }]);
    }
}
