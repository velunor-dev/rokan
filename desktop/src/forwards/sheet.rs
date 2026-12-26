//! Mirrors RokanViews/Forwards/ForwardSheet.swift. Probe the port on any bind that is not remote, and only on
//! a change of endpoint or save. A new version of the forwards list only repeats the check against its own
//! listeners. Dismissal must never cancel a replacement session.
use super::*;
use gpui_kit::base::input::{InputEvent, InputState};
use rokan_app::app::AppError;
const BINDS: [&str; 2] = ["127.0.0.1", "::1"];
const FIELDS: [(&str, &str, Option<ForwardField>); 5] = [
    ("forward-name", "forwards-column-name", None),
    ("forward-bind", "ui-forward-bind", Some(ForwardField::Bind)),
    ("forward-port", "ui-forward-port", Some(ForwardField::Port)),
    ("forward-target-host", "ui-forward-target-host", Some(ForwardField::TargetHost)),
    ("forward-target-port", "ui-forward-target-port", Some(ForwardField::TargetPort)),
];

pub(crate) struct Closed;
impl gpui_kit::EventEmitter<Closed> for Sheet {}
pub(crate) struct Sheet {
    nested: bool,
    store: Entity<Store>,
    model: Arc<Forwards>,
    edit: ForwardEdit,
    fields: [Entity<InputState>; 5],
    hosts: Vec<HostChoice>,
    occupied: bool,
    port: ForwardPortCheck,
    error: Option<AppError>,
    saving: bool,
    life: ui::SheetLife,
}
pub(super) fn present(store: Entity<Store>, w: &mut Window, cx: &mut App) {
    if let Some(view) = build(store, false, w, cx) {
        crate::sheet::present(view.into(), w, cx);
    }
}
pub(crate) fn build(store: Entity<Store>, nested: bool, w: &mut Window, cx: &mut App) -> Option<Entity<Sheet>> {
    let model = store.read(cx).core().forwards();
    let edit = model.presentation().editing?;
    let view = cx.new(|cx: &mut Context<Sheet>| {
        let i = &edit.input;
        let values = [&i.name, &i.bind, &i.port, &i.target_host, &i.target_port];
        let fields = std::array::from_fn(|n| {
            let input = ui::input_state(t(FIELDS[n].1), "", false, w, cx);
            ui::fill_input(&input, values[n].clone(), w, cx);
            cx.subscribe_in(&input, w, move |s, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) && !input.read(cx).is_composing() {
                    let text = ui::input_value(input, cx).to_string();
                    s.change(cx, |i| {
                        *([&mut i.name, &mut i.bind, &mut i.port, &mut i.target_host, &mut i.target_port][n]) = text
                    })
                }
            })
            .detach();
            input
        });
        cx.on_release(|s, _| {
            if s.current() {
                s.model.cancel_edit()
            }
        })
        .detach();
        let load = model.clone();
        cx.spawn(async move |weak, cx| {
            let result = load.host_choices().await;
            let _ = weak.update(cx, |s, cx| {
                match result {
                    Ok(rows) => s.hosts = rows,
                    Err(e) => s.error = Some(e),
                }
                cx.notify()
            });
        })
        .detach();
        cx.observe(&store.read(cx).features.forwards.clone(), |s: &mut Sheet, _, cx| {
            if !s.saving && !s.life.closing() && s.current() && s.check_port(false) {
                cx.notify()
            }
        })
        .detach();
        let mut sheet = Sheet {
            nested,
            store,
            model,
            edit,
            fields,
            hosts: vec![],
            occupied: false,
            port: Default::default(),
            error: None,
            saving: false,
            life: Default::default(),
        };
        sheet.check_port(true);
        sheet
    });
    Some(view)
}
impl Sheet {
    fn current(&self) -> bool {
        self.model.presentation().editing.is_some_and(|e| e.session == self.edit.session)
    }
    fn check_port(&mut self, probe: bool) -> bool {
        let check = |occupied| self.model.port_check(self.edit.input.clone(), self.edit.id.clone(), occupied);
        if probe {
            let result = check(false);
            self.occupied = result.probe.is_some_and(|port| probe::in_use(&result.bind, port));
        }
        let port = check(self.occupied);
        std::mem::replace(&mut self.port, port) != self.port
    }
    fn invalid(&self, field: ForwardField) -> Option<&AppError> {
        self.error
            .as_ref()
            .filter(|e| matches!(e, AppError::ForwardField { field: at, .. } if *at == field))
    }
    fn change(&mut self, cx: &mut Context<Self>, apply: impl FnOnce(&mut ForwardInput)) {
        if self.saving || self.life.closing() || !self.current() {
            return;
        }
        let mut input = self.edit.input.clone();
        apply(&mut input);
        let old = &self.edit.input;
        if input == *old {
            return;
        }
        let check = input.kind != old.kind || input.bind != old.bind || input.port != old.port;
        self.error = None;
        self.model.update_edit(input);
        if let Some(edit) = self.model.presentation().editing {
            self.edit = edit
        }
        if check {
            self.check_port(true);
        }
        cx.notify()
    }
    fn kind(&mut self, kind: Kind, w: &mut Window, cx: &mut Context<Self>) {
        self.change(cx, |i| i.kind = kind);
        if kind == Kind::Remote {
            ui::fill_input(&self.fields[1], self.edit.input.bind.clone(), w, cx)
        }
    }
    fn reply(&mut self, yes: bool, cx: &mut Context<Self>) {
        if self.saving || self.life.closing() || !self.current() {
            return;
        }
        cx.notify();
        if !yes {
            self.model.cancel_edit();
            self.life.close(cx);
            return;
        }
        self.check_port(true);
        if self.port.conflict.is_some() {
            return;
        }
        self.saving = true;
        self.error = None;
        let model = self.model.clone();
        let edit = self.edit.clone();
        cx.spawn(async move |weak, cx| {
            let saved = model.save_edit(edit).await;
            let _ = weak.update(cx, |s, cx| {
                s.saving = false;
                match saved {
                    Err(e) if s.current() => s.error = Some(e),
                    _ => {
                        s.life.close(cx);
                    }
                }
                cx.notify()
            });
        })
        .detach()
    }
}
impl Render for Sheet {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let i = &self.edit.input;
        let kind = i.kind as usize;
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let disabled = self.saving || self.life.closing();
        let labeled = |label: &str, child: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(m.spacing[1]))
                .text_size(px(m.caption))
                .text_color(theme.color(TextSecondary))
                .child(t(label))
                .child(child)
        };
        let field = |n: usize| {
            let (id, key, at) = FIELDS[n];
            let mut field = ui::text_input(&self.fields[n], theme).label(t(key)).mono(n != 0);
            let conflict = self.port.conflict.clone().filter(|_| at == Some(ForwardField::Port));
            if let Some(msg) = conflict.or_else(|| self.invalid(at?).map(ToString::to_string)) {
                field = field.error(msg)
            }
            div().debug_selector(move || id.into()).child(field.build())
        };
        let controls = ui::seg_control(
            "forward-kind",
            KINDS.map(|k| ui::Choice::new(t(kind_info(k).1)).disabled(disabled)).into(),
            kind,
            ui::ControlSize::Regular,
            theme,
            cx.listener(|s, n: &usize, w, cx| s.kind(KINDS[*n], w, cx)),
        );
        let selected = self.hosts.iter().position(|h| h.id == i.connection);
        let mut choices: Vec<_> = self
            .hosts
            .iter()
            .map(|h| ui::Choice::new(h.name.clone()).disabled(disabled || self.edit.locked_host))
            .collect();
        if selected.is_none() {
            choices.push(ui::Choice::new(t("ui-forward-host-placeholder")).disabled(true))
        }
        let hosts = ui::dropdown(
            t("ui-forward-host"),
            choices,
            selected.unwrap_or(self.hosts.len()),
            theme,
            cx.listener(|s, n: &usize, _, cx| {
                let id = s.hosts[*n].id.clone();
                s.change(cx, |i| i.connection = id)
            }),
        );
        let bind = if i.kind == Kind::Remote {
            field(1)
        } else {
            labeled(
                "ui-forward-detail-listen-local",
                ui::dropdown(
                    t("ui-forward-detail-listen-local"),
                    BINDS.map(|v| ui::Choice::new(v).disabled(disabled)).into(),
                    usize::from(i.bind == BINDS[1]),
                    theme,
                    cx.listener(|s, n: &usize, _, cx| s.change(cx, |i| i.bind = BINDS[*n].into())),
                )
                .into_any_element(),
            )
        };
        let bind = div().child(ui::tooltip("forward-bind-tip", t("ui-tip-forward-bind"), bind, theme));
        let pair = |left: Div, right: Div| {
            div()
                .flex()
                .gap(px(m.spacing[2]))
                .child(left.flex_1().min_w_0())
                .child(right.w(px(m.sheet_width / 5.)))
        };
        let preview = self.model.preview(i.clone());
        let view = cx.entity();
        let form = div()
            .max_h(ui::dialog_room(w, theme).height - px(m.editor_footer_height + m.h56 + m.h44))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(m.spacing[3]))
                    .child(labeled("ui-forward-kind", controls.into_any_element()))
                    .child(page::diagram(preview.from, preview.to, theme))
                    .child(div().text_color(theme.color(TextSecondary)).child(preview.description))
                    .child(field(0))
                    .child(labeled("ui-forward-host", hosts.into_any_element()))
                    .when_some(self.invalid(ForwardField::Host), |e, msg| {
                        e.child(ui::error_text("forward-host-error", msg.to_string(), theme).debug_selector(|| "forward-host-error".into()))
                    })
                    .child(pair(bind, field(2)))
                    .when(i.kind == Kind::Remote, |e| {
                        e.child(div().text_color(theme.color(TextSecondary)).child(t("ui-forward-bind-remote-note")))
                    })
                    .when(i.kind != Kind::Dynamic, |e| e.child(pair(field(3), field(4))))
                    .child(
                        div().flex().items_center().justify_between().child(t("ui-forward-auto-start")).child(
                            ui::toggle(
                                t("ui-forward-auto-start"),
                                i.auto_start,
                                if disabled { ui::ButtonState::Disabled } else { Default::default() },
                                theme,
                            )
                            .on_change(move |on, _, _, cx| view.update(cx, |s, cx| s.change(cx, |i| i.auto_start = on))),
                        ),
                    ),
            );
        let message = self.port.note.clone().or_else(|| self.error.as_ref().map(ToString::to_string));
        let actions = ui::actions_row(theme)
            .gap(px(m.spacing[2]))
            .child(div().flex_1().children(message.map(|msg| ui::error_text("forward-error", msg, theme))))
            .child(
                ui::button(t("ui-cancel"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                    .id("forward-cancel")
                    .disabled(disabled)
                    .on_click(cx.listener(|s, _, _, cx| s.reply(false, cx)))
                    .build(theme),
            )
            .child(
                ui::button(t("ui-save"), ui::ButtonKind::Primary, ui::ControlSize::Regular)
                    .id("forward-save")
                    .disabled(disabled || self.port.conflict.is_some())
                    .on_click(cx.listener(|s, _, _, cx| s.reply(true, cx)))
                    .build(theme),
            );
        ui::form_dialog(
            t(if self.edit.id.is_none() { "ui-forward-new" } else { "ui-forward-title-edit" }),
            None,
            ui::scroll("forward-sheet", form, ui::ScrollAxis::Vertical),
            actions,
            theme,
            cx.listener(|s, yes: &bool, _, cx| s.reply(*yes, cx)),
        )
        .life(self.life)
        .when(self.nested, |e| e.on_exit(cx.listener(|_, _, _, cx| cx.emit(Closed))))
        .layer(usize::from(self.nested))
    }
}
