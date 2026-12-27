//! Mirrors ConfigDraft and ConfigEditor in SiteSheets.swift. Only explicit reread replaces a draft.
use super::*;
use base::input::{InputEvent, LineDecoration, LineDecorationProvider};
use std::{ops::Range, rc::Rc};
use ui::{ButtonKind, ControlSize};
pub(super) struct Draft {
    pub(super) file: SiteFile,
    editor: Option<Entity<base::input::EditorState>>,
    failure: Option<DraftFailure>,
    output: Option<common::Output>,
    impact: Option<String>,
    backup_times: Vec<gpui_kit::SharedString>,
}
impl Draft {
    pub(super) fn new(file: SiteFile, view: &SitesView) -> Self {
        Self {
            backup_times: file.backups.iter().map(|b| manage_time(b.at, true).into()).collect(),
            impact: site_impact(&file, &view.sites),
            file,
            editor: None,
            failure: None,
            output: None,
        }
    }
}
impl ManageStore {
    pub(super) fn open_config(&mut self, path: String, cx: &mut Context<Self>) {
        let work = self.model.open_config(path.clone());
        self.after(async move { work.wait().await }, cx, move |m, _, _| {
            if let Some(file) = m.model.config_file().filter(|f| f.path == path)
                && let Some(v) = &m.sites.view
            {
                m.sites.config = Some(Draft::new(file, v))
            }
        })
    }
    fn save_config(&mut self, backup: Option<String>, cx: &mut Context<Self>) {
        let Some(d) = &self.sites.config else { return };
        let Some(editor) = &d.editor else { return };
        let change = match backup {
            Some(backup) => FileChange::Restore { backup },
            None => FileChange::Save {
                content: ui::input_value(editor, cx).to_string(),
            },
        };
        let work = self.model.save_config(d.file.path.clone(), d.file.digest.clone(), change);
        self.finish_edit(work, cx, |m, result, _| {
            if let Some(mut failure) = result.failure {
                if let Some(d) = &mut m.sites.config {
                    d.output = failure.output.take().map(Into::into);
                    d.failure = Some(failure)
                }
            } else {
                m.sites.config = None
            }
        })
    }
}
fn confirm_backup(store: &Entity<ManageStore>, backup: &FileBackup, w: &mut Window, cx: &mut App) {
    let owner = store.clone();
    let id = backup.id.clone();
    site_sheets::confirm_restore(backup.at, "ui-site-file-restore", w, cx, move |cx| {
        owner.update(cx, |m, cx| m.save_config(Some(id.clone()), cx))
    })
}
pub(super) fn build(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    bind(&root, store, w, cx);
    Some(cx.new(|_| Editor(root)).into())
}
struct ErrorLine(Entity<Store>);
impl LineDecorationProvider for ErrorLine {
    fn line_decorations(&self, _: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let root = self.0.read(cx);
        let draft = root.features.manage.read(cx).sites.config.as_ref();
        let line = draft.and_then(|d| d.failure.as_ref()?.line?.checked_sub(1));
        line.map(|row| ui::code_editor::marked_line(row as usize, root.theme())).into_iter().collect()
    }
}
fn bind(root: &Entity<Store>, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) {
    store.update(cx, |m, cx| {
        if let Some(d) = &mut m.sites.config
            && d.editor.is_none()
        {
            let editor = ui::code_editor::state(d.file.path.clone(), std::mem::take(&mut d.file.content), false, w, cx);
            editor.update(cx, |e, cx| e.create_line_decorations_collection(Rc::new(ErrorLine(root.clone())), cx));
            cx.subscribe(&editor, |m, _, event: &InputEvent, _| {
                if matches!(event, InputEvent::Change)
                    && let Some(failure) = m.sites.config.as_mut().and_then(|d| d.failure.as_mut())
                {
                    failure.line = None
                }
            })
            .detach();
            d.editor = Some(editor)
        }
    })
}
struct Editor(Entity<Store>);
impl Render for Editor {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.0.read(cx).features.manage.clone();
        let owner = store.clone();
        let (life, exit, cancel) = sheets::life(w, cx, move |_, _, cx| {
            owner.update(cx, |m, cx| {
                m.sites.config = None;
                cx.notify()
            })
        });
        bind(&self.0, &store, w, cx);
        let m = store.read(cx);
        let Some(d) = &m.sites.config else { return div().into_any_element() };
        let editor = d.editor.as_ref().unwrap().clone();
        let busy = m.sites.saving;
        if editor.read(cx).is_editable() == busy {
            editor.update(cx, |e, cx| e.set_disabled(busy, cx))
        }
        let m = store.read(cx);
        let d = m.sites.config.as_ref().unwrap();
        let theme = self.0.read(cx).theme();
        let met = &theme.metrics;
        let file = &d.file;
        let output = d.output.as_ref();
        let mut fields = div()
            .flex()
            .flex_col()
            .gap(px(met.spacing[2]))
            .text_color(theme.color(Text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(met.spacing[1]))
                    .font_family(theme.terminal_family.clone())
                    .child(icon(Glyph::FileText, px(met.icon), theme.color(Icon)))
                    .child(base::SelectableText::new("config-path", file.path.clone())),
            )
            .child(
                div()
                    .debug_selector(|| "config-editor".into())
                    .py(px(met.spacing[1]))
                    .bg(theme.color(Field))
                    .h(px(met.h32 * if output.is_some() { 8. } else { 11. }))
                    .rounded(px(met.radius))
                    .overflow_hidden()
                    .child(ui::code_editor(&editor, theme)),
            );
        if let Some(f) = &d.failure {
            let mut banner = ui::panel_banner(f.message.clone(), theme).warning();
            if !f.conflict {
                banner = banner.detail(t("ui-site-preserved"))
            }
            fields = fields
                .child(banner)
                .when_some(output, |e, text| e.child(text.with_copy("config-diagnostic", "config-output", theme)));
            if f.conflict {
                let path = file.path.clone();
                let owner = store.clone();
                fields = fields.child(
                    ui::button(t("ui-site-reread"), ButtonKind::Text, ControlSize::Regular)
                        .id("config-reread")
                        .disabled(busy)
                        .on_click(move |_, _, cx| owner.update(cx, |m, cx| m.open_config(path.clone(), cx)))
                        .build(theme),
                )
            }
        }
        if let Some(impact) = &d.impact {
            fields = fields.child(div().text_size(px(met.caption)).child(impact.clone()))
        }
        let items = file
            .backups
            .iter()
            .zip(&d.backup_times)
            .map(|(b, time)| {
                let owner = store.clone();
                let b = b.clone();
                ui::MenuItem::new(time.clone(), Glyph::ClockCounterClockwise, move |w, cx| confirm_backup(&owner, &b, w, cx))
            })
            .collect();
        let disabled = file.backups.is_empty() || m.refused(ManageAction::Site);
        let history = ui::menu(items).build(
            "config-backups",
            ui::control("config-history", t("ui-site-history"), theme)
                .group("config-history")
                .flex_none()
                .h(px(met.h24))
                .gap(px(9. * met.scale))
                .text_size(px(met.caption))
                .font_weight(ui::MEDIUM)
                .rounded(px(met.radius))
                .text_color(theme.color(TextSecondary))
                .when(!disabled, |b| b.hover(|s| s.bg(theme.color(HoverRow)).text_color(theme.color(TextEmphasis))))
                .styles(|styles| styles.disabled(|s| s.text_color(theme.color(TextTertiary).opacity(0.85))))
                .child(
                    crate::icons::icon(
                        Glyph::ClockCounterClockwise,
                        px(met.icon_small),
                        if disabled {
                            theme.color(TextTertiary).opacity(0.85)
                        } else {
                            theme.color(TextSecondary)
                        },
                    )
                    .when(!disabled, |i| i.group_hover("config-history", |s| s.text_color(theme.color(TextEmphasis)))),
                )
                .child(t("ui-site-history") + "…")
                .disabled(disabled),
            theme,
        );
        let owner = store.clone();
        let reply = move |save: bool, cx: &mut App| {
            if life.closing() || owner.read(cx).sites.saving {
                return;
            }
            if save {
                owner.update(cx, |m, cx| m.save_config(None, cx))
            } else {
                cancel(false, cx)
            }
        };
        let mut actions = div().w_full().flex().items_center().gap(px(met.spacing[1])).child(history).child(
            div()
                .flex_1()
                .text_size(px(met.caption))
                .text_color(theme.color(TextTertiary))
                .child(t("ui-site-save-note")),
        );
        for (save, key, kind) in [(false, "ui-cancel", ButtonKind::Secondary), (true, "ui-site-save", ButtonKind::Primary)] {
            let reply = reply.clone();
            actions = actions.child(
                ui::button(t(key), kind, ControlSize::Regular)
                    .id(key)
                    .disabled(busy || save && (m.refused(ManageAction::Site) || !m.sites.permissions().files))
                    .on_click(move |_, _, cx| reply(save, cx))
                    .build(theme),
            )
        }
        ui::form_dialog(t("ui-site-edit-config"), None, fields, actions, theme, move |yes, _, cx| reply(*yes, cx))
            .width(ui::FORM_CONFIGURATION * met.h32 / 32.)
            .life(life)
            .on_exit(exit)
            .into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::super::tests::Scene;
    use super::*;
    use crate::{bridge::draw, shell::tests::shutdown};
    use futures::executor::block_on;
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};

    fn open(s: &Scene, cx: &mut VisualTestContext) -> SiteFile {
        s.store.update(cx, |m, cx| m.open_config(m.sites.row().unwrap().file.clone(), cx));
        s.wait(cx, |m| m.sites.config.as_ref().is_some_and(|d| d.editor.is_some() && d.failure.is_none()));
        draw(cx);
        s.store.read_with(cx, |m, cx| {
            let d = m.sites.config.as_ref().unwrap();
            SiteFile {
                content: ui::input_value(d.editor.as_ref().unwrap(), cx).to_string(),
                ..d.file.clone()
            }
        })
    }
    fn read(s: &Scene, path: &str) -> String {
        let model = s.core.manage();
        block_on(model.open_config(path.into()).wait());
        model.config_file().unwrap().content
    }
    fn save(s: &Scene, text: &str, cx: &mut VisualTestContext) {
        s.store.update_in(cx, |m, w, cx| {
            let editor = m.sites.config.as_ref().unwrap().editor.clone().unwrap();
            ui::fill_input(&editor, text.to_owned(), w, cx);
            m.save_config(None, cx)
        });
        s.wait(cx, |m| m.model.settled() && m.sites.config.as_ref().is_none_or(|d| d.failure.is_some()));
    }
    #[gpui_kit::test]
    fn cancel_plays_the_exit_before_dropping_the_draft(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        open(&s, cx);
        ui::assert_exit_plays(
            cx,
            |cx| s.store.read_with(cx, |m, _| m.sites.config.is_some()),
            |cx| cx.update(|w, cx| w.click("ui-cancel", cx)),
        );
        assert!(s.shell.read_with(cx, |s, _| s.sheet.is_none()));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn configuration_conflict_preserves_local_file(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let file = open(&s, cx);
        let updated = file.content + "\n";
        let change = FileChange::Save { content: updated.clone() };
        block_on(s.core.manage().save_config(file.path, file.digest.clone(), change).wait());
        save(&s, "# local", cx);
        s.store.read_with(cx, |m, cx| {
            let d = m.sites.config.as_ref().unwrap();
            assert_eq!(ui::input_value(d.editor.as_ref().unwrap(), cx), "# local");
            assert_eq!(d.file.digest, file.digest);
            assert_eq!(d.failure.as_ref().unwrap().message, t("ui-site-conflict"));
        });
        assert_eq!(open(&s, cx).content, updated);
        save(&s, &(updated + "\n"), cx);
        assert_eq!(open(&s, cx).backups.len(), 2);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn config_editor_line_numbers_and_backup_restore(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let original = open(&s, cx);
        let bounds = cx.debug_bounds("config-editor").unwrap();
        s.store.read_with(cx, |m, cx| {
            let editor = m.sites.config.as_ref().unwrap().editor.as_ref().unwrap().read(cx);
            assert_eq!(editor.input_bounds().top() - bounds.top(), px(8.));
            assert_eq!(bounds.bottom() - editor.input_bounds().bottom(), px(8.));
            assert!(editor.line_number_width() > px(0.));
            assert_eq!(editor.line_height(), Some(px(16.)))
        });
        let line = |cx: &mut VisualTestContext| {
            let mark = ErrorLine(s.root.clone());
            cx.update(|_, cx| mark.line_decorations(0..9, cx).first().map(LineDecoration::row))
        };
        s.store.update(cx, |m, _| {
            m.sites.config.as_mut().unwrap().failure = Some(DraftFailure {
                title: None,
                message: String::new(),
                output: None,
                line: Some(3),
                conflict: false,
            })
        });
        assert_eq!(line(cx), Some(2));
        let editor = s.store.read_with(cx, |m, _| m.sites.config.as_ref().unwrap().editor.clone().unwrap());
        editor.update(cx, |_, cx| cx.emit(InputEvent::Change));
        assert_eq!(line(cx), None);
        cx.update(|w, cx| editor.update(cx, |e, cx| e.focus(w, cx)));
        crate::shot::press("tab", cx);
        assert!(cx.update(|_, cx| ui::input_value(&editor, cx).len()) > original.content.len(), "Tab indents");
        save(&s, &format!("{}\n", original.content), cx);
        let file = open(&s, cx);
        let backup = file.backups[0].clone();
        cx.update(|w, cx| confirm_backup(&s.store, &backup, w, cx));
        draw(cx);
        assert_eq!(s.shell.read_with(cx, |sh, _| sh.underlays.len()), 1);
        assert_eq!(read(&s, &file.path), file.content);
        cx.update(|w, cx| w.press("enter", cx));
        s.wait(cx, |m| m.model.settled() && m.sites.config.is_none());
        assert_eq!(read(&s, &file.path), original.content);
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn config_shots(cx: &mut TestAppContext) {
        use ShotPage::*;
        let pages = [ManageSitesConfig];
        if crate::shot::check_output(&pages) {
            return;
        }
        for page in pages {
            let (s, cx) = Scene::open(cx, rokan_app::backend::mock::MockScenario::Management);
            cx.update(|w, cx| crate::shot::prepare(page, s.shell.clone(), w, cx));
            crate::shot::wait_ready(cx);
            s.store.read_with(cx, |m, _| {
                assert_eq!(m.sites.config.as_ref().unwrap().file.path, "/etc/nginx/sites-available/mail")
            });
            shutdown(&s.root, cx)
        }
    }

    #[gpui_kit::test]
    fn tray_keeps_failed_config_save(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        open(&s, cx);
        s.wait(cx, |m| m.model.settled());
        s.core.mock_fail_next("manage".into());
        assert!(s.core.mock_hold("manage".into()));
        s.store.update_in(cx, |m, w, cx| {
            let input = m.sites.config.as_ref().unwrap().editor.clone().unwrap();
            ui::fill_input(&input, "# local", w, cx);
            m.save_config(None, cx)
        });
        s.hide(cx);
        let pending = s.store.read_with(cx, |m, _| m.sites.saving && !m.model.settled());
        assert!(s.core.mock_release("manage".into()));
        assert!(pending);
        s.wait(cx, |m| m.model.settled() && !m.sites.saving);
        s.raise(Some(AppPage::Transfers), cx);
        assert!(cx.debug_bounds("banner-text").is_some());
        assert!(s.store.read_with(cx, |m, _| m.sites.config.as_ref().unwrap().failure.is_some()));
        s.store.read_with(cx, |m, cx| {
            assert_eq!(ui::input_value(m.sites.config.as_ref().unwrap().editor.as_ref().unwrap(), cx), "# local")
        });
        shutdown(&s.root, cx)
    }
}
