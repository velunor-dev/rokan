//! The dialog that adds, reapplies or deletes a forward. It belongs to the window and not to the page it was opened on, and
//! goes when the core has no form any more: after its last step, when it is closed, and on a lock.
//!
//! Every keystroke goes to the core. A field takes the text of the core back while it is not typed in.
//!
//! While steps run, nothing but the button of the core ends the dialog: it has no close button then, Escape does
//! nothing, and `running` keeps the window from being hidden (`shell::close`). The time that a step has left is counted
//! here from its deadline, as the core says nothing while it only waits.
//!
//! A deletion that is done but took something of somebody else's back ends as `Failed`, with every step complete. What there
//! is to read about it is no alert then.
use super::*;
use gpui_kit::{
    Focusable,
    base::input::{InputEvent, InputState},
};
use rokan_app::manage::StepMark;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Text {
    Port,
    Source,
    Address,
    ToPort,
}
const TEXTS: [Text; 4] = [Text::Port, Text::Source, Text::Address, Text::ToPort];
const LABEL: f32 = 80.;

impl Text {
    fn of(self, form: &TunnelForm) -> &String {
        match self {
            Text::Port => &form.port,
            Text::Source => &form.source,
            Text::Address => &form.address,
            Text::ToPort => &form.to_port,
        }
    }

    fn label(self, labels: &TunnelLabels) -> &String {
        match self {
            Text::Port => &labels.port,
            Text::Source => &labels.source,
            Text::Address => &labels.address,
            Text::ToPort => &labels.to_port,
        }
    }

    fn change(self, text: String) -> TunnelChange {
        match self {
            Text::Port => TunnelChange::Port { text },
            Text::Source => TunnelChange::Source { text },
            Text::Address => TunnelChange::Address { text },
            Text::ToPort => TunnelChange::ToPort { text },
        }
    }

    fn field(self) -> TunnelField {
        match self {
            Text::Port => TunnelField::Port,
            Text::Source => TunnelField::Source,
            Text::Address => TunnelField::Address,
            Text::ToPort => TunnelField::ToPort,
        }
    }
}

pub(crate) struct Dialog {
    store: Entity<Store>,
    tunnels: Arc<Tunnels>,
    pub(super) shown: Rc<TunnelForm>,
    pub(super) inputs: [Entity<InputState>; 4],
    pub(super) menu_sample: Option<(&'static str, Rc<ui::MenuSample>)>,
    content: gpui_kit::ScrollHandle,
    life: ui::SheetLife,
}

pub(crate) fn show(store: &Entity<Store>, w: &mut Window, cx: &mut App) {
    let tunnels = store.read(cx).core().tunnels();
    let Some(shown) = tunnels.form() else { return };
    let store = store.clone();
    let view = cx.new(|cx| Dialog::new(store, tunnels, shown, w, cx));
    sheet::present(view.into(), w, cx);
}

fn problem(shown: &TunnelForm, field: TunnelField) -> Option<&TunnelProblem> {
    shown.problems.iter().find(|problem| problem.field == field)
}

fn chosen(choices: &[TunnelChoice]) -> Option<usize> {
    choices.iter().position(|choice| choice.selected)
}

fn small(text: impl Into<gpui_kit::SharedString>, theme: &Theme) -> Div {
    div()
        .text_size(px(theme.metrics.caption))
        .text_color(theme.color(TextTertiary))
        .child(text.into())
}

fn preview(text: String, theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .debug_selector(|| "tunnel-preview".into())
        .flex()
        .items_center()
        .min_h(px(m.h32))
        .px(px(m.spacing[2]))
        .py(px(m.spacing[0]))
        .rounded(px(m.radius))
        .bg(theme.color(Background))
        .text_size(px(m.caption))
        .text_color(theme.color(TextEmphasis))
        .font_family(theme.terminal_family.clone())
        .child(div().min_w_0().child(text))
}

fn facts(facts: &[TunnelFact], theme: &Theme) -> Div {
    let facts = facts
        .iter()
        .map(|fact| ui::fact(fact.label.clone(), fact.text.clone()).status(fact.good.then_some(ui::Status::Ok)));
    ui::fact_rows(facts, LABEL, theme)
}

fn finished(title: &str, theme: &Theme) -> impl IntoElement + use<> {
    let m = &theme.metrics;
    div()
        .id("tunnel-done")
        .role(gpui_kit::Role::Status)
        .aria_label(title.to_owned())
        .flex()
        .items_center()
        .gap(px(m.spacing[1]))
        .text_color(theme.color(TextEmphasis))
        .child(icon(Glyph::Check, px(m.icon), theme.color(StatusOk)))
        .child(title.to_owned())
}

impl Dialog {
    fn new(store: Entity<Store>, tunnels: Arc<Tunnels>, shown: TunnelForm, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let inputs = TEXTS.map(|text| {
            let hint = if text == Text::Source {
                shown.labels.any_source.clone()
            } else {
                String::new()
            };
            let input = ui::input_state(text.label(&shown.labels).clone(), hint, false, w, cx);
            cx.subscribe_in(&input, w, move |s: &mut Self, input, event: &InputEvent, w, cx| match event {
                InputEvent::Change => {
                    let typed = ui::input_value(input, cx).to_string();
                    if *text.of(&s.shown) != typed {
                        s.edit(text.change(typed), w, cx)
                    }
                }
                InputEvent::Blur => s.fill(w, cx),
                _ => {}
            })
            .detach();
            input
        });
        let pulse = store.read(cx).pulse(ModelId::Tunnels).clone();
        cx.observe_in(&pulse, w, |s, _, w, cx| s.refresh(w, cx)).detach();
        cx.on_release(|s, _| {
            if !s.life.closing() {
                s.tunnels.close()
            }
        })
        .detach();
        let dialog = Self {
            store,
            tunnels,
            shown: shown.into(),
            inputs,
            menu_sample: None,
            content: gpui_kit::ScrollHandle::new(),
            life: Default::default(),
        };
        dialog.fill(w, cx);
        dialog
    }

    fn fill(&self, w: &mut Window, cx: &mut Context<Self>) {
        for (text, input) in TEXTS.into_iter().zip(&self.inputs) {
            let value = text.of(&self.shown);
            if ui::input_value(input, cx) != *value && !input.focus_handle(cx).is_focused(w) {
                ui::fill_input(input, value.clone(), w, cx)
            }
        }
    }

    fn refresh(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.life.closing() {
            return;
        }
        let Some(shown) = self.tunnels.form() else {
            self.life.close(cx);
            return;
        };
        if *self.shown != shown {
            if std::mem::discriminant(&self.shown.stage) != std::mem::discriminant(&shown.stage) {
                self.content = gpui_kit::ScrollHandle::new()
            }
            self.shown = shown.into();
            cx.notify()
        }
        self.fill(w, cx)
    }

    pub(super) fn edit(&mut self, change: TunnelChange, w: &mut Window, cx: &mut Context<Self>) {
        self.tunnels.edit(change);
        self.refresh(w, cx)
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.life.close(cx) {
            self.tunnels.close()
        }
    }

    fn reply(&mut self, next: &bool, w: &mut Window, cx: &mut Context<Self>) {
        if *next {
            self.next(w, cx)
        } else if !matches!(self.shown.stage, TunnelStage::Running { .. }) {
            self.dismiss(cx)
        }
    }

    fn back(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.life.closing() {
            return;
        }
        match self.shown.stage {
            TunnelStage::Confirm { .. } => self.tunnels.back(),
            TunnelStage::Running { .. } => self.tunnels.cancel(),
            _ => self.dismiss(cx),
        }
        self.refresh(w, cx)
    }

    fn next(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.life.closing() {
            return;
        }
        match &self.shown.stage {
            TunnelStage::Form if self.shown.can_continue => {
                if let Some(jump) = self.tunnels.next() {
                    super::follow(&self.store.clone(), jump, cx)
                }
            }
            TunnelStage::Reading if self.shown.next.is_some() => self.tunnels.retry(),
            TunnelStage::Failed { .. } => self.tunnels.retry(),
            TunnelStage::Question { .. } | TunnelStage::Confirm { .. } => self.tunnels.start(),
            TunnelStage::Running { slow: Some(_), .. } => self.tunnels.keep_waiting(),
            TunnelStage::Done { .. } => self.dismiss(cx),
            _ => return,
        }
        self.refresh(w, cx)
    }

    fn repair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(missing) = &self.shown.missing else { return };
        let connection = missing.connection.clone();
        match missing.action {
            Some(TunnelAction::Connect) => {
                self.store.read(cx).core().sessions().connect(connection);
            }
            Some(TunnelAction::InstallAgent | TunnelAction::UpdateAgent) => {
                let tunnels = self.tunnels.clone();
                cx.spawn(async move |_, _| tunnels.install_agent(connection).await).detach()
            }
            Some(TunnelAction::Retry) => self.tunnels.retry(),
            None => {}
        }
        self.refresh(w, cx)
    }

    fn field(&self, label: &str, theme: &Theme) -> Div {
        let m = &theme.metrics;
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(m.spacing[1]))
            .child(div().text_size(px(m.caption)).text_color(theme.color(TextSecondary)).child(label.to_owned()))
    }

    fn text(&self, text: Text, theme: &Theme) -> Div {
        let shown = &self.shown;
        let input = ui::text_input(&self.inputs[text as usize], theme)
            .label(text.label(&shown.labels).clone())
            .mono(true);
        div().min_w_0().child(match problem(shown, text.field()) {
            Some(problem) => input.error(problem.text.clone()).build().into_any_element(),
            None => input.build().into_any_element(),
        })
    }

    fn segments(&self, id: &'static str, label: &str, choices: &[TunnelChoice], theme: &Theme, cx: &Context<Self>) -> Div {
        let changes: Vec<_> = choices.iter().map(|choice| choice.change.clone()).collect();
        let options = choices.iter().map(|choice| {
            let mut option = ui::Choice::new(choice.text.clone()).disabled(!choice.enabled);
            if let Some(note) = choice.note.as_ref().filter(|_| !choice.enabled) {
                option.spoken = Some(format!("{} · {note}", choice.text))
            }
            option
        });
        let control = ui::seg_control(
            id,
            options.collect(),
            chosen(choices).unwrap_or(choices.len()),
            ControlSize::Regular,
            theme,
            cx.listener(move |s, i: &usize, w, cx| s.edit(changes[*i].clone(), w, cx)),
        );
        div().flex().child(control.aria_label(label.to_owned()))
    }

    fn reasons(&self, choices: &[TunnelChoice], theme: &Theme) -> Option<Div> {
        let off = choices.iter().find(|choice| !choice.enabled)?;
        Some(small(off.note.clone()?, theme))
    }

    fn menu(
        &self,
        id: &'static str,
        trigger: gpui_kit::base::Button,
        selected: usize,
        cx: &Context<Self>,
        items: impl FnOnce(gpui_kit::WeakEntity<Self>) -> Vec<ui::MenuItem> + 'static,
    ) -> ui::ActionMenu {
        let this = cx.weak_entity();
        let mut menu = ui::deferred_menu(id, trigger.w_full(), selected, self.store.clone(), cx, move || items(this));
        menu.sample = self.menu_sample.as_ref().filter(|(open, _)| *open == id).map(|(_, sample)| sample.clone());
        menu
    }

    fn hosts(&self, theme: &Theme, cx: &Context<Self>) -> ui::ActionMenu {
        let shown = self.shown.clone();
        let at = chosen(&shown.hosts);
        let choice = at.map(|i| {
            let host = &shown.hosts[i];
            ui::Choice {
                status: Some(if host.note.is_none() { ui::Status::Ok } else { ui::Status::Offline }),
                ..ui::Choice::new(host.text.clone())
            }
        });
        let value = at.map(|i| &shown.hosts[i]).map_or_else(String::new, |host| match &host.note {
            Some(note) => format!("{} · {note}", host.text),
            None => host.text.clone(),
        });
        let trigger = ui::dropdown_trigger(shown.labels.host.clone().into(), choice.as_ref(), shown.hosts.is_empty(), theme).aria_value(value);
        self.menu("tunnel-host", trigger, at.unwrap_or_default(), cx, move |this| {
            let item = |host: &TunnelChoice| {
                let (this, change) = (this.clone(), host.change.clone());
                let item = ui::MenuItem::choice(host.text.clone(), host.selected, move |w, cx| {
                    let change = change.clone();
                    let _ = this.update(cx, |s, cx| s.edit(change, w, cx));
                });
                match &host.note {
                    Some(note) => item.state(note),
                    None => item,
                }
            };
            shown.hosts.iter().map(item).collect()
        })
    }

    fn services(&self, theme: &Theme, cx: &Context<Self>) -> ui::ActionMenu {
        let shown = self.shown.clone();
        let at = shown.services.iter().position(|row| row.selected);
        let trigger = ui::dropdown_trigger(
            shown.labels.service.clone().into(),
            Some(&ui::Choice::new(shown.service.clone())),
            shown.services.is_empty(),
            theme,
        )
        .aria_value(shown.service.clone())
        .when(at.is_none(), |e| e.text_color(theme.color(TextTertiary)));
        self.menu("tunnel-service", trigger, at.unwrap_or_default(), cx, move |this| {
            let item = |row: &TunnelServiceRow| {
                let (this, change) = (this.clone(), row.change.clone());
                ui::MenuItem::choice(format!("{} {}", row.port, row.name), row.selected, move |w, cx| {
                    let change = change.clone();
                    let _ = this.update(cx, |s, cx| s.edit(change, w, cx));
                })
                .state(&row.address)
            };
            shown.services.iter().map(item).collect()
        })
    }

    fn ways(&self, theme: &Theme, cx: &Context<Self>) -> ui::ActionMenu {
        let shown = self.shown.clone();
        let at = chosen(&shown.ways).unwrap_or_default();
        let choice = ui::Choice::new(shown.ways[at].text.clone());
        let trigger = ui::dropdown_trigger(shown.labels.way.clone().into(), Some(&choice), false, theme).aria_value(choice.title.clone());
        self.menu("tunnel-way", trigger, at, cx, move |this| {
            let item = |way: &TunnelChoice| {
                let (this, change) = (this.clone(), way.change.clone());
                ui::MenuItem::choice(way.text.clone(), way.selected, move |w, cx| {
                    let change = change.clone();
                    let _ = this.update(cx, |s, cx| s.edit(change, w, cx));
                })
                .disabled(!way.enabled)
            };
            shown.ways.iter().map(item).collect()
        })
    }

    fn missing(&self, theme: &Theme, cx: &Context<Self>) -> Option<Div> {
        let m = &theme.metrics;
        let line = || div().flex().items_center().gap(px(m.spacing[1])).min_h(px(m.h24)).text_size(px(m.caption));
        let Some(missing) = &self.shown.missing else {
            let text = self.shown.reading.clone()?;
            return Some(line().text_color(theme.color(TextSecondary)).child(ui::spinner(theme)).child(text));
        };
        let button = missing.action_text.clone().map(|text| {
            let button = ui::button(text, ButtonKind::Secondary, ControlSize::Compact);
            button
                .id("tunnel-repair")
                .disabled(missing.installing)
                .on_click(cx.listener(|s, _, w, cx| s.repair(w, cx)))
                .build(theme)
        });
        let text = ui::warning_with_color("tunnel-missing", missing.text.clone(), StatusWarn, theme).text_color(theme.color(TextSecondary));
        let hint = missing.hint.clone().map(|hint| small(hint, theme).flex_1().min_w_0());
        Some(
            div()
                .child(
                    line()
                        .child(if hint.is_some() { text.flex_none() } else { text.flex_1().min_w_0() })
                        .children(hint)
                        .when(missing.installing, |e| e.child(ui::spinner(theme)))
                        .children(button),
                )
                .children(missing.failure.clone().map(|text| ui::error_text_small("tunnel-install", text, theme))),
        )
    }

    fn form(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let shown = &self.shown;
        let labels = &shown.labels;
        let far = shown.target == TunnelTarget::Host;
        let row = || div().flex().items_start().gap(px(m.spacing[2]));
        let narrow = px(152. * m.scale);
        let refused = |field, id| problem(shown, field).map(|problem| ui::error_text_small(id, problem.text.clone(), theme));
        let place = match shown.target {
            TunnelTarget::Host => row().child(
                self.field(&labels.host, theme)
                    .flex_1()
                    .child(self.hosts(theme, cx))
                    .children(refused(TunnelField::Host, "tunnel-host-problem"))
                    .children(self.missing(theme, cx)),
            ),
            TunnelTarget::Address => row()
                .child(self.text(Text::Address, theme).flex_1())
                .child(self.text(Text::ToPort, theme).flex_none().w(narrow)),
            TunnelTarget::ThisHost => row().child(self.text(Text::ToPort, theme).flex_1()),
        };
        let ways = (!shown.ways.is_empty()).then(|| {
            self.field(&labels.way, theme)
                .flex_1()
                .child(self.ways(theme, cx))
                .children(refused(TunnelField::Way, "tunnel-way-problem"))
                .children(shown.way_note.clone().map(|note| small(note, theme)))
        });
        let mut note = shown.note.clone().map(|note| small(note, theme).debug_selector(|| "tunnel-note".into()));
        let vias = (!shown.vias.is_empty()).then(|| {
            let changes: Vec<_> = shown.vias.iter().map(|via| via.change.clone()).collect();
            let options = shown.vias.iter().map(|via| {
                let option = ui::Choice::new(via.text.clone()).disabled(!via.enabled);
                match &via.note {
                    Some(note) => option.detail(note.clone()),
                    None => option,
                }
            });
            self.field(&labels.via, theme)
                .child(ui::option_list(
                    "tunnel-via",
                    labels.via.clone(),
                    options.collect(),
                    chosen(&shown.vias),
                    theme,
                    cx.listener(move |s, i: &usize, w, cx| s.edit(changes[*i].clone(), w, cx)),
                ))
                .children(refused(TunnelField::Via, "tunnel-via-problem"))
                .children(note.take())
        });
        let transport = (!shown.transports.is_empty()).then(|| {
            self.field(&labels.transport, theme)
                .flex_none()
                .child(self.segments("tunnel-transport", &labels.transport, &shown.transports, theme, cx))
                .children(self.reasons(&shown.transports, theme))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[3]))
            .child(
                self.field(&labels.target, theme)
                    .child(self.segments("tunnel-target", &labels.target, &shown.targets, theme, cx))
                    .children(self.reasons(&shown.targets, theme))
                    .when(!far, |e| e.children(self.missing(theme, cx))),
            )
            .child(place.child(self.field(&labels.protocol, theme).flex_none().child(self.segments(
                "tunnel-protocol",
                &labels.protocol,
                &shown.protocols,
                theme,
                cx,
            ))))
            .child(
                row()
                    .child(self.text(Text::Port, theme).flex_none().w(narrow))
                    .child(self.text(Text::Source, theme).flex_1()),
            )
            .when(far, |e| e.child(self.field(&labels.service, theme).child(self.services(theme, cx))))
            .children(vias)
            .children(note)
            .when(transport.is_some() || ways.is_some(), |e| e.child(row().children(transport).children(ways)))
            .children(shown.preview.clone().map(|text| preview(text, theme)))
            .children(shown.error.clone().map(|text| ui::error_text_small("tunnel-error", text, theme)))
    }

    fn question(&self, message: &str, tunnel: Option<&TunnelBox>, room: gpui_kit::Pixels, theme: &Theme, cx: &Context<Self>) -> ui::Modal {
        let m = &theme.metrics;
        let shown = &self.shown;
        let mut dialog = ui::confirm_dialog(shown.title.clone(), message.to_owned(), shown.next.clone().unwrap_or_default(), true);
        if let Some(TunnelBox { title, text, on }) = tunnel {
            let (on, owner) = (*on, cx.entity());
            let check = ui::labeled_checkbox(title.clone(), on, false, ui::ButtonState::Normal, theme)
                .description(text.clone())
                .on_change(move |_, _, w, cx| owner.update(cx, |s, cx| s.edit(TunnelChange::WithTunnel { on: !on }, w, cx)));
            dialog = dialog.detail(
                div()
                    .debug_selector(|| "tunnel-box".into())
                    .child(div().flex().child(check))
                    .child(small(text.clone(), theme).pl(px(m.h32))),
            )
        }
        dialog.life(self.life).room(room, &self.content).build(theme, cx.listener(Self::reply))
    }
}

impl Render for Dialog {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let shown = &self.shown;
        let room = ui::dialog_room(w, theme).height;
        let body = || div().flex().flex_col().gap(px(m.spacing[3]));
        let (id, footer, body) = match &shown.stage {
            TunnelStage::Question { message, tunnel } => {
                let room = room - px(2. * m.spacing[4]);
                return self.question(message, tunnel.as_ref(), room, theme, cx).dimmed().into_any_element();
            }
            TunnelStage::Form => ("tunnel-fields", None, self.form(theme, cx)),
            TunnelStage::Reading => (
                "tunnel-fields",
                None,
                body()
                    .children(self.missing(theme, cx))
                    .children(shown.error.clone().map(|text| ui::error_text_small("tunnel-error", text, theme))),
            ),
            TunnelStage::Confirm { sides, footer } => (
                "tunnel-confirm",
                footer.clone(),
                ui::fact_sections(
                    sides.iter().map(|side| {
                        let rows = side
                            .rows
                            .iter()
                            .map(|row| ui::fact(row.label.clone(), row.text.clone()).below(row.note.clone()));
                        (side.title.clone(), rows.collect())
                    }),
                    LABEL,
                    theme,
                ),
            ),
            TunnelStage::Running { steps, slow } => (
                "tunnel-running",
                None,
                body().child(ui::running_steps(steps, theme)).children(slow.as_ref().map(|slow| {
                    div()
                        .debug_selector(|| "tunnel-slow".into())
                        .flex()
                        .flex_col()
                        .gap(px(m.spacing[1]))
                        .child(ui::warning_with_color("tunnel-wait", slow.title.clone(), StatusWarn, theme))
                        .child(small(slow.hint.clone(), theme))
                        .child(facts(&slow.facts, theme))
                })),
            ),
            TunnelStage::Failed { steps, failure, left } => (
                "tunnel-failed",
                None,
                body()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(m.spacing[0]))
                            .child(if steps.iter().all(|step| step.mark == StepMark::Complete) {
                                finished(&failure.title, theme).into_any_element()
                            } else {
                                ui::warning_text("tunnel-failure", failure.title.clone(), theme).into_any_element()
                            })
                            .children(left.iter().map(|text| small(text.clone(), theme))),
                    )
                    .child(ui::running_steps(steps, theme))
                    .children(failure.detail.clone().map(|text| ui::output_text("tunnel-output", text, theme))),
            ),
            TunnelStage::Done { title, facts: rows } => (
                "tunnel-finished",
                None,
                body()
                    .child(finished(title, theme))
                    .children(shown.preview.clone().map(|text| preview(text, theme)))
                    .child(facts(rows, theme)),
            ),
        };
        let running = matches!(shown.stage, TunnelStage::Running { .. });
        let form = matches!(shown.stage, TunnelStage::Form);
        let keep = match &shown.stage {
            TunnelStage::Running { slow, .. } => slow.as_ref().map(|slow| slow.keep_waiting.clone()),
            _ => shown.next.clone(),
        };
        let actions = ui::actions_row(theme)
            .children(footer.map(|text| small(text, theme).flex_1().min_w_0()))
            .children(shown.back.clone().map(|text| {
                ui::button(text, ButtonKind::Secondary, ControlSize::Regular)
                    .id("tunnel-back")
                    .on_click(cx.listener(|s, _, w, cx| s.back(w, cx)))
                    .build(theme)
            }))
            .children(keep.map(|text| {
                ui::button(text, ButtonKind::Primary, ControlSize::Regular)
                    .id("tunnel-next")
                    .disabled(form && !shown.can_continue)
                    .on_click(cx.listener(|s, _, w, cx| s.next(w, cx)))
                    .build(theme)
            }));
        let area = div()
            .max_h(room - px(m.editor_footer_height + m.h56 + m.h44))
            .mx(px(-m.spacing[0]))
            .px(px(m.spacing[0]));
        ui::form_dialog_framed(
            shown.title.clone(),
            None,
            ui::scroll(id, area, ui::ScrollAxis::Vertical).handle(&self.content).child(body),
            actions,
            if running { ui::FormFrame::Locked } else { ui::FormFrame::Ruled },
            theme,
            cx.listener(Self::reply),
        )
        .dimmed()
        .pages(&self.content)
        .life(self.life)
        .width(if form { ui::FORM_SMALL } else { ui::FORM_COMPACT } * m.scale)
        .into_any_element()
    }
}
