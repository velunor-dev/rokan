//! Windows half of `ui::clipboard`. `copy` writes only the text, `copy_local` also keeps it on this machine. The
//! clipboard is opened with a message-only window owned by the calling thread, because opening it with NULL makes
//! EmptyClipboard leave no owner and SetClipboardData then fails. The three registered formats keep a local copy out
//! of clipboard history (Win+V) and cloud clipboard sync; they go on before the text, so a failed write never leaves
//! an unmarked secret. `ExcludeClipboardContentFromMonitorProcessing` accepts any data and gets the same DWORD 0 as
//! the other two, because a zero-size movable block is a discarded handle. Text is written as GPUI writes it: embedded
//! NUL becomes a space and line breaks become CRLF. The sequence number read after closing identifies the copy:
//! `clear_local` empties the clipboard only while it is unchanged. A copy waits briefly for another app to release the
//! clipboard and then fails rather than falling back to a plain write; a clear tries once and reports failure so
//! `ui::clipboard` retries later.
use std::{cell::Cell, io, ptr, thread, time::Duration};
use windows_sys::{
    Win32::{
        Foundation::{GlobalFree, HWND},
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData},
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::CF_UNICODETEXT,
        },
        UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE},
    },
    core::PCWSTR,
    w,
};

const MARKS: [PCWSTR; 3] = [
    w!("ExcludeClipboardContentFromMonitorProcessing"),
    w!("CanIncludeInClipboardHistory"),
    w!("CanUploadToCloudClipboard"),
];
const TRIES: usize = 5;

thread_local! {static OWNER: Cell<HWND> = const { Cell::new(ptr::null_mut()) };}

fn owner() -> io::Result<HWND> {
    OWNER.with(|owner| {
        if owner.get().is_null() {
            let window = unsafe {
                CreateWindowExW(
                    0,
                    w!("STATIC"),
                    ptr::null(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null(),
                )
            };
            if window.is_null() {
                return Err(io::Error::last_os_error());
            }
            owner.set(window)
        }
        Ok(owner.get())
    })
}

struct Open;

impl Open {
    fn new() -> io::Result<Self> {
        if unsafe { OpenClipboard(owner()?) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Open)
    }

    fn waiting() -> io::Result<Self> {
        let mut tries = 1;
        loop {
            match Self::new() {
                Err(_) if tries < TRIES => {
                    tries += 1;
                    thread::sleep(Duration::from_millis(20))
                }
                open => return open,
            }
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

fn set<T: Copy>(format: u32, data: &[T]) -> io::Result<()> {
    unsafe {
        let global = GlobalAlloc(GMEM_MOVEABLE, size_of_val(data));
        if global.is_null() {
            return Err(io::Error::last_os_error());
        }
        let target = GlobalLock(global);
        if !target.is_null() {
            ptr::copy_nonoverlapping(data.as_ptr().cast::<u8>(), target.cast(), size_of_val(data));
            GlobalUnlock(global);
            if !SetClipboardData(format, global).is_null() {
                return Ok(());
            }
        }
        let error = io::Error::last_os_error();
        GlobalFree(global);
        Err(error)
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.replace('\0', " ")
        .replace("\r\n", "\n")
        .replace('\n', "\r\n")
        .encode_utf16()
        .chain([0])
        .collect()
}

pub(crate) fn copy(text: &str) -> io::Result<()> {
    write(text, &[]).map(drop)
}

pub(crate) fn copy_local(text: &str) -> io::Result<u32> {
    write(text, &MARKS)
}

fn write(text: &str, marks: &[PCWSTR]) -> io::Result<u32> {
    {
        let _open = Open::waiting()?;
        if unsafe { EmptyClipboard() } == 0 {
            return Err(io::Error::last_os_error());
        }
        for &name in marks {
            let format = unsafe { RegisterClipboardFormatW(name) };
            if format == 0 {
                return Err(io::Error::last_os_error());
            }
            set(format, &[0u32])?;
        }
        set(u32::from(CF_UNICODETEXT), &wide(text))?;
    }
    Ok(unsafe { GetClipboardSequenceNumber() })
}

pub(crate) fn clear_local(sequence: u32) -> io::Result<()> {
    let _open = Open::new()?;
    if unsafe { GetClipboardSequenceNumber() } == sequence && unsafe { EmptyClipboard() } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use windows_sys::Win32::System::{
        DataExchange::{GetClipboardData, GetClipboardOwner, IsClipboardFormatAvailable},
        Memory::GlobalSize,
    };

    fn read<T: Copy>(format: u32) -> Vec<T> {
        unsafe {
            let global = GetClipboardData(format);
            assert!(!global.is_null(), "format {format} missing");
            let data = GlobalLock(global).cast::<T>();
            assert!(!data.is_null(), "format {format} cannot be locked");
            let copied = std::slice::from_raw_parts(data, GlobalSize(global) / size_of::<T>()).to_vec();
            GlobalUnlock(global);
            copied
        }
    }

    fn text() -> Option<String> {
        let _open = Open::new().unwrap();
        (unsafe { IsClipboardFormatAvailable(u32::from(CF_UNICODETEXT)) } != 0).then(|| {
            let wide = read::<u16>(u32::from(CF_UNICODETEXT));
            String::from_utf16(&wide[..wide.iter().position(|&c| c == 0).unwrap()]).unwrap()
        })
    }

    #[test]
    fn text_has_crlf_and_no_embedded_nul() {
        assert_eq!(String::from_utf16(&wide("a\0b\r\nc\nd")).unwrap(), "a b\r\nc\r\nd\0");
    }

    #[test]
    #[ignore = "replaces the clipboard of the signed-in Windows user"]
    fn local_copy_is_marked_and_cleared_only_while_unchanged() {
        let sequence = copy_local("secret").unwrap();
        {
            let _open = Open::new().unwrap();
            assert_eq!(unsafe { GetClipboardOwner() }, owner().unwrap());
            for name in MARKS {
                assert_eq!(read::<u32>(unsafe { RegisterClipboardFormatW(name) })[0], 0);
            }
        }
        assert_eq!(text().as_deref(), Some("secret"));

        let held = Arc::new(Barrier::new(2));
        let holder = thread::spawn({
            let held = held.clone();
            move || {
                let _open = Open::new().unwrap();
                held.wait();
                held.wait();
            }
        });
        held.wait();
        assert!(clear_local(sequence).is_err());
        held.wait();
        holder.join().unwrap();
        assert_eq!(text().as_deref(), Some("secret"));
        clear_local(sequence).unwrap();
        assert_eq!(text(), None);

        let sequence = copy_local("secret").unwrap();
        {
            let _open = Open::new().unwrap();
            unsafe { EmptyClipboard() };
            set(u32::from(CF_UNICODETEXT), &wide("other app")).unwrap();
        }
        clear_local(sequence).unwrap();
        assert_eq!(text().as_deref(), Some("other app"));

        copy("plain").unwrap();
        assert_eq!(text().as_deref(), Some("plain"));
        for name in MARKS {
            assert_eq!(unsafe { IsClipboardFormatAvailable(RegisterClipboardFormatW(name)) }, 0);
        }
    }
}
