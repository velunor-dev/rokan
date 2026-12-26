//! The one chart of a target, for the panel, the widget and the popover. It draws again for other data or another
//! point under the pointer, and asks the core for the reading of a point only when the point or the data changes.
//! With the keyboard, Left and Right move the point, and Escape or the loss of the focus takes it away.
//! The reading floats above everything beside the point, since the panel cuts what leaves the chart.
use super::*;
use gpui_kit::{Bounds, FocusHandle, KeyDownEvent, Pixels, Role, Subscription, anchored, deferred};
use std::cell::Cell;

pub(super) type Read = fn(&Latency, &Spot, u32) -> Option<LatencyReading>;

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Spot {
    pub from: String,
    pub name: String,
}

pub(crate) struct Chart {
    store: Entity<Store>,
    read: Read,
    surface: ThemeColorName,
    spot: Spot,
    data: Option<LatencyChart>,
    trace: ui::chart::Trace,
    point: Option<usize>,
    reading: Option<LatencyReading>,
    place: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    left: Option<Subscription>,
}

impl Chart {
    pub fn new(store: Entity<Store>, surface: ThemeColorName, read: Read, cx: &mut App) -> Self {
        Self {
            store,
            read,
            surface,
            spot: Spot::default(),
            data: None,
            trace: Default::default(),
            point: None,
            reading: None,
            place: Rc::default(),
            focus: cx.focus_handle(),
            left: None,
        }
    }

    pub fn show(&mut self, spot: Spot, data: &LatencyChart, cx: &mut Context<Self>) {
        if self.spot == spot && self.data.as_ref() == Some(data) {
            return;
        }
        let same = |old: &LatencyChart| (old.step, old.points.len()) == (data.step, data.points.len());
        let point = self.point.filter(|_| self.spot == spot && self.data.as_ref().is_some_and(same));
        self.spot = spot;
        self.trace = ui::chart::Trace::of(data);
        self.data = Some(data.clone());
        (self.point, self.reading) = (None, None);
        self.point_at(point, cx);
        cx.notify()
    }

    pub fn point_at(&mut self, point: Option<usize>, cx: &mut Context<Self>) {
        if self.point != point {
            self.point = point;
            let latency = self.store.read(cx).core().latency();
            self.reading = point.and_then(|point| (self.read)(&latency, &self.spot, point as u32));
            cx.notify()
        }
    }

    fn last(&self) -> usize {
        self.data.as_ref().map_or(0, |data| data.points.len().saturating_sub(1))
    }

    fn follow(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let place = self.place.get();
        let part = ((x - place.left()) / place.size.width).clamp(0., 1.);
        self.point_at(Some((part * self.last() as f32).round() as usize), cx)
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.last();
        let point = match (e.keystroke.key.as_str(), self.point) {
            ("left", point) => Some(point.map_or(last, |point| point.saturating_sub(1))),
            ("right", point) => Some(point.map_or(0, |point| (point + 1).min(last))),
            ("escape", Some(_)) => None,
            _ => return,
        };
        cx.stop_propagation();
        self.point_at(point, cx)
    }

    fn bubble(&self, point: usize, reading: &LatencyReading, theme: &Theme) -> impl IntoElement + use<> {
        let m = &theme.metrics;
        let place = self.place.get();
        let part = point as f32 / self.last().max(1) as f32;
        let x = place.left() + place.size.width * part;
        let gap = px(m.spacing[2]);
        let (corner, x) = if part < 0.5 {
            (gpui_kit::Anchor::TopLeft, x + gap)
        } else {
            (gpui_kit::Anchor::TopRight, x - gap)
        };
        let column = |right: bool| div().flex().flex_col().when(right, |e| e.items_end());
        let bubble = ui::floating(theme)
            .debug_selector(|| "latency-reading".into())
            .rounded(px(m.radius))
            .px(px(m.spacing[1]))
            .py(px(m.spacing[0]))
            .text_size(px(m.caption))
            .line_height(px(m.spacing[3]))
            .text_color(theme.color(Text))
            .font_features(ui::numeric())
            .child(reading.time.clone())
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(px(m.spacing[3]))
                    .child(
                        column(false)
                            .text_color(theme.color(TextTertiary))
                            .children(reading.facts.iter().map(|fact| fact.label.clone())),
                    )
                    .child(column(true).children(reading.facts.iter().map(|fact| {
                        div()
                            .text_color(theme.color(ui::chart::tone(fact.value.tone, Text)))
                            .child(fact.value.text.clone())
                    }))),
            );
        deferred(
            anchored()
                .position(gpui_kit::point(x, place.top() - gap))
                .anchor(corner)
                .snap_to_window()
                .child(bubble),
        )
        .with_priority(gpui_kit::base::TOP_PRIORITY)
    }
}

impl Render for Chart {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        self.left.get_or_insert_with(|| cx.on_blur(&focus, w, |s, _, cx| s.point_at(None, cx)));
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let Some(data) = &self.data else { return div().into_any_element() };
        let place = self.place.clone();
        let spoken = self.reading.as_ref().map(|reading| {
            let facts = reading.facts.iter().map(|fact| format!("{} {}", fact.label, fact.value.text));
            std::iter::once(reading.time.clone()).chain(facts).collect::<Vec<_>>().join(", ")
        });
        let shown = self.point.zip(self.reading.as_ref());
        ui::control("latency-chart", self.spot.name.clone(), theme)
            .track_focus(&focus)
            .role(Role::Slider)
            .when_some(spoken, |e, text| e.aria_value(text))
            .debug_selector(|| "latency-chart".into())
            .block()
            .flex_none()
            .w_full()
            .h(px(m.chart_height))
            .pt(px(6. * m.scale))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|s, e: &gpui_kit::MouseMoveEvent, _, cx| s.follow(e.position.x, cx)))
            .on_hover(cx.listener(|s, over: &bool, _, cx| {
                if !*over {
                    s.point_at(None, cx)
                }
            }))
            .child(
                div()
                    .relative()
                    .overflow_hidden()
                    .size_full()
                    .child(self.trace.draw(shown.map(|(point, _)| point), self.surface, theme))
                    .children(ui::chart::ticks([&data.top_text, &data.half_text].into_iter(), self.surface, theme))
                    .on_children_prepainted(move |bounds, _, _| place.set(bounds[0])),
            )
            .children(shown.map(|(point, reading)| self.bubble(point, reading, theme)))
            .into_any_element()
    }
}
