//! Mirrors FileTable.swift. Resolve menu actions against the captured listing and selection. A newer listing closes the
//! menu only with the next frame, so an item clicked before that checks the revision it was drawn for.
use super::*;
use gpui_kit::KeyDownEvent;
use rokan_app::{hosts::ColumnDef, settings::ColumnsEdit};
pub(crate) fn column_menu(store: &Entity<Store>, table: &'static str, defs: &[ColumnDef], cx: &App) -> Vec<ui::MenuItem> {
    let s = store.read(cx);
    let settings = s.core().settings();
    let cols = ui::table_layout::merge(defs, settings.table(table.into()).unwrap_or_default().columns);
    let change = |edit: ColumnsEdit| {
        let defs = defs.to_vec();
        let a = s.overview.clone();
        let settings = settings.clone();
        move |_: &mut Window, cx: &mut App| {
            let write = settings.edit_columns(table.into(), defs.clone(), edit.clone());
            a.update(cx, |s, cx| s.run(async move { write.wait().await }, cx))
        }
    };
    let mut items = vec![];
    for col in cols.into_iter().filter(|c| c.priority > 0) {
        items.push(ui::MenuItem::choice(
            col.title,
            col.visible,
            change(ColumnsEdit::Visible { id: col.id, on: !col.visible }),
        ))
    }
    items.push(ui::MenuItem::new(
        t("ui-columns-reset"),
        Icon::ArrowCounterClockwise,
        change(ColumnsEdit::Reset),
    ));
    items
}
fn key(store: &Entity<Store>, e: &KeyDownEvent, w: &mut Window, cx: &mut App) {
    let f = store.read(cx).features.files.clone();
    let k = &e.keystroke;
    let mods = k.modifiers;
    let stepped = f.update(cx, |s, cx| {
        let b = &s.browser;
        let next = ui::arrows(b.indexes.last().map(|i| *i as usize), b.snapshot.shown as usize)
            .many(b.indexes.len() > 1)
            .reveal(&s.scroll)
            .focus(&s.focus)
            .key(e, w, cx)?;
        s.select(vec![next as u32], cx);
        Some(())
    });
    if stepped.is_some() || !f.read(cx).focus.is_focused(w) {
        return;
    }
    let action = match k.key.as_str() {
        "enter" => FileAction::Open,
        "f2" => FileAction::Rename,
        "delete" => FileAction::Delete,
        "backspace" | "up" if k.key == "backspace" || mods.alt => {
            f.update(cx, |s, cx| s.navigate(model::Nav::Up, cx));
            return;
        }
        "a" if mods.secondary(cx) => {
            f.update(cx, |s, cx| {
                let n = s.browser.snapshot.shown;
                if n > 0 {
                    s.select((0..n).collect(), cx)
                }
            });
            return;
        }
        _ => return,
    };
    cx.stop_propagation();
    actions::perform(store, action, w, cx)
}
pub(crate) fn width(w: &Window, cx: &App) -> f32 {
    crate::sheet::root(w, cx)
        .and_then(|root| root.read(cx).dock().map(|d| d.read(cx).center_width(w, cx)))
        .unwrap_or_else(|| crate::frame::inner_size(w).width.into())
}
fn empty(files: &Entity<FilesStore>, theme: &Theme, cx: &App) -> Option<gpui_kit::Stateful<Div>> {
    let snap = &files.read(cx).browser.snapshot;
    if snap.status != FilesStatus::Ready || snap.shown > 0 {
        return None;
    }
    let filtered = snap.total > 0;
    let title = if filtered { "ui-files-no-match" } else { "ui-files-empty" };
    let files = files.clone();
    Some(
        ui::empty_state(None, t(title), None, theme)
            .debug_selector(move || title.into())
            .size_full()
            .gap(px(theme.metrics.spacing[2]))
            .when(filtered, |e| {
                e.child(
                    ui::button(t("ui-clear-filter"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                        .on_click(move |_, _, cx| files.update(cx, |s, cx| s.clear_filter(cx)))
                        .build(theme),
                )
            }),
    )
}
pub(super) fn list(store: Entity<Store>, files: Entity<FilesStore>, w: &Window, cx: &App) -> Div {
    let f = files.read(cx);
    let snap = &f.browser.snapshot;
    let t0 = store.read(cx).theme();
    let m = &t0.metrics;
    let settings = f.core.settings();
    let cols = ui::table_layout::merge(&snap.columns, settings.table("files".into()).unwrap_or_default().columns);
    let cols = ui::table_layout::fit(&cols, width(w, cx), m.scale);
    let mut head = div()
        .flex()
        .h(px(m.h28))
        .flex_none()
        .map(|row| ui::row_rule(row, t0))
        .border_t(px(m.separator))
        .items_center()
        .text_color(t0.color(TextTertiary))
        .text_size(px(m.caption));
    for col in &cols {
        let id = col.id.clone();
        if id == "actions" {
            head = head.child(div().flex_none().w(px(col.width)));
            continue;
        }
        let asc = snap.sort.column != id || !snap.sort.ascending;
        let owner = files.clone();
        let help = match id.as_str() {
            "mode" => Some("ui-tip-col-mode"),
            "owner" => Some("ui-tip-col-owner"),
            _ => None,
        };
        let button = ui::control(gpui_kit::SharedString::from(format!("files-sort-{id}")), col.title.clone(), t0)
            .disabled(!col.sortable)
            .w(px(col.width))
            .flex_none()
            .map(|d| if id == "size" { d.justify_end() } else { d.justify_start() })
            .px(px(m.spacing[1]))
            .child(col.title.clone())
            .when(snap.sort.column == id, |e| {
                e.child(icon(
                    if asc { Icon::CaretDown } else { Icon::CaretUp },
                    px(m.icon_small),
                    t0.color(TextSecondary),
                ))
            })
            .on_click(move |_, _, cx| {
                owner.update(cx, |s, cx| {
                    let model = s.core.files();
                    let id = id.clone();
                    s.run(async move { model.set_sort(id, asc).await }, cx)
                })
            });
        head = match help {
            Some(help) => head.child(ui::tooltip(help, t(help), button, t0).flex_none()),
            None => head.child(button),
        }
    }
    let head = ui::menu(column_menu(&store, "files", &snap.columns, cx)).over("files-columns", head, t0);
    let scroll = f.scroll.clone();
    let focus = f.focus.clone();
    let count = snap.shown as usize;
    let keyboard = store.clone();
    let empty = empty(&files, t0, cx);
    div().flex().flex_col().flex_1().min_h_0().child(head).child(
        ui::context_list(div().id("files-table").debug_selector(|| "files-table".into()), &focus, {
            let files = files.clone();
            move |_, cx| {
                files.update(cx, |s, cx| {
                    if let Some(&last) = s.browser.indexes.last() {
                        ui::list_nav::Reveal::reveal(&s.scroll, last as usize);
                        s.menu_anchor = Some(last);
                        cx.notify()
                    }
                })
            }
        })
        .flex_1()
        .min_h_0()
        .on_key_down({
            let keyboard = keyboard.clone();
            move |e, w, cx| key(&keyboard, e, w, cx)
        })
        .on_action(move |_: &gpui_kit::base::input::Copy, w, cx| {
            let f = keyboard.read(cx).features.files.read(cx);
            if f.focus.is_focused(w) && f.browser.selection.len() == 1 {
                actions::perform(&keyboard, FileAction::CopyPath, w, cx)
            } else {
                cx.propagate()
            }
        })
        .child(match empty {
            Some(empty) => empty.into_any_element(),
            None => ui::uniform_list("file-rows", count, move |range, _, cx| {
                let f = files.read(cx);
                let theme = store.read(cx).theme();
                f.rendered.set(range.clone());
                range.map(|i| cells::row(i as u32, f, &store, &cols, theme)).collect()
            })
            .handle(&scroll)
            .size_full()
            .into_any_element(),
        }),
    )
}
pub(super) fn menu(store: &Entity<Store>, w: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let files = store.read(cx).features.files.clone();
    let state = files.read(cx).menu.clone();
    let open = state.as_ref().is_some_and(|(_, flag)| *flag.read(cx));
    let sample = ui::motion::menu(&"files-context-motion".into(), open, store.read(cx).theme().motion, w, cx);
    if !open && sample.opacity == 0. {
        return None;
    }
    let (at, flag) = state?;
    let f = files.read(cx);
    let p = f.browser.place.as_ref()?;
    let rows = &f.browser.selection;
    let revision = f.browser.snapshot.revision;
    let mut items = vec![];
    for item in f.core.files().menu(p.session.clone(), p.dir.clone(), p.visit, rows.clone()) {
        let owner = store.clone();
        let place = p.clone();
        let selection = rows.clone();
        let mut entry = ui::MenuItem::new(t(actions::label(item.action)), rokan_app::files::file_action_icon(item.action), move |w, cx| {
            let b = &owner.read(cx).features.files.read(cx).browser;
            if b.place.as_ref() == Some(&place) && b.snapshot.revision == revision && b.selection == selection {
                actions::perform(&owner, item.action, w, cx)
            }
        })
        .disabled(!item.enabled);
        entry.destructive = rokan_app::files::file_action_destructive(item.action);
        items.push(entry)
    }
    let theme = store.read(cx).theme();
    Some(
        gpui_kit::anchored()
            .position(at)
            .snap_to_window()
            .child(ui::menu(items).controlled("files-context".into(), flag, sample, theme))
            .into_any_element(),
    )
}
