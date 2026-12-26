//! Each spinner steps in its own small view, so a step re-renders that view and not the view that
//! shows it. 32 steps per turn at 12 fps on the shared synced clock. The views are kept in element
//! state under the call site, one per spinner drawn there in a frame: rows built by the same helper
//! share an id scope, and one view cannot be drawn twice. A spinner marks its view taken until the
//! frame ends. The host never reads the view, so the view's steps do not dirty the host. The view
//! is drawn as a plain view, not `.cached`: a cached view inside a composited scroll layer is not
//! prepainted, the window stops tracking it, and its next step wakes nothing.
use super::*;
use gpui_kit::{Animation, AnimationExt as _, Hsla, Pixels, Transformation, radians};
use std::{cell::Cell, panic::Location, rc::Rc, time::Duration};

#[derive(IntoElement)]
pub struct Spinner {
    size: Pixels,
    color: Hsla,
    at: &'static Location<'static>,
}
#[track_caller]
pub fn spinner(t: &Theme) -> Spinner {
    Spinner {
        size: px(t.metrics.icon_small),
        color: t.color(TextSecondary),
        at: Location::caller(),
    }
}
impl Spinner {
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }
}
const FPS: u32 = 12;
fn rate(active: bool, motion_allowed: bool) -> u32 {
    if active && motion_allowed { FPS } else { 0 }
}

struct Turn {
    size: Pixels,
    color: Hsla,
}
type Kept = (Pixels, Hsla, Vec<(Entity<Turn>, Rc<Cell<bool>>)>);
impl Render for Turn {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        icon(Glyph::Spinner, self.size, self.color).with_animation(
            "spin",
            Animation::new(Duration::from_secs_f32(32. / FPS as f32)).repeat_synced().with_steps(32),
            |svg, p| svg.with_transformation(Transformation::rotate(radians(p * std::f32::consts::TAU))),
        )
    }
}

impl RenderOnce for Spinner {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let Spinner { size, color, at } = self;
        if rate(motion::active(w), !motion::reduced(cx)) == 0 {
            return icon(Glyph::Spinner, size, color).into_any_element();
        }
        let (turn, taken) = w.with_global_id(ElementId::CodeLocation(*at), |id, w| {
            w.with_element_state(id, |kept: Option<Kept>, _| {
                let mut turns = kept.filter(|kept| (kept.0, kept.1) == (size, color)).map_or_else(Vec::new, |kept| kept.2);
                let free = turns.iter().position(|(_, taken)| !taken.get()).unwrap_or_else(|| {
                    turns.push((cx.new(|_| Turn { size, color }), Rc::default()));
                    turns.len() - 1
                });
                (turns[free].clone(), (size, color, turns))
            })
        });
        taken.set(true);
        w.defer(cx, move |_, _| taken.set(false));
        turn.into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{asset_app, quiet};
    use gpui_kit::point;
    use rokan_app::backend::mock::MockScenario;

    thread_local! {
        static DROPPED: Cell<usize> = const { Cell::new(0) };
    }
    impl Drop for Turn {
        fn drop(&mut self) {
            DROPPED.set(DROPPED.get() + 1);
        }
    }

    fn step() -> Duration {
        Duration::from_secs_f32(32. / FPS as f32) / 32 + Duration::from_nanos(1)
    }

    fn steps(w: &Window) -> Vec<usize> {
        let turn = std::f32::consts::TAU / 32.;
        w.painted_scene()
            .monochrome_sprites
            .iter()
            .map(|sprite| {
                let m = sprite.transformation.rotation_scale;
                let at = m[1][0].atan2(m[0][0]).rem_euclid(std::f32::consts::TAU) / turn;
                assert!((at - at.round()).abs() < 1e-3, "between steps: {at}");
                at.round() as usize % 32
            })
            .collect()
    }

    #[test]
    fn spinner_refresh_rates() {
        for (active, motion_allowed, expected) in [(true, true, 12), (true, false, 0), (false, true, 0), (false, false, 0)] {
            assert_eq!(rate(active, motion_allowed), expected);
        }
    }

    #[test]
    fn spinner_steps_render_only_its_view() {
        struct Host {
            theme: Theme,
            layout: Option<usize>,
            renders: usize,
        }
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                self.renders += 1;
                let spin = spinner(&self.theme);
                let theme = &self.theme;
                match self.layout {
                    Some(0) => div().child(spin),
                    Some(1) => div()
                        .flex()
                        .child(
                            div()
                                .size(px(24.))
                                .rounded(px(8.))
                                .overflow_hidden()
                                .child(div().size(px(32.)).bg(theme.color(Text))),
                        )
                        .child(spin),
                    Some(2) => div().child(scroll("scroll", div().h(px(24.)), ScrollAxis::Vertical).child(div().h(px(240.)).child(spin))),
                    Some(_) => div().flex().children((0..2).map(|_| spinner(theme))),
                    None => div(),
                }
            }
        }
        let core = quiet(MockScenario::Showcase);
        let mut app = asset_app();
        let mut made = 0;
        for (layout, count) in [(0, 1), (1, 1), (2, 1), (3, 2)] {
            made += count;
            let mut window = app.open_window(|_, _| Host {
                theme: Theme::new(&core.settings().theme()),
                layout: Some(layout),
                renders: 0,
            });
            window.update(|_, w, _| w.activate_window());
            app.run_until_parked();
            window.draw();
            let mut last = window.update(|_, w, _| steps(w));
            assert_eq!(last.len(), count, "layout {layout}");
            let renders = window.update(|host, _, _| host.renders);
            for _ in 0..3 {
                app.advance_clock(step());
                window.draw();
                let now = window.update(|_, w, _| steps(w));
                assert_eq!(now, last.iter().map(|at| (at + 1) % 32).collect::<Vec<_>>(), "layout {layout}");
                last = now;
            }
            assert_eq!(window.update(|host, _, _| host.renders), renders, "layout {layout}");
            window.update(|host, _, cx| {
                host.layout = None;
                cx.notify();
            });
            window.draw();
            app.run_until_parked();
            assert_eq!(DROPPED.get(), made, "layout {layout}");
            window.update(|_, w, _| w.reset_layout_stats());
            app.advance_clock(Duration::from_secs(2));
            app.run_until_parked();
            window.draw();
            window.update(|_, w, cx| {
                assert_eq!(w.layout_stats().views_built, 0, "layout {layout}");
                assert_eq!(w.simulate_next_frame(cx), 0, "layout {layout}");
            });
        }
        core.shutdown();
    }

    #[test]
    fn spinner_steps_after_its_scroll_layer_composites() {
        struct Host(Theme);
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let content = div().h(px(400.)).pt(px(40.)).child(spinner(&self.0));
                div()
                    .size_full()
                    .bg(self.0.color(Background))
                    .child(scroll("scroll", div().size(px(100.)), ScrollAxis::Vertical).child(content))
            }
        }
        let core = quiet(MockScenario::Showcase);
        let mut app = asset_app();
        let mut window = app.open_window(|_, _| Host(Theme::new(&core.settings().theme())));
        window.update(|_, w, _| w.activate_window());
        app.run_until_parked();
        window.draw();
        let start = window.update(|_, w, _| steps(w));
        window.update(|_, w, _| w.reset_layout_stats());
        for _ in 0..8 {
            window.simulate_scroll(point(px(50.), px(50.)), point(px(0.), px(-2.)));
        }
        let stats = window.update(|_, w, _| w.layout_stats());
        assert!(stats.layer_frames_composited - stats.layer_frames_repainted >= 4);
        for _ in 0..4 {
            let built = window.update(|_, w, _| w.layout_stats().views_built);
            app.advance_clock(step());
            app.run_until_parked();
            window.draw();
            assert!(window.update(|_, w, _| w.layout_stats().views_built) > built);
        }
        assert_eq!(window.update(|_, w, _| steps(w)), [(start[0] + 4) % 32]);
        core.shutdown();
    }
}
