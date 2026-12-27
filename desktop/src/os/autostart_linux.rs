//! The file in the autostart directory is the sole source of truth. A desktop that turns the entry off itself leaves
//! the file and adds a key, so both count.
//! A path is quoted for `Exec` and then escaped once more as a value of the file.
use crate::{HIDDEN, launch::APP_ID};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub fn place() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|path| path.is_absolute());
    let config = config.unwrap_or_else(|| super::home().join(".config"));
    config.join("autostart").join(format!("{APP_ID}.desktop"))
}

/// Versions of the one-line install lie next to `current`, which outlives each of them. Linux marks a program that an
/// upgrade replaced while it runs; the new one is at the same path.
fn stable(exe: PathBuf) -> PathBuf {
    let exe = match exe.to_str().and_then(|path| path.strip_suffix(" (deleted)")) {
        Some(path) => path.into(),
        None => exe,
    };
    match exe.ancestors().nth(2) {
        Some(versions) if versions.ends_with("rokan-app") => versions.join("current/rokan-desktop"),
        _ => exe,
    }
}

fn exec(exe: &Path) -> io::Result<String> {
    let mut quoted = String::new();
    for c in exe.to_str().ok_or(io::ErrorKind::InvalidFilename)?.chars() {
        match c {
            '"' | '`' | '$' => quoted.extend(["\\\\", c.encode_utf8(&mut [0; 4])]),
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            '\n' => quoted.push_str("\\n"),
            _ => quoted.push(c),
        }
    }
    Ok(format!("Exec=\"{quoted}\" {HIDDEN}"))
}

fn command() -> io::Result<String> {
    exec(&stable(std::env::current_exe()?))
}

pub fn enabled(place: impl AsRef<Path>) -> bool {
    let (Ok(file), Ok(command)) = (fs::read_to_string(place), command()) else {
        return false;
    };
    let has = |wanted: &str| file.lines().any(|line| line == wanted);
    has(&command) && !has("Hidden=true") && !has("X-GNOME-Autostart-enabled=false")
}

pub fn set(place: impl AsRef<Path>, on: bool) -> io::Result<()> {
    let place = place.as_ref();
    if on {
        fs::create_dir_all(place.parent().unwrap())?;
        let command = command()?;
        return fs::write(place, format!("[Desktop Entry]\nType=Application\nName=Rokan\nIcon={APP_ID}\n{command}\n"));
    }
    match fs::remove_file(place) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[test]
fn exec_quotes_the_path_and_keeps_current() {
    for (path, expected) in [
        ("/opt/rokan/rokan-desktop", "/opt/rokan/rokan-desktop"),
        ("/opt/rokan/rokan-desktop (deleted)", "/opt/rokan/rokan-desktop"),
        ("/home/张 三/rokan-app/0.2.0/rokan-desktop", "/home/张 三/rokan-app/current/rokan-desktop"),
        ("/home/a/rokan-app/0.2.0/rokan-desktop (deleted)", "/home/a/rokan-app/current/rokan-desktop"),
        ("/home/100%/app", "/home/100%%/app"),
        (r#"/home/a"b/app"#, r#"/home/a\\"b/app"#),
        ("/home/$a`b/app", r"/home/\\$a\\`b/app"),
        (r"/home/a\b/app", r"/home/a\\\\b/app"),
    ] {
        assert_eq!(exec(&stable(path.into())).unwrap(), format!("Exec=\"{expected}\" --hidden"), "{path}");
    }
}

#[test]
fn autostart_writes_and_removes_its_file() {
    let dir = std::env::temp_dir().join(format!("rokan-autostart-{}", std::process::id()));
    let place = dir.join("autostart/app.desktop");
    set(&place, false).unwrap();
    assert!(!enabled(&place));
    set(&place, true).unwrap();
    assert!(enabled(&place));
    let file = fs::read_to_string(&place).unwrap();
    let exe = std::env::current_exe().unwrap();
    assert!(file.starts_with("[Desktop Entry]\nType=Application\n") && file.contains(&format!("\nExec=\"{}\" --hidden\n", exe.display())));
    for off in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
        fs::write(&place, format!("{file}{off}\n")).unwrap();
        assert!(!enabled(&place), "{off}");
        set(&place, true).unwrap();
        assert!(enabled(&place));
    }
    fs::write(&place, file.replace("Exec=\"", "Exec=\"/old")).unwrap();
    assert!(!enabled(&place));
    set(&place, false).unwrap();
    assert!(!place.exists());
    fs::remove_dir_all(dir).unwrap();
}
