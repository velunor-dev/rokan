//! follow keeps the sheets of a feature like the keys its state asks for, from the lowest to the uppermost. A key that leaves
//! closes its sheet and those above it through close; one replaced in place by the next key goes at once.
//! close plays the exit of a view and of every sheet pushed above it: each one that shows a ui::Modal is marked leaving, its
//! Modal animates out and removes it when the exit ends, and one that shows none goes at once. follow uses
//! it whenever a key leaves, so whatever clears a sheet's store state, the user's cancel included, plays the exit.
//! close_now drops a view and those above it at once, only for a sheet follow replaces in place. remove drops only the
//! view itself and belongs to ui::Modal's lifecycle, which calls it when a sheet's exit animation ends; it is a no-op once
//! the view is gone, so a sheet replaced while it exits never takes its replacement along. dismiss clears the whole stack
//! and is kept for explicit dismiss-everything paths (hiding the window, quitting); desktop/clippy.toml limits close_now,
//! remove and dismiss.
//! ask is the one view of a question that differs from others only in its text and in what the answer runs. It goes on top of
//! whatever is open, so a page's question opens over a sheet or while the last one plays its exit. It is answered once: by the
//! button, or with no when it goes without one, as on lock, hiding, or once stands says that what it asks about is gone
//! (the page it was asked on, its session, its pane), which drops it at once. stands is asked again when any model changes
//! (Models), as those with a pulse of their own do not notify the Store. The answer follows the stack, not only the release
//! of the view: the last drawn frame keeps that alive, and a hidden window draws no other. Quitting removes the window, and
//! a question that is up then gets no answer.
//! top is the sheet that still takes input. One that close marked leaving no longer counts, so present and the editor open
//! while it plays its exit.
//! unsaved is the window-level rule for sheets that ask before discarding: closing, hiding or quitting the window asks the
//! same question the sheet's own close asks and goes on only on confirm. The connection editor is the only sheet with such
//! a check; every other sheet discards on its own close without asking, so the window treats it the same way.
use crate::{
    bridge::{Models, Store},
    shell::Shell,
    theme::Theme,
    ui,
};
use gpui_kit::{AnyView, App, Context, Entity, Window, base, prelude::*};
use rokan_app::app::BootScreen;

pub(crate) fn root(w: &Window, cx: &App) -> Option<Entity<Shell>> {
    w.root::<Shell>()
        .flatten()
        .or_else(|| w.root::<base::Root>().flatten()?.read(cx).view().clone().downcast::<Shell>().ok())
}
pub(crate) fn top(s: &Shell) -> Option<&AnyView> {
    s.sheet.iter().chain(s.underlays.iter().rev()).find(|v| !s.leaving.contains(&v.entity_id()))
}
pub fn present(view: AnyView, w: &mut Window, cx: &mut App) -> bool {
    if !root(w, cx).is_some_and(|s| top(s.read(cx)).is_none()) {
        return false;
    }
    push(view, w, cx)
}
pub(crate) fn can_push(s: &Shell, cx: &App) -> bool {
    s.importer.is_none() && s.quit.is_none() && matches!(s.store.read(cx).boot().screen, BootScreen::Shell | BootScreen::Welcome)
}
pub fn push(view: AnyView, w: &mut Window, cx: &mut App) -> bool {
    root(w, cx).is_some_and(|root| {
        root.update(cx, |s, cx| {
            if !can_push(s, cx) {
                return false;
            }
            s.leaving.retain(|v| *v != view.entity_id());
            if let Some(old) = s.sheet.replace(view) {
                s.underlays.push(old)
            }
            cx.notify();
            true
        })
    })
}
#[allow(clippy::disallowed_methods)]
pub fn close(id: gpui_kit::EntityId, w: &mut Window, cx: &mut App) {
    let Some(root) = root(w, cx) else { return };
    let s = root.read(cx);
    let views: Vec<_> = s.underlays.iter().chain(&s.sheet).map(|v| v.entity_id()).skip_while(|v| *v != id).collect();
    for view in views {
        if crate::ui::shows_dialog(view, cx) {
            root.update(cx, |s, cx| {
                if !s.leaving.contains(&view) {
                    s.leaving.push(view);
                    cx.notify()
                }
            });
            cx.notify(view)
        } else {
            remove(view, w, cx)
        }
    }
}
pub fn close_now(id: gpui_kit::EntityId, w: &mut Window, cx: &mut App) {
    if let Some(root) = root(w, cx) {
        root.update(cx, |s, cx| {
            if let Some(index) = s.underlays.iter().position(|v| v.entity_id() == id) {
                s.underlays.truncate(index)
            } else if s.sheet.as_ref().is_none_or(|v| v.entity_id() != id) {
                return;
            }
            s.sheet = s.underlays.pop();
            let Shell { underlays, sheet, leaving, .. } = s;
            leaving.retain(|id| underlays.iter().chain(&*sheet).any(|v| v.entity_id() == *id));
            cx.notify();
        })
    }
}
pub(crate) fn presented(id: gpui_kit::EntityId, w: &Window, cx: &App) -> bool {
    root(w, cx).is_some_and(|root| {
        let s = root.read(cx);
        s.underlays.iter().chain(&s.sheet).any(|v| v.entity_id() == id)
    })
}
pub(crate) fn leaving(id: gpui_kit::EntityId, w: &Window, cx: &App) -> bool {
    root(w, cx).is_some_and(|root| root.read(cx).leaving.contains(&id))
}
pub(crate) fn remove(id: gpui_kit::EntityId, w: &mut Window, cx: &mut App) {
    if let Some(root) = root(w, cx) {
        root.update(cx, |s, cx| {
            s.leaving.retain(|v| *v != id);
            if s.sheet.as_ref().is_some_and(|v| v.entity_id() == id) {
                s.sheet = s.underlays.pop()
            } else if let Some(index) = s.underlays.iter().position(|v| v.entity_id() == id) {
                s.underlays.remove(index);
            } else {
                return;
            }
            cx.notify()
        })
    }
}
pub(crate) type Then = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;
#[allow(clippy::disallowed_methods)]
pub(crate) fn follow<K: PartialEq>(
    stack: &mut Vec<(K, gpui_kit::EntityId)>,
    keys: Vec<K>,
    build: impl Fn(&K, &mut Window, &mut App) -> Option<AnyView>,
    w: &mut Window,
    cx: &mut App,
) -> bool {
    let kept = stack
        .iter()
        .zip(&keys)
        .take_while(|((key, id), other)| key == *other && presented(*id, w, cx))
        .count();
    if let Some((_, id)) = stack.get(kept) {
        if keys.len() > kept {
            close_now(*id, w, cx)
        } else {
            close(*id, w, cx)
        }
        stack.truncate(kept)
    }
    if !root(w, cx).is_some_and(|root| can_push(root.read(cx), cx)) {
        return false;
    }
    for key in keys.into_iter().skip(kept) {
        if let Some(view) = build(&key, w, cx) {
            let id = view.entity_id();
            if push(view, w, cx) {
                stack.push((key, id))
            }
        }
    }
    true
}
pub(crate) fn unsaved(then: Then, w: &Window, cx: &mut App) -> bool {
    let Some(root) = root(w, cx) else { return false };
    let s = root.read(cx);
    let views: Vec<_> = s.underlays.iter().chain(&s.sheet).cloned().collect();
    views.into_iter().any(|view| crate::editor::keeps(view, then.clone(), cx))
}
pub fn dismiss(w: &mut Window, cx: &mut App) {
    if let Some(root) = root(w, cx) {
        root.update(cx, |s, cx| {
            if s.sheet.take().is_some() {
                s.underlays.clear();
                s.leaving.clear();
                cx.notify()
            }
        })
    }
}
type Answer = Box<dyn FnOnce(bool, &mut Window, &mut App)>;
struct Question {
    store: Entity<Store>,
    dialog: Box<dyn Fn(&Theme) -> ui::ConfirmDialog>,
    stands: Box<dyn Fn(&Store) -> bool>,
    answer: Option<Answer>,
    content: gpui_kit::ScrollHandle,
}
pub fn ask(
    dialog: impl Fn(&Theme) -> ui::ConfirmDialog + 'static,
    stands: impl Fn(&Store) -> bool + 'static,
    answer: impl FnOnce(bool, &mut Window, &mut App) + 'static,
    w: &mut Window,
    cx: &mut App,
) {
    let Some(root) = root(w, cx) else { return };
    let store = root.read(cx).store.clone();
    let view = cx.new(|cx| {
        cx.observe_in(&store, w, |s: &mut Question, _, w, cx| s.check(w, cx)).detach();
        cx.subscribe_in(&store, w, |s: &mut Question, _, _: &Models, w, cx| s.check(w, cx)).detach();
        cx.observe_in(&root, w, |s: &mut Question, _, w, cx| {
            if !presented(cx.entity_id(), w, cx) {
                s.reply(false, w, cx)
            }
        })
        .detach();
        cx.on_release_in(w, |s, w, cx| s.reply(false, w, cx)).detach();
        Question {
            store,
            dialog: Box::new(dialog),
            stands: Box::new(stands),
            answer: Some(Box::new(answer)),
            content: gpui_kit::ScrollHandle::new(),
        }
    });
    push(view.into(), w, cx);
}
#[cfg(not(windows))]
pub(crate) fn asking(w: &Window, cx: &App) -> bool {
    let top = root(w, cx).and_then(|root| root.read(cx).sheet.clone());
    top.is_some_and(|view| view.downcast::<Question>().is_ok())
}
/// Answers what is still asked with no. A window that closes at once gives the questions no other chance.
#[cfg(not(windows))]
pub(crate) fn decline(w: &mut Window, cx: &mut App) {
    let Some(root) = root(w, cx) else { return };
    let s = root.read(cx);
    let views: Vec<_> = s.underlays.iter().chain(&s.sheet).cloned().collect();
    for question in views.into_iter().filter_map(|view| view.downcast::<Question>().ok()) {
        question.update(cx, |s, cx| s.reply(false, w, cx))
    }
}
impl Question {
    #[allow(clippy::disallowed_methods)]
    fn check(&self, w: &mut Window, cx: &mut Context<Self>) {
        if self.answer.is_some() && !(self.stands)(self.store.read(cx)) {
            remove(cx.entity_id(), w, cx)
        }
    }
    fn reply(&mut self, yes: bool, w: &mut Window, cx: &mut App) {
        if let Some(answer) = self.answer.take() {
            answer(yes, w, cx)
        }
    }
}
impl Render for Question {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.store.read(cx).theme();
        let room = ui::dialog_room(w, theme).height - gpui_kit::px(2. * theme.metrics.spacing[4]);
        let dialog = (self.dialog)(theme).life(ui::SheetLife::exiting(self.answer.is_none()));
        dialog.room(room, &self.content).build(
            theme,
            cx.listener(|s, yes: &bool, w, cx| {
                close(cx.entity_id(), w, cx);
                s.reply(*yes, w, cx)
            }),
        )
    }
}
