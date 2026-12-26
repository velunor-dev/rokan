//! One matching rule for every list filter and search: a query matches when its folded text occurs in the folded
//! haystack. Folding decomposes canonically (NFD), drops combining marks, lowercases, expands "ß" (and "ẞ") to "ss"
//! and treats the final sigma "ς" as "σ", so "cafe" finds "Café", "STRASSE" finds "Straße", "ΟΣ" finds "ος",
//! "İ" folds to "i" while the dotless "ı" stays apart, "ё" finds "е", a kana voicing mark is ignored, and a Hangul
//! syllable becomes its jamo (so a partly typed syllable finds the syllables it starts). Width and compatibility forms
//! (fullwidth letters, ligatures) are not folded. No locale rules apply.
//! A filter pass folds its query once into a TextQuery and folds each row once into a per-thread buffer, then
//! compares with str::contains, so the work is linear in the row. The buffer keeps its capacity between rows up to
//! 64 KiB and is released after a longer row, so one huge row does not stay resident on the thread. Text that is
//! matched repeatedly (the host index) is folded once with fold.
//! An empty query matches everything; a query that folds to nothing (only combining marks) matches nothing, and so
//! does a host or recent-path token that folds to nothing.

use std::cell::RefCell;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub struct TextQuery {
    folded: String,
    blank: bool,
}

impl TextQuery {
    pub fn new(query: &str) -> Self {
        Self {
            folded: fold(query),
            blank: query.is_empty(),
        }
    }

    pub fn matches(&self, haystack: &str) -> bool {
        if self.folded.is_empty() {
            return self.blank;
        }
        ROW.with_borrow_mut(|row| {
            fold_into(haystack, row);
            let found = row.contains(&self.folded);
            if row.capacity() > ROW_LIMIT {
                *row = String::new();
            }
            found
        })
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn text_matches(haystack: &str, query: &str) -> bool {
    TextQuery::new(query).matches(haystack)
}

pub(crate) fn fold(text: &str) -> String {
    let mut folded = String::new();
    fold_into(text, &mut folded);
    folded
}

fn fold_into(text: &str, out: &mut String) {
    out.clear();
    if text.is_ascii() {
        out.push_str(text);
        out.make_ascii_lowercase();
    } else {
        for c in text.nfd().filter(|&c| !is_combining_mark(c)).flat_map(char::to_lowercase) {
            match c {
                'ß' => out.push_str("ss"),
                'ς' => out.push('σ'),
                c => out.push(c),
            }
        }
    }
    #[cfg(test)]
    tests::FOLDED.set(tests::FOLDED.get() + text.chars().count());
}

const ROW_LIMIT: usize = 64 * 1024;

thread_local!(static ROW: RefCell<String> = const { RefCell::new(String::new()) });

#[cfg(test)]
mod tests {
    use super::*;

    thread_local!(pub(super) static FOLDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

    #[test]
    fn folds_case_and_diacritics_only() {
        for (haystack, query, expected) in [
            ("anything", "", true),
            ("", "a", false),
            ("", "\u{301}", false),
            ("server", "\u{301}", false),
            ("server", " \u{301}", false),
            ("Hello World", "o w", true),
            ("Hello World", "WORLD", true),
            ("Hello", "help", false),
            ("ab", "abc", false),
            ("Café", "cafe", true),
            ("cafe", "CAFÉ", true),
            ("cafe\u{301}", "café", true),
            ("Crème brûlée", "creme brulee", true),
            ("İstanbul", "istanbul", true),
            ("ıstanbul", "istanbul", false),
            ("Ёлка", "елка", true),
            ("ガイド", "カイド", true),
            ("한국어", "한국", true),
            ("한국어", "국어", true),
            ("服务器列表", "服务器", true),
            ("服务器", "服务端", false),
            ("ＡＢＣ", "abc", false),
            ("ﬁle", "file", false),
            ("Straße", "STRASSE", true),
            ("STRASSE", "straße", true),
            ("GROẞ", "gross", true),
            ("ΟΣ", "ος", true),
            ("λόγος", "ΛΟΓΟΣ", true),
            ("ΛΟΓΟΣ", "λογος", true),
        ] {
            assert_eq!(text_matches(haystack, query), expected, "{haystack:?} / {query:?}");
            if query.is_empty() || !fold(query).is_empty() {
                assert_eq!(fold(haystack).contains(&fold(query)), expected, "{haystack:?} / {query:?}");
            }
        }
    }

    #[test]
    fn folding_work_is_linear_in_the_haystack() {
        let haystack = "é".repeat(8000);
        let query = format!("{}x", "e".repeat(4000));
        FOLDED.set(0);
        assert!(!text_matches(&haystack, &query));
        assert!(FOLDED.get() <= 8000 + 4001, "{} characters folded", FOLDED.get());
        let prepared = TextQuery::new(&query);
        FOLDED.set(0);
        assert!((0..3).all(|_| !prepared.matches(&haystack)));
        assert_eq!(FOLDED.get(), 3 * 8000);
    }

    #[test]
    fn the_row_buffer_is_kept_for_ordinary_rows_and_released_after_a_huge_one() {
        assert!(!text_matches("short row", "x"));
        let kept = ROW.with_borrow(String::capacity);
        assert!(kept > 0);
        assert!(!text_matches(&"a".repeat(ROW_LIMIT + 1), "x"));
        assert_eq!(ROW.with_borrow(String::capacity), 0);
        assert!(!text_matches("short row", "x"));
        assert!(ROW.with_borrow(String::capacity) > 0);
    }
}
