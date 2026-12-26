//! Pictures of the desktop, taken in the user's session. GDI scales the screen straight into a small bitmap, which
//! was as fast as copying it whole first, and WIC makes a JPEG or a PNG of it. `take` is the preview of one monitor.
//! The rest also serves desk/shot.rs.
//!
//! The process has to be aware of the scale of each monitor, or positions and sizes are not in physical pixels.
//! Monitors keep the order the system lists them in, behind the primary one. A number no monitor has stands for the
//! primary one. When one of them does not tell its place there is no picture, since the others would get other numbers.
//!
//! The id covers the pixels, the monitor's number, the size and the list of monitors. It only has to differ between
//! pictures of one helper, so the hash may change with the compiler.
//!
//! The bitmap belongs to Canvas, which frees it after its last use. Its pixels are read once GDI has finished with
//! them, and it has 4 bytes for each: blue, green, red and one without a meaning. The list of monitors is filled during
//! the call that gets its address. The WIC calls take slices or addresses of locals.

use std::hash::{DefaultHasher, Hasher};
use std::io;
use std::ptr::{null, null_mut};

use rokan_collect::desktop::{Monitor, Rect};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::PROPBAG2;
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{GUID, PWSTR};
use windows_sys::Win32::Foundation::{LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

use super::wide;

const WIDTH: u32 = 640;
const QUALITY: f32 = 0.7;
pub(super) const MONITORS: usize = 16;

pub(super) struct Shot {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub monitors: Vec<u8>,
    pub jpeg: Vec<u8>,
}

pub(super) fn take(number: u32, known: &str) -> io::Result<Option<Shot>> {
    let monitors = monitors().ok_or_else(|| io::Error::other("a monitor did not answer"))?;
    let monitor = monitors
        .get(number as usize)
        .or(monitors.first())
        .ok_or_else(|| io::Error::other("no monitor"))?;
    let scaled = Scaled::new(Screen::open()?.0, monitor)?;
    let list = serde_json::to_vec(&monitors)?;
    let id = scaled.id(monitor.number, &list);
    if id == known {
        return Ok(None);
    }
    Ok(Some(Shot {
        id,
        width: scaled.width,
        height: scaled.height,
        jpeg: scaled.jpeg(QUALITY)?,
        monitors: list,
    }))
}

pub(super) struct Screen(pub HDC);

impl Screen {
    pub(super) fn open() -> io::Result<Self> {
        let screen = unsafe { GetDC(null_mut()) };
        if screen.is_null() {
            return Err(io::Error::other("no screen"));
        }
        Ok(Self(screen))
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        unsafe { ReleaseDC(null_mut(), self.0) };
    }
}

pub(super) fn monitors() -> Option<Vec<Monitor>> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    if unsafe { EnumDisplayMonitors(null_mut(), null(), Some(add), (&raw mut handles) as LPARAM) } == 0 {
        return None;
    }
    let mut monitors = handles.into_iter().map(monitor).collect::<Option<Vec<Monitor>>>()?;
    monitors.sort_by_key(|monitor| !monitor.primary);
    monitors.truncate(MONITORS);
    for (number, monitor) in (0..).zip(&mut monitors) {
        monitor.number = number;
    }
    Some(monitors)
}

unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> i32 {
    unsafe { (*(list as *mut Vec<HMONITOR>)).push(monitor) };
    1
}

fn monitor(handle: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    let (mut dpi, mut vertical) = (0, 0);
    let known = unsafe { GetMonitorInfoW(handle, &mut info) != 0 && GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical) == 0 };
    let area = info.rcMonitor;
    known.then(|| Monitor {
        number: 0,
        x: area.left,
        y: area.top,
        width: (area.right - area.left) as u32,
        height: (area.bottom - area.top) as u32,
        scale: dpi * 100 / 96,
        primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

pub(super) struct Canvas {
    pub context: HDC,
    width: u32,
    height: u32,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    pub bits: *mut u8,
}

impl Canvas {
    pub(super) fn new(like: HDC, width: u32, height: u32) -> io::Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..unsafe { std::mem::zeroed() }
            },
            ..unsafe { std::mem::zeroed() }
        };
        let mut bits = null_mut();
        unsafe {
            let context = CreateCompatibleDC(like);
            let bitmap = CreateDIBSection(like, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let before = if bitmap.is_null() { null_mut() } else { SelectObject(context, bitmap) };
            if before.is_null() {
                DeleteObject(bitmap);
                DeleteDC(context);
                return Err(io::Error::other("no bitmap"));
            }
            Ok(Self {
                context,
                width,
                height,
                bitmap,
                before,
                bits: bits.cast(),
            })
        }
    }

    pub(super) fn scaled(source: HDC, area: Rect, (width, height): (u32, u32)) -> io::Result<Self> {
        let canvas = Self::new(source, width, height)?;
        unsafe {
            SetStretchBltMode(canvas.context, HALFTONE);
            SetBrushOrgEx(canvas.context, 0, 0, null_mut());
            let drawn = StretchBlt(
                canvas.context,
                0,
                0,
                width as i32,
                height as i32,
                source,
                area.x,
                area.y,
                area.width as i32,
                area.height as i32,
                SRCCOPY,
            );
            if drawn == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(canvas)
    }

    pub(super) fn picture(&self) -> io::Result<Scaled> {
        if unsafe { GdiFlush() } == 0 {
            return Err(io::Error::other("the picture was not drawn"));
        }
        let length = self.width as usize * self.height as usize * 4;
        Ok(Scaled {
            width: self.width,
            height: self.height,
            pixels: unsafe { std::slice::from_raw_parts(self.bits, length) }.to_vec(),
        })
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.context, self.before);
            DeleteObject(self.bitmap);
            DeleteDC(self.context);
        }
    }
}

pub(super) struct Scaled {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Scaled {
    fn new(source: HDC, area: &Monitor) -> io::Result<Self> {
        let (from_width, from_height) = (area.width, area.height);
        let width = WIDTH.min(from_width);
        let height = ((from_height * width + from_width / 2) / from_width).max(1);
        let area = Rect {
            x: area.x,
            y: area.y,
            width: from_width,
            height: from_height,
        };
        Canvas::scaled(source, area, (width, height))?.picture()
    }

    fn id(&self, number: u32, monitors: &[u8]) -> String {
        let mut hash = DefaultHasher::new();
        for number in [number, self.width, self.height] {
            hash.write_u32(number);
        }
        hash.write(monitors);
        hash.write(&self.pixels);
        format!("{:016x}", hash.finish())
    }

    pub(super) fn jpeg(&self, quality: f32) -> windows::core::Result<Vec<u8>> {
        self.encode(&GUID_ContainerFormatJpeg, Some(quality))
    }

    pub(super) fn png(&self) -> windows::core::Result<Vec<u8>> {
        self.encode(&GUID_ContainerFormatPng, None)
    }

    fn encode(&self, container: &GUID, quality: Option<f32>) -> windows::core::Result<Vec<u8>> {
        let (width, height) = (self.width, self.height);
        unsafe {
            let factory = factory()?;
            let stream = SHCreateMemStream(None).ok_or_else(windows::core::Error::from_thread)?;
            let encoder = factory.CreateEncoder(container, null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let (mut frame, mut options) = (None, None);
            encoder.CreateNewFrame(&mut frame, &mut options)?;
            let (Some(frame), Some(options)) = (frame, options) else {
                return Err(windows::core::Error::empty());
            };
            if let Some(quality) = quality {
                let mut name = wide("ImageQuality");
                let option = PROPBAG2 {
                    pstrName: PWSTR(name.as_mut_ptr()),
                    ..Default::default()
                };
                options.Write(1, &option, &VARIANT::from(quality))?;
            }
            frame.Initialize(&options)?;
            frame.SetSize(width, height)?;
            let mut format = GUID_WICPixelFormat24bppBGR;
            frame.SetPixelFormat(&mut format)?;
            let bitmap = factory.CreateBitmapFromMemory(width, height, &GUID_WICPixelFormat32bppBGR, width * 4, &self.pixels)?;
            frame.WriteSource(&bitmap, null())?;
            frame.Commit()?;
            encoder.Commit()?;
            let mut state = STATSTG::default();
            stream.Stat(&mut state, STATFLAG_NONAME)?;
            let mut file = vec![0; state.cbSize as usize];
            stream.Seek(0, STREAM_SEEK_SET, None)?;
            let mut read = 0;
            stream.Read(file.as_mut_ptr().cast(), file.len() as u32, Some(&mut read)).ok()?;
            file.truncate(read as usize);
            Ok(file)
        }
    }
}

pub(super) fn factory() -> windows::core::Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

#[cfg(test)]
#[test]
fn a_picture_scales_and_changes_its_id() {
    let area = |width, height| Monitor {
        number: 0,
        x: 0,
        y: 0,
        width,
        height,
        scale: 100,
        primary: true,
    };
    for (from, to) in [((2560, 1440), (640, 360)), ((1080, 1920), (640, 1138)), ((500, 400), (500, 400))] {
        let source = Canvas::new(null_mut(), from.0, from.1).unwrap();
        let shoot = || Scaled::new(source.context, &area(from.0, from.1)).unwrap();
        let before = shoot();
        assert_eq!((before.width, before.height), to);
        assert_eq!(shoot().id(0, b"[]"), before.id(0, b"[]"));
        assert_ne!(before.id(1, b"[]"), before.id(0, b"[]"));
        assert_ne!(before.id(0, b"[1]"), before.id(0, b"[]"));
        unsafe { SetPixel(source.context, 100, 100, 0xff_ffff) };
        assert_ne!(shoot().id(0, b"[]"), before.id(0, b"[]"));
    }
}
