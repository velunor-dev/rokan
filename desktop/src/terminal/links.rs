//! Mirrors RokanTerminal/TerminalLinks.swift. The confirmation ends when its session closes or starts anew, and when another
//! tab or page takes its place. An automatic reconnect keeps it, as the link shown is the link that opens.

use super::{
    page::{active, session},
    view::TerminalView,
};
use crate::ui::confirm_dialog;
use gpui_kit::{Context, Window};
use rokan_app::{
    app::AppPage,
    i18n::t,
    sessions::{LinkPolicy, link_policy},
};

impl TerminalView {
    pub(super) fn open_link(&mut self, uri: String, w: &mut Window, cx: &mut Context<Self>) {
        match link_policy(uri) {
            LinkPolicy::Open { url } => cx.open_url(&url),
            LinkPolicy::Confirm { url, .. } => {
                let store = self.store.read(cx);
                let Some(asked) = session(store.sessions(), self.session()).cloned() else {
                    return;
                };
                let (sessions, id, shown) = (store.core().sessions(), asked.id.clone(), url.clone());
                crate::sheet::ask(
                    move |_| confirm_dialog(t("ui-link-confirm-title"), shown.clone(), t("ui-link-open"), false),
                    move |s| {
                        s.boot().page == AppPage::Terminal
                            && active(s.sessions()).is_some_and(|tab| tab.leaves.contains(&asked.id))
                            && session(s.sessions(), &asked.id).is_some_and(|now| now.generation == asked.generation)
                    },
                    move |yes, _, cx| {
                        if yes && sessions.input_unlocked() && sessions.terminal(&id).is_some_and(|t| !t.is_closed()) {
                            cx.open_url(&url)
                        }
                    },
                    w,
                    cx,
                )
            }
            LinkPolicy::Refuse => {}
        }
    }
}
