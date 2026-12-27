//! Writes the system clipboard, except for a remote program's OSC 52 text (terminal/clipboard.rs); clippy.toml rejects raw GPUI writes without an allow.
//! A plain copy reports through `toast::copied`, which never says what was copied; so does a sensitive one that succeeds,
//! while its owner shows a failure where the secret is. On Windows both go through `os::clipboard`, because GPUI's write
//! drops its errors.
//! `copy_sensitive` mirrors the Mac app's `SystemPasteboard.copyLocal`: the owner keeps the returned handle, clears
//! the previous copy before a new one and clears it when its flow ends. `clear` empties the clipboard only while it
//! still holds that copy; while another app holds the clipboard it retries in the background, checking again each
//! time, so a busy clipboard never drops the clear. On Windows the copy also stays out of clipboard history and cloud
//! sync (`os::clipboard`) and fails rather than falling back to a plain write. Tests use the GPUI clipboard on every
//! platform, with `BUSY` standing in for another app that holds it; a macOS or Linux build never reports a failed copy.
//! shortcut: macOS and Linux GPUI builds write the plain clipboard, so Universal Clipboard and clipboard managers
//! still see the copy, and `clear` compares text, so the same text copied again elsewhere is cleared too; switch to
//! NSPasteboard `.currentHostOnly` with `changeCount` when the Mac app moves to GPUI.
#![allow(clippy::disallowed_methods)]
use gpui_kit::App;
#[cfg(any(test, not(windows)))]
use gpui_kit::ClipboardItem;
use std::{io, time::Duration};

const RETRY: Duration = Duration::from_millis(100);

#[cfg(test)]
pub(crate) const OURS: &str = "ui::clipboard";
#[cfg(test)]
thread_local! {pub(crate) static BUSY: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };}

pub fn copy(text: String, cx: &mut App) {
    let written = write(text, cx).is_ok();
    super::toast::copied(written, cx)
}

#[cfg(all(windows, not(test)))]
pub(crate) fn write(text: String, _: &App) -> io::Result<()> {
    crate::os::clipboard::copy(&text)
}

#[cfg(any(test, not(windows)))]
pub(crate) fn write(text: String, cx: &App) -> io::Result<()> {
    #[cfg(test)]
    busy()?;
    #[cfg(test)]
    let item = ClipboardItem::new_string_with_metadata(text, OURS.into());
    #[cfg(not(test))]
    let item = ClipboardItem::new_string(text);
    cx.write_to_clipboard(item);
    Ok(())
}

impl SensitiveCopy {
    pub fn clear(self, cx: &App) {
        if self.try_clear(cx).is_err() {
            cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(RETRY).await;
                    if cx.update(|cx| self.try_clear(cx)).is_ok() {
                        break;
                    }
                }
            })
            .detach()
        }
    }
}

#[cfg(all(windows, not(test)))]
#[must_use = "clear the copy when its flow ends"]
pub struct SensitiveCopy(u32);

#[cfg(all(windows, not(test)))]
pub fn copy_sensitive(text: String, cx: &mut App) -> io::Result<SensitiveCopy> {
    let copy = crate::os::clipboard::copy_local(&text).map(SensitiveCopy)?;
    super::toast::copied(true, cx);
    Ok(copy)
}

#[cfg(all(windows, not(test)))]
impl SensitiveCopy {
    fn try_clear(&self, _: &App) -> io::Result<()> {
        crate::os::clipboard::clear_local(self.0)
    }
}

#[cfg(any(test, not(windows)))]
#[must_use = "clear the copy when its flow ends"]
pub struct SensitiveCopy(u64);

#[cfg(any(test, not(windows)))]
pub fn copy_sensitive(text: String, cx: &mut App) -> io::Result<SensitiveCopy> {
    let hash = gpui_kit::ClipboardString::text_hash(&text);
    write(text, cx)?;
    super::toast::copied(true, cx);
    Ok(SensitiveCopy(hash))
}

#[cfg(any(test, not(windows)))]
impl SensitiveCopy {
    fn try_clear(&self, cx: &App) -> io::Result<()> {
        #[cfg(test)]
        busy()?;
        let current = cx.read_from_clipboard().and_then(|item| item.text());
        if current.is_some_and(|text| gpui_kit::ClipboardString::text_hash(&text) == self.0) {
            cx.write_to_clipboard(ClipboardItem { entries: Vec::new() })
        }
        Ok(())
    }
}

#[cfg(test)]
fn busy() -> io::Result<()> {
    match BUSY.get() {
        0 => Ok(()),
        left => {
            BUSY.set(left - 1);
            Err(io::ErrorKind::ResourceBusy.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn sensitive_copy_clears_only_its_own_text(cx: &mut TestAppContext) {
        let text = |cx: &mut TestAppContext| cx.read_from_clipboard().and_then(|item| item.text());
        cx.update(|cx| copy("plain".into(), cx));
        assert_eq!(text(cx).as_deref(), Some("plain"));
        cx.update(|cx| copy_sensitive("secret".into(), cx).unwrap().clear(cx));
        assert_eq!(text(cx), None);
        let secret = cx.update(|cx| copy_sensitive("secret".into(), cx).unwrap());
        cx.update(|cx| copy("other app".into(), cx));
        cx.update(|cx| secret.clear(cx));
        assert_eq!(text(cx).as_deref(), Some("other app"));
    }

    #[gpui_kit::test]
    fn busy_clipboard_fails_the_copy_and_delays_the_clear(cx: &mut TestAppContext) {
        let text = |cx: &mut TestAppContext| cx.read_from_clipboard().and_then(|item| item.text());
        BUSY.set(1);
        assert!(cx.update(|cx| copy_sensitive("secret".into(), cx)).is_err());
        assert_eq!(text(cx), None);

        let secret = cx.update(|cx| copy_sensitive("secret".into(), cx).unwrap());
        BUSY.set(2);
        cx.update(|cx| secret.clear(cx));
        cx.executor().advance_clock(RETRY);
        assert_eq!(text(cx).as_deref(), Some("secret"));
        cx.executor().advance_clock(RETRY);
        assert_eq!(text(cx), None);

        let secret = cx.update(|cx| copy_sensitive("secret".into(), cx).unwrap());
        BUSY.set(1);
        cx.update(|cx| secret.clear(cx));
        cx.update(|cx| copy("other app".into(), cx));
        cx.executor().advance_clock(RETRY);
        assert_eq!(text(cx).as_deref(), Some("other app"));
    }
}
