//! Mirrors RokanViews/Overview/Batch.swift and QuickMenu.swift. Confirm the immutable request of the core that the
//! dialog shows. Outputs are read again when the store changes, not for each frame.
//! The command is edited in the shared command field (ui::command_input), which keeps a quick command's line breaks
//! and tabs. Only a plain Enter asks to run, as in the Mac bar; filling puts the caret at the end, where a single-line
//! field leaves it.
//! While a window holds a `Claim`, the core lists all hosts in the table, also those that have a card otherwise.
use super::*;
use actions::{Actions, Question};
use gpui_kit::{
    Focusable as _, SharedString,
    base::input::{InputEvent, TextareaState},
};
use rokan_app::{
    app::{App as Core, AppError},
    batch::{BatchRequest, BatchRun, BatchStatus},
    hosts::Hosts,
    layout::{Dock, LayoutEdit, PanelSlot},
};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
};
use ui::{ButtonKind, ControlSize};

struct Claim(Arc<Hosts>, String);
impl Drop for Claim {
    fn drop(&mut self) {
        self.0.set_batch(self.1.clone(), false)
    }
}

#[derive(Default)]
pub(crate) struct State {
    claim: Option<Claim>,
    input: Option<Entity<TextareaState>>,
    pub checked: HashSet<String>,
    selected: std::cell::RefCell<Option<(u64, Rc<[String]>)>>,
    run: Option<u64>,
    pub(crate) expanded: HashSet<String>,
    full: HashSet<String>,
}
impl State {
    pub fn active(&self) -> bool {
        self.input.is_some()
    }
    fn select(&mut self, run: u64) {
        self.run = Some(run);
        self.expanded.clear();
        self.full.clear()
    }
}
pub(super) fn detail(request: &BatchRequest, theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .flex()
        .flex_col()
        .gap(px(m.spacing[2]))
        .child(
            ui::scroll("batch-line", div().max_h(px(m.h56 * 2.)), ui::ScrollAxis::Vertical)
                .font_family(theme.terminal_family.clone())
                .bg(theme.color(Terminal))
                .p(px(m.spacing[1]))
                .child(request.command.clone()),
        )
        .child(arg("ui-batch-targets", "count", request.targets.len().to_string()))
        .child(
            ui::scroll("batch-destinations", div().max_h(px(m.bottom_height)), ui::ScrollAxis::Vertical).children(request.targets.iter().map(|target| {
                div()
                    .flex()
                    .flex_col()
                    .child(target.name.clone())
                    .child(target.address.clone())
                    .when(!target.connected, |e| e.child(ui::mark(t("ui-batch-first"), theme)))
                    .when(request.timed_out.contains(&target.id), |e| {
                        e.child(div().text_color(theme.color(StatusWarn)).child(t("ui-batch-timeout")))
                    })
            })),
        )
}
impl Actions {
    pub fn start_batch(&mut self, line: &str, w: &mut Window, cx: &mut Context<Self>) {
        let input = ui::command_input(t("ui-batch-command"), w, cx);
        cx.subscribe(&input, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify()
            }
        })
        .detach();
        self.batch.claim.get_or_insert_with(|| {
            let (hosts, window) = (self.core.hosts(), desktops::window(w.window_handle().window_id()));
            hosts.set_batch(window.clone(), true);
            Claim(hosts, window)
        });
        self.batch.input = Some(input);
        self.refresh(cx);
        self.fill_batch(line.to_owned(), w, cx)
    }
    fn fill_batch(&mut self, command: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = &self.batch.input else { return };
        input.update(cx, |i, cx| {
            i.select_all(w, cx);
            i.replace(command, w, cx)
        });
        input.focus_handle(cx).focus(w, cx);
        cx.notify()
    }
    fn submit_batch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = &self.batch.input else { return };
        let command = ui::input_value(input, cx).to_string();
        let batches = self.core.batches();
        if batches.ready(self.batch.checked.len() as u32, command.clone()) {
            self.confirm_batch(batches.request(self.batch.checked.iter().cloned().collect(), command), w, cx)
        }
    }
    fn refresh(&self, cx: &mut App) {
        if let Some(store) = self.store.upgrade() {
            HostsView::refresh(store, cx)
        }
    }
    pub fn exit_batch(&mut self, cx: &mut Context<Self>) {
        self.batch = Default::default();
        self.refresh(cx);
        self.error.clear();
        cx.notify()
    }
    pub fn batch_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.batch.input.is_none() {
            return false;
        }
        self.exit_batch(cx);
        true
    }
    pub fn prune_batch(&mut self, cx: &mut Context<Self>) {
        let kept = self.core.hosts().selected_ids(&self.batch.checked).into_iter().collect();
        if self.batch.checked != kept {
            self.batch.checked = kept;
            cx.notify()
        }
    }
    pub fn toggle_batch(&mut self, ids: &[String], cx: &mut Context<Self>) {
        self.batch.selected.get_mut().take();
        let set = &mut self.batch.checked;
        if ids.iter().all(|id| set.contains(id)) {
            for id in ids {
                set.remove(id);
            }
        } else {
            set.extend(ids.iter().cloned())
        }
        cx.notify()
    }
    pub fn confirm_batch(&mut self, request: Result<BatchRequest, AppError>, w: &mut Window, cx: &mut Context<Self>) {
        match request {
            Ok(request) => {
                self.error.clear();
                self.ask(Question::Batch(request), w, cx)
            }
            Err(error) => {
                self.error.show(error);
                cx.notify()
            }
        }
    }
    pub fn execute(&mut self, request: BatchRequest, cx: &mut Context<Self>) {
        match self.core.batches().start(request) {
            Ok(run) => {
                self.batch.select(run);
                let slots = ["overview-bottom", "batch-results"]
                    .map(|id| PanelSlot {
                        id: id.into(),
                        dock: Dock::Bottom,
                    })
                    .to_vec();
                let write = self
                    .core
                    .settings()
                    .edit_layout("overview".into(), slots, LayoutEdit::Activate { panel: "batch-results".into() });
                self.run(async move { write.wait().await }, cx)
            }
            Err(error) => self.error.show(error),
        }
        cx.notify()
    }
}
pub fn shot_ids(core: &Core) -> HashSet<String> {
    let hosts = core.hosts();
    hosts
        .visible_ids(hosts.state().revision)
        .unwrap_or_default()
        .into_iter()
        .filter(|id| ["0000", "0002", "0004"].iter().any(|n| id.ends_with(n)))
        .collect()
}
pub fn shot(a: Entity<Actions>, w: &mut Window, cx: &mut App) {
    let ids = shot_ids(&a.read(cx).core);
    a.update(cx, |a, cx| {
        let line = "sudo apt update";
        a.start_batch(line, w, cx);
        a.batch.checked = ids.clone();
        if let Ok(request) = a.core.batches().request(ids.into_iter().collect(), line.into()) {
            a.execute(request, cx)
        }
        a.batch.expanded.extend(a.batch.checked.iter().filter(|id| id.ends_with("0002")).cloned());
    })
}
pub(super) fn check(s: &Store, all: &Rc<[String]>, range: Range<u32>, name: String, cx: &App) -> Div {
    let range = range.start as usize..range.end as usize;
    let ids = &all[range.clone()];
    let all = all.clone();
    let a = s.overview.clone();
    let checked = &a.read(cx).batch.checked;
    let count = ids.iter().filter(|id| checked.contains(*id)).count();
    let button = ui::batch_checkbox(
        arg("ui-batch-select", "name", name),
        !ids.is_empty() && count == ids.len(),
        count > 0 && count < ids.len(),
        Default::default(),
        s.theme(),
    )
    .on_change(move |_, _, _, cx| {
        cx.stop_propagation();
        a.update(cx, |a, cx| a.toggle_batch(&all[range.clone()], cx))
    });
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(s.theme().metrics.h32))
        .flex_none()
        .child(button)
}
pub(super) fn header(s: &Store, cx: &App) -> Div {
    let a = s.overview.clone();
    let count = a.read(cx).batch.checked.len();
    let theme = s.theme();
    let m = &theme.metrics;
    ui::panel_header(theme)
        .h(px(m.h44))
        .child(div().text_size(px(m.title)).font_weight(ui::SEMIBOLD).child(t("ui-batch")))
        .child(arg("ui-batch-selected", "count", count.to_string()))
        .child(div().flex_1().truncate().text_color(theme.color(TextSecondary)).child(t("ui-batch-hint")))
        .child(
            ui::button(t("ui-batch-exit"), ButtonKind::Text, ControlSize::Compact)
                .on_click(move |_, _, cx| a.update(cx, |a, cx| a.exit_batch(cx)))
                .build(theme),
        )
        .child(ui::mark("Esc", theme))
}
pub(super) fn targets(s: &Store, cx: &App) -> Rc<[String]> {
    let batch = &s.overview.read(cx).batch;
    let mut cache = batch.selected.borrow_mut();
    let revision = s.hosts().revision;
    if cache.as_ref().is_some_and(|(r, _)| *r != revision) {
        *cache = None;
    }
    let ids = || s.core().hosts().selected_ids(&batch.checked).into();
    cache.get_or_insert_with(|| (revision, ids())).1.clone()
}
pub(super) fn selection(store: Entity<Store>, targets: Rc<[String]>, cx: &App) -> Div {
    let s = store.read(cx);
    let a = s.overview.clone();
    let theme = s.theme();
    let m = &theme.metrics;
    let hosts = s.core().hosts();
    let list_store = store.clone();
    let count = targets.len();
    div()
        .flex()
        .flex_col()
        .child(
            ui::panel_header(theme).debug_selector(|| "batch-selected".into()).h(px(m.h44)).child(
                div()
                    .text_size(px(m.title))
                    .font_weight(crate::ui::SEMIBOLD)
                    .child(arg("ui-batch-selected", "count", count.to_string())),
            ),
        )
        .child(
            ui::panel_header(theme)
                .child(arg("ui-batch-targets", "count", count.to_string()))
                .child(div().flex_1())
                .child(
                    ui::button(t("ui-batch-clear"), ButtonKind::Text, ControlSize::Compact)
                        .on_click(move |_, _, cx| {
                            a.update(cx, |a, cx| {
                                a.batch.checked.clear();
                                a.batch.selected.get_mut().take();
                                cx.notify()
                            })
                        })
                        .build(theme),
                ),
        )
        .size_full()
        .child(
            ui::uniform_list("batch-selection", count, move |range, _, cx| {
                let theme = list_store.read(cx).theme();
                let m = &theme.metrics;
                range
                    .filter_map(|i| {
                        let (name, detail, connected) = hosts.batch_row(&targets[i])?;
                        Some(
                            div()
                                .id(targets[i].clone())
                                .debug_selector(move || format!("selected-row-{i}"))
                                .w_full()
                                .flex()
                                .items_center()
                                .px(px(m.spacing[2]))
                                .h(px(m.h32))
                                .gap(px(m.spacing[1]))
                                .child(ui::status_dot("status", if connected { ui::Status::Ok } else { ui::Status::Offline }, theme))
                                .child(div().flex_1().min_w_0().truncate().child(name))
                                .child(
                                    div()
                                        .debug_selector(move || format!("selected-detail-{i}"))
                                        .truncate()
                                        .text_ellipsis_middle()
                                        .text_size(px(m.caption))
                                        .text_color(theme.color(TextSecondary))
                                        .child(detail),
                                ),
                        )
                    })
                    .collect()
            })
            .flex_1()
            .min_h_0()
            .max_h(px(m.h32 * count as f32))
            .w_full(),
        )
        .child(
            div()
                .px(px(m.spacing[2]))
                .text_size(px(m.caption))
                .text_color(theme.color(TextSecondary))
                .child(t("ui-batch-limit")),
        )
}
pub(crate) fn bar(s: &Store, cx: &App) -> Option<Div> {
    let state = &s.overview.read(cx).batch;
    let input = state.input.as_ref()?;
    let theme = s.theme();
    let count = state.checked.len();
    let ready = s.core().batches().ready(count as u32, ui::input_value(input, cx).to_string());
    let mut items = vec![];
    for group in s.quick_groups() {
        items.push(ui::MenuItem::header(group.title.clone()));
        for item in &group.items {
            let command = item.command.clone();
            let a = s.overview.clone();
            items.push(ui::MenuItem::new(format!("{}   {}", item.name, command), Glyph::Lightning, move |w, cx| {
                a.update(cx, |a, cx| a.fill_batch(command.clone(), w, cx))
            }))
        }
    }
    let end = items.len();
    let manage = ui::MenuItem::new(t("ui-quick-manage"), Glyph::Gear, |w, cx| {
        w.dispatch_action(
            Box::new(crate::shortcuts::OpenSettings {
                category: Some("quick-commands".into()),
            }),
            cx,
        )
    });
    items.push(manage);
    let menu = ui::menu(items).separators(vec![end]).build(
        "batch-quick",
        ui::control("quick-commands", t("ui-quick"), theme)
            .h(px(theme.metrics.h24))
            .px(px(theme.metrics.spacing[1]))
            .gap(px(theme.metrics.spacing[1]))
            .rounded(px(theme.metrics.radius))
            .bg(theme.color(PanelRaised))
            .child(icon(Glyph::Lightning, px(theme.metrics.icon_small), theme.color(Icon)))
            .child(t("ui-quick"))
            .child(icon(Glyph::CaretDown, px(theme.metrics.icon_small), theme.color(Icon))),
        theme,
    );
    let a = s.overview.clone();
    Some(
        ui::panel_header(theme)
            .h(px(theme.metrics.h40 + ui::command_growth(input, theme, cx)))
            .child(format!("{} ›", arg("ui-batch-targets", "count", count.to_string())))
            .child(ui::command_field("batch-command", input, theme.metrics.h32, theme, cx, {
                let a = a.clone();
                move |e, w, cx| {
                    if !(gpui_kit::Modifiers {
                        shift: false,
                        ..e.keystroke.modifiers
                    })
                    .modified()
                    {
                        a.update(cx, |a, cx| a.submit_batch(w, cx))
                    }
                }
            }))
            .child(menu)
            .child(
                ui::button(arg("ui-batch-run", "count", count.to_string()), ButtonKind::Secondary, ControlSize::Regular)
                    .id("batch-run")
                    .icon(Glyph::Lightning)
                    .disabled(!ready)
                    .on_click(move |_, w, cx| a.update(cx, |a, cx| a.submit_batch(w, cx)))
                    .build(theme),
            ),
    )
}

pub(super) struct Results {
    store: Entity<Store>,
    outputs: HashMap<(u64, String, bool), (SharedString, Option<String>)>,
}
impl Results {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |s, _, _| s.outputs.clear()).detach();
        Self {
            store,
            outputs: HashMap::new(),
        }
    }
    fn header(&self, s: &Store, run: &BatchRun) -> Div {
        let theme = s.theme();
        let items: Vec<_> = s
            .batches()
            .iter()
            .map(|r| {
                let id = r.id;
                let a = s.overview.clone();
                ui::MenuItem::choice(format!("#{}  {}", id, r.command), id == run.id, move |_, cx| {
                    a.update(cx, |a, cx| {
                        a.batch.select(id);
                        cx.notify()
                    })
                })
            })
            .collect();
        let history = ui::menu(items).build(
            "batch-history",
            ui::control("history", t("ui-batch-history"), theme)
                .bg(theme.color(Field))
                .max_w(px(theme.metrics.sidebar_width))
                .h(px(theme.metrics.h24))
                .rounded(px(theme.metrics.radius))
                .px(px(theme.metrics.spacing[2]))
                .gap(px(theme.metrics.spacing[1]))
                .child(div().font_family(theme.terminal_family.clone()).truncate().child(run.command.clone()))
                .child(icon(Glyph::CaretDown, px(theme.metrics.icon_small), theme.color(Icon))),
            theme,
        );
        let a = s.overview.clone();
        let id = run.id;
        let retry = ui::button(t("ui-batch-retry"), ButtonKind::Text, ControlSize::Compact)
            .icon(Glyph::ArrowClockwise)
            .disabled(!run.rows.iter().any(|row| row.failed))
            .on_click(move |_, w, cx| a.update(cx, |a, cx| a.confirm_batch(a.core.batches().retry(id), w, cx)))
            .build(theme);
        let batches = s.core().batches();
        let copy = ui::button(t("ui-batch-copy"), ButtonKind::Text, ControlSize::Compact)
            .icon(Glyph::Copy)
            .on_click(move |_, _, cx| ui::clipboard::copy(batches.transcript(id), cx))
            .build(theme);
        ui::panel_header(theme)
            .pr(px(theme.metrics.h56 + theme.metrics.spacing[2]))
            .child(div().font_weight(crate::ui::SEMIBOLD).child(t("ui-batch-results")))
            .child(history)
            .child(div().flex_1().truncate().text_color(theme.color(TextSecondary)).child(run.summary.clone()))
            .child(retry)
            .child(copy)
    }
}
impl Render for Results {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let batch = &s.overview.read(cx).batch;
        let Some(run) = s.batches().iter().find(|r| Some(r.id) == batch.run).or_else(|| s.batches().first()) else {
            return div();
        };
        let id = run.id;
        let expanded = run.rows.iter().map(|r| batch.expanded.contains(&r.target.id)).collect::<Vec<_>>();
        let motion = s.theme().motion;
        let progress = expanded
            .iter()
            .enumerate()
            .map(|(i, open)| ui::motion::expansion(("batch-row", i), *open, motion, w, cx))
            .collect::<Vec<_>>();
        let s = self.store.read(cx);
        let batch = &s.overview.read(cx).batch;
        let run = s.batches().iter().find(|r| r.id == id).unwrap();
        let theme = s.theme();
        let m = &theme.metrics;
        let mut rows = ui::scroll(
            "results-list",
            div()
                .debug_selector(|| "results-list".into())
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0(),
            ui::ScrollAxis::Vertical,
        );
        for (i, row) in run.rows.iter().enumerate() {
            let target = row.target.id.clone();
            let a = s.overview.clone();
            let open = expanded[i];
            let button = ui::disclosure(("result", i), row.target.name.clone(), open)
                .build(theme)
                .flex_1()
                .min_w_0()
                .h(px(m.h32))
                .gap(px(m.spacing[1]))
                .when(open, |e| e.bg(theme.color(SelectionRow)))
                .child(if row.status == BatchStatus::Running && ui::motion::active(w) {
                    ui::spinner(theme).into_any_element()
                } else {
                    ui::status_dot(
                        "status",
                        if row.failed {
                            ui::Status::Alert
                        } else if row.status == BatchStatus::Succeeded {
                            ui::Status::Ok
                        } else {
                            ui::Status::Offline
                        },
                        theme,
                    )
                    .into_any_element()
                })
                .child(div().w(px(4. * m.h32)).truncate().child(row.target.name.clone()))
                .child(
                    div()
                        .min_w(px(m.h32 * 3.))
                        .when(row.failed, |e| e.text_color(theme.color(StatusWarn)))
                        .child(row.state.clone()),
                )
                .child(div().w(px(m.h56)).text_right().child(row.elapsed.clone()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .debug_selector(|| format!("batch-preview-{i}"))
                        .truncate()
                        .font_family(theme.terminal_family.clone())
                        .text_color(theme.color(TextSecondary))
                        .child(row.preview.clone()),
                )
                .when(row.truncated, |e| {
                    e.child(div().text_color(theme.color(StatusWarn)).child(t("ui-batch-truncated")))
                })
                .on_click(move |_, _, cx| {
                    a.update(cx, |s, cx| {
                        if !s.batch.expanded.remove(&target) {
                            s.batch.expanded.insert(target.clone());
                        }
                        cx.notify()
                    })
                });
            let target = row.target.id.clone();
            let jobs = s.core().batches();
            rows = rows.child(
                div()
                    .flex()
                    .flex_none()
                    .h(px(m.h32))
                    .px(px(m.spacing[2]))
                    .when(open, |e| e.bg(theme.color(SelectionRow)))
                    .items_center()
                    .child(button)
                    .when(row.status == BatchStatus::Running, |e| {
                        e.child(
                            ui::button(t("ui-forward-action-stop"), ButtonKind::Secondary, ControlSize::Compact)
                                .id(("stop", i))
                                .on_click(move |_, _, _| jobs.stop(id, target.clone()))
                                .build(theme),
                        )
                    }),
            );
            if progress[i].shown() {
                let target = row.target.id.clone();
                let full = batch.full.contains(&target);
                let (shown, toggle) = self.outputs.entry((id, target.clone(), full)).or_insert_with(|| {
                    let output = s.core().batches().output(id, target.clone(), full);
                    (output.text.into(), output.toggle)
                });
                let (batches, host) = (s.core().batches(), target.clone());
                let a = s.overview.clone();
                let copy = ui::icon_button(t("ui-menu-copy"), Glyph::Copy, ui::IconButtonSize::Inline)
                    .on_click(move |_, _, cx| ui::clipboard::copy(batches.output(id, host.clone(), true).text, cx))
                    .build(theme);
                let line = div()
                    .flex()
                    .bg(theme.color(Terminal))
                    .rounded(px(m.radius))
                    .line_height(px(m.spacing[3]))
                    .p(px(m.spacing[2]))
                    .child(div().flex_1().min_w_0().font_family(theme.terminal_family.clone()).child(shown.clone()))
                    .child(copy);
                let footer = div()
                    .when(toggle.is_some(), |e| e.debug_selector(|| "batch-show".into()))
                    .flex()
                    .gap(px(m.spacing[2]))
                    .when_some(toggle.clone(), |e, label| {
                        e.child(
                            ui::button(label, ButtonKind::Text, ControlSize::Compact)
                                .id(("batch-full", i))
                                .on_click(move |_, _, cx| {
                                    a.update(cx, |a, cx| {
                                        if !a.batch.full.remove(&target) {
                                            a.batch.full.insert(target.clone());
                                        }
                                        cx.notify()
                                    })
                                })
                                .build(theme),
                        )
                    })
                    .items_center()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(t("ui-batch-output-note"));
                let body = div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .px(px(m.spacing[2]))
                    .gap(px(m.spacing[1]))
                    .pt(px(m.spacing[1]))
                    .overflow_hidden()
                    .child(line.opacity(progress[i].row(0, 2)))
                    .child(footer.opacity(progress[i].row(1, 2)));
                rows = rows.child(progress[i].reveal(("batch-output", i), body, m.bottom_height));
            }
        }
        div().flex().flex_col().size_full().child(self.header(s, run)).child(rows)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::Store;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open, shutdown},
    };
    use gpui_kit::{
        Modifiers, TestAppContext, VisualTestContext,
        test::{TestQueryExt as _, TestWindowExt},
    };
    use rokan_app::backend::mock::MockScenario;
    use std::sync::Arc;
    #[gpui_kit::test]
    fn batch_runs_and_stops(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let ids = shot_ids(&core);
        assert_eq!(ids.len(), 3);
        let start = cx.update(|w, _| w.find("overview-batch").bounds().center());
        cx.simulate_click(start, Modifiers::none());
        draw(cx);
        cx.update(|w, cx| {
            store
                .read(cx)
                .overview
                .clone()
                .update(cx, |s, cx| s.toggle_batch(&ids.into_iter().collect::<Vec<_>>(), cx));
            w.input("sudo apt update", cx);
        });
        draw(cx);
        for key in ["alt-enter", if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" }] {
            cx.simulate_keystrokes(key);
            draw(cx);
            assert!(cx.update(|w, _| w.try_find("dialog-confirm").is_none()), "{key}");
        }
        let input = store.read_with(cx, |s, cx| s.overview.read(cx).batch.input.clone().unwrap());
        assert_eq!(cx.read(|cx| ui::input_value(&input, cx)), "sudo apt update\n");
        cx.simulate_keystrokes("backspace");
        cx.simulate_keystrokes("shift-enter");
        draw(cx);
        assert!(core.batches().runs().is_empty());
        let confirm = cx.update(|w, _| w.find("dialog-confirm").bounds().center());
        cx.simulate_click(confirm, Modifiers::none());
        wait_until(cx, |cx| {
            store.read_with(cx, |s, _| {
                s.batches().first().is_some_and(|r| r.rows.iter().any(|row| row.exit_code == Some(100)))
                    && core
                        .settings()
                        .layout("overview".into())
                        .is_some_and(|l| l.bottom.active.as_deref() == Some("batch-results"))
            })
        });
        draw(cx);
        let run = core.batches().runs().remove(0);
        assert_eq!(run.rows.len(), 3);
        let failed = run.rows.iter().position(|r| r.failed).unwrap();
        cx.update(|w, cx| w.click(("result", failed), cx));
        draw(cx);
        for label in ["Show all (8 lines)", "Show first five lines"] {
            assert!(cx.update(|w, _| w.try_find_by_label(label).is_some()), "{label}");
            cx.update(|w, cx| w.click(("batch-full", failed), cx));
            draw(cx);
        }
        let index = run.rows.iter().position(|r| r.target.id.ends_with("0004")).unwrap();
        let stop = cx.update(|w, _| w.find(("stop", index)).bounds().center());
        cx.simulate_click(stop, Modifiers::none());
        wait_until(cx, |_| core.batches().runs()[0].rows[index].status == BatchStatus::Stopped);
        shutdown(&store, cx);
    }
    fn chord(key: &str) -> String {
        format!("{}-{key}", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" })
    }
    fn picked(cx: &mut TestAppContext) -> (Entity<Store>, Arc<Core>, &mut VisualTestContext) {
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        let core = store.read_with(cx, |s, _| s.core().clone());
        futures::executor::block_on(core.settings().save_quick_command(
            None,
            "two lines".into(),
            "echo one\necho two".into(),
            String::new(),
            Default::default(),
        ))
        .unwrap();
        wait_until(cx, |cx| {
            store.read_with(cx, |s, _| s.quick_groups().iter().flat_map(|g| &g.items).any(|q| q.name == "two lines"))
        });
        let ids = shot_ids(&core);
        cx.update(|w, cx| w.click("overview-batch", cx));
        draw(cx);
        let overview = store.read_with(cx, |s, _| s.overview.clone());
        overview.update(cx, |s, cx| s.toggle_batch(&ids.into_iter().collect::<Vec<_>>(), cx));
        cx.update(|w, cx| w.click("quick-commands", cx));
        draw(cx);
        let item = cx.update(|w, _| w.find_by_label("two lines   echo one echo two").bounds().center());
        cx.simulate_click(item, Modifiers::none());
        draw(cx);
        let input = overview.read_with(cx, |a, _| a.batch.input.clone().unwrap());
        cx.update(|w, cx| assert!(input.focus_handle(cx).is_focused(w)));
        (store, core, cx)
    }
    fn run(core: &Core, cx: &mut VisualTestContext) -> String {
        cx.simulate_keystrokes("enter");
        draw(cx);
        cx.update(|w, cx| w.click("dialog-confirm", cx));
        wait_until(cx, |_| !core.batches().runs().is_empty());
        core.batches().runs()[0].command.clone()
    }
    #[gpui_kit::test]
    fn a_deleted_host_leaves_the_count(cx: &mut TestAppContext) {
        let (store, core, cx) = picked(cx);
        let overview = store.read_with(cx, |s, _| s.overview.clone());
        let ticked = overview.read_with(cx, |a, _| a.batch.checked.clone());
        let gone = ticked
            .iter()
            .find(|id| core.hosts().row((*id).clone()).unwrap().name == "web-3")
            .unwrap()
            .clone();
        let told = std::rc::Rc::new(std::cell::Cell::new(false));
        let _watch = cx.update(|_, cx| {
            cx.observe(&overview, {
                let told = told.clone();
                move |_, _| told.set(true)
            })
        });
        futures::executor::block_on(core.hosts().delete(vec![gone.clone()], vec![])).unwrap();
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.core().hosts().row(gone.clone()).is_none()));
        draw(cx);
        let left = overview.read_with(cx, |a, _| a.batch.checked.clone());
        assert_eq!((left.len(), left.contains(&gone)), (ticked.len() - 1, false));
        assert!(told.get(), "the bar draws the new count");
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn multi_line_quick_command_runs_with_its_lines_after_an_edit(cx: &mut TestAppContext) {
        let (store, core, cx) = picked(cx);
        cx.update(|w, cx| w.input(" && echo three!", cx));
        cx.simulate_keystrokes("backspace");
        assert_eq!(run(&core, cx), "echo one\necho two && echo three");
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn the_field_shows_up_to_four_lines_and_the_arrows_move_between_them(cx: &mut TestAppContext) {
        let (store, _, cx) = picked(cx);
        let line = store.read_with(cx, |s, _| s.theme().metrics.h20);
        let lines = |cx: &mut VisualTestContext| {
            draw(cx);
            cx.update(|w, _| w.find_by_label(&t("ui-batch-command")).bounds().size.height / px(line))
        };
        assert_eq!(lines(cx), 2.);
        cx.simulate_keystrokes("up");
        cx.update(|w, cx| w.input("!", cx));
        let input = store.read_with(cx, |s, cx| s.overview.read(cx).batch.input.clone().unwrap());
        assert_eq!(cx.read(|cx| ui::input_value(&input, cx)), "echo one!\necho two");
        for shown in [3., 4., 4.] {
            cx.simulate_keystrokes("alt-enter");
            assert_eq!(lines(cx), shown);
        }
        cx.simulate_keystrokes(&chord("a"));
        cx.simulate_keystrokes("backspace");
        assert_eq!(lines(cx), 1.);
        let overview = store.read_with(cx, |s, _| s.overview.clone());
        cx.update(|w, cx| overview.update(cx, |s, cx| s.fill_batch("1\n2\n3\n4\n5\n6".into(), w, cx)));
        assert_eq!(lines(cx), 4.);
        draw(cx);
        assert_eq!(
            cx.read(|cx| input.read(cx).visible_row_range()),
            Some(2..6),
            "the end of the command is in sight"
        );
        cx.update(|w, cx| overview.update(cx, |s, cx| s.fill_batch("uptime".into(), w, cx)));
        cx.simulate_keystrokes(&chord("z"));
        assert_eq!(cx.read(|cx| ui::input_value(&input, cx)), "1\n2\n3\n4\n5\n6", "undo brings the draft back");
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn select_all_and_paste_replace_the_whole_command(cx: &mut TestAppContext) {
        let (store, core, cx) = picked(cx);
        cx.update(|_, cx| crate::ui::clipboard::copy("echo one && echo two".into(), cx));
        cx.simulate_keystrokes(&chord("a"));
        cx.simulate_keystrokes(&chord("v"));
        assert_eq!(run(&core, cx), "echo one && echo two");
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn undo_after_a_delete_restores_the_command(cx: &mut TestAppContext) {
        let (store, core, cx) = picked(cx);
        cx.simulate_keystrokes(&chord("a"));
        cx.simulate_keystrokes("backspace");
        cx.simulate_keystrokes(&chord("z"));
        assert_eq!(run(&core, cx), "echo one\necho two");
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn an_emptied_field_cannot_run(cx: &mut TestAppContext) {
        let (store, core, cx) = picked(cx);
        let input = store.read_with(cx, |s, cx| s.overview.read(cx).batch.input.clone().unwrap());
        cx.simulate_keystrokes(&chord("a"));
        for text in ["zhong", ""] {
            cx.update(|w, cx| {
                let handler = gpui_kit::ElementInputHandler::new(Default::default(), input.clone());
                gpui_kit::test::TestInput::new(handler, w).compose_text(None, text, None, cx)
            });
        }
        draw(cx);
        cx.update(|w, _| assert_eq!(w.find("batch-run").disabled(), Some(true)));
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert!(cx.update(|w, _| w.try_find("dialog-confirm").is_none()));
        assert!(core.batches().runs().is_empty());
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(store.read_with(cx, |s, cx| !s.overview.read(cx).batch.active()));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn tab_moves_focus_out_of_the_command(cx: &mut TestAppContext) {
        let (store, core, cx) = picked(cx);
        let input = store.read_with(cx, |s, cx| s.overview.read(cx).batch.input.clone().unwrap());
        for key in ["tab", "shift-tab"] {
            cx.update(|w, cx| input.focus_handle(cx).focus(w, cx));
            cx.simulate_keystrokes(key);
            cx.update(|w, cx| assert!(!input.focus_handle(cx).is_focused(w), "{key}"));
            assert_eq!(cx.read(|cx| ui::input_value(&input, cx)), "echo one\necho two", "{key}");
        }
        assert!(core.batches().runs().is_empty());
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn escape_ends_a_composition_before_it_leaves_the_batch(cx: &mut TestAppContext) {
        let (store, _, cx) = picked(cx);
        let overview = store.read_with(cx, |s, _| s.overview.clone());
        let input = overview.read_with(cx, |a, _| a.batch.input.clone().unwrap());
        let checked = overview.read_with(cx, |a, _| a.batch.checked.clone());
        cx.update(|w, cx| {
            let handler = gpui_kit::ElementInputHandler::new(Default::default(), input.clone());
            gpui_kit::test::TestInput::new(handler, w).compose_text(None, "zhong", None, cx)
        });
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert_eq!(
            cx.read(|cx| (ui::input_value(&input, cx).to_string(), input.read(cx).is_composing())),
            ("echo one\necho twozhong".into(), false)
        );
        assert!(overview.read_with(cx, |a, _| a.batch.active() && a.batch.checked == checked));
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(overview.read_with(cx, |a, _| !a.batch.active()));
        shutdown(&store, cx);
    }
}
