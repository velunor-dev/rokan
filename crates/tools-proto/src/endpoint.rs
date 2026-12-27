use std::path::{Path, PathBuf};

/// The app's data directory. On macOS and Linux the command-line service listens on `tools.sock` in it.
pub fn data_dir(home: &Path, development: bool) -> PathBuf {
    let base = std::env::var_os(if cfg!(windows) { "APPDATA" } else { "XDG_DATA_HOME" });
    data_dir_in(home, std::env::consts::OS, base.map(PathBuf::from), development)
}

/// `data_dir` without the environment's say.
pub fn default_data_dir(home: &Path, development: bool) -> PathBuf {
    data_dir_in(home, std::env::consts::OS, None, development)
}

fn data_dir_in(home: &Path, os: &str, base: Option<PathBuf>, development: bool) -> PathBuf {
    let name = if development { "Rokan Dev" } else { "Rokan" };
    let base = base.filter(|path| path.is_absolute());
    match os {
        "macos" => home.join("Library/Application Support").join(name),
        "windows" => base.unwrap_or_else(|| home.join("AppData/Roaming")).join(name),
        _ => base
            .unwrap_or_else(|| home.join(".local/share"))
            .join(if development { "rokan-dev" } else { "rokan" }),
    }
}

pub fn pipe_name(development: bool, sid: &str) -> String {
    let prefix = if development { "rokan-dev" } else { "rokan" };
    format!(r"\\.\pipe\{prefix}-tools-{sid}")
}

#[cfg(windows)]
pub fn pipe_path(development: bool) -> std::io::Result<PathBuf> {
    if let Some(path) = std::env::var_os("ROKAN_SOCKET") {
        return Ok(path.into());
    }
    Ok(pipe_name(development, &rokan_winsec::current_user()?.to_string_sid()?).into())
}

#[test]
fn data_dir_per_platform() {
    let (home, app) = (Path::new("/fixture"), if cfg!(windows) { "C:/app" } else { "/app" });
    for (os, base, development, expected) in [
        ("macos", None, false, "/fixture/Library/Application Support/Rokan".to_owned()),
        ("macos", Some(app), true, "/fixture/Library/Application Support/Rokan Dev".to_owned()),
        ("windows", Some(app), false, format!("{app}/Rokan")),
        ("windows", Some(app), true, format!("{app}/Rokan Dev")),
        ("windows", Some("relative"), false, "/fixture/AppData/Roaming/Rokan".to_owned()),
        ("windows", None, true, "/fixture/AppData/Roaming/Rokan Dev".to_owned()),
        ("linux", Some(app), false, format!("{app}/rokan")),
        ("linux", Some(app), true, format!("{app}/rokan-dev")),
        ("linux", Some("relative"), false, "/fixture/.local/share/rokan".to_owned()),
        ("linux", None, false, "/fixture/.local/share/rokan".to_owned()),
        ("linux", None, true, "/fixture/.local/share/rokan-dev".to_owned()),
    ] {
        assert_eq!(data_dir_in(home, os, base.map(PathBuf::from), development), Path::new(&expected));
    }
}

#[test]
fn pipe_names_split_development() {
    for (development, prefix) in [(false, "rokan"), (true, "rokan-dev")] {
        assert_eq!(pipe_name(development, "S-1-5-21"), format!(r"\\.\pipe\{prefix}-tools-S-1-5-21"));
    }
}
