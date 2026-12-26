//! Mirrors RokanViews/Containers/ContainerTable.swift. Use stable published IDs for commands.
//! The header is one tab stop, so that the menu of its columns opens from the keyboard too.
use super::*;
use ContainerAction::*;
use ResourceRow::*;

use page::Page;
pub fn titles(tab: Tab) -> Vec<String> {
    match tab {
        Tab::Containers => vec![
            t("ui-container-name"),
            t("ui-container-image"),
            t("ui-container-status"),
            "CPU".into(),
            t("ui-container-memory"),
            t("ui-container-ports"),
            t("ui-container-uptime"),
        ],
        Tab::Images => vec![
            t("ui-container-repo"),
            "ID".into(),
            t("ui-container-size"),
            t("ui-container-created"),
            t("ui-container-use"),
        ],
        Tab::Volumes => vec![
            t("ui-container-name"),
            t("ui-container-driver"),
            t("ui-container-mounted"),
            t("ui-container-size"),
        ],
        Tab::Networks => vec![
            t("ui-container-name"),
            t("ui-container-driver"),
            t("ui-container-subnet"),
            t("ui-container-attached"),
        ],
    }
}
fn active(r: &ResourceRow) -> bool {
    match r {
        Container(v) => v.running,
        Image(i) => i.disabled_reason.is_some(),
        Volume(v) => !v.mounts.is_empty(),
        Network(n) => !n.addresses.is_empty(),
    }
}
fn menu_item(model: &Arc<Containers>, target: Option<&str>, option: ContainerMenuItem) -> ui::MenuItem {
    let model = model.clone();
    let target = target.map(str::to_owned);
    let mut item = ui::MenuItem::new(option.title, option.icon, move |w, cx| {
        let Some(id) = &target else { return };
        match option.command {
            ContainerCommand::Request { action } => model.request_action(id.clone(), action),
            ContainerCommand::Enter => enter(&model, model.enter(id.clone()), w, cx),
            ContainerCommand::Logs | ContainerCommand::Compose => {
                let conn = model.state().connection;
                model.show(conn, id.clone());
                model.set_console(if matches!(option.command, ContainerCommand::Logs) {
                    ContainerConsole::Logs
                } else {
                    ContainerConsole::Compose
                });
                if let Some(root) = sheet::root(w, cx)
                    && let Some(d) = root.read(cx).dock().cloned()
                {
                    d.update(cx, |d, cx| d.activate("container-console", cx))
                }
            }
        }
    });
    item.destructive = option.danger;
    item.disabled = option.disabled;
    item.hint = option.hint.map(Into::into);
    item.separator = option.separator;
    item
}
pub fn project(c: &ContainersStore, name: &str) -> Vec<ui::MenuItem> {
    let first = c
        .containers
        .iter()
        .find_map(|(id, r)| matches!(r, Container(v) if v.project.as_deref()==Some(name)).then_some(id.as_str()));
    compose_menu(c.snapshot.compose_issues.get(name).cloned())
        .into_iter()
        .map(|option| {
            let target = if matches!(option.command, ContainerCommand::Compose) {
                first
            } else {
                Some(name)
            };
            menu_item(&c.model, target, option)
        })
        .collect()
}
fn removal(r: &ResourceRow) -> (ContainerAction, Option<&str>) {
    match r {
        Container(_) => (Remove { volumes: false }, None),
        Image(i) => (RemoveImage, i.disabled_reason.as_deref()),
        Volume(v) => (RemoveVolume, v.disabled_reason.as_deref()),
        Network(n) => (RemoveNetwork, n.disabled_reason.as_deref()),
    }
}
fn commands(r: &ResourceRow) -> Vec<ContainerMenuItem> {
    if let Container(v) = r {
        return container_menu(v.state.clone());
    }
    let (kind, reason) = removal(r);
    vec![resource_delete(kind, reason.map(str::to_owned))]
}
fn run_image(model: &Arc<Containers>, r: &ResourceRow) -> Option<ui::MenuItem> {
    let Image(v) = r else { return None };
    let image = v.reference.clone();
    let model = model.clone();
    Some(ui::MenuItem::new(t("ui-container-run-image"), Glyph::Plus, move |_, _| {
        model.present(Some(ContainerSheet::Run), image.clone())
    }))
}
fn options(model: &Arc<Containers>, id: &str, r: &ResourceRow) -> Vec<ui::MenuItem> {
    let commands = commands(r).into_iter().map(|option| menu_item(model, Some(id), option));
    run_image(model, r).into_iter().chain(commands).collect()
}
pub fn controls(c: &ContainersStore, id: &str, r: &ResourceRow, detail: bool, theme: &Theme) -> Div {
    let (container, running) = (matches!(r, Container(_)), active(r));
    let command = |option| menu_item(&c.model, Some(id), option);
    if detail && matches!(r, Image(_)) {
        return div().flex_none().child(more(commands(r).into_iter().map(command).collect(), theme));
    }
    let mut bar = div().flex().items_center().flex_none();
    let mut quick: Vec<_> = run_image(&c.model, r).map(|item| (Glyph::Plus, item)).into_iter().collect();
    for option in commands(r) {
        let icon = option.icon;
        match option.command {
            ContainerCommand::Request { action: Start } => {
                let item = command(option);
                bar = bar.child(
                    ui::button(item.label, Secondary, Compact)
                        .icon(icon)
                        .on_click(move |_, w, cx| (item.action)(w, cx))
                        .build(theme),
                )
            }
            ContainerCommand::Logs if detail || !running => {}
            ContainerCommand::Request { action: Restart | Stop } if !detail => {}
            ContainerCommand::Request { action: Remove { .. } } => {}
            _ => quick.push((icon, command(option))),
        }
    }
    for (i, (icon, item)) in quick.into_iter().enumerate() {
        bar = bar.child(
            ui::icon_button(item.hint.unwrap_or(item.label), icon, ui::IconButtonSize::Inline)
                .id(("row-action", i))
                .frame(theme.metrics.h28, theme.metrics.radius_mark)
                .look(ui::IconLook::Bare)
                .disabled(item.disabled)
                .on_click(move |_, w, cx| (item.action)(w, cx))
                .build(theme),
        )
    }
    bar.when(container && (running || detail), |e| e.child(more(options(&c.model, id, r), theme)))
}
fn values(r: &ResourceRow) -> Vec<String> {
    match r {
        Container(v) => [&v.name, &v.image, &v.status, &v.load, &v.memory, &v.ports, &v.uptime]
            .map(String::clone)
            .into(),
        Image(v) => [&v.name, &v.short_id, &v.size, &v.image.created_at, &v.usage].map(String::clone).into(),
        Volume(v) => [&v.name, &v.volume.driver, &v.mounted, &v.size].map(String::clone).into(),
        Network(v) => [&v.network.name, &v.network.driver, &v.network.subnet, &v.attached].map(String::clone).into(),
    }
}
fn cells(tab: Tab, values: Vec<String>, row: Option<&ResourceRow>, cols: &[(usize, f32)], theme: &Theme) -> Div {
    let m = &theme.metrics;
    div().flex().items_center().gap(px(m.spacing[1])).children(cols.iter().map(|&(i, width)| {
        let value = &values[i];
        let cpu = tab == Tab::Containers && i == 3;
        let trailing = matches!((tab, i), (Tab::Containers, 3 | 4 | 6) | (Tab::Images, 2) | (Tab::Volumes, 3));
        let mut cell = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(m.spacing[1]))
            .w(px(width))
            .when(trailing, |e| e.justify_end())
            .when(tab == Tab::Containers && i == 4, |e| e.pr(px(m.spacing[1])))
            .overflow_hidden();
        let mut mark = None;
        if let Some(row) = row {
            if i == 0 {
                match row {
                    Container(_) => cell = cell.child(ui::status_dot("status", if active(row) { ui::Status::Ok } else { ui::Status::Offline }, theme)),
                    Image(v) => {
                        cell = cell.child(icon(Glyph::Cube, px(m.icon_small), theme.color(Icon)));
                        mark = v.image.dangling.then_some("ui-container-dangling");
                    }
                    Volume(v) if v.anonymous => mark = Some("ui-container-anonymous-mark"),
                    Network(n) if n.builtin => mark = Some("ui-container-builtin"),
                    _ => {}
                }
            }
            if cpu && let Container(ContainerRow { cpu_share: Some(share), .. }) = row {
                cell = cell.child(
                    div()
                        .w(px(m.h40))
                        .child(ui::meter::bar(*share, rokan_app::monitor::MonitorLevel::Normal, false, theme)),
                )
            }
        }
        let mono = row.is_some() && !(tab == Tab::Containers && matches!(i, 0 | 2));
        cell.child(
            ui::clipped(("cell", i), if value.is_empty() { "—".to_owned() } else { value.clone() }, theme)
                .min_w_0()
                .text_ellipsis_middle()
                .when(mono, |e| e.font_family(theme.terminal_family.clone()))
                .when(tab == Tab::Images && i == 1, |e| e.text_color(theme.color(TextTertiary)))
                .when(cpu, |e| e.min_w(px(m.h40)).text_right()),
        )
        .when_some(mark, |e, key| {
            let mark = ui::mark(t(key), theme).flex_none();
            e.child(if tab == Tab::Images {
                ui::tooltip("dangling", t("ui-tip-dangling"), mark, theme)
                    .debug_selector(|| "container-dangling".into())
                    .flex_none()
                    .into_any_element()
            } else {
                mark.into_any_element()
            })
        })
    }))
}
fn columns(page: &Page, cx: &Context<Page>) -> ui::Menu {
    let tab = page.tab as usize;
    let mut items = vec![];
    for (i, title) in titles(page.tab).into_iter().enumerate().skip(1) {
        let p = cx.entity();
        items.push(ui::MenuItem::choice(title, !page.hidden[tab].contains(&i), move |_, cx| {
            p.update(cx, |s, cx| {
                if !s.hidden[tab].insert(i) {
                    s.hidden[tab].remove(&i);
                }
                cx.notify()
            })
        }))
    }
    let p = cx.entity();
    items.push(ui::MenuItem::new(t("ui-columns-reset"), Glyph::ArrowCounterClockwise, move |_, cx| {
        p.update(cx, |s, cx| {
            s.hidden[tab].clear();
            cx.notify()
        })
    }));
    ui::menu(items)
}
fn filters(page: &mut Page, cx: &mut Context<Page>) -> Div {
    let s = page.root.read(cx);
    let c = s.features.containers.read(cx);
    let theme = s.theme();
    let state = &c.snapshot;
    let mut bar = ui::panel_header(theme)
        .text_size(px(theme.metrics.caption))
        .text_color(theme.color(TextTertiary));
    if state.filters.is_empty() {
        bar = bar.child(state.summary.clone())
    } else {
        let choices = state.filters.iter().map(|f| ui::Choice::new(f.title.clone()).detail(f.count.clone())).collect();
        bar = bar.child(ui::seg_control(
            "container-filter",
            choices,
            page.filter,
            Compact,
            theme,
            cx.listener(|p, i: &usize, _, cx| {
                p.filter = *i;
                cx.notify()
            }),
        ))
    }
    let note = div().truncate().text_right().child(state.note.clone());
    bar.child(if state.tab == Tab::Images {
        ui::tooltip("container-note", t("ui-tip-dangling"), note, theme)
            .flex_1()
            .min_w_0()
            .into_any_element()
    } else {
        note.flex_1().into_any_element()
    })
}
enum Line {
    Group(usize, usize),
    Item(usize, Option<usize>),
}
pub fn body(page: &mut Page, w: &mut Window, cx: &mut Context<Page>) -> Div {
    let s = page.root.read(cx);
    let c = s.features.containers.read(cx);
    let motion = s.theme().motion;
    let changed = page.last != c.snapshot.row_selection;
    if changed {
        page.last.clone_from(&c.snapshot.row_selection);
        if let Some(v) = &c.snapshot.selected_row {
            page.collapsed.remove(v.project.as_deref().unwrap_or(""));
        }
        if c.selected().is_some_and(|r| page.filter > 0 && active(r) != (page.filter == 1)) {
            page.filter = 0
        }
    }
    let filters = filters(page, cx);
    let c = page.root.read(cx).features.containers.read(cx);
    if c.snapshot.loading_resources && c.rows().is_empty() {
        return div().child(filters).child(ui::spinner(page.root.read(cx).theme()));
    }
    let included = |i: &usize| page.filter == 0 || active(&c.rows()[*i].1) == (page.filter == 1);
    let mut lines = Vec::with_capacity(c.rows().len() + c.snapshot.groups.len());
    let mut folds = vec![];
    let mut order = Vec::with_capacity(c.rows().len());
    if page.tab == Tab::Containers {
        let groups = c
            .snapshot
            .groups
            .iter()
            .enumerate()
            .filter_map(|(i, g)| {
                let rows = (g.offset as usize..(g.offset + g.count) as usize).filter(included).collect::<Vec<_>>();
                (!rows.is_empty()).then_some((i, !page.collapsed.contains(g.project.as_deref().unwrap_or("")), rows))
            })
            .collect::<Vec<_>>();
        for (i, open, rows) in groups {
            let fold = ui::motion::expansion(("compose-project", i), open, motion, w, cx);
            lines.push(Line::Group(i, rows.len()));
            if open {
                order.extend(&rows)
            }
            if fold.shown() {
                lines.extend(rows.into_iter().map(|r| Line::Item(r, Some(folds.len()))))
            }
            folds.push(fold);
        }
    } else {
        order.extend((0..c.rows().len()).filter(included));
        lines.extend(order.iter().map(|i| Line::Item(*i, None)))
    }
    let s = page.root.read(cx);
    let theme = s.theme();
    let m = &theme.metrics;
    let c = s.features.containers.read(cx);
    if page.scroll.item_count() != lines.len() {
        page.scroll.reset(lines.len());
    }
    if changed
        && let Some(i) = lines
            .iter()
            .position(|l| matches!(l,Line::Item(i,_) if Some(&c.rows()[*i].0)==page.last.as_ref()))
    {
        page.scroll.scroll_to_reveal_item(i)
    }
    let tab = page.tab;
    let titles = titles(tab);
    let actions_width = m.h28 * if tab == Tab::Containers { 3. } else { 2. };
    let width = page.width - actions_width - 2. * m.spacing[2];
    let mut cols = (0..titles.len())
        .filter(|i| !page.hidden[tab as usize].contains(i))
        .map(|i| {
            (
                i,
                match (tab, i) {
                    (Tab::Containers, 1) => m.h40 * 4.,
                    (Tab::Containers, 3 | 4) => m.h40 * 2. + m.spacing[1],
                    (Tab::Containers, 6) => m.h40 * 2.,
                    _ => 0.,
                },
            )
        })
        .collect::<Vec<_>>();
    loop {
        let fixed = cols.iter().map(|(_, w)| w).sum::<f32>() + m.spacing[1] * (cols.len() - 1) as f32;
        let flexible = cols.iter().filter(|(_, w)| *w == 0.).count();
        let share = (width - fixed) / flexible as f32;
        if cols.len() == 1 || share >= m.h32 * 3. {
            for (_, w) in &mut cols {
                if *w == 0. {
                    *w = share.max(0.);
                }
            }
            break;
        }
        cols.pop();
    }
    let header = ui::panel_table_row(true, false, theme).bg(theme.color(Panel)).child(
        ui::control("container-header", t("ui-columns"), theme)
            .flex_1()
            .self_stretch()
            .justify_start()
            .child(cells(tab, titles, None, &cols, theme)),
    );
    let header = columns(page, cx).over("container-columns", header, theme);
    let body = div().flex_1().min_h_0().flex().flex_col().child(filters).child(header);
    let empty = lines.is_empty().then(|| {
        if c.snapshot.message.is_empty() {
            t("ui-search-empty")
        } else {
            c.snapshot.message.clone()
        }
    });
    let carried = order.iter().any(|i| Some(&c.rows()[*i].0) == c.snapshot.row_selection.as_ref());
    let focus = page.focus.clone();
    let root = page.root.clone();
    let owner = cx.entity();
    let version = c.snapshot.rows_version;
    let list = gpui_kit::list(page.scroll.clone(), move |idx, _, cx| {
        let s = root.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let c = s.features.containers.read(cx);
        if version != c.snapshot.rows_version || tab != c.snapshot.tab {
            return div().into_any_element();
        }
        match lines[idx] {
            Line::Group(i, count) => {
                let g = &c.snapshot.groups[i];
                let key = g.project.clone().unwrap_or_default();
                let title = g.project.clone().unwrap_or_else(|| t("ui-container-standalone"));
                let expanded = !owner.read(cx).collapsed.contains(&key);
                let files = c
                    .snapshot
                    .projects
                    .iter()
                    .find(|p| p.name == key)
                    .map(|p| p.config_files.join(", "))
                    .unwrap_or_default();
                let page = owner.clone();
                let target = key.clone();
                let trigger = ui::disclosure(("compose-toggle", i), title.clone(), expanded)
                    .build(theme)
                    .justify_start()
                    .flex_1()
                    .min_w_0()
                    .gap(px(m.spacing[1]))
                    .h_full()
                    .child(title)
                    .when(!files.is_empty(), |e| {
                        e.child(
                            ui::clipped("files", files, theme)
                                .text_ellipsis_middle()
                                .text_size(px(m.caption))
                                .text_color(theme.color(TextTertiary)),
                        )
                    })
                    .child(count.to_string())
                    .on_click(move |_, _, cx| {
                        page.update(cx, |p, cx| {
                            if !p.collapsed.insert(target.clone()) {
                                p.collapsed.remove(&target);
                            }
                            cx.notify()
                        })
                    });
                let row = ui::panel_header(theme)
                    .h(px(m.h28))
                    .debug_selector(move || format!("container-group-{i}"))
                    .id(("compose", i))
                    .child(ui::RowHover)
                    .bg(theme.color(Panel));
                if key.is_empty() {
                    row.child(trigger)
                } else {
                    row.child(ui::menu(project(c, &key)).context("project-context", trigger, theme))
                        .child(ui::hover_actions(div().child(more(project(c, &key), theme)), false, theme))
                }
            }
            Line::Item(i, fold) => {
                let fold = fold.map(|f| folds[f]);
                let (id, r) = &c.rows()[i];
                let values = values(r);
                let selected = Some(id) == c.snapshot.row_selection.as_ref();
                let model = c.model.clone();
                let target = id.clone();
                let pick = {
                    let (model, target) = (model.clone(), target.clone());
                    move |_: &mut App| model.select_row(target.clone())
                };
                let trigger = ui::row_semantics(ui::control("resource", values[0].clone(), theme), selected, ui::RowKind::Table)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .justify_start()
                    .child(cells(tab, values, Some(r), &cols, theme))
                    .on_click(move |_, _, _| model.select_row(target.clone()));
                let actions = controls(c, id, r, false, theme).w(px(actions_width)).justify_end();
                let row = ui::panel_table_row(false, selected, theme)
                    .gap_0()
                    .id(id.clone())
                    .when(selected, |e| e.debug_selector(|| "container-selected".into()))
                    .child(ui::RowHover)
                    .opacity(fold.map_or(1., |f| f.progress))
                    .h(px(m.h32))
                    .child(
                        ui::menu(options(&c.model, id, r))
                            .rove(selected, &focus, pick)
                            .context("resource-context", trigger, theme),
                    )
                    .child(ui::hover_actions(actions, selected || (matches!(r, Container(_)) && !active(r)), theme));
                return match fold {
                    Some(fold) => fold.body((gpui_kit::ElementId::from(id.clone()), "fold"), row).into_any_element(),
                    None => row.into_any_element(),
                };
            }
        }
        .into_any_element()
    })
    .size_full();
    let list = ui::viewport("container-rows", list, page.scroll.clone(), ui::ScrollAxis::Vertical);
    let handle = std::rc::Rc::new(page.scroll.clone());
    body.child(
        ui::list_nav::roving(
            ui::reveal(div().id("container-list"), handle, ui::ScrollAxis::Vertical),
            &page.focus,
            carried,
            ui::RowKind::Table,
            t("ui-nav-containers"),
        )
        .flex_1()
        .min_h_0()
        .size_full()
        .on_key_down(cx.listener(move |p, event: &gpui_kit::KeyDownEvent, w, cx| {
            let c = p.root.read(cx).features.containers.read(cx);
            if c.snapshot.rows_version != version || c.snapshot.tab != tab {
                return;
            }
            let current = order.iter().position(|&i| Some(&c.rows()[i].0) == c.snapshot.row_selection.as_ref());
            let model = c.model.clone();
            if let Some(next) = ui::arrows(current, order.len()).focus(p.focus.row()).key(event, w, cx) {
                let c = p.root.read(cx).features.containers.read(cx);
                return model.select_row(c.rows()[order[next]].0.clone());
            }
            let c = p.root.read(cx).features.containers.read(cx);
            let Some(index) = current else { return };
            let (id, row) = &c.rows()[order[index]];
            if event.keystroke.key != "delete" || !p.focus.owns(w) {
                return;
            }
            let (action, reason) = removal(row);
            if reason.is_none() {
                c.model.request_action(id.clone(), action)
            }
            cx.stop_propagation()
        }))
        .map(|e| match empty {
            Some(message) => e.child(message),
            None => e.child(list),
        }),
    )
}
