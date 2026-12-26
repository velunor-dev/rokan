//! The interface of the latency monitor. The core decides and words all that it shows; what is here holds the focus,
//! the scroll positions, the point under the pointer and what is typed but not handed over.
//!
//! What the core reads for a view it reads while the view shows. A `Claim` lives in the state of the drawn view, so it
//! ends with a collapse, another tab or page and a lock, and it pauses while the window is hidden. A view that gets
//! another place in the window has a new `Claim` before the old one ends, so the core is told of the first and the last.
use crate::{
    bridge::Store,
    icons::icon,
    route::{spoken, title},
    shortcuts::OpenRoute,
    theme::{
        Theme,
        ThemeColorName::{self, *},
    },
    ui,
};
use gpui_kit::{App, Context, Div, ElementId, Entity, Global, Window, div, prelude::*, px};
use rokan_app::{app::ModelId, i18n::t, icons::Icon as Glyph, latency::*, route::RouteAction};
use std::{cell::Cell, collections::HashMap, rc::Rc, sync::Arc};
use ui::{ButtonKind, ControlSize, list_nav::ListFocus};

pub(crate) mod chart;
pub(crate) mod form;
pub(crate) mod matrix;
pub(crate) mod mutual;
pub(crate) mod section;
pub(crate) mod shot;
pub(crate) mod widget;

pub(crate) fn writing(core: &rokan_app::app::App) -> bool {
    let latency = core.latency();
    latency.form().is_some_and(|form| form.saving) || latency.mutual().is_some_and(|mutual| mutual.busy)
}

#[derive(Default)]
struct Holders(HashMap<ElementId, Rc<Cell<usize>>>);
impl Global for Holders {}

struct Claim {
    held: bool,
    holders: Rc<Cell<usize>>,
    set: Box<dyn Fn(bool)>,
}
impl Claim {
    fn hold(&mut self, on: bool) {
        if self.held != on {
            self.held = on;
            let before = self.holders.get();
            self.holders.set(if on { before + 1 } else { before - 1 });
            if before == usize::from(!on) {
                (self.set)(on)
            }
        }
    }
}
impl Drop for Claim {
    fn drop(&mut self) {
        self.hold(false)
    }
}

pub(crate) fn hold(id: impl Into<ElementId>, set: impl Fn(bool) + 'static, w: &mut Window, cx: &mut App) {
    let id = id.into();
    w.use_keyed_state(id.clone(), cx, |w, cx| {
        let all = &mut cx.default_global::<Holders>().0;
        all.retain(|_, holders| Rc::strong_count(holders) > 1);
        let holders = all.entry(id).or_default().clone();
        cx.observe_window_visibility(w, |s: &mut Claim, _, w, _| s.hold(w.visibility().is_visible()))
            .detach();
        let mut claim = Claim {
            held: false,
            holders,
            set: Box::new(set),
        };
        claim.hold(w.visibility().is_visible());
        claim
    });
}

fn facts(detail: &LatencyDetail, inset: f32, theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .text_size(px(m.caption))
        .children(detail.note.clone().map(|note| {
            div()
                .px(px(inset))
                .pt(px(m.spacing[1]))
                .pb(px(m.spacing[0]))
                .text_color(theme.color(ui::chart::tone(
                    if detail.note_alert { LatencyTone::Alert } else { LatencyTone::Plain },
                    TextSecondary,
                )))
                .child(note)
        }))
        .child(
            div()
                .debug_selector(|| "latency-facts".into())
                .flex()
                .px(px(inset))
                .pt(px(m.spacing[1]))
                .pb(px(m.spacing[0]))
                .line_height(px(m.spacing[3]))
                .font_features(ui::numeric())
                .children(detail.summary.iter().map(|fact| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(m.count))
                                .text_color(theme.color(TextTertiary))
                                .truncate()
                                .child(fact.label.clone()),
                        )
                        .child(
                            div()
                                .text_color(theme.color(ui::chart::tone(fact.value.tone, TextEmphasis)))
                                .truncate()
                                .child(fact.value.text.clone()),
                        )
                })),
        )
}

fn repair(latency: &Arc<Latency>, host: &str, name: &str, missing: &LatencyMissing, theme: &Theme) -> Option<ui::ButtonFace> {
    let action = missing.action.filter(|_| !missing.installing)?;
    let (latency, connection) = (latency.clone(), host.to_owned());
    let button = ui::button(title(action), ButtonKind::Secondary, ControlSize::Compact)
        .id(format!("latency-repair-{connection}"))
        .on_click(move |_, _, cx| match action {
            RouteAction::Retry => latency.retry(connection.clone()),
            _ => {
                let (latency, connection) = (latency.clone(), connection.clone());
                cx.spawn(async move |_| latency.install_agent(connection).await).detach()
            }
        })
        .build(theme);
    Some(button.spoken(spoken([title(action).as_str(), name]).into()))
}

#[cfg(test)]
mod tests;
