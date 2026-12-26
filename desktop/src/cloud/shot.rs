use crate::{backup::now, shell::Shell, shot::ShotPage};
use gpui_kit::{App, Entity, Window};
use rokan_app::{
    app::AppPage,
    cloud::*,
    format::{DateStyle, display_date},
    i18n::t,
};

pub(super) const CODE: &str = "4821 9037 K3Q7M-ZP2XA-9DWHT-R4LCN-BE6VF-Y";
pub fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    use ShotPage::*;
    shell.update(cx, |s, cx| {
        let cloud = s.store.read(cx).features.cloud.clone();
        let mut sample = s.store.read(cx).core().cloud().snapshot();
        let now = now();
        let clock = display_date(now as i64, DateStyle::LogFile, Some(now as i64));
        let (hour, minute) = clock.split_once(':').unwrap_or_default();
        let midnight = now - now % 60 - hour.parse::<u64>().unwrap_or_default() * 3600 - minute.parse::<u64>().unwrap_or_default() * 60;
        if page != AccountSignedOut {
            sample.signed_in = Some("ops@example.com".into());
            sample.last_success = Some(now - 180);
            sample.backups = [(0, 13, 52, 24), (1, 21, 10, 24), (3, 9, 31, 23), (5, 18, 5, 22), (9, 11, 47, 21)]
                .into_iter()
                .take(if page == CloudRestore { 4 } else { 5 })
                .map(|(days, h, m, n)| CloudBackup {
                    id: days.to_string(),
                    device: if days == 3 { "Mac mini" } else { "MacBook Pro" }.into(),
                    created: midnight - days * 86400 + h * 3600 + m * 60,
                    size: n * 100000,
                    needs_old_words: days == 9,
                })
                .collect();
        }
        match page {
            AccountStates => {
                let at = sample.backups[0].created;
                sample.upload_failure = Some(CloudUploadFailure {
                    at,
                    too_large: false,
                    retry_number: Some(2),
                    retry_at: at + 3600,
                });
                sample.last_error = Some(t("ui-cloud-shot-timeout"))
            }
            AddDevice => sample.sheet = Some(CloudSheet::AddDevice),
            CloudRestore => sample.sheet = Some(CloudSheet::Restore),
            RecoveryReminder => sample.show_recovery_reminder = true,
            _ => {}
        }
        cloud.update(cx, |c, cx| {
            c.preview = true;
            c.snapshot = preview_cloud(sample);
            cx.notify()
        });
        s.show(Some(AppPage::Settings), w, cx);
        s.settings.update(cx, |v, cx| v.select("settings-account", cx));
    });
    page.after_transition(shell.read(cx).store.read(cx).theme().motion, w)
}
