//! Account timers are owned by the mounted section. Refresh only relative timestamps while active.
use super::*;
use crate::{
    backup::notice::Notice,
    settings::{Section, SettingsView},
};
use gpui_kit::Task;
use rokan_app::icons::Icon;

pub const SECTION: Section = Section {
    id: "settings-account",
    title: "ui-cloud-account",
    view,
};

pub(crate) struct Account {
    pub(crate) store: Entity<Store>,
    pub(crate) notice: Notice,
    welcome: Option<Task<()>>,
}
fn timer(duration: u64, cx: &mut Context<Account>) -> Task<()> {
    cx.spawn(async move |weak, cx| {
        cx.background_executor().timer(Duration::from_secs(duration)).await;
        let _ = weak.update(cx, |s, cx| {
            s.welcome = None;
            s.store.read(cx).core().cloud().hide_welcome();
            cx.notify()
        });
    })
}
fn card(theme: &Theme) -> Div {
    ui::hstack(theme.metrics.spacing[2])
        .text_size(px(theme.metrics.body))
        .line_height(px(theme.metrics.spacing[3]))
        .p(px(theme.metrics.spacing[3]))
        .rounded(px(theme.metrics.radius_panel))
        .bg(theme.color(Panel))
}
fn detail(text: String, theme: &Theme) -> Div {
    div()
        .text_size(px(theme.metrics.caption))
        .line_height(px(theme.metrics.title))
        .text_color(theme.color(TextTertiary))
        .child(text)
}
#[derive(IntoElement)]
struct Help(CloudAction);
impl RenderOnce for Help {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let shell = crate::sheet::root(w, cx).unwrap().read(cx);
        let settings = shell.settings.clone();
        let theme = shell.store.read(cx).theme();
        let button = |label| ui::button(label, Secondary, Regular).id("cloud-help");
        if self.0 == CloudAction::Account {
            return button(t("ui-cloud-learn"))
                .on_click(|_, _, cx| cx.open_url("https://rokan.dev/account"))
                .build(theme);
        }
        let Some((label, blocked)) = settings.read(cx).updates.action() else {
            return button(t("ui-update-check"))
                .on_click(|_, _, cx| cx.open_url("https://rokan.dev/download"))
                .build(theme);
        };
        button(label)
            .disabled(blocked)
            .on_click(move |_, w, cx| settings.update(cx, |s, cx| s.advance_update(w, cx)))
            .build(theme)
    }
}
pub(crate) fn error(e: &str, kind: Option<CloudAction>, theme: &Theme) -> Div {
    ui::hstack(theme.metrics.spacing[2])
        .debug_selector(|| "cloud-error".into())
        .child(ui::error_text("cloud-error-text", e.to_owned(), theme))
        .children(kind.map(Help))
}

fn status(info: &CloudSnapshot, theme: &Theme, model: Arc<CloudModel>) -> Option<Div> {
    let banner = card(theme).debug_selector(|| "cloud-status".into());
    let content = match info.status {
        CloudStatus::Uploading => ui::hstack(theme.metrics.spacing[2]).child(ui::spinner(theme)).child(t("ui-cloud-uploading")),
        CloudStatus::Expired => ui::hstack(theme.metrics.spacing[2]).child(t("ui-cloud-expired")).child(
            button("cloud-relogin", "ui-cloud-sign-in-again")
                .disabled(!info.can_open_sheet)
                .on_click(move |_, _, _| model.open_sheet(CloudSheet::Login, false))
                .build(theme),
        ),
        CloudStatus::Upgrade => ui::vstack(theme.metrics.spacing[2])
            .child(t("ui-cloud-upgrade"))
            .child(detail(t("ui-cloud-upgrade-note"), theme))
            .child(Help(CloudAction::CheckUpdate)),
        CloudStatus::Quota => ui::vstack(theme.metrics.spacing[2])
            .child(t("ui-cloud-quota"))
            .children(info.quota_retry_at.map(|at| detail(arg("ui-cloud-quota-note", "time", time(at)), theme)))
            .child(
                button("cloud-manage", "ui-cloud-manage")
                    .on_click(|_, _, cx| cx.open_url("https://rokan.dev/account"))
                    .build(theme),
            ),
        CloudStatus::Failed => {
            let reason = info.last_error.as_deref().unwrap_or_default();
            ui::vstack(theme.metrics.spacing[1])
                .min_w_0()
                .flex_1()
                .child(arg("ui-cloud-failure", "reason", reason.trim_end_matches(['.', '。']).into()))
                .children(info.retry_note.clone().map(|e| detail(e, theme).debug_selector(|| "cloud-retry".into())))
                .children(info.last_action.map(Help))
        }
        _ if info.up_to_date => div().child(t("ui-cloud-current")),
        _ if info.last_success.is_some() => div()
            .child(arg("ui-cloud-done", "time", rokan_app::format::relative_time(info.last_success? as i64, None)))
            .child(ui::Clock(60)),
        CloudStatus::Off => div().child(t("ui-cloud-off")),
        _ => return None,
    };
    let symbol = info.status_icon.map(|icon| (icon, if icon == Icon::Check { StatusOk } else { StatusWarn }));
    Some(
        banner
            .when_some(symbol, |e, (glyph, color)| {
                e.child(crate::icons::icon(glyph, px(theme.metrics.icon), theme.color(color)))
            })
            .child(content),
    )
}
impl Render for Account {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let info = &self.store.read(cx).features.cloud.read(cx).snapshot;
        let welcome = info.welcome_seconds;
        if let Some(seconds) = welcome {
            if self.welcome.is_none() {
                self.welcome = Some(timer(seconds, cx))
            }
        } else {
            self.welcome = None
        }
        let s = self.store.read(cx);
        let info = &s.features.cloud.read(cx).snapshot;
        let theme = s.theme();
        let model = s.core().cloud();
        let email = info.signed_in.as_ref();
        let out = email.is_none();
        let account = model.clone();
        let header = card(theme)
            .debug_selector(|| "cloud-account-card".into())
            .gap(px(theme.metrics.spacing[3]))
            .when_some(email, |e, email| {
                e.child(
                    div()
                        .size(px(theme.metrics.h32))
                        .rounded_full()
                        .bg(theme.color(SelectionNav))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(email.chars().take(1).collect::<String>().to_uppercase()),
                )
            })
            .child(
                ui::vstack(theme.metrics.spacing[1])
                    .flex_1()
                    .child(
                        div()
                            .font_weight(ui::SEMIBOLD)
                            .text_color(theme.color(TextEmphasis))
                            .child(email.cloned().unwrap_or_else(|| t("ui-cloud-signed-out"))),
                    )
                    .when(!info.expired, |e| {
                        e.child(detail(t(if info.account_active { "ui-cloud-signed-in" } else { "ui-cloud-intro" }), theme))
                    }),
            )
            .child(
                (if out {
                    button("cloud-login", "ui-cloud-login").icon(Icon::Globe)
                } else {
                    ui::button(t("ui-cloud-signout"), ui::ButtonKind::Text, Regular).id("cloud-signout")
                })
                .disabled(info.signing_out)
                .on_click(move |_, _, _| {
                    if out {
                        account.open_sheet(CloudSheet::Login, false)
                    } else {
                        account.sign_out();
                    }
                })
                .build(theme),
            );
        ui::vstack(theme.metrics.spacing[5])
            .children(self.notice.banner(s, cx))
            .child(header)
            .when_some(email.filter(|_| info.just_signed_in && info.account_active), |e, email| {
                let restore = model.clone();
                e.child(card(theme).child(arg("ui-cloud-welcome", "email", email.clone())).when(info.other_data, |e| {
                    e.child(t("ui-cloud-other-data")).child(
                        button("cloud-restore-open", "ui-cloud-restore-open")
                            .on_click(move |_, _, _| restore.open_sheet(CloudSheet::Restore, false))
                            .build(theme),
                    )
                }))
            })
            .when(!out || info.expired, |e| e.children(status(info, theme, model)))
    }
}
fn view(v: &mut SettingsView, w: &mut Window, cx: &mut Context<SettingsView>) -> Div {
    let store = v.store.clone();
    let header = w.use_keyed_state("account-header", cx, |w, cx| {
        let s = store.read(cx);
        let notice = Notice::load(s.core());
        if !s.features.cloud.read(cx).preview {
            s.core().cloud().refresh();
        }
        crate::lock::on_lock(&store, w, cx, |s: &mut Account, _, _| {
            s.welcome = None;
        });
        cx.on_release(|a: &mut Account, cx| {
            let s = a.store.read(cx);
            if s.features.cloud.read(cx).snapshot.just_signed_in {
                s.core().cloud().hide_welcome()
            }
        })
        .detach();
        Account {
            store: store.clone(),
            notice,
            welcome: None,
        }
    });
    let s = store.read(cx);
    let theme = s.theme();
    let info = &s.features.cloud.read(cx).snapshot;
    let model = s.core().cloud();
    let mut groups = v.groups(cx).child(header);
    if info.account_active {
        let last = info.last_backup.clone();
        let auto = model.clone();
        let backup = model.clone();
        let busy = info.history_disabled;
        let toggle = ui::toggle(
            t("ui-cloud-auto"),
            info.auto,
            if info.working { ui::ButtonState::Disabled } else { ui::ButtonState::Normal },
            theme,
        )
        .on_change(move |on, _, _, _| {
            auto.set_auto(on);
        });
        groups = groups.child(
            v.group(
                "ui-cloud-backup",
                [
                    v.row("ui-cloud-auto", Some(t("ui-cloud-auto-note")), toggle, cx),
                    v.row(
                        "ui-cloud-last",
                        None,
                        ui::hstack(theme.metrics.spacing[2]).child(last).child(
                            button("cloud-now", "ui-cloud-now")
                                .icon(Icon::ArrowClockwise)
                                .disabled(info.backup_disabled)
                                .on_click(move |_, _, _| {
                                    backup.backup_now();
                                })
                                .build(theme),
                        ),
                        cx,
                    ),
                ],
                w,
                cx,
            ),
        );
        let count = arg("ui-cloud-five", "n", (info.backups.len() + info.other_vaults.len()).to_string());
        let note = |key| detail(t(key), theme).p(px(theme.metrics.spacing[3]));
        let mut rows = vec![note("ui-cloud-retention").text_color(theme.color(TextSecondary))];
        for (key, history) in [("ui-cloud-local", &info.backups), ("ui-cloud-other", &info.other_vaults)] {
            if history.is_empty() && key == "ui-cloud-other" {
                continue;
            }
            rows.push(note(key));
            if history.is_empty() {
                rows.push(card(theme).child(t("ui-cloud-empty")))
            }
            for b in history {
                let i = rows.len();
                let core = s.core().clone();
                let choice = b.clone();
                let delete = model.clone();
                let backup = b.clone();
                let trash = ui::icon_button(
                    format!("{} {} {}", t("ui-cloud-delete"), b.device, time(b.created)),
                    Icon::Trash,
                    ui::IconButtonSize::Toolbar,
                )
                .state(if busy { ui::ButtonState::Disabled } else { ui::ButtonState::Normal })
                .on_click(move |_, _, _| delete.open_sheet(CloudSheet::Delete { backup: backup.clone() }, false))
                .build(theme);
                rows.push(
                    ui::hstack(theme.metrics.spacing[2])
                        .px(px(theme.metrics.spacing[3]))
                        .min_h(px(theme.metrics.h56 - theme.metrics.separator / w.scale_factor()))
                        .child(cloud_restore::label(b, theme))
                        .child(
                            ui::button(t("ui-cloud-restore-row"), ui::ButtonKind::Text, Regular)
                                .id(("cloud-restore", i))
                                .disabled(busy)
                                .on_click(move |_, _, _| core.inspect_cloud(choice.clone()))
                                .build(theme),
                        )
                        .child(trash.mx(-px((theme.metrics.h32 - theme.metrics.icon) / 2.))),
                )
            }
        }
        groups = groups.child(v.group_with_hint("ui-cloud-history", count, rows, w, cx)).child(
            v.group(
                "ui-cloud-devices",
                [v.row(
                    "ui-cloud-add",
                    Some(t("ui-cloud-add-note")),
                    button("cloud-add-device", "ui-cloud-add-open")
                        .icon(Icon::Plus)
                        .disabled(!info.can_add_device)
                        .on_click(move |_, _, _| model.open_sheet(CloudSheet::AddDevice, false))
                        .build(theme),
                    cx,
                )],
                w,
                cx,
            ),
        );
    }
    if let Some(e) = info.account_error.as_deref() {
        groups = groups.child(error(e, if info.problem.is_some() { info.problem_action } else { info.last_action }, theme))
    }
    groups.child(v.group(
        "ui-cloud-encryption",
        [
            v.row("ui-cloud-method", Some(t("ui-cloud-method-note")), div().child(t("ui-cloud-enabled")), cx),
            v.row("ui-cloud-recover", Some(t("ui-cloud-recover-note")), div(), cx),
        ],
        w,
        cx,
    ))
}
