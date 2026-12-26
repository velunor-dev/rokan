//! The clipboard of the user's session. What a program marked as not for others, as password managers do, is not read.
//! Text comes before a picture. Copied files count as nothing.
//!
//! Windows makes a CF_DIB of every bitmap, so that is the only kind read here (desk/bitmap.rs). A picture is written as the PNG it is or becomes, for
//! programs that keep transparency, and as a CF_DIBV5 for the others.
//!
//! Memory from GetClipboardData belongs to the clipboard and is locked while it is read. Memory for SetClipboardData
//! belongs to the clipboard once that succeeds, and is freed here otherwise. All of it is ready before the clipboard is
//! emptied, since what was there cannot be put back. Another program may have the clipboard open for a moment, so
//! opening it is tried again. The window that opens the clipboard lives as long as Clipboard, because EmptyClipboard
//! makes it the owner.
//!
//! The test gives its process a window station of its own first, so the clipboard is not the user's. That holds for the
//! whole process, which is why the test starts itself again.

use std::fs;
use std::ptr::{copy_nonoverlapping, null, null_mut};
use std::thread::sleep;
use std::time::Duration;

use rokan_collect::desktop::{Clip, Outcome, Reason, Rect};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL, HWND};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_UNICODETEXT};
use windows_sys::Win32::UI::ColorSystem::LCS_sRGB;
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE};
use windows_sys::core::w;

use super::shot::pack;
use super::{Fault, Unwanted, wanted};
use crate::desk::bitmap::{Layout, layout};
use crate::desk::geometry::{fit, picture_room};
use crate::windows::picture::{Canvas, Scaled, factory};
use crate::windows::wide;

const TRIES: u32 = 20;
const AGAIN: Duration = Duration::from_millis(25);
const TEXT: usize = 256 << 10;
const FILE: u64 = 64 << 20;
const PIXELS: u64 = 64_000_000;
const SIDE: u32 = 2576;
const PRIVATE: &str = "ExcludeClipboardContentFromMonitorProcessing";
const ALLOWED: [&str; 2] = ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"];

struct Clipboard(HWND);

impl Clipboard {
    fn open() -> Result<Self, Fault> {
        let window = unsafe { CreateWindowExW(0, w!("STATIC"), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), null_mut(), null()) };
        if window.is_null() {
            return Err(Fault::BUSY);
        }
        for _ in 0..TRIES {
            if unsafe { OpenClipboard(window) } != 0 {
                return Ok(Self(window));
            }
            sleep(AGAIN);
        }
        unsafe { DestroyWindow(window) };
        Err(Fault::BUSY)
    }

    fn get(&self, format: u32) -> Option<Memory> {
        let memory = unsafe { GetClipboardData(format) };
        let start = if memory.is_null() { null_mut() } else { unsafe { GlobalLock(memory) } };
        (!start.is_null()).then(|| Memory(memory, unsafe { std::slice::from_raw_parts(start.cast(), GlobalSize(memory)) }))
    }

    fn set(&self, format: u32, block: Block) -> Result<(), Fault> {
        if unsafe { SetClipboardData(format, block.0) }.is_null() {
            return Err(Fault::BUSY);
        }
        std::mem::forget(block);
        Ok(())
    }

    fn is_private(&self) -> bool {
        let there = |name| unsafe { IsClipboardFormatAvailable(named(name)) } != 0;
        let allows = |name| {
            self.get(named(name))
                .and_then(|flag| flag.1.first_chunk().copied())
                .is_some_and(|flag: [u8; 4]| flag != [0; 4])
        };
        there(PRIVATE) || ALLOWED.iter().any(|name| there(name) && !allows(name))
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
            DestroyWindow(self.0);
        }
    }
}

struct Block(HGLOBAL);

impl Block {
    fn new(parts: &[&[u8]]) -> Result<Self, Fault> {
        let block = Self(unsafe { GlobalAlloc(GMEM_MOVEABLE, parts.iter().map(|part| part.len()).sum()) });
        let start: *mut u8 = if block.0.is_null() {
            null_mut()
        } else {
            unsafe { GlobalLock(block.0) }.cast()
        };
        if start.is_null() {
            return Err(Fault::BUSY);
        }
        let mut at = 0;
        for part in parts {
            unsafe { copy_nonoverlapping(part.as_ptr(), start.add(at), part.len()) };
            at += part.len();
        }
        unsafe { GlobalUnlock(block.0) };
        Ok(block)
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        unsafe { GlobalFree(self.0) };
    }
}

struct Memory(HGLOBAL, &'static [u8]);

impl Drop for Memory {
    fn drop(&mut self) {
        unsafe { GlobalUnlock(self.0) };
    }
}

fn named(format: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(wide(format).as_ptr()) }
}

pub(super) fn read() -> Result<Outcome, Fault> {
    let clipboard = Clipboard::open()?;
    if clipboard.is_private() {
        return Err(Reason::ClipboardPrivate.into());
    }
    if let Some(text) = clipboard.get(CF_UNICODETEXT.into()) {
        let units = text.1.as_chunks().0.iter().map(|unit| u16::from_ne_bytes(*unit));
        let mut text: String = char::decode_utf16(units.take_while(|&unit| unit != 0))
            .map(|character| character.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect();
        let truncated = text.len() > TEXT;
        text.truncate(text.floor_char_boundary(TEXT));
        return Ok(Outcome::Text { text, truncated });
    }
    let Some(bitmap) = clipboard.get(CF_DIB.into()) else {
        return Ok(Outcome::Empty);
    };
    let (canvas, size) = draw(bitmap.1)?;
    drop(bitmap);
    drop(clipboard);
    let all = Rect {
        x: 0,
        y: 0,
        width: size.0,
        height: size.1,
    };
    let packed = pack(fit(size, SIDE), picture_room(0), |smaller| {
        Ok(Canvas::scaled(canvas.context, all, smaller)?.picture()?)
    })?;
    Ok(Outcome::Picture(packed.shows(all)))
}

fn draw(bitmap: &[u8]) -> Result<(Canvas, (u32, u32)), Fault> {
    let Layout { width, height, rows } = layout(bitmap).ok_or(Fault::INVALID)?;
    let pixels = u64::from(width) * u64::from(height);
    if pixels > PIXELS {
        return Err(Fault::LARGE);
    }
    let canvas = Canvas::new(null_mut(), width, height)?;
    let (wide, high) = (width as i32, height as i32);
    let (rows, info) = (bitmap[rows..].as_ptr().cast(), bitmap.as_ptr().cast());
    let drawn = unsafe { StretchDIBits(canvas.context, 0, 0, wide, high, 0, 0, wide, high, rows, info, DIB_RGB_COLORS, SRCCOPY) };
    if drawn == 0 { Err(Fault::BUSY) } else { Ok((canvas, (width, height))) }
}

pub(super) fn write(content: &Clip, unwanted: Unwanted) -> Result<(), Fault> {
    match content {
        Clip::Text { text } => {
            let text = wide(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
            let bytes: Vec<u8> = text.iter().flat_map(|unit| unit.to_ne_bytes()).collect();
            replace(&[(CF_UNICODETEXT.into(), &[&bytes])], unwanted)
        }
        Clip::Image { path } => {
            let length = fs::metadata(path).map_err(|_| Reason::NotFound)?.len();
            if length > FILE {
                return Err(Fault::LARGE);
            }
            let bitmap = Bitmap::new(fs::read(path)?)?;
            replace(
                &[(named("PNG"), &[&bitmap.png]), (CF_DIBV5.into(), &[&bitmap.header, &bitmap.pixels])],
                unwanted,
            )
        }
    }
}

fn replace(formats: &[(u32, &[&[u8]])], unwanted: Unwanted) -> Result<(), Fault> {
    let mut blocks = Vec::new();
    for (format, parts) in formats {
        if *format == 0 {
            return Err(Fault::BUSY);
        }
        blocks.push((*format, Block::new(parts)?));
    }
    let clipboard = Clipboard::open()?;
    wanted(unwanted)?;
    if unsafe { EmptyClipboard() } == 0 {
        return Err(Fault::BUSY);
    }
    blocks.into_iter().try_for_each(|(format, block)| clipboard.set(format, block))
}

struct Bitmap {
    header: Vec<u8>,
    pixels: Vec<u8>,
    png: Vec<u8>,
}

impl Bitmap {
    fn new(file: Vec<u8>) -> Result<Self, Fault> {
        let refuse = |_| Fault::INVALID;
        let (width, height, mut pixels, is_png) = unsafe {
            let factory = factory()?;
            let stream = SHCreateMemStream(Some(&file)).ok_or(Fault::BUSY)?;
            let decoder = factory
                .CreateDecoderFromStream(&stream, null(), WICDecodeMetadataCacheOnDemand)
                .map_err(refuse)?;
            let frame = decoder.GetFrame(0).map_err(refuse)?;
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height).map_err(refuse)?;
            if u64::from(width) * u64::from(height) > PIXELS {
                return Err(Fault::LARGE);
            }
            let converter = factory.CreateFormatConverter()?;
            converter
                .Initialize(
                    &frame,
                    &GUID_WICPixelFormat32bppBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .map_err(refuse)?;
            let mut pixels = vec![0; width as usize * height as usize * 4];
            converter.CopyPixels(null(), width * 4, &mut pixels).map_err(refuse)?;
            (width, height, pixels, decoder.GetContainerFormat()? == GUID_ContainerFormatPng)
        };
        let png = if is_png {
            file
        } else {
            let scaled = Scaled { width, height, pixels };
            let png = scaled.png()?;
            pixels = scaled.pixels;
            png
        };
        let row = width as usize * 4;
        let (above, below) = pixels.split_at_mut(height as usize / 2 * row);
        for (upper, lower) in above.chunks_exact_mut(row).zip(below.chunks_exact_mut(row).rev()) {
            upper.swap_with_slice(lower);
        }
        let header = BITMAPV5HEADER {
            bV5Size: size_of::<BITMAPV5HEADER>() as u32,
            bV5Width: width as i32,
            bV5Height: height as i32,
            bV5Planes: 1,
            bV5BitCount: 32,
            bV5Compression: BI_BITFIELDS,
            bV5SizeImage: pixels.len() as u32,
            bV5RedMask: 0x00ff_0000,
            bV5GreenMask: 0xff00,
            bV5BlueMask: 0xff,
            bV5AlphaMask: 0xff00_0000,
            bV5CSType: LCS_sRGB as u32,
            bV5Intent: LCS_GM_IMAGES as u32,
            ..unsafe { std::mem::zeroed() }
        };
        let bytes = unsafe { std::slice::from_raw_parts((&raw const header).cast::<u8>(), size_of::<BITMAPV5HEADER>()) };
        Ok(Self {
            header: bytes.to_vec(),
            pixels,
            png,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::process::Command;

    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows_sys::Win32::Foundation::GENERIC_ALL;
    use windows_sys::Win32::System::StationsAndDesktops::*;

    use super::*;

    const INSIDE: &str = "ROKAN_TEST_OWN_CLIPBOARD";

    fn put(formats: &[(u32, &[u8])]) {
        let clipboard = Clipboard::open().ok().unwrap();
        assert_ne!(unsafe { EmptyClipboard() }, 0);
        for (format, bytes) in formats {
            assert!(clipboard.set(*format, Block::new(&[bytes]).ok().unwrap()).is_ok());
        }
    }

    fn own_station() {
        unsafe {
            let before = GetProcessWindowStation();
            let station = CreateWindowStationW(w!("rokan-test"), 0, GENERIC_ALL, null());
            assert!(!station.is_null() && station != before);
            assert_ne!(SetProcessWindowStation(station), 0);
            let desktop = CreateDesktopW(w!("rokan-test"), null(), null(), 0, GENERIC_ALL, null());
            assert!(!desktop.is_null());
            assert_ne!(SetThreadDesktop(desktop), 0);
        }
        let mut name = [0u16; 64];
        let mut length = 0;
        let told = unsafe {
            let size = size_of_val(&name) as u32;
            GetUserObjectInformationW(GetProcessWindowStation(), UOI_NAME, name.as_mut_ptr().cast(), size, &mut length)
        };
        assert!(told != 0 && !String::from_utf16_lossy(&name).starts_with("WinSta0"));
    }

    #[test]
    fn a_marked_clipboard_is_not_read() {
        if env::var_os(INSIDE).is_none() {
            let name = "windows::desk::clipboard::tests::a_marked_clipboard_is_not_read";
            let output = Command::new(env::current_exe().unwrap())
                .args([name, "--exact", "--nocapture"])
                .env(INSIDE, "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && said.contains("1 passed"),
                "{said}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        own_station();
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().unwrap();
        let text: Vec<u8> = wide("secret").iter().flat_map(|unit| unit.to_ne_bytes()).collect();
        let text = (u32::from(CF_UNICODETEXT), text.as_slice());
        let private = || matches!(read(), Err(Fault::Refused(refusal)) if refusal.reason == Reason::ClipboardPrivate);
        put(&[text, (named(PRIVATE), &[0])]);
        assert!(private());
        for name in ALLOWED {
            put(&[text, (named(name), &[0; 4])]);
            assert!(private(), "{name}");
            put(&[text, (named(name), &[1, 0, 0, 0])]);
            assert!(!private(), "{name}");
            put(&[text, (named(name), &[1, 0])]);
            assert!(private(), "{name}");
        }
        put(&[text]);
        assert!(matches!(read(), Ok(Outcome::Text { text, truncated: false }) if text == "secret"));
        put(&[]);
        assert!(matches!(read(), Ok(Outcome::Empty)));

        assert!(write(&Clip::Text { text: "a\nb\r\n中".into() }, &|| false).is_ok());
        assert!(matches!(read(), Ok(Outcome::Text { text, .. }) if text == "a\r\nb\r\n中"));
        assert!(write(&Clip::Text { text: "late".into() }, &|| true).is_err());
        assert!(matches!(read(), Ok(Outcome::Text { text, .. }) if text == "a\r\nb\r\n中"));
        assert!(replace(&[(CF_UNICODETEXT.into(), &[&[0, 0]]), (0, &[&[0]])], &|| false).is_err());
        assert!(matches!(read(), Ok(Outcome::Text { text, .. }) if text == "a\r\nb\r\n中"));
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("picture.png");
        let canvas = Canvas::new(null_mut(), 3, 2).unwrap();
        unsafe { SetPixel(canvas.context, 1, 0, 0x00ff_ffff) };
        fs::write(&path, canvas.picture().unwrap().png().unwrap()).unwrap();
        let path = path.to_string_lossy().into_owned();
        assert!(write(&Clip::Image { path }, &|| false).is_ok());
        assert!(matches!(read(), Ok(Outcome::Picture(picture)) if (picture.image_width, picture.image_height) == (3, 2)));
        put(&[(CF_DIB.into(), &[40, 0, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0])]);
        assert!(matches!(read(), Err(Fault::Word("invalid"))));
    }
}
