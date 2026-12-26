//! Local wall-clock fields for management filters. Reject nonexistent times during a DST gap.
use super::*;
use base::{
    Calendar, CalendarEvent, CalendarState, Matcher,
    input::{InputEvent, InputState},
};
use jiff::{Timestamp, civil::Time, tz::TimeZone};
use rokan_app::zone;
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
