//! Mirrors GeneralSection.swift. A save dialog that spans a lock must not export.
use super::*;
use rokan_app::{diag, i18n::LanguageChoice, settings::FileOpener};
use std::path::{Path, PathBuf};

pub(super) const SECTION: Section = Section {
    id: "settings-general",
    title: "ui-settings-general",
    view: SettingsView::general,
};

impl SettingsView {
    pub(super) fn language(&mut self, value: LanguageChoice, cx: &mut Context<Self>) {
        self.pick("ui-language", value, cx, async |m, v| m.set_language(v).await)
    }

    fn opener_row(&self, cx: &Context<Self>) -> Div {
        let values = [FileOpener::BuiltIn, FileOpener::External];
        let current = self.pending("ui-settings-file-opener").unwrap_or(&self.store.read(cx).settings().file_opener);
        let selected = values.iter().position(|v| v == current).unwrap_or_default();
        let choices = ["ui-settings-file-opener-built-in", "ui-settings-file-opener-external"]
            .map(|id| ui::Choice::new(t(id)))
            .into();
        let control = ui::dropdown(
            t("ui-settings-file-opener"),
            choices,
            selected,
            self.theme(cx),
            cx.listener(move |s, i: &usize, _, cx| s.pick("ui-settings-file-opener", values[*i], cx, async |m, v| m.set_file_opener(v).await)),
        );
        self.row("ui-settings-file-opener", None, control, cx)
    }

    fn choose_editor(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t("ui-settings-editor-choose").into()),
        });
        let guard = crate::lock::Guard::new(self.store.read(cx));
        cx.spawn(async move |weak, cx| {
            let result = picker.await;
            guard.apply(&weak, cx, |s, cx| {
                let path = match result {
                    Ok(Ok(None)) => return,
                    Ok(Ok(Some(paths))) => paths
                        .into_iter()
                        .next()
                        .filter(|p| !cfg!(windows) || p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
                        .and_then(|p| p.into_os_string().into_string().ok()),
                    _ => None,
                };
                s.pick("ui-settings-editor", path, cx, async |model, path| match path {
                    Some(p) => model.set_editor_app(p).await,
                    None => Err(AppError::Failed {
                        message: t("error-file-invalid"),
                    }),
                })
            });
        })
        .detach()
    }
    fn prompt_export(&mut self, cx: &mut Context<Self>) {
        let guard = crate::lock::Guard::new(self.store.read(cx));
        let name = rokan_app::format::export_name(rokan_app::format::ExportFile::Diagnostic);
        let result = cx.prompt_for_new_path(Path::new(""), Some(&name));
        self.exporting = true;
        self.export_error = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = result.await;
            let _ = view.update(cx, |s, cx| {
                s.exporting = false;
                cx.notify();
                if s.store.read(cx).core().state().lock.locked || !guard.valid() {
                    return;
                }
                match result {
                    Ok(Ok(Some(path))) => s.export(path, cx),
                    Ok(Ok(None)) => {}
                    _ => s.export_error = Some(t("ui-log-export-failed")),
                }
            });
        })
        .detach();
    }

    pub(super) fn export(&mut self, out: PathBuf, cx: &mut Context<Self>) {
        let Some(path) = out.to_str().map(str::to_owned) else {
            self.export_error = Some(t("ui-log-export-failed"));
            return;
        };
        let app = self.store.read(cx).core().clone();
        let redact = self.redact;
        self.exporting = true;
        cx.notify();
        let work = cx.background_executor().spawn(async move { app.export_log(path, redact) });
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |s, cx| {
                s.exporting = false;
                s.export_error = result.err().map(|e| e.to_string());
                cx.notify();
            });
        })
        .detach();
    }

    fn general(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let store = self.store.read(cx);
        let prefs = store.settings();
        let theme = store.theme();
        let m = &theme.metrics;
        let language = crate::language_picker::LanguagePicker::choices(
            store,
            Some(self.pending("ui-language").unwrap_or(&prefs.language)),
            cx.listener(|s, v: &LanguageChoice, _, cx| s.language(v.clone(), cx)),
        );
        let auto = self.toggle("ui-settings-auto-connect", prefs.auto_connect, cx, |s, on, cx| {
            s.pick("ui-settings-auto-connect", on, cx, async |m, v| m.set_auto_connect(v).await);
        });
        let launch = ui::dropdown(
            t("ui-settings-launch"),
            ["ui-settings-launch-none", "ui-settings-launch-restore"]
                .map(|id| ui::Choice::new(t(id)))
                .into(),
            usize::from(*self.pending("ui-settings-launch").unwrap_or(&prefs.restore_connections)),
            theme,
            cx.listener(|s, i: &usize, _, cx| s.pick("ui-settings-launch", *i == 1, cx, async |m, v| m.set_restore_connections(v).await)),
        );
        #[cfg(not(target_os = "macos"))]
        let login = {
            use crate::os::autostart;
            const ID: &str = "ui-settings-launch-at-login";
            let toggle = self.toggle(ID, autostart::enabled(autostart::place()), cx, |s, on, cx| {
                s.pick(ID, on, cx, async |_, on| {
                    autostart::set(autostart::place(), on).map_err(|err| AppError::Failed { message: err.to_string() })
                })
            });
            self.row(ID, Some(t("ui-settings-launch-at-login-hint")), toggle, cx)
        };
        let dir = diag::log_dir();
        let state = if dir.is_some() { ButtonState::Normal } else { ButtonState::Disabled };
        let verbose = ui::toggle(t("ui-log-verbose"), diag::log_verbose(), state, theme).on_change(|on, _, w, _| {
            diag::log_set_verbose(on);
            w.refresh()
        });
        let check = cx.listener(|s, on: &bool, _, cx| {
            s.redact = *on;
            cx.notify()
        });
        let actions = div()
            .flex()
            .gap(px(m.spacing[2]))
            .child(
                ui::button(t("ui-log-export"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("log-export")
                    .disabled(dir.is_none() || self.exporting)
                    .on_click(cx.listener(|s, _, _, cx| s.prompt_export(cx)))
                    .build(theme),
            )
            .child(
                ui::button(t("ui-transfers-action-reveal"), ButtonKind::Text, ControlSize::Regular)
                    .id("log-reveal")
                    .disabled(dir.is_none())
                    .on_click(move |_, _, cx| {
                        if let Some(dir) = &dir {
                            cx.reveal_path(Path::new(dir))
                        }
                    })
                    .build(theme),
            );
        let redact = div()
            .p(px(m.spacing[3]))
            .flex()
            .flex_col()
            .gap(px(m.spacing[1]))
            .child(
                ui::labeled_checkbox(t("ui-log-redact"), self.redact, false, state, theme)
                    .on_change(move |v, _, w, cx| check(&(v == base::CheckboxState::Checked), w, cx)),
            )
            .child(
                div()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(t("ui-log-redact-hint")),
            )
            .when_some(self.export_error.clone(), |e, msg| {
                e.child(ui::error_text_small("log-export-error", msg, theme))
            });
        let editor = div()
            .flex()
            .items_center()
            .gap(px(m.spacing[1]))
            .child(div().max_w(px(m.sidebar_width)).truncate().child(if prefs.editor_app.is_empty() {
                t("ui-settings-editor-default")
            } else {
                prefs.editor_app.clone()
            }))
            .child(
                ui::button(t("ui-settings-editor-choose"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("editor-choose")
                    .on_click(cx.listener(|s, _, _, cx| s.choose_editor(cx)))
                    .build(theme),
            )
            .child(
                ui::button(t("ui-settings-editor-reset"), ButtonKind::Text, ControlSize::Regular)
                    .id("editor-reset")
                    .disabled(prefs.editor_app.is_empty())
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.pick("ui-settings-editor", Some(String::new()), cx, async |model, v| {
                            model.set_editor_app(v.unwrap_or_default()).await
                        })
                    }))
                    .build(theme),
            );
        let transfer = self.toggle("ui-transfer-notice", prefs.transfer_notice, cx, |s, on, cx| {
            s.pick("ui-transfer-notice", on, cx, async |m, v| m.set_transfer_notice(v).await);
        });
        self.groups(cx)
            .child(self.group(
                SECTION.title,
                [
                    self.row("ui-language", None, language, cx),
                    self.row("ui-settings-auto-connect", Some(t("ui-settings-auto-connect-hint")), auto, cx),
                    self.row("ui-settings-launch", None, launch, cx),
                    #[cfg(not(target_os = "macos"))]
                    login,
                    self.opener_row(cx),
                    self.row("ui-settings-editor", Some(t("ui-settings-editor-hint")), editor, cx),
                ],
                w,
                cx,
            ))
            .child(self.group("ui-notifications", [self.row("ui-transfer-notice", None, transfer, cx)], w, cx))
            .child(self.group(
                "ui-diagnostics",
                [
                    self.row("ui-log-verbose", Some(t("ui-log-verbose-hint")), verbose, cx),
                    self.row("ui-log-title", Some(t("ui-log-hint")), actions, cx),
                    redact,
                ],
                w,
                cx,
            ))
    }
}
