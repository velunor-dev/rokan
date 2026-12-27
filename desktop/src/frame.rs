//! The edge of a window that draws its own frame, as on Linux: a shadow in a margin around the content, which is also
//! where the window is resized. A side against the edge of the screen has neither, and a maximized window has none. With
//! a frame from the system, as on the other platforms and under an X11 window manager without a compositor, the content
//! fills the window. Whoever measures or covers the window goes by `inner_size` and `insets`, not by the viewport.
//! The margin the platform is told stays the same while sides come and go, as it works out the sides itself.
use crate::theme::{Theme, ThemeColorName::Separator};
use gpui_kit::{
    Anchor, Anchored, BoxShadow, Corners, CursorStyle, Decorations, Div, Edges, MouseButton, Pixels, Point, ResizeEdge, Size, Window,
    WindowBackgroundAppearance, anchored, black, div, point, prelude::*, px, size,
};

const SHADOW: Pixels = px(16.);
const RADIUS: Pixels = px(10.);

pub(crate) fn insets(w: &Window) -> Edges<Pixels> {
    let Decorations::Client { tiling } = w.window_decorations() else {
        return Edges::default();
    };
    let side = |tiled| if tiled { px(0.) } else { SHADOW };
    Edges {
        top: side(tiling.top),
        right: side(tiling.right),
        bottom: side(tiling.bottom),
        left: side(tiling.left),
    }
}

pub(crate) fn inner_size(w: &Window) -> Size<Pixels> {
    let (all, insets) = (w.viewport_size(), insets(w));
    size(all.width - insets.left - insets.right, all.height - insets.top - insets.bottom)
}

pub(crate) fn corners(w: &Window) -> Corners<Pixels> {
    let i = insets(w);
    let corner = |a: Pixels, b: Pixels| if a > px(0.) && b > px(0.) { RADIUS } else { px(0.) };
    Corners {
        top_left: corner(i.top, i.left),
        top_right: corner(i.top, i.right),
        bottom_right: corner(i.bottom, i.right),
        bottom_left: corner(i.bottom, i.left),
    }
}

pub(crate) fn round<E: Styled>(e: E, c: Corners<Pixels>) -> E {
    e.rounded_tl(c.top_left)
        .rounded_tr(c.top_right)
        .rounded_br(c.bottom_right)
        .rounded_bl(c.bottom_left)
}

/// The size of a window that has room for `width` by `height` inside its frame.
pub(crate) fn outer_size(width: f32, height: f32) -> Size<Pixels> {
    let frame = if cfg!(target_os = "linux") { SHADOW * 2. } else { px(0.) };
    size(px(width) + frame, px(height) + frame)
}

/// Draws the window again when its frame or caption buttons change: the platform reports a new frame as a change of
/// appearance, and draws nothing by itself. X11 learns of the shadow once the window is there, and its window manager
/// then adds it to the size that was asked for, which had it already.
pub(crate) fn follow<T: 'static>(w: &mut Window, cx: &mut Context<T>) {
    let mut asked = Some(w.window_bounds().get_bounds().size);
    cx.observe_window_bounds(w, move |_, w, _| {
        let now = w.window_bounds().get_bounds().size;
        let Some(size) = asked.take_if(|size| *size != now) else { return };
        let frame = insets(w);
        let added = |now: Pixels, asked: Pixels, frame: Pixels| frame > px(0.) && (now - asked - frame).abs() < px(2.);
        if added(now.width, size.width, frame.left + frame.right) && added(now.height, size.height, frame.top + frame.bottom) {
            w.resize(size)
        }
    })
    .detach();
    cx.observe_button_layout_changed(w, |_, w, _| w.refresh()).detach();
    cx.observe_window_appearance(w, |_, w, _| w.refresh()).detach();
}

pub(crate) fn draw(content: Div, theme: &Theme, w: &mut Window) -> Div {
    if w.window_decorations() == Decorations::Server {
        return content;
    }
    let (insets, corners) = (insets(w), corners(w));
    w.set_client_inset(SHADOW);
    w.set_background_appearance(WindowBackgroundAppearance::Transparent); // X11 shows the margin black without it
    w.set_client_corner_radii(corners);
    let shadow = |color, y, blur, spread| BoxShadow {
        color,
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    };
    let depth = if w.is_window_active() { 0.3 } else { 0.18 };
    let shadows = vec![shadow(black().opacity(depth), 2., 12., 0.), shadow(theme.color(Separator), 0., 0., 1.)];
    div()
        .size_full()
        .pt(insets.top)
        .pr(insets.right)
        .pb(insets.bottom)
        .pl(insets.left)
        .child(
            round(content, corners)
                .overflow_hidden()
                .when(insets != Edges::default(), |e| e.shadow(shadows)),
        )
        .children(grips(insets))
}

/// `anchored` keeps a popup inside the window, which includes the transparent shadow. The padding
/// here stands for the shadow, so the popup stops at the visible edge.
pub(crate) fn popup(at: Point<Pixels>, corner: Anchor, margin: Pixels, popup: impl IntoElement, w: &Window) -> Anchored {
    let frame = insets(w);
    let x = if corner == Anchor::TopRight { frame.right } else { -frame.left };
    anchored()
        .anchor(corner)
        .position(at + point(x, -frame.top))
        // GPUI adds the inset to the margin, on tiled edges too.
        .snap_to_window_with_margin(margin - w.client_inset().unwrap_or_default())
        .child(div().pt(frame.top).pr(frame.right).pb(frame.bottom).pl(frame.left).child(popup))
}

/// Above every dialog layer, like the caption buttons. Corners lie past the ends of the sides.
fn grips(i: Edges<Pixels>) -> impl Iterator<Item = impl IntoElement> {
    use ResizeEdge::*;
    let wide = |e: Div| e.left(i.left).right(i.right);
    let tall = |e: Div| e.top(i.top).bottom(i.bottom);
    let (top, bottom) = (|e: Div| e.top_0().h(i.top), |e: Div| e.bottom_0().h(i.bottom));
    let (left, right) = (|e: Div| e.left_0().w(i.left), |e: Div| e.right_0().w(i.right));
    let grip = || div().absolute();
    [
        (Top, i.top, wide(top(grip())), CursorStyle::ResizeUpDown),
        (Bottom, i.bottom, wide(bottom(grip())), CursorStyle::ResizeUpDown),
        (Left, i.left, tall(left(grip())), CursorStyle::ResizeLeftRight),
        (Right, i.right, tall(right(grip())), CursorStyle::ResizeLeftRight),
        (TopLeft, i.top.min(i.left), top(left(grip())), CursorStyle::ResizeUpLeftDownRight),
        (BottomRight, i.bottom.min(i.right), bottom(right(grip())), CursorStyle::ResizeUpLeftDownRight),
        (TopRight, i.top.min(i.right), top(right(grip())), CursorStyle::ResizeUpRightDownLeft),
        (BottomLeft, i.bottom.min(i.left), bottom(left(grip())), CursorStyle::ResizeUpRightDownLeft),
    ]
    .into_iter()
    .filter(|(_, width, ..)| *width > px(0.))
    .map(|(edge, _, grip, cursor)| {
        crate::titlebar::lift(
            grip.debug_selector(|| format!("resize-{edge:?}"))
                .occlude()
                .cursor(cursor)
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    cx.stop_propagation();
                    w.start_window_resize(edge)
                }),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::quiet;
    use gpui_kit::{Bounds, TestAppContext, Tiling};
    use rokan_app::backend::mock::MockScenario;

    struct Framed(Theme, Point<Pixels>, Anchor, Pixels);
    impl Render for Framed {
        fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let menu = popup(self.1, self.2, self.3, div().w(px(200.)).h(px(100.)).debug_selector(|| "popup".into()), w);
            draw(div().size_full().debug_selector(|| "content".into()).child(menu), &self.0, w)
        }
    }

    #[gpui_kit::test]
    fn resize_edges_follow_tiling(cx: &mut TestAppContext) {
        let core = quiet(MockScenario::FirstRun);
        let theme = Theme::new(&core.settings().theme());
        let (_, cx) = cx.add_window_view(|w, cx| {
            follow(w, cx);
            Framed(theme, Point::default(), Anchor::TopLeft, px(0.))
        });
        cx.simulate_resize(size(px(800.), px(600.)));
        let all = "Top Bottom Left Right TopLeft BottomRight TopRight BottomLeft";
        let tiled = |top, left, right, bottom| Decorations::Client {
            tiling: Tiling { top, left, right, bottom },
        };
        let (none, s) = (px(0.), SHADOW);
        for (decorations, grips, content) in [
            (Decorations::Server, "", (none, none, none, none)),
            (tiled(false, false, false, false), all, (s, s, s, s)),
            (tiled(true, true, false, true), "Right", (none, s, none, none)),
            (tiled(true, false, true, false), "Bottom Left BottomLeft", (none, none, s, s)),
            (tiled(true, true, true, true), "", (none, none, none, none)),
        ] {
            cx.simulate_window_decorations_change(cx.window_handle(), decorations);
            cx.run_until_parked();
            crate::bridge::draw(cx);
            for edge in all.split(' ') {
                let shown = cx.debug_bounds(Box::leak(format!("resize-{edge}").into_boxed_str()));
                assert_eq!(shown.is_some(), grips.split(' ').any(|grip| grip == edge), "{decorations:?}: {edge}");
            }
            let (top, right, bottom, left) = content;
            let expected = Bounds::from_corners(point(left, top), point(px(800.) - right, px(600.) - bottom));
            assert_eq!(cx.debug_bounds("content"), Some(expected), "{decorations:?}");
            cx.update(|w, _| {
                assert_eq!(inner_size(w), expected.size);
                let corners = corners(w);
                assert_eq!(corners.top_left == RADIUS, top > none && left > none);
                assert_eq!(corners.bottom_right == RADIUS, bottom > none && right > none);
            });
        }
        core.shutdown();
    }

    #[gpui_kit::test]
    fn popups_stay_inside_the_frame(cx: &mut TestAppContext) {
        let core = quiet(MockScenario::FirstRun);
        let theme = Theme::new(&core.settings().theme());
        let (view, cx) = cx.add_window_view(|w, cx| {
            follow(w, cx);
            Framed(theme, Point::default(), Anchor::TopLeft, px(0.))
        });
        cx.simulate_resize(size(px(800.), px(600.)));
        let framed = Decorations::Client { tiling: Tiling::default() };
        let tiled = Decorations::Client { tiling: Tiling::tiled() };
        let (left, right) = (Anchor::TopLeft, Anchor::TopRight);
        for (decorations, corner, margin, at, shown) in [
            (framed, left, 0., (300., 200.), (300., 200.)),
            (framed, left, 0., (584., 484.), (584., 484.)), // just fits
            (framed, left, 0., (590., 490.), (584., 484.)), // over the shadow, inside the window
            (framed, left, 0., (780., 580.), (584., 484.)),
            (framed, left, 8., (780., 580.), (576., 476.)),
            (tiled, left, 0., (590., 490.), (590., 490.)),
            (tiled, left, 0., (780., 580.), (600., 500.)),
            (Decorations::Server, left, 0., (780., 580.), (600., 500.)),
            (Decorations::Server, left, 8., (780., 580.), (592., 492.)),
            (framed, right, 0., (500., 200.), (300., 200.)),
            (framed, right, 0., (790., 490.), (584., 484.)),
            (framed, right, 0., (210., 0.), (16., 16.)),
        ] {
            cx.simulate_window_decorations_change(cx.window_handle(), decorations);
            view.update(cx, |s, cx| {
                (s.1, s.2, s.3) = (point(px(at.0), px(at.1)), corner, px(margin));
                cx.notify()
            });
            crate::bridge::draw(cx);
            let origin = cx.debug_bounds("popup").unwrap().origin;
            assert_eq!(origin, point(px(shown.0), px(shown.1)), "{decorations:?} {corner:?} {margin} {at:?}");
        }
        core.shutdown();
    }

    #[gpui_kit::test]
    fn a_window_grown_by_its_frame_goes_back_once(cx: &mut TestAppContext) {
        let core = quiet(MockScenario::FirstRun);
        let theme = Theme::new(&core.settings().theme());
        let (_, cx) = cx.add_window_view(|w, cx| {
            follow(w, cx);
            Framed(theme, Point::default(), Anchor::TopLeft, px(0.))
        });
        cx.simulate_window_decorations_change(cx.window_handle(), Decorations::Client { tiling: Tiling::default() });
        let now = |cx: &mut gpui_kit::VisualTestContext| cx.update(|w, _| w.window_bounds().get_bounds().size);
        let asked = now(cx);
        let grown = size(asked.width + SHADOW * 2., asked.height + SHADOW * 2.);
        cx.simulate_resize(grown);
        assert_eq!(now(cx), asked);
        cx.simulate_resize(grown); // by the user this time
        assert_eq!(now(cx), grown);
        core.shutdown();
    }
}
