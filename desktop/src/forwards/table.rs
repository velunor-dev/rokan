//! Mirrors RokanViews/Forwards/ForwardTable.swift. Keep selection by ID across sorting.
use super::*;
use gpui_kit::{KeyDownEvent, ScrollStrategy, SharedString};
use rokan_app::settings::ColumnsEdit;
use ui::table_layout::{self, Column};

pub(super) fn columns(s: &Store, snap: &ForwardsSnapshot) -> Vec<Column> {
    table_layout::merge(
        &snap.columns,
        s.core().settings().table("forwards".into()).map(|t| t.columns).unwrap_or_default(),
    )
}
pub(super) fn edit(store: &Entity<Store>, change: ColumnsEdit, cx: &mut App) {
    let s = store.read(cx);
    let feature = s.features.forwards.clone();
    let write = s
        .core()
        .settings()
        .edit_columns("forwards".into(), feature.read(cx).snapshot.columns.clone(), change);
    ForwardsStore::run(&feature, cx, async move { write.wait().await })
}

enum Line {
    Group(usize),
    Row(usize, usize),
}

impl page::Page {
    fn chooser(&self, cx: &App) -> ui::Menu {
        let s = self.store.read(cx);
        let mut items = vec![];
        for col in columns(s, &s.features.forwards.read(cx).snapshot).into_iter().filter(|c| !c.title.is_empty()) {
            let store = self.store.clone();
            let item = ui::MenuItem::choice(col.title, col.visible, move |_, cx| {
                edit(
                    &store,
                    ColumnsEdit::Visible {
                        id: col.id.clone(),
                        on: !col.visible,
                    },
                    cx,
                )
            })
            .disabled(col.priority == 0);
            items.push(item)
        }
        let store = self.store.clone();
        items.push(ui::MenuItem::new(t("ui-columns-reset"), Glyph::ArrowCounterClockwise, move |_, cx| {
            edit(&store, ColumnsEdit::Reset, cx)
        }));
        ui::menu(items)
    }
    fn header(&self, cols: &[Column], cx: &Context<Self>) -> impl IntoElement + use<> {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.forwards.read(cx);
        let sort = &f.snapshot.sort;
        let mut header = div()
            .flex()
            .flex_none()
            .h(px(m.h28))
            .map(|row| ui::row_rule(row, theme))
            .text_size(px(m.caption))
            .text_color(theme.color(TextTertiary));
        for c in cols {
            let mut cell = div().relative().flex_none().w(px(c.width)).h_full();
            if c.sortable {
                let id = c.id.clone();
                let selected = id == sort.column;
                let ascending = !selected || !sort.ascending;
                let feature = s.features.forwards.clone();
                let button = ui::control(SharedString::from(format!("forward-sort-{id}")), c.title.clone(), theme)
                    .size_full()
                    .items_center()
                    .justify_start()
                    .px(px(m.spacing[1]))
                    .child(div().truncate().child(c.title.clone()))
                    .when(selected, |e| {
                        e.child(icon(
                            if ascending { Glyph::CaretDown } else { Glyph::CaretUp },
                            px(m.icon_small),
                            theme.color(Icon),
                        ))
                    })
                    .on_click(move |_, _, cx| {
                        let model = feature.read(cx).model.clone();
                        let id = id.clone();
                        ForwardsStore::run(&feature, cx, async move { model.set_sort(id, ascending).await })
                    });
                let (max, min, scale) = (m.sheet_width, c.min, m.scale);
                let id = c.id.clone();
                let preview = id.clone();
                let splitter = ui::splitter(c.title.clone(), gpui_kit::Axis::Horizontal, c.width / max, max, theme)
                    .limits(min as f32 * scale / max..=1.)
                    .step(m.spacing[1] / max)
                    .on_preview(cx.listener(move |s, value: &f32, _, cx| {
                        s.preview = Some((preview.clone(), *value * max));
                        cx.notify()
                    }))
                    .on_change(cx.listener(move |s, value: &f32, _, cx| {
                        s.preview = None;
                        let store = s.store.read(cx);
                        let order = columns(store, &store.features.forwards.read(cx).snapshot).into_iter().map(|c| c.id).collect();
                        let width = ((*value * max / scale / 8.).round() as u32).max(min.div_ceil(8)) * 8;
                        edit(
                            &s.store,
                            ColumnsEdit::Arrange {
                                order,
                                resized: [(id.clone(), width)].into(),
                            },
                            cx,
                        );
                        cx.notify()
                    }))
                    .build()
                    .absolute()
                    .right_0()
                    .h_full();
                let help = match c.id.as_str() {
                    "listen" => Some("ui-tip-forward-listen"),
                    "target" => Some("ui-tip-forward-target"),
                    _ => None,
                };
                cell = match help {
                    Some(help) => cell.child(ui::tooltip(help, t(help), button, theme).size_full()),
                    None => cell.child(button),
                }
                .child(splitter);
            }
            header = header.child(cell)
        }
        self.chooser(cx).over("forward-columns", header, theme)
    }

    fn copy(&mut self, _: &gpui_kit::base::input::Copy, w: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.owns(w) {
            return cx.propagate();
        }
        let f = self.store.read(cx).features.forwards.read(cx);
        match store::listing(&f.snapshot, self.list).2.map(str::to_string) {
            Some(id) => actions::perform(&self.store, self.list, &id, Action::CopyAddress, w, cx),
            None => cx.propagate(),
        }
    }
    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let f = self.store.read(cx).features.forwards.read(cx);
        let (rows, sections, selection) = store::listing(&f.snapshot, self.list);
        let ids = sections
            .iter()
            .filter(|g| !f.snapshot.collapsed.contains(&g.group))
            .flat_map(|g| g.start..g.start + g.count)
            .map(|i| rows[i as usize].id.clone())
            .collect::<Vec<_>>();
        let current = ids.iter().position(|id| Some(id.as_str()) == selection);
        let model = f.model.clone();
        if let Some(p) = ui::arrows(current, ids.len()).focus(self.focus.row()).key(event, w, cx) {
            return model.select(self.list, Some(ids[p].clone()));
        }
        if !self.focus.owns(w) {
            return;
        }
        let f = self.store.read(cx).features.forwards.read(cx);
        let (rows, _, selection) = store::listing(&f.snapshot, self.list);
        let key = event.keystroke.key.as_str();
        if let Some(row) = rows.iter().find(|r| Some(r.id.as_str()) == selection) {
            let action = match key {
                "enter" | "f2" => Action::Edit,
                "space" if row.state == State::Stopped => Action::Start,
                "space" => Action::Stop,
                "delete" => Action::Delete,
                _ => return,
            };
            actions::perform(&self.store, self.list, &row.id.clone(), action, w, cx)
        } else {
            return;
        }
        cx.stop_propagation()
    }

    pub(super) fn table(&mut self, width: f32, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let s = self.store.read(cx);
        let m = &s.theme().metrics;
        let snap = &s.features.forwards.read(cx).snapshot;
        let mut cols = table_layout::fit(&columns(s, snap), width, m.scale);
        if let Some((id, width)) = &self.preview
            && let Some(c) = cols.iter_mut().find(|c| &c.id == id)
        {
            c.width = *width
        }
        let full = cols.iter().map(|c| c.width).sum::<f32>().max(width);
        let mut lines = vec![];
        let mut folds = vec![];
        let mut sizes = vec![];
        let motion = s.theme().motion;
        let (height, line) = (m.h32, m.separator);
        let count = store::listing(snap, self.list).1.len();
        for n in 0..count {
            let snap = &self.store.read(cx).features.forwards.read(cx).snapshot;
            let section = &store::listing(snap, self.list).1[n];
            let open = !snap.collapsed.contains(&section.group);
            let range = section.start..section.start + section.count;
            let key = SharedString::from(section.group.as_deref().unwrap_or("forward-ungrouped").to_owned());
            let progress = ui::motion::expansion(key, open, motion, w, cx);
            lines.push(Line::Group(n));
            sizes.push(gpui_kit::size(px(full), px(height)));
            if progress.shown() {
                for i in range {
                    lines.push(Line::Row(i as usize, folds.len()));
                    sizes.push(gpui_kit::size(px(full), px(progress.height(height).max(line))));
                }
            }
            folds.push(progress);
        }
        let snap = &self.store.read(cx).features.forwards.read(cx).snapshot;
        let (rows, _, selected) = store::listing(snap, self.list);
        if self.selected.as_deref() != selected {
            self.selected = selected.map(str::to_owned);
            if let Some(id) = selected
                && let Some(n) = lines.iter().position(|l| matches!(l,Line::Row(i,_) if rows[*i].id==id))
            {
                self.scroll.scroll_to_item(n, ScrollStrategy::Nearest)
            }
        }
        let carried = self
            .selected
            .as_ref()
            .is_some_and(|id| lines.iter().any(|l| matches!(l, Line::Row(i, _) if &rows[*i].id == id)));
        let header = self.header(&cols, cx);
        let body = base::v_virtual_list(cx.entity(), "forward-body", std::rc::Rc::new(sizes), move |s, range, _, cx| {
            let store = s.store.read(cx);
            let theme = store.theme();
            let m = &theme.metrics;
            let f = store.features.forwards.read(cx);
            let (rows, sections, selected) = store::listing(&f.snapshot, s.list);
            range
                .map(|n| match lines[n] {
                    Line::Group(i) => {
                        let section = &sections[i];
                        let group = section.group.clone();
                        let model = f.model.clone();
                        let open = !f.snapshot.collapsed.contains(&group);
                        let button = ui::disclosure(SharedString::from(format!("forward-group-{i}")), section.title.clone(), open)
                            .build(theme)
                            .size_full()
                            .items_center()
                            .justify_start()
                            .px(px(m.spacing[1]))
                            .gap(px(m.spacing[0]))
                            .bg(theme.color(Panel))
                            .map(|row| ui::row_rule(row, theme))
                            .text_size(px(m.caption))
                            .text_color(theme.color(TextSecondary))
                            .child(section.title.clone())
                            .on_click(move |_, _, _| model.toggle_section(group.clone()));
                        button.into_any_element()
                    }
                    Line::Row(i, fold) => {
                        let fold = folds[fold];
                        let row = &rows[i];
                        let id = row.id.clone();
                        let model = f.model.clone();
                        let list = s.list;
                        let active = selected == Some(id.as_str());
                        let menu = model.menu(id.clone());
                        let owner = s.store.clone();
                        let pick = {
                            let (model, id) = (model.clone(), id.clone());
                            move |_: &mut App| model.select(list, Some(id.clone()))
                        };
                        let trigger = ui::control("forward-row", format!("{} · {} · {}", row.title, row.listen, row.status), theme)
                            .map(|row| ui::row_rule(row, theme))
                            .size_full()
                            .items_center();
                        let trigger = ui::selectable(trigger, active, ui::RowKind::Table, theme)
                            .children(cols.iter().enumerate().map(|c| cells::cell(s, c, row, &menu, cx)))
                            .on_click(move |event, w, cx| {
                                model.select(list, Some(id.clone()));
                                if event.click_count() == 2 {
                                    actions::perform(&owner, list, &id, Action::Edit, w, cx)
                                }
                            });
                        let line = div()
                            .debug_selector(move || format!("forward-row-{i}"))
                            .size_full()
                            .opacity(fold.progress)
                            .overflow_hidden()
                            .child(
                                actions::menu(&s.store, list, &row.id, &menu)
                                    .rove(active, &s.focus, pick)
                                    .context("forward-context", trigger, theme),
                            );
                        fold.body(SharedString::from(row.id.clone()), line).into_any_element()
                    }
                })
                .collect()
        })
        .track_scroll(&self.scroll)
        .flex_1();
        let body = ui::viewport("forward-body", body, self.scroll.clone(), ui::ScrollAxis::Vertical);
        self.rows(carried, cx)
            .child(div().flex().flex_col().h_full().w(px(full)).child(header).child(body))
    }
    pub(super) fn rows(&self, carried: bool, cx: &mut Context<Self>) -> ui::list_nav::Roving<ui::Scroll> {
        ui::list_nav::roving(
            ui::scroll("forward-table", div().flex_1().min_h_0(), ui::ScrollAxis::Horizontal),
            &self.focus,
            carried,
            ui::RowKind::Table,
            t("ui-nav-forwards"),
        )
        .on_key_down(cx.listener(Self::key))
        .on_action(cx.listener(Self::copy))
    }
}
