use super::FileModes;

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FileModeChange {
    pub mask: u32,
    pub bits: u32,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn file_mode_state(modes: FileModes, bit: u32) -> Option<bool> {
    (modes.mixed & bit == 0).then_some(modes.mode & bit != 0)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn file_mode_bit(mut modes: FileModes, bit: u32, on: bool) -> FileModes {
    modes.mode = if on { modes.mode | bit } else { modes.mode & !bit };
    modes.mixed &= !bit;
    modes
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn file_mode_octal(modes: FileModes) -> String {
    [6, 3, 0]
        .into_iter()
        .map(|shift| {
            if (modes.mixed >> shift) & 7 != 0 {
                '-'
            } else {
                char::from(b'0' + ((modes.mode >> shift) & 7) as u8)
            }
        })
        .collect()
}

pub(super) fn parse_file_mode(text: String) -> Option<FileModes> {
    if text.len() != 3 || !text.bytes().all(|b| matches!(b, b'0'..=b'7')) {
        return None;
    }
    Some(FileModes {
        mode: u32::from_str_radix(&text, 8).ok()?,
        mixed: 0,
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn file_mode_change(listed: FileModes, edited: FileModes) -> FileModeChange {
    let mask = ((edited.mode ^ listed.mode) & !listed.mixed | listed.mixed & !edited.mixed) & 0o777;
    FileModeChange {
        mask,
        bits: edited.mode & mask,
    }
}

#[derive(Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ModeEdit {
    pub modes: FileModes,
    pub error: Option<String>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn edit_file_mode(previous: FileModes, text: String) -> ModeEdit {
    let parsed = parse_file_mode(text);
    ModeEdit {
        modes: parsed.unwrap_or(previous),
        error: parsed.is_none().then(|| crate::i18n::t("ui-files-mode-octal-invalid")),
    }
}
