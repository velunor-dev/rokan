//! Keep the scroll state across publications. Only list items requested by GPUI enter the page cache.
use super::*;
use PluginBlock::*;
use gpui_kit::{ListAlignment, ListState, SharedString};
use rokan_app::plugins::{PluginText, page::*};
use ui::{ButtonKind, ControlSize};

#[derive(Clone, Copy, PartialEq)]
enum Line {
    Heading,
    Reading,
    Failure,
    Empty,
    Cut,
    Columns,
    Facts,
    Row(u32),
}

#[derive(Clone)]
pub(super) struct Row {
    id: SharedString,
    key: Option<SharedString>,
    cells: Vec<(SharedString, bool)>,
    note: Option<SharedString>,
}
impl Row {
    fn new(query: &str, index: u32, row: PluginTableRow) -> Self {
        let id = match &row.key {
            Some(k) => format!("plugins-row/{query}/key/{k}"),
            None => format!("plugins-row/{query}/index/{index}"),
        };
        Self {
            id: id.into(),
            key: row.key.map(Into::into),
            cells: row.cells.into_iter().map(|c| (c.text.into(), c.quiet)).collect(),
            note: row.note.map(Into::into),
        }
    }
}
struct Action {
    id: SharedString,
    button: SharedString,
    title: SharedString,
    blocked: Option<SharedString>,
    busy: bool,
    danger: bool,
}
impl From<&PluginAct> for Action {
    fn from(a: &PluginAct) -> Self {
        Self {
            id: a.id.clone().into(),
            button: format!("plugins-act-{}", a.id).into(),
            title: a.title.clone().into(),
            blocked: a.blocked.clone().map(Into::into),
            busy: a.busy,
            danger: a.danger,
        }
    }
}
#[derive(Default)]
struct TableLayout {
    actions: Vec<Action>,
    widths: Vec<f32>,
    size: (f32, f32),
}
pub(super) struct Layout {
    tables: HashMap<usize, TableLayout>,
    scroll: ListState,
    lines: Vec<(usize, Line)>,
    #[cfg(test)]
    reads: std::cell::Cell<usize>,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            scroll: ListState::new(0, ListAlignment::Top, px(0.)),
            lines: vec![],
            tables: HashMap::new(),
            #[cfg(test)]
            reads: Default::default(),
        }
    }
}
impl Layout {
    pub(super) fn sync(&mut self, page: Option<&PluginPage>) {
        use Line::*;
        let mut lines = vec![];
        self.tables.clear();
        for (i, b) in page.iter().flat_map(|p| &p.blocks).enumerate() {
            let mut push = |line| lines.push((i, line));
            push(Heading);
            if let Table { row_actions, .. } = b {
                self.tables.insert(
                    i,
                    TableLayout {
                        actions: row_actions.iter().map(Action::from).collect(),
                        ..Default::default()
                    },
                );
            }
            let n = match b {
                Actions { .. } => continue,
                Services { rows, issue } => {
                    if issue.is_some() {
                        push(Failure)
                    }
                    push(Columns);
                    rows.len()
                }
                Ports { rows, .. } => {
                    push(Columns);
                    rows.len()
                }
                Logs { rows, issue } => {
                    if issue.is_some() {
                        push(Failure)
                    }
                    rows.len()
                }
                Table { load, .. } | Status { load, .. } => {
                    if load.failure.is_some() {
                        push(Failure)
                    }
                    if !load.loaded {
                        if load.loading {
                            push(Reading)
                        }
                        continue;
                    }
                    if let Table { count, .. } = b {
                        push(Columns);
                        *count as usize
                    } else if matches!(b,Status{values,..} if !values.is_empty()) {
                        push(Facts);
                        if load.truncated.is_some() {
                            push(Cut)
                        }
                        continue;
                    } else {
                        0
                    }
                }
            };
            if n == 0 {
                push(Empty)
            }
            for j in 0..n {
                push(Row(j as u32))
            }
            if matches!(b,Table{load,..}|Status{load,..} if load.truncated.is_some()) {
                push(Cut)
            }
        }
        let prefix = self.lines.iter().zip(&lines).take_while(|(a, b)| a == b).count();
        let suffix = self.lines[prefix..]
            .iter()
            .rev()
            .zip(lines[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        if prefix + suffix != self.lines.len() || lines.len() != self.lines.len() {
            self.scroll.splice(prefix..self.lines.len() - suffix, lines.len() - prefix - suffix);
            self.lines = lines;
        }
    }
}
pub(super) fn page(root: Entity<Store>, state: &ManageStore, width: f32) -> impl IntoElement + use<> {
    let scroll = state.plugins.layout.scroll.clone();
    let version = state.snapshot.plugin_page_version;
    let area = gpui_kit::list(scroll.clone(), move |idx, _, cx| {
        let store = root.read(cx).features.manage.clone();
        store.update(cx, |m, cx| {
            let s = &mut m.plugins;
            let Some((i, line)) = s.layout.lines.get(idx).copied().filter(|_| version == m.snapshot.plugin_page_version) else {
                return div().into_any_element();
            };
            let b = &s.page.as_ref().unwrap().blocks[i];
            let theme = root.read(cx).theme();
            let view = Block { store: &store, theme, width };
            if let (Table { query, columns, .. }, Line::Row(j)) = (b, line) {
                let row = s.rows.get_mut(query).and_then(|rows| {
                    rows.row(j, |offset, n| {
                        #[cfg(test)]
                        s.layout.reads.set(s.layout.reads.get() + 1);
                        let data = m.model.plugin_rows(query.clone(), offset, n);
                        (
                            data.version,
                            data.rows.into_iter().enumerate().map(|(n, r)| Row::new(query, offset + n as u32, r)).collect(),
                        )
                    })
                });
                let Some(row) = row else {
                    return ui::panel_table_row(false, false, theme).into_any_element();
                };
                let table = s.layout.tables.get_mut(&i).unwrap();
                if table.size != (width, theme.metrics.scale) {
                    table.widths = view.widths(columns, !table.actions.is_empty());
                    table.size = (width, theme.metrics.scale)
                }
                return view.row(row, columns, table).into_any_element();
            }
            div().id(("plugins-line", idx)).child(view.line(i, line, m)).into_any_element()
        })
    })
    .size_full();
    let axis = ui::ScrollAxis::Vertical;
    ui::reveal(div().id("plugins-page-body"), std::rc::Rc::new(scroll.clone()), axis)
        .debug_selector(|| "plugins-page".into())
        .flex_1()
        .min_h_0()
        .child(ui::viewport("plugins-page-scroll", area, scroll, axis))
}
struct Block<'a> {
    store: &'a Entity<ManageStore>,
    theme: &'a Theme,
    width: f32,
}
fn request(store: &Entity<ManageStore>, id: &str, key: Option<SharedString>, cx: &mut App) {
    store.update(cx, |m, cx| m.started(m.model.request_plugin_action(id.into(), key.map(|k| k.to_string())), cx))
}
impl Block<'_> {
    fn line(&self, i: usize, line: Line, state: &ManageStore) -> Div {
        let b = &state.plugins.page.as_ref().unwrap().blocks[i];
        let theme = self.theme;
        let m = &theme.metrics;
        let pad = |e: Div| e.px(px(m.spacing[2]));
        let quiet = || pad(div()).min_h(px(m.h32)).text_color(theme.color(TextTertiary));
        let load = match b {
            Table { load, .. } | Status { load, .. } => Some(load),
            _ => None,
        };
        match line {
            Line::Heading => {
                let (title, buttons): (_, &[PluginAct]) = match b {
                    Services { .. } => (t("plugin-view-services"), &[]),
                    Ports { .. } => (t("plugin-view-ports"), &[]),
                    Logs { .. } => (t("plugin-view-logs"), &[]),
                    Actions { actions } => (String::new(), actions),
                    Table { title, actions, .. } | Status { title, actions, .. } => (title.clone(), actions),
                };
                let mut row = pad(div())
                    .debug_selector(move || format!("plugins-block-{i}"))
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[1]))
                    .pt(px(m.spacing[2]))
                    .min_h(px(m.h32))
                    .child(div().map(ui::heading(theme)).child(title));
                if load.is_some_and(|l| l.loading && l.loaded) {
                    row = row.child(ui::spinner(theme))
                }
                row.child(div().flex_1())
                    .children(buttons.iter().map(|a| self.action(&Action::from(a), None, matches!(b, Table { .. }))))
            }
            Line::Reading => quiet()
                .debug_selector(|| "plugins-reading".into())
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .child(ui::spinner(theme))
                .child(t("plugin-view-reading")),
            Line::Empty => quiet().debug_selector(|| "plugins-empty".into()).child(t("plugin-view-empty")),
            Line::Cut => quiet().debug_selector(|| "plugins-cut".into()).children(load.and_then(|l| l.truncated.clone())),
            Line::Failure => {
                let issue = match b {
                    Services { issue, .. } | Logs { issue, .. } => issue.as_ref(),
                    _ => load.and_then(|l| l.failure.as_ref()),
                };
                pad(problem(issue.unwrap(), theme))
            }
            Line::Facts => self.facts(b),
            Line::Columns | Line::Row(_) => self.table(
                b,
                state,
                match line {
                    Line::Row(n) => Some(n as usize),
                    _ => None,
                },
            ),
        }
    }
    fn facts(&self, b: &PluginBlock) -> Div {
        let theme = self.theme;
        let m = &theme.metrics;
        let mut grid = div().flex().flex_col().gap(px(m.spacing[1])).px(px(m.spacing[2])).py(px(m.spacing[1]));
        let gap = m.spacing[5];
        let room = self.width - 2. * m.spacing[2];
        let n = (((room + gap) / (224. * m.scale + gap)) as usize).max(1);
        if let Status { values, .. } = b {
            for facts in values.chunks(n) {
                let mut row = div().flex().gap(px(gap));
                for (idx, f) in facts.iter().enumerate() {
                    row = row.child(
                        div()
                            .debug_selector(move || format!("plugins-fact-{idx}"))
                            .w(px((room + gap) / n as f32 - gap))
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(m.spacing[0]))
                            .child(div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(f.label.clone()))
                            .child(
                                div()
                                    .font_family(theme.terminal_family.clone())
                                    .font_features(ui::numeric())
                                    .whitespace_normal()
                                    .when(f.value.quiet, |d| d.text_color(theme.color(TextTertiary)))
                                    .child(base::SelectableText::new(SharedString::from(f.id.clone()), f.value.text.clone())),
                            ),
                    )
                }
                grid = grid.child(row)
            }
        }
        grid
    }
    fn widths(&self, columns: &[PluginColumn], row_actions: bool) -> Vec<f32> {
        plugin_columns(
            PluginTable::Data { row_actions },
            &columns.iter().map(|c| c.kind).collect::<Vec<_>>(),
            self.width,
            self.theme.metrics.scale,
        )
    }
    fn table(&self, b: &PluginBlock, state: &ManageStore, index: Option<usize>) -> Div {
        let theme = self.theme;
        let m = &theme.metrics;
        let mut row = ui::panel_table_row(index.is_none(), false, theme).when(index.is_none(), |r| r.debug_selector(|| "plugins-columns".into()));
        let (widths, labels) = match b {
            Table { columns, row_actions, .. } => {
                for (i, (col, width)) in columns.iter().zip(self.widths(columns, !row_actions.is_empty())).enumerate() {
                    row = row.child(column_cell(("label", i), col.label.clone().into(), col.kind, theme).w(px(width)))
                }
                return row;
            }
            Logs { rows, .. } => {
                let r = &rows[index.unwrap()];
                let id = r.index;
                let owner = self.store.clone();
                let mut button = ui::button(t("plugin-view-in-logs"), ButtonKind::Text, ControlSize::Compact)
                    .icon(Glyph::ArrowRight)
                    .id(("plugins-in-logs", id as usize))
                    .on_click(move |_, _, cx| owner.update(cx, |m, cx| m.started(m.model.show_plugin_log(id), cx)));
                if let Some(reason) = &r.blocked {
                    button = button.blocked(reason.clone().into())
                }
                return row
                    .child(
                        ui::clipped("log", r.title.clone(), theme)
                            .text_ellipsis_middle()
                            .min_w_0()
                            .flex_1()
                            .font_family(theme.terminal_family.clone()),
                    )
                    .child(button.build(theme).description(r.title.clone()));
            }
            Services { .. } => (
                plugin_columns(PluginTable::Services, &[], self.width, m.scale),
                vec!["plugin-view-unit", "plugin-view-status", "plugin-view-description"],
            ),
            Ports { current, .. } => (
                plugin_columns(PluginTable::Ports { current: *current }, &[], self.width, m.scale),
                vec!["ui-editor-port", "plugin-view-use", "plugin-view-current", "plugin-view-firewall"],
            ),
            _ => return row,
        };
        let cell = |i: usize, text: String| ui::clipped(("cell", i), text, theme).w(px(widths[i])).min_w_0();
        let Some(idx) = index else {
            for (i, key) in labels.iter().enumerate() {
                if widths[i] > 0. {
                    row = row.child(cell(i, t(key)))
                }
            }
            return row;
        };
        let mut commands = div().flex_1().min_w_0().flex().items_center().justify_end().gap(px(m.spacing[0]));
        match b {
            Services { rows, .. } => {
                let r = &rows[idx];
                let dot = match r.dot {
                    ManageDot::Ok => ui::Status::Ok,
                    ManageDot::Alert => ui::Status::Alert,
                    ManageDot::Warn => ui::Status::Warn,
                    ManageDot::Offline => ui::Status::Offline,
                };
                row = row
                    .child(cell(0, r.unit.clone()).text_ellipsis_middle().font_family(theme.terminal_family.clone()))
                    .child(
                        div()
                            .w(px(widths[1]))
                            .flex()
                            .items_center()
                            .gap(px(m.spacing[0]))
                            .when(!r.commands.is_empty(), |d| d.child(ui::status_dot("status", dot, theme)))
                            .child(r.state.clone())
                            .when_some(r.state_note.clone(), |d, n| {
                                d.child(ui::clipped("note", n, theme).min_w_0().text_color(theme.color(TextTertiary)))
                            }),
                    )
                    .child(cell(2, r.description.clone()).text_color(theme.color(TextSecondary)));
                for &action in &r.commands {
                    let key = match action {
                        ServiceAction::Start => "plugin-view-start",
                        ServiceAction::Restart => "plugin-view-restart",
                        ServiceAction::Stop => "plugin-view-stop",
                        _ => continue,
                    };
                    let owner = self.store.clone();
                    let unit = r.unit.clone();
                    commands = commands.child(
                        ui::button(t(key), ButtonKind::Secondary, ControlSize::Compact)
                            .disabled(state.refused(ManageAction::Service {
                                scope: ManageScope::System,
                                unit: unit.clone(),
                                action,
                            }))
                            .on_click(move |_, _, cx| owner.update(cx, |m, cx| m.started(m.model.plugin_service(unit.clone(), action), cx)))
                            .build(theme)
                            .description(r.unit.clone()),
                    )
                }
            }
            Ports { rows, .. } => {
                let r = &rows[idx];
                let id = r.index;
                let owner = self.store.clone();
                row = row
                    .child(cell(0, r.port.clone()).font_family(theme.terminal_family.clone()).text_ellipsis_middle())
                    .child(cell(1, r.label.clone()))
                    .when(widths[2] > 0., |d| {
                        d.child(cell(2, r.current.clone().unwrap_or_default()).font_features(ui::numeric()))
                    })
                    .child(cell(3, r.state.clone()).debug_selector(|| "plugins-port-state".into()));
                if r.busy {
                    commands = commands.child(ui::spinner(theme))
                } else if let Some(a) = &r.open {
                    let mut button = ui::button(a.title.clone(), ButtonKind::Secondary, ControlSize::Compact)
                        .id(("plugins-open-port", id as usize))
                        .disabled(state.refused(ManageAction::Firewall))
                        .on_click(move |_, _, cx| owner.update(cx, |m, cx| m.started(m.model.open_plugin_port(id), cx)));
                    if let Some(reason) = &a.blocked {
                        button = button.blocked(reason.clone().into())
                    }
                    commands = commands.child(button.build(theme).description(a.id.clone()))
                }
                if r.in_firewall {
                    let owner = self.store.clone();
                    let target = match (&r.open, &r.current) {
                        (Some(action), _) => action.id.clone(),
                        (None, Some(current)) => format!("{current}{}", r.port.trim_start_matches(|c: char| c.is_ascii_digit())),
                        (None, None) => r.port.clone(),
                    };
                    commands = commands.child(
                        ui::button(t("plugin-view-in-firewall"), ButtonKind::Text, ControlSize::Compact)
                            .id(("plugins-in-firewall", id as usize))
                            .icon(Glyph::ArrowRight)
                            .on_click(move |_, _, cx| owner.update(cx, |m, cx| m.set_section(ManageSection::Firewall, cx)))
                            .build(theme)
                            .description(target),
                    )
                }
            }
            _ => {}
        }
        row.child(commands)
    }
    fn row(&self, data: &Row, columns: &[PluginColumn], table: &TableLayout) -> impl IntoElement + use<> {
        let theme = self.theme;
        let actions = &table.actions;
        let mut row = ui::panel_table_row(false, false, theme).id(data.id.clone()).child(ui::RowHover);
        for (i, ((text, quiet), &w)) in data.cells.iter().zip(&table.widths).enumerate() {
            row = row.child(
                column_cell(("cell", i), text.clone(), columns[i].kind, theme)
                    .w(px(w))
                    .when(i == 0, |e| e.font_family(theme.terminal_family.clone()).text_ellipsis_middle())
                    .when(*quiet, |e| e.text_color(theme.color(TextTertiary))),
            )
        }
        if let Some(key) = &data.key
            && !actions.is_empty()
        {
            let mut cell = div()
                .debug_selector(|| "plugins-actions".into())
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(theme.metrics.spacing[0]));
            if actions.len() >= 3 {
                let items = actions
                    .iter()
                    .map(|a| {
                        let owner = self.store.clone();
                        let id = a.id.clone();
                        let key = key.clone();
                        let mut item = ui::MenuItem::new(a.title.clone(), if a.danger { Glyph::Trash } else { Glyph::Puzzle }, move |_, cx| {
                            request(&owner, &id, Some(key.clone()), cx)
                        })
                        .disabled(a.blocked.is_some() || a.busy);
                        item.destructive = a.danger;
                        item
                    })
                    .collect();
                let trigger = ui::icon_button(t("plugin-view-more"), Glyph::DotsThree, ui::IconButtonSize::Inline)
                    .look(ui::IconLook::Bare)
                    .trigger(theme);
                cell = cell
                    .debug_selector(|| "plugins-action-menu".into())
                    .child(ui::menu(items).build("plugins-row-menu", trigger, theme))
            } else {
                cell = cell.children(actions.iter().map(|a| self.action(a, Some(key.clone()), false)))
            }
            row = row.child(ui::row_actions(cell, actions.iter().any(|a| a.busy), theme))
        } else if let Some(note) = &data.note {
            row = row.child(
                div()
                    .debug_selector(|| "plugins-row-note".into())
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_end()
                    .child(ui::clipped("note", note.clone(), theme).min_w_0().text_color(theme.color(TextTertiary))),
            )
        }
        row
    }
    fn action(&self, a: &Action, key: Option<SharedString>, plus: bool) -> AnyElement {
        let theme = self.theme;
        let owner = self.store.clone();
        let id = a.id.clone();
        let mut b = ui::button(
            a.title.clone(),
            match (key.is_some(), a.danger) {
                (true, true) => ButtonKind::DangerText,
                (true, false) => ButtonKind::Text,
                (false, _) => ButtonKind::Secondary,
            },
            if key.is_some() { ControlSize::Compact } else { ControlSize::Regular },
        )
        .id(a.button.clone());
        if plus {
            b = b.icon(Glyph::Plus)
        }
        if let Some(reason) = &a.blocked {
            b = b.blocked(reason.clone())
        }
        let target = key.clone();
        b = b.on_click(move |_, _, cx| request(&owner, &id, key.clone(), cx));
        if a.busy {
            return ui::action_button(b, ui::ActionState::Busy(Duration::MAX), theme).into_any_element();
        }
        let mut face = b.build(theme);
        if let Some(key) = target {
            face = face.description(key)
        }
        face.into_any_element()
    }
}
fn column_cell(id: (&'static str, usize), text: SharedString, kind: PluginColumnKind, theme: &Theme) -> ui::Clipped {
    ui::clipped(id, text, theme).when(matches!(kind, PluginColumnKind::Number | PluginColumnKind::Bytes), |e| {
        e.text_right().font_features(ui::numeric())
    })
}
fn problem(issue: &PluginText, theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .debug_selector(|| "plugins-failure".into())
        .flex()
        .flex_col()
        .gap(px(m.spacing[0]))
        .py(px(m.spacing[1]))
        .child(ui::alert_text("plugins-failure-text", t("plugin-view-unreadable"), theme).text_color(theme.color(Text)))
        .child(base::SelectableText::new("message", issue.message.clone()))
        .when_some(issue.detail.clone(), |e, d| {
            e.child(
                div()
                    .font_family(theme.terminal_family.clone())
                    .text_size(px(m.caption))
                    .child(base::SelectableText::new("detail", d)),
            )
        })
}
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{
        bridge::draw,
        manage::{plugins::tests::click, tests::Scene},
        shell::tests::shutdown,
        shot::finish_frames,
    };
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
    use rokan_app::backend::mock::method::MANAGE;
    pub(in crate::manage) fn selected(cx: &mut TestAppContext, host: u32) -> (Scene, &mut VisualTestContext) {
        let (s, cx) = Scene::ready(cx, host, ManageSection::Plugins);
        click(cx, if host == 0 { "postgresql" } else { "redis" });
        s.wait(cx, |m| {
            m.model.settled()
                && m.plugins.page.as_ref().is_some_and(|page| {
                    page.blocks.iter().all(|b| match b {
                        Table { load, .. } | Status { load, .. } => load.loaded && !load.loading,
                        _ => true,
                    })
                })
        });
        finish_frames(cx);
        (s, cx)
    }
    #[gpui_kit::test]
    fn blocks_follow_the_page_order(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 0);
        let mut y = px(0.);
        for id in ["plugins-block-0", "plugins-block-1", "plugins-block-2"] {
            let b = cx.debug_bounds(id).unwrap();
            assert!(b.top() > y);
            y = b.top();
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn block_states(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 0);
        for (loaded, loading, failed, n, cut) in [
            (false, true, false, 0, false),
            (true, true, false, 1, false),
            (false, false, true, 0, false),
            (true, false, true, 1, false),
            (true, false, false, 0, false),
            (true, false, false, 1, true),
        ] {
            s.store.update(cx, |m, cx| {
                let page = m.plugins.page.as_mut().unwrap();
                page.blocks.retain(|b| matches!(b, PluginBlock::Table { .. }));
                page.blocks.truncate(1);
                let PluginBlock::Table { load, count, .. } = &mut page.blocks[0] else {
                    panic!()
                };
                load.loaded = loaded;
                load.loading = loading;
                *count = n;
                load.failure = failed.then(|| rokan_app::plugins::PluginText {
                    message: "failed".into(),
                    detail: Some("reason".into()),
                });
                load.truncated = cut.then(|| "plugins-cut".into());
                m.plugins.layout.sync(m.plugins.page.as_ref());
                cx.notify()
            });
            draw(cx);
            for (id, want) in [
                ("plugins-reading", loading && !loaded),
                ("plugins-failure", failed),
                ("plugins-empty", loaded && n == 0),
                ("plugins-cut", cut),
                ("plugins-columns", loaded),
            ] {
                assert_eq!(cx.debug_bounds(id).is_some(), want, "{id}")
            }
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn thousand_rows_read_pages_only(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 0);
        s.store.update(cx, |m, cx| {
            let page = m.plugins.page.as_mut().unwrap();
            page.blocks.retain(|b| matches!(b, PluginBlock::Table { .. }));
            page.blocks.truncate(1);
            let PluginBlock::Table { count, query, version, .. } = &mut page.blocks[0] else {
                panic!()
            };
            *count = 1000;
            m.plugins.layout.reads.set(0);
            m.plugins.rows.clear();
            m.plugins.rows.entry(query.clone()).or_default().update(*version, 1000, vec![*version; 5]);
            m.plugins.layout.sync(m.plugins.page.as_ref());
            cx.notify()
        });
        draw(cx);
        let list = s.store.read_with(cx, |m, _| m.plugins.layout.scroll.clone());
        list.scroll_to_reveal_item(920);
        draw(cx);
        let top = list.logical_scroll_top();
        assert!(top.item_ix > 800);
        s.store.update(cx, |m, cx| {
            m.plugins.layout.sync(m.plugins.page.as_ref());
            cx.notify()
        });
        draw(cx);
        assert_eq!(list.logical_scroll_top().item_ix, top.item_ix);
        s.store.read_with(cx, |m, _| assert_eq!(m.plugins.layout.reads.get(), 2));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn row_without_key_has_no_actions(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 0);
        s.store.update(cx, |m, cx| {
            for b in &m.plugins.page.as_ref().unwrap().blocks {
                if let PluginBlock::Table { query, version, count, .. } = b {
                    let cache = m.plugins.rows.get_mut(query).unwrap();
                    *cache = Default::default();
                    cache.update(*version, *count, vec![*version]);
                    cache.row(0, |_, _| {
                        (
                            *version,
                            vec![
                                Row::new(
                                    query,
                                    0,
                                    PluginTableRow {
                                        key: None,
                                        cells: vec![],
                                        note: Some("missing".into())
                                    }
                                );
                                *count as usize
                            ],
                        )
                    });
                }
            }
            cx.notify()
        });
        draw(cx);
        assert!(cx.debug_bounds("plugins-row-note").is_some() && cx.debug_bounds("plugins-actions").is_none());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn three_row_actions_choose_the_target_from_the_menu(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 0);
        s.store.update(cx, |m, cx| {
            for b in &mut m.plugins.page.as_mut().unwrap().blocks {
                if let PluginBlock::Table { row_actions, .. } = b {
                    *row_actions = row_actions.iter().cycle().take(3).cloned().collect()
                }
            }
            m.plugins.layout.sync(m.plugins.page.as_ref());
            cx.notify()
        });
        draw(cx);
        let trigger = |cx: &mut VisualTestContext| {
            cx.update(|w, _| {
                w.within("plugins-row/databases/key/billing")
                    .find(SharedString::from(t("plugin-view-more")))
                    .bounds()
                    .center()
            })
        };
        let at = trigger(cx);
        cx.simulate_mouse_move(at, None, Default::default());
        draw(cx);
        finish_frames(cx);
        let at = trigger(cx);
        cx.simulate_click(at, Default::default());
        draw(cx);
        finish_frames(cx);
        let item = cx.update(|w, _| w.find(("menu-item", 2usize)).bounds().center());
        cx.simulate_click(item, Default::default());
        draw(cx);
        finish_frames(cx);
        assert!(matches!(s.core.manage().plugin_dialog(),Some(PluginDialog::Action{form}) if form.row.as_deref()==Some("billing")));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn log_and_firewall_links_change_section(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 0);
        for (id, section) in [("plugins-in-firewall", ManageSection::Firewall), ("plugins-in-logs", ManageSection::Logs)] {
            if section == ManageSection::Firewall {
                s.store.update(cx, |m, cx| {
                    for b in &mut m.plugins.page.as_mut().unwrap().blocks {
                        if let Ports { rows, .. } = b {
                            rows[0].in_firewall = true;
                            rows[0].open = None;
                        }
                    }
                    cx.notify()
                });
                draw(cx);
            }
            click(cx, (id, 0usize));
            s.wait(cx, |m| m.section() == section && m.model.settled());
            s.store.update(cx, |m, cx| m.set_section(ManageSection::Plugins, cx));
            s.wait(cx, |m| m.plugins.page.is_some() && m.model.settled());
            finish_frames(cx)
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn port_step_shows_the_plugin_note(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 4);
        click(cx, ("plugins-open-port", 0usize));
        s.wait(cx, |m| m.firewall.guard.question.is_some());
        finish_frames(cx);
        assert!(s.shell.read_with(cx, |sh, _| sh.sheet.is_some()));
        assert!(s.core.mock_hold(MANAGE.into()));
        s.store.update(cx, |m, cx| {
            let id = m.firewall.guard.question.as_ref().unwrap().ticket;
            m.started(m.model.answer_firewall(id, true, false), cx);
            assert!(m.plugins.pane.port_note.is_some())
        });
        assert!(s.core.mock_release(MANAGE.into()));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn restarting_a_plugin_service_uses_the_service_question(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 4);
        click(cx, gpui_kit::SharedString::from(t("plugin-view-restart")));
        finish_frames(cx);
        assert!(s.store.read_with(cx, |m, _| m.services.pane.pending.is_some()));
        assert!(s.shell.read_with(cx, |sh, _| sh.sheet.is_some()));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn inserting_a_row_retargets_the_hovered_action(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 0);
        let bounds = |cx: &mut VisualTestContext| cx.update(|w, _| w.within("plugins-row/databases/key/billing").find("plugins-act-drop_database").bounds());
        let at = bounds(cx).center();
        cx.simulate_mouse_move(at, None, Default::default());
        draw(cx);
        finish_frames(cx);
        let shown = bounds(cx);
        s.store.update(cx, |m, cx| m.started(m.model.refresh_plugin_page(), cx));
        s.wait(cx, |m| {
            m.model.settled()
                && m.plugins
                    .page
                    .as_ref()
                    .is_some_and(|page| page.blocks.iter().all(|b| !matches!(b,Table{load,..} if load.loading)))
        });
        draw(cx);
        assert_eq!(bounds(cx), shown);
        s.store.update(cx, |m, cx| {
            let page = m.plugins.page.as_mut().unwrap();
            for b in &mut page.blocks {
                if let Table { query, count, version, .. } = b
                    && query == "databases"
                {
                    let mut rows = m.model.plugin_rows(query.clone(), 0, *count).rows;
                    let mut extra = rows[0].clone();
                    extra.key = Some("another".into());
                    extra.cells[0].text = "another".into();
                    rows.insert(0, extra);
                    *count += 1;
                    let cache = m.plugins.rows.get_mut(query).unwrap();
                    *cache = Default::default();
                    cache.update(*version, *count, vec![*version]);
                    cache.row(0, |_, _| {
                        (*version, rows.drain(..).enumerate().map(|(i, r)| Row::new(query, i as u32, r)).collect())
                    });
                }
            }
            m.plugins.layout.sync(Some(page));
            cx.notify()
        });
        draw(cx);
        finish_frames(cx);
        assert!(bounds(cx).top() > shown.top());
        cx.simulate_click(shown.center(), Default::default());
        draw(cx);
        assert!(matches!(s.core.manage().plugin_dialog(),Some(PluginDialog::Action{form}) if form.row.as_deref()==Some("app")));
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn headline_and_row_actions_share_the_right_edge(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 4);
        cx.update(|w, _| {
            assert_eq!(
                w.find("plugins-update").bounds().right(),
                w.find(SharedString::from(t("plugin-view-stop"))).bounds().right()
            )
        });
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn pending_service_disables_all_its_commands(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 4);
        click(cx, SharedString::from(t("plugin-view-restart")));
        assert!(s.core.mock_hold(MANAGE.into()));
        s.store.update(cx, |m, cx| {
            let id = m.services.pane.pending.as_ref().unwrap().ticket;
            m.started(m.model.answer_service(id, true), cx)
        });
        finish_frames(cx);
        let disabled = cx.update(|w, _| w.try_find(SharedString::from(t("plugin-view-stop"))).and_then(|b| b.disabled()));
        assert!(s.core.mock_release(MANAGE.into()));
        assert_eq!(disabled, Some(true));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn pending_firewall_change_disables_another_port(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 4);
        click(cx, ("plugins-open-port", 0usize));
        s.wait(cx, |m| m.firewall.guard.question.is_some());
        assert!(s.core.mock_hold(MANAGE.into()));
        s.store.update(cx, |m, cx| {
            let id = m.firewall.guard.question.as_ref().unwrap().ticket;
            let old = m.plugins.page.clone();
            m.started(m.model.answer_firewall(id, true, false), cx);
            m.plugins.page = old;
        });
        draw(cx);
        let disabled = cx.update(|w, _| w.try_find(("plugins-open-port", 0usize)).and_then(|b| b.disabled()));
        assert!(s.core.mock_release(MANAGE.into()));
        assert_eq!(disabled, Some(true));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn disabled_action_describes_target_and_reason(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 4);
        for (current, target, open) in [(Some("6380"), "6380/TCP", true), (Some("6380"), "6380/TCP", false), (None, "6379/TCP", false)] {
            s.store.update(cx, |m, cx| {
                for b in &mut m.plugins.page.as_mut().unwrap().blocks {
                    if let Ports { rows, .. } = b {
                        let row = &mut rows[0];
                        row.current = current.map(str::to_owned);
                        row.in_firewall = true;
                        if open {
                            let a = row.open.as_mut().unwrap();
                            a.id = target.into();
                            a.blocked = Some("blocked".into());
                        } else {
                            row.open = None
                        }
                    }
                }
                cx.notify()
            });
            draw(cx);
            cx.update(|w, _| {
                assert_eq!(w.find(("plugins-in-firewall", 0usize)).description(), Some(target));
                if open {
                    let button = w.find(("plugins-open-port", 0usize));
                    let d = button.description().unwrap();
                    assert!(d.contains(target) && d.contains("blocked"), "{d}")
                }
            });
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn missing_port_value_reserves_the_same_column(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 4);
        let [empty, missing] = [Some(String::new()), None].map(|value| {
            s.store.update(cx, |m, cx| {
                for b in &mut m.plugins.page.as_mut().unwrap().blocks {
                    if let Ports { current, rows, .. } = b {
                        *current = true;
                        rows[0].current = value.clone();
                    }
                }
                cx.notify()
            });
            draw(cx);
            cx.debug_bounds("plugins-port-state").unwrap().left()
        });
        assert_eq!(empty, missing);
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn facts_leave_twenty_four_pixels_between_columns(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 4);
        assert_eq!(
            cx.debug_bounds("plugins-fact-1").unwrap().left() - cx.debug_bounds("plugins-fact-0").unwrap().right(),
            px(24.)
        );
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn numeric_headings_and_cells_align_right(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 0);
        s.root.read_with(cx, |root, _| {
            for id in ["label", "cell"] {
                for kind in [PluginColumnKind::Number, PluginColumnKind::Bytes] {
                    let mut cell = column_cell((id, 2), "Value".into(), kind, root.theme());
                    assert_eq!(cell.style().text.text_align, Some(gpui_kit::TextAlign::Right));
                }
            }
        });
        shutdown(&s.root, cx)
    }
}
