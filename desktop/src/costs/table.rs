//! The table of the costs, and the shorter one of the hosts without a record. Selection follows the record across sorting.
//! The table scrolls only to a record that was not selected before or not shown. Its row has its place once the sections
//! that open have their height, so it is followed until then.
//! A price is never cut off and a button never pushed out: the columns of the amounts and of the buttons are at least as
//! wide as their widest text, which is measured once for each version of the list.
use super::*;
use gpui_kit::{KeyDownEvent, ScrollStrategy};
use ui::table_layout::{self, Column};

const TABLE: &str = "costs";

#[derive(Default)]
pub(super) struct Amounts(Option<(u64, f32)>, [f32; 3]);

impl Amounts {
    fn measure(&mut self, snap: &CostsSnapshot, theme: &Theme, w: &Window) -> [f32; 3] {
        let size = theme.metrics.body;
        if self.0 != Some((snap.version, size)) {
            let measure = |text: &str, size| crate::overview::measure(text.to_owned().into(), size, w).ceil();
            let wide = |text: &str| measure(text, size);
            let button = measure(&t("ui-costs-renewed"), theme.metrics.caption);
            self.0 = Some((snap.version, size));
            let rows = snap.sections.iter().flat_map(|group| &group.rows);
            self.1 = rows.fold([0., 0., button], |[price, monthly, button], row| {
                [price.max(wide(&row.price.text)), monthly.max(wide(&row.monthly)), button]
            })
        }
        self.1
    }
}

enum Line {
    Group(usize),
    Row(usize, usize),
}

fn merged(store: &Entity<Store>, cx: &App) -> Vec<Column> {
    let s = store.read(cx);
    let stored = s.core().settings().table(TABLE.into()).map(|t| t.columns).unwrap_or_default();
    table_layout::merge(&s.features.costs.read(cx).snapshot.columns, stored)
}

fn edit(store: &Entity<Store>, change: ColumnsEdit, cx: &mut App) {
    let s = store.read(cx);
    let feature = s.features.costs.clone();
    let defs = feature.read(cx).snapshot.columns.clone();
    let write = s.core().settings().edit_columns(TABLE.into(), defs, change);
    CostsStore::run(&feature, cx, async move { write.wait().await })
}

impl page::Page {
    fn columns(&mut self, w: &Window, cx: &Context<Self>) -> Vec<Column> {
        let s = self.store.read(cx);
        let m = &s.theme().metrics;
        let snap = &s.features.costs.read(cx).snapshot;
        let mut columns = merged(&self.store, cx);
        let [price, monthly, button] = self.amounts.measure(snap, s.theme(), w);
        for c in &mut columns {
            let needed = match c.id.as_str() {
                "price" => price,
                "monthly" => monthly,
                "actions" => button + 2. * m.spacing[1] + m.spacing[0] + m.h24,
                _ => continue,
            };
            c.min = c.min.max(((needed + 2. * m.spacing[1]) / m.scale).ceil() as u32);
            c.width = c.width.max(c.min as f32)
        }
        columns
    }

    fn chooser(&self, columns: &[Column]) -> ui::Menu {
        let column = |c: &Column| {
            let (store, id, on) = (self.store.clone(), c.id.clone(), !c.visible);
            ui::MenuItem::choice(c.title.clone(), c.visible, move |_, cx| {
                edit(&store, ColumnsEdit::Visible { id: id.clone(), on }, cx)
            })
            .disabled(c.priority == 0)
        };
        let store = self.store.clone();
        let reset = ui::MenuItem::new(t("ui-columns-reset"), Glyph::ArrowCounterClockwise, move |_, cx| {
            edit(&store, ColumnsEdit::Reset, cx)
        });
        ui::menu(columns.iter().filter(|c| !c.title.is_empty()).map(column).chain([reset]).collect())
    }

    fn header(&self, cols: &[Column], cx: &Context<Self>) -> Div {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.costs.read(cx);
        let cell = |c: &Column| {
            let cell = div().relative().flex_none().w(px(c.width)).h_full();
            if c.title.is_empty() {
                return cell;
            }
            let title = div().truncate().child(c.title.clone());
            let cell = if c.sortable {
                let (id, model) = (c.id.clone(), f.model.clone());
                let sort = f.snapshot.sort.as_ref().filter(|sort| sort.column == id);
                let ascending = sort.is_none_or(|sort| !sort.ascending);
                cell.child(
                    ui::control(SharedString::from(format!("cost-sort-{id}")), c.title.clone(), theme)
                        .size_full()
                        .items_center()
                        .map(|e| if cells::amount(&id) { e.justify_end() } else { e.justify_start() })
                        .px(px(m.spacing[1]))
                        .gap(px(m.spacing[0]))
                        .child(title)
                        .when(sort.is_some(), |e| {
                            let glyph = if ascending { Glyph::CaretDown } else { Glyph::CaretUp };
                            e.child(icon(glyph, px(m.icon_small), theme.color(Icon)).flex_none())
                        })
                        .on_click(move |_, _, _| model.set_sort(id.clone(), ascending)),
                )
            } else {
                cell.child(div().size_full().flex().items_center().px(px(m.spacing[1])).child(title))
            };
            let (max, min, scale) = (m.sheet_width, c.min, m.scale);
            let (id, preview) = (c.id.clone(), c.id.clone());
            cell.child(
                ui::splitter(c.title.clone(), gpui_kit::Axis::Horizontal, c.width / max, max, theme)
                    .limits(min as f32 * scale / max..=1.)
                    .step(m.spacing[1] / max)
                    .on_preview(cx.listener(move |s, value: &f32, _, cx| {
                        s.preview = Some((preview.clone(), *value * max));
                        cx.notify()
                    }))
                    .on_change(cx.listener(move |s, value: &f32, _, cx| {
                        s.preview = None;
                        let width = ((*value * max / scale / 8.).round() as u32).max(min.div_ceil(8)) * 8;
                        let order = merged(&s.store, cx).into_iter().map(|c| c.id).collect();
                        let resized = [(id.clone(), width)].into();
                        edit(&s.store, ColumnsEdit::Arrange { order, resized }, cx);
                        cx.notify()
                    }))
                    .build()
                    .absolute()
                    .right_0()
                    .h_full(),
            )
        };
        heading(theme).children(cols.iter().map(cell))
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let f = self.store.read(cx).features.costs.read(cx);
        let selected = f.snapshot.detail.as_ref().map(|detail| detail.id.clone());
        let ids: Vec<_> = f
            .snapshot
            .sections
            .iter()
            .filter(|group| !group.collapsed)
            .flat_map(|group| group.rows.iter().map(|row| row.id.clone()))
            .collect();
        let current = ids.iter().position(|id| Some(id) == selected.as_ref());
        let model = f.model.clone();
        if let Some(at) = ui::arrows(current, ids.len()).focus(self.focus.row()).key(event, w, cx) {
            return model.select(Some(ids[at].clone()));
        }
        let Some(id) = selected.filter(|_| self.focus.owns(w)) else { return };
        match event.keystroke.key.as_str() {
            "enter" => actions::edit(&self.store, &id, w, cx),
            "delete" => actions::delete(&self.store, &id, w, cx),
            _ => return,
        }
        cx.stop_propagation()
    }

    pub(super) fn table(&mut self, width: f32, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let columns = self.columns(w, cx);
        let theme = self.store.read(cx).theme();
        let (height, line, scale, motion) = (theme.metrics.h32, theme.metrics.separator, theme.metrics.scale, theme.motion);
        let head = theme.metrics.h28;
        let mut cols = table_layout::fit(&columns, width, scale);
        if let Some((id, width)) = &self.preview
            && let Some(c) = cols.iter_mut().find(|c| &c.id == id)
        {
            c.width = *width
        }
        let full = cols.iter().map(|c| c.width).sum::<f32>().max(width);
        let groups: Vec<_> = self
            .store
            .read(cx)
            .features
            .costs
            .read(cx)
            .snapshot
            .sections
            .iter()
            .map(|group| (group.section, group.collapsed, group.rows.len()))
            .collect();
        let (mut lines, mut folds, mut sizes) = (vec![], vec![], vec![]);
        let mut opening = false;
        for (n, (section, collapsed, rows)) in groups.into_iter().enumerate() {
            let fold = ui::motion::expansion(("cost-section", section as usize), !collapsed, motion, w, cx);
            lines.push(Line::Group(n));
            sizes.push(gpui_kit::size(px(full), px(head)));
            if fold.shown() {
                lines.extend((0..rows).map(|i| Line::Row(n, i)));
                sizes.extend((0..rows).map(|_| gpui_kit::size(px(full), px(fold.height(height).max(line)))));
            }
            opening |= !collapsed && !fold.full_height();
            folds.push(fold);
        }
        let snap = &self.store.read(cx).features.costs.read(cx).snapshot;
        let selected = snap.detail.as_ref().map(|detail| detail.id.clone());
        let at = lines
            .iter()
            .position(|line| matches!(line, Line::Row(n, i) if Some(&snap.sections[*n].rows[*i].id) == selected.as_ref()));
        if self.selected != selected {
            self.revealing = selected.is_some();
            self.selected = selected
        }
        if self.revealing
            && let Some(at) = at
        {
            self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
            self.revealing = opening
        }
        let theme = self.store.read(cx).theme();
        let header = self.chooser(&columns).over("cost-columns", self.header(&cols, cx), theme);
        let body = base::v_virtual_list(cx.entity(), "cost-body", Rc::new(sizes), move |s, range, _, cx| {
            range
                .map(|n| match lines[n] {
                    Line::Group(n) => s.group(n, cx).into_any_element(),
                    Line::Row(n, i) => s.row(n, i, folds[n], &cols, cx),
                })
                .collect()
        })
        .track_scroll(&self.scroll)
        .flex_1();
        let body = ui::viewport("cost-body", body, self.scroll.clone(), ui::ScrollAxis::Vertical);
        ui::list_nav::roving(
            ui::scroll("cost-table", div().flex_1().min_h_0(), ui::ScrollAxis::Horizontal).debug_selector(|| "cost-table".into()),
            &self.focus,
            at.is_some(),
            ui::RowKind::Table,
            t("ui-nav-costs"),
        )
        .on_key_down(cx.listener(Self::key))
        .child(div().flex().flex_col().h_full().w(px(full)).child(header).child(body))
    }

    fn group(&self, n: usize, cx: &Context<Self>) -> base::Button {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.costs.read(cx);
        let group = &f.snapshot.sections[n];
        let (model, section, count) = (f.model.clone(), group.section, group.rows.len());
        ui::disclosure(("cost-group", section as usize), format!("{} {count}", group.title), !group.collapsed)
            .build(theme)
            .size_full()
            .items_center()
            .justify_start()
            .px(px(m.spacing[1]))
            .bg(theme.color(Panel))
            .map(|row| ui::row_rule(row, theme))
            .text_size(px(m.caption))
            .text_color(theme.color(TextSecondary))
            .child(group.title.clone())
            .child(div().text_color(theme.color(TextTertiary)).child(count.to_string()))
            .on_click(move |_, _, _| model.toggle(section))
    }

    fn row(&self, n: usize, i: usize, fold: ui::motion::Expansion, cols: &[Column], cx: &Context<Self>) -> AnyElement {
        let s = self.store.read(cx);
        let theme = s.theme();
        let f = s.features.costs.read(cx);
        let row = &f.snapshot.sections[n].rows[i];
        let active = self.selected.as_ref() == Some(&row.id);
        let spoken = [&row.name, &row.due.text, &row.left.text, &row.price.text].map(String::as_str);
        let spoken: Vec<_> = spoken.into_iter().chain(row.mark.as_deref()).collect();
        let (model, id, owner) = (f.model.clone(), row.id.clone(), self.store.clone());
        let trigger = ui::control("cost-row", spoken.join(" · "), theme)
            .w_full()
            .h(px(theme.metrics.h32))
            .items_center()
            .justify_start();
        let trigger = ui::row_semantics(trigger, active, ui::RowKind::Table)
            .children(cols.iter().enumerate().map(|c| cells::cell(c, row, theme)))
            .on_click(move |event, w, cx| {
                model.select(Some(id.clone()));
                if event.click_count() == 2 {
                    actions::edit(&owner, &id, w, cx)
                }
            });
        let (model, id) = (f.model.clone(), row.id.clone());
        let pick = move |_: &mut App| model.select(Some(id.clone()));
        let line = div()
            .id("cost-line")
            .debug_selector({
                let name = row.name.clone();
                move || format!("cost-row-{name}")
            })
            .relative()
            .size_full()
            .opacity(fold.progress)
            .overflow_hidden()
            .map(|line| ui::row_rule(line, theme))
            .map(|line| ui::fill(line, active, ui::RowKind::Table, theme))
            .child(ui::RowHover)
            .child(
                actions::menu(&self.store, &row.id, &row.actions)
                    .rove(active, &self.focus, pick)
                    .context("cost-context", trigger, theme),
            )
            .child(cells::actions(&self.store, row, active, cx));
        fold.body(SharedString::from(row.id.clone()), line).into_any_element()
    }

    fn host_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let hosts = &self.store.read(cx).features.costs.read(cx).snapshot.unrecorded;
        let ids: Vec<_> = hosts.iter().map(|host| host.connection.clone()).collect();
        let current = ids.iter().position(|id| Some(id) == self.host.as_ref());
        if let Some(at) = ui::arrows(current, ids.len()).reveal(&self.hosts).focus(self.focus.row()).key(event, w, cx) {
            self.host = Some(ids[at].clone());
            return cx.notify();
        }
        if event.keystroke.key == "enter" && current.is_some() && self.focus.owns(w) {
            let connection = self.host.clone();
            actions::open(&self.store, CostFormStart::Host { connection }, w, cx);
            cx.stop_propagation()
        }
    }

    pub(super) fn unrecorded(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let snap = &s.features.costs.read(cx).snapshot;
        let hosts: Rc<[CostHost]> = snap.unrecorded.as_slice().into();
        let current = hosts.iter().position(|host| Some(&host.connection) == self.host.as_ref());
        let titled = |title: &str| div().px(px(m.spacing[1])).truncate().child(t(title));
        let (group, button) = (120. * m.scale, 128. * m.scale);
        let header = heading(theme)
            .items_center()
            .child(titled("costs-column-name").flex_1())
            .child(titled("ui-editor-group").w(px(group)))
            .child(div().w(px(button)));
        let (store, view, focus) = (self.store.clone(), cx.weak_entity(), self.focus.clone());
        let rows = ui::uniform_list("cost-unrecorded", hosts.len(), move |range, _, cx| {
            let theme = store.read(cx).theme();
            let m = &theme.metrics;
            let cell = || div().flex().flex_none().items_center().h_full().px(px(m.spacing[1]));
            range
                .map(|i| {
                    let host = &hosts[i];
                    let (store, connection) = (store.clone(), host.connection.clone());
                    let add = ui::button(t("ui-costs-add-cost"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                        .id("cost-add")
                        .on_click(move |_, w, cx| {
                            let connection = Some(connection.clone());
                            actions::open(&store, CostFormStart::Host { connection }, w, cx)
                        })
                        .build(theme)
                        .description(host.name.clone());
                    let active = current == Some(i);
                    let (view, connection) = (view.clone(), host.connection.clone());
                    let trigger = ui::control("cost-host", format!("{} · {}", host.name, host.group), theme)
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .justify_start()
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |s, cx| {
                                s.host = Some(connection.clone());
                                cx.notify()
                            });
                        });
                    let trigger = ui::row_semantics(ui::list_nav::rove(trigger, active, &focus), active, ui::RowKind::Table)
                        .child(
                            cell()
                                .flex_1()
                                .min_w_0()
                                .gap(px(m.spacing[1]))
                                .child(icon(kind_icon(CostKind::Host), px(m.icon_small), theme.color(Icon)).flex_none())
                                .child(ui::clipped("name", host.name.clone(), theme).min_w_0()),
                        )
                        .child(
                            cell()
                                .w(px(group))
                                .text_color(theme.color(TextTertiary))
                                .child(ui::clipped("group", host.group.clone(), theme).min_w_0()),
                        );
                    div()
                        .id(SharedString::from(host.connection.clone()))
                        .flex()
                        .w_full()
                        .h(px(m.h32))
                        .map(|row| ui::row_rule(row, theme))
                        .map(|row| ui::fill(row, active, ui::RowKind::Table, theme))
                        .child(trigger)
                        .child(cell().w(px(button)).justify_end().child(add))
                })
                .collect()
        })
        .handle(&self.hosts);
        let list = div()
            .id("cost-hosts")
            .debug_selector(|| "cost-unrecorded".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0();
        ui::list_nav::roving(list, &self.focus, current.is_some(), ui::RowKind::Table, snap.title.clone())
            .on_key_down(cx.listener(Self::host_key))
            .child(header)
            .child(rows.flex_1())
    }
}

fn heading(theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .flex()
        .flex_none()
        .h(px(m.h28))
        .map(|row| ui::row_rule(row, theme))
        .text_size(px(m.caption))
        .text_color(theme.color(TextTertiary))
}
