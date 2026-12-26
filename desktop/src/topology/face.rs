//! What a card, the box of a label and a chip of the tray look like. Their edges are shadows as on the board: a border
//! would be rounded to whole pixels of the screen.
use super::*;
use gpui_kit::BoxShadow;

pub(super) const HOST: f32 = 160.;
pub(super) const ADD: f32 = 20.;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Edge {
    Plain,
    Chosen,
    Target,
    Tone(Hsla),
}

pub(crate) fn outline(edge: Edge, theme: &Theme) -> BoxShadow {
    let m = &theme.metrics;
    let (ink, width) = match edge {
        Edge::Plain => {
            let share = theme.elevation.raised.edge as f32;
            (
                Hsla {
                    a: share,
                    ..theme.color(Separator)
                },
                m.separator,
            )
        }
        Edge::Chosen | Edge::Target => (theme.color(TextEmphasis), m.accent_line * 0.75),
        Edge::Tone(ink) => (ink, m.separator),
    };
    BoxShadow::new(px(0.), px(0.), ink).spread_radius(px(width)).inset()
}

pub(crate) fn face<E: Styled>(element: E, edge: Edge, raised: bool, theme: &Theme) -> E {
    let m = &theme.metrics;
    let shade = |share: f32| theme.color(Terminal).opacity(share);
    let mut shadows = vec![outline(edge, theme)];
    if raised {
        shadows.push(BoxShadow::new(px(0.), px(2. * m.scale), shade(0.24)).blur_radius(px(6. * m.scale)));
        if edge == Edge::Plain {
            shadows.push(BoxShadow::new(px(0.), px(0.), shade(0.75)).spread_radius(px(m.separator / 2.)))
        }
    }
    element.bg(theme.color(ground(edge))).shadow(shadows)
}

fn ground(edge: Edge) -> crate::theme::ThemeColorName {
    if edge == Edge::Chosen { SelectionRow } else { PanelRaised }
}

pub(super) fn picture(host: &TopologyHost, size: f32, theme: &Theme) -> gpui_kit::Svg {
    let known = host.os.as_deref().and_then(|os| logo(os, px(size), theme));
    known.unwrap_or_else(|| icon(Glyph::TerminalWindow, px(size), theme.color(Icon)).flex_none())
}

pub(super) fn status(host: &TopologyHost, theme: &Theme) -> impl IntoElement + Styled {
    ui::status_dot("status", if host.connected { ui::Status::Ok } else { ui::Status::Offline }, theme)
}

pub(super) fn emblem(host: &TopologyHost, edge: Edge, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let ring = m.accent_line;
    div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(m.h28))
        .rounded(px(m.radius))
        .bg(theme.color(if edge == Edge::Chosen { SelectionSegment } else { Control }))
        .child(picture(host, m.icon, theme))
        .child(
            div()
                .absolute()
                .right(px(-3. * m.scale - ring))
                .bottom(px(-3. * m.scale - ring))
                .p(px(ring))
                .rounded_full()
                .bg(theme.color(ground(edge)))
                .child(status(host, theme)),
        )
}

pub(super) fn add(theme: &Theme) -> Div {
    let m = &theme.metrics;
    let ring = BoxShadow::new(px(0.), px(0.), theme.color(Background)).spread_radius(px(3. * m.scale));
    div()
        .flex()
        .items_center()
        .justify_center()
        .size(px(ADD * m.scale))
        .rounded_full()
        .bg(theme.color(ButtonPrimary))
        .shadow(vec![ring])
        .child(icon(Glyph::Plus, px(m.caption), theme.color(Background)))
}
