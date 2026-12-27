//! The dialog that adds, edits and renews costs. The core checks, words and saves: what is typed goes there as it is, and a
//! field takes its text back while it is not typed in. Which fields there are follows the form. The core announces every
//! change, and only that brings the form here, once for each. So `shown` can be behind what was typed, and a field sends
//! every change without a look at it.
//! The dialog goes when the core has no form any more: after a save, on a lock and when the record is gone. While it is
//! saved nothing can be changed and the dialog cannot be closed.
//! A renewal that needs nothing entered is saved without a dialog. The core has a form for it only once that failed, so
//! `open` waits for one until something else is opened.
//! Taking a domain out changes the text of the domains also while it is typed in.
//! The answer to a refused save stands below the fields, where it shows however far they are scrolled.
use super::*;
use crate::sheet;
use gpui_kit::{
    Focusable, Role, Subscription,
    base::input::{InputAccessibility, InputEvent, InputState, TextareaState},
};
use std::collections::HashMap;
use ui::date_time::{DateEvent, DateField};

const DOMAIN_ROWS: usize = 6;
const DOMAINS_WIDTH: f32 = 640.;
const DATE: f32 = 132.;
const CYCLES: [(CostCycle, &str); 9] = [
    (CostCycle::Month, "ui-costs-cycle-month"),
    (CostCycle::Quarter, "ui-costs-cycle-quarter"),
    (CostCycle::HalfYear, "ui-costs-cycle-half-year"),
    (CostCycle::Year, "ui-costs-cycle-year"),
    (CostCycle::TwoYears, "ui-costs-cycle-two-years"),
    (CostCycle::ThreeYears, "ui-costs-cycle-three-years"),
    (CostCycle::Custom, "ui-costs-cycle-custom"),
    (CostCycle::Once, "ui-costs-cycle-once"),
    (CostCycle::Usage, "ui-costs-cycle-usage"),
];
const UNITS: [(CostUnit, &str); 3] = [
    (CostUnit::Day, "ui-costs-unit-day"),
    (CostUnit::Month, "ui-costs-unit-month"),
    (CostUnit::Year, "ui-costs-unit-year"),
];
const SOURCES: [(CostDueSource, &str); 2] = [(CostDueSource::Registry, "ui-costs-registry"), (CostDueSource::Manual, "ui-costs-by-hand")];

#[derive(Clone, Copy, PartialEq)]
enum Line {
    Name,
    Vendor,
    Amount,
    Every,
    Notes,
}
const LINES: [Line; 5] = [Line::Name, Line::Vendor, Line::Amount, Line::Every, Line::Notes];

impl Line {
    fn of(self, form: &CostForm) -> &String {
        match self {
            Line::Name => &form.name,
            Line::Vendor => &form.vendor,
            Line::Amount => &form.amount,
            Line::Every => &form.every,
            Line::Notes => &form.notes,
        }
    }

    fn change(self, text: String) -> CostFormChange {
        match self {
            Line::Name => CostFormChange::Name { text },
            Line::Vendor => CostFormChange::Vendor { text },
            Line::Amount => CostFormChange::Amount { text },
            Line::Every => CostFormChange::Every { text },
            Line::Notes => CostFormChange::Notes { text },
        }
    }

    fn field(self) -> CostField {
        match self {
            Line::Name => CostField::Name,
            Line::Vendor => CostField::Vendor,
            Line::Amount => CostField::Amount,
            Line::Every => CostField::Every,
            Line::Notes => CostField::Notes,
        }
    }
}

pub(super) struct Dialog {
    store: Entity<Store>,
    costs: Arc<Costs>,
    shown: Rc<CostForm>,
    lines: [Entity<InputState>; 5],
    pub(super) domains: Entity<TextareaState>,
    pub(super) due: Entity<DateField>,
    dates: HashMap<String, (Entity<DateField>, Subscription)>,
    pub(super) menu_sample: Option<Rc<ui::MenuSample>>,
    life: ui::SheetLife,
}

pub(super) fn open(store: &Entity<Store>, start: CostFormStart, w: &mut Window, cx: &mut App) {
    let (costs, feature) = (store.read(cx).core().costs(), store.read(cx).features.costs.clone());
    costs.open_form(start);
    let waiting = if costs.form().is_some() {
        show(store, w, cx);
        None
    } else {
        let pulse = store.read(cx).pulse(ModelId::Costs).clone();
        let store = store.clone();
        Some(w.observe(&pulse, cx, move |_, w, cx| {
            if store.read(cx).core().costs().form().is_some() {
                store.read(cx).features.costs.clone().update(cx, |s, _| s.waiting = None);
                show(&store, w, cx);
            }
        }))
    };
    feature.update(cx, |s, _| s.waiting = waiting)
}

fn show(store: &Entity<Store>, w: &mut Window, cx: &mut App) -> Option<Entity<Dialog>> {
    let costs = store.read(cx).core().costs();
    let shown = costs.form()?;
    let store = store.clone();
    let view = cx.new(|cx| Dialog::new(store, costs, shown, w, cx));
    sheet::present(view.clone().into(), w, cx).then_some(view)
}

impl Dialog {
    fn new(store: Entity<Store>, costs: Arc<Costs>, shown: CostForm, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let optional = t("ui-costs-optional");
        let lines = LINES.map(|line| {
            let (label, hint) = match line {
                Line::Name => (t("ui-key-name"), String::new()),
                Line::Vendor => (t("costs-column-vendor"), shown.vendor_hint.clone().unwrap_or_else(|| optional.clone())),
                Line::Amount => (shown.amount_label.clone(), String::new()),
                Line::Every => (t("ui-costs-every"), String::new()),
                Line::Notes => (t("ui-editor-notes"), optional.clone()),
            };
            let input = ui::input_state(label, hint, false, w, cx);
            cx.subscribe(&input, move |s: &mut Self, input, event: &InputEvent, cx| match event {
                InputEvent::Change => s.edit(line.change(ui::input_value(&input, cx).to_string())),
                InputEvent::Blur => s.edit(CostFormChange::Left { field: line.field() }),
                _ => {}
            })
            .detach();
            input
        });
        let domains = ui::text_area_state(t("ui-cert-domains"), DOMAIN_ROWS, w, cx);
        cx.subscribe(&domains, |s: &mut Self, input, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                let text = ui::input_value(&input, cx).to_string();
                s.edit(CostFormChange::Domains { text })
            }
            InputEvent::Blur => s.edit(CostFormChange::Left { field: CostField::Domains }),
            _ => {}
        })
        .detach();
        let label = if shown.kind == CostFormKind::Renew {
            "ui-costs-new-due"
        } else {
            "ui-costs-due"
        };
        let due = DateField::new(store.clone(), t(label), false, w, cx);
        cx.subscribe(&due, |s: &mut Self, _, event: &DateEvent, _| match event {
            DateEvent::Change(text) => s.edit(CostFormChange::Due { text: text.clone() }),
            DateEvent::Left => s.edit(CostFormChange::Left { field: CostField::Due }),
        })
        .detach();
        let pulse = store.read(cx).pulse(ModelId::Costs).clone();
        cx.observe_in(&pulse, w, |s, _, w, cx| s.refresh(w, cx)).detach();
        cx.on_release(|s, _| {
            if !s.life.closing() {
                s.costs.close_form()
            }
        })
        .detach();
        let mut dialog = Self {
            store,
            costs,
            shown: shown.into(),
            lines,
            domains,
            due,
            dates: HashMap::new(),
            menu_sample: None,
            life: Default::default(),
        };
        dialog.fill(w, cx);
        dialog
    }

    fn fill(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown.clone();
        let editable = !shown.saving;
        for line in LINES {
            let (input, value) = (&self.lines[line as usize], line.of(&shown));
            if ui::input_value(input, cx) != *value && !input.focus_handle(cx).is_focused(w) {
                ui::fill_input(input, value.clone(), w, cx)
            }
            if input.read(cx).is_editable() != editable {
                input.update(cx, |input, cx| input.set_disabled(!editable, cx))
            }
        }
        if ui::input_value(&self.domains, cx) != shown.domains && !self.domains.focus_handle(cx).is_focused(w) {
            ui::fill_input(&self.domains, shown.domains.clone(), w, cx)
        }
        if self.domains.read(cx).is_editable() != editable {
            self.domains.update(cx, |input, cx| input.set_disabled(!editable, cx))
        }
        if let Some(due) = &shown.due {
            let problem = self.problem(CostField::Due);
            self.due.update(cx, |field, cx| field.sync(due, problem, editable, w, cx))
        }
        self.dates
            .retain(|name, _| shown.results.iter().any(|row| row.date.is_some() && row.name == *name));
        for row in &shown.results {
            let Some(date) = &row.date else { continue };
            if !self.dates.contains_key(&row.name) {
                let field = DateField::new(self.store.clone(), format!("{} · {}", row.name, t("ui-costs-due")), true, w, cx);
                let name = row.name.clone();
                let heard = cx.subscribe(&field, move |s: &mut Self, _, event: &DateEvent, _| match event {
                    DateEvent::Change(text) => {
                        let (name, text) = (name.clone(), text.clone());
                        s.edit(CostFormChange::ResultDate { name, text })
                    }
                    DateEvent::Left => s.edit(CostFormChange::Left { field: CostField::Due }),
                });
                self.dates.insert(row.name.clone(), (field, heard));
            }
            self.dates[&row.name].0.update(cx, |field, cx| field.sync(date, None, editable, w, cx))
        }
    }

    pub(super) fn refresh(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.life.closing() {
            return;
        }
        let Some(shown) = self.costs.form() else {
            self.life.close(cx);
            return;
        };
        if *self.shown != shown {
            if self.shown.amount_label != shown.amount_label {
                let label = Some(shown.amount_label.clone().into());
                let named = InputAccessibility::new(Some(Role::TextInput)).with_label(label);
                self.lines[Line::Amount as usize].update(cx, |input, _| input.set_accessibility(named))
            }
            self.shown = shown.into();
            cx.notify()
        }
        self.fill(w, cx)
    }

    fn edit(&self, change: CostFormChange) {
        self.costs.edit_form(change)
    }

    fn remove(&mut self, name: String, w: &mut Window, cx: &mut Context<Self>) {
        self.edit(CostFormChange::Remove { name });
        self.refresh(w, cx);
        ui::fill_input(&self.domains, self.shown.domains.clone(), w, cx)
    }

    fn frozen(&self) -> bool {
        self.shown.saving || self.life.closing()
    }

    fn reply(&mut self, save: &bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.frozen() {
            return;
        }
        if *save {
            self.costs.save_form();
            self.refresh(w, cx)
        } else if self.life.close(cx) {
            self.costs.close_form()
        }
    }

    fn problem(&self, field: CostField) -> Option<&str> {
        let problem = self.shown.problems.iter().find(|problem| problem.field == field)?;
        Some(&problem.text)
    }

    fn line(&self, line: Line, theme: &Theme) -> AnyElement {
        self.checked(ui::text_input(&self.lines[line as usize], theme), line)
    }

    fn checked(&self, input: ui::TextInput, line: Line) -> AnyElement {
        match self.problem(line.field()) {
            Some(problem) => input.error(problem.to_owned()).build().into_any_element(),
            None => input.build().into_any_element(),
        }
    }

    fn vendor(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let this = cx.weak_entity();
        let input = &self.lines[Line::Vendor as usize];
        let field = ui::suggest_input(input, t("ui-costs-vendors"), &self.shown.vendors, theme, cx, move |text, _, cx| {
            let text = text.to_owned();
            let _ = this.update(cx, |s, _| s.edit(CostFormChange::Vendor { text }));
        });
        labeled(t("costs-column-vendor"), theme).child(self.checked(field, Line::Vendor))
    }

    fn select<T: Copy + PartialEq + 'static>(
        &self,
        label: &str,
        options: &'static [(T, &'static str)],
        chosen: T,
        change: fn(T) -> CostFormChange,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let choices = options.iter().map(|(_, name)| ui::Choice::new(t(name)).disabled(self.frozen())).collect();
        let selected = options.iter().position(|(option, _)| *option == chosen).unwrap_or_default();
        ui::dropdown(
            t(label),
            choices,
            selected,
            theme,
            cx.listener(move |s, i: &usize, _, _| s.edit(change(options[*i].0))),
        )
        .into_any_element()
    }

    fn price(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let shown = &self.shown;
        let currency = ui::dropdown(
            t("ui-costs-price-currency"),
            shown
                .currencies
                .iter()
                .map(|choice| {
                    ui::Choice::new(choice.title.clone())
                        .brief(choice.code.clone().unwrap_or_default())
                        .disabled(self.frozen())
                })
                .collect(),
            shown.currencies.iter().position(|choice| choice.chosen).unwrap_or_default(),
            theme,
            cx.listener(|s, i: &usize, _, _| {
                if let Some(code) = s.shown.currencies[*i].code.clone() {
                    s.edit(CostFormChange::Currency { code })
                }
            }),
        );
        let cycle = self.select("ui-costs-cycle", &CYCLES, shown.cycle, |cycle| CostFormChange::Cycle { cycle }, theme, cx);
        let row = div()
            .flex()
            .gap(px(m.spacing[1]))
            .child(div().flex_1().min_w_0().child(self.line(Line::Amount, theme)))
            .child(div().flex_none().w(px(104. * m.scale)).child(currency))
            .child(div().flex_none().w(px(128. * m.scale)).child(cycle));
        labeled(shown.amount_label.clone(), theme)
            .flex_1()
            .child(row)
            .when(shown.cycle == CostCycle::Custom, |e| e.child(self.every(theme, cx)))
    }

    fn every(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let unit = self.select("ui-costs-unit", &UNITS, self.shown.unit, |unit| CostFormChange::Unit { unit }, theme, cx);
        let problem = self.problem(CostField::Every);
        div()
            .pt(px(m.spacing[0]))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[1]))
                    .child(t("ui-costs-every"))
                    .child(
                        div()
                            .flex_none()
                            .w(px(72. * m.scale))
                            .child(ui::text_input(&self.lines[Line::Every as usize], theme).invalid(problem.is_some()).build()),
                    )
                    .child(div().flex_none().w(px(104. * m.scale)).child(unit))
                    .children(self.shown.yearly.clone().map(|yearly| hint(yearly, theme).min_w_0())),
            )
            .children(problem.map(|text| ui::error_text_small("cost-every", text.to_owned(), theme)))
    }

    fn renewal(&self, on: bool, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let state = if self.frozen() { ui::ButtonState::Disabled } else { ui::ButtonState::Normal };
        let change = cx.listener(|s, on: &bool, _, _| s.edit(CostFormChange::AutoRenew { on: *on }));
        labeled(t("ui-costs-auto-renew"), theme).flex_none().min_w(px(112. * m.scale)).child(
            div()
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .h(px(m.h32))
                .child(ui::toggle(t("ui-costs-auto-renew"), on, state, theme).on_change(move |on, _, w, cx| change(&on, w, cx)))
                .child(t(if on { "ui-costs-on" } else { "ui-costs-off" })),
        )
    }

    fn date(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let label = if self.shown.kind == CostFormKind::Renew {
            "ui-costs-new-due"
        } else {
            "ui-costs-due"
        };
        let source = self.shown.source.map(|source| {
            ui::seg_control(
                "cost-source",
                SOURCES.map(|(_, name)| ui::Choice::new(t(name)).disabled(self.frozen())).into(),
                SOURCES.iter().position(|(option, _)| *option == source).unwrap_or_default(),
                ui::ControlSize::Regular,
                theme,
                cx.listener(|s, i: &usize, _, _| s.edit(CostFormChange::Source { source: SOURCES[*i].0 })),
            )
            .aria_label(t("ui-costs-source"))
        });
        let field = self.shown.due.clone().map(|due| match self.shown.source {
            Some(CostDueSource::Registry) => div().flex().items_center().h(px(m.h32)).font_features(ui::numeric()).child(due),
            Some(CostDueSource::Manual) => div().w(px(DATE * m.scale)).child(self.due.clone()),
            None => div().flex_1().min_w_0().child(self.due.clone()),
        });
        labeled(t(label), theme)
            .flex_1()
            .child(div().flex().items_start().gap(px(m.spacing[1])).children(source).children(field))
    }

    fn hosts(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let shown = &self.shown;
        let picked: Vec<_> = shown.hosts.iter().filter(|host| host.chosen).collect();
        let tags = picked.iter().map(|host| host.name.clone().into()).collect();
        let picked: Vec<_> = picked.iter().map(|host| host.connection.clone()).collect();
        let this = cx.weak_entity();
        let toggle = move |connection: String, on: bool, cx: &mut App| {
            let _ = this.update(cx, |s, _| s.edit(CostFormChange::Host { connection, on }));
        };
        let remove = toggle.clone();
        let trigger = ui::tag_trigger(
            t("ui-key-related").into(),
            t("ui-costs-pick-hosts").into(),
            tags,
            self.frozen(),
            theme,
            move |i, _, cx| remove(picked[*i].clone(), false, cx),
        );
        let form = shown.clone();
        let mut menu = ui::deferred_menu("cost-hosts-menu", trigger, 0, self.store.clone(), cx, move || {
            form.hosts
                .iter()
                .map(|host| {
                    let (toggle, connection, on) = (toggle.clone(), host.connection.clone(), !host.chosen);
                    ui::MenuItem::choice(host.name.clone(), host.chosen, move |_, cx| toggle(connection.clone(), on, cx)).stays()
                })
                .collect()
        });
        menu.sample = self.menu_sample.clone();
        labeled(t("ui-key-related"), theme)
            .child(menu)
            .child(hint(t("ui-costs-pick-hosts-hint"), theme))
    }

    fn results(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let row = |(i, row): (usize, &CostResult)| {
            let name = row.name.clone();
            let remove = row.removable.then(|| {
                let title = rokan_app::i18n::label_args("ui-remove-named".into(), [("name".into(), name.clone())].into());
                ui::icon_button(title, Glyph::X, ui::IconButtonSize::Inline)
                    .id(("cost-result-remove", i))
                    .frame(m.h24, m.radius)
                    .look(ui::IconLook::Tool)
                    .disabled(self.frozen())
                    .on_click(cx.listener(move |s, _, w, cx| s.remove(name.clone(), w, cx)))
                    .build(theme)
            });
            let date = row.date.is_some().then(|| self.dates.get(&row.name)).flatten();
            div()
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .min_h(px(m.h32))
                .pl(px(m.spacing[2]))
                .pr(px(m.spacing[1]))
                .when(i > 0, |e| e.border_t(px(m.separator)).border_color(theme.color(Hairline)))
                .child(ui::clipped(("cost-result", i), row.name.clone(), theme).flex_none().w(px(168. * m.scale)))
                .child(
                    ui::clipped(("cost-result-text", i), row.text.text.clone(), theme)
                        .flex_1()
                        .min_w_0()
                        .text_color(theme.color(tone(row.text.tone))),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_end()
                        .min_w(px(DATE * m.scale))
                        .gap(px(m.spacing[0]))
                        .children(row.due.clone().map(|due| div().font_features(ui::numeric()).child(due)))
                        .children(date.map(|(field, _)| div().w(px(DATE * m.scale)).child(field.clone())))
                        .when(row.busy, |e| e.child(ui::spinner(theme)))
                        .children(remove),
                )
        };
        labeled(t("ui-costs-results"), theme).child(
            div()
                .rounded(px(m.radius))
                .border(px(m.separator))
                .border_color(theme.color(Hairline))
                .bg(theme.color(Panel))
                .children(self.shown.results.iter().enumerate().map(row)),
        )
    }

    fn fields(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let shown = &self.shown;
        let pair = || div().flex().gap(px(m.spacing[2]));
        let renewal = shown.auto_renew.map(|on| self.renewal(on, theme, cx));
        let note = shown.due_note.clone().map(|note| hint(note, theme));
        let name = || labeled(t("ui-key-name"), theme).flex_1().child(self.line(Line::Name, theme));
        let notes = || labeled(t("ui-editor-notes"), theme).child(self.line(Line::Notes, theme));
        let fields = div().flex().flex_col().gap(px(m.spacing[3])).text_size(px(m.body));
        let dated = shown.due.is_some() || shown.source.is_some();
        match shown.kind {
            CostFormKind::Host => fields
                .child(self.hosts(theme, cx))
                .child(pair().child(name()).child(self.vendor(theme, cx).flex_1()))
                .child(self.price(theme, cx))
                .when(dated || renewal.is_some(), |e| {
                    e.child(pair().when(dated, |e| e.child(self.date(theme, cx))).children(renewal))
                })
                .child(notes()),
            CostFormKind::Domains => {
                let problem = self.problem(CostField::Domains);
                let area = labeled(t("ui-cert-domains"), theme)
                    .child(ui::text_area(&self.domains, DOMAIN_ROWS, true, problem.is_some(), theme))
                    .children(problem.map(|text| ui::error_text_small("cost-domains", text.to_owned(), theme)))
                    .child(hint(t("ui-costs-domains-hint"), theme));
                fields
                    .child(area)
                    .when(!shown.results.is_empty(), |e| e.child(self.results(theme, cx)))
                    .child(pair().child(self.price(theme, cx)).children(renewal))
                    .child(self.vendor(theme, cx).child(hint(t("ui-costs-domains-note"), theme)))
            }
            CostFormKind::Domain => fields
                .when(dated, |e| e.child(self.date(theme, cx).children(note)))
                .child(pair().child(self.price(theme, cx)).children(renewal))
                .child(self.vendor(theme, cx))
                .child(notes()),
            CostFormKind::Renew => {
                let amount = labeled(shown.amount_label.clone(), theme).child(self.line(Line::Amount, theme));
                let row = pair()
                    .when(dated, |e| e.child(self.date(theme, cx)))
                    .child(amount.flex_none().w(px(176. * m.scale)));
                fields.child(div().flex().flex_col().gap(px(m.spacing[0])).child(row).children(note))
            }
        }
    }
}

fn labeled(label: impl Into<SharedString>, theme: &Theme) -> Div {
    let m = &theme.metrics;
    div().flex().flex_col().min_w_0().gap(px(m.spacing[0])).child(
        div()
            .text_size(px(m.caption))
            .line_height(px(m.spacing[3]))
            .text_color(theme.color(TextSecondary))
            .child(label.into()),
    )
}

fn hint(text: String, theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .whitespace_normal()
        .text_size(px(m.caption))
        .line_height(px(m.spacing[3]))
        .text_color(theme.color(TextTertiary))
        .child(text)
}

impl Render for Dialog {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let shown = &self.shown;
        let frozen = self.frozen();
        let actions = ui::actions_row(theme)
            .children(shown.lookup_note.clone().map(|note| hint(note, theme).flex_1().min_w_0().pr(px(m.spacing[4]))))
            .child(
                ui::button(t("ui-cancel"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                    .id("cost-cancel")
                    .disabled(frozen)
                    .on_click(cx.listener(|s, _, w, cx| s.reply(&false, w, cx)))
                    .build(theme),
            )
            .child(
                ui::button(shown.save.clone(), ui::ButtonKind::Primary, ui::ControlSize::Regular)
                    .id("cost-save")
                    .disabled(frozen || !shown.can_save)
                    .on_click(cx.listener(|s, _, w, cx| s.reply(&true, w, cx)))
                    .build(theme),
            );
        let room = ui::dialog_room(w, theme).height - px(m.editor_footer_height + m.h56 + m.h44);
        let area = div()
            .debug_selector(|| "cost-fields".into())
            .min_h_0()
            .mx(px(-m.spacing[0]))
            .px(px(m.spacing[0]));
        let refused = shown.error.clone().map(|error| {
            let error = ui::error_text_small("cost-refused", error, theme);
            error.debug_selector(|| "cost-refused".into()).flex_none()
        });
        let fields = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[3]))
            .max_h(room)
            .child(ui::scroll("cost-fields", area, ui::ScrollAxis::Vertical).child(self.fields(theme, cx)))
            .children(refused);
        let width = match shown.kind {
            CostFormKind::Domains => DOMAINS_WIDTH,
            CostFormKind::Renew => ui::FORM_COMPACT,
            CostFormKind::Host | CostFormKind::Domain => ui::FORM_SMALL,
        };
        ui::form_dialog(shown.title.clone(), None, fields, actions, theme, cx.listener(Self::reply))
            .dimmed()
            .life(self.life)
            .width(width * m.scale)
    }
}
