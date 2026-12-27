//! FinalShell import: reads `<data dir>/conn/` only. `config.json` beside it holds the private-key
//! store and proxy passwords and is never opened.
//! Bound the walk and skip links and history copies. Reconstruct groups by parent_id. Check the
//! whole chain for trash even past the display depth, including unnamed folders and cycles.
//! Never import a key passphrase as a login password. Proxy references mark the record
//! incomplete.
//!
//! Known limit: `serde_json` keeps internal copies of parsed strings that cannot be wiped; the
//! `password` value is moved out of the parsed map into a `Zeroizing` buffer right after parsing.
//!
//! Its author gives the macOS and Linux locations at https://www.hostbuf.com/t/1059.html.
//!
//! shortcut: a directory swapped for a symlink mid-walk is not defended against, this is the
//! user's own data directory; revisit if imports ever read directories other users can write.
//! shortcut: Windows probes only the per-user location, %LOCALAPPDATA%\finalshell, or
//! AppData\Local\finalshell under the home directory when the variable is unset or not absolute.
//! That layout is not verified against a live installation; consult the uninstall registry entry
//! if other install locations are common.

use std::collections::HashMap;
use std::fs::{self, ReadDir};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use zeroize::Zeroizing;

use crate::{
    AuthSpec, Batch, ImportError, Incomplete, Origin, Record, Secret, SkipReason, Skipped, Source, clean_name, clean_user, file, ignore, record_name,
    unknown_field, valid_host,
};

const MAX_FILE: u64 = 1 << 20;
const MAX_DEPTH: usize = 32;
const MAX_ENTRIES: usize = 50_000;
const HISTORY_DIRS: [&str; 4] = ["backup", "deleted", "temp", "blur_image_cache"];
const IGNORED: [&str; 6] = [
    "terminal_encoding",
    "create_time",
    "access_time",
    "port_forwarding_list",
    "remote_port_forwarding",
    "secret_key_id",
];
const HANDLED: [&str; 12] = [
    "id",
    "name",
    "host",
    "port",
    "user_name",
    "password",
    "authentication_type",
    "parent_id",
    "delete_time",
    "description",
    "conection_type",
    "proxy_id",
];

struct Folder {
    name: String,
    parent: String,
    trashed: bool,
}

#[derive(Default)]
struct Found {
    folders: Vec<PathBuf>,
    connections: Vec<PathBuf>,
}

pub fn default_dir(home: &Path) -> Option<PathBuf> {
    let local = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        None
    };
    platform_dir(home, std::env::consts::OS, local)
}

fn platform_dir(home: &Path, os: &str, local: Option<PathBuf>) -> Option<PathBuf> {
    match os {
        "macos" => Some(home.join("Library/FinalShell")),
        "linux" => Some(home.join(".finalshell")),
        "windows" => Some(
            local
                .filter(|dir| dir.is_absolute())
                .unwrap_or_else(|| home.join("AppData/Local"))
                .join("finalshell"),
        ),
        _ => None,
    }
}

pub fn import(dir: &Path) -> Result<Batch, ImportError> {
    let conn = dir.join("conn");
    match fs::symlink_metadata(&conn) {
        #[cfg(windows)]
        Ok(meta) if crate::file::is_reparse_point(&meta) => return Err(ImportError::Unreadable(conn)),
        Ok(meta) if meta.is_dir() => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Err(ImportError::NotFound(conn)),
        _ => return Err(ImportError::Unreadable(conn)),
    }
    let entries = fs::read_dir(&conn).map_err(|_| ImportError::Unreadable(conn.clone()))?;
    let mut found = Found::default();
    let mut budget = MAX_ENTRIES;
    walk(entries, 0, &mut budget, &mut found);
    found.folders.sort();
    found.connections.sort();

    let mut folders = HashMap::new();
    for path in &found.folders {
        if let Some(map) = parse(path)
            && let Some(id) = map.get("id").and_then(Value::as_str)
        {
            folders.entry(id.to_owned()).or_insert_with(|| Folder {
                name: clean_name(text(&map, "name")),
                parent: text(&map, "parent_id").to_owned(),
                trashed: trashed(&map),
            });
        }
    }

    let mut locations = HashMap::new();
    let mut batch = Batch {
        source: Source::FinalShell,
        records: Vec::new(),
        skipped: Vec::new(),
    };
    for path in found.connections {
        let origin = Origin { file: path, line: None };
        let Some(mut map) = parse(&origin.file) else {
            batch.skipped.push(Skipped {
                name: String::new(),
                origin,
                reason: SkipReason::InvalidRow,
            });
            continue;
        };
        let password = match map.remove("password") {
            Some(Value::String(password)) => Zeroizing::new(password),
            _ => Zeroizing::default(),
        };
        let (chain, in_trash) = locations
            .entry(text(&map, "parent_id").to_owned())
            .or_insert_with_key(|parent| location(&folders, parent));
        match connection(map, password, chain, *in_trash, origin) {
            Ok(record) => batch.records.push(record),
            Err(skipped) => batch.skipped.push(skipped),
        }
    }
    Ok(batch)
}

fn walk(entries: ReadDir, depth: usize, budget: &mut usize, found: &mut Found) {
    for entry in entries {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let Ok(entry) = entry else { continue };
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        if kind.is_dir() {
            #[cfg(windows)]
            if !entry.metadata().is_ok_and(|meta| !crate::file::is_reparse_point(&meta)) {
                continue;
            }
            if depth < MAX_DEPTH
                && !HISTORY_DIRS.iter().any(|skip| name == *skip)
                && let Ok(sub) = fs::read_dir(entry.path())
            {
                walk(sub, depth + 1, budget, found);
            }
        } else if name == "folder.json" {
            found.folders.push(entry.path());
        } else if name.as_encoded_bytes().ends_with(b"_connect_config.json") {
            found.connections.push(entry.path());
        }
    }
}

fn parse(path: &Path) -> Option<Map<String, Value>> {
    let bytes = file::read(path, MAX_FILE, false).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn location<'a>(folders: &'a HashMap<String, Folder>, parent: &str) -> (Vec<&'a Folder>, bool) {
    let mut chain = Vec::new();
    let mut seen = HashMap::new();
    let mut trashed = false;
    let mut id = parent;
    while !matches!(id, "" | "root" | "0")
        && let Some((key, folder)) = folders.get_key_value(id)
    {
        if let Some(&end) = seen.get(key) {
            chain.truncate(end);
            break;
        }
        trashed |= folder.trashed;
        if chain.len() < MAX_DEPTH && !folder.name.is_empty() {
            chain.push(folder);
        }
        seen.insert(key, chain.len());
        id = &folder.parent;
    }
    (chain, trashed)
}

fn connection(map: Map<String, Value>, password: Zeroizing<String>, chain: &[&Folder], in_trash: bool, origin: Origin) -> Result<Record, Skipped> {
    let host = text(&map, "host");
    let name = record_name(text(&map, "name"), host);
    let reason = if in_trash || trashed(&map) {
        Some(SkipReason::Trashed)
    } else if !matches!(int(&map, "conection_type"), Ok(None | Some(100 | 1))) {
        Some(SkipReason::NotSsh)
    } else if host.is_empty() {
        Some(SkipReason::NoHost)
    } else if !valid_host(host) {
        Some(SkipReason::InvalidHost)
    } else {
        None
    };
    if let Some(reason) = reason {
        return Err(Skipped { name, origin, reason });
    }

    let mut incomplete = Vec::new();
    let port = match int(&map, "port") {
        Ok(None | Some(0)) => Some(22),
        Ok(Some(port)) => u16::try_from(port).ok(),
        Err(()) => None,
    }
    .unwrap_or_else(|| {
        incomplete.push(Incomplete::InvalidValue { field: "port".to_owned() });
        22
    });
    let user = clean_user(text(&map, "user_name"), &mut incomplete);
    let key_auth = int(&map, "authentication_type") == Ok(Some(2));
    let (auth, password) = if key_auth {
        incomplete.push(Incomplete::KeyAuthUnsupported);
        (Vec::new(), None)
    } else {
        (vec![AuthSpec::Password], (!password.is_empty()).then(|| Secret::finalshell(password)))
    };
    let direct = match map.get("proxy_id") {
        None | Some(Value::Null) => true,
        Some(Value::String(id)) => matches!(id.as_str(), "" | "0"),
        Some(Value::Number(id)) => id.as_i64() == Some(0),
        Some(_) => false,
    };
    if !direct {
        incomplete.push(Incomplete::ProxyUnsupported);
    }
    let mut ignored = Vec::new();
    for (field, value) in &map {
        let field = field.as_str();
        if HANDLED.contains(&field) || key_auth && field == "secret_key_id" {
            continue;
        }
        if IGNORED.contains(&field) {
            ignore(field, &mut ignored);
        } else {
            unknown_field(field, value, &mut incomplete, &mut ignored);
        }
    }

    Ok(Record {
        name,
        host: host.to_owned(),
        port,
        user,
        group: chain.iter().rev().map(|folder| folder.name.clone()).collect(),
        notes: text(&map, "description").to_owned(),
        auth,
        jump: Vec::new(),
        proxy: None,
        known_hosts: None,
        password,
        proxy_password: None,
        incomplete,
        ignored,
        origin,
    })
}

fn text<'a>(map: &'a Map<String, Value>, key: &str) -> &'a str {
    map.get(key).and_then(Value::as_str).unwrap_or("")
}

fn trashed(map: &Map<String, Value>) -> bool {
    matches!(int(map, "delete_time"), Ok(Some(time)) if time != 0)
}

fn int(map: &Map<String, Value>, key: &str) -> Result<Option<i64>, ()> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::Number(number)) => number.as_i64().map(Some).ok_or(()),
        Some(Value::String(value)) => value.parse().map(Some).map_err(|_| ()),
        Some(_) => Err(()),
    }
}

#[test]
fn finalshell_default_dir_per_platform() {
    let home = Path::new("/fixture");
    let local = std::env::temp_dir();
    for (os, local, expected) in [
        ("macos", None, home.join("Library/FinalShell")),
        ("linux", None, home.join(".finalshell")),
        ("windows", Some(local.as_path()), local.join("finalshell")),
        ("windows", None, home.join("AppData/Local/finalshell")),
        ("windows", Some(Path::new("relative")), home.join("AppData/Local/finalshell")),
    ] {
        assert_eq!(platform_dir(home, os, local.map(PathBuf::from)), Some(expected));
    }
}
