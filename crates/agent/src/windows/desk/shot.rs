//! Pictures for AI: a monitor, a region or one window. A window is drawn by its program, so others may cover it.
//!
//! A picture that is too large for a reply becomes a JPEG and then smaller ones. The numbers of the elements are drawn
//! into the picture once it has its size, so that they can be read.

use base64::prelude::{BASE64_STANDARD, Engine as _};
use rokan_collect::desktop::{Area, Monitor, Picture, Reason, Rect, Row};
use windows_sys::Win32::Foundation::{COLORREF, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::PW_RENDERFULLCONTENT;

use super::Fault;
use super::windows::Top;
use crate::desk::geometry::{fit, in_picture, overlap, picture_room};
use crate::desk::rows::is_control;
use crate::windows::picture::{Canvas, Scaled, Screen};
use crate::windows::wide;

const QUALITY: f32 = 0.8;
const SMALLER: usize = 3;
const MARK: COLORREF = 0x00a0_00d0;
const ON_MARK: COLORREF = 0x00ff_ffff;

pub(super) fn place(area: &Area, monitors: &[Monitor]) -> Option<Rect> {
    let of = |monitor: &Monitor| Rect {
        x: monitor.x,
        y: monitor.y,
        width: monitor.width,
        height: monitor.height,
    };
    match area {
        Area::Monitor { number } => monitors.get(*number as usize).map(of),
        Area::Region { place } => overlap(*place, whole(monitors.iter().map(of))?),
        Area::Window { .. } => None,
    }
}

fn whole(places: impl Iterator<Item = Rect>) -> Option<Rect> {
    places.reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        let right = (a.x + a.width as i32).max(b.x + b.width as i32);
        let bottom = (a.y + a.height as i32).max(b.y + b.height as i32);
        Rect {
            x,
            y,
            width: (right - x) as u32,
            height: (bottom - y) as u32,
        }
    })
}

pub(super) fn screen(place: Rect, side: u32) -> Result<Picture, Fault> {
    let size = fit((place.width, place.height), side);
    let first = Canvas::scaled(Screen::open()?.0, place, size)?;
    let all = Rect {
        x: 0,
        y: 0,
        width: size.0,
        height: size.1,
    };
    let packed = pack(size, picture_room(0), |smaller| {
        Ok(if smaller == size {
            first.picture()?
        } else {
            Canvas::scaled(first.context, all, smaller)?.picture()?
        })
    })?;
    Ok(packed.shows(place))
}

pub(super) fn window(top: &Top, side: u32, rows: &[Row], length: usize) -> Result<Picture, Fault> {
    if top.minimized() {
        return Err(Reason::WindowMinimized.into());
    }
    if top.hung() {
        return Err(Reason::NotResponding.into());
    }
    let (place, whole) = (top.place(), top.whole());
    let part = Rect {
        x: place.x - whole.x,
        y: place.y - whole.y,
        ..place
    };
    if place.width == 0 || place.height == 0 {
        return Err(Reason::WindowGone.into());
    }
    let canvas = Canvas::new(Screen::open()?.0, whole.width, whole.height)?;
    if unsafe { PrintWindow(top.handle, canvas.context, PW_RENDERFULLCONTENT) } == 0 {
        return Err(if top.admin() { Fault::admin(top) } else { Fault::BUSY });
    }
    let size = fit((place.width, place.height), side);
    let packed = pack(size, picture_room(length), |size| {
        let scaled = Canvas::scaled(canvas.context, part, size)?;
        for row in rows.iter().filter(|row| is_control(&row.role)) {
            mark(&scaled, row, in_picture(place, size, row.place));
        }
        Ok(scaled.picture()?)
    })?;
    Ok(packed.shows(place))
}

fn mark(canvas: &Canvas, row: &Row, spot: Rect) {
    let area = RECT {
        left: spot.x,
        top: spot.y,
        right: spot.x + spot.width as i32,
        bottom: spot.y + spot.height as i32,
    };
    let number = wide(row.id.rsplit('.').next().unwrap_or_default());
    unsafe {
        let brush = CreateSolidBrush(MARK);
        FrameRect(canvas.context, &area, brush);
        DeleteObject(brush);
        SelectObject(canvas.context, GetStockObject(DEFAULT_GUI_FONT));
        SetBkColor(canvas.context, MARK);
        SetTextColor(canvas.context, ON_MARK);
        TextOutW(canvas.context, spot.x, spot.y, number.as_ptr(), number.len() as i32 - 1);
    }
}

pub(super) struct Packed {
    width: u32,
    height: u32,
    mime: &'static str,
    pub file: Vec<u8>,
}

impl Packed {
    pub(super) fn shows(self, place: Rect) -> Picture {
        Picture {
            place,
            image_width: self.width,
            image_height: self.height,
            mime: self.mime.into(),
            data: BASE64_STANDARD.encode(self.file),
            elements: None,
        }
    }
}

pub(super) fn pack(mut size: (u32, u32), room: usize, mut draw: impl FnMut((u32, u32)) -> Result<Scaled, Fault>) -> Result<Packed, Fault> {
    let first = draw(size)?;
    let packed = |picture: &Scaled, mime, file| Packed {
        width: picture.width,
        height: picture.height,
        mime,
        file,
    };
    let png = first.png()?;
    if png.len() <= room {
        return Ok(packed(&first, "image/png", png));
    }
    let mut picture = first;
    for attempt in 0..=SMALLER {
        if attempt > 0 {
            size = ((size.0 * 3 / 4).max(1), (size.1 * 3 / 4).max(1));
            picture = draw(size)?;
        }
        let jpeg = picture.jpeg(QUALITY)?;
        if jpeg.len() <= room {
            return Ok(packed(&picture, "image/jpeg", jpeg));
        }
    }
    Err(Fault::LARGE)
}

#[cfg(test)]
mod tests {
    use std::ptr::null_mut;

    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    use super::*;

    #[test]
    fn a_large_picture_becomes_a_smaller_jpeg() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let (width, height) = (7680, 4320);
        let noise = Canvas::new(null_mut(), width, height).unwrap();
        let mut seed = 1u32;
        for pixel in unsafe { std::slice::from_raw_parts_mut(noise.bits.cast::<u32>(), (width * height) as usize) } {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *pixel = seed;
        }
        let all = Rect { x: 0, y: 0, width, height };
        let draw = |size| Ok(Canvas::scaled(noise.context, all, size)?.picture()?);
        let size = fit((width, height), 2576);
        let room = picture_room(0);
        let packed = pack(size, room, draw).ok().unwrap();
        assert_eq!(packed.mime, "image/jpeg");
        assert!(packed.file.len() <= room && packed.file.starts_with(&[0xff, 0xd8]));
        assert!(packed.width <= size.0 && packed.width > 1000, "{}", packed.width);
        let packed = pack((64, 36), room, draw).ok().unwrap();
        assert_eq!((packed.mime, packed.width, packed.height), ("image/png", 64, 36));
        assert!(matches!(pack(size, 1000, draw), Err(Fault::Word("large"))));
    }

    #[test]
    fn areas_are_on_the_desktop() {
        let monitor = |number: u32, x: i32| Monitor {
            number,
            x,
            y: 0,
            width: 1920,
            height: 1080,
            scale: 100,
            primary: number == 0,
        };
        let monitors = [monitor(0, 0), monitor(1, -1920)];
        let place = |area| super::place(&area, &monitors);
        let region = |x, width| Area::Region {
            place: Rect { x, y: 10, width, height: 5 },
        };
        assert_eq!(place(Area::Monitor { number: 1 }).unwrap().x, -1920);
        assert_eq!(place(Area::Monitor { number: 2 }), None);
        assert_eq!(place(region(-2000, 100)).unwrap().width, 20);
        assert_eq!(place(region(1920, 100)), None);
    }
}
