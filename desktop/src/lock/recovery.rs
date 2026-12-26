//! Mirrors Lock/RecoveryKeyView.swift. Keep the words and QR together for a single
//! presentation. Never replace an existing backup or follow a destination symlink.
use super::qr::Qr;
use crate::theme::{Theme, ThemeColorName::*};
use gpui_kit::{Div, Window, div, prelude::*, px};
use rokan_app::{
    app::{RecoveryKey, Zeroizing},
    i18n::t,
};
use std::{
    fs::File,
    io::{self, Write},
    path::Path,
};

fn word_label(word: &str) -> gpui_kit::SharedString {
    rokan_app::app::display_word(word)
        .map(gpui_kit::SharedString::new_static)
        .unwrap_or_else(|| gpui_kit::SharedString::new(word))
}

#[test]
fn repeated_words_share_static_labels() {
    let a = word_label("abandon");
    let b = word_label("abandon");
    assert_eq!(a.as_str(), "abandon");
    assert_eq!(a.as_ptr(), b.as_ptr());
}

pub(crate) struct Recovery {
    pub words: Zeroizing<String>,
    pub root_id: String,
    pub qr: Option<Qr>,
}
impl Recovery {
    pub fn new(key: RecoveryKey) -> Self {
        Self {
            qr: Qr::new(&key.words),
            words: Zeroizing::new(key.words),
            root_id: key.root_id,
        }
    }
    pub fn view(&self, theme: &Theme, w: &Window) -> Div {
        let m = &theme.metrics;
        let mut grid = div().flex().items_center().gap(px(m.spacing[1]));
        let mut words = self.words.split_whitespace().enumerate();
        for _ in 0..4 {
            let column = div().flex_1().flex().flex_col().children(words.by_ref().take(6).map(|(index, word)| {
                div()
                    .flex()
                    .items_center()
                    .h(px(m.h28))
                    .gap(px(m.spacing[0]))
                    .child(
                        div()
                            .text_color(theme.color(TextTertiary))
                            .text_size(px(m.caption))
                            .child((index + 1).to_string()),
                    )
                    .child(word_label(word))
            }));
            grid = grid.child(column);
        }
        grid.when_some(self.qr.as_ref(), |e, qr| {
            e.child(div().id("security-recovery-qr").aria_label(t("ui-recovery-qr")).child(qr.draw(theme, w)))
        })
    }
}
pub(crate) fn save(path: &Path, words: &str) -> io::Result<()> {
    save_with(path, |out| {
        #[cfg(windows)]
        if !rokan_winsec::owner_only_dacl(path)? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        writeln!(out, "{words}")?;
        out.sync_all()
    })
}

#[cfg(unix)]
fn save_with(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let id = rokan_app::app::random_uuid().map_err(io::Error::other)?;
    let tmp = path.with_file_name(format!(".rokan-{id}.tmp"));
    let mut out = File::options().mode(0o600).create_new(true).write(true).open(&tmp)?;
    let result = write(&mut out).and_then(|()| std::fs::hard_link(&tmp, path));
    std::fs::remove_file(tmp)?;
    result
}

#[cfg(windows)]
fn create(path: &Path) -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::{
        Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE},
        Security::{SE_DACL_PROTECTED, SetSecurityDescriptorControl},
        Storage::FileSystem::*,
    };
    let owner = rokan_winsec::OwnerOnly::new(&rokan_winsec::current_user()?, FILE_ALL_ACCESS)?;
    let attrs = owner.attributes();
    let path = rokan_winsec::wide_path(path)?;
    unsafe {
        if SetSecurityDescriptorControl(attrs.lpSecurityDescriptor, SE_DACL_PROTECTED, SE_DACL_PROTECTED) == 0 {
            return Err(io::Error::last_os_error());
        }
        let handle = CreateFileW(
            path.as_ptr(),
            GENERIC_WRITE | DELETE,
            0,
            &attrs,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(handle))
    }
}

#[cfg(windows)]
fn save_with(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let mut out = create(path)?;
    if let Err(error) = write(&mut out) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::*;
        let delete = FILE_DISPOSITION_INFO { DeleteFile: 1 };
        if unsafe {
            SetFileInformationByHandle(
                out.as_raw_handle(),
                FileDispositionInfo,
                (&raw const delete).cast(),
                size_of_val(&delete) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn failed_save_preserves_a_concurrent_destination() {
    let dir = std::env::temp_dir().join(format!("rokan-save-race-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("backup");
    let other = dir.join("other");
    std::fs::write(&other, b"other").unwrap();
    let result = save_with(&path, |out| {
        out.write_all(b"partial")?;
        std::fs::rename(&other, &path)?;
        Err(io::Error::other("sync failed"))
    });
    let retained = std::fs::read(&path).ok();
    if retained.is_some() {
        std::fs::remove_file(&path).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
    assert!(result.is_err());
    assert_eq!(retained.as_deref(), Some(b"other".as_slice()));
}

#[test]
fn failed_save_removes_only_new_file() {
    let path = std::env::temp_dir().join(format!("rokan-partial-{}.txt", std::process::id()));
    let result = save_with(&path, |out| {
        out.write_all(b"partial")?;
        Err(io::Error::other("sync failed"))
    });
    assert!(result.is_err());
    assert!(!path.exists());
    save(&path, "retry").unwrap();
    assert!(save(&path, "replace").is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "retry\n");
    std::fs::remove_file(path).unwrap();
}
