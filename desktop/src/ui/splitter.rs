//! The handle wraps itself as a gpui-base control root (`a11y_disabled(false)`), which registers its bounds, so keyboard
//! focus reveals it inside a scroll area.
//!
//! With `line` a splitter shows an accent line over the separator while it is hovered or dragged. The line may reach
//! outside the handle, so nothing around the handle may clip it.
use super::*;
use gpui_kit::{Axis, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, base::A11yDisabledExt as _, canvas};
use std::{ops::RangeInclusive, rc::Rc};

type Change = Rc<dyn Fn(&f32, &mut Window, &mut App)>;
#[derive(IntoElement)]
pub struct Splitter {
    label: SharedString,
    axis: Axis,
    ratio: f32,
    length: f32,
    limits: RangeInclusive<f32>,
    step: f32,
    reset: Option<f32>,
    change: Option<Change>,
    preview: Option<Change>,
    width: f32,
    accent: gpui_kit::Hsla,
    line: Option<f32>,
    thick: f32,
}
pub fn splitter(label: impl Into<SharedString>, axis: Axis, ratio: f32, length: f32, t: &Theme) -> Splitter {
    Splitter {
        label: label.into(),
        axis,
        ratio,
        length,
        limits: 0.1..=0.9,
        step: 0.05,
        reset: None,
        change: None,
        preview: None,
        width: t.metrics.spacing[1],
        accent: t.color(StatusInfo),
        line: None,
        thick: t.metrics.accent_line,
    }
}
impl Splitter {
    pub fn limits(mut self, limits: RangeInclusive<f32>) -> Self {
        self.limits = limits;
        self
    }
    pub fn reset(mut self, ratio: f32) -> Self {
        self.reset = Some(ratio);
        self
    }
    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }
    pub fn line(mut self, center: f32) -> Self {
        self.line = Some(center - self.thick * 0.5);
        self
    }
    pub fn on_change(mut self, f: impl Fn(&f32, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Rc::new(f));
        self
    }
    pub fn on_preview(mut self, f: impl Fn(&f32, &mut Window, &mut App) + 'static) -> Self {
        self.preview = Some(Rc::new(f));
        self
    }
    pub fn build(self) -> gpui_kit::Div {
        div()
            .when(self.axis == Axis::Horizontal, |e| e.w(px(self.width)))
            .when(self.axis == Axis::Vertical, |e| e.h(px(self.width)))
            .child(self)
    }
}
impl RenderOnce for Splitter {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let start = w.use_keyed_state(self.label.clone(), cx, |_, _| None::<(Pixels, f32)>);
        let coord = move |p: Point<Pixels>| if self.axis == Axis::Horizontal { p.x } else { p.y };
        let lo = *self.limits.start();
        let hi = *self.limits.end();
        let value = move |(origin, ratio): (Pixels, f32), point| {
            if self.length > 0. {
                (ratio + f32::from(coord(point) - origin) / self.length).clamp(lo, hi)
            } else {
                ratio
            }
        };
        let dragging = start.read(cx).is_some();
        let drag = start.clone();
        let change = self.change.clone();
        let reset = self.change.clone();
        let handle = div().size_full().id(self.label.clone());
        #[cfg(test)]
        let handle = {
            use gpui_kit::test::TestSupportExt as _;
            handle.test_support()
        };
        handle
            .focusable()
            .tab_stop(true)
            .aria_label(self.label.clone())
            .role(gpui_kit::Role::Splitter)
            .when(self.axis == Axis::Horizontal, |e| e.cursor_col_resize())
            .when(self.axis == Axis::Vertical, |e| e.cursor_row_resize())
            .focus_visible(|s| s.bg(self.accent))
            .on_key_down(move |ev, w, cx| {
                let delta = match (self.axis, ev.keystroke.key.as_str()) {
                    (Axis::Horizontal, "left") | (Axis::Vertical, "up") => -self.step,
                    (Axis::Horizontal, "right") | (Axis::Vertical, "down") => self.step,
                    _ => return,
                };
                if let Some(f) = &change {
                    f(&(self.ratio + delta).clamp(lo, hi), w, cx);
                }
            })
            .on_mouse_down(MouseButton::Left, move |ev, w, cx| {
                w.prevent_default();
                if let (2, Some(r), Some(f)) = (ev.click_count, self.reset, &reset) {
                    f(&r.clamp(lo, hi), w, cx);
                    return;
                }
                start.update(cx, |s, _| *s = Some((coord(ev.position), self.ratio)));
            })
            .child(canvas(
                |_, _, _| (),
                move |_, _, w, _| {
                    let moving = drag.clone();
                    w.on_mouse_event(move |ev: &MouseMoveEvent, phase, w, cx| {
                        if phase.capture()
                            && let (Some(start), Some(f)) = (*moving.read(cx), &self.preview)
                        {
                            f(&value(start, ev.position), w, cx);
                        }
                    });
                    w.on_mouse_event(move |ev: &MouseUpEvent, phase, w, cx| {
                        if phase.capture()
                            && ev.button == MouseButton::Left
                            && drag.read(cx).is_some()
                            && let (Some(start), Some(f)) = (drag.update(cx, |s, _| s.take()), &self.change)
                        {
                            f(&value(start, ev.position), w, cx);
                        }
                    });
                },
            ))
            .when_some(self.line, |e, at| {
                let line = div()
                    .absolute()
                    .when(dragging, |e| e.bg(self.accent))
                    .group_hover(self.label.clone(), |s| s.bg(self.accent));
                e.relative().group(self.label.clone()).child(match self.axis {
                    Axis::Horizontal => line.top_0().left(px(at)).w(px(self.thick)).h_full(),
                    Axis::Vertical => line.left_0().top(px(at)).h(px(self.thick)).w_full(),
                })
            })
            .a11y_disabled(false)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    #[gpui_kit::test]
    fn tab_scrolls_a_splitter_into_view(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, _| {
            let splitter = splitter("Width", gpui_kit::Axis::Horizontal, s.ratio, 200., &s.theme)
                .build()
                .flex_none()
                .h(px(80.));
            div().child(
                scroll("strip", div().w(px(300.)).flex(), ScrollAxis::Horizontal)
                    .child(div().w(px(500.)).flex_none())
                    .child(splitter),
            )
        });
        key(cx, "tab");
        cx.update(|w, _| {
            let handle = w.find_by_label("Width").bounds();
            assert!(handle.right() <= px(300.), "{handle:?}");
        });
    }
    #[gpui_kit::test]
    fn splitter_clamps(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            div().p(px(200.)).child(
                splitter("Width", gpui_kit::Axis::Horizontal, s.ratio, 200., &s.theme)
                    .limits(0.2..=0.7)
                    .on_change(cx.listener(|s, value: &f32, _, cx| {
                        s.ratio = *value;
                        cx.notify()
                    }))
                    .build()
                    .h(px(80.)),
            )
        });
        for (delta, expected) in [(150., 0.7), (-150., 0.2)] {
            cx.update(|w, cx| {
                let start = w.find("Width").bounds().center();
                let end = start + point(px(delta), px(0.));
                w.pointer_down(start, MouseButton::Left, cx);
                w.pointer_move(end, Some(MouseButton::Left), cx);
                w.pointer_up(end, MouseButton::Left, cx);
            });
            draw(cx);
            s.read_with(cx, |s, _| assert_eq!(s.ratio, expected));
        }
    }
    #[gpui_kit::test]
    fn a_splitter_without_a_line_looks_the_same_under_the_pointer(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, _| {
            div()
                .p(px(100.))
                .child(splitter("Width", gpui_kit::Axis::Horizontal, s.ratio, 200., &s.theme).build().h(px(80.)))
        });
        let quads = |cx: &mut VisualTestContext| cx.update(|w, _| format!("{:?}", w.painted_scene().quads));
        let before = quads(cx);
        let over = cx.update(|w, _| w.find("Width").bounds().center());
        cx.simulate_mouse_move(over, None, Default::default());
        draw(cx);
        assert_eq!(quads(cx), before);
    }
}
