//! Restore and export presentations share the core's admission and lock generation.
mod export;
pub(crate) mod notice;
mod pending;
mod restore;
pub mod settings;
pub mod store;
#[cfg(test)]
mod tests;

use crate::{
    bridge::Store,
    lock, sheet,
    ui::{self, ButtonKind::*, ControlSize::Regular},
};
use gpui_kit::{AnyElement, App, Context, Div, Entity, Window, base::input::InputState, div, prelude::*, px};
use rokan_app::{app::App as Core, i18n::t};

pub use pending::pending;

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}
pub(crate) fn button(id: &'static str, label: &str) -> ui::Button {
    ui::button(t(label), Secondary, Regular).id(id)
}

fn restore_button(s: &Store, id: &'static str, kind: ui::ButtonKind) -> ui::Button {
    let core = s.core().clone();
    let guard = lock::Guard::new(s);
    ui::button(t("ui-backup-restore-open"), kind, Regular)
        .id(id)
        .disabled(s.boot().pending.is_some())
        .on_click(move |_, w, cx| {
            let Some(ticket) = core.begin_pick() else { return };
            let pick = lock::choose_file(cx);
            let root = sheet::root(w, cx);
            let (core, guard) = (core.clone(), guard.clone());
            cx.spawn(async move |cx| {
                let error = match pick.await {
                    Ok(Some(path)) => {
                        if let Some(path) = path.to_str() {
                            return core.inspect_file(ticket, path.to_owned());
                        } else {
                            t("error-file-invalid")
                        }
                    }
                    Err(e) => e,
                    Ok(None) => return,
                };
                if guard.valid()
                    && let Some(root) = root
                {
                    root.update(cx, |s, cx| {
                        s.backup_error = Some((error, ui::SheetLife::default()));
                        cx.notify()
                    });
                }
            })
            .detach()
        })
}

pub(crate) fn buttons(s: &Store, id: &'static str, kind: ui::ButtonKind) -> AnyElement {
    let theme = s.theme();
    let cloud = s.core().cloud();
    ui::hstack(theme.metrics.spacing[2])
        .flex_wrap()
        .child(restore_button(s, id, kind).build(theme))
        .child(
            ui::button(t("ui-cloud-restore-open"), kind, Regular)
                .id("cloud-restore-open")
                .icon(rokan_app::icons::Icon::Globe)
                .disabled(s.boot().pending.is_some())
                .on_click(move |_, _, _| {
                    let snapshot = cloud.snapshot();
                    let login = snapshot.restore_action == rokan_app::cloud::RestoreAction::Login;
                    cloud.open_sheet(
                        if login {
                            rokan_app::cloud::CloudSheet::Login
                        } else {
                            rokan_app::cloud::CloudSheet::Restore
                        },
                        login,
                    )
                })
                .build(theme),
        )
        .into_any_element()
}
pub fn welcome_buttons(s: &Store, _: &Window, _: &App) -> Option<AnyElement> {
    Some(buttons(s, "welcome-restore", Secondary))
}
pub fn boot_buttons(s: &Store, _: &Window, _: &App) -> Option<AnyElement> {
    Some(buttons(s, "boot-restore", Secondary))
}
