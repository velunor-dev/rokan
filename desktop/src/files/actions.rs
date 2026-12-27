//! Mirrors FileActions.swift. Capture the listed place before opening any chooser or confirmation.
use super::*;
use crate::shortcuts::{RevealFile, ShowFiles};
pub fn show(action: &ShowFiles, w: &mut Window, cx: &mut App) {
    activate(action.connection.clone(), None, w, cx)
}
pub fn reveal(action: &RevealFile, w: &mut Window, cx: &mut App) {
    let Some(root) = crate::sheet::root(w, cx) else { return };
    let s = root.read(cx).store.read(cx);
    let model = s.core().files();
    match model.recent_connection(action.id.clone()) {
        Ok(connection) => activate(connection, Some(action.id.clone()), w, cx),
        Err(e) => s.overview.clone().update(cx, |a, cx| a.run(async move { Err(e) }, cx)),
    }
}
fn activate(connection: String, recent: Option<String>, w: &mut Window, cx: &mut App) {
    let Some(root) = crate::sheet::root(w, cx) else { return };
    let store = root.read(cx).store.clone();
    let core = store.read(cx).core().clone();
    let session = if core.focus_host(connection.clone()) {
        core.sessions().state().focused.unwrap()
    } else {
        core.sessions().connect(connection)
    };
    root.update(cx, |s, cx| {
        s.show(Some(AppPage::Terminal), w, cx);
        s.dock().unwrap().update(cx, |area, cx| area.activate("files", cx))
    });
    store.read(cx).features.files.clone().update(cx, |s, cx| {
        s.turn += 1;
        s.reveal = recent.map(|id| (session, id));
        s.refresh(cx);
        s.try_reveal(cx);
        cx.notify()
    });
}
pub(super) fn drop_paths(f: &Entity<FilesStore>, paths: &gpui_kit::ExternalPaths, into: Option<String>, cx: &mut App) {
    let Some(place) = f.read(cx).browser.place.clone() else { return };
    if !f.read(cx).core.files().can_drop(place.clone(), into.clone()) {
        return;
    }
    let local = paths.0.iter().map(|p| p.to_str().map(str::to_owned)).collect();
    f.update(cx, |s, cx| s.upload(place, local, into, cx))
}
impl FilesStore {
    fn upload(&mut self, p: FilesPlace, local: Option<Vec<String>>, into: Option<String>, cx: &mut Context<Self>) {
        let Some(local) = local else {
            self.error.show(t("error-file-invalid"));
            cx.notify();
            return;
        };
        let tr = self.core.transfers();
        self.run(async move { tr.upload(p.session, p.dir, p.visit, local, into).await }, cx)
    }
    pub(super) fn choose(&self, dirs: bool, cx: &mut Context<Self>) {
        let Some(p) = self.browser.place.clone() else { return };
        let guard = crate::lock::Guard::at(&self.core, self.epoch);
        let dialog = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: !dirs,
            directories: dirs,
            multiple: true,
            prompt: Some(t("ui-files-upload").into()),
        });
        cx.spawn(async move |weak, cx| {
            let picked = dialog.await;
            guard.apply(&weak, cx, |s, cx| match picked {
                Ok(Ok(Some(paths))) => s.upload(p, paths.into_iter().map(|p| p.into_os_string().into_string().ok()).collect(), None, cx),
                Ok(Ok(None)) => {}
                _ => {
                    s.error.show(t("error-file-invalid"));
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub(crate) fn edit(&self, p: FilesPlace, row: String, editor: String, cx: &Context<Self>) -> impl Future<Output = Result<(), AppError>> + use<> {
        let guard = crate::lock::Guard::at(&self.core, self.epoch);
        let tr = self.core.transfers();
        let owner = cx.weak_entity();
        let mut app = cx.to_async();
        async move {
            let path = tr.edit(p.session, p.dir, p.visit, row).await?;
            if guard.valid() {
                crate::os::open::edit(&path, &editor).map_err(|_| AppError::Failed {
                    message: t("ui-files-editor-failed"),
                })?;
                let _ = owner.update(&mut app, |s, _| {
                    if !s.watching {
                        s.watching = true;
                        tr.watch_edits()
                    }
                });
            }
            Ok(())
        }
    }
    pub(crate) fn download(&self, p: FilesPlace, rows: Vec<String>) -> impl Future<Output = Result<(), AppError>> + use<> {
        let tr = self.core.transfers();
        async move {
            let dir = crate::os::open::downloads()
                .ok()
                .and_then(|p| p.into_os_string().into_string().ok())
                .ok_or_else(|| AppError::Failed {
                    message: t("error-file-invalid"),
                })?;
            tr.download(p.session, p.dir, p.visit, rows, dir).await
        }
    }
    pub(super) fn act(&mut self, a: FileAction, store: Entity<Store>, w: &mut Window, cx: &mut Context<Self>) {
        use FileAction::*;
        let Some(p) = self.browser.place.clone() else { return };
        let (revision, rows) = (self.browser.snapshot.revision, self.browser.selection.clone());
        let files = self.core.files();
        if !files
            .menu(p.session.clone(), p.dir.clone(), p.visit, rows.clone())
            .iter()
            .any(|m| m.enabled && m.action == a)
        {
            return;
        }
        match a {
            Open | OpenBuiltIn | OpenExternal => {
                let row = rows[0].clone();
                let settings = store.read(cx).settings();
                let built_in = match a {
                    Open => settings.file_opener == FileOpener::BuiltIn,
                    a => a == OpenBuiltIn,
                };
                let guard = crate::lock::Guard::at(&self.core, self.epoch);
                let editor = self.edit(p.clone(), row.clone(), settings.editor_app.clone(), cx);
                let main = w.window_handle();
                let app = cx.to_async();
                self.run(
                    async move {
                        if files.enter(p.session.clone(), p.dir.clone(), p.visit, row.clone()).await? {
                            Ok(())
                        } else if !built_in {
                            editor.await
                        } else if guard.valid() {
                            app.update(|cx| crate::document::open(p, row, store, main, cx))
                        } else {
                            Ok(())
                        }
                    },
                    cx,
                )
            }
            Download => {
                let download = self.download(p, rows);
                self.run(download, cx)
            }
            CopyPath => match files.copy_paths(p.session, p.dir, p.visit, rows) {
                Ok(text) => ui::clipboard::copy(text, cx),
                Err(e) => {
                    self.error.show(e);
                    cx.notify()
                }
            },
            NewFolder => self.name(p, None, w, cx),
            Rename => self.name(p, rows.into_iter().next().map(|row| (revision, row)), w, cx),
            Move | Permissions | Delete => forms::present(store, p, revision, rows, a, w, cx),
            Refresh => self.navigate(model::Nav::Refresh, cx),
            Upload => self.choose(false, cx),
        }
    }
}
pub(super) fn perform(store: &Entity<Store>, action: FileAction, w: &mut Window, cx: &mut App) {
    store.read(cx).features.files.clone().update(cx, |s, cx| s.act(action, store.clone(), w, cx))
}
pub(super) fn label(a: FileAction) -> &'static str {
    use FileAction::*;
    match a {
        Open => "ui-files-action-open",
        OpenBuiltIn => "ui-files-action-open-built-in",
        OpenExternal => "ui-files-action-open-external",
        Rename => "ui-files-action-rename",
        NewFolder => "ui-files-new-folder",
        Move => "ui-files-move",
        Permissions => "ui-files-permissions",
        Delete => "ui-delete",
        Download => "ui-files-download",
        Upload => "ui-files-upload",
        CopyPath => "ui-files-copy-path",
        Refresh => "ui-files-refresh",
    }
}
