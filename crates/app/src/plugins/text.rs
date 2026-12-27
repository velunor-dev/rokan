//! Everything a server or a package says goes through here before it is shown: it is data, never markup, escape
//! sequences or a Fluent pattern. Cleaning is for display only: a cleaned string is never sent back as an
//! identifier.
//! `prompts::sanitize` drops control and bidirectional characters. `invisible` adds what else a reader cannot see: the
//! code points Unicode calls default-ignorable (zero-width characters, soft hyphens, variation selectors, tags),
//! which can hide text or make two names look alike. The cost is that emoji and scripts joined with U+200D show their
//! parts.
//! `visible` is for reading a file before agreeing to it, so it drops nothing and marks every such character instead,
//! a carriage return included: JavaScript ends a line there, a viewer may not.

use rokan_core::ssh::hidden;
use rokan_plugin_core::manifest::Text;

use crate::prompts::sanitize;

const LINE: usize = 256;
const PARAGRAPH: usize = 2000;

fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200d}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}'
    )
}

fn newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace(['\r', '\u{2028}', '\u{2029}'], "\n")
}

fn clean(text: &str, limit: usize) -> String {
    sanitize(&text.replace(invisible, ""), true, limit)
}

pub(crate) fn line(text: &str) -> String {
    clean(&newlines(text).replace(['\n', '\t'], " "), LINE)
}

pub(crate) fn paragraph(text: &str) -> String {
    clean(&newlines(text), PARAGRAPH)
}

pub(crate) fn output(text: &str) -> String {
    clean(&newlines(text), usize::MAX)
}

pub(crate) fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if !matches!(c, '\n' | '\t') && (c.is_control() || hidden(c) || invisible(c)) {
            out.push_str(&format!("⟨U+{:04X}⟩", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn visible_bytes(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len());
    for chunk in data.utf8_chunks() {
        out.push_str(&visible(chunk.valid()));
        for byte in chunk.invalid() {
            out.push_str(&format!("⟨0x{byte:02X}⟩"));
        }
    }
    out
}

fn pick<'a>(text: &'a Text, lang: &str) -> &'a str {
    text.get(lang).or_else(|| text.get("en")).map_or("", String::as_str)
}

pub(crate) fn local(text: &Text, lang: &str) -> String {
    line(pick(text, lang))
}

pub(crate) fn long(text: &Text, lang: &str) -> String {
    paragraph(pick(text, lang))
}

pub(crate) fn name(m: &rokan_plugin_core::manifest::Manifest, lang: &str) -> String {
    let title = local(&m.name, lang);
    if title.trim().is_empty() { line(&m.id) } else { title }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_text_is_cleaned() {
        for (text, one, many, out, seen) in [
            ("\u{1b}[31mred\u{1b}[0m", "[31mred[0m", "[31mred[0m", "[31mred[0m", "⟨U+001B⟩[31mred⟨U+001B⟩[0m"),
            ("a\u{202e}b\u{2066}c", "abc", "abc", "abc", "a⟨U+202E⟩b⟨U+2066⟩c"),
            (
                "a\u{200b}b\u{feff}c\u{ad}d\u{2060}e",
                "abcde",
                "abcde",
                "abcde",
                "a⟨U+200B⟩b⟨U+FEFF⟩c⟨U+00AD⟩d⟨U+2060⟩e",
            ),
            ("a\u{fe0f}b\u{e0041}c\u{3164}", "abc", "abc", "abc", "a⟨U+FE0F⟩b⟨U+E0041⟩c⟨U+3164⟩"),
            ("a\0b\u{7f}\u{85}", "ab", "ab", "ab", "a⟨U+0000⟩b⟨U+007F⟩⟨U+0085⟩"),
            ("a\r\nb\tc\rd", "a b c d", "a\nb\tc\nd", "a\nb\tc\nd", "a⟨U+000D⟩\nb\tc⟨U+000D⟩d"),
            ("a\u{2028}b\u{2029}c", "a b c", "a\nb\nc", "a\nb\nc", "a⟨U+2028⟩b⟨U+2029⟩c"),
            (
                "<b>{ $x }</b> 数据库 é",
                "<b>{ $x }</b> 数据库 é",
                "<b>{ $x }</b> 数据库 é",
                "<b>{ $x }</b> 数据库 é",
                "<b>{ $x }</b> 数据库 é",
            ),
        ] {
            assert_eq!(line(text), one, "{text:?}");
            assert_eq!(paragraph(text), many, "{text:?}");
            assert_eq!(output(text), out, "{text:?}");
            assert_eq!(visible(text), seen, "{text:?}");
        }
        let long = "\u{200b}数".repeat(5000);
        assert_eq!([line(&long), paragraph(&long), output(&long)].map(|s| s.chars().count()), [256, 2000, 5000]);
        assert_eq!(visible(&long).matches('数').count(), 5000);
    }

    #[test]
    fn manifest_texts_fall_back_to_english() {
        let text = Text::from([("en".into(), "Da\u{202e}ta".into()), ("zh-Hans".into(), "数据".into())]);
        assert_eq!(["zh-Hans", "en", "ja", "zh"].map(|lang| local(&text, lang)), ["数据", "Data", "Data", "Data"]);
    }
}
