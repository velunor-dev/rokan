//! Mirrors CronSheets.swift. Preview replies belong
//! to both the editor ticket and the expression that was submitted.
use super::*;
use CronFrequency::*;
use base::input::{InputEvent, InputState};

const PREVIEW: &str = "cron-preview";
const FREQUENCIES: [(CronFrequency, &str); 8] = [
    (Minutes, "ui-manage-minutes"),
    (Hours, "ui-manage-hours"),
    (Daily, "ui-manage-daily"),
    (Weekly, "ui-manage-weekly"),
    (Monthly, "ui-manage-monthly"),
    (Yearly, "ui-manage-yearly"),
    (Reboot, "manage-reboot"),
    (Custom, "ui-manage-custom-frequency"),
];

pub(super) struct Draft {
    ticket: u64,
    pub(super) schedule: CronSchedule,
    custom: Entity<InputState>,
    pub(super) command: Entity<InputState>,
    comment: Entity<InputState>,
    user: Option<Entity<InputState>>,
    check: CronDraftCheck,
    pub(super) valid: bool,
    runs: Vec<u64>,
    error: Option<String>,
}
impl Draft {
    fn new(editor: &CronEditor, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Self {
        let entry = editor.entry.as_ref();
        let schedule = entry.map(|e| e.schedule.clone()).unwrap_or_else(|| parse_cron("0 0 * * *".into()));
        let ticket = editor.ticket;
        let mut field = |key: &str, value: &str, custom: bool| {
            let input = ui::input_state(t(key), t(key), false, w, cx);
            ui::fill_input(&input, value.to_owned(), w, cx);
            store.update(cx, |_, cx| {
                cx.subscribe(&input, move |m, i, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change)
                        && let Some(d) = &mut m.cron.draft
                        && d.ticket == ticket
                    {
                        if !custom {
                            d.check = d.check(cx)
                        } else if d.schedule.frequency == Custom {
                            let text = ui::input_value(&i, cx);
                            if d.schedule.original != text.as_ref() {
                                d.schedule.original = text.to_string();
                                preview(m, cx)
                            }
                        }
                        cx.notify()
                    }
                })
                .detach()
            });
            input
        };
        let command = entry.map_or("", |e| e.command.as_str());
        let comment = entry.map_or("", |e| e.comment.as_str());
        let user = matches!(editor.table.source, CronSource::File(_)).then(|| entry.and_then(|e| e.user.as_deref()).unwrap_or_default());
        Self {
            check: check_cron_draft(command, comment, user),
            ticket,
            custom: field("ui-manage-expression", &schedule.original, true),
            schedule,
            command: field("ui-manage-command", command, false),
            comment: field("ui-manage-comment", comment, false),
            user: user.map(|v| field("ui-manage-user", v, false)),
            valid: false,
            runs: vec![],
            error: None,
        }
    }
    pub(super) fn expression(&self) -> String {
        cron_expression(self.schedule.clone())
    }
    fn check(&self, cx: &App) -> CronDraftCheck {
        check_cron_draft(
            &ui::input_value(&self.command, cx),
            &ui::input_value(&self.comment, cx),
            self.user.as_ref().map(|i| ui::input_value(i, cx)).as_deref(),
        )
    }
    pub(super) fn can_save(&self) -> bool {
        let c = self.check;
        self.valid && !c.newline && !c.invalid_user && !c.blank
    }
}
pub(super) fn preview(m: &mut ManageStore, cx: &mut Context<ManageStore>) {
    update_preview(m, cx);
    cx.notify()
}
fn update_preview(m: &mut ManageStore, cx: &mut Context<ManageStore>) {
    m.cancel(PREVIEW);
    let Some(d) = &mut m.cron.draft else { return };
    let value = d.expression();
    d.error = None;
    d.valid = false;
    d.runs.clear();
    if value.is_empty() {
        if d.schedule.frequency == Weekly {
            d.error = Some(t("ui-manage-expression-error"))
        }
        return;
    }
    if let Some(e) = m.cron.pane.editor.as_ref().and_then(|e| e.entry.as_ref())
        && e.expression == value
        && e.state == ScheduleState::Enabled
    {
        d.runs = e.next_runs.clone();
        d.valid = true;
        return;
    }
    let ticket = d.ticket;
    m.debounce(
        PREVIEW,
        Duration::from_millis(300),
        move |m, cx| {
            let model = m.model.clone();
            let generation = m.generation;
            cx.spawn(async move |weak, cx| {
                let result = model.preview_cron(ticket, value.clone()).await;
                let _ = weak.update(cx, |m, cx| {
                    if !m.visible || m.generation != generation {
                        return;
                    }
                    if let Some(d) = &mut m.cron.draft
                        && d.ticket == ticket
                        && d.expression() == value
                    {
                        match result {
                            Ok(times) => {
                                d.runs = times;
                                d.valid = true
                            }
                            Err(e) => d.error = Some(e.to_string()),
                        }
                        cx.notify()
                    }
                });
            })
            .detach()
        },
        cx,
    )
}
pub(super) fn frequency(m: &mut ManageStore, f: CronFrequency, w: &mut Window, cx: &mut Context<ManageStore>) {
    let Some(d) = &mut m.cron.draft else { return };
    if d.schedule.frequency == f {
        return;
    }
    d.schedule = switch_frequency(d.schedule.clone(), f);
    if f == Custom {
        ui::fill_input(&d.custom, d.schedule.original.clone(), w, cx);
        d.custom.update(cx, |i, cx| i.focus(w, cx))
    }
    preview(m, cx)
}

#[derive(Clone)]
pub(super) enum Question {
    Delete(CronSource, CronEntry),
    Restore(u64, CronBackup),
}
pub(super) fn ask(m: &mut ManageStore, q: Question, cx: &mut Context<ManageStore>) {
    m.cron.question = Some(q);
    cx.notify()
}
fn saving(m: &ManageStore) -> bool {
    let pane = &m.cron.pane;
    let source = pane.history.as_ref().map(|h| &h.source).or(pane.editor.as_ref().map(|e| &e.table.source));
    source.is_some_and(|source| m.refused(ManageAction::Cron { source: source.clone() }))
}
pub(super) fn wanted(m: &ManageStore, keys: &mut Vec<SheetKey>) {
    if let Some(editor) = &m.cron.pane.editor {
        keys.push(SheetKey::CronEditor(editor.ticket))
    }
    if let Some(h) = &m.cron.pane.history {
        keys.push(SheetKey::CronHistory(h.ticket))
    }
    if m.cron.question.is_some() {
        keys.push(SheetKey::CronConfirm)
    }
}
pub(super) fn build(key: &SheetKey, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    if !matches!(key, SheetKey::CronEditor(_) | SheetKey::CronHistory(_) | SheetKey::CronConfirm) {
        return None;
    }
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    if let SheetKey::CronEditor(ticket) = key
        && store.read(cx).cron.draft.is_none()
    {
        let editor = store.read(cx).cron.pane.editor.clone().filter(|e| e.ticket == *ticket)?;
        let draft = Draft::new(&editor, store, w, cx);
        store.update(cx, |m, cx| {
            m.cron.draft = Some(draft);
            update_preview(m, cx)
        })
    }
    Some(
        cx.new(|cx| {
            if matches!(key, SheetKey::CronEditor(_)) {
                sync_inputs(store, cx);
                cx.observe(store, |_, store, cx| sync_inputs(&store, cx)).detach();
            }
            Sheet(root, key.clone())
        })
        .into(),
    )
}
fn sync_inputs(store: &Entity<ManageStore>, cx: &mut Context<Sheet>) {
    let m = store.read(cx);
    let Some(d) = &m.cron.draft else { return };
    let disabled = saving(m);
    if d.command.read(cx).is_editable() != disabled {
        return;
    }
    for input in [Some(d.command.clone()), Some(d.comment.clone()), Some(d.custom.clone()), d.user.clone()]
        .into_iter()
        .flatten()
    {
        input.update(cx, |i, cx| i.set_disabled(disabled, cx))
    }
    cx.notify()
}
pub(super) struct Sheet(Entity<Store>, SheetKey);
impl Render for Sheet {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.0.read(cx).features.manage.clone();
        let key = self.1.clone();
        let (life, exit, send) = sheets::life(w, cx, move |yes, _, cx| {
            owner.update(cx, |m, cx| {
                if let SheetKey::CronEditor(ticket) | SheetKey::CronHistory(ticket) = key {
                    return reply(m, ticket, false, cx);
                }
                let Some(q) = m.cron.question.take() else { return };
                cx.notify();
                if yes {
                    match q {
                        Question::Delete(src, e) => {
                            let line = e.line;
                            cron::edit(m, src, Some(e), Some(CronEdit::Delete { line }), cx)
                        }
                        Question::Restore(ticket, backup) => m.started(m.model.rollback_cron(ticket, backup), cx),
                    }
                }
            })
        });
        let r = self.0.read(cx);
        let store = &r.features.manage;
        let m = store.read(cx);
        let theme = r.theme();
        match self.1 {
            SheetKey::CronEditor(ticket)
                if let (Some(e), Some(d)) = (&m.cron.pane.editor, &m.cron.draft)
                    && ticket == d.ticket =>
            {
                editor(store, e, d, theme, cx, life, move |cx| send(false, cx)).on_exit(exit).into_any_element()
            }
            SheetKey::CronHistory(ticket)
                if let Some(h) = &m.cron.pane.history
                    && h.ticket == ticket =>
            {
                history(store, h, theme, cx, life, move |cx| send(false, cx)).on_exit(exit).into_any_element()
            }
            SheetKey::CronConfirm if let Some(q) = &m.cron.question => confirm(q, theme, life, send).on_exit(exit).into_any_element(),
            _ => div().into_any_element(),
        }
    }
}
fn confirm(q: &Question, theme: &Theme, life: ui::SheetLife, send: impl Fn(bool, &mut App) + 'static) -> ui::Modal {
    let dialog = match q {
        Question::Delete(_, e) => ui::confirm_dialog(t("ui-manage-delete-title"), e.command.clone(), t("ui-delete"), true),
        Question::Restore(_, b) => ui::confirm_dialog(
            tf("ui-manage-rollback-title", &[("time", Arg::Str(manage_time(b.time, false)))]),
            t("ui-manage-backup-note"),
            t("ui-manage-restore"),
            true,
        ),
    };
    dialog.life(life).build(theme, move |yes, _, cx| send(*yes, cx))
}
fn reply(m: &mut ManageStore, ticket: u64, yes: bool, cx: &mut Context<ManageStore>) {
    if saving(m) {
        return;
    }
    if let Some(d) = &m.cron.draft
        && d.ticket == ticket
    {
        if yes {
            if !d.can_save() {
                return;
            }
            let change = CronEdit::Upsert {
                line: m.cron.pane.editor.as_ref().and_then(|v| v.entry.as_ref()).map(|e| e.line),
                expression: d.expression(),
                command: ui::input_value(&d.command, cx).to_string(),
                comment: ui::input_value(&d.comment, cx).to_string(),
                user: d.user.as_ref().map(|f| ui::input_value(f, cx).to_string()),
            };
            return m.started(m.model.save_cron(ticket, change), cx);
        }
        m.cancel(PREVIEW);
        m.model.close_editor(ticket)
    } else {
        m.model.close_history(ticket)
    }
    m.sync(m.model.state(), cx)
}

fn schedule(store: &Entity<ManageStore>, d: &Draft, theme: &Theme, busy: bool) -> Div {
    let s = &d.schedule;
    let owner = store.clone();
    let dim = &theme.metrics;
    let picker = ui::dropdown(
        t("ui-manage-frequency"),
        FREQUENCIES.iter().map(|(_, k)| ui::Choice::new(t(k)).disabled(busy)).collect(),
        FREQUENCIES.iter().position(|(f, _)| *f == s.frequency).unwrap(),
        theme,
        move |i, w, cx| owner.update(cx, |m, cx| frequency(m, FREQUENCIES[*i].0, w, cx)),
    );
    let number = |key: &str, value: u8, min: u8, max: u8, padded: bool, set: fn(&mut CronSchedule, u8)| {
        let choices = (min..=max)
            .map(|n| ui::Choice::new(if padded { format!("{n:02}") } else { n.to_string() }).disabled(busy))
            .collect();
        let owner = store.clone();
        ui::dropdown(t(key), choices, (value - min) as usize, theme, move |index, _, cx| {
            owner.update(cx, |m, cx| {
                if let Some(d) = &mut m.cron.draft {
                    set(&mut d.schedule, min + *index as u8);
                    preview(m, cx)
                }
            })
        })
    };
    let mut bar = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(dim.spacing[2]))
        .child(t("ui-manage-frequency"))
        .child(picker);
    match s.frequency {
        Minutes | Hours => {
            let hours = s.frequency == Hours;
            let unit = if hours { "ui-manage-unit-hours" } else { "ui-manage-unit-minutes" };
            bar = bar
                .child(t("ui-manage-every"))
                .child(number(unit, s.every, 1, if hours { 23 } else { 59 }, false, |s, n| s.every = n))
                .child(t(unit));
            if hours {
                bar = bar
                    .child(t("ui-manage-minute"))
                    .child(number("ui-manage-minute", s.minute, 0, 59, false, |s, n| s.minute = n))
            }
        }
        Daily | Weekly | Monthly => {
            if s.frequency == Monthly {
                bar = bar
                    .child(t("ui-manage-day"))
                    .child(number("ui-manage-day", s.day, 1, 31, false, |s, n| s.day = n))
            }
            bar = bar
                .child(number("ui-manage-time", s.hour, 0, 23, true, |s, n| s.hour = n))
                .child(":")
                .child(number("ui-manage-minute", s.minute, 0, 59, true, |s, n| s.minute = n))
        }
        _ => {}
    }
    let mut fields = div().flex().flex_col().gap(px(dim.spacing[1])).child(bar);
    if s.frequency == Weekly {
        let days = ["manage-sun", "manage-mon", "manage-tue", "manage-wed", "manage-thu", "manage-fri", "manage-sat"];
        fields = fields.child(
            div()
                .flex()
                .items_center()
                .gap(px(dim.spacing[1]))
                .child(t("ui-manage-weekdays"))
                .children([1, 2, 3, 4, 5, 6, 0].map(|day| {
                    let owner = store.clone();
                    ui::button(t(days[day as usize]), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                        .id(days[day as usize])
                        .disabled(busy)
                        .on(s.weekdays.contains(&day))
                        .on_click(move |_, _, cx| {
                            owner.update(cx, |m, cx| {
                                if let Some(d) = &mut m.cron.draft {
                                    let days = &mut d.schedule.weekdays;
                                    if days.contains(&day) {
                                        days.retain(|d| *d != day);
                                    } else {
                                        days.push(day);
                                        days.sort_unstable();
                                    }
                                    preview(m, cx)
                                }
                            })
                        })
                        .build(theme)
                })),
        )
    }
    if s.frequency == Custom {
        fields = fields
            .child(ui::text_input(&d.custom, theme).mono(true).label(t("ui-manage-expression")).build())
            .child(t("ui-manage-expression-hint"))
    }
    fields.when_some(d.error.as_ref(), |f, err| f.child(ui::alert_text("cron-error", err.clone(), theme)))
}
fn editor(
    store: &Entity<ManageStore>,
    e: &CronEditor,
    d: &Draft,
    theme: &Theme,
    cx: &App,
    life: ui::SheetLife,
    close: impl Fn(&mut App) + Clone + 'static,
) -> ui::Modal {
    let exiting = life.closing();
    let m = store.read(cx);
    let dim = &theme.metrics;
    let title = t(if e.entry.is_none() { "ui-manage-new" } else { "ui-manage-edit" });
    let fields = div()
        .max_h(px(dim.h44 * 11.))
        .flex()
        .flex_col()
        .gap(px(dim.spacing[3]))
        .p(px(dim.spacing[1]))
        .text_size(px(dim.caption))
        .text_color(theme.color(TextSecondary))
        .child(ui::key_value_line(
            "cron-source",
            t("ui-manage-source"),
            cron_source_description(&e.table.source, &m.cron.account),
            false,
            theme,
        ))
        .when_some(d.user.as_ref(), |f, user| {
            f.child(ui::text_input(user, theme).label(t("ui-manage-user")).build())
        })
        .child(schedule(store, d, theme, saving(m) || exiting))
        .child(cron::runs(&d.runs, m.now(), theme).p(px(dim.spacing[2])).bg(theme.color(Field)))
        .child({
            let mut input = ui::text_input(&d.command, theme).label(t("ui-manage-command")).mono(true);
            if d.check.newline {
                input = input.error(t("manage-field-newline"))
            }
            input.build()
        })
        .child(ui::text_input(&d.comment, theme).label(t("ui-manage-comment")).build())
        .child(t("ui-manage-comment-hint"))
        .children(common::ManageErrorBar::view(store, theme, cx));
    let ticket = e.ticket;
    let owner = store.clone();
    let answer = move |yes, cx: &mut App| {
        if exiting {
            return;
        }
        if yes {
            owner.update(cx, |m, cx| reply(m, ticket, true, cx))
        } else if !saving(owner.read(cx)) {
            close(cx)
        }
    };
    let mut actions = ui::actions_row(theme).child(
        div()
            .flex_1()
            .text_size(px(dim.caption))
            .text_color(theme.color(TextTertiary))
            .child(t("ui-manage-save-note")),
    );
    for yes in [false, true] {
        let send = answer.clone();
        actions = actions.child(
            ui::button(
                t(if yes { "ui-save" } else { "ui-cancel" }),
                if yes { ui::ButtonKind::Primary } else { ui::ButtonKind::Secondary },
                ui::ControlSize::Regular,
            )
            .id(if yes { "cron-save" } else { "cron-cancel" })
            .disabled(exiting || saving(m) || yes && !d.can_save())
            .on_click(move |_, _, cx| send(yes, cx))
            .build(theme),
        )
    }
    ui::form_dialog(
        title,
        None,
        ui::scroll("cron-fields", fields, ui::ScrollAxis::Vertical),
        actions,
        theme,
        move |yes, _, cx| answer(*yes, cx),
    )
    .width(ui::FORM_MEDIUM * dim.scale)
    .life(life)
}
fn history(
    store: &Entity<ManageStore>,
    h: &CronHistory,
    theme: &Theme,
    cx: &App,
    life: ui::SheetLife,
    close: impl Fn(&mut App) + Clone + 'static,
) -> ui::Modal {
    let dim = &theme.metrics;
    let busy = life.closing() || saving(store.read(cx));
    let title = format!("{} · {}", t("ui-manage-backups"), cron_source_title(h.source.clone()));
    let ticket = h.ticket;
    let fields = ui::scroll("cron-backups", div().max_h(px(dim.h44 * 11.)), ui::ScrollAxis::Vertical)
        .child(
            ui::panel_header(theme)
                .child(t("ui-manage-backup-time"))
                .child(div().flex_1())
                .child(t("ui-manage-changes"))
                .child(div().flex_1()),
        )
        .when(h.items.is_empty(), |d| d.child(t("ui-manage-no-backups")))
        .children(h.items.iter().enumerate().map(|(i, b)| {
            let owner = store.clone();
            let q = Question::Restore(ticket, b.clone());
            let restore = move |_: &mut Window, cx: &mut App| owner.update(cx, |m, cx| ask(m, q.clone(), cx));
            let mut item = ui::MenuItem::new(t("manage-rollback"), Glyph::ClockCounterClockwise, restore.clone());
            item.id = Some("history-restore".into());
            let time = manage_time(b.time, false);
            let line = ui::control(("cron-backup", i), time.clone(), theme)
                .disabled(busy)
                .flex_1()
                .h(px(dim.h32))
                .font_family(theme.terminal_family.clone())
                .child(time)
                .child(div().flex_1())
                .child(div().text_color(theme.color(StatusOk)).child(format!("+{}", b.added)))
                .child(div().text_color(theme.color(TextAlert)).child(format!("-{}", b.removed)))
                .child(div().flex_1());
            div()
                .flex()
                .items_center()
                .child(ui::menu(vec![item]).context(("backup-menu", i), line, theme))
                .child(
                    ui::button(t("manage-rollback"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                        .id(("restore", i))
                        .disabled(busy)
                        .on_click(move |_, w, cx| restore(w, cx))
                        .build(theme),
                )
        }))
        .children(common::ManageErrorBar::view(store, theme, cx));

    let click = close.clone();
    let actions = ui::actions_row(theme)
        .child(
            div()
                .flex_1()
                .text_size(px(dim.caption))
                .text_color(theme.color(TextTertiary))
                .child(t("ui-manage-backup-note")),
        )
        .child(
            ui::button(t("ui-close"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                .disabled(busy)
                .on_click(move |_, _, cx| click(cx))
                .build(theme),
        );
    ui::form_dialog(title, None, fields, actions, theme, move |_, _, cx| {
        if !busy {
            close(cx)
        }
    })
    .width(ui::FORM_LARGE * dim.scale)
    .life(life)
}
