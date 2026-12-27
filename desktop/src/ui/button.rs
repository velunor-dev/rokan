//! `help` and `with_help` give a button a tooltip through the shared `Hover` child, and none while it is disabled;
//! `with_help` reads the control's disabled state when called, so it comes after `disabled`.
//! A toggle (`on` called) reports its selected state either way, like the native isSelected trait; a plain button reports none.
//! `pressed` gives a custom control the same press feedback as `ButtonFace`; press motion is reachable only through ui.
//! In a dialog Enter means its default reply, except on a control that has the focus and never accepts: secondary and text
//! buttons, icon buttons and `control`s take it themselves. `own_enter` adds another button to them, and `no_return` takes
//! one out and keeps Enter from pressing it: a secondary button that accepts something needs that.
use super::tooltip::{Hover, Tip};
use super::*;
use gpui_kit::ClickEvent;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ControlSize {
    Regular,
    Compact,
}
impl ControlSize {
    pub fn height(self, t: &Theme) -> f32 {
        match self {
            Self::Regular => t.metrics.h32,
            Self::Compact => t.metrics.h24,
        }
    }
    pub fn font(self, t: &Theme) -> f32 {
        match self {
            Self::Regular => t.metrics.body,
            Self::Compact => t.metrics.caption,
        }
    }
    pub fn glyph(self, t: &Theme) -> f32 {
        match self {
            Self::Regular => t.metrics.icon,
            Self::Compact => t.metrics.icon_small,
        }
    }
    pub fn padding(self, t: &Theme) -> f32 {
        t.metrics.spacing[if self == Self::Regular { 2 } else { 1 }]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Accent,
    Secondary,
    Text,
    DangerText,
    Danger,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ButtonState {
    #[default]
    Normal,
    Hover,
    Pressed,
    Disabled,
    Focused,
}

pub(super) type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
pub struct Button {
    label: SharedString,
    id: ElementId,
    kind: ButtonKind,
    size: ControlSize,
    state: ButtonState,
    glyph: Option<Glyph>,
    on: Option<bool>,
    expanded: Option<bool>,
    help: Option<SharedString>,
    blocked: Option<SharedString>,
    click: Option<Click>,
    enter: bool,
    busy: bool,
    truncate: bool,
}
pub fn button(label: impl Into<SharedString>, kind: ButtonKind, size: ControlSize) -> Button {
    let label = label.into();
    Button {
        id: label.clone().into(),
        label,
        kind,
        size,
        state: ButtonState::Normal,
        glyph: None,
        on: None,
        expanded: None,
        help: None,
        blocked: None,
        click: None,
        enter: matches!(kind, ButtonKind::Secondary | ButtonKind::Text),
        busy: false,
        truncate: false,
    }
}
impl FluentBuilder for Button {}
impl Button {
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }
    pub fn icon(mut self, glyph: Glyph) -> Self {
        self.glyph = Some(glyph);
        self
    }
    pub fn state(mut self, state: ButtonState) -> Self {
        self.state = state;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        if disabled {
            self.state = ButtonState::Disabled;
        }
        self
    }
    pub(crate) fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }
    pub fn on(mut self, on: bool) -> Self {
        self.on = Some(on);
        self
    }
    pub fn expanded(mut self, open: bool) -> Self {
        self.expanded = Some(open);
        self.glyph = None;
        self
    }
    pub(crate) fn blocked(mut self, reason: SharedString) -> Self {
        self.state = ButtonState::Disabled;
        self.blocked = Some(reason);
        self
    }
    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }
    pub(crate) fn own_enter(mut self) -> Self {
        self.enter = true;
        self
    }
    pub(crate) fn no_return(mut self) -> Self {
        self.enter = false;
        if let Some(click) = self.click.take() {
            self = self.on_click(move |e, w, cx| {
                if !matches!(e,ClickEvent::Keyboard(k) if matches!(k.button,gpui_kit::KeyboardButton::Enter)) {
                    click(e, w, cx)
                }
            })
        }
        self
    }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Box::new(f));
        self
    }
    #[allow(clippy::disallowed_methods)]
    pub fn build(self, t: &Theme) -> ButtonFace {
        use ButtonKind::*;
        let m = &t.metrics;
        let primary = matches!(self.kind, Primary | Accent);
        let text = matches!(self.kind, Text | DangerText);
        let on = self.on == Some(true);
        let disabled = self.state == ButtonState::Disabled;
        let height = if self.kind == Accent { m.h24 + m.scale } else { self.size.height(t) };
        let (normal, hover, pressed, fg) = match self.kind {
            Primary => (t.color(ButtonPrimary), t.color(TextEmphasis), t.color(TextSelected), t.color(Background)),
            Accent => (
                t.accent,
                gpui_kit::Hsla {
                    l: t.accent.l + 0.05,
                    ..t.accent
                },
                gpui_kit::Hsla {
                    l: t.accent.l - 0.05,
                    ..t.accent
                },
                gpui_kit::white(),
            ),
            Secondary | Danger => (
                t.color(Control),
                t.color(HoverButton),
                t.color(PanelRaised),
                t.color(if self.kind == Danger { TextAlert } else { TextEmphasis }),
            ),
            Text | DangerText => (
                gpui_kit::transparent_black(),
                t.color(HoverRow),
                t.color(HoverRow),
                t.color(if self.kind == DangerText { TextAlert } else { TextSecondary }),
            ),
        };
        let fill = if on && self.state != ButtonState::Pressed {
            t.color(SelectionSegment)
        } else {
            match self.state {
                ButtonState::Hover => hover,
                ButtonState::Pressed => pressed,
                _ => normal,
            }
        };
        let ink = if on {
            t.color(StatusInfo)
        } else if self.kind == Text && matches!(self.state, ButtonState::Hover | ButtonState::Pressed) {
            t.color(TextEmphasis)
        } else {
            fg
        };
        let feedback = !on && self.state == ButtonState::Normal;
        let b = base::Button::new(self.id.clone())
            .when(self.enter, own_enter)
            .accessibility_label(self.label.clone())
            .disabled(disabled)
            .selected(on)
            .when_some(self.on, |e, on| e.aria_selected(on))
            .when_some(self.expanded, |e, open| e.aria_expanded(open))
            .h(px(height))
            .flex_none()
            .px(px(self.size.padding(t)))
            .gap(px(m.spacing[0]))
            .rounded(px(m.radius))
            .bg(fill)
            .text_size(px(self.size.font(t)))
            .line_height(gpui_kit::relative(ROW_LINE))
            .text_color(ink)
            .font_weight(if primary { SEMIBOLD } else { MEDIUM })
            .when(!text && self.kind != Accent && self.state != ButtonState::Pressed, |e| {
                raised(e, t, primary, on)
            })
            .hover(|s| s.text_color(if self.kind == Text && !on { t.color(TextEmphasis) } else { ink }))
            .active(|s| if feedback { s.shadow(vec![]) } else { s.bg(pressed).shadow(vec![]) })
            .when(disabled, |e| e.opacity(t.metrics.disabled_opacity))
            .when_some(self.blocked.clone(), |e, reason| {
                e.aria_description(reason.clone()).child(Hover::new(Tip::new(reason, t)))
            })
            .when_some(self.click, |e, f| e.on_click(f))
            .when_some(self.help.filter(|_| !disabled), |e, help| e.child(Hover::new(Tip::new(help, t))))
            .when(self.busy, |e| e.child(spinner(t)))
            .when_some(self.glyph, |e, g| {
                e.child(icon(g, px(self.size.glyph(t)), ink).when(self.truncate, |icon| icon.flex_none()))
            })
            .when_some(self.expanded, |e, open| e.child(caret(open, self.size.glyph(t), ink, t)));
        let b = if self.truncate {
            b.flex_initial().min_w_0().child(div().min_w_0().truncate().child(self.label))
        } else {
            b.child(self.label)
        };
        ButtonFace {
            blocked: self.blocked,
            button: Outlined::new(b, self.id, base::Button::track_focus, self.state, m.radius, t),
            initial: false,
            normal: fill,
            motion: t.motion,
            height,
            hover: feedback.then_some((hover, pressed)),
        }
    }
}

#[derive(IntoElement)]
pub struct ButtonFace {
    blocked: Option<SharedString>,
    button: Outlined<base::Button>,
    initial: bool,
    normal: gpui_kit::Hsla,
    motion: rokan_app::theme::MotionTokens,
    height: f32,
    hover: Option<(gpui_kit::Hsla, gpui_kit::Hsla)>,
}
impl ButtonFace {
    pub(crate) fn description(mut self, text: impl Into<SharedString>) -> Self {
        let mut text = text.into();
        if let Some(reason) = &self.blocked {
            text = format!("{text}, {reason}").into()
        }
        self.button.control = self.button.control.aria_description(text);
        self
    }

    pub(crate) fn trigger(self, t: &Theme) -> base::Button {
        let button = focus_ring(self.button.control, t);
        match self.hover {
            Some((hover, _)) => hover_fill(button, hover, None, t),
            None => button,
        }
    }
    pub(crate) fn initial(mut self) -> Self {
        self.initial = true;
        self
    }
    pub(crate) fn spoken(mut self, label: SharedString) -> Self {
        self.button.control = self.button.control.accessibility_label(label);
        self
    }
    pub(crate) fn sample(mut self) -> Self {
        self.button = self.button.sample();
        self
    }
    pub(crate) fn rove(mut self, selected: bool, focus: &list_nav::ListFocus) -> Self {
        self.button = self.button.rove(selected, focus.row());
        self
    }
}

impl Styled for ButtonFace {
    fn style(&mut self) -> &mut gpui_kit::StyleRefinement {
        self.button.style()
    }
}
impl RenderOnce for ButtonFace {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut button = self.button;
        if self.initial {
            let focus = button.focus(w, cx);
            button.control = button
                .control
                .children(claim_focus(focus.clone(), true, true, move |w, cx| focus.focus(w, cx), cx));
        }
        let held;
        (button.control, held) = motion::press(button.control, button.id.clone(), self.motion, false, self.height, w, cx);
        let Some((hover, pressed)) = self.hover else { return button };
        let id = ElementId::NamedChild(button.id.clone().into(), "hover".into());
        let hovering = w.use_keyed_state(id.clone(), cx, |_, _| false);
        let target = if held {
            pressed
        } else if *hovering.read(cx) {
            hover
        } else {
            self.normal
        };
        let fill = motion::feedback(id, target, self.motion.instant, self.motion, w, cx);
        button.control = button.control.bg(fill).on_hover(move |over, _, cx| {
            if hovering.read(cx) != over {
                hovering.update(cx, |state, cx| {
                    *state = *over;
                    cx.notify()
                });
            }
        });
        button
    }
}

pub fn with_help(control: base::Button, help: impl Into<SharedString>, t: &Theme) -> base::Button {
    if control.is_disabled() {
        return control;
    }
    control.child(Hover::new(Tip::new(help.into(), t)))
}

pub fn pressed(control: base::Button, id: impl Into<ElementId>, height: f32, t: &Theme) -> impl IntoElement {
    motion::ToolbarButton {
        button: control,
        id: id.into(),
        motion: t.motion,
        height,
        icon: false,
    }
}

#[allow(clippy::disallowed_methods)]
pub fn control(id: impl Into<ElementId>, label: impl Into<SharedString>, t: &Theme) -> base::Button {
    focus_ring(own_enter(base::Button::new(id).accessibility_label(label)), t)
}

pub enum ActionState {
    Idle,
    Busy(Duration),
    Success,
    Error(SharedString),
}
pub fn action_button(mut button: Button, state: ActionState, t: &Theme) -> gpui_kit::Div {
    let mut row = div().flex().items_center().gap(px(t.metrics.spacing[1]));
    match state {
        ActionState::Busy(elapsed) => {
            button = button.disabled(true);
            button.busy = elapsed >= Duration::from_millis(300);
            if button.busy {
                button.glyph = None;
            }
        }
        ActionState::Success => button = button.icon(Glyph::Check),
        ActionState::Error(reason) => row = row.child(div().text_color(t.color(StatusAlert)).text_size(px(t.metrics.caption)).child(reason)),
        ActionState::Idle => {}
    }
    row.child(button.build(t))
}
#[cfg(test)]
mod tests {
    use super::super::tests::*;
    fn controls(s: &Fixture, cx: &mut Context<Fixture>) -> Div {
        div()
            .child(
                button("Save", ButtonKind::Primary, ControlSize::Regular)
                    .on_click(cx.listener(|s, _, _, _| s.events.push(1)))
                    .build(&s.theme),
            )
            .child(
                button("Disabled", ButtonKind::Secondary, ControlSize::Regular)
                    .disabled(true)
                    .on_click(cx.listener(|s, _, _, _| s.events.push(2)))
                    .build(&s.theme),
            )
            .child(toggle("Notify", false, ButtonState::Normal, &s.theme))
            .child(text_input(&s.input, &s.theme).build())
    }
    #[gpui_kit::test]
    fn button_click_fires_unless_disabled(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, controls);
        for id in ["Save", "Disabled"] {
            click(cx, id);
        }
        s.read_with(cx, |s, _| assert_eq!(s.events, [1]));
    }
    #[gpui_kit::test]
    fn keyboard_activates_and_names_controls(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, controls);
        for name in ["Save", "Notify", "Name"] {
            key(cx, "tab");
            cx.update(|w, _| assert_eq!(w.find_by_label(name).focused(), Some(true), "{name}"));
            if name == "Save" {
                key(cx, "space");
                key(cx, "enter");
            }
        }
        s.read_with(cx, |s, _| assert_eq!(s.events, [1, 1]));
    }
    #[gpui_kit::test]
    fn controls_follow_metrics_scale(cx: &mut TestAppContext) {
        for scale in [80, 100, 150] {
            let (s, cx) = fixture(cx, scale, controls);
            cx.simulate_scale_factor_change(1.);
            draw(cx);
            let (height, dpi) = cx.update(|w, _| (w.find("Save").bounds().size.height, w.scale_factor()));
            let font = s.read_with(cx, |s, _| {
                button("Save", ButtonKind::Primary, ControlSize::Regular)
                    .build(&s.theme)
                    .text_style()
                    .font_size
                    .unwrap()
            });
            let factor = scale as f32 / 100.;
            assert_eq!((height * dpi, font), (px((32. * factor).round()), px(13. * factor).into()));
        }
    }
}
