//! Translate terminal text between UTF-8 and the configured server encoding.
//! Keep decoder state across packet boundaries. Treat unknown names like UTF-8
//! for both byte passthrough and PTY IUTF8. Use a literal question mark for
//! unrepresentable input.

use std::borrow::Cow;

use encoding_rs::{EncoderResult, Encoding, UTF_8};

pub(super) struct Decoder(Option<encoding_rs::Decoder>);

impl Decoder {
    pub(super) fn new(name: &str) -> Decoder {
        Decoder(resolve(name).map(Encoding::new_decoder_without_bom_handling))
    }

    pub(super) fn decode<'a>(&mut self, bytes: &'a [u8]) -> Cow<'a, [u8]> {
        match &mut self.0 {
            None => Cow::Borrowed(bytes),
            Some(decoder) => Cow::Owned(decode(decoder, bytes, false)),
        }
    }

    pub(super) fn finish(&mut self) -> Vec<u8> {
        match &mut self.0 {
            None => Vec::new(),
            Some(decoder) => {
                let mut done = std::mem::replace(decoder, decoder.encoding().new_decoder_without_bom_handling());
                decode(&mut done, b"", true)
            }
        }
    }
}

pub(super) fn encode<'a>(name: &str, text: &'a [u8]) -> Cow<'a, [u8]> {
    let Some(encoding) = resolve(name) else {
        return Cow::Borrowed(text);
    };
    let mut encoder = encoding.new_encoder();
    let text = String::from_utf8_lossy(text);
    let (mut rest, mut out) = (&*text, Vec::new());
    loop {
        out.reserve(encoder.max_buffer_length_from_utf8_without_replacement(rest.len()).unwrap_or(rest.len()));
        let (result, read) = encoder.encode_from_utf8_to_vec_without_replacement(rest, &mut out, true);
        rest = &rest[read..];
        match result {
            EncoderResult::InputEmpty => return Cow::Owned(out),
            EncoderResult::OutputFull => {}
            EncoderResult::Unmappable(_) => out.push(b'?'),
        }
    }
}

pub(super) fn is_utf8(name: &str) -> bool {
    resolve(name).is_none()
}

fn resolve(name: &str) -> Option<&'static Encoding> {
    Encoding::for_label(name.as_bytes()).filter(|encoding| *encoding != UTF_8)
}

fn decode(decoder: &mut encoding_rs::Decoder, mut bytes: &[u8], last: bool) -> Vec<u8> {
    let mut out = String::new();
    loop {
        out.reserve(decoder.max_utf8_buffer_length(bytes.len()).unwrap_or(bytes.len()));
        let (result, read, _) = decoder.decode_to_string(bytes, &mut out, last);
        bytes = &bytes[read..];
        if result == encoding_rs::CoderResult::InputEmpty {
            return out.into_bytes();
        }
    }
}

#[cfg(test)]
mod tests {
    use encoding_rs::Encoding;

    use super::*;
    use crate::connections::ENCODINGS;

    fn decoded(decoder: &mut Decoder, parts: &[&[u8]]) -> String {
        let mut out = Vec::new();
        for part in parts {
            out.extend_from_slice(&decoder.decode(part));
        }
        out.extend(decoder.finish());
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn listed_encodings_resolve_and_preserve_ascii() {
        let text = b"\x1b[200~ls\x1b[201~";
        for name in ENCODINGS {
            assert_eq!(Encoding::for_label(name.as_bytes()).map(Encoding::name), Some(name));
            assert_eq!(&*encode(name, text), text, "{name}");
        }
    }

    #[test]
    fn split_sequences_decode_and_finish_resets_incomplete_input() {
        let mut decoder = Decoder::new("gb18030");
        assert_eq!(decoded(&mut decoder, &[b"\xc4", b"\xe3\xba", b"\xc3"]), "你好");
        assert_eq!(decoded(&mut decoder, &[b"\x94", b"\x39\xfc\x36"]), "😀");

        assert!(decoder.decode(b"\xc4").is_empty());
        assert_eq!(decoder.finish(), "\u{fffd}".as_bytes());
        assert_eq!(&*decoder.decode(b"\xc4\xe3"), "你".as_bytes());
        assert!(decoder.finish().is_empty());
    }

    #[test]
    fn unknown_names_count_as_utf8() {
        assert!(is_utf8("UTF-8"));
        assert!(is_utf8("no-such-encoding"));
        assert!(!is_utf8("gb18030"));
    }

    #[test]
    fn unmappable_text_becomes_question_mark() {
        assert_eq!(&*encode("Big5", "😀".as_bytes()), b"\x3f");
    }
}
