//! The Run value is the sole source of truth. Tests inject a disposable subkey.
use crate::HIDDEN;
use windows_registry::CURRENT_USER;

use super::installation::{RUN, remove_run};

pub fn place() -> &'static str {
    RUN
}

fn command() -> std::io::Result<String> {
    Ok(format!("\"{}\" {HIDDEN}", std::env::current_exe()?.display()))
}
pub fn enabled(path: &str) -> bool {
    CURRENT_USER
        .open(path)
        .and_then(|k| k.get_string("Rokan"))
        .is_ok_and(|s| command().is_ok_and(|cmd| s == cmd))
}
pub fn set(path: &str, on: bool) -> std::io::Result<()> {
    if on {
        let key = CURRENT_USER.create(path).map_err(std::io::Error::other)?;
        key.set_string("Rokan", command()?)
    } else {
        remove_run(CURRENT_USER, path)
    }
    .map_err(std::io::Error::other)
}
#[test]
fn autostart_reads_and_writes_run_value() {
    let path = format!(
        r"Software\RokanTest-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    );
    let key = CURRENT_USER.create(&path).unwrap();
    assert!(!enabled(&path));
    set(&path, true).unwrap();
    assert!(enabled(&path));
    assert_eq!(
        key.get_string("Rokan").unwrap(),
        format!("\"{}\" --hidden", std::env::current_exe().unwrap().display())
    );
    set(&path, false).unwrap();
    assert!(key.get_string("Rokan").is_err());
    CURRENT_USER.remove_tree(path).unwrap();
}
