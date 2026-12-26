use super::*;
use rokan_app::app::AppPage;
pub(super) fn show(w: &mut Window, cx: &mut App) {
    if let Some(root) = crate::sheet::root(w, cx) {
        root.update(cx, |s, cx| {
            s.show(Some(AppPage::Settings), w, cx);
            s.settings.update(cx, |v, cx| v.recovery(cx))
        })
    }
}
impl Form {
    pub(super) fn dismiss_reminder(&self, save: bool, root: Option<String>, w: &mut Window, cx: &mut App) {
        if let Some(root) = root {
            self.model.recovery_reminder_shown(root)
        }
        self.model.hide_recovery_reminder();
        if save {
            show(w, cx)
        }
    }
}
