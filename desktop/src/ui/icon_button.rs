//! The one icon-only button. `build` gives it the outer focus ring (`Outlined`, which owns its focus handle), the label,
//! a tooltip showing the label unless `help` overrides it, selection, the disabled look, the badge and, with `press`, the
//! toolbar press scale. A menu owns its trigger's focus and press, so `trigger` rings the button with `focus_ring` instead.
//! `IconLook` is the hover treatment: `Row` fills with HoverRow and brightens the glyph,
//! `Tool` fills with HoverButton even when selected, `Bare` has no fill. Unboxed, like the native IconButton, it is only as
//! wide as its glyph. The size sets the glyph, the square and its corner radius; `frame` keeps the glyph and replaces the
//! other two, for the toolbars whose squares differ, and the press scale and ring follow it. A `caption` sits beside the
//! glyph, for the one button that shows its name when there is room, and takes the text press scale.
//! Hover, its fill, the brightened glyph and the tooltip all come from one `Hover` child (see tooltip.rs); a disabled
//! button has none. `on_click` changes the builder's type, as the handler stays unboxed until the button is built.
//! A click that copies shows a check mark in place of the glyph (see toast.rs), so `build` leaves the marks and the click
//! to the render, which knows the button by its focus handle; a menu's `trigger` never copies and takes them at once.
//! A panel toggle reports its open panel as selected, like the native PanelToggle.
//! `busy` disables the button and turns a spinner in place of the glyph. A disabled button has no tooltip of its own, so
//! `corner_action` gives the whole pair the button's help while it is disabled.
//! `corner_action` floats a small round button over the outer top right corner of another one, shown while the pair is
//! hovered or either has keyboard focus. The pair is grown to hold the corner, so moving onto it keeps the pair hovered.
//! `row_actions` hides a row's actions until RowHover is pointed at, the row is selected or one of them has keyboard focus.
//! GPUI scopes component state by type as well as parent id. The hitbox and its consumers are
//! variants of HoverPart under the same row, so they read the same pointer state.
use super::tooltip::{Hover, Tip};
use super::*;
use crate::theme::ThemeColorName;
use gpui_kit::{ClickEvent, Interactivity, StyleRefinement};
use rokan_app::i18n::label;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IconButtonSize {
    Toolbar,
    Inline,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum IconLook {
    #[default]
    Row,
    Tool,
    Bare,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PanelEdge {
    Left,
    Bottom,
    Right,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Glyph(Glyph),
    Busy,
    Panel(PanelEdge, Option<bool>),
}

type Click = fn(&ClickEvent, &mut Window, &mut App);

pub struct IconButton<F = Click> {
    spec: Spec,
    click: Option<F>,
}

struct Spec {
    id: ElementId,
    label: SharedString,
    help: Option<SharedString>,
    mark: Mark,
    caption: Option<SharedString>,
    size: IconButtonSize,
    frame: Option<(f32, f32)>,
    look: IconLook,
    ink: ThemeColorName,
    state: ButtonState,
    selected: Option<bool>,
    badge: bool,
    boxed: bool,
    press: bool,
    animate: bool,
}

pub fn icon_button(label: impl Into<SharedString>, glyph: Glyph, size: IconButtonSize) -> IconButton {
    let label = label.into();
    IconButton {
        spec: Spec {
            id: label.clone().into(),
            label,
            help: None,
            mark: Mark::Glyph(glyph),
            caption: None,
            size,
            frame: None,
            look: IconLook::Row,
            ink: Icon,
            state: ButtonState::Normal,
            selected: None,
            badge: false,
            boxed: true,
            press: false,
            animate: false,
        },
        click: None,
    }
}

pub fn tool_button(id: &'static str, key: &str, glyph: Glyph, side: f32, t: &Theme) -> IconButton {
    icon_button(rokan_app::i18n::t(key), glyph, IconButtonSize::Inline)
        .id(id)
        .frame(side, t.metrics.radius)
        .look(IconLook::Tool)
}

pub fn panel_toggle(edge: PanelEdge, open: Option<bool>) -> IconButton {
    let key = match edge {
        PanelEdge::Left => "ui-panel-left",
        PanelEdge::Bottom => "ui-panel-bottom",
        PanelEdge::Right => "ui-panel-right",
    };
    let mut b = icon_button(label(key.into()), Glyph::Sidebar, IconButtonSize::Toolbar)
        .look(IconLook::Bare)
        .disabled(open.is_none());
    b.spec.mark = Mark::Panel(edge, open);
    b
}

impl<F> FluentBuilder for IconButton<F> {}
impl<F: Fn(&ClickEvent, &mut Window, &mut App) + 'static> IconButton<F> {
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.spec.id = id.into();
        self
    }
    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.spec.help = Some(help.into());
        self
    }
    pub fn caption(mut self, caption: impl Into<SharedString>) -> Self {
        self.spec.caption = Some(caption.into());
        self
    }
    pub fn frame(mut self, side: f32, radius: f32) -> Self {
        self.spec.frame = Some((side, radius));
        self
    }
    pub fn look(mut self, look: IconLook) -> Self {
        self.spec.look = look;
        self
    }
    pub fn ink(mut self, ink: ThemeColorName) -> Self {
        self.spec.ink = ink;
        self
    }
    pub fn state(mut self, state: ButtonState) -> Self {
        self.spec.state = state;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        if disabled {
            self.spec.state = ButtonState::Disabled;
        }
        self
    }
    pub fn busy(mut self, busy: bool) -> Self {
        if busy {
            self.spec.mark = Mark::Busy;
        }
        self.disabled(busy)
    }
    pub fn selected(mut self, selected: bool) -> Self {
        self.spec.selected = Some(selected);
        self
    }
    pub fn badge(mut self, badge: bool) -> Self {
        self.spec.badge = badge;
        self
    }
    pub fn unboxed(mut self) -> Self {
        self.spec.boxed = false;
        self
    }
    pub fn press(mut self) -> Self {
        self.spec.press = true;
        self
    }
    pub fn animate_icon(mut self) -> Self {
        self.spec.animate = true;
        self
    }
    pub fn on_click<G: Fn(&ClickEvent, &mut Window, &mut App) + 'static>(self, f: G) -> IconButton<G> {
        IconButton {
            spec: self.spec,
            click: Some(f),
        }
    }

    pub fn build(self, t: &Theme) -> IconFace {
        let IconButton { spec, click } = self;
        let (id, state, glyph_only) = (spec.id.clone(), spec.state, spec.caption.is_none());
        let (side, radius) = spec.square(t);
        let press = spec.press.then_some((t.motion, side, glyph_only));
        let (button, marks) = spec.face(t);
        IconFace {
            press,
            button: Outlined::new(own_enter(button), id, base::Button::track_focus, state, radius, t),
            marks,
            click: click.map(|f| Box::new(f) as _),
        }
    }

    pub fn trigger(self, t: &Theme) -> base::Button {
        let (button, marks) = self.spec.face(t);
        focus_ring(marks.place(button, false).when_some(self.click, |b, f| b.on_click(f)), t)
    }
}

struct Marks {
    hover: Option<Hover>,
    glyph: Option<gpui_kit::Svg>,
    animated: Option<AnimatedIcon>,
    lit: Option<gpui_kit::Hsla>,
    check: (f32, gpui_kit::Hsla),
    rest: Vec<gpui_kit::AnyElement>,
}
impl Marks {
    fn place(self, button: base::Button, copied: bool) -> base::Button {
        let (mut hover, mut glyph) = (self.hover, self.glyph);
        if copied {
            let (size, ink) = self.check;
            glyph = Some(icon(Glyph::Check, px(size), ink));
        } else if let Some(lit) = self.lit
            && let Some(glyph) = glyph.take()
        {
            hover = hover.map(|hover| hover.glyph(glyph, lit));
        }
        button
            .children(hover)
            .children(glyph)
            .when_some(self.animated.filter(|_| !copied), |b, act| b.child(RowHover).child(HoverPart::Icon(act)))
            .children(self.rest)
            .when(copied, |b| b.child(toast::Status::new("copied", rokan_app::i18n::t("ui-ai-copied"))))
    }
}

impl Spec {
    #[allow(clippy::disallowed_methods)]
    fn face(self, t: &Theme) -> (base::Button, Marks) {
        let s = self;
        let m = &t.metrics;
        let (side, radius) = s.square(t);
        let disabled = s.state == ButtonState::Disabled;
        let selected = s.selected == Some(true);
        let ink = t.color(if disabled {
            TextDisabled
        } else if selected {
            TextEmphasis
        } else {
            s.ink
        });
        let glyph = if s.size == IconButtonSize::Inline || s.mark == Mark::Glyph(Glyph::X) {
            m.icon_small
        } else {
            m.icon
        };
        let fill = match s.look {
            IconLook::Row if !selected => Some(HoverRow),
            IconLook::Tool => Some(HoverButton),
            _ => None,
        };
        let (svg, panel, open) = match s.mark {
            Mark::Glyph(_) if s.animate && !disabled => (None, None, None),
            Mark::Glyph(g) => (Some(icon(g, px(glyph), ink)), None, None),
            Mark::Busy => (None, Some(spinner(t).into_any_element()), None),
            Mark::Panel(edge, open) => (None, Some(panel_mark(edge, open, t)), open),
        };
        let hover = (!disabled).then(|| {
            let hover = Hover::new(Tip::new(s.help.unwrap_or_else(|| s.label.clone()), t)).forced(matches!(s.state, ButtonState::Hover | ButtonState::Pressed));
            match fill {
                Some(fill) => hover.fill(t.color(fill), radius),
                None => hover,
            }
        });
        let badge = s.badge.then(|| {
            div()
                .rounded_full()
                .bg(t.color(StatusAlert))
                .size(px(m.radius))
                .absolute()
                .top(px(m.radius))
                .right(px(m.radius))
                .shadow(vec![
                    gpui_kit::BoxShadow::new(px(0.), px(0.), t.color(Toolbar)).spread_radius(px(m.accent_line)),
                ])
                .into_any_element()
        });
        let button = base::Button::new(s.id)
            .accessibility_label(s.label)
            .when_some(s.selected, |b, on| b.selected(on))
            .when_some(s.selected.or(open), |b, on| b.aria_selected(on))
            .disabled(disabled)
            .relative()
            .flex_none()
            .size(px(side))
            .when(!s.boxed, |b| b.w(px(glyph)))
            .when(s.caption.is_some(), |b| b.w_auto().gap(px(m.spacing[0])).font_weight(MEDIUM))
            .rounded(px(radius))
            .when(selected, |b| b.bg(t.color(SelectionNav)));
        let lit = (!disabled && s.look == IconLook::Row && !selected && s.caption.is_none()).then(|| t.color(TextEmphasis));
        let marks = Marks {
            hover,
            lit,
            animated: match s.mark {
                Mark::Glyph(g) if s.animate && !disabled => Some(AnimatedIcon {
                    glyph: g,
                    size: glyph,
                    ink,
                    lit,
                }),
                _ => None,
            },
            glyph: svg,
            check: (glyph, t.color(StatusOk)),
            rest: panel.into_iter().chain(s.caption.map(IntoElement::into_any_element)).chain(badge).collect(),
        };
        (button, marks)
    }

    fn square(&self, t: &Theme) -> (f32, f32) {
        let m = &t.metrics;
        self.frame.unwrap_or(match self.size {
            IconButtonSize::Toolbar => (m.h32, m.radius),
            IconButtonSize::Inline => (m.h24, m.radius_mark),
        })
    }
}

fn panel_mark(edge: PanelEdge, open: Option<bool>, t: &Theme) -> gpui_kit::AnyElement {
    let m = &t.metrics;
    let ink = t.color(match open {
        Some(true) => TextEmphasis,
        Some(false) => TextSecondary,
        None => TextDisabled,
    });
    if edge != PanelEdge::Bottom && open != Some(true) {
        return icon(if edge == PanelEdge::Left { Glyph::Sidebar } else { Glyph::SidebarMirror }, px(m.icon), ink).into_any_element();
    }
    let strip = div().absolute().bg(ink);
    let strip = match edge {
        PanelEdge::Left => strip.left_0().h_full().w_1_3(),
        PanelEdge::Right => strip.right_0().h_full().w_1_3(),
        PanelEdge::Bottom if open == Some(true) => strip.bottom_0().w_full().h_1_3(),
        PanelEdge::Bottom => strip.bottom(px(m.icon / 3.)).w_full().h(px(m.separator)),
    };
    div()
        .relative()
        .w(px(m.icon))
        .h(px(m.icon - 2. * m.separator))
        .border(px(m.separator))
        .border_color(ink)
        .rounded(px(m.radius_bar))
        .child(strip)
        .into_any_element()
}

#[derive(IntoElement)]
pub struct IconFace {
    button: Outlined<base::Button>,
    press: Option<(rokan_app::theme::MotionTokens, f32, bool)>,
    marks: Marks,
    click: Option<button::Click>,
}
impl IconFace {
    pub(crate) fn sample(mut self) -> Self {
        self.button = self.button.sample();
        self
    }
}
impl Styled for IconFace {
    fn style(&mut self) -> &mut StyleRefinement {
        self.button.style()
    }
}
impl InteractiveElement for IconFace {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.button.control.interactivity()
    }
}
impl StatefulInteractiveElement for IconFace {}
impl RenderOnce for IconFace {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut button = self.button;
        let mut copied = false;
        if let Some(click) = self.click {
            let focus = button.focus(w, cx);
            copied = toast::checked(&focus, cx);
            button.control = button.control.on_click(toast::copying(focus, w.current_view(), click));
        }
        button.control = self.marks.place(button.control, copied);
        if let Some((motion, side, glyph_only)) = self.press {
            button.control = motion::press(button.control, button.id.clone(), motion, glyph_only, side, w, cx).0;
        }
        button
    }
}

#[derive(IntoElement)]
pub enum HoverPart {
    RowHover,
    Icon(AnimatedIcon),
    Actions(Box<RowActions>),
}
pub use HoverPart::RowHover;

impl RenderOnce for HoverPart {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = w.use_keyed_state("row-pointer", cx, |_, _| false);
        let over = *state.read(cx);
        match self {
            Self::RowHover => div()
                .id("row-hit")
                .absolute()
                .inset_0()
                .on_hover(move |over, _, cx| {
                    state.update(cx, |value, cx| {
                        *value = *over;
                        cx.notify()
                    })
                })
                .into_any_element(),
            Self::Icon(icon) => icon.paint(over, w, cx),
            Self::Actions(cell) => cell.paint(over, w, cx).into_any_element(),
        }
    }
}

pub struct RowActions {
    cell: gpui_kit::Div,
    shown: bool,
    motion: rokan_app::theme::MotionTokens,
    keyboard: bool,
}

pub fn row_actions(cell: gpui_kit::Div, shown: bool, t: &Theme) -> HoverPart {
    HoverPart::Actions(Box::new(RowActions {
        cell,
        shown,
        motion: t.motion,
        keyboard: true,
    }))
}

pub fn hover_actions(cell: gpui_kit::Div, shown: bool, t: &Theme) -> HoverPart {
    HoverPart::Actions(Box::new(RowActions {
        cell,
        shown,
        motion: t.motion,
        keyboard: false,
    }))
}

impl RowActions {
    fn paint(self, over: bool, w: &mut Window, cx: &mut App) -> Folded {
        let mut shown = self.shown;
        let mut cell = self.cell;
        if self.keyboard {
            let scope = w.use_keyed_state("action-focus", cx, |_, cx| cx.focus_handle());
            let focus = scope.read(cx);
            shown |= keyboard_input(w) && focus.contains_focused(w, cx);
            cell = cell.track_focus(focus);
        }
        let m = self.motion;
        let (duration, curve) = if over { (m.row_action, m.enter) } else { (m.press, m.exit) };
        let opacity = base::motion::transition(
            "row-actions",
            f32::from(over || shown),
            motion::policy(if shown { 0. } else { duration }, curve, w),
            w,
            cx,
        );
        let shift = if over { (1. - opacity) * m.offset as f32 } else { 0. };
        let active = (over || shown) && opacity > 0.;
        let cell = cell
            .opacity(opacity)
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(shift > 0., |d| d.ml(px(shift)).mr(px(-shift)))
            .when(!self.keyboard && opacity == 0., |d| d.invisible())
            .when(!active, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_up(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                )
            });
        folded("row-actions", active, cell).keep_tab_stops()
    }
}

#[derive(IntoElement)]
pub struct CornerAction {
    button: IconFace,
    corner: IconFace,
    reach: f32,
    motion: rokan_app::theme::MotionTokens,
    tip: Option<Hover>,
}

pub fn corner_action(button: IconFace, mut corner: IconFace, help: impl Into<SharedString>, t: &Theme) -> CornerAction {
    let m = &t.metrics;
    let tip = button.button.control.is_disabled().then(|| Hover::new(Tip::new(help.into(), t)));
    corner.marks.glyph = corner.marks.glyph.map(|glyph| glyph.size(px(m.icon_small - m.spacing[0])));
    let corner = corner
        .size(px(m.icon))
        .rounded_full()
        .bg(t.color(PanelRaised))
        .border(px(m.separator))
        .border_color(t.color(Border));
    CornerAction {
        button,
        corner,
        reach: m.spacing[0],
        motion: t.motion,
        tip,
    }
}

impl RenderOnce for CornerAction {
    fn render(mut self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let shown = self.button.button.focus(w, cx).is_focused(w) && keyboard_input(w);
        let reach = px(self.reach);

        div()
            .relative()
            .child(RowHover)
            .pt(reach)
            .pr(reach)
            .mt(-reach)
            .mr(-reach)
            .child(self.button)
            .children(self.tip)
            .child(HoverPart::Actions(Box::new(RowActions {
                cell: div().absolute().top_0().right_0().child(self.corner),
                shown,
                keyboard: true,
                motion: self.motion,
            })))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use crate::bridge::{asset_app, quiet};
    use gpui_kit::test::TestWindowExt as _;
    use rokan_app::backend::mock::MockScenario;
    use std::time::Duration;

    fn layer(s: &Fixture, cx: &mut Context<Fixture>) -> Div {
        let t = &s.theme;
        div()
            .p(px(16.))
            .gap(px(12.))
            .child(
                icon_button("Bell", Glyph::Bell, IconButtonSize::Toolbar)
                    .on_click(cx.listener(|s, _, _, _| s.events.push(1)))
                    .build(t),
            )
            .child(icon_button("Find", Glyph::MagnifyingGlass, IconButtonSize::Inline).help("Find ⌘F").build(t))
            .child(
                icon_button("Off", Glyph::Trash, IconButtonSize::Inline)
                    .disabled(true)
                    .on_click(cx.listener(|s, _, _, _| s.events.push(2)))
                    .build(t),
            )
            .child(control("row", "Row", t).child("Row"))
    }

    #[gpui_kit::test]
    fn a_warm_tooltip_moves_to_the_next_button_at_once_and_fades_in(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, layer);
        let m = s.read_with(cx, |s, _| s.theme.motion);
        let hover = |cx: &mut VisualTestContext, name: &'static str| {
            let center = cx.update(|w, _| w.find(name).bounds().center());
            cx.simulate_mouse_move(center, None, Default::default());
            draw(cx);
            draw(cx);
        };
        let tip = |cx: &mut VisualTestContext, text: &'static str| {
            let bounds = cx.debug_bounds(text)?;
            cx.update(|w, _| {
                let bounds = bounds.scale(w.scale_factor());
                w.painted_scene()
                    .quads
                    .iter()
                    .find(|q| q.bounds == bounds)
                    .map(|q| q.background.as_solid().unwrap().a)
            })
        };
        hover(cx, "Bell");
        cx.executor().advance_clock(Duration::from_secs_f64(m.tooltip_delay + 0.01));
        draw(cx);
        draw(cx);
        frame(cx, Duration::from_secs(1));
        assert_eq!(tip(cx, "tooltip: Bell"), Some(1.));
        hover(cx, "Find");
        frame(cx, Duration::from_secs_f64(m.tooltip_fade / 2.));
        let entering = tip(cx, "tooltip: Find ⌘F").expect("a warm tooltip shows without the delay");
        assert!(entering > 0. && entering < 1., "{entering}");
        frame(cx, Duration::from_secs(1));
        assert_eq!(tip(cx, "tooltip: Find ⌘F"), Some(1.));
        cx.simulate_mouse_move(point(px(600.), px(400.)), None, Default::default());
        draw(cx);
        cx.executor().advance_clock(Duration::from_secs_f64(m.tooltip_warmup + 0.1));
        hover(cx, "Bell");
        assert_eq!(tip(cx, "tooltip: Bell"), None);
    }

    #[gpui_kit::test]
    fn tab_rings_icon_buttons_and_controls(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, layer);
        for name in ["Bell", "Find", "row"] {
            key(cx, "tab");
            cx.update(|w, cx| {
                let found = w.find(name);
                assert_eq!(found.focused(), Some(true), "{name}");
                assert!(ringed(w, found.bounds(), &s.read(cx).theme), "no ring on {name}");
            });
        }
        cx.update(|w, _| assert_eq!(w.find_by_label("Row").focused(), Some(true)));
    }

    #[gpui_kit::test]
    fn tooltips_show_label_or_help_and_skip_disabled(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, layer);
        for (name, tip) in [("Bell", Some("Bell")), ("Find", Some("Find ⌘F")), ("Off", None)] {
            cx.simulate_mouse_move(point(px(600.), px(400.)), None, Default::default());
            draw(cx);
            cx.executor().advance_clock(Duration::from_secs(1));
            let center = cx.update(|w, _| w.find(name).bounds().center());
            cx.simulate_mouse_move(center, None, Default::default());
            cx.executor().advance_clock(Duration::from_millis(299));
            draw(cx);
            let selector = format!("tooltip: {}", tip.unwrap_or(name)).leak();
            assert!(cx.debug_bounds(selector).is_none(), "{name} early");
            cx.executor().advance_clock(Duration::from_millis(2));
            draw(cx);
            draw(cx);
            assert_eq!(cx.debug_bounds(selector).is_some(), tip.is_some(), "{name}");
        }
        for name in ["Bell", "Off"] {
            click(cx, name);
        }
        s.read_with(cx, |s, _| assert_eq!(s.events, [1]));
    }

    #[gpui_kit::test]
    fn a_press_hides_the_tooltip_until_the_pointer_leaves(cx: &mut TestAppContext) {
        let (_s, cx) = fixture(cx, 100, layer);
        let bell = cx.update(|w, _| w.find("Bell").bounds());
        let shown = |cx: &mut VisualTestContext, ms| {
            cx.executor().advance_clock(Duration::from_millis(ms));
            draw(cx);
            cx.debug_bounds("tooltip: Bell").is_some()
        };
        cx.simulate_mouse_move(bell.center(), None, Default::default());
        assert!(shown(cx, 301));
        cx.simulate_click(bell.center(), Default::default());
        assert!(!shown(cx, 0));
        cx.simulate_mouse_move(bell.center() + point(px(1.), px(1.)), None, Default::default());
        assert!(!shown(cx, 400), "a press keeps the tooltip away while the pointer stays");
        cx.simulate_mouse_move(point(px(600.), px(400.)), None, Default::default());
        draw(cx);
        cx.simulate_mouse_move(bell.center(), None, Default::default());
        assert!(shown(cx, 301));
    }

    #[gpui_kit::test]
    fn a_disabled_or_removed_button_leaves_no_tooltip_behind(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let state = s.events.last().copied().unwrap_or(0);
            div().p(px(16.)).when(state != 2, |d| {
                d.child(icon_button("Bell", Glyph::Bell, IconButtonSize::Toolbar).disabled(state == 1).build(&s.theme))
            })
        });
        let bell = cx.update(|w, _| w.find("Bell").bounds());
        let m = s.read_with(cx, |s, _| s.theme.motion);
        let shown = |cx: &mut VisualTestContext| cx.debug_bounds("tooltip: Bell").is_some();
        let set = |cx: &mut VisualTestContext, state| {
            s.update(cx, |f, cx| {
                f.events.push(state);
                cx.notify()
            });
            draw(cx);
            shown(cx)
        };
        for gone in [1, 2] {
            for (stage, wait) in [("mid-fade", m.tooltip_fade / 2.), ("shown", 1.)] {
                cx.simulate_mouse_move(bell.center(), None, Default::default());
                cx.executor().advance_clock(Duration::from_secs_f64(m.tooltip_delay + 0.01));
                draw(cx);
                frame(cx, Duration::from_secs_f64(wait));
                assert!(shown(cx), "{gone} {stage}");
                assert!(!set(cx, gone), "state {gone}, {stage}: the tooltip outlived its button");
                frame(cx, Duration::from_secs(1));
                assert!(!shown(cx), "state {gone}, {stage}: the tooltip came back");
                assert!(!set(cx, 0), "state {gone}, {stage}: the remounted button showed the old tooltip at once");
                cx.simulate_mouse_move(point(px(600.), px(400.)), None, Default::default());
                frame(cx, Duration::from_secs(1));
                assert!(!shown(cx), "state {gone}, {stage}: the tooltip came back at the old spot");
            }
        }
    }

    #[gpui_kit::test]
    fn selected_tool_buttons_keep_their_hover_fill(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let tool = |name: &'static str| icon_button(name, Glyph::Broadcast, IconButtonSize::Inline).look(IconLook::Tool);
            div()
                .p(px(16.))
                .gap(px(12.))
                .child(tool("On").selected(true).build(&s.theme))
                .child(tool("Off").build(&s.theme))
        });
        for name in ["On", "Off"] {
            let bounds = cx.update(|w, _| w.find(name).bounds());
            cx.simulate_mouse_move(bounds.center(), None, Default::default());
            frame(cx, std::time::Duration::from_secs(1));
            cx.update(|w, cx| {
                let fill = s.read(cx).theme.color(HoverButton);
                let center = bounds.center().scale(w.scale_factor());
                let quads = &w.painted_scene().quads;
                assert!(
                    quads.iter().any(|q| q.bounds.contains(&center) && q.background.as_solid() == Some(fill)),
                    "{name}"
                );
            });
        }
    }

    #[gpui_kit::test]
    fn pressed_controls_shrink_while_held(cx: &mut TestAppContext) {
        let (_s, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            let h = t.metrics.h24;
            div()
                .p(px(16.))
                .gap(px(12.))
                .child(
                    icon_button("Tap", Glyph::Broadcast, IconButtonSize::Inline)
                        .look(IconLook::Tool)
                        .press()
                        .build(t),
                )
                .child(pressed(control("hold", "Hold", t).h(px(h)).child("Hold"), "hold", h, t))
        });
        for name in ["Tap", "hold"] {
            let rest = cx.update(|w, _| w.find(name).bounds());
            cx.update(|w, cx| w.pointer_down(rest.center(), gpui_kit::MouseButton::Left, cx));
            crate::shot::finish_frames(cx);
            assert!(cx.update(|w, _| w.find(name).bounds()).size.height < rest.size.height, "{name}");
            cx.update(|w, cx| w.pointer_up(rest.center(), gpui_kit::MouseButton::Left, cx));
            crate::shot::finish_frames(cx);
            assert_eq!(cx.update(|w, _| w.find(name).bounds()), rest, "{name}");
        }
    }

    #[gpui_kit::test]
    fn panel_toggles_and_on_buttons_report_selection(cx: &mut TestAppContext) {
        let (_s, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            let text = |name: &'static str| button(name, ButtonKind::Secondary, ControlSize::Regular);
            div()
                .child(panel_toggle(PanelEdge::Left, Some(true)).build(t))
                .child(panel_toggle(PanelEdge::Right, Some(false)).build(t))
                .child(text("Bold").on(true).build(t))
                .child(text("Italic").on(false).build(t))
                .child(text("Plain").build(t))
        });
        cx.simulate_accessibility_activation();
        draw(cx);
        cx.update(|w, _| {
            for (name, selected) in [
                (rokan_app::i18n::label("ui-panel-left".into()), Some(true)),
                (rokan_app::i18n::label("ui-panel-right".into()), Some(false)),
                ("Bold".into(), Some(true)),
                ("Italic".into(), Some(false)),
                ("Plain".into(), None),
            ] {
                assert_eq!(aria(w, &name)["selected"].as_bool(), selected, "{name}");
            }
        });
    }

    #[gpui_kit::test]
    fn icon_act_runs_once_and_stops_with_motion(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, _| {
            div()
                .p(px(16.))
                .child(icon_button("Bell", Glyph::Bell, IconButtonSize::Toolbar).animate_icon().build(&s.theme))
        });
        let at = cx.update(|w, _| w.find("Bell").bounds().center());
        let away = point(px(500.), px(500.));
        let hover = |cx: &mut VisualTestContext, at| {
            cx.simulate_mouse_move(at, None, Default::default());
            draw(cx);
        };
        hover(cx, at);
        frame(cx, Duration::from_millis(90));
        assert!(cx.debug_bounds("icon-layers").is_some());
        hover(cx, away);
        hover(cx, at);
        frame(cx, Duration::from_millis(320));
        assert!(cx.debug_bounds("icon-layers").is_none());
        hover(cx, away);
        hover(cx, at);
        assert!(cx.debug_bounds("icon-layers").is_some());
        cx.update(|_, cx| base::set_reduce_motion_preference(base::ReduceMotionPreference::Reduce, cx));
        draw(cx);
        assert!(cx.debug_bounds("icon-layers").is_none());
    }

    #[gpui_kit::test]
    fn row_actions_slide_in_then_only_fade_out(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            let cell = div().flex().bg(t.color(Control));
            let actions = row_actions(cell.child(icon_button("Open", Glyph::Folder, IconButtonSize::Inline).build(t)), false, t);
            div().p(px(16.)).child(div().id("test-row").child(RowHover).child(actions))
        });
        let x = |cx: &mut VisualTestContext| cx.update(|w, _| w.find("Open").bounds().origin.x);
        let at = cx.update(|w, _| w.find("Open").bounds().center());
        cx.simulate_mouse_move(at, None, Default::default());
        draw(cx);
        let start = x(cx);
        frame(cx, Duration::from_millis(30));
        let mid = x(cx);
        frame(cx, Duration::from_millis(90));
        let end = x(cx);
        assert!(start > mid && mid > end && start - end == px(4.), "{start:?} {mid:?} {end:?}");
        cx.simulate_mouse_move(point(px(400.), px(400.)), None, Default::default());
        draw(cx);
        frame(cx, Duration::from_millis(40));
        assert_eq!(x(cx), end);
    }

    #[gpui_kit::test]
    fn hidden_row_actions_reject_clicks_and_accessibility(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let action = icon_button("Erase", Glyph::Trash, IconButtonSize::Inline)
                .on_click(cx.listener(|s, _, _, _| s.events.push(1)))
                .build(&s.theme);
            div()
                .p(px(16.))
                .child(div().id("row").child(RowHover).child(row_actions(div().flex().child(action), false, &s.theme)))
        });
        cx.simulate_accessibility_activation();
        draw(cx);
        let at = cx.update(|w, _| w.find("Erase").bounds().center());
        cx.simulate_mouse_move(at, None, Default::default());
        draw(cx);
        cx.simulate_click(at, Default::default());
        assert!(s.read_with(cx, |s, _| s.events.is_empty()));
        frame(cx, Duration::from_millis(110));
        cx.update(|w, _| assert_eq!(aria(w, "Erase")["label"], "Erase"));
        cx.simulate_mouse_move(point(px(400.), px(400.)), None, Default::default());
        draw(cx);
        cx.update(|w, _| {
            let tree: serde_json::Value = serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap();
            let nodes = tree["nodes"].as_object().unwrap();
            let (id, _) = nodes.iter().find(|(_, n)| n["aria"]["label"] == "Erase").unwrap();
            assert!(nodes.values().any(|n| n["element_id"] == r#"Name("row-actions")"# && n["children"][0] == *id));
        });
    }

    #[gpui_kit::test]
    fn row_actions_show_while_one_has_keyboard_focus(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            let action = |name: &'static str| icon_button(name, Glyph::Folder, IconButtonSize::Inline).build(t);
            let cell = div().flex().bg(t.color(Control));
            let actions = row_actions(cell.child(action("Open")).child(action("More")), false, t);
            div()
                .p(px(16.))
                .child(control("before", "Before", t).child("Before"))
                .child(div().id("row").child(RowHover).child(actions))
        });
        let shown = |cx: &mut VisualTestContext| {
            cx.update(|w, cx| {
                let fill = s.read(cx).theme.color(Control);
                let center = w.find("More").bounds().center().scale(w.scale_factor());
                w.painted_scene()
                    .quads
                    .iter()
                    .any(|q| q.bounds.contains(&center) && q.background.as_solid() == Some(fill))
            })
        };
        assert!(!shown(cx));
        key(cx, "tab");
        key(cx, "tab");
        cx.update(|w, cx| {
            let open = w.find("Open");
            assert_eq!(open.focused(), Some(true));
            assert!(ringed(w, open.bounds(), &s.read(cx).theme));
        });
        assert!(shown(cx));
        key(cx, "x");
        assert!(shown(cx), "typing leaves the button that has the focus");
    }

    #[test]
    fn icon_buttons_paint_svg_sprites() {
        struct Icons(Theme);
        impl Render for Icons {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let t = &self.0;
                div()
                    .flex()
                    .items_start()
                    .child(icon(Glyph::Folder, px(t.metrics.icon), t.color(Icon)))
                    .child(icon_button("Bell", Glyph::Bell, IconButtonSize::Toolbar).build(t))
                    .child(icon_button("More", Glyph::DotsThree, IconButtonSize::Inline).state(ButtonState::Hover).build(t))
                    .child(icon_button("enabled", Glyph::DotsThree, IconButtonSize::Inline).look(IconLook::Bare).build(t))
                    .child(
                        icon_button("disabled", Glyph::DotsThree, IconButtonSize::Inline)
                            .look(IconLook::Bare)
                            .disabled(true)
                            .build(t),
                    )
                    .child(panel_tab("tab", Choice::new("Files").icon(Glyph::Folder), true, t))
            }
        }
        let core = quiet(MockScenario::Showcase);
        let theme = Theme::new(&core.settings().theme());
        core.shutdown();
        let mut app = asset_app();
        let mut window = app.open_window(|_, _| Icons(theme));
        window.draw();
        for dpi in [1.5, 2.] {
            window.simulate_scale_factor_change(dpi);
            window.draw();
            window.update(|view, w, _| {
                let bounds = w.find("Bell").bounds().scale(w.scale_factor());
                assert_eq!(bounds.size.height, px(32.).scale(dpi));
                let sprite = w
                    .painted_scene()
                    .monochrome_sprites
                    .iter()
                    .find(|s| bounds.contains(&s.bounds.center()))
                    .unwrap();
                assert_eq!(sprite.bounds.size.height, px(view.0.metrics.icon).scale(dpi));
            });
        }
        let bell = window.update(|view, w, _| {
            let sprites = &w.painted_scene().monochrome_sprites;
            let reference = px(view.0.metrics.icon / 2.).scale(w.scale_factor());
            assert!(
                sprites.iter().any(|s| s.bounds.contains(&gpui_kit::point(reference, reference))),
                "the reference icon must render"
            );
            for (name, ink) in [
                ("Bell", view.0.color(Icon)),
                ("More", view.0.color(TextEmphasis)),
                ("tab", view.0.color(TextEmphasis)),
                ("enabled", view.0.color(Icon)),
                ("disabled", view.0.color(TextDisabled)),
            ] {
                let bounds = w.find(name).bounds().scale(w.scale_factor());
                assert!(
                    sprites
                        .iter()
                        .any(|sprite| !sprite.bounds.is_empty() && bounds.contains(&sprite.bounds.center()) && sprite.color == ink),
                    "missing SVG in {name}"
                );
            }
            w.find("Bell").bounds().center()
        });
        window.simulate_mouse_move(bell);
        window.draw();
        window.update(|view, w, _| {
            let center = bell.scale(w.scale_factor());
            assert!(
                w.painted_scene()
                    .monochrome_sprites
                    .iter()
                    .any(|s| s.bounds.contains(&center) && s.color == view.0.color(TextEmphasis))
            );
        });
    }
}
