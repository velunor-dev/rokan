//! Mirrors RokanViews/Bench/BenchFlow.swift. Closing the sheet leaves a running job alone.
//! The native directory picker is local only. Remote paths stay in the remote namespace.
use super::*;
use base::input::{InputEvent, InputState};
use ui::{
    ButtonKind::{Primary, Secondary},
    ControlSize::Regular,
};
pub struct Flow {
    pub root: Entity<Store>,
    id: String,
    local: bool,
    name: String,
    pub(super) page: Page,
    options: BenchOptions,
    pub(super) input: Entity<InputState>,
    starting: bool,
    error: Option<String>,
    life: ui::SheetLife,
    history: Vec<BenchRecord>,
    pub candidates: Option<compare::Candidates>,
}
fn next(page: Page, state: Option<&BenchState>) -> Page {
    match (page, state) {
        (Page::Confirm, Some(BenchState::Running { .. })) => Page::Progress,
        (Page::Progress, Some(BenchState::Done { record_id })) => Page::Result(*record_id),
        _ => page,
    }
}
pub(super) fn present(root: Entity<Store>, id: String, page: Page, preview: bool, w: &mut Window, cx: &mut App) {
    let s = root.read(cx);
    let local = s.features.monitor.read(cx).local == id;
    let name = if local {
        t("bench-local")
    } else {
        s.core().hosts().row(id.clone()).map(|r| r.name).unwrap_or_else(|| t("bench-host"))
    };
    let options = s.core().bench().options(id.clone(), preview);
    let input = ui::input_state(t("ui-bench-dir"), "", false, w, cx);
    ui::fill_input(&input, options.dir.clone(), w, cx);
    let view = cx.new(|cx| {
        cx.subscribe(&input, |s: &mut Flow, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                s.options.dir = ui::input_value(&input, cx).to_string();
                cx.notify()
            }
        })
        .detach();
        Flow {
            root,
            id,
            local,
            name,
            page,
            options,
            input,
            starting: false,
            error: None,
            life: Default::default(),
            history: vec![],
            candidates: None,
        }
    });
    sheet::present(view.into(), w, cx);
}
impl Flow {
    fn close(&mut self, cx: &mut Context<Self>) {
        self.life.close(cx);
    }
    fn start(&mut self, cx: &mut Context<Self>) {
        let s = self.root.read(cx);
        let model = s.core().bench();
        let id = self.id.clone();
        let options = self.options.clone();
        if self.life.closing()
            || self.starting
            || s.boot().lock.locked
            || !options.can_start(self.local)
            || model.availability(id.clone()) != BenchAvailability::Ready
        {
            return;
        }
        self.starting = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = model.start_options(id, options).await;
            let _ = weak.update(cx, |s, cx| {
                s.starting = false;
                if let Err(err) = result {
                    s.error = Some(err.to_string())
                } else if s.page == Page::Confirm {
                    s.root.read(cx).features.bench.clone().update(cx, |store, cx| store.refresh(&model, cx));
                    s.page = Page::Progress
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn choose(&self, w: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        let weak = cx.weak_entity();
        w.spawn(cx, async move |cx| {
            let path = paths.await.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string()));
            let _ = cx.update(|w, cx| {
                weak.update(cx, |s, cx| match path {
                    Ok(Some(mut paths)) => {
                        if let Some(dir) = paths.pop() {
                            s.pick(dir.to_string_lossy().into_owned(), w, cx)
                        }
                    }
                    Err(err) => {
                        s.error = Some(err);
                        cx.notify()
                    }
                    _ => {}
                })
            });
        })
        .detach()
    }
    fn pick(&mut self, dir: String, w: &mut Window, cx: &mut Context<Self>) {
        ui::fill_input(&self.input, dir.clone(), w, cx);
        self.options.dir = dir;
        cx.notify()
    }
    fn confirm(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let s = self.root.read(cx);
        let m = &theme.metrics;
        let o = &self.options;
        let caption = || {
            div()
                .text_size(px(m.caption))
                .line_height(px(m.caption * 1.25))
                .text_color(theme.color(TextSecondary))
        };
        let body = div().flex().flex_col().gap(px(m.spacing[3])).child(
            div().line_height(px(m.spacing[3])).text_color(theme.color(TextSecondary)).child(t(if o.net {
                "ui-bench-warning-net"
            } else {
                "ui-bench-warning"
            })),
        );
        let mut checks = div().flex().flex_wrap().gap(px(m.spacing[3]));
        for (i, (name, on)) in [
            ("ui-monitor-cpu", o.cpu),
            ("ui-monitor-memory", o.memory),
            ("ui-pin-disk", o.disk),
            ("ui-monitor-network", o.net),
        ]
        .into_iter()
        .enumerate()
        {
            let owner = cx.entity();
            let state = if self.starting { ui::ButtonState::Disabled } else { ui::ButtonState::Normal };
            checks = checks.child(
                div()
                    .id(name)
                    .child(ui::labeled_checkbox(t(name), on, false, state, theme).on_change(move |_, _, _, cx| {
                        owner.update(cx, |s, cx| {
                            let o = &mut s.options;
                            let opt = match i {
                                0 => &mut o.cpu,
                                1 => &mut o.memory,
                                2 => &mut o.disk,
                                _ => &mut o.net,
                            };
                            *opt = !*opt;
                            cx.notify()
                        })
                    })),
            )
        }
        let disabled = !o.disk || self.starting;
        let field = div().flex_1().min_w_0();
        let field = if disabled {
            field.child(div().truncate().text_color(theme.color(TextTertiary)).child(o.dir.clone()))
        } else {
            field.child(ui::text_input(&self.input, theme).mono(true).build())
        };
        let space = s.core().monitor().available_space(self.id.clone(), o.dir.clone());
        let note = space.map_or_else(String::new, |s| format!("{} · ", label("ui-bench-free", "size", s))) + &t("ui-bench-dir-note");
        let section = || div().flex().flex_col().gap(px(m.spacing[0]));
        let directory = section()
            .child(caption().mb(px(m.spacing[0])).child(t("ui-bench-dir")))
            .child(div().flex().items_center().gap(px(m.spacing[1])).child(field).when(self.local, |e| {
                e.child(
                    ui::button(t("ui-settings-editor-choose"), Secondary, Regular)
                        .id("bench-dir-choose")
                        .disabled(disabled)
                        .on_click(cx.listener(|s, _, w, cx| s.choose(w, cx)))
                        .build(theme),
                )
            }))
            .child(caption().text_color(theme.color(TextTertiary)).child(note));
        body.child(section().child(caption().child(t("ui-bench-items"))).child(checks))
            .child(directory)
            .when_some(self.error.as_ref(), |e, msg| e.child(ui::error_text("bench-error", msg.clone(), theme)))
    }
    fn copy(&self, ids: Vec<i64>, theme: &Theme, cx: &App) -> impl IntoElement + use<> {
        let model = self.root.read(cx).core().bench();
        ui::button(t("ui-bench-copy"), Secondary, Regular)
            .icon(Glyph::Copy)
            .id(if self.page == Page::Compare {
                "bench-compare-copy"
            } else {
                "bench-result-copy"
            })
            .disabled(ids.is_empty())
            .on_click(move |_, _, cx| {
                let text = model.reports_text(ids.clone());
                if !text.is_empty() {
                    ui::clipboard::copy(text, cx)
                }
            })
            .build(theme)
    }
}
impl Render for Flow {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut gone = false;
        let s = self.root.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let model = s.core().bench();
        let entry = s.features.bench.read(cx).entry(&self.id);
        let state = entry.map(|e| &e.state);
        self.page = next(self.page, state);
        let mut title = label("ui-bench-title", "name", &self.name);
        let mut subtitle = None;
        let mut actions = ui::actions_row(theme);
        let done = |key: &str, kind| {
            ui::button(t(key), kind, Regular)
                .id("bench-close")
                .on_click(cx.listener(|s, _, _, cx| s.close(cx)))
                .build(theme)
        };
        let mut width = m.editor_simple_width;
        let body = match self.page {
            Page::Confirm => {
                let status = model.availability(self.id.clone());
                if status == BenchAvailability::Ready {
                    actions = actions.child(done("ui-cancel", Secondary)).child(
                        ui::button(t("ui-bench-start"), Primary, Regular)
                            .id("bench-start")
                            .disabled(self.starting || !self.options.can_start(self.local))
                            .on_click(cx.listener(|s, _, _, cx| s.start(cx)))
                            .build(theme),
                    );
                    self.confirm(theme, cx)
                } else {
                    actions = actions.child(done("ui-close", Secondary));
                    group::unavailable(&self.id, status, s, cx)
                }
            }
            Page::Progress => {
                width = m.spacing[4] * 26.;
                match state {
                    Some(BenchState::Running { .. }) => {
                        let id = self.id.clone();
                        subtitle = Some(t("ui-in-progress").into());
                        actions = actions.child(
                            ui::button(t("ui-bench-stop"), Secondary, Regular)
                                .id("bench-stop")
                                .on_click(move |_, _, _| model.cancel(id.clone()))
                                .build(theme),
                        );
                        progress::body(entry.unwrap(), theme)
                    }
                    Some(BenchState::Failed { text }) => {
                        actions = actions.child(done("ui-close", Secondary));
                        div().child(ui::error_text("bench-failure", text.clone(), theme))
                    }
                    _ => {
                        gone = true;
                        div()
                    }
                }
            }
            Page::Result(record_id) => {
                if self.history.is_empty() {
                    self.history = model.history(self.id.clone())
                }
                if let Some(r) = self.history.iter().find(|r| r.id == record_id) {
                    width = 32. * m.spacing[4];
                    title = label("ui-bench-result", "name", &self.name);
                    subtitle = Some(result::time(r.at).into());
                    actions = actions
                        .child(self.copy(vec![r.id], theme, cx))
                        .child(div().flex_1())
                        .child(
                            ui::button(t("ui-bench-compare"), ui::ButtonKind::Text, Regular)
                                .id("bench-result-compare")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.page = Page::Compare;
                                    cx.notify()
                                }))
                                .build(theme),
                        )
                        .child(done("ui-done", Primary));
                    result::body(r, &self.history, theme)
                } else {
                    gone = true;
                    div()
                }
            }
            Page::Compare => {
                width = 44. * m.spacing[4];
                title = t("ui-bench-comparison");
                let candidates = self.candidates.get_or_insert_with(|| compare::Candidates::new(&model, &self.id));
                let ids = candidates.ids();
                subtitle = Some(label("ui-bench-hosts", "count", ids.len()).into());
                let body = candidates.body(theme, cx);
                actions = actions.child(self.copy(ids, theme, cx)).child(div().flex_1()).child(done("ui-done", Primary));
                body
            }
        };
        let max_h = (f32::from(crate::frame::inner_size(w).height) - m.editor_footer_height - 3. * m.h44).max(m.h44);
        let fields = ui::scroll("bench-body", div().max_h(px(max_h)).child(body), ui::ScrollAxis::Vertical);
        let width = width.min(f32::from(crate::frame::inner_size(w).width) - 2. * m.spacing[3]);
        let dialog = ui::form_dialog(
            title,
            subtitle,
            fields,
            actions,
            theme,
            cx.listener(|s, ok: &bool, _, cx| if *ok && s.page == Page::Confirm { s.start(cx) } else { s.close(cx) }),
        )
        .dimmed()
        .life(self.life)
        .width(width)
        .into_any_element();
        if gone {
            self.life.close(cx);
        }
        dialog
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open, shutdown},
    };
    use gpui_kit::test::TestWindowExt;
    use rokan_app::backend::mock::MockScenario;
    #[gpui_kit::test]
    fn the_directory_picker_fills_the_field(cx: &mut gpui_kit::TestAppContext) {
        let (root, shell, cx) = open(cx, MockScenario::Management);
        let local = root.read_with(cx, |s, cx| s.features.monitor.read(cx).local.clone());
        cx.update(|w, cx| super::super::open(&crate::shortcuts::OpenBench { connection: local }, w, cx));
        draw(cx);
        let flow = shell.read_with(cx, |s, _| s.sheet.clone().unwrap().downcast::<Flow>().ok().unwrap());
        let picked = std::env::temp_dir().join("rokan-bench\tpicked");
        cx.update(|w, cx| w.click("bench-dir-choose", cx));
        let answer = picked.clone();
        cx.simulate_path_prompt_response(move |_| Some(vec![answer]));
        let picked = picked.to_string_lossy().into_owned();
        wait_until(cx, |cx| {
            flow.read_with(cx, |f, cx| f.options.dir == picked && ui::input_value(&f.input, cx) == picked)
        });
        shutdown(&root, cx)
    }
    #[gpui_kit::test]
    fn a_picked_directory_is_the_one_started(cx: &mut gpui_kit::TestAppContext) {
        let (root, shell, core, id, cx) = super::super::tests::remote(cx);
        cx.update(|w, cx| super::super::open(&crate::shortcuts::OpenBench { connection: id }, w, cx));
        draw(cx);
        let flow = shell.read_with(cx, |s, _| s.sheet.clone().unwrap().downcast::<Flow>().ok().unwrap());
        let picked = "/srv/rokan-bench\tpicked";
        flow.update_in(cx, |f, w, cx| f.pick(picked.into(), w, cx));
        let input = flow.read_with(cx, |f, _| f.input.clone());
        cx.update(|w, cx| input.update(cx, |i, cx| i.focus(w, cx)));
        cx.update(|w, cx| w.input("x", cx));
        draw(cx);
        assert_eq!(flow.read_with(cx, |f, _| f.options.dir.clone()), "/srv/rokan-benchpickedx");
        cx.simulate_keystrokes("backspace");
        draw(cx);
        cx.update(|w, cx| w.click("bench-start", cx));
        wait_until(cx, |_| core.mock_calls("bench_start".into()) == 1);
        assert!(core.mock_call_log().contains(&format!("bench_start {picked}")));
        shutdown(&root, cx)
    }
}
