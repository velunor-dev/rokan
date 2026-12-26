//! Mirrors SiteConfirmation in SiteSheets.swift. Confirm against the revision
//! displayed when the dialog opened, including nested history confirmations.
use super::*;
use ui::{ButtonKind, ControlSize};
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Prompt {
    Disable,
    Delete,
    Edited,
    Missing,
    History,
}
impl ManageStore {
    pub(super) fn prompt_site(&mut self, prompt: Prompt, cx: &mut Context<Self>) {
        if self.sites.pane.detail.is_some() && (prompt == Prompt::History || self.sites.permissions().form) {
            self.sites.prompt = Some(prompt);
            cx.notify();
        }
    }
}
pub(super) fn wanted(s: &ManageStore, keys: &mut Vec<SheetKey>) {
    if let Some(d) = &s.sites.config {
        keys.push(SheetKey::Config(d.file.path.clone()))
    }
    if let Some(prompt) = s.sites.prompt
        && let Some(d) = &s.sites.pane.detail
    {
        keys.push(SheetKey::SitePrompt(d.settings.name.clone(), prompt))
    }
}
pub(super) fn build(key: &SheetKey, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    if matches!(key, SheetKey::Config(_)) {
        return config::build(store, w, cx);
    }
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    let SheetKey::SitePrompt(name, prompt) = key else { return None };
    let d = store.read(cx).sites.pane.detail.as_ref()?;
    let path = (*prompt == Prompt::Delete).then(|| removable_root(d.clone())).flatten();
    let revision = d.revision;
    Some(
        cx.new(|_| Dialog {
            root,
            name: name.clone(),
            revision,
            prompt: *prompt,
            path,
            delete_root: false,
        })
        .into(),
    )
}
struct Dialog {
    root: Entity<Store>,
    name: String,
    revision: u64,
    prompt: Prompt,
    path: Option<String>,
    delete_root: bool,
}
fn close(store: &Entity<ManageStore>, cx: &mut App) {
    store.update(cx, |m, cx| {
        m.sites.prompt = None;
        cx.notify()
    })
}
impl Dialog {
    fn submit(&self, change: SiteChange, cx: &mut App) {
        self.root.read(cx).features.manage.clone().update(cx, |m, cx| {
            if m.sites.prompt == Some(self.prompt)
                && m.sites
                    .pane
                    .detail
                    .as_ref()
                    .is_some_and(|d| d.settings.name == self.name && d.revision == self.revision)
            {
                m.change_site(change, cx)
            }
        })
    }
    fn history(&self, store: &Entity<ManageStore>, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let m = store.read(cx);
        let Some(d) = &m.sites.pane.detail else { return div().into_any_element() };
        let met = &theme.metrics;
        let time = |text: String| div().w(px(met.h32 * 4.)).child(text);
        let mut rows = div().flex().flex_col().child(
            ui::panel_table_row(true, false, theme)
                .child(time(t("ui-manage-time")))
                .child(t("ui-shortcut-action")),
        );
        for (index, item) in d.history.iter().enumerate() {
            use SiteAction::*;
            let key = match item.action {
                Created => "ui-site-version-create",
                Saved => "ui-site-version-edit",
                Enabled => "ui-site-version-enable",
                Disabled => "ui-site-version-disable",
                Restored => "ui-site-version-restore",
                Overwritten => "ui-site-version-overwrite",
            };
            let row = ui::panel_table_row(false, false, theme)
                .child(time(m.sites.history_times[index].clone()))
                .child(t(key));
            let row = if index == 0 {
                row.child(ui::mark(t("ui-site-current"), theme))
            } else {
                let dialog = cx.weak_entity();
                let version = item.id.clone();
                let at = item.at;
                row.child(div().flex_1()).child(
                    ui::button(t("ui-site-restore-this"), ButtonKind::Text, ControlSize::Compact)
                        .id(("site-version", index))
                        .disabled(!m.can_edit())
                        .on_click(move |_, w, cx| {
                            let dialog = dialog.clone();
                            let version = version.clone();
                            confirm_restore(at, "ui-site-restore-detail", w, cx, move |cx| {
                                let _ = dialog.update(cx, |s, cx| s.submit(SiteChange::Restore { version: version.clone() }, cx));
                            });
                        })
                        .build(theme),
                )
            };
            rows = rows.child(row)
        }
        let owner = store.clone();
        let actions = ui::actions_row(theme)
            .child(
                div()
                    .flex_1()
                    .text_color(theme.color(TextSecondary))
                    .text_size(px(met.caption))
                    .child(t("ui-site-history-note")),
            )
            .child(
                ui::button(t("ui-close"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("history-close")
                    .on_click(move |_, _, cx| close(&owner, cx))
                    .build(theme),
            );
        let owner = store.clone();
        ui::form_dialog(
            format!("{} · {}", t("ui-site-history"), self.name),
            None,
            rows,
            actions,
            theme,
            move |_, _, cx| close(&owner, cx),
        )
        .width(ui::FORM_SMALL * met.scale)
        .into_any_element()
    }
}
impl Render for Dialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use Prompt::*;
        let r = self.root.read(cx);
        let theme = r.theme();
        let store = r.features.manage.clone();
        let (title, description, action, change) = match self.prompt {
            History => return self.history(&store, theme, cx),
            Disable => ("ui-site-disable-title", t("ui-site-disable-detail"), "manage-site-disable", SiteChange::Disable),
            Delete => (
                "ui-site-delete-title",
                t("ui-site-delete-detail"),
                "manage-site-delete",
                SiteChange::Delete {
                    root: self.delete_root && self.path.is_some(),
                },
            ),
            Edited => (
                "ui-site-edited-title",
                tf("ui-site-edited-detail", &[("file", Arg::Str(format!("rokan-{}.conf", self.name)))]),
                "manage-site-overwrite",
                SiteChange::Overwrite,
            ),
            Missing => (
                "ui-site-missing-title",
                t("ui-site-missing-detail"),
                "ui-site-regenerate",
                SiteChange::Overwrite,
            ),
        };
        let mut dialog = ui::confirm_dialog(
            tf(title, &[("name", Arg::Str(self.name.clone()))]),
            description,
            t(action),
            matches!(self.prompt, Disable | Delete),
        );
        if let Some(path) = &self.path {
            let owner = cx.weak_entity();
            let checkbox = ui::labeled_checkbox(
                tf("ui-site-delete-root", &[("path", Arg::Str(path.clone()))]),
                self.delete_root,
                false,
                ui::ButtonState::Normal,
                theme,
            )
            .on_change(move |_, _, _, cx| {
                let _ = owner.update(cx, |s, cx| {
                    s.delete_root = !s.delete_root;
                    cx.notify()
                });
            });
            dialog = dialog.detail(div().flex().justify_start().child(checkbox))
        } else if matches!(self.prompt, Edited | Missing) {
            let label = if self.prompt == Edited {
                t("manage-site-detach")
            } else {
                t("manage-site-delete") + "…"
            };
            dialog = dialog.alternative(
                ui::button(label, ButtonKind::Secondary, ControlSize::Regular)
                    .id("site-alternative")
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.prompt == Edited {
                            s.submit(SiteChange::Detach, cx)
                        } else {
                            s.root.read(cx).features.manage.clone().update(cx, |m, cx| m.prompt_site(Delete, cx))
                        }
                    }))
                    .build(theme),
            )
        }
        dialog
            .build(
                theme,
                cx.listener(move |s, yes: &bool, _, cx| if *yes { s.submit(change.clone(), cx) } else { close(&store, cx) }),
            )
            .into_any_element()
    }
}
pub(super) fn confirm_restore(at: u64, key: &'static str, w: &mut Window, cx: &mut App, apply: impl FnOnce(&mut App) + 'static) {
    let title = tf("ui-site-restore-title", &[("time", Arg::Str(manage_time(at, false)))]);
    sheet::ask(
        move |_| ui::confirm_dialog(title.clone(), t(key), t("ui-site-restore"), false),
        |_| true,
        move |yes, _, cx| {
            if yes {
                apply(cx)
            }
        },
        w,
        cx,
    )
}
