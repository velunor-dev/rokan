//! Mirrors the editor and editorAdvanced cases of Rokan/ProbeShots.swift. The probe focuses the password field after the
//! sheet opens, so it waits one frame past the dialog's own first-input focus.
//! The setup pages (`fill`): `WinSetupError` saves a line that was cut off, which the core refuses without trying it.
//! The trial of `WinSetupBusy` never ends. The last group has no access key, so nothing is asked before the trial.
use super::{windows_setup::Setup, *};
use crate::{shell::Shell, shot::ShotPage};
use rokan_app::backend::mock::MockTrial;
pub fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    if !matches!(page, ShotPage::Editor | ShotPage::EditorAdvanced | ShotPage::WinSetupEntry) {
        return windows_setup::open(shell.read(cx).store.clone(), None, Some(page), w, cx);
    }
    let id = (page == ShotPage::EditorAdvanced).then(|| rokan_app::backend::mock::SHOWCASE_HOSTS[3].to_string());
    start(shell.read(cx).store.clone(), OpenEditor { id, ..Default::default() }, Some(page), w, cx)
}
pub(super) fn seed(editor: &Editor, page: ShotPage) {
    if page != ShotPage::EditorAdvanced {
        for (field, value) in [(Field::User, "deploy"), (Field::Host, "203.0.113.26"), (Field::Port, "22")] {
            editor.set_text(field, value.into())
        }
        editor.set_auth(vec![AuthChoice::Password])
    }
}
pub(super) fn configure(s: &mut Sheet, page: ShotPage, w: &mut Window, cx: &mut Context<Sheet>) {
    if page == ShotPage::EditorAdvanced {
        s.advanced = true;
        s.section = Section::Network;
    } else {
        s.advanced = false;
        s.set(Password, "deploy-pass", w, cx);
        let password = s.fields[Password as usize].focus_handle(cx);
        w.on_next_frame(|w, _| w.on_next_frame(move |w, cx| password.focus(w, cx)));
    }
    page.after_transition(s.store.read(cx).theme().motion, w);
}
pub(super) fn fill(s: &mut Setup, page: ShotPage, w: &mut Window, cx: &mut Context<Setup>) {
    match page {
        ShotPage::WinSetupFilled | ShotPage::WinSetupBusy | ShotPage::WinSetupUnreachable | ShotPage::WinSetupMismatch => {
            let group = s.store.read(cx).hosts().groups.last().map(|group| group.id.clone());
            s.setup.set_info("li@192.168.1.40:22 SHA256:TlXanakcMvRniYeplmhLLJ1G0MTb9X2BEPF4izNYqkA".into());
            s.setup.set_name("office-pc".into());
            s.setup.set_group(group);
            let trial = match page {
                ShotPage::WinSetupBusy => Some(MockTrial::Pending),
                ShotPage::WinSetupUnreachable => Some(MockTrial::Unreachable),
                ShotPage::WinSetupMismatch => Some(MockTrial::KeyMismatch),
                _ => None,
            };
            if let Some(trial) = trial {
                s.store.read(cx).core().mock_trial_next(trial);
                s.save(true, w, cx)
            }
        }
        ShotPage::WinSetupAny => s.setup.set_source(rokan_app::windows_setup::SetupSource::Any),
        ShotPage::WinSetupError => {
            s.setup.set_info("li@192.168.1.40".into());
            s.save(true, w, cx)
        }
        _ => {}
    }
    page.after_transition(s.store.read(cx).theme().motion, w)
}
