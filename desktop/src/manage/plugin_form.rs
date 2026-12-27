//! The ticket owns the controls. Refreshes can change busy and issue, never the input values or kinds.
//! Secrets go directly from the masked input into the model's validation and submission arguments.
use super::*;
use gpui_kit::{
    SharedString,
    base::input::{InputEvent, InputState},
};
use rokan_app::plugins::form::{PluginFieldIssue, PluginFieldKind as K, PluginForm, PluginInput};
use ui::{ButtonKind, ControlSize};

pub(super) struct Form {
    store: Entity<ManageStore>,
    form: PluginForm,
    entry: ui::FirstTabStop,
    inputs: Vec<Option<Entity<InputState>>>,
    edited: Vec<bool>,
    left: Vec<bool>,
    issues: Vec<PluginFieldIssue>,
}
pub(super) fn new(store: Entity<ManageStore>, form: PluginForm, w: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx: &mut Context<Form>| {
        let mut inputs = vec![];
        for (i, f) in form.fields.iter().enumerate() {
            if f.kind == K::Bool || f.kind == K::Choice && !f.free_text {
                inputs.push(None);
                continue;
            }
            let label = if f.hint.is_empty() {
                f.label.clone()
            } else {
                format!("{}, {}", f.label, f.hint)
            };
            let input = ui::input_state(label, "", f.kind == K::Secret, w, cx);
            if !f.text.is_empty() {
                ui::fill_input(&input, f.text.clone(), w, cx)
            }
            input.update(cx, |s, cx| s.set_disabled(form.busy || !f.enabled, cx));
            cx.subscribe_in(&input, w, move |v, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    v.edited[i] = true;
                    v.check(cx)
                }
                InputEvent::Blur if v.edited[i] => {
                    v.left[i] = true;
                    cx.notify()
                }
                _ => {}
            })
            .detach();
            ui::on_enter(&input, w, cx, |v, _, _, _, cx| {
                if v.form.danger {
                    v.store.update(cx, |m, cx| {
                        m.model.close_plugin_form(v.form.ticket);
                        m.update(cx)
                    })
                } else {
                    v.submit(cx)
                }
            });
            inputs.push(Some(input));
        }
        cx.observe_in(&store, w, |v, store, w, cx| match &store.read(cx).plugins.dialog {
            Some(PluginDialog::Action { form }) if form.ticket == v.form.ticket => {
                if v.form.busy == form.busy && v.form.issue == form.issue {
                    return;
                }
                let refused = form.issue.is_some() && v.form.issue != form.issue;
                v.form.busy = form.busy;
                v.form.issue.clone_from(&form.issue);
                for (field, input) in v.form.fields.iter().zip(&v.inputs) {
                    if let Some(input) = input {
                        input.update(cx, |s, cx| s.set_disabled(v.form.busy || !field.enabled, cx))
                    }
                }
                if refused {
                    let entry = v.entry.clone();
                    let ticket = v.form.ticket;
                    w.on_next_frame(move |w, cx| {
                        if entry.0.is_rendered(w) && matches!(&store.read(cx).plugins.dialog,Some(PluginDialog::Action{form}) if form.ticket==ticket) {
                            entry.focus(w, cx)
                        }
                    })
                }
                cx.notify()
            }
            _ => v.clear(w, cx),
        })
        .detach();
        cx.on_release_in(w, |v, w, cx| v.clear(w, cx)).detach();
        let n = inputs.len();
        let mut v = Form {
            store,
            form,
            entry: ui::FirstTabStop(cx.focus_handle().tab_stop(false)),
            inputs,
            edited: vec![false; n],
            left: vec![false; n],
            issues: vec![],
        };
        v.check(cx);
        v
    })
    .into()
}
impl Form {
    fn clear(&mut self, w: &mut Window, cx: &mut App) {
        for (f, input) in self.form.fields.iter().zip(&self.inputs) {
            if f.kind == K::Secret
                && let Some(input) = input
            {
                input.update(cx, |s, cx| s.set_masked(true, w, cx));
                if !ui::input_is_empty(input, cx) {
                    ui::fill_input(input, "", w, cx)
                }
            }
        }
    }
    fn values(&self, cx: &App) -> Vec<PluginInput> {
        self.form
            .fields
            .iter()
            .zip(&self.inputs)
            .map(|(f, input)| PluginInput {
                id: f.id.clone(),
                on: f.on,
                text: match input {
                    Some(input) if f.kind == K::Secret => std::mem::take(&mut *ui::input_secret(input, cx)).into(),
                    Some(input) => ui::input_value(input, cx).to_string().into(),
                    None => f.text.clone().into(),
                },
            })
            .collect()
    }
    fn check(&mut self, cx: &mut Context<Self>) {
        self.issues = self.store.read(cx).model.check_plugin_form(self.form.ticket, self.values(cx));
        cx.notify()
    }
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.form.busy || !self.issues.is_empty() {
            return;
        }
        let values = self.values(cx);
        self.store
            .update(cx, |m, cx| m.started(m.model.submit_plugin_form(self.form.ticket, values), cx))
    }
    pub(super) fn sample(&mut self, page: ShotPage, w: &mut Window, cx: &mut Context<Self>) {
        match page {
            ShotPage::ManagePluginsNarrowForm => {
                self.edit("name", "Orders-2026", w, cx);
                self.edit("owner", "app", w, cx)
            }
            ShotPage::ManagePluginsFieldError => {
                self.edit("name", "pg_orders", w, cx);
                self.edit("password", "short", w, cx)
            }
            ShotPage::ManagePluginsRefusedForm => {
                self.edit("name", "billing", w, cx);
                self.edit("password", "private-test-pass", w, cx);
                self.submit(cx)
            }
            _ => {}
        }
    }
    fn edit(&mut self, id: &str, value: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.form.fields.iter().position(|f| f.id == id) {
            if let Some(input) = &self.inputs[i] {
                ui::fill_input(input, value.to_owned(), w, cx)
            } else {
                self.form.fields[i].text = value.to_owned()
            }
            self.left[i] = true;
            self.check(cx)
        }
    }
    fn field(&self, i: usize, theme: &Theme, cx: &Context<Self>) -> gpui_kit::Stateful<Div> {
        let f = &self.form.fields[i];
        let m = &theme.metrics;
        let disabled = self.form.busy || !f.enabled;
        let mut cell = div()
            .id(SharedString::from(f.id.clone()))
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(m.spacing[1]))
            .text_size(px(m.caption))
            .text_color(theme.color(TextSecondary));
        let error = self.issues.iter().find(|e| e.id == f.id && self.left[i]);
        if error.is_some() {
            let id = f.id.clone();
            cell = cell.debug_selector(move || format!("plugins-error-{id}"))
        }
        if let Some(input) = &self.inputs[i] {
            let mut field = ui::text_input(input, theme).label(f.label.clone()).mono(true);
            if f.kind == K::Secret {
                field = field.reveal(SharedString::from(format!("plugins-reveal-{}", f.id)), cx);
                if !ui::input_is_empty(input, cx) {
                    field = field.large_mask()
                }
            }
            if let Some(e) = error {
                field = field.error(e.message.clone())
            }
            return cell.child(field.build());
        }
        let owner = cx.entity();
        let label = if f.hint.is_empty() {
            f.label.clone()
        } else {
            format!("{}, {}", f.label, f.hint)
        };
        if f.kind == K::Bool {
            return cell.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_h(px(m.h32))
                    .text_size(px(m.body))
                    .text_color(theme.color(Text))
                    .child(f.label.clone())
                    .child(
                        ui::toggle(label, f.on, if disabled { ui::ButtonState::Disabled } else { ui::ButtonState::Normal }, theme).on_change(
                            move |value, _, _, cx| {
                                owner.update(cx, |v, cx| {
                                    v.form.fields[i].on = value;
                                    v.check(cx)
                                })
                            },
                        ),
                    ),
            );
        }
        let mut choices: Vec<_> = f
            .options
            .iter()
            .map(|o| {
                let mut c = ui::Choice::new(o.label.clone());
                c.enabled = !disabled;
                c
            })
            .collect();
        let selected = f.options.iter().position(|o| o.value == f.text).unwrap_or_else(|| {
            let mut c = ui::Choice::new(t("plugin-view-choose"));
            c.enabled = false;
            choices.push(c);
            choices.len() - 1
        });
        cell.child(f.label.clone())
            .child(ui::dropdown(label, choices, selected, theme, move |&index, _, cx| {
                owner.update(cx, |v, cx| {
                    let f = &mut v.form.fields[i];
                    f.text.clone_from(&f.options[index].value);
                    v.left[i] = true;
                    v.check(cx)
                })
            }))
            .when_some(error, |e, err| e.child(ui::alert_text(("plugins-choice-error", i), err.message.clone(), theme)))
    }
}
impl Render for Form {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
        let theme = root.read(cx).theme();
        let m = &theme.metrics;
        let f = &self.form;
        let ticket = f.ticket;
        let store = self.store.clone();
        let cancel = move |cx: &mut App| {
            store.update(cx, |m, cx| {
                m.model.close_plugin_form(ticket);
                m.update(cx)
            })
        };
        let owner = cx.entity();
        if f.fields.is_empty() && !f.busy && f.issue.is_none() {
            let dialog = ui::confirm_dialog(f.title.clone(), f.message.clone().unwrap_or_default(), f.confirm.clone(), f.danger);
            let dialog = if f.danger { dialog.cancel_first() } else { dialog };
            return dialog.build(theme, move |yes, _, cx| if *yes { owner.update(cx, Form::submit) } else { cancel(cx) });
        }
        let mut fields = div().flex().flex_col().gap(px(m.spacing[3]));
        if !f.danger && !f.busy {
            fields = fields.child(self.entry.clone());
        }
        let mut i = 0;
        while i < f.fields.len() {
            if f.fields[i].visible {
                let mut row = div().flex().items_start().gap(px(m.spacing[2])).child(self.field(i, theme, cx));
                if f.fields.get(i + 1).is_some_and(|f| f.visible && f.beside) {
                    i += 1;
                    row = row.child(div().w(px(112. * m.scale)).flex_none().flex().child(self.field(i, theme, cx)))
                }
                fields = fields.child(row)
            }
            i += 1;
        }
        let room = crate::plugins::sheet_height(w, theme) - m.h56 - m.editor_footer_height - 2. * m.spacing[3] - 2. * m.separator;
        let mut fields = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[3]))
            .max_h(px(room))
            .child(ui::scroll("plugins-fields", fields.min_h_0(), ui::ScrollAxis::Vertical).track_focus(&self.entry.0));
        if let Some(message) = &f.message {
            fields = fields.child(
                ui::warning_with_color("plugins-warning", message.clone(), StatusWarn, theme)
                    .debug_selector(|| "plugins-warning".into())
                    .text_size(px(m.caption))
                    .flex_none(),
            )
        }
        if let Some(issue) = &f.issue {
            fields = fields.child(
                div()
                    .flex_none()
                    .debug_selector(|| "plugins-refused".into())
                    .flex()
                    .flex_col()
                    .gap(px(m.spacing[0]))
                    .child(ui::alert_text("plugins-refusal", issue.message.clone(), theme))
                    .when_some(issue.detail.clone(), |d, detail| {
                        d.child(ui::scroll(
                            "plugins-diagnostic",
                            div()
                                .debug_selector(|| "plugins-diagnostic".into())
                                .max_h(px(room / 3.))
                                .p(px(m.spacing[2]))
                                .rounded(px(m.radius))
                                .bg(theme.color(Field))
                                .font_family(theme.terminal_family.clone())
                                .text_size(px(m.caption))
                                .child(base::SelectableText::new("plugins-error", detail)),
                            ui::ScrollAxis::Vertical,
                        ))
                    }),
            )
        }
        let close = cancel.clone();
        let mut back = ui::button(t("ui-cancel"), ButtonKind::Secondary, ControlSize::Regular)
            .id("plugins-form-cancel")
            .on_click(move |_, _, cx| close(cx))
            .build(theme);
        let submit = owner.clone();
        let mut save = ui::button(
            f.confirm.clone(),
            if f.danger { ButtonKind::Danger } else { ButtonKind::Primary },
            ControlSize::Regular,
        )
        .id("plugins-form-save")
        .on_click(move |_, _, cx| submit.update(cx, Form::submit));
        if f.danger {
            save = save.no_return();
            back = back.initial()
        }
        if let Some(err) = self.issues.first() {
            save = save.blocked(err.message.clone().into())
        }
        let actions = ui::actions_row(theme)
            .when(f.danger, |d| d.gap(px(m.spacing[5])))
            .child(back)
            .child(ui::action_button(
                save,
                if f.busy {
                    ui::ActionState::Busy(Duration::MAX)
                } else {
                    ui::ActionState::Idle
                },
                theme,
            ));

        ui::form_dialog(f.title.clone(), None, fields, actions, theme, move |yes, _, cx| {
            if !yes { cancel(cx) } else { owner.update(cx, Form::submit) }
        })
        .when(f.danger, |modal| modal.cancel_on_enter())
        .width(crate::plugins::sheet_width(w, theme, ui::FORM_SMALL))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, lock_hidden},
        manage::{plugin_page::tests::selected, plugins::tests::click, tests::Scene},
        shell::tests::shutdown,
        shot::finish_frames,
    };
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
    fn open<'a>(cx: &'a mut TestAppContext, id: &str) -> (Scene, &'a mut VisualTestContext, Entity<Form>) {
        let (s, cx) = selected(cx, if matches!(id, "access" | "memory") { 4 } else { 0 });
        s.store.update(cx, |m, cx| {
            m.started(m.model.request_plugin_action(id.into(), (id == "drop_database").then(|| "billing".into())), cx)
        });
        s.wait(cx, |m| m.model.settled());
        finish_frames(cx);
        let form = s
            .shell
            .read_with(cx, |sh, _| sh.sheet.clone().expect("form presented").downcast::<Form>().ok().unwrap());
        (s, cx, form)
    }
    #[gpui_kit::test]
    fn each_field_kind_has_its_control(cx: &mut TestAppContext) {
        for id in ["create_database", "create_role", "access", "memory"] {
            let (s, cx, f) = open(cx, id);
            f.read_with(cx, |f, _| {
                for (i, field) in f.form.fields.iter().enumerate() {
                    assert_eq!(f.inputs[i].is_some(), field.free_text || !matches!(field.kind, K::Bool | K::Choice))
                }
            });
            shutdown(&s.root, cx)
        }
    }
    #[gpui_kit::test]
    fn form_opens_with_loaded_values_only(cx: &mut TestAppContext) {
        let (s, cx, f) = open(cx, "memory");
        let input = f.read_with(cx, |f, cx| {
            let i = f.inputs[0].clone().unwrap();
            assert!(!ui::input_value(&i, cx).is_empty());
            i
        });
        cx.update(|w, cx| ui::fill_input(&input, "123", w, cx));
        s.store.update(cx, |m, cx| m.started(m.model.refresh_plugin_page(), cx));
        s.wait(cx, |m| m.model.settled());
        finish_frames(cx);
        cx.update(|_, cx| assert_eq!(ui::input_value(&input, cx).as_ref(), "123"));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn issue_shows_after_leaving_the_field(cx: &mut TestAppContext) {
        let (s, cx, f) = open(cx, "create_role");
        cx.update(|w, _| w.activate_window());
        draw(cx);
        cx.update(|w, cx| w.input("Orders-2026", cx));
        draw(cx);
        assert!(cx.debug_bounds("plugins-error-name").is_none());
        f.read_with(cx, |v, cx| {
            assert_eq!(ui::input_value(v.inputs[0].as_ref().unwrap(), cx).as_ref(), "Orders-2026");
            assert!(v.edited[0] && v.issues.iter().any(|e| e.id == "name"));
        });
        cx.update(|w, cx| f.read(cx).inputs[1].clone().unwrap().update(cx, |i, cx| i.focus(w, cx)));
        draw(cx);
        assert!(cx.debug_bounds("plugins-error-name").is_some());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn refused_form_keeps_its_input(cx: &mut TestAppContext) {
        let (s, cx, f) = open(cx, "create_role");
        f.update_in(cx, |f, w, cx| {
            f.edit("name", "billing", w, cx);
            f.edit("password", "private-test-pass", w, cx)
        });
        draw(cx);
        cx.update(|w, cx| w.press("enter", cx));
        s.wait(cx, |m| matches!(&m.plugins.dialog,Some(PluginDialog::Action{form}) if form.issue.is_some()));
        finish_frames(cx);
        f.read_with(cx, |f, cx| assert_eq!(ui::input_value(f.inputs[0].as_ref().unwrap(), cx).as_ref(), "billing"));
        assert!(cx.debug_bounds("plugins-refused").is_some());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn secret_is_hidden_again_and_cleared(cx: &mut TestAppContext) {
        for mode in 0..4 {
            let (s, cx, f) = open(cx, "create_role");
            if mode == 1 {
                futures::executor::block_on(s.core.set_password(None, "temporary-password".into())).unwrap();
            }
            let input = f.update_in(cx, |f, w, cx| {
                f.edit("password", "temporary", w, cx);
                f.inputs[f.form.fields.iter().position(|x| x.id == "password").unwrap()].clone().unwrap()
            });
            draw(cx);
            click(cx, "plugins-reveal-password");
            assert!(!input.read_with(cx, |i, _| i.presentation().is_masked()));
            match mode {
                0 => click(cx, "plugins-form-cancel"),
                1 => lock_hidden(&s.root, cx),
                2 => cx.update(crate::shell::hide),
                _ => s.store.update(cx, |m, cx| m.jump(crate::manage::tests::host(1), ManageSection::Services, cx)),
            }
            finish_frames(cx);
            cx.update(|_, cx| assert!(input.read(cx).presentation().is_masked() && ui::input_is_empty(&input, cx)));
            shutdown(&s.root, cx)
        }
    }
    #[gpui_kit::test]
    fn danger_form_starts_on_cancel_and_accepts_dismissal_keys(cx: &mut TestAppContext) {
        for id in ["drop_database", "access"] {
            for key in ["enter", "escape", "space"] {
                let (s, cx, _) = open(cx, id);
                cx.update(|w, cx| {
                    assert_eq!(
                        w.find(if id == "drop_database" { "dialog-cancel" } else { "plugins-form-cancel" }).focused(),
                        Some(true)
                    );
                    w.press(key, cx)
                });
                finish_frames(cx);
                assert!(s.core.manage().plugin_dialog().is_none(), "{id} {key}");
                assert!(s.core.mock_call_log().iter().all(|c| !c.contains("manage.plugin_action")));
                shutdown(&s.root, cx)
            }
        }
    }

    #[gpui_kit::test]
    fn deactivation_hides_an_open_secret(cx: &mut TestAppContext) {
        let (s, cx, f) = open(cx, "create_role");
        cx.update(|w, _| w.activate_window());
        let input = f.update_in(cx, |v, w, cx| {
            v.edit("password", "private-test-pass", w, cx);
            v.inputs[1].clone().unwrap()
        });
        draw(cx);
        click(cx, "plugins-reveal-password");
        assert!(!input.read_with(cx, |i, _| i.presentation().is_masked()));
        cx.deactivate_window();
        draw(cx);
        cx.update(|w, cx| {
            w.activate_window();
            assert!(input.read(cx).presentation().is_masked());
            assert_eq!(*ui::input_secret(&input, cx), "private-test-pass");
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn disabled_secret_cannot_be_revealed(cx: &mut TestAppContext) {
        let (s, cx, f) = open(cx, "create_role");
        let input = f.read_with(cx, |v, _| v.inputs[1].clone().unwrap());
        input.update(cx, |i, cx| i.set_disabled(true, cx));
        draw(cx);
        cx.update(|w, _| assert_eq!(w.find("plugins-reveal-password").disabled(), Some(true)));
        shutdown(&s.root, cx)
    }

    fn refusal() -> rokan_app::plugins::PluginText {
        rokan_app::plugins::PluginText {
            message: "Refused".into(),
            detail: Some("Cannot write configuration".into()),
        }
    }
    #[gpui_kit::test]
    fn long_form_keeps_feedback_above_the_buttons(cx: &mut TestAppContext) {
        let (s, cx, f) = open(cx, "access");
        cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
        f.update(cx, |v, cx| {
            v.form.issue = Some(refusal());
            let mut field = v.form.fields[0].clone();
            field.kind = K::Bool;
            for i in 0..25 {
                field.id = format!("extra-{i}");
                field.label = field.id.clone();
                v.form.fields.push(field.clone());
                v.left.push(false);
                v.inputs.push(None);
            }
            cx.notify()
        });
        draw(cx);
        let warning = cx.debug_bounds("plugins-warning").unwrap();
        let error = cx.debug_bounds("plugins-refused").unwrap();
        let save = cx.update(|w, _| w.find("plugins-form-save").bounds());
        assert!(
            warning.bottom() <= error.top() && error.bottom() <= save.top() && save.bottom() <= px(600.),
            "{warning:?} {error:?} {save:?}"
        );
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn refusal_shows_output_only_from_the_host(cx: &mut TestAppContext) {
        let (s, cx, f) = open(cx, "create_role");
        cx.simulate_accessibility_activation();
        for detail in [Some("role exists".to_string()), None] {
            let output = detail.is_some();
            f.update(cx, |v, cx| {
                v.form.issue = Some(rokan_app::plugins::PluginText {
                    message: "Another task is running".into(),
                    detail,
                });
                cx.notify()
            });
            draw(cx);
            cx.update(|w, _| {
                assert!(w.debug_a11y_tree_json().unwrap().contains("Another task is running"));
            });
            assert_eq!(cx.debug_bounds("plugins-diagnostic").is_some(), output);
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn fields_use_the_model_ids(cx: &mut TestAppContext) {
        let (s, cx, _) = open(cx, "create_role");
        cx.update(|w, _| assert!(w.within("password").try_find("plugins-reveal-password").is_some()));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn danger_has_an_alert_and_separated_actions(cx: &mut TestAppContext) {
        let (s, cx, _) = open(cx, "access");
        cx.simulate_accessibility_activation();
        draw(cx);
        cx.update(|w, _| {
            assert_eq!(
                w.find("plugins-form-save").bounds().left() - w.find("plugins-form-cancel").bounds().right(),
                px(24.)
            );
            assert!(w.debug_a11y_tree_json().unwrap().contains("Alert"));
        });
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn return_from_a_danger_input_cancels(cx: &mut TestAppContext) {
        let (s, cx, f) = open(cx, "access");
        let input = f.read_with(cx, |v, _| v.inputs.iter().flatten().next().unwrap().clone());
        input.update_in(cx, |i, w, cx| i.focus(w, cx));
        draw(cx);
        cx.update(|w, cx| w.press("enter", cx));
        finish_frames(cx);
        assert!(s.core.manage().plugin_dialog().is_none());
        assert!(!s.core.mock_call_log().iter().any(|c| c.contains("manage.plugin_action")));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn first_enabled_control_gets_focus_on_open_and_refusal(cx: &mut TestAppContext) {
        for kind in [K::Choice, K::Bool] {
            let (s, cx, f) = open(cx, "memory");
            let mut form = f.read_with(cx, |v, _| v.form.clone());
            let mut first = form.fields[1].clone();
            first.id = "first".into();
            first.label = "First".into();
            first.hint.clear();
            first.kind = kind;
            first.beside = false;
            first.free_text = false;
            let mut disabled = first.clone();
            disabled.id = "disabled".into();
            disabled.label = "Disabled".into();
            disabled.enabled = false;
            form.fields.insert(0, first);
            form.fields.insert(0, disabled);
            form.ticket += 1;
            form.danger = false;
            s.store.update(cx, |m, cx| {
                m.plugins.dialog = Some(PluginDialog::Action { form });
                cx.notify()
            });
            finish_frames(cx);
            cx.update(|w, cx| {
                assert_eq!(w.find("First").focused(), Some(true));
                w.press("tab", cx)
            });
            draw(cx);
            cx.update(|w, _| assert_ne!(w.find("First").focused(), Some(true)));
            s.store.update(cx, |m, cx| {
                let Some(PluginDialog::Action { form }) = &mut m.plugins.dialog else {
                    panic!()
                };
                form.issue = Some(refusal());
                cx.notify()
            });
            finish_frames(cx);
            cx.update(|w, _| assert_eq!(w.find("First").focused(), Some(true)));
            shutdown(&s.root, cx)
        }
    }

    #[gpui_kit::test]
    fn space_activates_only_the_focused_danger_action(cx: &mut TestAppContext) {
        let (s, cx, _) = open(cx, "access");
        cx.update(|w, cx| w.press("tab", cx));
        draw(cx);
        cx.update(|w, cx| {
            assert_eq!(w.find("plugins-form-save").focused(), Some(true));
            w.press("space", cx)
        });
        s.wait(cx, |m| m.model.settled());
        finish_frames(cx);
        assert_eq!(s.core.mock_call_log().iter().filter(|c| c.contains("manage.plugin_action")).count(), 1);
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn return_on_danger_save_still_cancels(cx: &mut TestAppContext) {
        let (s, cx, _) = open(cx, "access");
        cx.update(|w, cx| w.press("tab", cx));
        draw(cx);
        cx.update(|w, cx| {
            assert_eq!(w.find("plugins-form-save").focused(), Some(true));
            w.press("enter", cx)
        });
        finish_frames(cx);
        assert!(s.core.manage().plugin_dialog().is_none());
        assert!(!s.core.mock_call_log().iter().any(|c| c.contains("manage.plugin_action")));
        shutdown(&s.root, cx)
    }
}
