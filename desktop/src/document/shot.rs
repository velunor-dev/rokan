//! Mirrors ProbeShots.swift. These pages show the window of a document, so its title goes on the ready line for the capture
//! to find it by. Locked, it has the title of the main window, which is renamed here to tell them apart.
use super::{
    text::Seek,
    window::{Body, DocumentWindow},
    *,
};
use crate::{shell::Shell, shot::ShotPage};
use gpui_kit::{AsyncApp, Context};
use rokan_app::{
    app::App as Core,
    backend::mock::{MockEntry, SHOWCASE_HOSTS},
    documents::DocumentStatus,
};
use std::time::Duration;

const CONF: (&str, &str) = ("/etc/nginx/conf.d", "example.conf");

fn file(page: ShotPage) -> (&'static str, &'static str) {
    match page {
        ShotPage::DocumentLarge => ("/var/log/nginx", "access.log"),
        ShotPage::DocumentBinary => ("/usr/local/bin", "app"),
        _ => CONF,
    }
}

pub(crate) fn title(page: ShotPage) -> &'static str {
    if page == ShotPage::DocumentLocked { "Rokan" } else { file(page).1 }
}

pub(crate) fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    w.set_window_title("Rokan (main)");
    let (store, main) = (shell.read(cx).store.clone(), w.window_handle());
    cx.spawn(async move |cx| {
        if let Err(error) = show(page, store, main, cx).await {
            eprintln!("SHOT {}: {error}", page.name())
        }
    })
    .detach()
}

async fn show(page: ShotPage, store: Entity<Store>, main: AnyWindowHandle, cx: &mut AsyncApp) -> Result<(), String> {
    let (core, motion) = store.read_with(cx, |s, _| (s.core().clone(), s.theme().motion));
    let window = opened(page, &core, store, main, cx).await?;
    until(window, cx, |s, _, _| {
        s.state.status == DocumentStatus::Binary || s.state.editable || !s.loaded.parts.is_empty()
    })
    .await?;
    if file(page) == CONF {
        until(window, cx, |s, w, cx| {
            if !s.state.dirty && s.loaded.own == 0 {
                select(s, "expires", 3, cx);
                s.editor.update(cx, |e, cx| e.replace("exp", w, cx))
            }
            s.state.dirty
        })
        .await?
    }
    match page {
        ShotPage::DocumentChanged => {
            let entry = MockEntry::File {
                size: 640,
                modified: 1,
                mode: 0o644,
            };
            core.mock_put(SHOWCASE_HOSTS[0].to_string(), format!("{}/{}", CONF.0, CONF.1), entry);
        }
        ShotPage::DocumentLocked => {
            core.set_password(None, "temporary-password".into()).await.map_err(|error| error.to_string())?;
            core.lock().await
        }
        _ => {}
    }
    let mut acted = false;
    until(window, cx, |s, w, cx| {
        if !std::mem::replace(&mut acted, true) {
            match page {
                ShotPage::DocumentFind => {
                    select(s, "fastcgi", 7, cx);
                    s.open_find(true, w, cx)
                }
                ShotPage::DocumentChanged => s.save(false, w, cx),
                ShotPage::DocumentLarge => s.seek(Seek::Line("50%".into()), w, cx),
                ShotPage::DocumentClose => s.close(w, cx),
                _ => {}
            }
            return false;
        }
        let shown = match page {
            ShotPage::DocumentLocked => return s.body == Body::Locked,
            ShotPage::DocumentBinary => return s.body == Body::Binary,
            ShotPage::DocumentChanged => s.state.problem.is_some() && !s.saving,
            ShotPage::DocumentLarge => s.loaded.seek.is_none() && s.loaded.position > 0,
            _ => true,
        };
        shown && !s.paint.borrow().spans.is_empty()
    })
    .await?;
    let ready = window.update(cx, |_, w, _| {
        w.activate_window();
        page.after_transition(motion, w)
    });
    ready.map_err(|error| error.to_string())
}

async fn opened(page: ShotPage, core: &Core, store: Entity<Store>, main: AnyWindowHandle, cx: &mut AsyncApp) -> Result<AnyWindowHandle, String> {
    let (dir, name) = file(page);
    let session = crate::files::shot::connect(core, &cx.background_executor().clone()).await?;
    let files = core.files();
    files.open(session.clone()).await.map_err(|error| error.to_string())?;
    files.go(session.clone(), dir.into()).await.map_err(|error| error.to_string())?;
    let row = files.rows(session, 0, 100).rows.into_iter().find(|row| row.name == name);
    let (Some(place), Some(row)) = (files.focused_state(None).place, row) else {
        return Err(format!("no {name}"));
    };
    let document = core.documents().open(place.clone(), row.id.clone()).map_err(|error| error.to_string())?;
    cx.update(|cx| open(place, row.id, store, main, cx)).map_err(|error| error.to_string())?;
    for _ in 0..800 {
        if let Some(window) = cx.update(|cx| cx.global::<Windows>().0.get(&document.id()).copied().flatten()) {
            return Ok(window);
        }
        cx.background_executor().timer(Duration::from_millis(10)).await
    }
    Err("no window".into())
}

async fn until(
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
    mut done: impl FnMut(&mut DocumentWindow, &mut Window, &mut Context<DocumentWindow>) -> bool,
) -> Result<(), String> {
    for _ in 0..800 {
        let now = window.update(cx, |_, w, cx| root(w, cx).is_some_and(|view| view.update(cx, |s, cx| done(s, w, cx))));
        if now.map_err(|error| error.to_string())? {
            return Ok(());
        }
        cx.background_executor().timer(Duration::from_millis(10)).await
    }
    Err("timed out".into())
}

fn select(s: &DocumentWindow, word: &str, len: usize, cx: &mut Context<DocumentWindow>) {
    s.editor.update(cx, |e, cx| {
        let at = e.text().to_string().find(word).unwrap_or(0);
        e.set_selected_range(at..at + len, cx)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bridge::poll_until, shell::tests::open, shot::*};
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt as _};
    use rokan_app::backend::mock::MockScenario;

    shot_tests!(document_shots_show_their_window:
        Document("document-unsaved"),
        DocumentFind("document-note"),
        DocumentChanged("ui-transfers-conflict-overwrite"),
        DocumentLarge("document-position"),
        DocumentBinary("document-external"),
        DocumentClose("document-discard"),
        DocumentLocked("document-unlock"),
    );
    fn document_shots_show_their_window(cx: &mut TestAppContext, page: ShotPage, id: &'static str) {
        let (store, shell, main) = open(cx, MockScenario::Showcase);
        main.update(|w, cx| crate::shot::prepare(page, shell, w, cx));
        let mut shown = None;
        poll_until(|| {
            main.executor().advance_clock(Duration::from_millis(16));
            let windows = main.read(|cx| cx.try_global::<Windows>().map(|w| w.0.values().flatten().copied().collect::<Vec<_>>()));
            shown = windows.unwrap_or_default().first().map(|window| VisualTestContext::from_window(*window, main));
            let Some(document) = &mut shown else {
                main.run_until_parked();
                return false;
            };
            crate::bridge::draw(document);
            document.update(|w, cx| w.simulate_next_frame(cx));
            is_ready(main)
        });
        let mut shown = shown.unwrap();
        assert_eq!(shown.window_title().as_deref(), Some(title(page)));
        assert_ne!(main.window_title().as_deref(), Some(title(page)));
        assert!(shown.update(|w, _| w.is_window_active() && w.try_find(id).is_some()));
        crate::shell::tests::shutdown(&store, main)
    }
}
