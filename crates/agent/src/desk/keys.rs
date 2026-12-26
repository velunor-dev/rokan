//! Shortcuts as `ctrl+shift+s`, and positions as the mouse takes them. The mouse counts 65536 for the whole width, and
//! Windows rounds down on the way back, so `absolute` rounds up. The keys that came with larger keyboards are sent in
//! another way (`is_extended`).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Key {
    Code(u16),
    Character(char),
}

pub(crate) const CTRL: u16 = 0x11;
pub(crate) const SHIFT: u16 = 0x10;
pub(crate) const ALT: u16 = 0x12;
pub(crate) const WIN: u16 = 0x5b;
pub(crate) const ENTER: u16 = 0x0d;
pub(crate) const ESCAPE: u16 = 0x1b;
pub(crate) const DELETE: u16 = 0x2e;
pub(crate) const END: u16 = 0x23;

const HELD: [(&str, u16); 4] = [("ctrl", CTRL), ("shift", SHIFT), ("alt", ALT), ("win", WIN)];
const NAMED: [(&str, u16); 16] = [
    ("enter", ENTER),
    ("esc", ESCAPE),
    ("tab", 0x09),
    ("space", 0x20),
    ("backspace", 0x08),
    ("delete", DELETE),
    ("insert", 0x2d),
    ("home", 0x24),
    ("end", END),
    ("pageup", 0x21),
    ("pagedown", 0x22),
    ("left", 0x25),
    ("up", 0x26),
    ("right", 0x27),
    ("down", 0x28),
    ("printscreen", 0x2c),
];

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Shortcut {
    pub held: Vec<u16>,
    pub key: Key,
}

pub(crate) fn shortcut(text: &str) -> Option<Shortcut> {
    let text = text.trim().to_lowercase();
    let (held, key) = match text.strip_suffix('+') {
        Some(before) => (before.strip_suffix('+').or(before.is_empty().then_some(""))?, "+"),
        None => match text.rsplit_once('+') {
            Some(("", _)) => return None,
            split => split.unwrap_or(("", &text)),
        },
    };
    let mut keys = Vec::new();
    for name in held.split('+').filter(|_| !held.is_empty()) {
        let code = HELD.iter().find(|(known, _)| *known == name.trim())?.1;
        if keys.contains(&code) {
            return None;
        }
        keys.push(code);
    }
    Some(Shortcut {
        held: keys,
        key: key_named(key.trim())?,
    })
}

fn key_named(name: &str) -> Option<Key> {
    if let Some((_, code)) = NAMED.iter().find(|(known, _)| *known == name) {
        return Some(Key::Code(*code));
    }
    let mut characters = name.chars();
    match (characters.next()?, characters.next()) {
        (one, None) if one.is_ascii_alphanumeric() => Some(Key::Code(one.to_ascii_uppercase() as u16)),
        (one, None) if !one.is_control() => Some(Key::Character(one)),
        ('f', Some(_)) => {
            let number = name[1..].parse::<u16>().ok().filter(|number| (1..=24).contains(number))?;
            (!name.starts_with("f0")).then_some(Key::Code(0x6f + number))
        }
        _ => None,
    }
}

pub(crate) fn is_extended(code: u16) -> bool {
    matches!(code, 0x21..=0x28 | 0x2c..=0x2e | WIN)
}

pub(crate) fn absolute(at: i32, start: i32, length: i32) -> i32 {
    let length = i64::from(length.max(1));
    let scaled = (i64::from(at) - i64::from(start)) * 65_536;
    ((scaled + length - 1).div_euclid(length)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_parse() {
        let code = |held: &[u16], code| {
            Some(Shortcut {
                held: held.to_vec(),
                key: Key::Code(code),
            })
        };
        let character = |held: &[u16], character| {
            Some(Shortcut {
                held: held.to_vec(),
                key: Key::Character(character),
            })
        };
        for (text, expected) in [
            ("ctrl+shift+s", code(&[CTRL, SHIFT], 0x53)),
            ("Alt+F4", code(&[ALT], 0x73)),
            ("win+r", code(&[WIN], 0x52)),
            ("enter", code(&[], ENTER)),
            ("f24", code(&[], 0x87)),
            ("7", code(&[], 0x37)),
            ("f", code(&[], 0x46)),
            (" ctrl + pagedown ", code(&[CTRL], 0x22)),
            ("ctrl+/", character(&[CTRL], '/')),
            ("ctrl++", character(&[CTRL], '+')),
            ("+", character(&[], '+')),
            ("é", character(&[], 'é')),
        ] {
            assert_eq!(shortcut(text), expected, "{text}");
        }
        for text in [
            "",
            "ctrl",
            "ctrl+",
            "ctrl+ctrl+a",
            "a+b",
            "f0",
            "f25",
            "f01",
            "hello",
            "ctrl+shift",
            "+a",
            "meta+a",
        ] {
            assert_eq!(shortcut(text), None, "{text}");
        }
        assert!(is_extended(0x25) && is_extended(DELETE) && !is_extended(ENTER) && !is_extended(0x53));
    }

    #[test]
    fn every_pixel_is_reachable() {
        for length in (1080..=7680).step_by(97).chain([1080, 1920, 2560, 4480, 7680]) {
            for start in [0, -1920, -7680] {
                for at in start..start + length {
                    let sent = absolute(at, start, length);
                    assert!((0..=65_535).contains(&sent));
                    assert_eq!(i64::from(start) + i64::from(sent) * i64::from(length) / 65_536, i64::from(at));
                }
            }
        }
    }
}
