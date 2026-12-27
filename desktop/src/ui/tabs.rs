//! Mirrors RokanViews/Components/Tabs.swift. Nav, segment and panel strips build their items the same way. Segment
//! controls slide like SegControl; nav and panel strips slide where the call site asks, like `.slidingSelection` on
//! NavTabs and PanelTab, and `sliding(false)` keeps a segment control still where native has no SegControl.
//! `trailing` puts the top bar's overflow button beside the tab list, in the same track, as in TopBar.swift: an outer
//! row carries the block, and a selection among the `hidden` choices selects the button while the track still follows
//! the choice, so a page moving into the overflow menu as the window narrows does not slide.
//! `fitting` picks the tabs that stay when a strip is too narrow: the first tab and the selected one always, then as
//! many of the others as fit, in order; without a selection to keep, a plain prefix. A tab's mark takes part in its
//! width, so the choice holds when a mark appears.
//! At rest the selected item paints its own selection and the strip only hashes its items and font for the track.
//! The track keeps the span it last drew; the strip measures the selected item only when the selection or that hash
//! changes, and while the spring runs it moves the target's fill, shadow and corners onto one block.
use super::*;
use gpui_kit::{Div, Interactivity, StyleRefinement};
use rokan_app::theme::MotionTokens;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabMark {
    Busy,
    Alert,
}
pub struct Choice {
    pub(crate) id: Option<&'static str>,
    pub title: SharedString,
    pub(crate) brief: Option<SharedString>,
    pub(crate) spoken: Option<String>,
    pub(crate) help: Option<String>,
    pub(crate) group: Option<String>,
    pub detail: Option<SharedString>,
    pub enabled: bool,
    pub hovered: bool,
    pub icon: Option<Glyph>,
    pub(crate) titled: bool,
    pub mark: Option<TabMark>,
    pub(crate) status: Option<Status>,
}
impl Choice {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            id: None,
            title: title.into(),
            brief: None,
            spoken: None,
            help: None,
            group: None,
            detail: None,
            icon: None,
            titled: true,
            mark: None,
            status: None,
            enabled: true,
            hovered: false,
        }
    }
    pub fn brief(mut self, brief: impl Into<SharedString>) -> Self {
        self.brief = Some(brief.into());
        self
    }
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }
    pub(crate) fn group(mut self, name: Option<String>) -> Self {
        self.group = name;
        self
    }
    pub fn icon(mut self, glyph: Glyph) -> Self {
        self.icon = Some(glyph);
        self
    }
    pub fn mark(mut self, mark: TabMark) -> Self {
        self.mark = Some(mark);
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.enabled = !disabled;
        self
    }
    pub fn width(&self, selected: bool, t: &Theme, w: &Window) -> f32 {
        extent(self, t).width(selected, w)
    }
}
fn extent(c: &Choice, t: &Theme) -> Extent {
    let m = &t.metrics;
    let mark = c.mark.map_or(0., |mark| {
        let size = match mark {
            TabMark::Busy => m.icon_small,
            TabMark::Alert => m.spacing[1],
        };
        size + m.accent_line + m.spacing[0]
    });
    Extent {
        fixed: mark
            + if c.icon.is_some() { m.icon_small } else { 0. }
            + if c.icon.is_some() && c.titled { m.spacing[0] } else { 0. }
            + if c.detail.is_some() { m.spacing[0] } else { 0. },
        bold: true,
        texts: [c.titled.then(|| (c.title.clone(), m.body)), c.detail.clone().map(|d| (d, m.caption))],
    }
}
pub fn fitting(widths: &[f32], gap: f32, more: f32, room: f32, selected: Option<usize>) -> Vec<usize> {
    let count = widths.len();
    if widths.iter().map(|w| w + gap).sum::<f32>() - gap <= room {
        return (0..count).collect();
    }
    let kept = |n: usize| match selected {
        Some(s) if s >= n => (0..n - 1).chain([s]).collect(),
        _ => (0..n).collect::<Vec<_>>(),
    };
    let least = selected.map_or(0, |s| 1 + usize::from(s > 0));
    (least..count)
        .rev()
        .map(kept)
        .find(|shown| shown.iter().map(|i| widths[*i] + gap).sum::<f32>() + more <= room)
        .unwrap_or_else(|| kept(least))
}

#[derive(Clone, Copy)]
enum Look {
    Fill { top: f32, height: f32 },
    Underline { height: f32 },
}
struct Extent {
    fixed: f32,
    bold: bool,
    texts: [Option<(SharedString, f32)>; 2],
}
impl Extent {
    fn width(&self, selected: bool, w: &Window) -> f32 {
        self.fixed
            + self
                .texts
                .iter()
                .flatten()
                .map(|(text, size)| {
                    let mut run = w.text_style().to_run(text.len());
                    if self.bold && selected {
                        run.font.weight = SEMIBOLD
                    }
                    f32::from(w.text_system().shape_line(text.clone(), px(*size), &[run], None).width.ceil())
                })
                .sum::<f32>()
    }
}
impl Hash for Extent {
    fn hash<H: Hasher>(&self, h: &mut H) {
        (self.fixed.to_bits(), self.bold).hash(h);
        for (text, size) in self.texts.iter().flatten() {
            (text, size.to_bits()).hash(h)
        }
    }
}
struct More {
    width: f32,
    hidden: usize,
    menu: ActionMenu,
}

#[derive(IntoElement)]
pub struct Strip {
    id: ElementId,
    bar: base::Tabs,
    items: Vec<(base::Tab, Extent)>,
    more: Option<More>,
    selected: usize,
    lead: f32,
    gap: f32,
    look: Look,
    motion: MotionTokens,
    sliding: bool,
}
impl Strip {
    pub fn sliding(mut self, on: bool) -> Self {
        self.sliding = on;
        self
    }
    pub fn tab_stop(mut self, tab_stop: bool) -> Self {
        self.bar = self.bar.tab_stop(tab_stop);
        self
    }
    pub(crate) fn trailing(mut self, width: f32, hidden: usize, menu: ActionMenu) -> Self {
        self.more = Some(More { width, hidden, menu });
        self
    }
}
impl Styled for Strip {
    fn style(&mut self) -> &mut StyleRefinement {
        self.bar.style()
    }
}
impl InteractiveElement for Strip {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.bar.interactivity()
    }
}
impl StatefulInteractiveElement for Strip {}
impl RenderOnce for Strip {
    #[allow(clippy::disallowed_methods)]
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            bar,
            mut items,
            mut more,
            selected,
            lead,
            gap,
            look,
            motion,
            sliding,
        } = self;
        let shown = items.len();
        let count = shown + more.as_ref().map_or(0, |m| m.hidden);
        let index = selected.min(shown);
        let block = sliding
            .then(|| {
                let mut layout = DefaultHasher::new();
                w.text_style().font_family.hash(&mut layout);
                (lead.to_bits(), gap.to_bits(), more.as_ref().map(|m| m.width.to_bits()), shown).hash(&mut layout);
                items.iter().for_each(|(_, e)| e.hash(&mut layout));
                let span = |w: &Window| {
                    let width = |i: usize| {
                        items
                            .get(i)
                            .map_or_else(|| more.as_ref().map_or(0., |m| m.width), |(_, e)| e.width(i == index, w))
                    };
                    [lead + (0..index).map(|i| width(i) + gap).sum::<f32>(), width(index)]
                };
                super::motion::selection(&id, (selected < count).then_some(selected), layout.finish(), motion, w, cx, span)
            })
            .flatten()
            .map(|[x, width]| {
                let target = match items.get_mut(index) {
                    Some((tab, _)) => tab.style(),
                    None => more.as_mut().unwrap().menu.trigger.style(),
                };
                let mut block = div().debug_selector(|| "selection-slide".into()).absolute().left(px(x)).w(px(width));
                let paint = block.style();
                match look {
                    Look::Fill { top, height } => {
                        paint.background = target.background.replace(gpui_kit::transparent_black().into());
                        paint.box_shadow = target.box_shadow.replace(Vec::new());
                        paint.corner_radii = target.corner_radii.clone();
                        block.top(px(top)).h(px(height))
                    }
                    Look::Underline { height } => {
                        paint.background = target.border_color.replace(gpui_kit::transparent_black()).map(Into::into);
                        block.bottom_0().h(px(height))
                    }
                }
            });
        let tabs = items.into_iter().map(|(tab, _)| tab);
        match more {
            None => bar.children(block).children(tabs).into_any_element(),
            Some(more) => div()
                .relative()
                .flex()
                .gap(px(gap))
                .children(block)
                .when(shown > 0, |e| e.child(bar.children(tabs)))
                .child(more.menu)
                .into_any_element(),
        }
    }
}

pub fn nav_badge(count: impl Into<SharedString>, active: bool, t: &Theme) -> Div {
    let m = &t.metrics;
    count_badge(count, t)
        .absolute()
        .top(px(-m.radius_bar))
        .right(px(m.count - m.icon_small))
        .h(px(m.icon_small))
        .min_w(px(m.icon_small))
        .max_w(px(m.body * 2.))
        .px(px(m.accent_line))
        .text_size(px(m.count - m.scale))
        .bg(t.color(if active { StatusInfo } else { HoverButton }))
        .text_color(t.color(if active { Background } else { Text }))
}
pub fn nav_tabs(id: &'static str, choices: Vec<Choice>, selected: usize, t: &Theme, change: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Strip {
    choices_bar(id, choices, selected, None, t, change)
}
pub(super) fn choices_bar(
    id: &'static str,
    choices: Vec<Choice>,
    selected: usize,
    segment: Option<ControlSize>,
    t: &Theme,
    change: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Strip {
    let m = &t.metrics;
    let change = std::rc::Rc::new(change);
    let count = choices.len();
    let size = segment.unwrap_or(ControlSize::Regular);
    let segmented = segment.is_some();
    let pad = if segmented { m.accent_line } else { 0. };
    let gap = if segmented { pad } else { m.spacing[0] };
    let fill = t.color(if segmented { SelectionSegment } else { SelectionNav });
    let radius = if segmented { m.radius_mark } else { m.radius };
    let items = choices
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let active = selected == i;
            let change = change.clone();
            let ink = t.color(if active { TextEmphasis } else { TextSecondary });
            let extent = match c.icon {
                Some(_) => Extent {
                    fixed: m.h32,
                    bold: false,
                    texts: [None, None],
                },
                None => Extent {
                    fixed: 2. * size.padding(t) + if segmented && c.detail.is_some() { m.spacing[0] } else { 0. },
                    bold: false,
                    texts: [
                        Some((c.title.clone(), size.font(t))),
                        c.detail.clone().filter(|_| segmented).map(|d| (d, m.caption)),
                    ],
                },
            };
            let tab = base::Tab::new(c.id.map(gpui_kit::ElementId::from).unwrap_or_else(|| (id, i).into()))
                .set_position(i + 1, count)
                .selected(active)
                .disabled(!c.enabled)
                .accessibility_label(c.spoken.map(SharedString::from).unwrap_or_else(|| c.title.clone()))
                .relative()
                .flex_none()
                .h(px(size.height(t) - 2. * pad))
                .gap(px(if segmented { m.spacing[0] } else { m.spacing[1] }))
                .rounded(px(radius))
                .text_size(px(size.font(t)))
                .text_color(ink)
                .when(active, |e| raised(e.bg(fill), t, false, true))
                .when(!active && c.enabled, |e| {
                    if segmented {
                        hover_fill(e, t.color(HoverRow), None, t)
                    } else {
                        let edge = motion::Feedback::new(t.color(Separator), px(radius).into(), t.motion).outline(m.separator);
                        e.child(if c.hovered { edge.lit(true) } else { edge })
                    }
                })
                .when(!c.enabled, |e| e.opacity(m.disabled_opacity))
                .map(|e| {
                    if let Some(g) = c.icon {
                        e.w(px(m.h32)).child(icon(g, px(m.icon_small), ink))
                    } else {
                        let e = e.px(px(size.padding(t)));
                        match c.help {
                            Some(help) => e.child(tooltip("choice-help", help, c.title, t)),
                            None => e.child(c.title),
                        }
                    }
                })
                .when_some(c.detail, |e, d| {
                    if segmented {
                        return e.child(
                            div()
                                .text_size(px(m.caption))
                                .text_color(t.color(if active { TextSelected } else { TextTertiary }))
                                .child(d),
                        );
                    }
                    e.child(nav_badge(d, active, t).debug_selector(move || if i == 1 { "nav-badge".into() } else { format!("nav-badge-{i}") }))
                })
                .on_click(move |_, w, cx| change(&i, w, cx));
            (focus_ring(tab, t), extent)
        })
        .collect();
    Strip {
        id: id.into(),
        bar: base::Tabs::new(id)
            .debug_selector(move || format!("{id}-bar"))
            .flex()
            .gap(px(gap))
            .h(px(size.height(t)))
            .when(segmented, |e| e.p(px(pad)).rounded(px(m.radius)).bg(t.color(Hairline))),
        items,
        more: None,
        selected,
        lead: pad,
        gap,
        look: Look::Fill {
            top: pad,
            height: size.height(t) - 2. * pad,
        },
        motion: t.motion,
        sliding: segment.is_some(),
    }
}
pub(crate) fn tab(id: impl Into<ElementId>, label: impl Into<SharedString>, t: &Theme) -> base::Tab {
    focus_ring(base::Tab::new(id).accessibility_label(label), t)
}
pub fn panel_tab(id: impl Into<ElementId>, choice: Choice, selected: bool, t: &Theme) -> base::Tab {
    let m = &t.metrics;
    let ink = t.color(if selected { TextEmphasis } else { TextSecondary });
    let tab = base::Tab::new(id)
        .group("panel-tab")
        .accessibility_label(choice.title.clone())
        .selected(selected)
        .disabled(!choice.enabled)
        .h(px(m.h32))
        .gap(px(m.spacing[0]))
        .text_size(px(m.body))
        .text_color(ink)
        .when(selected, |e| {
            e.font_weight(SEMIBOLD).border_b(px(m.accent_line)).border_color(t.color(StatusInfo))
        })
        .when(!selected, |e| e.hover(|s| s.text_color(t.color(TextEmphasis))))
        .when_some(choice.mark, |e, mark| {
            let slot = div().flex_none().mr(px(m.accent_line));
            e.child(match mark {
                TabMark::Busy => slot.child(spinner(t)),
                TabMark::Alert => slot.child(status_dot("mark", Status::Alert, t)),
            })
        })
        .map(|e| {
            if let Some(g) = choice.icon {
                e.child(icon(g, px(m.icon_small), ink).when(!selected && choice.enabled, |svg| {
                    svg.group_hover("panel-tab", |s| s.text_color(t.color(TextEmphasis)))
                }))
            } else {
                e
            }
        })
        .when(choice.titled, |e| match choice.help {
            Some(help) => e.child(tooltip("choice-help", help, choice.title, t)),
            None => e.child(choice.title),
        })
        .when_some(choice.detail, |e, d| {
            e.child(div().text_size(px(m.caption)).text_color(t.color(TextTertiary)).child(d))
        });
    focus_ring(tab, t)
}
pub fn panel_tabs(
    id: impl Into<ElementId>,
    gap: f32,
    choices: Vec<Choice>,
    selected: usize,
    t: &Theme,
    mut tab: impl FnMut(usize, base::Tab) -> base::Tab,
) -> Strip {
    let m = &t.metrics;
    let id = id.into();
    let items = choices
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let extent = extent(&c, t);
            let item = c.id.map(ElementId::from).unwrap_or(ElementId::Integer(i as u64));
            (tab(i, panel_tab(item, c, i == selected, t)), extent)
        })
        .collect();
    Strip {
        bar: base::Tabs::new(id.clone()).flex().gap(px(gap)),
        id,
        items,
        more: None,
        selected,
        lead: 0.,
        gap,
        look: Look::Underline { height: m.accent_line },
        motion: t.motion,
        sliding: false,
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use std::time::Duration;

    fn along(from: gpui_kit::Bounds<gpui_kit::Pixels>, to: gpui_kit::Bounds<gpui_kit::Pixels>, at: gpui_kit::Bounds<gpui_kit::Pixels>) -> (f32, f32) {
        let part = |a: gpui_kit::Pixels, b: gpui_kit::Pixels, x: gpui_kit::Pixels| f32::from(x - a) / f32::from(b - a);
        (part(from.left(), to.left(), at.left()), part(from.size.width, to.size.width, at.size.width))
    }

    #[gpui_kit::test]
    fn segment_control_slides_one_block_between_measured_items(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            div().child(seg_control(
                "View",
                vec![Choice::new("List"), Choice::new("Grid view").detail("12"), Choice::new("Columns")],
                s.events.last().copied().unwrap_or(0),
                ControlSize::Regular,
                &s.theme,
                cx.listener(|s, i: &usize, _, cx| {
                    s.events.push(*i);
                    cx.notify()
                }),
            ))
        });
        let item = |i: usize, cx: &mut VisualTestContext| cx.update(|w, _| w.find(("View", i)).bounds());
        let settle = |cx: &mut VisualTestContext| {
            frame(cx, Duration::from_secs(2));
            assert!(cx.debug_bounds("selection-slide").is_none());
        };
        assert!(cx.debug_bounds("selection-slide").is_none());
        assert_eq!(fills(&s, SelectionSegment, cx), 1);
        let (first, last) = (item(0, cx), item(2, cx));
        click(cx, ("View", 2usize));
        assert_eq!(cx.debug_bounds("selection-slide"), Some(first));
        assert_eq!(fills(&s, SelectionSegment, cx), 1);
        frame(cx, Duration::from_millis(80));
        let block = cx.debug_bounds("selection-slide").unwrap();
        let (x, width) = along(first, last, block);
        assert!(x > 0. && x < 1. && (x - width).abs() < 0.01, "{block:?} moves {x} of the way but grows {width}");
        assert_eq!(fills(&s, SelectionSegment, cx), 1);
        click(cx, ("View", 1usize));
        assert_eq!(cx.debug_bounds("selection-slide"), Some(block));
        settle(cx);
        assert_eq!(fills(&s, SelectionSegment, cx), 1);
        let middle = item(1, cx);
        click(cx, ("View", 2usize));
        assert_eq!(cx.debug_bounds("selection-slide"), Some(middle));
        settle(cx);
        cx.update(|_, cx| base::set_reduce_motion_preference(base::ReduceMotionPreference::Reduce, cx));
        click(cx, ("View", 0usize));
        assert!(cx.debug_bounds("selection-slide").is_none());
        assert_eq!(fills(&s, SelectionSegment, cx), 1);
    }

    #[gpui_kit::test]
    fn sliding_panel_tabs_start_the_underline_under_the_old_tab(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let choices = vec![
                Choice {
                    id: Some("files"),
                    ..Choice::new("Files")
                },
                Choice {
                    id: Some("transfers"),
                    ..Choice::new("Transfers").detail("2")
                },
                Choice {
                    id: Some("monitor"),
                    ..Choice::new("Monitor").icon(Glyph::Gauge)
                },
            ];
            let selected = s.events.last().copied().unwrap_or(0);
            div().child(
                panel_tabs("panels", s.theme.metrics.spacing[1], choices, selected, &s.theme, |i, tab| {
                    tab.on_click(cx.listener(move |s, _, _, cx| {
                        s.events.push(i);
                        cx.notify()
                    }))
                })
                .sliding(true),
            )
        });
        let line = s.read_with(cx, |s, _| px(s.theme.metrics.accent_line));
        let under = |id: &'static str, cx: &mut VisualTestContext| {
            let tab = cx.update(|w, _| w.find(id).bounds());
            gpui_kit::Bounds::new(point(tab.left(), tab.bottom() - line), gpui_kit::size(tab.size.width, line))
        };
        click(cx, "monitor");
        assert_eq!(cx.debug_bounds("selection-slide"), Some(under("files", cx)));
        frame(cx, Duration::from_secs(2));
        click(cx, "transfers");
        assert_eq!(cx.debug_bounds("selection-slide"), Some(under("monitor", cx)));
    }

    fn overflow_strip(s: &Fixture, cx: &mut Context<Fixture>) -> Div {
        let (t, m) = (&s.theme, &s.theme.metrics);
        let visible = s.events.iter().rev().find(|e| **e >= 10).map_or(3, |e| e - 10);
        let page = s.events.iter().rev().find(|e| **e < 10).copied().unwrap_or(0);
        let more = control("more", "More", t)
            .size(px(m.h32))
            .rounded(px(m.radius))
            .when(page >= visible, |b| raised(b.bg(t.color(SelectionNav)), t, false, true));
        let menu = menu(vec![MenuItem::new("Rest", Glyph::Folder, |_, _| {})]).action("more-menu", more, t);
        let titles = ["List", "Grid view", "Columns", "Gallery"];
        let choices = titles[..visible].iter().map(|title| Choice::new(*title)).collect();
        let change = cx.listener(|s, i: &usize, _, cx| {
            s.events.push(*i);
            cx.notify()
        });
        div().w(px(400.)).child(
            nav_tabs("Nav", choices, page, t, change)
                .sliding(true)
                .trailing(m.h32, titles.len() - visible, menu),
        )
    }

    #[gpui_kit::test]
    fn nav_strip_slides_onto_its_overflow_button(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, overflow_strip);
        let pick = |i: usize, cx: &mut VisualTestContext| {
            s.update(cx, |s, cx| {
                s.events.push(i);
                cx.notify()
            });
            draw(cx)
        };
        let bounds = |id: ElementId, cx: &mut VisualTestContext| cx.update(|w, _| w.find(id).bounds());
        let (first, more) = (bounds(("Nav", 0usize).into(), cx), bounds("more".into(), cx));
        assert!(
            cx.update(|w, _| w.within("Nav").try_find("more").is_none()),
            "the overflow button sits beside the tab list"
        );
        pick(3, cx);
        assert_eq!(cx.debug_bounds("selection-slide"), Some(first));
        assert_eq!(fills(&s, SelectionNav, cx), 1);
        frame(cx, Duration::from_secs(2));
        assert!(cx.debug_bounds("selection-slide").is_none());
        assert_eq!(fills(&s, SelectionNav, cx), 1);
        pick(1, cx);
        assert_eq!(cx.debug_bounds("selection-slide"), Some(more));
        assert_eq!(fills(&s, SelectionNav, cx), 1);
    }

    #[gpui_kit::test]
    fn overflow_strip_slides_from_what_it_last_drew(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, overflow_strip);
        cx.simulate_mouse_move(point(px(390.), px(90.)), None, Default::default());
        let pick = |i: usize, cx: &mut VisualTestContext| {
            s.update(cx, |s, cx| {
                s.events.push(i);
                cx.notify()
            });
            draw(cx)
        };
        let settle = |cx: &mut VisualTestContext| {
            frame(cx, Duration::from_secs(2));
            assert!(cx.debug_bounds("selection-slide").is_none());
        };
        let bounds = |id: ElementId, cx: &mut VisualTestContext| cx.update(|w, _| w.find(id).bounds());
        pick(2, cx);
        settle(cx);
        pick(11, cx);
        assert!(cx.debug_bounds("selection-slide").is_none(), "narrowing keeps the page, so nothing slides");
        assert_eq!(fills(&s, SelectionNav, cx), 1);
        let more = bounds("more".into(), cx);
        pick(0, cx);
        assert_eq!(cx.debug_bounds("selection-slide"), Some(more));
        settle(cx);
        let first = bounds(("Nav", 0usize).into(), cx);
        s.update(cx, |s, cx| {
            s.events.extend([13, 2]);
            cx.notify()
        });
        draw(cx);
        assert_eq!(cx.debug_bounds("selection-slide"), Some(first));
        assert_eq!(fills(&s, SelectionNav, cx), 1);
    }

    #[test]
    fn fitting_table() {
        let widths = [40., 60., 60., 100., 30.];
        for (room, selected, shown) in [
            (322., None, &[0, 1, 2, 3, 4][..]),
            (321., None, &[0, 1, 2, 3]),
            (311., None, &[0, 1, 2]),
            (312., Some(4), &[0, 1, 2, 4]),
            (208., None, &[0, 1, 2]),
            (207., None, &[0, 1]),
            (208., Some(1), &[0, 1, 2]),
            (200., Some(4), &[0, 1, 4]),
            (200., Some(3), &[0, 3]),
            (100., Some(3), &[0, 3]),
            (100., Some(0), &[0]),
            (10., Some(0), &[0]),
            (10., None, &[]),
        ] {
            assert_eq!(fitting(&widths, 8., 24., room, selected), shown, "{room} {selected:?}");
        }
        assert_eq!(fitting(&[40.], 8., 24., 10., Some(0)), [0]);
        assert_eq!(fitting(&[], 8., 24., 10., None), [0usize; 0]);
    }

    #[gpui_kit::test]
    fn tabs_keep_the_selected_one_visible(cx: &mut TestAppContext) {
        struct Tabs {
            fixture: Entity<Fixture>,
            count: usize,
            selected: usize,
            room: f32,
            shown: Vec<usize>,
        }
        const GAP: f32 = 12.;
        impl Render for Tabs {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let t = &self.fixture.read(cx).theme;
                let more = t.metrics.h24;
                let choice = |i: usize| {
                    let choice = Choice::new(["List", "PostgreSQL", "Redis", "Node Exporter"][i % 4]);
                    match i % 3 {
                        1 => choice.mark(TabMark::Busy),
                        2 => choice.mark(TabMark::Alert),
                        _ => choice,
                    }
                };
                let widths: Vec<_> = (0..self.count).map(|i| choice(i).width(i == self.selected, t, w)).collect();
                self.shown = fitting(&widths, GAP, more, self.room, Some(self.selected));
                let at = self.shown.iter().position(|i| *i == self.selected).unwrap_or(usize::MAX);
                let hidden = self.count - self.shown.len();
                let strip = panel_tabs("tabs", GAP, self.shown.iter().map(|i| choice(*i)).collect(), at, t, |_, tab| tab);
                let trigger = control("more", "More", t).size(px(more));
                div().flex().w(px(self.room)).child(if hidden > 0 {
                    strip.trailing(
                        more,
                        hidden,
                        menu(vec![MenuItem::new("Rest", Glyph::Folder, |_, _| {})]).action("more-menu", trigger, t),
                    )
                } else {
                    strip
                })
            }
        }
        let (fixture, cx) = fixture(cx, 100, |_, _| div());
        let (view, cx) = cx.add_window_view(|_, _| Tabs {
            fixture,
            count: 1,
            selected: 0,
            room: 0.,
            shown: vec![],
        });
        for count in 1..=12 {
            for (room, selected) in [(260., 0), (260., count - 1), (420., count / 2), (420., count - 1), (2000., count - 1)] {
                view.update(cx, |v, cx| {
                    (v.count, v.selected, v.room) = (count, selected, room);
                    cx.notify()
                });
                draw(cx);
                let shown = view.read_with(cx, |v, _| v.shown.clone());
                let case = format!("{count} tabs, {selected} selected, room {room}: {shown:?}");
                assert!(shown.first() == Some(&0) && shown.contains(&selected), "{case}");
                assert_eq!(cx.update(|w, _| w.try_find("more").is_some()), shown.len() < count, "{case}");
                cx.update(|w, cx| {
                    let end = (0..shown.len()).map(|i| w.find(ElementId::Integer(i as u64)).bounds()).last().unwrap();
                    let end = w.try_find("more").map_or(end, |more| more.bounds());
                    assert!(end.right() <= px(room + 0.5), "{case}: {end:?}");
                    let v = view.read(cx);
                    let selected = w
                        .find_all_by_role(gpui_kit::Role::Tab)
                        .into_iter()
                        .filter(|t| t.selected() == Some(true))
                        .count();
                    assert_eq!(selected, 1, "{case}");
                    assert_eq!(v.count, count);
                });
            }
        }
        let marks = |cx: &mut VisualTestContext| {
            view.update(cx, |v, cx| {
                (v.count, v.selected, v.room) = (3, 1, 2000.);
                cx.notify()
            });
            draw(cx);
            let drawn = cx.update(|w, _| [0u64, 1, 2].map(|i| f32::from(w.find(ElementId::Integer(i)).bounds().size.width)));
            let counted = cx.update(|w, cx| {
                let t = &view.read(cx).fixture.read(cx).theme;
                [
                    Choice::new("List").width(false, t, w),
                    Choice::new("PostgreSQL").mark(TabMark::Busy).width(true, t, w),
                    Choice::new("Redis").mark(TabMark::Alert).width(false, t, w),
                ]
            });
            let plain = cx.update(|w, cx| Choice::new("Redis").width(false, &view.read(cx).fixture.read(cx).theme, w));
            (drawn, counted, plain)
        };
        let (drawn, counted, plain) = marks(cx);
        assert!(drawn.iter().zip(counted).all(|(a, b)| (a - b).abs() <= 1.), "{drawn:?} {counted:?}");
        assert!(counted[2] > plain, "the mark is part of the width");
    }

    #[gpui_kit::test]
    fn strip_slides_from_the_tab_it_drew_when_the_tabs_change_with_it(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let selected = s.events.last().copied().unwrap_or(0);
            let choices = vec![
                Choice {
                    id: Some("files"),
                    ..Choice::new(if selected == 2 { "F" } else { "Files and folders" })
                },
                Choice {
                    id: Some("transfers"),
                    ..Choice::new("Transfers")
                },
                Choice {
                    id: Some("monitor"),
                    ..Choice::new("Monitor").icon(Glyph::Gauge)
                },
            ];
            div().child(
                panel_tabs("panels", s.theme.metrics.spacing[1], choices, selected, &s.theme, |i, tab| {
                    tab.on_click(cx.listener(move |s, _, _, cx| {
                        s.events.push(i);
                        cx.notify()
                    }))
                })
                .sliding(true),
            )
        });
        let line = s.read_with(cx, |s, _| px(s.theme.metrics.accent_line));
        let files = cx.update(|w, _| w.find("files").bounds());
        click(cx, "monitor");
        let drawn = gpui_kit::Bounds::new(point(files.left(), files.bottom() - line), gpui_kit::size(files.size.width, line));
        assert_eq!(cx.debug_bounds("selection-slide"), Some(drawn));
    }
}
