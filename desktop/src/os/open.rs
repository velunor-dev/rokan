//! Ignore HKCR\Unknown: its OpenWith command succeeds even with SEE_MASK_FLAG_NO_UI.
//! Always override the verb class for downloaded files. Their own open command may execute them.
use std::{io, path::PathBuf, process::Child};

#[cfg(windows)]
pub fn downloads() -> io::Result<PathBuf> {
    super::installation::folder(&windows::Win32::UI::Shell::FOLDERID_Downloads).map_err(io::Error::other)
}
#[cfg(not(windows))]
pub fn downloads() -> io::Result<PathBuf> {
    Ok(std::env::temp_dir())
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

pub fn edit(path: &str, editor: &str) -> io::Result<Option<Child>> {
    if editor.is_empty() {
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
    #[cfg(all(not(windows), not(test)))]
    {
        let _ = (path, editor);
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(any(test, not(windows)))]
pub(crate) fn edit_as(path: &str, class: &str) -> io::Result<Option<Child>> {
    launch(class, path)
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
        edit("download.exe", editor).unwrap();
        assert_eq!(OPENED.take().unwrap().1, expected);
    }
}
