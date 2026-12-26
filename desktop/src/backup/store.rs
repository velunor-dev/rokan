//! The selected presentation owns its inputs. GPUI drops keyed state when it leaves the tree.
use super::*;
use crate::{cloud, shell::Shell};
use rokan_app::{app::BootScreen, cloud::CloudSheet};

#[derive(PartialEq, Debug)]
enum Layer {
    Cloud,
    CloudRestore,
    Local,
    Security,
    Reminder,
}
fn priority(sheet: bool, cloud: bool, local: bool, security: bool, reminder: bool) -> Option<Layer> {
    if sheet {
        Some(Layer::Cloud)
    } else if cloud {
        Some(Layer::CloudRestore)
    } else if local {
        Some(Layer::Local)
    } else if security {
        Some(Layer::Security)
    } else if reminder {
        Some(Layer::Reminder)
    } else {
        None
    }
}
pub(crate) fn overlay(shell: &Shell, w: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let store = shell.store.clone();
    let s = store.read(cx);
    if s.boot().lock.locked || !matches!(s.boot().screen, BootScreen::Shell | BootScreen::Welcome | BootScreen::Problem(_)) {
        return None;
    }
    let cloud = s.features.cloud.read(cx);
    let snapshot = &cloud.snapshot;
    let r = &s.restore;
    let security = shell.sheet.is_some() || shell.importer.is_some() || shell.settings.read(cx).security_open(cx);
    let layer = priority(
        snapshot.sheet.is_some(),
        r.cloud_backup.is_some() && r.step.is_some(),
        r.step.is_some(),
        security,
        snapshot.show_recovery_reminder && s.boot().screen == BootScreen::Shell,
    );
    match layer {
        Some(Layer::Cloud) => {
            let key = match snapshot.sheet.as_ref()? {
                CloudSheet::Login => "login",
                CloudSheet::Restore => "cloud-selection",
                CloudSheet::AddDevice => "pair",
                CloudSheet::Delete { .. } => "delete-backup",
            };
            Some(cloud::form(key, store, w, cx))
        }
        Some(Layer::Local | Layer::CloudRestore) => Some(restore::view(r.presentation, store, w, cx)),
        Some(Layer::Security) => None,
        Some(Layer::Reminder) => Some(cloud::form("reminder", store, w, cx)),
        None => shell.backup_error.as_ref().map(|(e, life)| {
            let close = |s: &mut Shell, cx: &mut Context<Shell>| {
                if let Some((_, life)) = &mut s.backup_error {
                    life.close(cx);
                }
            };
            ui::form_dialog(
                t("ui-backup-restore-title"),
                None,
                ui::error_text("backup-error", e.clone(), s.theme()),
                button("backup-error-close", "ui-close")
                    .on_click(cx.listener(move |s, _, _, cx| close(s, cx)))
                    .build(s.theme()),
                s.theme(),
                cx.listener(move |s, _: &bool, _, cx| close(s, cx)),
            )
            .life(*life)
            .on_exit(cx.listener(|s, _, _, cx| {
                s.backup_error = None;
                cx.notify()
            }))
            .into_any_element()
        }),
    }
}
#[test]
fn sheet_priority_matches_root() {
    use Layer::*;
    for (i, layer) in [Cloud, CloudRestore, Local, Security, Reminder].into_iter().enumerate() {
        assert_eq!(priority(i == 0, i <= 1, i <= 2, i <= 3, true), Some(layer));
    }
}
