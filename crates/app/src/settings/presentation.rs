//! Search row IDs also serve as scroll anchors. Keep platform-only settings with their owning section.
//! `account` and `updates` say whether the account can act and whether this build updates itself; the
//! rows of either are hidden without it.
//! The groups of plugins follow the user's and cannot be edited. The name of a group identifies it, the title is shown.
use super::*;
use crate::{i18n::t, text::TextQuery};

#[derive(Clone, Copy)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum NumberSetting {
    FontSize,
    Scrollback,
    AlertLimit,
    UiScale,
}
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct NumberRange {
    pub min: u32,
    pub max: u32,
    pub step: u32,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn number_range(setting: NumberSetting) -> NumberRange {
    let (range, step) = match setting {
        NumberSetting::FontSize => (FONT_SIZE, 1),
        NumberSetting::Scrollback => (SCROLLBACK, 1000),
        NumberSetting::AlertLimit => (0..=95, 5),
        NumberSetting::UiScale => (UI_SCALE, SCALE_STEP),
    };
    NumberRange {
        min: *range.start(),
        max: *range.end(),
        step,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn step_number(setting: NumberSetting, value: u32, up: bool) -> Option<u32> {
    let NumberRange { min, max, step } = number_range(setting);
    if up {
        (value < max).then(|| (value.min(max - step) + step).max(min))
    } else {
        (value > min).then(|| (value.max(min + step) - step).min(max))
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn desktop_refresh_seconds() -> Vec<u32> {
    DESKTOP_REFRESH_SECONDS.to_vec()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn mcp_port(text: &str) -> Option<u16> {
    text.trim().parse().ok().filter(|&n| n > 0)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn mcp_switchable(enabled: bool, port: &str) -> bool {
    enabled || mcp_port(port).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct QuickGroup {
    pub name: String,
    pub title: String,
    pub items: Vec<QuickCommand>,
    pub plugin: bool,
}

impl QuickCommand {
    pub(crate) fn matches(&self, query: &TextQuery) -> bool {
        [&self.name, &self.command, &self.group].iter().any(|text| query.matches(text))
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl SettingsModel {
    pub fn quick_groups(&self, query: String) -> Vec<QuickGroup> {
        let query = TextQuery::new(query.trim());
        let mut groups: Vec<QuickGroup> = Vec::new();
        for item in self.quick_commands().into_iter().filter(|item| item.matches(&query)) {
            match groups.iter_mut().find(|group| group.name == item.group) {
                Some(group) => group.items.push(item),
                None => groups.push(QuickGroup {
                    name: item.group.clone(),
                    title: if item.group.is_empty() { t("ui-group-none") } else { item.group.clone() },
                    items: vec![item],
                    plugin: false,
                }),
            }
        }
        for mut group in self.core.snapshot(|| self.store().plugin_groups(), Vec::clear) {
            group.items.retain(|item| item.matches(&query));
            if !group.items.is_empty() {
                groups.push(group);
            }
        }
        groups
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct QuickEdit {
    pub missing_name: bool,
    pub missing_command: bool,
    pub multiline: bool,
    pub blocked: bool,
}

pub fn quick_edit(original: Option<&QuickCommand>, name: &str, command: &str, group: &str, click: QuickClick) -> QuickEdit {
    let multiline = command.chars().any(char::is_control);
    let unchanged = original.is_some_and(|q| q.name == name.trim() && q.command == command && q.group == group.trim() && q.click == click);
    QuickEdit {
        missing_name: name.trim().is_empty(),
        missing_command: command.trim().is_empty(),
        multiline,
        blocked: unchanged || multiline && click == QuickClick::Execute,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn quick_command_edit(original: Option<QuickCommand>, draft: QuickCommand) -> QuickEdit {
    quick_edit(original.as_ref(), &draft.name, &draft.command, &draft.group, draft.click)
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SettingsPlatform {
    Mac,
    Windows,
    Desktop,
}
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SettingsHit {
    pub section: String,
    pub title: String,
    pub row: Option<String>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn settings_search(query: &str, platform: SettingsPlatform, actions: Vec<ShortcutAction>, account: bool, updates: bool) -> Vec<SettingsHit> {
    let query = query.trim();
    if query.is_empty() {
        return vec![];
    }
    let query = TextQuery::new(query);
    let mut hits = vec![];
    let mac = platform == SettingsPlatform::Mac;
    let windows = platform == SettingsPlatform::Windows;
    let mut section = |section: &str, title: &str, rows: &[(&str, Option<&str>)]| {
        let mut add = |id: &str, hint: Option<&str>, row: bool| {
            let label = t(id);
            if (query.matches(&label) || hint.is_some_and(|h| query.matches(&t(h))))
                && !hits.iter().any(|h: &SettingsHit| h.section == section && h.row.as_deref() == Some(id))
            {
                hits.push(SettingsHit {
                    section: section.into(),
                    title: label,
                    row: row.then(|| id.into()),
                });
            }
        };
        add(title, None, false);
        for &(id, hint) in rows {
            match id {
                "ui-settings-launch-at-login" if mac => continue,
                "ui-local-shell" if !windows => continue,
                "ui-pin-preview" | "ui-pin-style" | "ui-monitor-cpu" | "ui-monitor-memory" | "ui-pin-disk" | "ui-pin-hide-when-locked"
                    if platform == SettingsPlatform::Desktop =>
                {
                    continue;
                }
                "ui-pin-show-names" | "ui-pin-hide-default" if !mac => continue,
                "ui-cloud-backup" | "ui-cloud-auto" | "ui-cloud-last" | "ui-cloud-history" | "ui-cloud-add" if !account => continue,
                "ui-update-auto-download" if !updates => continue,
                _ => add(id, hint, true),
            }
        }
        if section == "settings-shortcuts" {
            for &action in &actions {
                add(&crate::shortcuts::shortcut_label_id(action), None, true)
            }
        }
    };
    section(
        "settings-general",
        "ui-settings-general",
        &[
            ("ui-language", None),
            ("ui-settings-auto-connect", Some("ui-settings-auto-connect-hint")),
            ("ui-settings-launch", None),
            ("ui-settings-launch-at-login", Some("ui-settings-launch-at-login-hint")),
            ("ui-settings-file-opener", None),
            ("ui-settings-editor", Some("ui-settings-editor-hint")),
            ("ui-notifications", None),
            ("ui-transfer-notice", None),
            ("ui-diagnostics", None),
            ("ui-log-verbose", Some("ui-log-verbose-hint")),
            ("ui-log-title", Some("ui-log-export")),
        ],
    );
    section(
        "settings-appearance",
        "ui-settings-appearance",
        &[
            ("ui-theme", Some("ui-theme-hint")),
            ("ui-ui-scale", Some("ui-ui-scale-hint")),
            ("ui-density", None),
            ("ui-ui-font", None),
            ("ui-reduce-motion", Some("ui-reduce-motion-hint")),
            ("ui-settings-layout", None),
            ("ui-settings-layout-panels", Some("ui-settings-layout-hint")),
            ("ui-auto-collapse", Some("ui-auto-collapse-hint")),
        ],
    );
    section(
        "settings-terminal",
        "ui-settings-terminal",
        &[
            ("ui-terminal-font", Some("ui-terminal-font-hint")),
            ("ui-terminal-font-size", None),
            ("ui-scrollback", Some("ui-scrollback-hint")),
            ("ui-osc52-write", Some("ui-osc52-write-hint")),
            ("ui-option-as-meta", None),
            ("ui-local-shell", Some("ui-local-shell-hint")),
        ],
    );
    section(
        "settings-monitor",
        "ui-settings-monitor",
        &[
            ("ui-monitor-collection", None),
            ("ui-monitor-enabled", Some("ui-monitor-enabled-hint")),
            ("ui-monitor-local", Some("ui-monitor-local-hint")),
            ("ui-desktop-refresh", None),
            ("ui-cert-notice", Some("ui-cert-notice-hint")),
            ("ui-monitor-limits", Some("ui-monitor-limit-hint")),
            ("ui-monitor-cpu-limit", Some("ui-monitor-limit-hint")),
            ("ui-monitor-memory-limit", Some("ui-monitor-limit-hint")),
            ("ui-monitor-disk-limit", Some("ui-monitor-limit-hint")),
        ],
    );
    section(
        "settings-costs",
        "ui-settings-costs",
        &[
            ("ui-costs-reminder", Some("ui-costs-reminder-hint")),
            ("ui-costs-lookup", Some("ui-costs-lookup-hint")),
            ("ui-costs-currency", Some("ui-costs-currency-hint")),
        ],
    );
    section(
        if mac { "settings-menubar" } else { "settings-tray" },
        if mac { "ui-settings-menubar" } else { "ui-settings-tray" },
        &[
            ("ui-pin-servers", None),
            ("ui-pin-add", Some("ui-pin-limit-hint")),
            ("ui-pin-preview", Some("ui-pin-preview-hint")),
            ("ui-pin-style", Some("ui-pin-metrics-hint")),
            ("ui-monitor-cpu", Some("ui-pin-metrics-hint")),
            ("ui-monitor-memory", Some("ui-pin-metrics-hint")),
            ("ui-pin-disk", Some("ui-pin-metrics-hint")),
            ("ui-pin-show-names", None),
            ("ui-pin-hide-when-locked", None),
            ("ui-pin-hide-default", None),
        ],
    );
    section(
        "settings-security",
        "ui-settings-security",
        &[
            ("ui-security-password", None),
            ("ui-security-recovery", None),
            ("ui-security-auto-lock", None),
            ("ui-security-idle", None),
            ("ui-security-sleep", None),
            ("ui-security-lock-now", None),
            ("ui-security-while-locked", None),
            ("ui-security-locked-work", Some("ui-security-locked-work-hint")),
            ("ui-security-locked-notices", None),
        ],
    );
    section(
        "settings-keys",
        "ui-settings-keys",
        &[
            ("ui-key-generate", None),
            ("ui-key-import", None),
            ("ui-keys-root", None),
            ("ui-root-change-title", Some("ui-root-change-note")),
            ("ui-known-hosts", None),
        ],
    );
    section(
        "settings-ai",
        "ui-ai-settings",
        &[
            ("ui-ai-mcp", None),
            ("ui-ai-port", Some("ui-ai-port-hint")),
            ("ui-ai-cli", None),
            ("ui-ai-keys", Some("ui-ai-open")),
        ],
    );
    section("settings-shortcuts", "ui-settings-shortcuts", &[]);
    section("settings-quick-commands", "ui-quick", &[]);
    section(
        "settings-backup",
        "ui-settings-import-backup",
        &[
            ("ui-import-title", None),
            ("ui-backup-export", Some("ui-backup-export-hint")),
            ("ui-backup-restore", None),
        ],
    );
    section(
        "settings-account",
        "ui-cloud-account",
        &[
            ("ui-cloud-backup", None),
            ("ui-cloud-auto", Some("ui-cloud-auto-note")),
            ("ui-cloud-last", Some("ui-cloud-now")),
            ("ui-cloud-history", Some("ui-cloud-restore")),
            ("ui-cloud-add", Some("ui-cloud-add-note")),
            ("ui-cloud-encryption", None),
            ("ui-cloud-method", Some("ui-cloud-method-note")),
            ("ui-cloud-recover", Some("ui-cloud-recover-note")),
        ],
    );
    section(
        "settings-about",
        "ui-settings-about",
        &[
            ("ui-about-software", None),
            ("ui-update-auto-download", Some("ui-update-auto-download-hint")),
            ("ui-release-notes", None),
            ("ui-about-credits", None),
            ("ui-about-license", Some("ui-about-license-hint")),
            ("ui-about-components", None),
        ],
    );
    hits
}
