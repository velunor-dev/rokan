//! Local wall-clock fields for management filters. Reject nonexistent times during a DST gap.
//! `DateField` is a date alone, typed or picked from a calendar. It checks nothing: its owner gets the text of every
//! change and `Left` once the field is done with, and hands text, error and editability back through `sync`, which leaves
//! the text alone while it is typed in. An open calendar is part of the field, so going to it is no `Left`.
//! The calendar is a popover: it stays inside the window from a scrolling dialog, and Esc in it reaches no dialog. The
//! months come from the core, the first one when the calendar opens, and so does the day a typed text means. The day the
//! keys are on holds the focus, and a step out of the shown month looks its date up in the month next to it.
use super::*;
use base::{
    Calendar, CalendarEvent, CalendarState, Matcher,
    input::{InputEvent, InputState},
};
use gpui_kit::{Anchor, EventEmitter, FocusHandle, Focusable as _, KeyDownEvent};
use jiff::{Timestamp, civil::Time, tz::TimeZone};
use rokan_app::{
    calendar::{CalendarDay, CalendarMonth, CalendarPlace, calendar_month, calendar_place},
    i18n::t,
    zone,
};

pub enum DateEvent {
    Change(String),
    Left,
}

pub struct DateField {
    root: Entity<crate::bridge::Store>,
    input: Entity<InputState>,
    error: Option<SharedString>,
    compact: bool,
    open: bool,
    calendar: FocusHandle,
    day: FocusHandle,
    chosen: Option<String>,
    place: (i16, i8),
    month: CalendarMonth,
    at: usize,
}
impl EventEmitter<DateEvent> for DateField {}
impl DateField {
    pub fn new(root: Entity<crate::bridge::Store>, label: impl Into<SharedString>, compact: bool, w: &mut Window, cx: &mut App) -> Entity<Self> {
        let input = input_state(label, t("ui-date-placeholder"), false, w, cx);
        cx.new(|cx| {
            cx.subscribe(&input, |s: &mut Self, input, e: &InputEvent, cx| match e {
                InputEvent::Change => cx.emit(DateEvent::Change(input_value(&input, cx).into())),
                InputEvent::Blur if !s.open => cx.emit(DateEvent::Left),
                _ => {}
            })
            .detach();
            let calendar = cx.focus_handle();
            cx.on_focus_out(&calendar, w, |s: &mut Self, _, w, cx| {
                if s.open {
                    s.closed(w, cx)
                }
            })
            .detach();
            Self {
                root,
                input,
                error: None,
                compact,
                open: false,
                calendar,
                day: cx.focus_handle(),
                chosen: None,
                place: Default::default(),
                month: CalendarMonth {
                    title: String::new(),
                    weekdays: vec![],
                    days: vec![],
                },
                at: 0,
            }
        })
    }

    pub fn sync(&mut self, value: &str, error: Option<&str>, editable: bool, w: &mut Window, cx: &mut Context<Self>) {
        if input_value(&self.input, cx) != *value && !self.input.focus_handle(cx).is_focused(w) {
            fill_input(&self.input, value.to_owned(), w, cx)
        }
        if self.input.read(cx).is_editable() != editable {
            self.input.update(cx, |input, cx| input.set_disabled(!editable, cx));
            self.open &= editable
        }
        if self.error.as_deref() != error {
            self.error = error.map(|error| error.to_owned().into());
            cx.notify()
        }
    }

    pub(crate) fn open(&mut self, cx: &mut Context<Self>) {
        let value = input_value(&self.input, cx);
        let CalendarPlace { year, month, date } = calendar_place(value.to_string());
        self.show(year, month, |day| day.date == date);
        self.chosen = (!value.is_empty()).then_some(date);
        self.open = true;
        cx.notify()
    }

    fn closed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        if !self.input.focus_handle(cx).is_focused(w) {
            cx.emit(DateEvent::Left)
        }
        cx.notify()
    }

    fn pick(&mut self, date: String, w: &mut Window, cx: &mut Context<Self>) {
        fill_input(&self.input, date.clone(), w, cx);
        self.open = false;
        self.chosen = Some(date.clone());
        self.input.focus_handle(cx).focus(w, cx);
        cx.emit(DateEvent::Change(date));
        cx.notify()
    }

    fn show(&mut self, year: i16, month: i8, at: impl Fn(&CalendarDay) -> bool) {
        self.place = match month {
            0 => (year - 1, 12),
            13 => (year + 1, 1),
            _ => (year, month),
        };
        self.month = calendar_month(year, month);
        let days = &self.month.days;
        self.at = days
            .iter()
            .position(|day| day.inside && at(day))
            .or_else(|| days.iter().rposition(|day| day.inside))
            .unwrap_or_default()
    }

    fn turn(&mut self, months: i8, cx: &mut Context<Self>) {
        let day = self.month.days[self.at].text.clone();
        self.show(self.place.0, self.place.1 + months, |other| other.text == day);
        cx.notify()
    }

    fn step(&mut self, days: isize, cx: &mut Context<Self>) {
        let (year, month) = (self.place.0, self.place.1 + days.signum() as i8);
        let date = match self.at.checked_add_signed(days).and_then(|at| self.month.days.get(at)) {
            Some(day) if day.inside => {
                self.at = self.at.saturating_add_signed(days);
                return cx.notify();
            }
            Some(day) => day.date.clone(),
            None => {
                let here = &self.month.days[self.at].date;
                let next = calendar_month(year, month).days;
                let at = next.iter().position(|day| day.date == *here).and_then(|at| at.checked_add_signed(days));
                let Some(day) = at.and_then(|at| next.get(at)) else { return };
                day.date.clone()
            }
        };
        self.show(year, month, |day| day.date == date);
        cx.notify()
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match (list_nav::heading(e), e.keystroke.key.as_str()) {
            (Some((axis, on)), _) => {
                let days = if axis == gpui_kit::Axis::Vertical { 7 } else { 1 };
                self.step(if on { days } else { -days }, cx)
            }
            (None, "pageup") => self.turn(-1, cx),
            (None, "pagedown") => self.turn(1, cx),
            _ => return,
        }
        cx.stop_propagation()
    }

    fn month(&self, t: &Theme, cx: &Context<Self>) -> gpui_kit::Div {
        let m = &t.metrics;
        let turn = |id: &'static str, glyph, months| {
            icon_button(rokan_app::i18n::t(id), glyph, IconButtonSize::Inline)
                .id(id)
                .on_click(cx.listener(move |s, _, _, cx| s.turn(months, cx)))
                .build(t)
        };
        let cell = || div().flex().flex_none().items_center().justify_center().size(px(m.h32));
        let day = |(i, day): (usize, &CalendarDay)| {
            let (chosen, date) = (self.chosen.as_ref() == Some(&day.date), day.date.clone());
            control(("day", i), day.date.clone(), t)
                .aria_selected(chosen)
                .map(|e| if i == self.at { e.track_focus(&self.day) } else { e.focusable(false) })
                .justify_center()
                .size(px(m.h32))
                .rounded(px(m.radius))
                .text_color(t.color(if chosen {
                    TextSelected
                } else if day.inside {
                    Text
                } else {
                    TextTertiary
                }))
                .when(chosen, |e| e.bg(t.color(SelectionSegment)))
                .when(!chosen, |e| hover_fill(e, t.color(HoverRow), None, t))
                .when(day.today, |e| {
                    e.font_weight(SEMIBOLD).border(px(m.separator)).border_color(t.color(TextTertiary))
                })
                .child(day.text.clone())
                .on_click(cx.listener(move |s, _, w, cx| s.pick(date.clone(), w, cx)))
        };
        floating(t)
            .debug_selector(|| "date-calendar".into())
            .p(px(m.spacing[1]))
            .text_size(px(m.body))
            .font_features(numeric())
            .track_focus(&self.calendar)
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(m.h32))
                    .child(turn("ui-date-previous-month", Glyph::ArrowLeft, -1))
                    .child(
                        div()
                            .flex_1()
                            .text_center()
                            .font_weight(SEMIBOLD)
                            .text_color(t.color(TextEmphasis))
                            .child(self.month.title.clone()),
                    )
                    .child(turn("ui-date-next-month", Glyph::ArrowRight, 1)),
            )
            .child(
                div()
                    .flex()
                    .text_size(px(m.caption))
                    .text_color(t.color(TextTertiary))
                    .children(self.month.weekdays.iter().map(|name| cell().child(name.clone()))),
            )
            .children(
                self.month
                    .days
                    .chunks(7)
                    .enumerate()
                    .map(|(week, days)| div().flex().children(days.iter().enumerate().map(|(i, item)| day((week * 7 + i, item))))),
            )
    }
}
impl Render for DateField {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = ElementId::from(("calendar", cx.entity_id()));
        let sample = motion::menu(&id, self.open, self.root.read(cx).theme().motion, w, cx);
        let theme = self.root.read(cx).theme();
        let gap = px(theme.metrics.spacing[0]);
        let trigger = icon_button(t("ui-date-calendar"), Glyph::CalendarBlank, IconButtonSize::Inline)
            .id("date-calendar")
            .look(IconLook::Bare)
            .disabled(!self.input.read(cx).is_editable())
            .trigger(theme);
        let popup = base::Popover::new(id.clone())
            .anchor(Anchor::TopRight)
            .offset(gap)
            .open(self.open)
            .track_focus(&self.day)
            .trigger(trigger)
            .on_position(sample.place())
            .on_open_change(cx.listener(|s, open: &bool, w, cx| if *open { s.open(cx) } else { s.closed(w, cx) }));
        let button = if self.open || sample.opacity > 0. {
            let month = self.month(theme, cx).opacity(sample.opacity).top(px(sample.rise()));
            if self.open {
                popup.content(move |_, _, _| month).into_any_element()
            } else {
                base::Popup::new((id, "exit"), popup)
                    .anchor(Anchor::TopRight)
                    .offset(gap)
                    .content(month)
                    .into_any_element()
            }
        } else {
            popup.into_any_element()
        };
        let input = text_input(&self.input, theme).compact(self.compact).trailing(button);
        match &self.error {
            Some(error) => input.error(error.clone()),
            None => input,
        }
        .build()
        .into_any_element()
    }
}

pub struct DateTimeField {
    label: SharedString,
    calendar: Entity<CalendarState>,
    clock: Entity<InputState>,
    focus: gpui_kit::FocusHandle,
    zone: TimeZone,
    min: i64,
    max: i64,
    open: bool,
}
impl DateTimeField {
    pub fn new(label: impl Into<SharedString>, value: i64, min: i64, max: i64, w: &mut Window, cx: &mut App) -> Entity<Self> {
        let label = label.into();
        cx.new(|cx| {
            let zone = zone::system();
            let date = |s| Timestamp::from_second(s).ok().map(|ts| zone.to_datetime(ts).date());
            let calendar = cx.new(|cx| CalendarState::new(w, cx).disabled_matcher(Matcher::interval(date(min), date(max))));
            let clock = input_state(label.clone(), "HH:mm", false, w, cx);
            cx.subscribe(&clock, |_, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    cx.notify()
                }
            })
            .detach();
            cx.subscribe(&calendar, |s: &mut Self, _, _: &CalendarEvent, cx| {
                s.open = false;
                cx.notify()
            })
            .detach();
            let mut field = Self {
                label,
                calendar,
                clock,
                zone,
                min,
                max,
                open: false,
                focus: cx.focus_handle(),
            };
            field.set(value, w, cx);
            field
        })
    }
    pub fn set(&mut self, value: i64, w: &mut Window, cx: &mut Context<Self>) {
        let Ok(timestamp) = Timestamp::from_second(value) else { return };
        let local = self.zone.to_datetime(timestamp);
        self.calendar.update(cx, |c, cx| {
            if !c.apply_date(local.date().into()) {
                c.apply_date(base::Date::Single(None));
            }
            cx.notify();
        });
        fill_input(&self.clock, format!("{:02}:{:02}", local.hour(), local.minute()), w, cx);
        cx.notify()
    }
    pub fn value(&self, cx: &App) -> Option<i64> {
        let date = self.calendar.read(cx).date().start()?;
        let value = input_value(&self.clock, cx);
        let [a, b, b':', c, d] = *value.as_bytes() else { return None };
        if ![a, b, c, d].iter().all(u8::is_ascii_digit) {
            return None;
        }
        let time = Time::new(((a - b'0') * 10 + b - b'0') as i8, ((c - b'0') * 10 + d - b'0') as i8, 0, 0).ok()?;
        let local = date.to_datetime(time);
        let zoned = local.to_zoned_datetime(self.zone.clone()).ok()?;
        let seconds = zoned.timestamp().as_second();
        (zoned.datetime() == local && (self.min..=self.max).contains(&seconds)).then_some(seconds)
    }
    pub fn view(field: &Entity<Self>, theme: &Theme, cx: &App) -> gpui_kit::Div {
        let s = field.read(cx);
        let open = s.open;
        let set_open = {
            let field = field.clone();
            move |open: bool, _: &mut Window, cx: &mut App| {
                field.update(cx, |s, cx| {
                    s.open = open;
                    cx.notify()
                })
            }
        };
        let change = set_open.clone();
        let m = &theme.metrics;
        let date = s.calendar.read(cx).date().start().map(|d| d.to_string()).unwrap_or_default();
        let focus = s.focus.clone();
        let trigger = focus_ring(
            base::DatePicker::new(("picker", field.entity_id()), &focus)
                .open(open)
                .aria_label(s.label.clone())
                .on_open_change(change)
                .on_click(move |_, w, cx| {
                    focus.focus(w, cx);
                    set_open(!open, w, cx)
                })
                .flex()
                .items_center()
                .h(px(m.h32))
                .px(px(m.spacing[1]))
                .rounded(px(m.radius))
                .bg(theme.color(Field))
                .child(date),
            theme,
        );
        div()
            .flex()
            .items_center()
            .gap(px(m.spacing[1]))
            .child(div().relative().child(trigger).when(open, |e| {
                let field = field.clone();
                let (size, radius, selected, hover, muted, normal) = (
                    px(m.h32),
                    px(m.radius),
                    theme.color(SelectionRow),
                    theme.color(HoverRow),
                    theme.color(TextTertiary),
                    theme.color(Text),
                );
                let calendar = Calendar::new(("calendar", field.entity_id()), &s.calendar).item(move |item, state, _, _| {
                    item.flex()
                        .justify_center()
                        .items_center()
                        .min_w(size)
                        .h(size)
                        .rounded(radius)
                        .text_color(if state.is_muted() || state.is_disabled() { muted } else { normal })
                        .when(state.is_active(), |e| e.bg(selected))
                        .when(!state.is_disabled(), |e| e.hover(|s| s.bg(hover)))
                        .into_any_element()
                });
                e.child(gpui_kit::deferred(
                    floating(theme)
                        .absolute()
                        .top(size)
                        .left_0()
                        .occlude()
                        .w(size * 8.)
                        .p(px(m.spacing[1]))
                        .on_mouse_down_out(move |_, _, cx| {
                            field.update(cx, |s, cx| {
                                s.open = false;
                                cx.notify()
                            })
                        })
                        .child(calendar),
                ))
            }))
            .child(div().w(px(m.h32 * 2.)).child(text_input(&s.clock, theme).mono(true).build()))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{click, draw, key};
    use super::*;
    use gpui_kit::{TestAppContext, VisualTestContext, point, test::*};

    struct Form {
        store: Entity<crate::bridge::Store>,
        date: Entity<DateField>,
        other: FocusHandle,
        heard: Vec<String>,
        replies: usize,
    }
    impl Render for Form {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = self.store.read(cx).theme();
            let fields = div().flex().flex_col().child(self.date.clone()).child(div().flex_none().h(px(900.)));
            let area = scroll("fields", div().max_h(px(120.)).debug_selector(|| "fields".into()), ScrollAxis::Vertical).child(fields);
            form_dialog(
                "Form",
                None,
                area,
                div().track_focus(&self.other),
                theme,
                cx.listener(|s, _: &bool, _, _| s.replies += 1),
            )
        }
    }

    fn form(cx: &mut TestAppContext) -> (Entity<Form>, &mut VisualTestContext) {
        cx.update(base::init);
        let store = crate::bridge::loaded_hosts(cx, rokan_app::backend::mock::MockScenario::Showcase);
        let mut form = None;
        let (_, cx) = cx.add_window_view(|w, cx| {
            let view = cx.new(|cx| {
                let date = DateField::new(store.clone(), "Due", false, w, cx);
                cx.subscribe(&date, |s: &mut Form, _, e: &DateEvent, _| {
                    s.heard.push(match e {
                        DateEvent::Change(text) => text.clone(),
                        DateEvent::Left => "left".into(),
                    })
                })
                .detach();
                Form {
                    store,
                    date,
                    other: cx.focus_handle(),
                    heard: vec![],
                    replies: 0,
                }
            });
            form = Some(view.clone());
            base::Root::new(view, w, cx)
        });
        cx.update(|w, _| w.activate_window());
        crate::shot::finish_frames(cx);
        (form.unwrap(), cx)
    }
    fn set(form: &Entity<Form>, value: &str, error: Option<&str>, editable: bool, cx: &mut VisualTestContext) {
        form.update_in(cx, |s, w, cx| s.date.update(cx, |date, cx| date.sync(value, error, editable, w, cx)));
        draw(cx);
    }
    fn leave(form: &Entity<Form>, cx: &mut VisualTestContext) {
        form.update_in(cx, |s, w, cx| s.other.focus(w, cx));
        draw(cx);
    }
    fn focused_day(cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|w, _| {
            (0..42usize)
                .filter_map(|i| w.try_find(("day", i)))
                .find(|day| day.focused() == Some(true))
                .and_then(|day| day.label().map(str::to_owned))
        })
    }

    #[gpui_kit::test]
    fn dates_are_typed_and_checked_by_the_owner(cx: &mut TestAppContext) {
        let (form, cx) = form(cx);
        cx.update(|w, cx| w.input("2027", cx));
        draw(cx);
        set(&form, "elsewhere", Some("Not a date"), true, cx);
        assert!(cx.debug_bounds("field-error").is_some());
        leave(&form, cx);
        form.read_with(cx, |s, cx| {
            let mut heard = s.heard.clone();
            heard.dedup();
            assert_eq!(heard, ["2027", "left"]);
            assert_eq!(input_value(&s.date.read(cx).input, cx), "2027", "kept while it is typed in");
        });
        set(&form, "2027-02-14", None, false, cx);
        assert!(cx.debug_bounds("field-error").is_none());
        click(cx, "date-calendar");
        assert_eq!(focused_day(cx), None, "a field that is off opens nothing");
    }

    #[gpui_kit::test]
    fn the_calendar_opens_over_a_scrolling_dialog_and_closes_alone(cx: &mut TestAppContext) {
        let (form, cx) = form(cx);
        leave(&form, cx);
        form.update(cx, |s, _| s.heard.clear());
        for (close, heard) in [("escape", vec!["left"]), ("outside", vec!["left"]), ("enter", vec!["2027-02-15"])] {
            set(&form, "2027-02-14", None, true, cx);
            click(cx, "date-calendar");
            crate::shot::finish_frames(cx);
            assert_eq!(focused_day(cx).as_deref(), Some("2027-02-14"));
            let shown = cx.debug_bounds("date-calendar").unwrap();
            let (window, area) = (cx.update(|w, _| w.viewport_size()), cx.debug_bounds("fields").unwrap());
            assert!(shown.top() > px(0.) && shown.bottom() < window.height && shown.right() < window.width);
            assert!(shown.bottom() > area.bottom(), "not cut off by the fields");
            match close {
                "outside" => {
                    cx.simulate_click(point(px(4.), px(4.)), Default::default());
                    draw(cx)
                }
                _ => {
                    key(cx, "right");
                    key(cx, close)
                }
            }
            crate::shot::finish_frames(cx);
            assert!(cx.debug_bounds("date-calendar").is_none(), "{close}");
            leave(&form, cx);
            form.update(cx, |s, _| {
                assert_eq!(s.replies, 0, "{close} stays in the calendar");
                assert_eq!(s.heard[..heard.len()], heard, "{close}");
                s.heard.clear()
            });
        }
    }

    #[gpui_kit::test]
    fn the_calendar_marks_the_typed_day(cx: &mut TestAppContext) {
        let (form, cx) = form(cx);
        leave(&form, cx);
        for (typed, chosen) in [("2028-2-3", Some("2028-02-03")), ("2028.2.3", Some("2028-02-03")), ("", None)] {
            set(&form, typed, None, true, cx);
            click(cx, "date-calendar");
            crate::shot::finish_frames(cx);
            let marked = cx.update(|w, _| {
                let mut days = (0..42usize).map(|i| w.find(("day", i)));
                days.find(|day| day.selected() == Some(true)).and_then(|day| day.label().map(str::to_owned))
            });
            assert_eq!(marked.as_deref(), chosen, "{typed}");
            key(cx, "escape");
            crate::shot::finish_frames(cx);
            leave(&form, cx);
        }
    }

    #[gpui_kit::test]
    fn keys_walk_the_calendar_across_months(cx: &mut TestAppContext) {
        let (form, cx) = form(cx);
        let date = form.read_with(cx, |s, _| s.date.clone());
        assert!(date.read_with(cx, |date, _| date.month.days.is_empty()), "no month before it opens");
        for (from, press, to) in [
            ("2027-02-10", "right", "2027-02-11"),
            ("2027-02-10", "up", "2027-02-03"),
            ("2027-02-28", "right", "2027-03-01"),
            ("2027-02-01", "left", "2027-01-31"),
            ("2027-02-03", "up", "2027-01-27"),
            ("2027-08-31", "down", "2027-09-07"),
            ("2027-01-31", "pagedown", "2027-02-28"),
            ("2027-01-15", "pageup", "2026-12-15"),
            ("2026-12-31", "right", "2027-01-01"),
            ("2028-2-3", "right", "2028-02-04"),
            ("2028/2/3", "up", "2028-01-27"),
        ] {
            leave(&form, cx);
            set(&form, from, None, true, cx);
            date.update(cx, |date, cx| date.open(cx));
            crate::shot::finish_frames(cx);
            key(cx, press);
            assert_eq!(focused_day(cx).as_deref(), Some(to), "{from} {press}");
            click(cx, "ui-date-next-month");
            key(cx, "escape");
            crate::shot::finish_frames(cx);
        }
    }
}
