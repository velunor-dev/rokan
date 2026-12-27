//! The built-in editor for remote text files, one window per file. What it does follows the Mac's Document views.
//!
//! The windows belong to the process, not to `Shell`: `sheet::root` is `None` here, so dialogs and panels are drawn by the
//! window itself, and what the shell answers (lock, quit, settings, zoom) is passed on to the main window. A file that is
//! open already brings its window forward. The core closes the document when the view goes.
//! The keys live in the `Document` context and win over the shell's, which have none. Their actions stay out of the
//! `rokan` namespace, as the shell drops that one when it binds changed shortcuts.
//! shortcut: a window opens in the size of the last one, until the app ends; keep it along with the main window's.
mod find;
mod highlight;
pub(crate) mod shot;
#[cfg(test)]
mod tests;
mod text;
mod window;

use crate::bridge::Store;
use gpui_kit::{
    Action, AnyWindowHandle, App, AppContext as _, Bounds, Entity, Global, KeyBinding, KeyBindingContextPredicate, Pixels, Size, TitlebarOptions, Window,
    WindowBounds, WindowDecorations, WindowOptions, base, point, px,
};
use rokan_app::{app::AppError, files::FilesPlace};
use std::{collections::HashMap, rc::Rc};
use window::DocumentWindow;

gpui_kit::actions!(document, [Save, Find, Replace, Next, Previous, GoTo, Close, ClosePanel]);

#[derive(Default)]
struct Windows(HashMap<u64, Option<AnyWindowHandle>>, Option<Size<Pixels>>);
impl Global for Windows {}

pub(crate) fn root(w: &Window, cx: &App) -> Option<Entity<DocumentWindow>> {
    w.root::<base::Root>().flatten()?.read(cx).view().clone().downcast().ok()
}

pub(crate) fn open(place: FilesPlace, row: String, store: Entity<Store>, cx: &mut App) -> Result<(), AppError> {
    if !cx.has_global::<Windows>() {
        cx.set_global(Windows::default());
        bind(cx);
    }
    let document = store.read(cx).core().documents().open(place.clone(), row.clone())?;
    let id = document.id();
    let windows = &mut cx.global_mut::<Windows>().0;
    if let Some(window) = windows.get(&id).copied() {
        if let Some(window) = window {
            let _ = window.update(cx, |_, w, _| w.activate_window());
        }
        return Ok(());
    }
    let step = px(30. * (windows.len() % 8) as f32);
    windows.insert(id, None);
    let size_now = cx.global::<Windows>().1.unwrap_or(crate::frame::outer_size(900., 640.));
    let bounds = Bounds::centered(None, size_now, cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds + point(step, step))),
        titlebar: Some(TitlebarOptions {
            title: Some(document.state().name.into()),
            appears_transparent: true,
            ..Default::default()
        }),
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        app_id: cfg!(target_os = "linux").then(|| crate::launch::APP_ID.into()),
        window_min_size: Some(crate::frame::outer_size(480., 320.)),
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    };
    let opened = gpui_kit::open_window(options, cx, {
        let document = document.clone();
        move |w, cx| {
            cx.global_mut::<Windows>().0.insert(id, Some(w.window_handle()));
            cx.new(|cx| DocumentWindow::new(document, (place, row), store, w, cx))
        }
    });
    cx.spawn(async move |cx| {
        if let Err(error) = opened.await {
            eprintln!("document window: {error:#}");
            cx.update(|cx| {
                cx.global_mut::<Windows>().0.remove(&id);
                document.close()
            })
        }
    })
    .detach();
    Ok(())
}

fn bind(cx: &mut App) {
    let context = Rc::new(KeyBindingContextPredicate::parse("Document").unwrap());
    let keys: [(&str, Box<dyn Action>); 8] = [
        ("secondary-s", Box::new(Save)),
        ("secondary-f", Box::new(Find)),
        ("secondary-h", Box::new(Replace)),
        ("f3", Box::new(Next)),
        ("shift-f3", Box::new(Previous)),
        ("secondary-g", Box::new(GoTo)),
        ("secondary-w", Box::new(Close)),
        ("escape", Box::new(ClosePanel)),
    ];
    let bindings = keys.map(|(keys, action)| KeyBinding::load(keys, action, Some(context.clone()), false, None, cx).unwrap());
    cx.bind_keys(bindings)
}
