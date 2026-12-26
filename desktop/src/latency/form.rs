//! The dialog for one target, and the question before one is deleted. The core checks, words and saves; every keystroke
//! goes there. A field takes the text of the core back while it is not typed in, as the port follows the chosen host
//! and an address starts empty.
//! The core keeps the target that `delete` words for `confirm_delete`, so it is called once for a question.
//! Enter in a field saves. Until the answer is there nothing can be changed and the dialog cannot be closed, as the core
//! writes what it was given and tells here how it went. The dialog goes when the core has no form any more, which is after a save and on a lock.
use super::*;
use crate::sheet;
use gpui_kit::{
    Focusable,
    base::input::{InputEvent, InputState},
};

#[derive(Clone, Copy, PartialEq)]
enum Text {
    Address,
    Name,
    Port,
    Loss,
    Delay,
}
const TEXTS: [Text; 5] = [Text::Address, Text::Name, Text::Port, Text::Loss, Text::Delay];

impl Text {
    fn of(self, form: &LatencyForm) -> &String {
        match self {
            Text::Address => &form.address,
            Text::Name => &form.name,
            Text::Port => &form.port,
            Text::Loss => &form.loss,
            Text::Delay => &form.delay,
        }
    }

    fn change(self, text: String) -> LatencyFormChange {
        match self {
            Text::Address => LatencyFormChange::Address { text },
            Text::Name => LatencyFormChange::Name { text },
            Text::Port => LatencyFormChange::Port { text },
            Text::Loss => LatencyFormChange::Loss { text },
            Text::Delay => LatencyFormChange::Delay { text },
        }
    }

    fn field(self) -> Option<LatencyField> {
        match self {
            Text::Address => Some(LatencyField::Address),
            Text::Name => None,
            Text::Port => Some(LatencyField::Port),
            Text::Loss => Some(LatencyField::Loss),
            Text::Delay => Some(LatencyField::Delay),
        }
    }
}

pub(crate) struct Dialog {
    store: Entity<Store>,
    latency: Arc<Latency>,
    shown: Rc<LatencyForm>,
    pub(super) inputs: [Entity<InputState>; 5],
    pub(super) menu_sample: Option<Rc<ui::MenuSample>>,
    life: ui::SheetLife,
}

pub(crate) fn open(store: &Entity<Store>, connection: &str, target: LatencyFormTarget, w: &mut Window, cx: &mut App) {
    let latency = store.read(cx).core().latency();
    latency.open_form(connection.into(), target);
    let Some(shown) = latency.form() else { return };
    let store = store.clone();
    let view = cx.new(|cx| Dialog::new(store, latency, shown, w, cx));
    sheet::present(view.into(), w, cx);
}

pub(crate) fn delete(latency: &Arc<Latency>, connection: &str, id: u32, w: &mut Window, cx: &mut App) {
    let Some(LatencyDeletion { title, text }) = latency.delete(connection.into(), id) else {
        return;
    };
    let (latency, connection) = (latency.clone(), connection.to_owned());
    let (there, host) = (latency.clone(), connection.clone());
    sheet::ask(
        move |_| ui::confirm_dialog(title.clone(), text.clone(), t("ui-delete"), true),
        move |_| there.panel(host.clone()).rows.iter().any(|row| row.id == id),
        move |yes, _, _| {
            if yes {
                latency.confirm_delete(connection, id)
            }
        },
        w,
        cx,
    )
}

impl Dialog {
    fn new(store: Entity<Store>, latency: Arc<Latency>, shown: LatencyForm, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let labels = &shown.labels;
        let inputs = TEXTS.map(|text| {
            let (label, hint) = match text {
                Text::Address => (&labels.address, ""),
                Text::Name => (&labels.name, labels.optional.as_str()),
                Text::Port => (&labels.port, ""),
                Text::Loss => (&labels.loss, ""),
                Text::Delay => (&labels.delay, ""),
            };
            let input = ui::input_state(label.clone(), hint.to_owned(), false, w, cx);
            cx.subscribe_in(&input, w, move |s: &mut Self, input, event: &InputEvent, w, cx| match event {
                InputEvent::Change => {
                    let typed = ui::input_value(input, cx).to_string();
                    if *text.of(&s.shown) != typed {
                        s.edit(text.change(typed), w, cx)
                    }
                }
                InputEvent::Blur => match text.field() {
                    Some(field) => s.edit(LatencyFormChange::Left { field }, w, cx),
                    None => s.fill(w, cx),
                },
                _ => {}
            })
            .detach();
            input
        });
        let pulse = store.read(cx).pulse(ModelId::Latency).clone();
        cx.observe_in(&pulse, w, |s, _, w, cx| s.refresh(w, cx)).detach();
        cx.on_release(|s, _| {
            if !s.life.closing() {
                s.latency.close_form()
            }
        })
        .detach();
        let dialog = Self {
            store,
            latency,
            shown: shown.into(),
            inputs,
            menu_sample: None,
            life: Default::default(),
        };
        dialog.fill(w, cx);
        dialog
    }

    fn input(&self, text: Text) -> &Entity<InputState> {
        &self.inputs[text as usize]
    }

    fn fill(&self, w: &mut Window, cx: &mut Context<Self>) {
        for text in TEXTS {
            let input = self.input(text);
            let value = text.of(&self.shown);
            if ui::input_value(input, cx) != *value && !input.focus_handle(cx).is_focused(w) {
                ui::fill_input(input, value.clone(), w, cx)
            }
            let off = self.shown.saving || text == Text::Loss && !self.shown.alert_loss || text == Text::Delay && !self.shown.alert_delay;
            if input.read(cx).is_editable() == off {
                input.update(cx, |input, cx| input.set_disabled(off, cx))
            }
        }
    }

    fn refresh(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.life.closing() {
            return;
        }
        let Some(shown) = self.latency.form() else {
            self.life.close(cx);
            return;
        };
        if *self.shown != shown {
            self.shown = shown.into();
            cx.notify()
        }
        self.fill(w, cx)
    }

    pub(super) fn edit(&mut self, change: LatencyFormChange, w: &mut Window, cx: &mut Context<Self>) {
        self.latency.edit_form(change);
        self.refresh(w, cx)
    }

    pub(super) fn type_address(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.edit(LatencyFormChange::Type, w, cx);
        self.input(Text::Address).update(cx, |input, cx| input.focus(w, cx))
    }

    fn frozen(&self) -> bool {
        self.shown.saving || self.life.closing()
    }

    pub(super) fn reply(&mut self, save: &bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.frozen() {
            return;
        }
        if *save {
            self.latency.save_form();
            self.refresh(w, cx)
        } else if self.life.close(cx) {
            self.latency.close_form()
        }
    }

    fn places(&self, theme: &Theme, cx: &Context<Self>) -> ui::ActionMenu {
        let shown = &self.shown;
        let labels = &shown.labels;
        let at = shown
            .hosts
            .iter()
            .position(|host| !shown.typed && shown.chosen.as_ref() == Some(&host.connection));
        let choice = match at.map(|i| &shown.hosts[i]) {
            _ if shown.typed => ui::Choice::new(labels.typed.clone()).icon(Glyph::Globe),
            Some(host) => ui::Choice {
                status: Some(if host.connected { ui::Status::Ok } else { ui::Status::Offline }),
                ..ui::Choice::new(host.name.clone())
            },
            None => ui::Choice::new(labels.choose.clone()),
        };
        let trigger = ui::dropdown_trigger(labels.target.clone().into(), Some(&choice), self.frozen(), theme)
            .w_full()
            .aria_value(choice.title.clone())
            .when(at.is_none() && !shown.typed, |e| e.text_color(theme.color(TextTertiary)));
        let (shown, this) = (shown.clone(), cx.weak_entity());
        let offline = theme.status_names[ui::Status::Offline as usize].clone();
        let mut menu = ui::deferred_menu(
            "latency-places",
            trigger,
            at.unwrap_or(if shown.typed { shown.hosts.len() } else { 0 }),
            self.store.clone(),
            cx,
            move || {
                let mut items: Vec<_> = shown
                    .hosts
                    .iter()
                    .enumerate()
                    .map(|(i, host)| {
                        let (this, connection) = (this.clone(), host.connection.clone());
                        let item = ui::MenuItem::choice(host.name.clone(), at == Some(i), move |w, cx| {
                            let connection = connection.clone();
                            let _ = this.update(cx, |s, cx| s.edit(LatencyFormChange::Choose { connection }, w, cx));
                        });
                        if host.connected { item } else { item.state(&offline) }
                    })
                    .collect();
                let mut other = ui::MenuItem::new(shown.labels.type_address.clone(), Glyph::Globe, move |w, cx| {
                    let _ = this.update(cx, |s, cx| s.type_address(w, cx));
                });
                other.id = Some("latency-type-address".into());
                other.separator = !items.is_empty();
                items.push(other);
                items
            },
        );
        menu.sample = self.menu_sample.clone();
        menu
    }

    fn note(&self, field: LatencyField, theme: &Theme) -> Option<impl IntoElement + use<>> {
        let changed = self.shown.changed.as_ref().filter(|changed| changed.field == field)?;
        let note = ui::warning_with_color("latency-changed", changed.text.clone(), StatusWarn, theme);
        Some(note.text_size(px(theme.metrics.caption)))
    }

    fn problem(&self, field: LatencyField) -> Option<&LatencyProblem> {
        self.shown.problems.iter().find(|problem| problem.field == field)
    }

    fn text(&self, text: Text, label: &str, theme: &Theme) -> Div {
        let input = ui::text_input(self.input(text), theme).label(label.to_owned()).mono(text != Text::Name);
        let problem = text.field().and_then(|field| self.problem(field));
        div().child(match problem {
            Some(problem) => input.error(problem.text.clone()).build().into_any_element(),
            None => input.build().into_any_element(),
        })
    }

    fn alert(&self, text: Text, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let shown = &self.shown;
        let loss = text == Text::Loss;
        let (label, on, unit) = if loss {
            (&shown.labels.loss, shown.alert_loss, "%")
        } else {
            (&shown.labels.delay, shown.alert_delay, "ms")
        };
        let problem = text.field().and_then(|field| self.problem(field));
        let state = if self.frozen() { ui::ButtonState::Disabled } else { ui::ButtonState::Normal };
        let check = cx.listener(move |s, on: &bool, w, cx| {
            let on = *on;
            let change = if loss {
                LatencyFormChange::AlertLoss { on }
            } else {
                LatencyFormChange::AlertDelay { on }
            };
            s.edit(change, w, cx)
        });
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[1]))
                    .text_size(px(m.body))
                    .child(ui::labeled_checkbox(label.clone(), on, false, state, theme).on_change(move |_, _, w, cx| check(&!on, w, cx)))
                    .child(
                        div()
                            .flex_none()
                            .w(px(64. * m.scale))
                            .when(!on, |e| e.opacity(m.disabled_opacity))
                            .child(ui::text_input(self.input(text), theme).invalid(problem.is_some()).build()),
                    )
                    .child(unit),
            )
            .children(problem.map(|problem| {
                div().pl(px(m.h24 + m.spacing[1])).pt(px(m.spacing[0])).child(ui::error_text_small(
                    if loss { "latency-loss" } else { "latency-delay" },
                    problem.text.clone(),
                    theme,
                ))
            }))
    }
}

impl Render for Dialog {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let shown = &self.shown;
        let frozen = self.frozen();
        let labels = &shown.labels;
        let field = |label: &str| {
            div()
                .flex()
                .flex_col()
                .gap(px(m.spacing[1]))
                .child(div().text_size(px(m.caption)).text_color(theme.color(TextSecondary)).child(label.to_owned()))
        };
        let target = field(&labels.target)
            .child(self.places(theme, cx))
            .children(
                self.problem(LatencyField::Target)
                    .map(|problem| ui::error_text_small("latency-target", problem.text.clone(), theme)),
            )
            .children(self.note(LatencyField::Target, theme));
        let method = div()
            .flex()
            .gap(px(m.spacing[2]))
            .child(field(&labels.method).flex_none().child(ui::seg_control(
                "latency-method",
                ["ICMP", "TCP"].map(|name| ui::Choice::new(name).disabled(frozen)).into(),
                shown.tcp as usize,
                ControlSize::Regular,
                theme,
                cx.listener(|s, i: &usize, w, cx| s.edit(LatencyFormChange::Tcp { on: *i == 1 }, w, cx)),
            )))
            .when(shown.tcp, |e| {
                e.child(self.text(Text::Port, &labels.port, theme).flex_none().w(px(144. * m.scale)))
            });
        let fields = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[3]))
            .child(target)
            .when(shown.typed, |e| {
                e.child(
                    self.text(Text::Address, &labels.address, theme)
                        .flex()
                        .flex_col()
                        .gap(px(m.spacing[1]))
                        .children(self.note(LatencyField::Address, theme)),
                )
                .child(self.text(Text::Name, &labels.name, theme))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(m.spacing[1]))
                    .child(method)
                    .children(self.note(LatencyField::Method, theme))
                    .children(self.note(LatencyField::Port, theme))
                    .children(shown.ssh_note.clone().map(|text| {
                        div()
                            .debug_selector(|| "latency-ssh".into())
                            .flex()
                            .gap(px(m.spacing[1]))
                            .text_size(px(m.caption))
                            .text_color(theme.color(TextSecondary))
                            .child(icon(Glyph::Info, px(m.icon), theme.color(TextTertiary)).flex_none())
                            .child(div().flex_1().min_w_0().child(text))
                    })),
            )
            .child(
                field(&labels.alerts)
                    .child(self.alert(Text::Loss, theme, cx))
                    .child(self.alert(Text::Delay, theme, cx))
                    .child(
                        div()
                            .text_size(px(m.caption))
                            .text_color(theme.color(TextTertiary))
                            .child(shown.alert_note.clone()),
                    ),
            )
            .children(shown.error.clone().map(|text| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[1]))
                    .child(ui::error_text_small("latency-refused", text, theme).flex_1().min_w_0())
                    .when(shown.can_reload, |e| {
                        e.child(
                            ui::button(t("manage-reload"), ButtonKind::Secondary, ControlSize::Compact)
                                .id("latency-reload")
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.latency.reload_form();
                                    s.refresh(w, cx)
                                }))
                                .build(theme),
                        )
                    })
            }));
        let actions = ui::actions_row(theme)
            .child(
                ui::button(t("ui-cancel"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("latency-cancel")
                    .disabled(frozen)
                    .on_click(cx.listener(|s, _, w, cx| s.reply(&false, w, cx)))
                    .build(theme),
            )
            .child(
                ui::button(shown.save.clone(), ButtonKind::Primary, ControlSize::Regular)
                    .id("latency-save")
                    .disabled(frozen || !shown.can_save)
                    .on_click(cx.listener(|s, _, w, cx| s.reply(&true, w, cx)))
                    .build(theme),
            );
        let room = ui::dialog_room(w, theme).height - px(m.editor_footer_height + m.h56 + m.h44);
        let area = div().max_h(room).mx(px(-m.spacing[0])).px(px(m.spacing[0]));
        ui::form_dialog(
            shown.title.clone(),
            Some(shown.start.clone().into()),
            ui::scroll("latency-fields", area, ui::ScrollAxis::Vertical).child(fields),
            actions,
            theme,
            cx.listener(Self::reply),
        )
        .dimmed()
        .life(self.life)
        .width(ui::FORM_COMPACT * m.scale)
    }
}
