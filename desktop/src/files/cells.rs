//! Mirrors FileCells.swift. Build the session's menu only when requested.
use super::*;
use gpui_kit::{MouseButton, SharedString};
pub(super) fn row(i: u32, f: &FilesStore, store: &Entity<Store>, cols: &[ui::table_layout::Column], theme: &Theme) -> Div {
    let m = &theme.metrics;
    f.row(i, |r| {
        let rev = f.browser.snapshot.revision;
        let selected = f.browser.indexes.binary_search(&i).is_ok();
        let opening = f.browser.snapshot.opening.as_ref().is_some_and(|o| o.row.as_ref() == Some(&r.id));
        let line = div()
            .id(SharedString::from(r.id.clone()))
            .aria_label(r.name.clone())
            .flex()
            .items_center()
            .child(ui::RowHover)
            .map(|row| ui::row_rule(row, theme))
            .size_full();
        let mut line = ui::selectable(line, selected, ui::RowKind::Table, theme);
        for c in cols {
            let mut cell = div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .w(px(c.width))
                .px(px(m.spacing[1]))
                .truncate();
            let text = match c.id.as_str() {
                "name" => {
                    let glyph = match r.kind {
                        FileKind::Folder => Icon::Folder,
                        FileKind::Link => Icon::Link,
                        FileKind::File => Icon::File,
                        FileKind::Other => Icon::Question,
                    };
                    cell = cell.child(if opening {
                        toolbar::turning("files-row-opening", theme)
                    } else {
                        icon(glyph, px(m.icon_small), theme.color(TextSecondary)).into_any_element()
                    });
                    &r.name
                }
                "size" => {
                    cell = cell.justify_end();
                    &r.size_text
                }
                "modified" => &r.modified_text,
                "mode" => {
                    cell = cell.font_family(theme.terminal_family.clone());
                    &r.mode_text
                }
                "owner" => &r.owner,
                _ => {
                    let actions: &[(FileAction, Icon)] = match r.kind {
                        FileKind::Folder => &[(FileAction::Open, Icon::Folder), (FileAction::Move, Icon::DotsThree)],
                        FileKind::File => &[(FileAction::Open, Icon::PencilSimple), (FileAction::Download, Icon::TrayArrowDown)],
                        FileKind::Link => &[(FileAction::Download, Icon::TrayArrowDown)],
                        _ => &[],
                    };
                    if r.usable && f.browser.snapshot.actionable {
                        for &(a, g) in actions {
                            let owner = store.clone();
                            cell = cell.child(
                                ui::icon_button(
                                    t(match g {
                                        Icon::PencilSimple => "ui-files-edit",
                                        Icon::DotsThree => "ui-more",
                                        _ => actions::label(a),
                                    }),
                                    g,
                                    ui::IconButtonSize::Inline,
                                )
                                .on_click(move |e, w, cx| {
                                    cx.stop_propagation();
                                    let f = owner.read(cx).features.files.clone();
                                    f.update(cx, |s, cx| {
                                        if s.browser.snapshot.revision != rev {
                                            return;
                                        }
                                        s.select(vec![i], cx);
                                        if g == Icon::DotsThree {
                                            s.menu = Some((e.position(), cx.new(|_| true)));
                                            cx.notify()
                                        } else {
                                            s.act(a, owner.clone(), w, cx)
                                        }
                                    })
                                })
                                .build(theme),
                            );
                        }
                        line = line.child(ui::row_actions(cell.gap_0().justify_end(), selected, theme));
                        continue;
                    }
                    line = line.child(cell);
                    continue;
                }
            };
            line = line.child(cell.child(div().min_w_0().truncate().child(text.to_owned())))
        }
        let left = store.clone();
        let right = store.clone();
        let double = store.clone();

        let (hovered, id) = (store.clone(), r.id.clone());
        line = line
            .on_hover(move |over, _, cx| hovered.read(cx).features.files.clone().update(cx, |s, _| s.point(&id, *over)))
            .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                left.read(cx).features.files.clone().update(cx, |s, cx| {
                    if s.browser.snapshot.revision != rev {
                        return;
                    }
                    s.focus.focus(w, cx);
                    let mut picks = s.browser.indexes.clone();
                    if e.modifiers.secondary(cx) {
                        if let Ok(at) = picks.binary_search(&i) {
                            picks.remove(at);
                        } else {
                            picks.push(i)
                        }
                    } else if e.modifiers.shift {
                        let start = picks.first().copied().unwrap_or(i);
                        picks = (i.min(start)..=i.max(start)).collect()
                    } else {
                        picks = vec![i]
                    }
                    s.select(picks, cx)
                })
            })
            .on_click(move |e, w, cx| {
                if e.click_count() == 2 {
                    actions::perform(&double, FileAction::Open, w, cx)
                }
            })
            .when(f.menu_anchor == Some(i), |line| {
                let owner = store.clone();
                line.relative().child(ui::context_anchor(move |at, _, cx| {
                    owner.read(cx).features.files.clone().update(cx, |s, cx| {
                        s.menu_anchor = None;
                        s.menu = Some((at, cx.new(|_| true)));
                        cx.notify()
                    })
                }))
            });
        line = ui::context_area(line, move |opening, w, cx| {
            right.read(cx).features.files.clone().update(cx, |s, cx| {
                if s.browser.snapshot.revision != rev {
                    return;
                }
                if !selected {
                    s.select(vec![i], cx)
                }
                match opening {
                    ui::Opening::Pointer(at) => {
                        s.focus.focus(w, cx);
                        s.menu = Some((at, cx.new(|_| true)))
                    }
                    ui::Opening::Keyboard => s.menu_anchor = Some(i),
                }
                cx.notify()
            })
        });
        if f.browser.snapshot.actionable && r.kind == FileKind::Folder && r.usable {
            let owner = store.clone();
            let id = r.id.clone();
            line = line.on_drop::<gpui_kit::ExternalPaths>(move |paths, _, cx| {
                cx.stop_propagation();
                let f = owner.read(cx).features.files.clone();
                actions::drop_paths(&f, paths, Some(id.clone()), cx)
            })
        }
        line
    })
    .map_or_else(|| div().h(px(m.h32)), |line| div().h(px(m.h32)).child(line))
}
