//! Coalesce output publications at the next frame. The model owns the stream even while the page is hidden.
use super::*;
use rokan_app::plugins::{
    list::PluginCommand,
    task::{PluginRunView, PluginTone},
};
use ui::{ButtonKind, ControlSize};

impl plugins::State {
    pub(super) fn output_visible(&self) -> bool {
        self.pane.task.is_some() && (self.pane.view == Some(PluginView::Task) || self.shows_output)
    }
}
impl ManageStore {
    pub(super) fn read_plugin_output(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.plugins;
        s.pending_output = false;
        if s.output_visible()
            && let Some(t) = &s.pane.task
        {
            let change = s.job.read(&self.model, OutputSource::Plugin, t.stream, self.snapshot.plugin_output_version);
            s.output.apply(change);
            cx.notify()
        }
    }
}
pub(super) fn banner(store: &Entity<ManageStore>, task: &PluginRunView, state: &plugins::State, theme: &Theme) -> Div {
    let b = ui::panel_banner(task.title.clone(), theme);
    let mut b = match task.tone {
        PluginTone::Done => b.symbol(Glyph::Check),
        PluginTone::Failed => b.warning(),
        PluginTone::Running => b.progress(),
    };
    if let Some(detail) = &task.detail {
        b = b.detail(detail.clone())
    }
    for (i, action) in task.buttons.iter().enumerate() {
        let mut button = plugins::command(store, &task.id, action, ControlSize::Compact).id(("plugins-command", i));
        if action.command == PluginCommand::Cancel
            && let Some(run) = task.run
        {
            let store = store.clone();
            button = button.on_click(move |_, _, cx| store.update(cx, |m, cx| m.started(m.model.cancel_plugin_run(run), cx)))
        }
        b = b.action(button)
    }
    if state.pane.view == Some(PluginView::Page) && task.has_output {
        let expanded = state.shows_output;
        let store = store.clone();
        b = b.button(
            "plugins-toggle",
            t(if expanded { "plugin-view-output-hide" } else { "ui-site-output" }),
            move |_, _, cx| {
                store.update(cx, |m, cx| {
                    m.plugins.shows_output = !expanded;
                    m.plugins.pending_output = !expanded;
                    cx.notify()
                })
            },
        )
    }
    if task.dismissable
        && let Some(run) = task.run
    {
        let store = store.clone();
        b = b.dismiss("plugins-task-dismiss", move |_, _, cx| {
            store.update(cx, |m, cx| {
                m.model.dismiss_plugin_task(run);
                m.update(cx)
            })
        })
    }
    let m = &theme.metrics;
    div()
        .flex_none()
        .flex()
        .flex_col()
        .child(b.into_element().id("plugins-task").when(state.announce_end, |e| {
            e.role(if task.tone == PluginTone::Done {
                gpui_kit::Role::Status
            } else {
                gpui_kit::Role::Alert
            })
            .aria_label(task.title.clone())
        }))
        .when_some(task.raw.as_ref(), |e, raw| {
            e.child(ui::scroll(
                "plugins-error",
                div()
                    .max_h(px(m.h32 * 3.))
                    .px(px(m.spacing[2]))
                    .font_family(theme.terminal_family.clone())
                    .text_size(px(m.caption))
                    .child(base::SelectableText::new("plugins-error-text", raw.clone())),
                ui::ScrollAxis::Vertical,
            ))
        })
}
pub(super) fn output(store: &Entity<ManageStore>, state: &ManageStore, theme: &Theme) -> Div {
    let s = &state.plugins;
    let task = s.pane.task.as_ref().unwrap();
    let m = &theme.metrics;
    let copy = store.clone();
    let steps = div()
        .w(px(224. * m.scale))
        .flex_none()
        .h_full()
        .border_r(px(m.separator))
        .border_color(theme.color(Hairline))
        .px(px(m.spacing[2]))
        .py(px(m.spacing[3]))
        .child(
            div()
                .text_color(theme.color(TextTertiary))
                .text_size(px(m.caption))
                .mb(px(m.spacing[3]))
                .child(task.steps_title.clone()),
        )
        .child(ui::step_list(&task.steps, state.now() as u64, theme));
    let head = common::info_header(theme).child(t("plugin-view-output")).child(div().flex_1()).child(
        ui::button(t("ui-site-copy"), ButtonKind::Text, ControlSize::Compact)
            .id("plugins-output-copy")
            .disabled(!task.has_output || s.job.lines.text.is_empty())
            .icon(Glyph::Copy)
            .on_click(move |_, _, cx| ui::clipboard::copy(copy.read(cx).plugins.output.text(), cx))
            .build(theme),
    );
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .debug_selector(|| "plugins-output".into())
        .child(ui::scroll("plugins-steps", steps, ui::ScrollAxis::Vertical))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(head)
                .child(s.output.view("plugins-lines", theme)),
        )
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::draw,
        manage::{
            plugins::tests::{click, scene},
            tests::{Scene, host},
        },
        shell::tests::shutdown,
    };
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
    use rokan_app::backend::mock::PluginScene as S;
    fn selected(cx: &mut TestAppContext, s: S) -> (Scene, &mut VisualTestContext) {
        let (s, cx) = scene(cx, s);
        s.select("postgresql", cx);
        (s, cx)
    }
    #[gpui_kit::test]
    fn guard_feedback_includes_the_port_detail(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, S::Stopped);
        cx.simulate_accessibility_activation();
        s.store.update(cx, |m, cx| {
            m.firewall.guard.verifying = Some("change".into());
            m.plugins.pane.port_note = Some("port detail".into());
            cx.notify()
        });
        draw(cx);
        assert!(cx.debug_bounds("banner-detail").is_some());
        cx.update(|w, _| assert!(w.debug_a11y_tree_json().unwrap().contains("port detail")));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn cancel_shows_its_reason(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, S::Running);
        cx.simulate_accessibility_activation();
        draw(cx);
        let reason = s
            .store
            .read_with(cx, |m, _| m.plugins.pane.task.as_ref().unwrap().buttons[0].blocked.clone().unwrap());
        cx.update(|w, _| assert!(w.debug_a11y_tree_json().unwrap().contains(&reason)));
        cx.update(|w, _| assert_eq!(w.find(("plugins-command", 0usize)).disabled(), Some(true)));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn coming_back_shows_the_same_task(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, S::Running);
        let run = s.core.manage().plugins_state().task.unwrap().run.unwrap();
        for i in 0..2 {
            s.store.update(cx, |m, cx| match i {
                0 => m.set_section(ManageSection::Services, cx),
                _ => m.jump(host(1), ManageSection::Services, cx),
            });
            draw(cx);
            assert!(cx.debug_bounds("plugins-output").is_none());
            s.store.update(cx, |m, cx| m.jump(host(0), ManageSection::Services, cx));
            s.wait(cx, |m| m.snapshot.plugins_nav.iter().any(|p| p.id == "postgresql"));
            s.select("postgresql", cx);
            s.wait(cx, |m| m.model.plugins_state().task.is_some_and(|t| t.run == Some(run)));
            draw(cx);
            assert!(cx.debug_bounds("plugins-output").is_some());
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn removed_plugin_leaves_its_page(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, S::Stopped);
        assert!(s.core.mock_plugins(host(0), S::None));
        futures::executor::block_on(s.core.manage().refresh_plugins().wait());
        s.store.update(cx, |m, cx| m.update(cx));
        crate::shot::finish_frames(cx);
        assert_eq!(s.store.read_with(cx, |m, _| m.section()), ManageSection::Services);
        assert!(cx.debug_bounds("manage-plugin-postgresql").is_none() && cx.debug_bounds("manage-plugins-install").is_some());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn every_failure_offers_a_way_on(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, S::InstallFailed);
        for scenario in [S::InstallFailed, S::UpdateFailed, S::UninstallFailed, S::Damaged] {
            assert!(s.core.mock_plugins(host(0), scenario));
            futures::executor::block_on(s.core.manage().refresh_plugins().wait());
            s.store.update(cx, |m, cx| m.update(cx));
            draw(cx);
            if scenario == S::Damaged {
                cx.update(|w, _| assert_ne!(w.find("plugins-notice-action").disabled(), Some(true)))
            } else {
                cx.update(|w, _| assert_ne!(w.find(("plugins-command", 0usize)).disabled(), Some(true)))
            }
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn output_replaces_and_restores_the_page(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, S::UpdateFailed);
        for show in [true, false] {
            click(cx, "plugins-toggle");
            assert_eq!(cx.debug_bounds("plugins-output").is_some(), show);
            assert_eq!(cx.debug_bounds("plugins-page").is_some(), !show);
            if show {
                crate::shot::finish_frames(cx);
                click(cx, "plugins-output-copy");
                let expected = s.core.manage().text_block(OutputSource::Plugin, 0, 65536).bytes;
                assert!(!expected.is_empty());
                cx.update(|_, cx| assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap().as_bytes(), expected));
            }
        }
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn task_and_notice_close_separately(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, S::Done);
        s.wait(cx, |m| m.plugins.pane.task.as_ref().is_some_and(|t| t.dismissable));
        for (task, name) in [(false, "orders"), (true, "inventory")] {
            s.store
                .update(cx, |m, cx| m.started(m.model.request_plugin_action("create_role".into(), None), cx));
            s.wait(cx, |m| matches!(m.plugins.dialog, Some(PluginDialog::Action { .. })));
            s.store.update(cx, |m, cx| {
                let Some(PluginDialog::Action { form }) = &m.plugins.dialog else { panic!() };
                let values = [("name", name), ("password", "long enough")]
                    .into_iter()
                    .map(|(id, text)| rokan_app::plugins::form::PluginInput {
                        id: id.into(),
                        text: text.to_owned().into(),
                        on: false,
                    })
                    .collect();
                m.started(m.model.submit_plugin_form(form.ticket, values), cx)
            });
            s.wait(cx, |m| m.model.settled() && m.plugins.dialog.is_none());
            crate::shot::finish_frames(cx);
            let before = s.core.manage().plugins_state();
            assert!(before.notice.is_some() && before.task.is_some());
            cx.update(|w, _| {
                w.find("plugins-task-dismiss");
                w.find("plugins-dismiss");
            });
            click(cx, if task { "plugins-task-dismiss" } else { "plugins-dismiss" });
            let after = s.core.manage().plugins_state();
            assert_eq!(after.task, if task { None } else { before.task });
            assert_eq!(after.notice, if task { before.notice } else { None });
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn empty_output_cannot_replace_clipboard(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, S::InstallFailed);
        s.store.update(cx, |m, cx| {
            m.plugins.pane.task.as_mut().unwrap().has_output = false;
            cx.notify()
        });
        draw(cx);
        cx.update(|w, _| assert_eq!(w.find("plugins-output-copy").disabled(), Some(true)));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn historical_failure_is_not_announced(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, S::InstallFailed);
        cx.simulate_accessibility_activation();
        draw(cx);
        let title = s.core.manage().plugins_state().task.unwrap().title;
        cx.update(|w, _| assert!(!w.debug_a11y_tree_json().unwrap().contains(&title)));
        shutdown(&s.root, cx)
    }
}
