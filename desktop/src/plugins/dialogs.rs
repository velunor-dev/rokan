//! The dialogs of the plugins stand over any page. They follow what the core asks for, outside the shell's own observer, so
//! that the stack can change the shell. A dialog keeps its content while it closes; until then it takes every change of its
//! own ticket, as hosts, versions and the countdown change it in place.
//! Closing one never stops what it started.
use super::*;
use crate::{sheet, shell::Shell};
use files::{Reader, Source};

#[derive(Clone, Copy, PartialEq)]
enum Key {
    Review(u64),
    Files(u64),
}

pub(super) fn ticket(dialog: &Option<PluginsDialog>) -> Option<u64> {
    Some(match dialog.as_ref()? {
        PluginsDialog::Install { confirm } => confirm.confirm.ticket,
        PluginsDialog::Files { files } => files.ticket,
        PluginsDialog::Remove { ticket, .. } | PluginsDialog::Refused { ticket, .. } => *ticket,
    })
}

pub(crate) fn observe(root: &Entity<Store>, w: &mut Window, cx: &mut Context<Shell>) {
    let stack = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    cx.observe_in(&root.read(cx).features.plugins.clone(), w, move |_, store, w, cx| {
        let stack = stack.clone();
        w.defer(cx, move |w, cx| {
            let keys = keys(store.read(cx));
            sheet::follow(&mut stack.borrow_mut(), keys, |key, w, cx| build(key, &store, w, cx), w, cx);
        })
    })
    .detach()
}

fn keys(s: &PluginsStore) -> Vec<Key> {
    let Some(ticket) = ticket(&s.dialog) else { return vec![] };
    if matches!(s.dialog, Some(PluginsDialog::Files { .. })) {
        return vec![Key::Files(ticket)];
    }
    [Key::Review(ticket)].into_iter().chain(s.reading.map(|_| Key::Files(ticket))).collect()
}

pub(crate) fn hide(store: &Entity<PluginsStore>, cx: &mut App) {
    store.update(cx, |s, cx| {
        if let Some(ticket) = ticket(&s.dialog) {
            s.model.close(ticket);
            s.update(cx)
        }
    })
}

fn build(key: &Key, store: &Entity<PluginsStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    let s = store.read(cx);
    let dialog = s.dialog.clone()?;
    match *key {
        Key::Review(_) => Some(install::view(store, dialog, cx)),
        Key::Files(ticket) => {
            let (files, index, over) = match dialog {
                PluginsDialog::Install { confirm } => (confirm.confirm.files, s.reading?, true),
                PluginsDialog::Files { files } => (files, 0, false),
                _ => return None,
            };
            let (model, shown, close) = (s.model.clone(), store.clone(), store.clone());
            let source = Source {
                read: Arc::new(move |index, offset| model.file(ticket, index, offset, files::BLOCK)),
                stands: Box::new(move |cx| self::ticket(&shown.read(cx).dialog) == Some(ticket)),
                close: std::rc::Rc::new(move |cx| {
                    close.update(cx, |s, cx| {
                        if over {
                            s.reading = None;
                            cx.notify()
                        } else {
                            s.model.close(ticket)
                        }
                    })
                }),
            };
            Some(Reader::view(files, index, source, w, cx))
        }
    }
}

pub(crate) fn sheet_width(w: &Window, t: &Theme, target: f32) -> f32 {
    (target * t.metrics.scale).min(f32::from(crate::frame::inner_size(w).width) - 2. * t.metrics.spacing[3])
}

pub(crate) fn sheet_height(w: &Window, t: &Theme) -> f32 {
    f32::from(crate::frame::inner_size(w).height) - t.metrics.spacing[4] * 4.
}

pub(crate) fn refusal(title: &str, message: &str, raw: Option<&String>, action: String, w: &Window, theme: &Theme) -> ui::ConfirmDialog {
    let m = &theme.metrics;
    let dialog = ui::confirm_dialog(title.to_owned(), message.to_owned(), action, false).single();
    let Some(raw) = raw else { return dialog };
    dialog.detail(
        div().child(ui::scroll(
            "refusal",
            div()
                .max_h(px(sheet_height(w, theme) - m.h44 * 5.))
                .font_family(theme.terminal_family.clone())
                .text_size(px(m.caption))
                .child(base::SelectableText::new("refusal-text", raw.clone())),
            ui::ScrollAxis::Vertical,
        )),
    )
}
