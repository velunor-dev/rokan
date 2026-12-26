use super::*;
use crate::settings::Section;
pub const SECTION: Section = Section {
    id: "settings-backup",
    title: "ui-settings-import-backup",
    view: |v, w, cx| {
        let store = v.store.clone();
        let s = store.read(cx);
        let theme = s.theme();
        let handle = store.clone();
        let import = button("settings-import", "ui-welcome-import-open")
            .on_click(|_, w, cx| w.dispatch_action(Box::new(crate::shortcuts::OpenImporter { kind: None }), cx));
        let export = button("security-backup-export", "ui-backup-export-open").on_click(move |_, w, cx| export::present(handle.clone(), w, cx));
        let rows = [
            v.row("ui-import-title", None, import.build(theme), cx),
            v.row("ui-backup-export", Some(t("ui-backup-export-hint")), export.build(theme), cx),
            v.row(
                "ui-backup-restore",
                None,
                restore_button(s, "security-backup-restore", Secondary).build(theme),
                cx,
            ),
        ];
        v.groups(cx).child(v.group("ui-settings-import-backup", rows, w, cx))
    },
};
