//! The steps of a running job: certificate orders, plugin tasks and forwards between servers. The caller owns the clock,
//! so a deadline counts down only while the caller draws; `running_steps` has a clock of its own until the last deadline is
//! over. A deadline without a detail tells the time left, one with a detail stands below it and tells what happens when the
//! time is up.
use super::*;
use gpui_kit::Div;
use rokan_app::{
    i18n::{Arg, t, tf},
    manage::{OrderStep, StepMark},
    tunnels::tunnel_countdown,
};

fn counting(steps: &[OrderStep], now: u64) -> bool {
    steps.iter().any(|step| step.deadline.is_some_and(|end| end > now))
}

pub fn running_steps(steps: &[OrderStep], theme: &Theme) -> Div {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    div().child(step_list(steps, now, theme)).when(counting(steps, now), |e| e.child(Clock(1)))
}

fn remaining(step: &OrderStep, now: u64) -> Option<String> {
    let left = step.deadline?.saturating_sub(now);
    if step.detail.is_some() {
        return Some(tunnel_countdown(left));
    }
    let part = |n: u64| Arg::Str(n.to_string());
    Some(tf("ui-issue-remaining", &[("minutes", part(left / 60)), ("seconds", part(left % 60))]))
}

pub fn step_list(steps: &[OrderStep], now: u64, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(theme.metrics.spacing[3]))
        .children(steps.iter().enumerate().map(|(i, s)| step(i, s, now, theme)))
}
fn step(i: usize, step: &OrderStep, now: u64, theme: &Theme) -> impl IntoElement {
    let m = &theme.metrics;
    let time = remaining(step, now);
    let OrderStep { title, mark, detail, .. } = step;
    let (mark, title) = (*mark, title.clone());
    let (glyph, color, label) = match mark {
        StepMark::Running => (Glyph::Spinner, StatusInfo, "ui-issue-running"),
        StepMark::Next => (Glyph::Circle, Text, "ui-issue-next-step"),
        StepMark::Complete => (Glyph::Check, StatusOk, "ui-issue-ok"),
        StepMark::Failed => (Glyph::Warning, TextAlert, "ui-failed"),
    };
    let mut line = div()
        .flex()
        .flex_col()
        .gap(px(m.spacing[0]))
        .flex_1()
        .min_w_0()
        .text_color(theme.color(if matches!(mark, StepMark::Next) { TextTertiary } else { Text }))
        .child(title.clone());
    if detail.is_some() || time.is_some() {
        let lines = [(detail.clone(), "step-detail"), (time, "step-time")];
        line = line.child(
            div()
                .text_color(theme.color(TextTertiary))
                .text_size(px(m.caption))
                .children(lines.into_iter().filter_map(|(text, id)| Some(div().debug_selector(|| id.into()).child(text?)))),
        )
    }
    div()
        .flex()
        .items_start()
        .gap(px(m.spacing[2]))
        .id(("step", i))
        .aria_label(format!("{} · {title}", t(label)))
        .child(
            div()
                .w(px(m.h20))
                .flex_none()
                .flex()
                .justify_center()
                .child(if matches!(mark, StepMark::Running) {
                    spinner(theme).into_any_element()
                } else {
                    let size = if matches!(mark, StepMark::Next) { m.icon_small } else { m.icon };
                    icon(glyph, px(size), theme.color(color)).into_any_element()
                }),
        )
        .child(line)
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;

    #[gpui_kit::test]
    fn a_step_shows_its_detail_and_below_it_its_countdown(cx: &mut TestAppContext) {
        fn entry() -> OrderStep {
            OrderStep {
                title: "Entry".into(),
                mark: StepMark::Running,
                detail: Some("Opened".into()),
                deadline: Some(60),
            }
        }
        let (_, cx) = fixture(cx, 100, |s, _| div().child(step_list(&[entry()], 8, &s.theme)));
        let [detail, time] = ["step-detail", "step-time"].map(|id| cx.debug_bounds(id).unwrap());
        assert_eq!((detail.left(), detail.bottom()), (time.left(), time.top()));
        for (now, left, counts) in [(8, 52, true), (59, 1, true), (60, 0, false), (75, 0, false)] {
            assert_eq!(
                (remaining(&entry(), now), counting(&[entry()], now)),
                (Some(tunnel_countdown(left)), counts),
                "{now}"
            );
        }
    }

    #[gpui_kit::test]
    fn steps_draw_again_only_until_the_last_deadline(cx: &mut TestAppContext) {
        for (deadline, again) in [(u64::MAX, true), (1, false)] {
            let (s, cx) = fixture(cx, 100, |s, _| {
                s.rendered.set(s.rendered.get() + 1);
                let step = OrderStep {
                    title: "Entry".into(),
                    mark: StepMark::Running,
                    detail: Some("Opened".into()),
                    deadline: s.events.first().map(|past| if *past == 1 { 1 } else { u64::MAX }),
                };
                running_steps(&[step], &s.theme)
            });
            s.update(cx, |s, cx| {
                s.events.push(usize::from(deadline == 1));
                cx.notify()
            });
            crate::shot::finish_frames(cx);
            assert!(cx.debug_bounds("step-time").is_some());
            let before = s.read_with(cx, |s, _| s.rendered.get());
            crate::shot::finish_frames(cx);
            assert_eq!(s.read_with(cx, |s, _| s.rendered.get()) > before, again);
        }
    }
}
