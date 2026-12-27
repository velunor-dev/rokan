//! Ignore HKCR\Unknown: its OpenWith command succeeds even with SEE_MASK_FLAG_NO_UI.
//! Always override the verb class for downloaded files. Their own open command may execute them. On Linux they open in the
//! default text editor for the same reason, never in the app for their type. gtk-launch ends once the editor has started.
use std::{io, path::PathBuf, process::Child};

#[cfg(windows)]
pub fn downloads() -> io::Result<PathBuf> {
    super::installation::folder(&windows::Win32::UI::Shell::FOLDERID_Downloads).map_err(io::Error::other)
}
#[cfg(target_os = "macos")]
pub fn downloads() -> io::Result<PathBuf> {
    Ok(std::env::temp_dir())
}
#[cfg(target_os = "linux")]
pub fn downloads() -> io::Result<PathBuf> {
    let home = super::home();
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|path| path.is_absolute());
    let dirs = std::fs::read_to_string(config.unwrap_or_else(|| home.join(".config")).join("user-dirs.dirs"));
    Ok(downloads_in(&dirs.unwrap_or_default(), &home))
}

/// The file holds shell assignments whose values start with `$HOME/` or `/`.
#[cfg(any(target_os = "linux", test))]
fn downloads_in(dirs: &str, home: &std::path::Path) -> PathBuf {
    let set = dirs.lines().rev().find_map(|line| {
        let value = line.trim().strip_prefix("XDG_DOWNLOAD_DIR=\"")?.strip_suffix('"')?;
        let (base, rest) = match value.strip_prefix("$HOME") {
            Some(rest) => (home, rest),
            None => (std::path::Path::new("/"), value),
        };
        let mut escaped = false;
        let mut rest = rest.to_owned();
        rest.retain(|c| {
            escaped = c == '\\' && !escaped;
            !escaped
        });
        Some(base.join(rest.strip_prefix('/')?))
    });
    set.unwrap_or_else(|| home.join("Downloads"))
}

#[test]
fn downloads_from_user_dirs() {
    for (dirs, expected) in [
        (
            "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"$HOME/下载\"\n",
            "/home/me/下载",
        ),
        ("XDG_DOWNLOAD_DIR=\"/data/in\"", "/data/in"),
        ("XDG_DOWNLOAD_DIR=\"$HOME/a \\\"b\\\" \\\\ \\$c\"", r#"/home/me/a "b" \ $c"#),
        ("XDG_DOWNLOAD_DIR=\"$HOME/\"", "/home/me"),
        ("XDG_DOWNLOAD_DIR=\"Downloads/in\"", "/home/me/Downloads"),
        ("XDG_DOWNLOAD_DIR=\"$HOMEWARD/in\"", "/home/me/Downloads"),
        ("XDG_DESKTOP_DIR=\"$HOME/Desktop\"", "/home/me/Downloads"),
        ("", "/home/me/Downloads"),
    ] {
        let found = downloads_in(dirs, std::path::Path::new("/home/me"));
        assert_eq!(found, std::path::Path::new(expected), "{dirs}");
    }
}

#[cfg(test)]
thread_local! {pub(crate) static FAIL_BROWSER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };}

#[cfg(test)]
thread_local! {pub(crate) static OPENED: std::cell::RefCell<Option<(String,String)>>=const {std::cell::RefCell::new(None)};}

#[cfg(all(windows, not(test)))]
pub(crate) fn browser(url: &str, _: &mut gpui_kit::App) -> io::Result<()> {
    open(url, None)
}
#[cfg(any(test, not(windows)))]
pub(crate) fn browser(url: &str, cx: &mut gpui_kit::App) -> io::Result<()> {
    #[cfg(test)]
    if FAIL_BROWSER.get() {
        return Err(io::ErrorKind::NotFound.into());
    }
    cx.open_url(url);
    Ok(())
}

pub async fn edit(path: &str, editor: &str) -> io::Result<Option<Child>> {
    if editor.is_empty() {
        #[cfg(all(target_os = "linux", not(test)))]
        return started(text_editor(path)).await.map(|()| None);
        #[cfg(any(test, not(target_os = "linux")))]
        return edit_as(path, ".txt");
    }
    launch(editor, path)
}

fn launch(editor: &str, path: &str) -> io::Result<Option<Child>> {
    #[cfg(test)]
    {
        OPENED.set(Some((path.into(), editor.into())));
        Ok(None)
    }
    #[cfg(all(windows, not(test)))]
    {
        std::process::Command::new(editor).arg(path).spawn().map(Some)
    }
    #[cfg(all(unix, not(test)))]
    {
        let mut child = std::process::Command::new(editor).arg(path).spawn()?;
        std::thread::spawn(move || child.wait()); // reaps the child
        Ok(None)
    }
}

#[cfg(test)]
pub(crate) fn edit_as(path: &str, class: &str) -> io::Result<Option<Child>> {
    launch(class, path)
}

#[cfg(all(target_os = "macos", not(test)))]
pub(crate) fn edit_as(path: &str, _: &str) -> io::Result<Option<Child>> {
    launch("open", path)
}

#[cfg(target_os = "linux")]
fn text_editor(path: &str) -> std::process::Command {
    let script = r#"app=$(xdg-mime query default text/plain) && [ -n "$app" ] && exec gtk-launch "$app" "$1""#;
    let mut command = std::process::Command::new("sh");
    command.args(["-c", script, "sh", path]);
    command
}

#[cfg(target_os = "linux")]
async fn started(mut command: std::process::Command) -> io::Result<()> {
    let (sender, status) = futures::channel::oneshot::channel();
    std::thread::spawn(move || sender.send(command.status()));
    match status.await {
        Ok(Ok(status)) if status.success() => Ok(()),
        _ => Err(io::Error::other("no text editor started")),
    }
}

#[cfg(target_os = "linux")]
#[test]
fn downloads_open_in_the_default_text_editor_or_not_at_all() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = std::env::temp_dir().join(format!("rokan-text-editor-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = |name: &str, script: &str| {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    let opened = || {
        let mut command = text_editor("/tmp/a page.html");
        command.env("PATH", format!("{}:/usr/bin:/bin", dir.display())).env("LOG", dir.join("log"));
        let started = futures::executor::block_on(started(command)).is_ok();
        (started, std::fs::read_to_string(dir.join("log")).unwrap_or_default())
    };
    program("xdg-open", r#"echo "open $1" >>"$LOG""#);
    program("xdg-mime", "");
    program("gtk-launch", r#"echo "launched" >>"$LOG""#);
    assert_eq!(opened(), (false, String::new()));
    program("xdg-mime", "echo org.gnome.TextEditor.desktop");
    program("gtk-launch", "exit 1");
    assert_eq!(opened(), (false, String::new()));
    program("gtk-launch", r#"echo "$1 $2" >>"$LOG""#);
    assert_eq!(opened(), (true, "org.gnome.TextEditor.desktop /tmp/a page.html\n".into()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(all(windows, not(test)))]
pub(crate) fn edit_as(path: &str, class: &str) -> io::Result<Option<Child>> {
    use windows_sys::Win32::Foundation::ERROR_NO_ASSOCIATION;
    match open(path, Some(class)) {
        Ok(()) => Ok(None),
        Err(e) if e.raw_os_error() == Some(ERROR_NO_ASSOCIATION as i32) => launch("notepad.exe", path),
        Err(e) => Err(e),
    }
}

#[cfg(all(windows, not(test)))]
fn open(path: &str, class: Option<&str>) -> io::Result<()> {
    use windows_sys::Win32::{
        Foundation::ERROR_NO_ASSOCIATION,
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    };
    let file: Vec<_> = path.encode_utf16().chain([0]).collect();
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of_val(&info) as u32;
    info.lpVerb = windows_sys::w!("open");
    info.lpFile = file.as_ptr();
    info.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
    info.nShow = SW_SHOWNORMAL;
    let association;
    if let Some(class) = class {
        association = class.encode_utf16().chain([0]).collect::<Vec<_>>();
        let mut len = 0;
        let result = unsafe {
            AssocQueryStringW(
                ASSOCF_VERIFY | ASSOCF_INIT_IGNOREUNKNOWN,
                ASSOCSTR_COMMAND,
                association.as_ptr(),
                info.lpVerb,
                std::ptr::null_mut(),
                &mut len,
            )
        };
        if result < 0 || len <= 1 {
            return Err(io::Error::from_raw_os_error(ERROR_NO_ASSOCIATION as i32));
        }
        info.lpClass = association.as_ptr();
        info.fMask |= SEE_MASK_CLASSNAME;
    }
    if unsafe { ShellExecuteExW(&mut info) } != 0 {
        Ok(())
    } else if info.hInstApp as usize == SE_ERR_NOASSOC as usize {
        Err(io::Error::from_raw_os_error(ERROR_NO_ASSOCIATION as i32))
    } else {
        Err(io::Error::last_os_error())
    }
}

#[test]
fn executable_downloads_use_text_class_or_explicit_editor() {
    for (editor, expected) in [("", ".txt"), ("editor.exe", "editor.exe")] {
        futures::executor::block_on(edit("download.exe", editor)).unwrap();
        assert_eq!(OPENED.take().unwrap().1, expected);
    }
}
