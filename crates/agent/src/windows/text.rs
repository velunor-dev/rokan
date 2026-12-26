//! What the desktop helper shows, by the primary language of the user's display language. The helper has no use for
//! the catalogs of the app, whose texts live elsewhere. Another language is another line here.
//!
//! `{key}` stands for the name of an access key and `{app}` for that of a program.

const CHINESE: u16 = 0x04;

pub(super) struct Text {
    pub shown: &'static str,
    pub stop: &'static str,
    pub viewing: &'static str,
    pub using: &'static str,
    pub paused: &'static str,
    pub stopped: &'static str,
    pub using_desktop: &'static str,
    pub stop_now: &'static str,
    pub allow: &'static str,
    pub stop_ai: &'static str,
}

pub(super) fn text(language: u16) -> &'static Text {
    match language {
        CHINESE => &Text {
            shown: "Rokan 正在显示此桌面",
            stop: "停止预览",
            viewing: "{key} 正在查看屏幕",
            using: "{key} 正在操作 {app}",
            paused: "有人正在使用，已暂停 {key} 的操作",
            stopped: "已停止 AI 使用此桌面",
            using_desktop: "{key} 正在操作此桌面",
            stop_now: "停止",
            allow: "重新允许",
            stop_ai: "停止 AI 使用此桌面",
        },
        _ => &Text {
            shown: "Rokan is showing this desktop",
            stop: "Stop Preview",
            viewing: "{key} is viewing the screen",
            using: "{key} is using {app}",
            paused: "Paused {key} while someone is using this computer",
            stopped: "AI can no longer use this desktop",
            using_desktop: "{key} is using this desktop",
            stop_now: "Stop",
            allow: "Allow Again",
            stop_ai: "Stop AI",
        },
    }
}

#[cfg(test)]
#[test]
fn unknown_languages_are_english() {
    assert_eq!(text(CHINESE).stop, "停止预览");
    for language in [0x09, 0x11, 0, u16::MAX] {
        assert_eq!(text(language).stop, "Stop Preview", "{language}");
    }
}
