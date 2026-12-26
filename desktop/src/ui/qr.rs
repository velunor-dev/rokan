//! Mirrors Lock/QRCode.swift. Draw the 8x module grid directly at an integral device
//! pixel pitch, including the four-module quiet zone. Cache runs for repaints.
//! The test reads a version 6-M symbol (four interleaved 27-byte data blocks).
use crate::theme::{Theme, ThemeColorName::*};
use gpui_kit::{Bounds, Window, canvas, fill, point, prelude::*, px, size};
use qrcodegen::{QrCode, QrCodeEcc, QrSegment, Version};
use std::rc::Rc;

fn encode(words: &str) -> Option<QrCode> {
    QrCode::encode_segments_advanced(
        &[QrSegment::make_bytes(words.as_bytes())],
        QrCodeEcc::Medium,
        Version::MIN,
        Version::MAX,
        None,
        false,
    )
    .ok()
}
const SCALE: i32 = 8;
pub(crate) struct Qr {
    side: i32,
    runs: Rc<[(i32, i32, i32)]>,
}
impl Qr {
    pub(crate) fn new(words: &str) -> Option<Self> {
        let qr = encode(words)?;
        let mut runs = Vec::new();
        for y in 0..qr.size() {
            let mut x = 0;
            while x < qr.size() {
                if !qr.get_module(x, y) {
                    x += 1;
                    continue;
                }
                let start = x;
                while qr.get_module(x, y) {
                    x += 1
                }
                runs.push(((4 + start) * SCALE, (4 + y) * SCALE, (x - start) * SCALE));
            }
        }
        Some(Self {
            side: (qr.size() + 8) * SCALE,
            runs: runs.into(),
        })
    }
    pub(crate) fn draw(&self, t: &Theme, w: &Window) -> impl IntoElement + use<> {
        self.draw_sized(t, w, None)
    }
    pub(crate) fn draw_sized(&self, t: &Theme, w: &Window, side: Option<f32>) -> impl IntoElement + use<> {
        let runs = self.runs.clone();
        let scale = w.scale_factor();
        let modules = (self.side / SCALE) as f32;
        let target = side.unwrap_or(t.metrics.h28 * 6.);
        let pitch = (target * scale / modules).floor().max(1.);
        let unit = pitch / scale / SCALE as f32;
        let image = self.side as f32 * unit;
        let edge = side.unwrap_or(image).max(image);
        let inset = px(((edge - image) * scale / 2.).round() / scale);
        let (mut ink, mut paper) = (t.color(TextEmphasis), t.color(PanelRaised));
        if ink.l > paper.l {
            std::mem::swap(&mut ink, &mut paper)
        }
        canvas(
            |_, _, _| (),
            move |b, _, w, _| {
                w.paint_quad(fill(b, paper));
                for &(x, y, len) in runs.iter() {
                    w.paint_quad(fill(
                        Bounds::new(
                            b.origin + point(inset + px(x as f32 * unit), inset + px(y as f32 * unit)),
                            size(px(len as f32 * unit), px(pitch / scale)),
                        ),
                        ink,
                    ))
                }
            },
        )
        .size(px(edge))
        .flex_none()
    }
}

#[test]
fn qr_encodes_words() {
    let words = ["one"; 24].join(" ");
    let qr = encode(&words).unwrap();
    assert_eq!(qr.size(), 41);
    assert_eq!(qr.error_correction_level(), QrCodeEcc::Medium);
    let mut stream = [0u8; 108];
    let mut n = 0;
    'read: for pair in 0..17 {
        for row in 0..41 {
            let y = if pair % 2 == 0 { 40 - row } else { row };
            for x in [40 - 2 * pair, 39 - 2 * pair] {
                if y == 6 || x >= 33 && y <= 8 || x <= 8 && (y <= 8 || y >= 33) || (32..=36).contains(&x) && (32..=36).contains(&y) {
                    continue;
                }
                let mask = match qr.mask().value() {
                    0 => (x + y) % 2 == 0,
                    1 => y % 2 == 0,
                    2 => x % 3 == 0,
                    3 => (x + y) % 3 == 0,
                    4 => (x / 3 + y / 2) % 2 == 0,
                    5 => x * y % 2 + x * y % 3 == 0,
                    6 => (x * y % 2 + x * y % 3) % 2 == 0,
                    _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
                };
                stream[n / 8] = (stream[n / 8] << 1) | u8::from(qr.get_module(x, y) ^ mask);
                n += 1;
                if n == stream.len() * 8 {
                    break 'read;
                }
            }
        }
    }
    let byte = |i: usize| stream[i % 27 * 4 + i / 27];
    let payload = |i: usize| byte(i) << 4 | byte(i + 1) >> 4;
    assert_eq!(byte(0) >> 4, 4);
    assert_eq!((1..=payload(0) as usize).map(payload).collect::<Vec<_>>(), words.as_bytes());
}

#[cfg(test)]
impl Qr {
    pub(crate) fn png(&self) -> Vec<u8> {
        fn chunk(png: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
            png.extend((data.len() as u32).to_be_bytes());
            png.extend(name);
            png.extend(data);
            let mut crc = !0u32;
            for &byte in name.iter().chain(data) {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xedb88320 * (crc & 1))
                }
            }
            png.extend((!crc).to_be_bytes());
        }
        let side = self.side as usize;
        let stride = 1 + side / 8;
        let mut bitmap = vec![255; stride * side];
        for scanline in bitmap.chunks_mut(stride) {
            scanline[0] = 0
        }
        for &(x, y, len) in self.runs.iter() {
            for line in y..y + SCALE {
                let start = line as usize * stride + 1 + x as usize / 8;
                bitmap[start..start + len as usize / 8].fill(0);
            }
        }
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let n = self.side.to_be_bytes();
        chunk(&mut png, b"IHDR", &[&n[..], &n, &[1, 0, 0, 0, 0]].concat());
        let len = u16::try_from(bitmap.len()).unwrap();
        let mut data = vec![0x78, 1, 1];
        data.extend(len.to_le_bytes());
        data.extend((!len).to_le_bytes());
        let (mut a, mut b) = (1u32, 0u32);
        for byte in bitmap {
            a = (a + u32::from(byte)) % 65521;
            b = (a + b) % 65521;
            data.push(byte);
        }
        data.extend(((b << 16) | a).to_be_bytes());
        chunk(&mut png, b"IDAT", &data);
        chunk(&mut png, b"IEND", &[]);
        png
    }
}
