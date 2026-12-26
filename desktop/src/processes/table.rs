//! Mirrors RokanViews/Processes/ProcessTable.swift. Core holds the displayed order during selection.
//! Row actions capture the published identity. Do not expose command arguments through copy actions.
use super::*;
use panel::Panel;
use rokan_app::settings::ColumnsEdit;
use ui::table_layout::Column;

pub fn chooser(cols: &[Column], cx: &Context<Panel>) -> ui::Menu {
    let visible = cols.iter().filter(|c| c.visible).count();
    let mut items = cols
        .iter()
        .map(|c| {
            let id = c.id.clone();
            let on = !c.visible;
            let panel = cx.entity();
            ui::MenuItem::choice(c.title.clone(), c.visible, move |_, cx| {
                panel.update(cx, |p, cx| p.edit(ColumnsEdit::Visible { id: id.clone(), on }, cx))
            })
            .disabled(!on && (visible == 1 || c.priority == 0))
        })
        .collect::<Vec<_>>();
    let panel = cx.entity();
    items.push(ui::MenuItem::new(t("ui-columns-reset"), Glyph::ArrowCounterClockwise, move |_, cx| {
        panel.update(cx, |p, cx| p.edit(ColumnsEdit::Reset, cx))
    }));
    ui::menu(items)
}
pub fn listing(cols: Vec<Column>, chooser: ui::Menu, root: &Entity<Store>, cx: &Context<Panel>) -> impl IntoElement + use<> {
    let panel = cx.entity();

    let s = root.read(cx);
    let theme = s.theme();
    let scale = theme.metrics.scale;
    let snap = &s.features.processes.read(cx).snapshot;
    let version = snap.version;
    let width = cols.iter().map(|c| c.width).sum::<f32>();
    let current = cols.iter().position(|c| c.id == snap.sort.column).map(|column| ui::Sort {
        column,
        descending: !snap.sort.ascending,
    });
    let columns = cols
        .iter()
        .map(|c| {
            let mut col = ui::Column::new(c.title.clone(), c.width / scale).min_width(c.min as f32);
            col.sortable = c.sortable;
            col.help(
                match c.id.as_str() {
                    "pid" => Some("ui-tip-col-pid"),
                    "threads" => Some("ui-tip-col-threads"),
                    "state" => Some("ui-tip-col-state"),
                    "command" => Some("ui-tip-col-command"),
                    _ => None,
                }
                .map(t),
            )
        })
        .collect();
    let ids = std::rc::Rc::new(cols.into_iter().map(|c| c.id).collect::<Vec<_>>());
    let sort = ids.clone();
    let resize = ids.clone();
    let root = root.clone();
    let table = ui::table(columns, snap.shown as usize, move |index, columns, _, cx| {
        let s = root.read(cx);
        let store = s.features.processes.read(cx);
        let theme = s.theme();
        let content = if store.snapshot.version != version {
            None
        } else {
            store.with_row(index as u32, |row| {
                let selected = store.snapshot.selection.as_ref() == Some(&row.id);
                let model = s.core().processes();
                let id = row.id.clone();
                let button = ui::control("process", format!("{} {}", row.name, row.pid), theme)
                    .w_full()
                    .h(px(theme.metrics.h32))
                    .map(|row| ui::row_rule(row, theme))
                    .justify_start();
                let button = ui::selectable(button, selected, ui::RowKind::Table, theme)
                    .on_click(move |event, _, cx| {
                        cx.stop_propagation();
                        let clear = clear_process_selection(true, selected, event.modifiers().secondary(cx));
                        model.select((!clear).then(|| id.clone()))
                    })
                    .children(ids.iter().zip(columns).map(|(key, col)| {
                        let text = match key.as_str() {
                            "cpu" => {
                                return monitor::process_usage(if row.cpu.is_empty() { "—" } else { &row.cpu }, row.cpu_permille, col.width / scale, theme);
                            }
                            "memory" => return monitor::process_usage(&row.memory, row.memory_permille.map(u32::from), col.width / scale, theme),
                            "name" => row.name.clone(),
                            "pid" => row.pid.to_string(),
                            "user" => row.user.clone(),
                            "threads" => row.threads.clone(),
                            "state" => row.state.clone(),
                            _ => row.command.clone(),
                        };
                        div()
                            .flex_none()
                            .w(px(col.width))
                            .when(key == "name", |e| {
                                let pid = row.pid;
                                e.debug_selector(move || format!("process-name-{pid}"))
                            })
                            .px(px(theme.metrics.spacing[1]))
                            .truncate()
                            .when(matches!(key.as_str(), "pid" | "threads"), |e| e.text_right())
                            .when(key == "command", |e| e.font_family(theme.terminal_family.clone()))
                            .when(key != "name", |e| e.text_color(theme.color(TextSecondary)))
                            .child(text)
                    }));
                let items = actions::menu(&panel, row, cx);
                let trigger = button;
                let end = items.first().map(|item| item.action.clone());
                let row = div().id(row.id.clone()).on_key_down(move |event, w, cx| {
                    if event.keystroke.key == "delete"
                        && let Some(action) = &end
                    {
                        cx.stop_propagation();
                        action(w, cx)
                    }
                });
                if items.is_empty() {
                    row.child(trigger)
                } else {
                    row.child(ui::menu(items).context("process-actions", trigger, theme))
                }
            })
        };
        content.unwrap_or_else(|| div().id(("missing", index)))
    })
    .sort(
        current,
        cx.listener(move |s, change: &ui::Sort, _, cx| {
            let model = s.root.read(cx).core().processes();
            let column = sort[change.column].clone();
            let ascending = !change.descending;
            s.run(async move { model.set_sort(column, ascending).await }, cx)
        }),
    )
    .on_resize(cx.listener(move |s, &(idx, w): &(usize, f32), _, cx| {
        s.edit(
            ColumnsEdit::Arrange {
                order: vec![],
                resized: [(resize[idx].clone(), w.round() as u32)].into(),
            },
            cx,
        )
    }))
    .on_empty_click(cx.listener(|panel, _, _, cx| panel.root.read(cx).core().processes().select(None)))
    .header_menu(chooser)
    .build("processes-table", theme);
    ui::scroll("process-scroll", div().flex_1().min_h_0(), ui::ScrollAxis::Horizontal).child(
        div()
            .id("process-body")
            .min_w_full()
            .w(px(width))
            .h_full()
            .on_key_down(cx.listener(|panel, event: &gpui_kit::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    panel.root.read(cx).core().processes().select(None)
                }
            }))
            .child(table),
    )
}
