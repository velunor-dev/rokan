use super::*;

use rokan_app::cloud::export_allowed;

struct Export {
    life: ui::SheetLife,
    store: Entity<Store>,
    password: Entity<InputState>,
    busy: bool,
    saved: Option<String>,
    error: Option<String>,
}
pub(super) fn present(store: Entity<Store>, w: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| {
        lock::on_lock(&store, w, cx, |f: &mut Export, w, cx| {
            lock::take(&f.password, w, cx);
            f.life.close(cx);
        });
        let password = ui::input_state(t("ui-lock-password"), t("ui-lock-password"), true, w, cx);
        cx.observe(&password, |_, _, cx| cx.notify()).detach();
        Export {
            store,
            password,
            busy: false,
            life: Default::default(),
            saved: None,
            error: None,
        }
    });
    sheet::present(view.into(), w, cx);
}
impl Export {
    fn reply(&mut self, ok: &bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.life.closing() {
            return;
        }
        if !ok || self.saved.is_some() {
            lock::take(&self.password, w, cx);
            self.life.close(cx);
            return;
        }
        let core = self.store.read(cx).core().clone();
        let guard = lock::Guard::new(self.store.read(cx));
        let required = core.state().lock.password;
        if !export_allowed(required, ui::input_is_empty(&self.password, cx)) {
            return;
        }
        let name = rokan_app::format::export_name(rokan_app::format::ExportFile::Backup);
        let picker = cx.prompt_for_new_path(std::path::Path::new(""), Some(&name));
        self.busy = true;
        self.error = None;
        cx.notify();
        cx.spawn_in(w, async move |weak, cx| {
            let path = picker.await;
            let result = match path {
                Ok(Ok(Some(path))) => {
                    let Ok(password) = weak.update_in(cx, |s, w, cx| required.then(|| lock::take(&s.password, w, cx))) else {
                        return;
                    };
                    if !guard.valid() {
                        return;
                    }
                    match path.into_os_string().into_string() {
                        Ok(path) => core
                            .export_backup(path.clone(), password.map(|mut p| std::mem::take(&mut *p)))
                            .await
                            .map(|_| Some(path))
                            .map_err(|e| e.to_string()),
                        Err(_) => Err(t("error-file-invalid")),
                    }
                }
                Ok(Ok(None)) => Ok(None),
                Ok(Err(e)) => Err(e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            guard.apply(&weak, cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(saved) => s.saved = saved,
                    Err(e) => s.error = Some(e),
                }
                cx.notify()
            });
        })
        .detach()
    }
}
impl Render for Export {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let theme = s.theme();
        let required = s.boot().lock.password;
        let fields = ui::vstack(theme.metrics.spacing[2])
            .child(t(if self.saved.is_some() {
                "ui-backup-exported"
            } else {
                "ui-backup-export-note"
            }))
            .children(self.saved.clone())
            .when(required && self.saved.is_none(), |e| {
                e.child(t("ui-backup-export-password")).child(ui::text_input(&self.password, theme).build())
            })
            .children(self.error.as_ref().map(|e| ui::error_text("export-error", e.clone(), theme)));
        let actions = ui::hstack(theme.metrics.spacing[2])
            .when(self.saved.is_none(), |e| {
                e.child(
                    button("export-cancel", "ui-cancel")
                        .disabled(self.busy)
                        .on_click(cx.listener(|s, _, w, cx| s.reply(&false, w, cx)))
                        .build(theme),
                )
            })
            .child(
                ui::button(t(if self.saved.is_some() { "ui-done" } else { "ui-backup-export-confirm" }), Primary, Regular)
                    .id("export-confirm")
                    .disabled(self.busy || (self.saved.is_none() && !export_allowed(required, ui::input_is_empty(&self.password, cx))))
                    .on_click(cx.listener(|s, _, w, cx| s.reply(&true, w, cx)))
                    .build(theme),
            );
        ui::form_dialog(t("ui-backup-export-title"), None, fields, actions, theme, cx.listener(Self::reply)).life(self.life)
    }
}
