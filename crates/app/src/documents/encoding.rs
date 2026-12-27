//! Text from the bytes of a remote file and back.
//!
//! The encoding and line endings are guessed from the first segment, so that it can be shown at
//! once, and judged again from the whole. A wrong guess decodes everything anew.
//! A file whose text does not encode back to the same bytes is not `exact` and must not be saved.
//! encoding_rs has no encoder for UTF-16, and some of its others write a character as another one,
//! such as a yen sign as a backslash in Shift_JIS.
//! shortcut: one bad byte makes a whole file legacy text, as its encoding is then detected among
//! those; let the user pick UTF-8, which shows the byte as U+FFFD and opens read-only.

use std::ops::Range;

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{CoderResult, Encoding, GB18030, GBK, UTF_8, UTF_16BE, UTF_16LE};
use memchr::memchr_iter;

const BINARY: usize = 64 * 1024;
const CHUNK: usize = 8 * 1024 * 1024;
// Below this no byte is part of a longer character in any encoding offered.
const ALONE: u8 = 0x30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Endings {
    Lf,
    Crlf,
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Format {
    pub(super) encoding: &'static Encoding,
    pub(super) bom: bool,
    pub(super) endings: Endings,
    pub(super) exact: bool,
}

impl Format {
    pub(super) fn encode(&self, text: &str) -> Option<Vec<u8>> {
        let text = match self.endings {
            Endings::Crlf => &text.replace("\r\n", "\n").replace('\n', "\r\n"),
            _ => text,
        };
        let mut bytes = encode(self.encoding, text)?;
        if self.encoding != UTF_8 && !wide(self.encoding) && self.encoding.decode_without_bom_handling(&bytes).0 != *text {
            return None;
        }
        if self.bom {
            bytes.splice(..0, bom(self.encoding).iter().copied());
        }
        Some(bytes)
    }

    pub(super) fn mark(&self) -> &'static [u8] {
        if self.bom { bom(self.encoding) } else { b"" }
    }

    pub(super) fn wide(&self) -> bool {
        wide(self.encoding)
    }

    // The bytes to look for, `None` if the file cannot contain the text.
    pub(super) fn search(&self, text: &str) -> Option<Vec<u8>> {
        let plain = Format {
            bom: false,
            endings: Endings::Lf,
            ..*self
        };
        plain.encode(text).filter(|bytes| !bytes.is_empty())
    }

    // A later byte of a character can look like a character of its own.
    pub(super) fn ambiguous(&self) -> bool {
        self.encoding != UTF_8 && !self.wide() && !self.encoding.is_single_byte()
    }

    pub(super) fn ends_whole(&self, bytes: &[u8]) -> bool {
        let start = bytes.iter().rposition(|&byte| byte < ALONE).map_or(0, |at| at + 1);
        let mut decoder = self.encoding.new_decoder_without_bom_handling();
        let mut text = String::with_capacity(decoder.max_utf8_buffer_length(bytes.len()).unwrap_or_default());
        let _ = decoder.decode_to_string(&bytes[start..], &mut text, false);
        !decoder.decode_to_string(b"", &mut text, true).2
    }

    pub(super) fn floor(&self, offset: u64) -> u64 {
        if self.wide() { offset & !1 } else { offset }
    }

    pub(super) fn line_ends(&self, bytes: &[u8]) -> impl DoubleEndedIterator<Item = usize> {
        let unit = match self.encoding {
            e if e == UTF_16LE => Some(b"\n\0"),
            e if e == UTF_16BE => Some(b"\0\n"),
            _ => None,
        };
        memchr_iter(b'\n', bytes).filter_map(move |at| match unit {
            Some(unit) => bytes[at & !1..].starts_with(unit).then_some((at & !1) + 2),
            None => Some(at + 1),
        })
    }

    // Where a line starts in the bytes up to `limit`, or else a character.
    pub(super) fn first_line(&self, bytes: &[u8], limit: usize) -> usize {
        let limit = self.floor(limit as u64) as usize;
        self.line_ends(&bytes[..limit]).next().unwrap_or_else(|| match self.encoding {
            e if e == UTF_8 => bytes.iter().take(3).take_while(|&&byte| byte & 0xC0 == 0x80).count(),
            _ if self.wide() => 2 * usize::from(self.half(bytes, 0) == Some(0xDC)),
            _ if self.ambiguous() => bytes.iter().position(|&byte| byte < ALONE).map_or(0, |at| at + 1),
            _ => 0,
        })
    }

    // Where the last line after `floor` ends, or else a character.
    pub(super) fn last_line(&self, bytes: &[u8], floor: usize) -> usize {
        let line = self.line_ends(bytes).next_back().filter(|&end| end > floor);
        line.unwrap_or_else(|| match self.encoding {
            e if e == UTF_8 => bytes.iter().rposition(|&byte| byte & 0xC0 != 0x80).unwrap_or(bytes.len()),
            _ if self.wide() && self.half(bytes, bytes.len().saturating_sub(2)) == Some(0xD8) => bytes.len().saturating_sub(2),
            _ if self.ambiguous() => bytes.iter().rposition(|&byte| byte < ALONE).map_or(bytes.len(), |at| at + 1),
            _ => bytes.len(),
        })
    }

    // 0xD8 for the first unit of a pair, 0xDC for the second.
    fn half(&self, bytes: &[u8], at: usize) -> Option<u8> {
        let high = bytes.get(at + usize::from(self.encoding == UTF_16LE))?;
        Some(high & 0xFC)
    }
}

fn encode(encoding: &'static Encoding, text: &str) -> Option<Vec<u8>> {
    if encoding == UTF_16LE {
        return Some(text.encode_utf16().flat_map(u16::to_le_bytes).collect());
    }
    if encoding == UTF_16BE {
        return Some(text.encode_utf16().flat_map(u16::to_be_bytes).collect());
    }
    let (bytes, _, unmappable) = encoding.encode(text);
    (!unmappable).then(|| bytes.into_owned())
}

fn wide(encoding: &'static Encoding) -> bool {
    encoding == UTF_16LE || encoding == UTF_16BE
}

fn bom(encoding: &'static Encoding) -> &'static [u8] {
    match encoding {
        e if e == UTF_8 => b"\xEF\xBB\xBF",
        e if e == UTF_16LE => b"\xFF\xFE",
        e if e == UTF_16BE => b"\xFE\xFF",
        _ => b"",
    }
}

fn detect(bytes: &[u8], whole: bool) -> &'static Encoding {
    if let Some((encoding, _)) = Encoding::for_bom(bytes) {
        return encoding;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => return UTF_8,
        Err(error) if !whole && error.error_len().is_none() => return UTF_8,
        Err(_) => {}
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(bytes, whole);
    match detector.guess(None, Utf8Detection::Deny) {
        e if e == GBK => GB18030,
        e => e,
    }
}

struct Decoder {
    decoder: encoding_rs::Decoder,
    bom: bool,
    crlf: Option<bool>,
    held: bool,
    pairs: usize,
    feeds: usize,
    returns: usize,
    unmatched: Vec<u8>,
    exact: bool,
}

impl Decoder {
    fn new(encoding: &'static Encoding, start: &[u8], crlf: Option<bool>) -> Decoder {
        let mark = bom(encoding);
        Decoder {
            decoder: encoding.new_decoder_without_bom_handling(),
            bom: !mark.is_empty() && start.starts_with(mark),
            crlf,
            held: false,
            pairs: 0,
            feeds: 0,
            returns: 0,
            unmatched: Vec::new(),
            exact: true,
        }
    }

    fn encoding(&self) -> &'static Encoding {
        self.decoder.encoding()
    }

    fn format(&self) -> Format {
        Format {
            encoding: self.encoding(),
            bom: self.bom,
            endings: self.endings(),
            exact: self.exact,
        }
    }

    fn endings(&self) -> Endings {
        match (self.pairs, self.feeds, self.returns) {
            (pairs @ 1.., feeds, returns) if pairs == feeds && pairs == returns => Endings::Crlf,
            (_, _, 0) => Endings::Lf,
            _ => Endings::Mixed,
        }
    }

    fn decode(&mut self, mut bytes: &[u8], last: bool) -> String {
        let whole = bytes;
        let mut text = String::with_capacity(bytes.len() + 16);
        if std::mem::take(&mut self.held) {
            text.push('\r');
        }
        let start = text.len();
        loop {
            let (result, read, bad) = self.decoder.decode_to_string(bytes, &mut text, last);
            bytes = &bytes[read..];
            self.exact &= !bad;
            if result == CoderResult::InputEmpty {
                break;
            }
            text.reserve(bytes.len() + 16);
        }
        if self.exact && self.encoding() != UTF_8 && !wide(self.encoding()) {
            self.unmatched.extend_from_slice(whole);
            let again = encode(self.encoding(), &text[start..]);
            self.exact = again.as_ref().is_some_and(|again| self.unmatched.starts_with(again));
            self.unmatched.drain(..again.map_or(0, |again| again.len()).min(self.unmatched.len()));
            self.exact &= !last || self.unmatched.is_empty();
        }
        if !last && text.ends_with('\r') {
            text.pop();
            self.held = true;
        }
        self.pairs += text.matches("\r\n").count();
        self.feeds += text.matches('\n').count();
        self.returns += text.matches('\r').count();
        let crlf = self.endings() == Endings::Crlf;
        match *self.crlf.get_or_insert(crlf) {
            true => text.replace("\r\n", "\n"),
            false => text,
        }
    }
}

pub(super) struct Reading {
    chosen: Option<&'static Encoding>,
    raw: Vec<u8>,
    decoder: Option<Decoder>,
}

impl Reading {
    pub(super) fn new(chosen: Option<&'static Encoding>) -> Reading {
        Reading {
            chosen,
            raw: Vec::new(),
            decoder: None,
        }
    }

    // `None` for a binary file.
    pub(super) fn push(&mut self, bytes: Vec<u8>, whole: bool) -> Option<String> {
        let start = self.raw.len();
        if self.raw.is_empty() {
            self.raw = bytes;
        } else {
            self.raw.extend(bytes);
        }
        if self.decoder.is_none() {
            let encoding = self.chosen.unwrap_or_else(|| detect(&self.raw, whole));
            if !wide(encoding) && self.raw[..self.raw.len().min(BINARY)].contains(&0) {
                return None;
            }
            self.decoder = Some(Decoder::new(encoding, &self.raw, None));
        }
        let decoder = self.decoder.as_mut()?;
        let skip = if start == 0 && decoder.bom { bom(decoder.encoding()).len() } else { 0 };
        Some(decoder.decode(&self.raw[start + skip..], whole))
    }

    pub(super) fn format(&self) -> Option<Format> {
        self.decoder.as_ref().map(Decoder::format)
    }

    // The text comes once more if the first guess was wrong.
    pub(super) fn finish(self, whole: bool) -> (Format, Option<Vec<String>>) {
        let Reading { chosen, raw, decoder } = self;
        let mut decoder = decoder.expect("nothing was pushed");
        let sure = chosen.is_some() || decoder.bom || decoder.encoding() == UTF_8 && decoder.exact;
        let encoding = if sure { decoder.encoding() } else { detect(&raw, whole) };
        let crlf = decoder.endings() == Endings::Crlf;
        let mut again = None;
        if encoding != decoder.encoding() || decoder.crlf != Some(crlf) {
            decoder = Decoder::new(encoding, &raw, Some(crlf));
            let skip = if decoder.bom { bom(encoding).len() } else { 0 };
            again = Some(
                chunks(skip, raw.len())
                    .map(|range| {
                        let last = whole && range.end == raw.len();
                        decoder.decode(&raw[range], last)
                    })
                    .collect(),
            );
        }
        (decoder.format(), again)
    }
}

fn chunks(start: usize, end: usize) -> impl Iterator<Item = Range<usize>> {
    (start..end).step_by(CHUNK).map(move |at| at..end.min(at + CHUNK))
}

#[cfg(test)]
mod tests {
    use encoding_rs::{EUC_KR, SHIFT_JIS, WINDOWS_1252};

    use super::*;

    fn read(bytes: &[u8], at: usize, chosen: Option<&'static Encoding>) -> Option<(Format, String)> {
        let mut reading = Reading::new(chosen);
        let mut text = Vec::new();
        for (part, last) in [(&bytes[..at], at == bytes.len()), (&bytes[at..], true)] {
            if !last || !part.is_empty() || bytes.is_empty() {
                text.push(reading.push(part.to_vec(), last)?);
            }
            if last {
                break;
            }
        }
        let (format, again) = reading.finish(true);
        Some((format, again.unwrap_or(text).concat()))
    }

    fn utf16(text: &str, order: fn(u16) -> [u8; 2]) -> Vec<u8> {
        format!("\u{feff}{text}").encode_utf16().flat_map(order).collect()
    }

    #[test]
    fn text_that_was_not_edited_is_written_back_byte_for_byte() {
        use Endings::*;
        let chinese = "# 服务器配置\nserver_name 示例;\n# 静态文件缓存三十天\n";
        let japanese = "# サーバーの設定\nserver_name 例;\n# 静的ファイルのキャッシュは三十日です\n";
        let korean = "# 서버 설정\nserver_name 예제;\n# 정적 파일은 삼십 일 동안 보관합니다\n";
        let french = "# Réglages du serveur, à vérifier après l’été\nnom = déjà créé\n";
        let encoded = |encoding: &'static Encoding, text: &str| encoding.encode(text).0.into_owned();
        for (bytes, encoding, bom, endings, text) in [
            (chinese.as_bytes().to_vec(), UTF_8, false, Lf, chinese),
            (format!("\u{feff}{chinese}").into_bytes(), UTF_8, true, Lf, chinese),
            (utf16(chinese, u16::to_le_bytes), UTF_16LE, true, Lf, chinese),
            (utf16(chinese, u16::to_be_bytes), UTF_16BE, true, Lf, chinese),
            (utf16("a\r\nb\r\n", u16::to_le_bytes), UTF_16LE, true, Crlf, "a\nb\n"),
            (encoded(GBK, chinese), GB18030, false, Lf, chinese),
            (encoded(SHIFT_JIS, japanese), SHIFT_JIS, false, Lf, japanese),
            (encoded(EUC_KR, korean), EUC_KR, false, Lf, korean),
            (encoded(WINDOWS_1252, french), WINDOWS_1252, false, Lf, french),
            (b"a\r\nb\r\n".to_vec(), UTF_8, false, Crlf, "a\nb\n"),
            (b"a\r\nb\nc\r\n".to_vec(), UTF_8, false, Mixed, "a\r\nb\nc\r\n"),
            (b"a\rb\r\nc".to_vec(), UTF_8, false, Mixed, "a\rb\r\nc"),
            (b"a\nb\r\nc\r\n".to_vec(), UTF_8, false, Mixed, "a\nb\r\nc\r\n"),
            (b"".to_vec(), UTF_8, false, Lf, ""),
            (b"\xEF\xBB\xBF".to_vec(), UTF_8, true, Lf, ""),
            (b"no newline at the end".to_vec(), UTF_8, false, Lf, "no newline at the end"),
            (b"a\r\nb\r".to_vec(), UTF_8, false, Mixed, "a\r\nb\r"),
        ] {
            let format = Format {
                encoding,
                bom,
                endings,
                exact: true,
            };
            for at in 3.min(bytes.len())..=bytes.len() {
                let (found, decoded) = read(&bytes, at, None).unwrap();
                assert_eq!((found, decoded.as_str()), (format, text), "cut at {at}");
                assert_eq!(found.encode(&decoded).unwrap(), bytes, "cut at {at}");
            }
        }
    }

    #[test]
    fn a_later_part_corrects_the_guess() {
        let start = "a\n".repeat(BINARY);
        let rest = GBK.encode("# 服务器配置，静态文件缓存三十天\n").0.into_owned();
        let bytes = [start.as_bytes(), &rest].concat();
        let (format, text) = read(&bytes, start.len(), None).unwrap();
        assert_eq!((format.encoding, format.exact), (GB18030, true));
        assert!(text.ends_with("三十天\n") && text.len() > start.len());

        let bytes = b"one long line\r\nanother\r\n";
        assert_eq!(read(bytes, 5, None).unwrap().1, "one long line\nanother\n");
    }

    #[test]
    fn a_nul_near_the_start_is_binary() {
        assert!(read(b"\x7fELF\0\0", 6, None).is_none());
        assert!(read(b"\x7fELF\0\0", 6, Some(GB18030)).is_none());
        assert!(read(b"a\0", 2, Some(UTF_16LE)).is_some());
        let late = [vec![b'a'; BINARY], vec![0]].concat();
        assert!(read(&late, late.len(), None).unwrap().0.exact);
    }

    #[test]
    fn text_that_would_change_the_file_is_not_exact() {
        for (bytes, encoding) in [
            (b"a\xFFb".as_slice(), UTF_8),
            (b"a\0b", UTF_16LE),
            (b"\x80", GB18030),
            (b"a\x81", GB18030),
            (b"\x87\x90", SHIFT_JIS),
        ] {
            assert!(!read(bytes, bytes.len(), Some(encoding)).unwrap().0.exact, "{encoding:?} {bytes:?}");
        }
    }

    #[test]
    fn a_character_the_encoding_lacks_is_refused() {
        let format = |encoding| Format {
            encoding,
            bom: false,
            endings: Endings::Lf,
            exact: true,
        };
        for text in ["한", "¥", "‾"] {
            assert_eq!(format(SHIFT_JIS).encode(text), None, "{text}");
        }
        assert_eq!(format(WINDOWS_1252).encode("é").unwrap(), b"\xE9");
        assert_eq!(format(UTF_16BE).encode("é").unwrap(), b"\0\xE9");
    }

    #[test]
    fn a_cut_falls_between_lines_or_else_characters() {
        let utf16 = |text: &str, order| utf16(text, order)[2..].to_vec();
        let gbk = |text| GBK.encode(text).0.into_owned();
        for (encoding, bytes, first, last) in [
            (UTF_8, b"ab\ncd\nef".to_vec(), 3, 6),
            (UTF_8, "é中a中".as_bytes()[1..].to_vec(), 1, 5),
            (UTF_16LE, utf16("\u{a0a}上a\nb\nc", u16::to_le_bytes), 8, 12),
            (UTF_16BE, utf16("\u{a0a}上a\nb\nc", u16::to_be_bytes), 8, 12),
            (UTF_16LE, utf16("😀a😀", u16::to_le_bytes)[2..8].to_vec(), 2, 4),
            (UTF_16BE, utf16("😀a😀", u16::to_be_bytes)[2..8].to_vec(), 2, 4),
            (GB18030, gbk("中 文,文")[1..].to_vec(), 2, 5),
            (WINDOWS_1252, b"\xE9t\xE9".to_vec(), 0, 3),
        ] {
            let format = Format {
                encoding,
                bom: false,
                endings: Endings::Lf,
                exact: true,
            };
            assert_eq!(
                (format.first_line(&bytes, bytes.len()), format.last_line(&bytes, 0)),
                (first, last),
                "{encoding:?} {bytes:?}"
            );
        }
    }

    #[test]
    fn new_lines_follow_the_file() {
        let (format, text) = read(b"a\r\n", 3, None).unwrap();
        assert_eq!(format.encode(&format!("{text}b\nc\r\n")).unwrap(), b"a\r\nb\r\nc\r\n");
    }
}
