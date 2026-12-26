//! Mirrors RokanViews/Import/ImportRows.swift.
//! Keep record indices distinct from preview positions and key indices.
use super::*;
use gpui_kit::Div;
use rokan_app::import::{ImportRow, ImportSection, ReportView};

pub(super) struct Section {
    pub(super) heading: SharedString,
    visible: usize,
}

pub(super) fn sections(snapshot: &ImportSnapshot, home: Option<&str>) -> Vec<Section> {
    let heading = |section: &ImportSection| {
        let title = if section.group.is_empty() {
            t("ui-group-none")
        } else if snapshot.kind == SourceKind::SshConfig {
            abbreviate(&section.group, home)
        } else {
            section.group.clone()
        };
        let n = section.rows.len() + section.skipped.len();
        label_args("ui-import-section".into(), [("group".into(), title), ("n".into(), n.to_string())].into()).into()
    };
    let section = |section| Section {
        heading: heading(section),
        visible: 0,
    };
    snapshot.sections.iter().map(section).collect()
}

struct Grid {
    cells: [f32; 5],
    gap: f32,
    inset: f32,
}
impl Grid {
    fn new(theme: &Theme, width: f32) -> Self {
        let m = &theme.metrics;
        let mut cells = [0.16, 0.17, 0.1, 0.14, 0.09].map(|fraction| width * fraction);
        cells[0] += m.icon_small + m.spacing[2];
        Self {
            cells,
            gap: m.spacing[2],
            inset: m.spacing[4],
        }
    }
    fn line(&self) -> Div {
        div().flex().items_center().gap(px(self.gap)).px(px(self.inset))
    }
    fn cell(&self, index: usize) -> Div {
        div().w(px(self.cells[index])).flex_none().when(index == 0, |e| e.flex()).truncate()
    }
}

fn state(disabled: bool) -> ButtonState {
    if disabled { ButtonState::Disabled } else { ButtonState::Normal }
}

impl Importer {
    pub(super) fn columns(&self, width: f32, cx: &Context<Self>) -> Div {
        let theme = self.store.read(cx).theme();
        let grid = Grid::new(theme, width);
        let summary = &self.snapshot.summary;
        let (ready, selected) = (summary.ready, summary.selected);
        let all = ready > 0 && ready == selected;
        let change = cx.listener(move |s, _: &gpui_kit::ClickEvent, _, cx| {
            s.import.select_all(!all);
            s.refresh(Ok(()), cx)
        });
        let check = ui::labeled_checkbox(t("hosts-column-name"), all, selected > 0 && !all, state(self.busy() || ready == 0), theme)
            .on_change(move |_, e, w, cx| change(e, w, cx));
        grid.line()
            .flex_none()
            .h(px(theme.metrics.h28))
            .text_color(theme.color(TextTertiary))
            .text_size(px(theme.metrics.caption))
            .child(grid.cell(0).child(check))
            .children(
                ["ui-import-address", "hosts-column-user", "hosts-column-auth", "ui-editor-jump"]
                    .iter()
                    .enumerate()
                    .map(|(i, key)| grid.cell(i + 1).child(t(key))),
            )
            .child(t("hosts-column-status"))
    }

    pub(super) fn rows(&mut self, width: f32, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let grid = Grid::new(self.store.read(cx).theme(), width);
        let motion = self.store.read(cx).theme().motion;
        let mut groups = Vec::with_capacity(self.sections.len());
        let mut end = 0;
        for (id, section) in self.sections.iter_mut().enumerate() {
            let shown = &self.snapshot.sections[id];
            let folded = self.folded.contains(&shown.group);
            let count = shown.rows.len() + shown.skipped.len();
            let fold = ui::motion::expansion(("import-fold", id), !folded, motion, w, cx).rows(count);
            let fades = fold.fades("import-fade", id, w, cx);
            end += 1;
            let visible = if fold.shown() { count } else { 0 };
            if section.visible != visible {
                self.list.splice(end..end + section.visible, visible);
                section.visible = visible;
            }
            end += visible;
            groups.push((end, fold, fades));
        }
        let item = cx.processor(move |s, index: usize, _, cx| {
            let id = groups.partition_point(|(last, _, _)| *last <= index);
            let line = if id == groups.len() {
                s.key_line(index - end, &grid, cx)
            } else {
                let start = if id == 0 { 0 } else { groups[id - 1].0 };
                let (_, fold, fades) = &groups[id];
                s.section_line(id, index - start, &grid, *fold, fades, cx)
            };
            div().id(("import-entry", index)).w(px(width)).child(line).into_any_element()
        });
        let list = gpui_kit::list(self.list.clone(), item)
            .with_sizing_behavior(gpui_kit::ListSizingBehavior::Infer)
            .min_h_0()
            .w_full();
        crate::ui::viewport("import-rows", list, self.list.clone(), crate::ui::ScrollAxis::Vertical)
    }

    fn section_line(
        &self,
        id: usize,
        offset: usize,
        grid: &Grid,
        fold: ui::motion::Expansion,
        fades: &ui::motion::Fades,
        cx: &Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let section = &self.snapshot.sections[id];
        let title = &self.sections[id].heading;
        let folded = self.folded.contains(&section.group);
        if offset == 0 {
            let heading = ui::disclosure(
                ("import-section", id),
                format!("{title} {}", t(if folded { "ui-group-expand" } else { "ui-group-collapse" })),
                !folded,
            )
            .caret(m.caption, TextTertiary)
            .build(theme)
            .disabled(self.busy())
            .flex_none()
            .h(px(m.h28))
            .px(px(grid.inset))
            .gap(px(m.spacing[1]))
            .justify_start()
            .bg(theme.color(Panel))
            .border_b(px(m.separator))
            .border_color(theme.color(Hairline))
            .text_size(px(m.caption))
            .text_color(theme.color(TextTertiary))
            .child(title.clone())
            .on_click(cx.listener(move |s, _, _, cx| {
                let group = &s.snapshot.sections[id].group;
                if !s.folded.remove(group) {
                    s.folded.insert(group.clone());
                }
                cx.notify()
            }));

            return heading.into_any_element();
        }
        let row = match section.rows.get(offset - 1) {
            Some(&position) => self.row(&self.snapshot.rows[position as usize], grid, folded, cx),
            None => {
                let skipped = &self.snapshot.skipped[section.skipped[offset - 1 - section.rows.len()] as usize];
                grid.line()
                    .min_h(px(theme.metrics.h32))
                    .text_color(theme.color(TextTertiary))
                    .child(
                        grid.cell(0)
                            .child(ui::labeled_checkbox(skipped.name.clone(), false, false, ButtonState::Disabled, theme)),
                    )
                    .child(
                        div()
                            .w(px(grid.cells[1..].iter().sum::<f32>() + grid.gap * 3.))
                            .font_family(theme.terminal_family.clone())
                            .truncate()
                            .child(abbreviate(&skipped.origin, self.home.as_deref())),
                    )
                    .child(div().flex_1().child(skipped.reason.clone()))
            }
        };

        fold.clip(
            "fold",
            div()
                .opacity(fades.row(offset - 1))
                .border_b(px(m.separator))
                .border_color(theme.color(Hairline))
                .child(row),
            m.h32,
        )
        .into_any_element()
    }

    fn key_line(&self, offset: usize, grid: &Grid, cx: &Context<Self>) -> gpui_kit::AnyElement {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        if offset == 0 {
            return div()
                .flex()
                .items_center()
                .h(px(m.h28))
                .px(px(grid.inset))
                .bg(theme.color(Panel))
                .text_size(px(m.caption))
                .text_color(theme.color(TextTertiary))
                .child(t("ui-import-keys"))
                .into_any_element();
        }
        let key = &self.snapshot.keys[offset - 1];
        let index = key.index;
        let on = key.import;
        let change = cx.listener(move |s, _: &gpui_kit::ClickEvent, w, cx| s.key_import(index, !on, w, cx));
        let name = key
            .path
            .as_deref()
            .map(|p| abbreviate(p, self.home.as_deref()))
            .unwrap_or_else(|| t("ui-import-keys"));
        let check = ui::labeled_checkbox(name, on, false, state(self.busy() || !key.usable || key.path.is_none()), theme)
            .on_change(move |_, e, w, cx| change(e, w, cx));
        let line = div()
            .flex()
            .items_center()
            .min_h(px(m.h32))
            .gap(px(grid.gap))
            .child(div().flex().flex_1().min_w_0().truncate().child(check))
            .child(
                div()
                    .text_size(px(m.caption))
                    .text_color(theme.color(if key.usable { TextSecondary } else { StatusWarn }))
                    .child(key.state.clone()),
            );
        div()
            .id(("import-key", index as usize))
            .flex_none()
            .px(px(grid.inset))
            .border_b(px(m.separator))
            .border_color(theme.color(Hairline))
            .child(line)
            .when(on && key.encrypted, |e| {
                e.child(
                    div()
                        .w(px(m.sheet_width / 2.))
                        .pb(px(grid.gap))
                        .child(ui::text_input(&self.passphrases[&index], theme).label(t("ui-import-passphrase")).build()),
                )
            })
            .into_any_element()
    }

    fn row(&self, r: &ImportRow, grid: &Grid, folded: bool, cx: &Context<Self>) -> Div {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let index = r.index;
        let checked = r.action != RowAction::Skip;
        let disabled = self.busy() || folded;
        let change = cx.listener(move |s, _: &gpui_kit::ClickEvent, _, cx| s.refresh(s.import.set_selected(index, !checked), cx));
        let check =
            ui::labeled_checkbox(r.name.clone(), checked, false, state(disabled || !r.selectable), theme).on_change(move |_, e, w, cx| change(e, w, cx));
        let jump = if r.jump.is_empty() { "—".into() } else { r.jump.join(" → ") };
        let open = self.opened.contains(&index);
        let status = div()
            .flex_1()
            .text_color(theme.color(if checked { TextSecondary } else { TextTertiary }))
            .child(r.status.clone());
        let mut line = grid
            .line()
            .min_h(px(m.h32))
            .child(grid.cell(0).when(checked, |e| e.font_weight(crate::ui::MEDIUM)).child(check))
            .child(grid.cell(1).font_family(theme.terminal_family.clone()).child(format!("{}:{}", r.host, r.port)))
            .child(
                grid.cell(2)
                    .font_family(theme.terminal_family.clone())
                    .child(if r.user.is_empty() { "—".into() } else { r.user.clone() }),
            )
            .child(grid.cell(3).child(ui::clipped("auth", r.auth.clone(), theme)))
            .child(grid.cell(4).child(ui::clipped("jump", jump, theme)));
        if r.details.is_empty() {
            line = line.child(div().flex_1().child(ui::tooltip("status", r.help.clone(), status, theme)));
        } else {
            let action = t(if open { "ui-import-hide-details" } else { "ui-import-show-details" });
            let button = ui::control(("import-details", index as usize), format!("{} {action} {}", r.name, r.help), theme)
                .disabled(disabled)
                .flex_1()
                .justify_start()
                .child(status)
                .on_click(cx.listener(move |s, _, _, cx| {
                    if !s.opened.remove(&index) {
                        s.opened.insert(index);
                    }
                    cx.notify()
                }));
            line = line.child(div().flex_1().child(ui::with_help(button, r.help.clone(), theme)));
        }
        div().text_color(theme.color(TextSecondary)).child(line).when(open, |e| {
            e.child(
                div()
                    .pl(px(grid.inset + m.icon_small + grid.gap))
                    .pr(px(grid.inset))
                    .pb(px(grid.gap))
                    .child(r.details.join("\n")),
            )
        })
    }
}

pub(super) fn report(report: &ReportView, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let counts = [
        ("ui-import-create-n", report.created),
        ("ui-import-overwrite-n", report.overwritten),
        ("ui-import-keys-n", report.keys),
    ];
    let mut list = div()
        .debug_selector(|| "import-report".into())
        .flex()
        .flex_col()
        .gap(px(m.spacing[3]))
        .p(px(m.spacing[4]))
        .child(
            div()
                .flex()
                .gap(px(m.spacing[4]))
                .text_color(theme.color(TextEmphasis))
                .children(counts.map(|(id, n)| label_count(id.into(), n))),
        );
    for (title, entries) in [("ui-import-password-failed", &report.password_failed), ("ui-import-warnings", &report.warnings)] {
        if entries.is_empty() {
            continue;
        }
        list = list.child(
            div()
                .flex()
                .flex_col()
                .gap(px(m.spacing[1]))
                .child(div().text_color(theme.color(TextSecondary)).child(t(title)))
                .children(entries.iter().map(|entry| {
                    div().flex().gap(px(m.spacing[2])).child(entry.name.clone()).child(
                        div()
                            .flex_1()
                            .text_color(theme.color(StatusWarn))
                            .text_size(px(m.caption))
                            .child(entry.reason.clone()),
                    )
                })),
        );
    }
    list
}
