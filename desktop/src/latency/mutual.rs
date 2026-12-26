//! The dialog that adds the missing directions between several hosts. The core checks the directions, words them and
//! writes; the dialog holds the row with the focus. It goes with the toast of the core once nothing is left to add, and
//! stays while the core writes, as only here is told which directions failed.
use super::*;
use crate::sheet;
use gpui_kit::UniformListScrollHandle;

const ROWS: usize = 10;

pub(crate) struct Dialog {
    store: Entity<Store>,
    latency: Arc<Latency>,
    shown: Rc<LatencyMutual>,
    row: usize,
    focus: ListFocus,
    scroll: UniformListScrollHandle,
    content: gpui_kit::ScrollHandle,
    life: ui::SheetLife,
}

pub(crate) fn open(store: Entity<Store>, hosts: Vec<String>, w: &mut Window, cx: &mut App) {
    let latency = store.read(cx).core().latency();
    latency.open_mutual(hosts);
    let Some(shown) = latency.mutual() else { return };
    let view = cx.new(|cx| {
        let pulse = store.read(cx).pulse(ModelId::Latency).clone();
        cx.observe(&pulse, |s: &mut Dialog, _, cx| s.refresh(cx)).detach();
        cx.on_release(|s, _| {
            if !s.life.closing() {
                s.latency.close_mutual()
            }
        })
        .detach();
        Dialog {
            store,
            latency,
            shown: shown.into(),
            row: 0,
            focus: ListFocus::new(cx),
            scroll: UniformListScrollHandle::new(),
            content: gpui_kit::ScrollHandle::new(),
            life: Default::default(),
        }
    });
    sheet::present(view.into(), w, cx);
}

impl Dialog {
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.life.closing() {
            return;
        }
        let Some(shown) = self.latency.mutual() else {
            self.life.close(cx);
            return;
        };
        if let Some(done) = &shown.done {
            ui::show_toast(done.clone(), cx);
            self.close(cx)
        }
        if *self.shown != shown {
            self.shown = shown.into();
            cx.notify()
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.life.close(cx) {
            self.latency.close_mutual()
        }
    }

    fn rows(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let (shown, store, focus, view) = (self.shown.clone(), self.store.clone(), self.focus.clone(), cx.weak_entity());
        let current = self.row.min(shown.rows.len().saturating_sub(1));
        let len = shown.rows.len();
        let list = ui::uniform_list("latency-directions", len, move |range, _, cx| {
            let theme = store.read(cx).theme();
            let m = &theme.metrics;
            range
                .map(|i| {
                    let row = &shown.rows[i];
                    let reason = row.reason.clone().unwrap_or_default();
                    let new = row.state == LatencyDirectionState::New;
                    let failed = row.state == LatencyDirectionState::Failed;
                    let tone = if failed { LatencyTone::Alert } else { LatencyTone::Muted };
                    let view = view.clone();
                    let button = ui::control(
                        ("latency-direction", i),
                        spoken([&row.text, &row.state_text, &reason].map(|part| part as &str)),
                        theme,
                    )
                    .w_full()
                    .h(px(m.h28))
                    .px(px(m.spacing[1]))
                    .gap(px(m.spacing[2]))
                    .text_size(px(m.caption))
                    .text_color(theme.color(if new { Text } else { TextTertiary }))
                    .child(ui::clipped("direction", row.text.clone(), theme).flex_1().min_w_0())
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .max_w(gpui_kit::relative(0.6))
                            .gap(px(m.spacing[1]))
                            .text_color(theme.color(if new { Text } else { ui::chart::tone(tone, Text) }))
                            .child(div().flex_none().child(row.state_text.clone()))
                            .when(failed, |e| {
                                e.child(
                                    div()
                                        .debug_selector(|| "latency-reason".into())
                                        .min_w_0()
                                        .child(ui::clipped("reason", reason.clone(), theme)),
                                )
                            }),
                    )
                    .on_click(move |_, _, cx| {
                        let _ = view.update(cx, |s, cx| {
                            s.row = i;
                            cx.notify()
                        });
                    });
                    ui::list_nav::rove(button, i == current, &focus)
                })
                .collect()
        })
        .handle(&self.scroll);
        let keys = cx.listener(move |s, e, w, cx| {
            if let Some(row) = ui::arrows(Some(current), len).reveal(&s.scroll).focus(s.focus.row()).key(e, w, cx) {
                s.row = row;
                cx.notify()
            }
        });
        div()
            .mx(px(-m.spacing[1]))
            .py(px(m.spacing[0]))
            .rounded(px(m.radius))
            .bg(theme.color(Background))
            .child(
                ui::list_nav::roving(
                    div().id("latency-mutual-rows").h(px(len.min(ROWS) as f32 * m.h28)),
                    &self.focus,
                    len > 0,
                    ui::RowKind::Nav,
                    self.shown.title.clone(),
                )
                .on_key_down(keys)
                .child(list.size_full()),
            )
    }
}

impl Render for Dialog {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.store.read(cx).theme();
        let shown = &self.shown;
        let m = &theme.metrics;
        let detail = match &shown.reading {
            Some(text) => div()
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .text_size(px(m.caption))
                .text_color(theme.color(TextTertiary))
                .child(ui::spinner(theme))
                .child(text.clone()),
            None => self.rows(theme, cx),
        };
        let lines = [&shown.summary].into_iter().chain(&shown.reasons).chain([&shown.note]);
        let text = lines.filter(|line| !line.is_empty()).map(String::as_str).collect::<Vec<_>>().join("\n");
        ui::confirm_dialog(shown.title.clone(), text, shown.start.clone(), false)
            .life(self.life)
            .detail(detail)
            .disabled(!shown.can_start)
            .busy(shown.busy)
            .room(ui::dialog_room(w, theme).height - px(2. * m.spacing[4]), &self.content)
            .build(
                theme,
                cx.listener(|s, yes: &bool, _, cx| {
                    if *yes {
                        s.latency.start_mutual();
                        s.refresh(cx)
                    } else {
                        s.close(cx)
                    }
                }),
            )
    }
}
