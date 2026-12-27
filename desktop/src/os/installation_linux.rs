//! The one-line install puts each version in a directory of its own under `rokan-app`, and `current` links to the one in
//! use. The system packages install to /opt/rokan, where the file `package` names their kind. Anything else is portable.
//! A one-line install beside a system package counts as the package, since setup.sh refuses to update it: its command
//! removes the one-line install first.
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
pub(crate) enum Installation {
    /// The command that updates it.
    Package(String),
    /// The directory of the running version.
    User(PathBuf),
    Portable,
}

pub(crate) fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| super::home().join(".local/share"))
}

pub(crate) fn installation() -> Installation {
    std::env::current_exe().map_or(Installation::Portable, |exe| detect(&exe, Path::new("/opt/rokan"), &data_home()))
}

fn detect(exe: &Path, package: &Path, data: &Path) -> Installation {
    let Some(dir) = exe.canonicalize().ok().and_then(|exe| Some(exe.parent()?.to_owned())) else {
        return Installation::Portable;
    };
    let update = match std::fs::read_to_string(package.join("package")).unwrap_or_default().trim() {
        "deb" => Some("sudo apt update && sudo apt install rokan"),
        "rpm" => Some("sudo dnf upgrade --refresh rokan"),
        _ => None,
    };
    if package.canonicalize().is_ok_and(|package| dir == package) {
        return update.map_or(Installation::Portable, |update| Installation::Package(update.into()));
    }
    let version = dir.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let ours = data.join("rokan-app").canonicalize().is_ok_and(|root| dir.parent() == Some(&root));
    if !ours || version.parse::<rokan_update::Version>().is_err() {
        return Installation::Portable;
    }
    let Some(update) = update else { return Installation::User(dir) };
    let setup = dir.with_file_name("current").join("setup.sh");
    let setup = rokan_core::collect::quote(&setup.to_string_lossy());
    Installation::Package(format!("{setup} uninstall && {update}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn the_real_place_of_the_program_tells_how_it_was_installed() {
        let base = std::env::temp_dir().join(format!("rokan 安装 {}", std::process::id()));
        let program = |dir: PathBuf| {
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("rokan-desktop"), "").unwrap();
            dir.join("rokan-desktop")
        };
        let (package, home, moved) = (base.join("opt"), base.join("home/.local/share"), base.join("moved data"));
        let user = program(home.join("rokan-app/0.1.2"));
        let elsewhere = program(moved.join("rokan-app/0.1.2"));
        let staged = program(home.join("rokan-app/.update"));
        let nested = program(home.join("rokan-app/0.1.2/agents"));
        let portable = program(base.join("0.1.2"));
        let system = program(package.clone());
        symlink("0.1.2", home.join("rokan-app/current")).unwrap();
        symlink(&user, base.join("rokan-desktop")).unwrap();
        symlink(&home, base.join("linked")).unwrap();
        let installed = Installation::User(user.parent().unwrap().canonicalize().unwrap());
        for (exe, data) in [
            (&user, &home),
            (&home.join("rokan-app/current/rokan-desktop"), &home),
            (&base.join("rokan-desktop"), &home),
            (&user, &base.join("linked")),
        ] {
            assert_eq!(detect(exe, &package, data), installed, "{exe:?} {data:?}");
        }
        let elsewhere_dir = elsewhere.parent().unwrap().canonicalize().unwrap();
        assert_eq!(detect(&elsewhere, &package, &moved), Installation::User(elsewhere_dir));
        for (exe, data) in [
            (&user, &moved),
            (&staged, &home),
            (&nested, &home),
            (&portable, &home),
            (&system, &home),
            (&base.join("missing"), &home),
        ] {
            assert_eq!(detect(exe, &package, data), Installation::Portable, "{exe:?} {data:?}");
        }
        for (kind, command) in [
            ("deb\n", "sudo apt update && sudo apt install rokan"),
            ("rpm", "sudo dnf upgrade --refresh rokan"),
        ] {
            fs::write(package.join("package"), kind).unwrap();
            assert_eq!(detect(&system, &package, &home), Installation::Package(command.into()));
            assert_eq!(detect(&portable, &package, &home), Installation::Portable);
            let setup = home.canonicalize().unwrap().join("rokan-app/current/setup.sh");
            let both = format!("'{}' uninstall && {command}", setup.display());
            assert_eq!(detect(&user, &package, &home), Installation::Package(both));
        }
        fs::remove_dir_all(base).unwrap();
    }
}
