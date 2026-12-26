//! Paths of Windows hosts, for callers that already know the host is one. SFTP writes C:\a as /C:/a, and that is the
//! form the app keeps everywhere; it is translated only where someone types a path and where one is copied or typed
//! into a terminal. A colon anywhere but after the drive is refused: writing to a:b would succeed and put the content
//! in a hidden stream of the file a.
//!
//! The server lists the drives as folders of /, where nothing else can be. windows_writable refuses / and what is
//! directly in it, so that no drive is deleted, renamed, moved or replaced, and nothing is created beside them. It looks
//! at the path alone and takes dots into account. windows_target includes this.
//!
//! shortcut: two spellings of a name that differ in case are two transfer targets, compare names as Windows does when
//! that is a problem.
//! shortcut: network paths (\\server\share) are not handled, convert them when a host needs them.

pub fn windows_path(typed: &str) -> Option<String> {
    let path = typed.replace('\\', "/");
    let rest = match path.strip_prefix('/').unwrap_or(&path).as_bytes() {
        [drive, b':', rest @ ..] if drive.is_ascii_alphabetic() && matches!(rest, [] | [b'/', ..]) => rest,
        _ => return (!path.contains(':')).then_some(path),
    };
    let drive = &path[..path.len() - rest.len()];
    let slash = if drive.starts_with('/') { "" } else { "/" };
    let rest = if rest.is_empty() { "/" } else { &path[drive.len()..] };
    (!rest.contains(':')).then(|| format!("{slash}{drive}{rest}"))
}

pub fn windows_writable(path: &str) -> bool {
    let mut depth = 0usize;
    for name in path.split('/') {
        match name {
            "" | "." => {}
            ".." => depth = depth.saturating_sub(1),
            _ => depth += 1,
        }
    }
    depth > 1
}

pub fn windows_target(path: &str) -> bool {
    windows_path(path).as_deref() == Some(path) && windows_writable(path)
}

pub fn shown_path(path: &str) -> String {
    match path.as_bytes() {
        [b'/', drive, b':'] if drive.is_ascii_alphabetic() => format!("{}\\", &path[1..]),
        [b'/', drive, b':', b'/', ..] if drive.is_ascii_alphabetic() => path[1..].replace('/', "\\"),
        _ => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_convert() {
        for (typed, path) in [
            (r"C:\a\b", Some("/C:/a/b")),
            ("C:/a/b", Some("/C:/a/b")),
            ("/C:/a/b", Some("/C:/a/b")),
            ("c:", Some("/c:/")),
            (r"C:\", Some("/C:/")),
            ("/", Some("/")),
            (r"docs\a", Some("docs/a")),
            (r"~\a", Some("~/a")),
            ("C:a", None),
            ("a:b", None),
            (r"C:\a:b", None),
            (r"docs\a:b", None),
            ("1:/a", None),
        ] {
            assert_eq!(windows_path(typed).as_deref(), path, "{typed}");
        }
        for (path, valid) in [
            ("/C:/a", true),
            ("/C:/a:b", false),
            (r"/C:/a\b", false),
            ("/docs/a", true),
            ("/C:", false),
            ("/a", false),
        ] {
            assert_eq!(windows_target(path), valid, "{path}");
        }
    }

    #[test]
    fn the_drives_and_their_list_cannot_be_changed() {
        for path in ["/", "", "//", "/C:", "/C:/", "//C:", "/./C:/.", "/C:/..", "/C:/../D:", "/C:/a/../../D:/", "/a"] {
            assert!(!windows_writable(path), "{path}");
        }
        for path in ["/C:/a", "/C:/a/", "/C:/a/b", "/C:/a/../b", "/../C:/a"] {
            assert!(windows_writable(path), "{path}");
        }
    }

    #[test]
    fn shown_paths_round_trip() {
        for (path, shown) in [
            ("/C:/a/b", r"C:\a\b"),
            ("/C:", r"C:\"),
            ("/C:/", r"C:\"),
            ("/", "/"),
            ("docs/a", "docs/a"),
            ("/1:/a", "/1:/a"),
        ] {
            assert_eq!(shown_path(path), shown);
            assert_eq!(windows_path(shown).is_some(), path != "/1:/a", "{shown}");
        }
        assert_eq!(windows_path(&shown_path("/C:/a/b")).as_deref(), Some("/C:/a/b"));
    }
}
