//! Mirrors RokanViews/WindowState.newConnection and EditorSheet. An opening belongs
//! to one lock generation. HostOpen::Editing has already loaded the core editor.
mod advanced;
mod chips;
mod forwards;
mod model;
mod ordered_list;
mod sheet;
pub mod shot;
mod simple;
pub mod store;
#[cfg(test)]
mod tests;
mod windows_setup;
#[cfg(test)]
mod windows_setup_tests;

use crate::{
    bridge::Store,
    icons::icon,
    overview::arg,
    shortcuts::OpenEditor,
    theme::{Theme, ThemeColorName::*},
    ui,
};
pub(crate) use advanced::outcome_color;
use gpui_kit::{
    AnyView, App, Context, Div, Entity, Focusable, Window, base,
    base::input::{InputEvent, InputState},
    div,
    prelude::*,
    px,
};
use model::Input::*;
use model::*;
use rokan_app::{
    app::{App as Core, AppError, HostOpen, ModelId},
    deployments::{ActionPrompt, DeploymentAction, DeploymentOutcome, PromptAnswer, RevokeAction, RevokeStep},
    editor::{EditorField as Field, EditorSection as Section, *},
    i18n::t,
    icons::Icon as Glyph,
};
use std::sync::Arc;
use ui::{
    ButtonKind::{Primary, Secondary},
    ButtonState,
    ControlSize::*,
};

pub fn open(action: &OpenEditor, w: &mut Window, cx: &mut App) {
    let Some(root) = crate::sheet::root(w, cx) else { return };
    if let Some(sheet) = crate::sheet::top(root.read(cx)) {
        if let Ok(view) = sheet.clone().downcast::<Sheet>() {
            view.update(cx, |s, cx| s.cancel(Some(Next::Editor(action.clone())), w, cx))
        }
        return;
    }
    start(root.read(cx).store.clone(), action.clone(), None, w, cx)
}

pub(crate) fn keeps(view: AnyView, then: crate::sheet::Then, cx: &mut App) -> bool {
    view.downcast::<Sheet>().is_ok_and(|view| view.update(cx, |s, cx| s.keeps(then, cx)))
}

fn start(store: Entity<Store>, action: OpenEditor, shot: Option<crate::shot::ShotPage>, w: &mut Window, cx: &mut App) {
    let editor = store.read(cx).core().editor();
    let loading = editor.clone();
    let opened = async move {
        match action.id {
            Some(id) if action.duplicate => loading.duplicate(id).await,
            id => loading.open(id, action.group).await,
        }
    };
    let then = move |store, w: &mut Window, cx: &mut App| {
        if let Some(host) = action.address {
            editor.set_text(Field::Host, host)
        }
        if let Some(page) = shot {
            shot::seed(&editor, page)
        }
        present(store, shot, w, cx)
    };
    load(store, opened, then, w, cx)
}

fn failed(store: &Entity<Store>, error: AppError, cx: &mut App) {
    store.read(cx).overview.clone().update(cx, |a, cx| {
        a.error.show(error);
        cx.notify()
    })
}

fn load(
    store: Entity<Store>,
    opened: impl Future<Output = Result<(), AppError>> + 'static,
    then: impl FnOnce(Entity<Store>, &mut Window, &mut App) + 'static,
    w: &mut Window,
    cx: &mut App,
) {
    let gate = store.read(cx).features.editor.clone();
    if gate.read(cx).opening {
        return;
    }
    let core = store.read(cx).core().clone();
    let guard = crate::lock::Guard::new(store.read(cx));
    gate.update(cx, |g, cx| {
        g.opening = true;
        cx.spawn_in(w, async move |weak, cx| {
            let result = opened.await;
            let _ = cx.update(|w, cx| {
                let _ = weak.update(cx, |g, _| g.opening = false);
                if !guard.valid() || core.state().lock.locked {
                    return;
                }
                match result {
                    Ok(()) => then(store, w, cx),
                    Err(error) => failed(&store, error, cx),
                }
            });
        })
        .detach()
    })
}

fn present(store: Entity<Store>, shot: Option<crate::shot::ShotPage>, w: &mut Window, cx: &mut App) {
    let core = store.read(cx).core().clone();
    let snapshot = core.editor().state();
    if !snapshot.open {
        return;
    }
    let view = cx.new(|cx| Sheet::new(store, core, &snapshot, w, cx));
    if let Some(page) = shot {
        view.update(cx, |s, cx| shot::configure(s, page, w, cx))
    }
    crate::sheet::present(view.into(), w, cx);
}

pub(crate) fn watch(store: &Entity<Store>, w: &mut Window, cx: &mut Context<crate::shell::Shell>) {
    cx.observe_in(&store.read(cx).pulse(ModelId::Editor).clone(), w, |s, _, w, cx| {
        let store = s.store.read(cx);
        if crate::sheet::top(s).is_none() && !store.features.editor.read(cx).opening && store.core().editor().state().open {
            let store = s.store.clone();
            w.defer(cx, move |w, cx| present(store, None, w, cx))
        }
    })
    .detach();
}
