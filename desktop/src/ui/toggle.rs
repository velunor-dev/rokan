use super::*;
use gpui_kit::{BoxShadow, Hsla};

#[derive(IntoElement)]
struct TrackView {
    on: bool,
    motion: rokan_app::theme::MotionTokens,
    track: Hsla,
    thumb: Hsla,
    width: f32,
    height: f32,
    inset: f32,
    rim: BoxShadow,
    thumb_shadow: BoxShadow,
}
impl RenderOnce for TrackView {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let m = self.motion;
        let offset = base::motion::transition(
            "thumb",
            if self.on { self.width - self.height } else { 0. },
            motion::policy(m.switch_slide, m.enter, w),
            w,
            cx,
        );
        let track = motion::feedback("track", self.track, m.instant, m, w, cx);
        let thumb = motion::feedback("thumb-ink", self.thumb, m.instant, m, w, cx);
        let travel = self.width - self.height;
        let stretch = (self.motion.switch_stretch as f32).min(offset).min(travel - offset);
        div()
            .flex()
            .items_center()
            .w(px(self.width))
            .h(px(self.height))
            .rounded_full()
            .bg(track)
            .shadow(vec![self.rim])
            .child(
                div()
                    .ml(px(self.inset + offset - stretch / 2.))
                    .h(px(self.height - self.inset * 2.))
                    .w(px(self.height - self.inset * 2. + stretch))
                    .rounded_full()
                    .bg(thumb)
                    .shadow(vec![self.thumb_shadow]),
            )
    }
}
pub fn toggle(label: impl Into<SharedString>, on: bool, state: ButtonState, t: &Theme) -> Outlined<base::Switch> {
    let label = label.into();
    let m = &t.metrics;
    let track = TrackView {
        on,
        motion: t.motion,
        width: m.spacing[3] + m.spacing[2],
        height: m.spacing[3],
        inset: m.accent_line,
        rim: BoxShadow::new(px(0.), px(0.), t.color(Terminal).opacity(0.4))
            .spread_radius(px(m.separator / 2.))
            .inset(),
        thumb_shadow: BoxShadow::new(px(0.), px(m.separator), t.color(Terminal).opacity(0.35)).blur_radius(px(m.radius_bar)),
        track: if on { t.color(ButtonPrimary) } else { Hsla { a: 0.16, ..t.color(Track) } },
        thumb: t.color(if on { Background } else { Text }),
    };
    let control = base::Switch::new(label.clone())
        .accessibility_label(label.clone())
        .checked(on)
        .flex()
        .items_center()
        .justify_center()
        .w(px(m.h32))
        .h(px(m.h24))
        .rounded_full()
        .child(track)
        .when(state == ButtonState::Disabled, |e| e.disabled(true).opacity(m.disabled_opacity));
    Outlined::new(control, label, base::Switch::track_focus, state, m.spacing[3] / 2., t).face(m.h32, m.spacing[3] + m.spacing[2], m.spacing[3])
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    #[gpui_kit::test]
    fn toggle_and_checkbox_flip_and_report(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let view = cx.entity();
            let check = view.clone();
            div()
                .child(
                    toggle("Power", s.events.contains(&1), ButtonState::Normal, &s.theme).on_change(move |value, _, _, cx| {
                        view.update(cx, |s, cx| {
                            s.events.push(value as usize);
                            cx.notify()
                        })
                    }),
                )
                .child(
                    checkbox("Check", s.events.contains(&2), false, ButtonState::Normal, &s.theme).on_change(move |value, _, _, cx| {
                        check.update(cx, |s, cx| {
                            s.events.push(2 * usize::from(value == base::CheckboxState::Checked));
                            cx.notify()
                        })
                    }),
                )
        });
        for id in ["Power", "Check"] {
            click(cx, id);
            cx.update(|w, _| assert_eq!(w.find(id).checked(), Some(true)));
        }
        s.read_with(cx, |s, _| assert_eq!(s.events, [1, 2]));
    }
}
