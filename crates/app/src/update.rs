//! The one rule for the update button in the top bar. Each client keeps its own updater and feeds the stage and the last
//! newer version it knows of; no version means nothing newer, so there is no button. A dismissal hides one version for
//! `HIDDEN` seconds. A dismissal dated in the future means the clock was set back and counts as expired, or the button
//! could stay away for as long as the clock was wrong.
//! The button is asked for when a client draws its top bar, which also happens when the window becomes active, so a
//! dismissal that expires shows then at the latest.
//! `title` is what the button shows, `label` its accessible name and `value` its progress. The name does not follow the
//! progress, and once a click installs and restarts, the name and the help say so.
use crate::i18n::{Arg, t, tf};
use serde::{Deserialize, Serialize};

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn update_interval() -> u64 {
    6 * 60 * 60
}

pub fn update_reason(configured: bool, installed: bool) -> &'static str {
    if configured && !installed {
        "ui-update-install-required"
    } else {
        "ui-update-off"
    }
}

const HIDDEN: i64 = 3 * 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum UpdateStage {
    Available,
    Checking,
    Downloading { percent: Option<u32> },
    Ready,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HiddenUpdate {
    pub version: String,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct UpdateButton {
    pub version: String,
    pub title: String,
    pub label: String,
    pub value: String,
    pub help: String,
    pub busy: bool,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn update_button(stage: UpdateStage, version: Option<String>, hidden: Option<HiddenUpdate>) -> Option<UpdateButton> {
    button(stage, version?, hidden, now())
}

pub(crate) fn now() -> i64 {
    (crate::monitor::now() / 1000) as i64
}

fn button(stage: UpdateStage, version: String, hidden: Option<HiddenUpdate>, now: i64) -> Option<UpdateButton> {
    if hidden.is_some_and(|hidden| hidden.version == version && (0..HIDDEN).contains(&(now - hidden.at))) {
        return None;
    }
    let help = match stage {
        UpdateStage::Available => "ui-update-to",
        UpdateStage::Checking => "ui-update-checking",
        UpdateStage::Downloading { .. } => "ui-update-downloading",
        UpdateStage::Ready => "ui-update-install",
        UpdateStage::Failed => "ui-update-failed",
    };
    let value = match stage {
        UpdateStage::Downloading { percent: Some(percent) } => format!("{percent}%"),
        _ => String::new(),
    };
    Some(UpdateButton {
        title: if value.is_empty() { t("ui-update-button") } else { value.clone() },
        label: t(if stage == UpdateStage::Ready {
            "ui-update-install"
        } else {
            "ui-update-button"
        }),
        value,
        help: tf(help, &[("version", Arg::Str(version.clone()))]),
        busy: matches!(stage, UpdateStage::Checking | UpdateStage::Downloading { .. }),
        version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn hidden(version: &str, at: i64) -> Option<HiddenUpdate> {
        Some(HiddenUpdate { version: version.into(), at })
    }

    #[test]
    fn each_stage_has_its_text_and_busy_state() {
        use UpdateStage::*;
        for (stage, title, label, value, help, busy) in [
            (Available, "Update", "Update", "", "Update to 0.2.0", false),
            (Checking, "Update", "Update", "", "Checking…", true),
            (Downloading { percent: Some(42) }, "42%", "Update", "42%", "Downloading 0.2.0…", true),
            (Downloading { percent: None }, "Update", "Update", "", "Downloading 0.2.0…", true),
            (Ready, "Update", "Install and Relaunch", "", "Install and Relaunch", false),
            (Failed, "Update", "Update", "", "Update to 0.2.0 failed. Click to retry.", false),
        ] {
            let got = button(stage, "0.2.0".into(), None, NOW).unwrap();
            assert_eq!(
                (got.title.as_str(), got.label.as_str(), got.value.as_str(), got.help.as_str(), got.busy),
                (title, label, value, help, busy),
                "{stage:?}"
            );
            assert_eq!(button(stage, "0.2.0".into(), hidden("0.2.0", NOW), NOW), None, "{stage:?}");
        }
        assert_eq!(update_button(Failed, None, None), None);
    }

    #[test]
    fn a_dismissal_covers_one_version_for_three_days() {
        for (version, at, shown) in [
            ("0.2.0", NOW, false),
            ("0.2.0", NOW - HIDDEN + 1, false),
            ("0.2.0", NOW - HIDDEN, true),
            ("0.2.0", NOW + 1, true),
            ("0.1.9", NOW, true),
        ] {
            assert_eq!(
                button(UpdateStage::Available, "0.2.0".into(), hidden(version, at), NOW).is_some(),
                shown,
                "{version} {at}"
            );
        }
    }
}
