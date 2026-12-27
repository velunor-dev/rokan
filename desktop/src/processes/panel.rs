//! Mirrors RokanViews/Processes/ProcessesPanel.swift. Mounting does not take terminal focus.
use super::*;
use base::input::{InputEvent, InputState};
use rokan_app::settings::ColumnsEdit;
pub struct Panel {
    pub root: Entity<Store>,
    pub owner: String,
    pub message: crate::lock::Failure,
    pub sending: bool,
    connection: Option<String>,
    filter: Option<Entity<InputState>>,
    width: f32,
}
impl Panel {
    pub fn new(root: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&root, |s: &mut Self, r, cx| {
            if r.read(cx).boot().lock.locked {
                s.filter = None;
                s.message.clear();
            }
        })
        .detach();
        cx.subscribe(&root, |_, _, _: &crate::bridge::SettingsChanged, cx| cx.notify()).detach();
        Self {
            root,
            owner: String::new(),
            connection: None,
            message: Default::default(),
            sending: false,
            filter: None,
            width: 0.,
        }
    }
    pub fn run(&mut self, work: impl Future<Output = Result<(), rokan_app::app::AppError>> + 'static, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        let connection = self.connection.clone();
        let current = move |p: &Self| p.owner == owner && p.connection == connection;
        crate::lock::report(self, |p| &mut p.message, current, work, cx)
    }
    pub fn edit(&mut self, edit: ColumnsEdit, cx: &mut Context<Self>) {
        let s = self.root.read(cx);
        let write = s
            .core()
            .settings()
            .edit_columns("processes".into(), s.features.processes.read(cx).snapshot.columns.clone(), edit);
        self.run(async move { write.wait().await }, cx)
    }
}
impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = monitor::store::claim(&self.root, None, false, w, cx);
        let s = self.root.read(cx);
        let mon = s.features.monitor.read(cx);
        let conn = monitor::store::target(s, mon);
        if self.owner != owner || self.connection.as_deref() != conn {
            self.owner = owner;
            self.connection = conn.map(str::to_owned);
            self.message.clear();
            self.filter = None;
        }
        let theme = s.theme();
        let m = &theme.metrics;
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .debug_selector(|| "processes-panel".into());
        if let Some(message) = self.message.text() {
            root = root.child(ui::error_text("processes-error", message.clone(), theme))
        }
        let Some(id) = conn else { return root.child(t("ui-monitor-none")) };
        let local = id == mon.local && !s.core().settings().monitor_local();
        if !mon.summary.enabled || local {
            let local = mon.summary.enabled;
            let core = s.core().clone();
            return root
                .child(t(if local { "ui-monitor-local-off" } else { "ui-monitor-off" }))
                .when(local, |e| e.child(t("ui-monitor-local-off-hint")))
                .child(
                    ui::button(t("ui-monitor-enable"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let core = core.clone();
                            s.run(
                                async move {
                                    if local {
                                        core.settings().set_monitor_local(true).await
                                    } else {
                                        core.monitor().set_enabled(true).await
                                    }
                                },
                                cx,
                            )
                        }))
                        .build(theme),
                );
        }
        let snap = &s.features.processes.read(cx).snapshot;
        if snap.connection.as_deref() != conn {
            return root;
        }
        let content = process_content(snap.status, snap.total, snap.shown, !snap.filter.is_empty());
        match content {
            ProcessContent::Sentence if snap.status == ProcessesStatus::NeedsAgent => {
                if let Some(agent) = s.core().monitor().agent(id.into()) {
                    return root
                        .when(agent.purpose.is_some(), |e| e.child(snap.note.clone()))
                        .child(monitor::agent_controls(id, &agent, s, cx));
                }
                return root.child(snap.note.clone());
            }
            ProcessContent::Busy | ProcessContent::Sentence => {
                return root
                    .p(px(m.spacing[3]))
                    .when(content == ProcessContent::Busy, |e| e.child(ui::spinner(theme)))
                    .child(snap.note.clone());
            }
            _ if snap.status == ProcessesStatus::Stale => root = root.child(ui::error_text("processes-stale", snap.note.clone(), theme)),
            _ => {}
        }
        if self.filter.is_none() {
            let text = snap.filter.clone();
            let label = t("ui-processes-filter");
            let input = ui::input_state(label.clone(), label, false, w, cx);
            ui::fill_input(&input, text, w, cx);
            cx.subscribe(&input, |s, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    s.root.read(cx).core().processes().set_filter(ui::input_value(&input, cx).to_string())
                }
            })
            .detach();
            self.filter = Some(input);
        }
        let s = self.root.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let snap = &s.features.processes.read(cx).snapshot;
        let mut count = rokan_app::i18n::label_count("ui-processes-count".into(), snap.total);
        if snap.selection.is_some() {
            count.push_str(" · ");
            count.push_str(&t("ui-processes-order-held"))
        }
        let stored = s.core().settings().table("processes".into()).unwrap_or_default();
        let cols = ui::table_layout::merge(&snap.columns, stored.columns);
        let width = self.width;
        let weak = cx.weak_entity();
        root = root.child(
            div()
                .w_full()
                .child(
                    ui::panel_header(theme)
                        .child(div().flex_1().min_w_0().truncate().text_size(px(m.caption)).child(count))
                        .child(
                            div()
                                .w(px(m.h28 * 6.))
                                .min_w(px(m.h28 * 2.))
                                .child(ui::text_input(self.filter.as_ref().unwrap(), theme).filled()),
                        ),
                )
                .on_children_prepainted(move |bounds, _, cx| {
                    let measured = f32::from(bounds[0].size.width);
                    if measured != width {
                        let weak = weak.clone();
                        cx.defer(move |cx| {
                            let _ = weak.update(cx, |p, cx| {
                                p.width = measured;
                                cx.notify()
                            });
                        })
                    }
                }),
        );
        if content == ProcessContent::NoMatch {
            let input = self.filter.as_ref().unwrap().clone();
            let model = s.core().processes();
            return root.child(t("ui-processes-empty")).child(
                ui::button(t("ui-clear-filter"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                    .on_click(move |_, w, cx| {
                        ui::fill_input(&input, String::new(), w, cx);
                        model.set_filter(String::new());
                    })
                    .build(theme),
            );
        }
        if content == ProcessContent::Empty {
            return root.child(t("ui-processes-empty"));
        }
        root.child(table::listing(
            ui::table_layout::fit_with_fill(&cols, width, m.scale, "command"),
            table::chooser(&cols, cx),
            &self.root,
            cx,
        ))
    }
}
