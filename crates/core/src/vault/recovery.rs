//! Recovery words encode the root itself as 256 bits of English BIP39 entropy
//! plus checksum. Require exactly 24 full words before parsing because BIP39 also
//! accepts shorter phrases. Report only counts or positions, never words.
//! Preallocate sensitive strings to avoid leaving unwiped copies on reallocation.
//! shortcut: bip39's word index and bit arrays on the stack and the caller's input text are not
//! wiped. The threat model excludes same-user processes that can read process memory. Revisit
//! wiping if that changes.

use std::fmt;

use bip39::{Error, Language, Mnemonic};
use zeroize::{Zeroize, Zeroizing};

use super::kdf::RootKey;
use super::open::VaultError;

const WORDS: usize = 24;
const LONGEST_WORD: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub enum RecoveryError {
    WordCount(usize),
    UnknownWord(usize),
    Checksum,
    OtherVault,
}

impl fmt::Display for RecoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecoveryError::WordCount(n) => write!(f, "a recovery key has {WORDS} words, this has {n}"),
            RecoveryError::UnknownWord(position) => write!(f, "recovery key word {position} is not in the word list"),
            RecoveryError::Checksum => f.write_str("recovery key checksum does not match"),
            RecoveryError::OtherVault => f.write_str("the root key belongs to another vault"),
        }
    }
}

impl std::error::Error for RecoveryError {}

pub struct RecoveryWords(Zeroizing<String>);

impl RecoveryWords {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for RecoveryWords {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryWords(..)")
    }
}

pub fn words(root: &RootKey) -> RecoveryWords {
    let mnemonic = Mnemonic::from_entropy_in(Language::English, root.as_bytes()).expect("32 bytes is valid BIP39 entropy");
    let mut out = Zeroizing::new(String::with_capacity(WORDS * (LONGEST_WORD + 1)));
    for (i, word) in mnemonic.words().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(word);
    }
    RecoveryWords(out)
}

pub fn display_word(word: &str) -> Option<&'static str> {
    let english = Language::English;
    english.find_word(word).map(|index| english.word_list()[usize::from(index)])
}

pub fn parse(text: &str) -> Result<RootKey, VaultError> {
    let count = text.split_whitespace().count();
    if count != WORDS {
        return Err(RecoveryError::WordCount(count).into());
    }
    let mut joined = Zeroizing::new(String::with_capacity(text.len()));
    for (i, word) in text.split_whitespace().enumerate() {
        if i > 0 {
            joined.push(' ');
        }
        joined.extend(word.chars().map(|c| c.to_ascii_lowercase()));
    }
    let mnemonic = Mnemonic::parse_in_normalized(Language::English, &joined).map_err(|e| match e {
        Error::BadWordCount(n) => RecoveryError::WordCount(n),
        Error::UnknownWord(i) => RecoveryError::UnknownWord(i + 1),
        _ => RecoveryError::Checksum,
    })?;
    let (mut entropy, _) = mnemonic.to_entropy_array();
    let mut root = RootKey::from_bytes([0; 32]);
    root.as_mut_bytes().copy_from_slice(&entropy[..32]);
    entropy.zeroize();
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repeated(word: &str, last: &str) -> String {
        let mut words = vec![word; WORDS - 1];
        words.push(last);
        words.join(" ")
    }

    #[test]
    fn recovery_vectors_round_trip_normalize_and_hide_words() {
        for (byte, first, last) in [(0, "abandon", "art"), (0xff, "zoo", "vote")] {
            let phrase = repeated(first, last);
            let root = RootKey::from_bytes([byte; 32]);
            assert_eq!(words(&root).as_str(), phrase, "{byte}");
            assert_eq!(parse(&phrase).unwrap().as_bytes(), &[byte; 32], "{byte}");
        }
        let text = format!("  ABANDON\tabandon\n{}   ART  ", vec!["Abandon"; 21].join("   "));
        assert_eq!(parse(&text).unwrap().as_bytes(), &[0; 32]);
        let shown = format!("{:?}", words(&RootKey::from_bytes([0; 32])));
        assert_eq!(shown, "RecoveryWords(..)");
        assert!(!shown.contains("abandon"));
    }

    fn error_cases() -> Vec<(String, RecoveryError)> {
        let words = |n| vec!["abandon"; n].join(" ");
        let mut unknown: Vec<&str> = vec!["abandon"; WORDS - 1];
        unknown.push("art");
        unknown[4] = "rokan";
        let mut twelve = vec!["abandon"; 11];
        twelve.push("about");
        vec![
            (words(23), RecoveryError::WordCount(23)),
            (words(25), RecoveryError::WordCount(25)),
            (unknown.join(" "), RecoveryError::UnknownWord(5)),
            (repeated("abandon", "zoo"), RecoveryError::Checksum),
            (twelve.join(" "), RecoveryError::WordCount(12)),
        ]
    }

    #[test]
    fn parse_errors_are_specific_without_echoing_input() {
        for (text, expected) in error_cases() {
            let error = parse(&text).unwrap_err();
            assert!(matches!(&error,VaultError::Recovery(e) if *e==expected), "{text}");
            for shown in [error.to_string(), format!("{error:?}")] {
                assert!(!shown.contains("rokan") && !shown.contains("abandon"), "{shown}");
            }
        }
    }
}
