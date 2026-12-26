//! Mirrors TransferTable.swift. Collapsed sections still consume their full source range.
use super::*;
struct Run {
    header: usize,
    offset: u32,
    section: TransferSection,
    fade: ui::motion::Expansion,
}
pub(super) fn key(owner: &Entity<TransfersStore>, list: TransferList, k: &str, cx: &mut App) {
    let tr = owner.read(cx);
    let m = tr.model.clone();
    if k == "right" {
        m.expand();
        return;
    }
    let Some(id) = tr.header.selected.clone() else { return };
    let Some(r) = m.row(id.clone()) else { return };
    match k {
        "enter" => {
            if let Some(a) = r.primary {
                actions::perform(owner, &id, a, cx)
            }
        }
        "delete" => actions::perform(owner, &id, TransferAction::Remove, cx),
        "left" => {
            let head = if list == TransferList::Page { &tr.header.page } else { &tr.header.panel };
            if let Some(mut index) = head.selected_index {
                for sec in &head.sections {
                    if index < sec.count {
                        if !tr.header.collapsed.contains(&sec.group) {
                            m.toggle(sec.group)
                        }
                        break;
                    }
                    index -= sec.count
                }
            }
        }
        _ => {}
    }
}
pub(super) fn list(store: &Entity<Store>, list: TransferList, fade: Vec<ui::motion::Expansion>, w: &Window, cx: &App) -> impl IntoElement {
    let s = store.read(cx);
    let theme = s.theme();
    let m = &theme.metrics;
    let owner = s.features.transfers.clone();
    let tr = owner.read(cx);
    let h = &tr.header;
    let (name, head) = if list == TransferList::Page {
        ("transfers", &h.page)
    } else {
        ("transfers-panel", &h.panel)
    };
    let (mut count, mut offset) = (0, 0);
    let runs: Vec<_> = head
        .sections
        .iter()
        .zip(fade)
        .map(|(section, fade)| {
            let visible = if h.collapsed.contains(&section.group) && !fade.shown() {
                0
            } else {
                section.count as usize
            };
            let run = Run {
                header: count,
                offset,
                section: section.clone(),
                fade,
            };
            count += 1 + visible;
            offset += section.count;
            run
        })
        .collect();
    let cols = ui::table_layout::merge(&h.columns, s.core().settings().table(name.into()).unwrap_or_default().columns);
    let width = crate::files::table::width(w, cx);
    let cols = ui::table_layout::fit(&cols, width, m.scale);
    let mut header = div()
        .flex()
        .items_center()
        .h(px(m.h28))
        .map(|row| ui::row_rule(row, theme))
        .border_t(px(m.separator))
        .text_size(px(m.caption))
        .text_color(theme.color(TextSecondary));
    for c in &cols {
        let id = c.id.clone();
        if matches!(id.as_str(), "direction" | "actions") {
            header = header.child(div().flex_none().w(px(c.width)));
            continue;
        }
        let f = owner.clone();
        let active = head.sort.as_ref().filter(|s| s.column == id);
        let current = head.sort.clone();
        header = header.child(
            ui::control(gpui_kit::SharedString::from(format!("transfer-sort-{id}")), c.title.clone(), theme)
                .disabled(!c.sortable)
                .w(px(c.width))
                .flex_none()
                .px(px(m.spacing[1]))
                .justify_start()
                .child(c.title.clone())
                .when_some(active, |e, sort| {
                    e.child(icon(
                        if sort.ascending { Icon::CaretUp } else { Icon::CaretDown },
                        px(m.icon_small),
                        theme.color(TextSecondary),
                    ))
                })
                .on_click(move |_, _, cx| {
                    let sort = next_transfer_sort(current.clone(), id.clone());
                    let ascending = sort.as_ref().is_none_or(|s| s.ascending);
                    f.update(cx, |s, cx| {
                        let model = s.model.clone();
                        s.run(async move { model.set_sort(list, sort.map(|s| s.column), ascending).await }, cx)
                    })
                }),
        )
    }
    let menu = ui::menu(crate::files::table::column_menu(store, name, &h.columns, cx));
    let header = menu.over("transfer-columns", header, theme);
    let store = store.clone();
    let keys = owner.clone();
    let focus = tr.focus[list as usize].clone();
    let (owns, copies) = (focus.clone(), focus.clone());
    let carried = head.selected_index.is_some_and(|i| {
        runs.iter()
            .any(|r| (r.offset..r.offset + r.section.count).contains(&i) && !h.collapsed.contains(&r.section.group))
    });
    ui::list_nav::roving(
        div().id(name).flex().flex_col().flex_1().min_h_0(),
        &focus,
        carried,
        ui::RowKind::Table,
        t("ui-nav-transfers"),
    )
    .on_key_down({
        let keys = keys.clone();
        move |e, w, cx| {
            if owns.owns(w) {
                key(&keys, list, &e.keystroke.key, cx)
            }
        }
    })
    .on_action(move |_: &gpui_kit::base::input::Copy, w, cx| match keys.read(cx).header.selected.clone() {
        Some(id) if copies.owns(w) => actions::perform(&keys, &id, TransferAction::CopyRemotePath, cx),
        _ => cx.propagate(),
    })
    .child(header)
    .child(
        ui::uniform_list("transfer-rows", count, move |range, w, cx| {
            let theme = store.read(cx).theme();
            let tr = owner.read(cx);
            range
                .map(|i| {
                    let run = &runs[runs.partition_point(|r| r.header <= i) - 1];
                    let mut row = div().h(px(theme.metrics.h32));
                    if run.header == i {
                        let group = run.section.group;
                        let model = tr.model.clone();
                        row = row.debug_selector(|| "transfer-group".into()).child(
                            ui::disclosure(
                                ("transfer-toggle", group as usize),
                                run.section.title.clone(),
                                !tr.header.collapsed.contains(&group),
                            )
                            .caret(theme.metrics.icon_small, TextSecondary)
                            .build(theme)
                            .size_full()
                            .justify_start()
                            .px(px(theme.metrics.spacing[1]))
                            .gap(px(theme.metrics.spacing[1]))
                            .bg(theme.color(Panel))
                            .map(|row| ui::row_rule(row, theme))
                            .text_size(px(theme.metrics.caption))
                            .text_color(theme.color(TextSecondary))
                            .child(format!("{} {}", run.section.title, run.section.count))
                            .on_click(move |_, _, _| model.toggle(group)),
                        )
                    } else if let Some((line, id)) = tr.row(Some(list), run.offset + (i - run.header - 1) as u32, |r| {
                        let selected = tr.header.selected.as_ref() == Some(&r.id);
                        (cells::row(&owner, r, &cols, theme, (selected, &tr.focus[list as usize]), w), r.id.clone())
                    }) {
                        let row = row.opacity(run.fade.progress).child(line);
                        return run.fade.body(gpui_kit::SharedString::from(id), row).into_any_element();
                    }
                    row.into_any_element()
                })
                .collect()
        })
        .min_h_0()
        .flex_1(),
    )
}
