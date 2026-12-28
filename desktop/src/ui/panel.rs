//! PanelOutput follows Panel.swift. Keep a stable scroll handle and pass cached SharedString
//! snapshots so unchanged output keeps the reader's position even during banner animation.
//! `list_row` takes the row key as its id, so what it holds stays unique in the accessibility tree.
//! `flush` is for rows that reach both edges and bring their own padding.
use super::*;
use gpui_kit::{Div, Stateful};
pub struct Disclosure {
    id: ElementId,
    label: SharedString,
    open: bool,
    caret: Option<(f32, crate::theme::ThemeColorName)>,
}
pub fn disclosure(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool) -> Disclosure {
    Disclosure {
        id: id.into(),
        label: label.into(),
        open,
        caret: None,
    }
}
impl Disclosure {
    pub fn caret(mut self, size: f32, ink: crate::theme::ThemeColorName) -> Self {
        self.caret = Some((size, ink));
        self
    }
    pub fn build(self, t: &Theme) -> base::Button {
        let (size, ink) = self.caret.unwrap_or((t.metrics.icon_small, Icon));
        control(self.id, self.label, t)
            .aria_expanded(self.open)
            .gap(px(t.metrics.spacing[1]))
            .child(caret(self.open, size, t.color(ink), t))
    }
}
#[derive(IntoElement)]
pub struct Caret {
    open: bool,
    size: f32,
    ink: gpui_kit::Hsla,
    motion: rokan_app::theme::MotionTokens,
}
pub fn caret(open: bool, size: f32, ink: gpui_kit::Hsla, t: &Theme) -> Caret {
    Caret {
        open,
        size,
        ink,
        motion: t.motion,
    }
}
impl Caret {
    pub(super) fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
}
impl RenderOnce for Caret {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let m = self.motion;
        let policy = motion::policy(if self.open { m.expand } else { m.collapse }, m.enter, w);
        let turn = base::motion::transition("caret", if self.open { 1. } else { 0. }, policy, w, cx);
        icon(Glyph::CaretRight, px(self.size), self.ink)
            .debug_selector(|| "caret".into())
            .with_transformation(gpui_kit::Transformation::rotate(gpui_kit::radians(turn * std::f32::consts::FRAC_PI_2)))
    }
}
pub fn panel_header(t: &Theme) -> Div {
    let m = &t.metrics;
    div()
        .flex()
        .items_center()
        .w_full()
        .flex_none()
        .gap(px(m.spacing[1]))
        .pl(px(m.spacing[2]))
        .pr(px(m.spacing[0]))
        .h(px(m.h32))
        .border_b(px(m.separator))
        .border_color(t.color(Hairline))
}
pub fn detail_header(mark: impl IntoElement, id: &'static str, name: String, trailing: Option<impl IntoElement>, t: &Theme) -> Div {
    let m = &t.metrics;
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(m.h44))
        .pl(px(m.spacing[2]))
        .pr(px(m.h32))
        .gap(px(m.spacing[1]))
        .child(mark)
        .child(
            clipped(id, name, t)
                .flex_1()
                .min_w_0()
                .text_size(px(m.title))
                .font_weight(SEMIBOLD)
                .text_color(t.color(TextEmphasis)),
        )
        .children(trailing)
}
pub fn detail_note(text: String, t: &Theme) -> Div {
    div().py(px(t.metrics.spacing[0])).whitespace_normal().child(text)
}
pub fn popover_size(t: &Theme) -> (f32, f32) {
    (t.metrics.sheet_width * 0.6, t.metrics.bottom_height * 1.5)
}
pub fn popover_panel(panel: Div, p: &motion::Popup, t: &Theme) -> Div {
    let (width, height) = popover_size(t);
    panel
        .rounded(px(t.metrics.radius_panel))
        .opacity(p.opacity)
        .when(p.scale < 1., |e| e.top(px(p.offset)).w(px(width * p.scale)).h(px(height * p.scale)))
}
pub fn sidebar(top: impl IntoElement, t: &Theme) -> Div {
    let m = &t.metrics;
    let (inset, gap) = (px(m.spacing[1]), px(m.spacing[3]));
    let field = div().flex_1().min_w_0().child(top);
    // The row reaches over the space around the field, which is where a drag can start.
    let row = div().flex().items_center().gap(inset).px(inset).pt(inset).pb(gap).child(field);
    let top = div().flex_none().mx(-inset).mt(-inset).mb(-gap).child(crate::dock::SidebarTop(row));
    div().size_full().flex().flex_col().p(inset).gap(gap).child(top)
}
pub fn panel_shell(title: impl Into<SharedString>, meta: Option<SharedString>, trailing: impl IntoElement, t: &Theme) -> Div {
    let m = &t.metrics;
    let header = panel_header(t)
        .child(
            div()
                .font_weight(SEMIBOLD)
                .text_size(px(m.body))
                .text_color(t.color(TextEmphasis))
                .child(title.into()),
        )
        .when_some(meta, |e, d| {
            e.child(
                div()
                    .font_features(numeric())
                    .text_color(t.color(TextTertiary))
                    .text_size(px(m.caption))
                    .child(d),
            )
        })
        .child(div().flex_1())
        .child(trailing);
    div()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(m.radius_panel))
        .bg(t.color(Panel))
        .border(px(m.separator / 2.))
        .border_color(t.color(Hairline))
        .shadow(vec![
            gpui_kit::BoxShadow::new(px(0.), px(0.), t.color(Terminal).opacity(0.45)).spread_radius(px(m.separator)),
        ])
        .child(header)
}
pub fn list_row(
    id: impl Into<ElementId>,
    time: impl Into<SharedString>,
    state: Status,
    text: impl Into<SharedString>,
    meta: impl Into<SharedString>,
    t: &Theme,
) -> Stateful<Div> {
    let m = &t.metrics;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(m.spacing[1]))
        .px(px(m.spacing[2]))
        .h(px(m.h28))
        .text_size(px(m.caption))
        .text_color(t.color(TextTertiary))
        .map(|row| hover_fill(row, t.color(HoverRow), None, t))
        .child(div().font_features(numeric()).flex_none().w(px(m.spacing[6] + m.spacing[1])).child(time.into()))
        .child(status_dot("status", state, t))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(m.body))
                .text_color(t.color(Text))
                .child(text.into()),
        )
        .child(div().font_features(numeric()).max_w(px(m.dock_min)).truncate().child(meta.into()))
}

pub struct PanelBanner<'a> {
    theme: &'a Theme,
    title: SharedString,
    detail: Option<SharedString>,
    symbol: Option<Glyph>,
    ink: crate::theme::ThemeColorName,
    progress: bool,
    actions: Vec<gpui_kit::AnyElement>,
    dismiss: Option<gpui_kit::AnyElement>,
}
pub fn panel_banner(title: impl Into<SharedString>, theme: &Theme) -> PanelBanner<'_> {
    PanelBanner {
        title: title.into(),
        theme,
        detail: None,
        symbol: None,
        ink: Text,
        progress: false,
        actions: Vec::new(),
        dismiss: None,
    }
}
impl<'a> PanelBanner<'a> {
    pub fn detail(mut self, text: impl Into<SharedString>) -> Self {
        self.detail = Some(text.into());
        self
    }
    pub fn symbol(mut self, g: Glyph) -> Self {
        self.symbol = Some(g);
        self
    }
    pub fn alert(mut self) -> Self {
        self.ink = TextAlert;
        self
    }
    pub fn warning(self) -> Self {
        self.symbol(Glyph::Warning).alert()
    }
    pub fn caution(mut self) -> Self {
        self.ink = StatusWarn;
        self.symbol(Glyph::Warning)
    }
    pub fn progress(mut self) -> Self {
        self.progress = true;
        self
    }
    pub fn button(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action(button(label, ButtonKind::Secondary, ControlSize::Compact).id(id).on_click(click))
    }
    pub(crate) fn action(mut self, button: Button) -> Self {
        self.actions.push(button.build(self.theme).into_any_element());
        self
    }
    pub fn dismiss(mut self, id: impl Into<ElementId>, click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.dismiss = Some(
            icon_button(rokan_app::i18n::t("ui-close"), Glyph::X, IconButtonSize::Inline)
                .id(id)
                .look(IconLook::Bare)
                .on_click(click)
                .build(self.theme)
                .into_any_element(),
        );
        self
    }
}
impl IntoElement for PanelBanner<'_> {
    type Element = Div;
    fn into_element(self) -> Div {
        let Self {
            theme: t,
            title,
            detail,
            symbol,
            ink,
            progress,
            actions,
            dismiss,
        } = self;
        let m = &t.metrics;
        div()
            .flex_none()
            .bg(t.color(Panel))
            .border_b(px(m.separator))
            .border_color(t.color(Hairline))
            .w_full()
            .flex()
            .items_center()
            .gap(px(m.spacing[1]))
            .min_h(px(m.h32))
            .px(px(m.spacing[2]))
            .py(px(m.spacing[1]))
            .when(progress, |e| {
                e.child(
                    div()
                        .debug_selector(|| "banner-spinner".into())
                        .flex_none()
                        .size(px(m.icon))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(spinner(t)),
                )
            })
            .when_some(symbol, |e, g| {
                e.child(icon(g, px(m.icon), t.color(if ink == Text { Icon } else { ink })).flex_none())
            })
            .child(
                div()
                    .debug_selector(|| "banner-text".into())
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(m.spacing[0]))
                    .text_size(px(m.body))
                    .text_color(t.color(ink))
                    .child(title)
                    .when_some(detail, |e, d| {
                        e.child(
                            div()
                                .debug_selector(|| "banner-detail".into())
                                .text_size(px(m.caption))
                                .text_color(t.color(TextTertiary))
                                .child(d),
                        )
                    }),
            )
            .children(actions)
            .children(dismiss)
    }
}
pub fn panel_table_row(header: bool, selected: bool, t: &Theme) -> Div {
    let m = &t.metrics;
    div()
        .flex()
        .items_center()
        .gap(px(m.spacing[1]))
        .w_full()
        .px(px(m.spacing[2]))
        .min_h(px(if header { m.h28 } else { m.h32 }))
        .text_size(px(if header { m.caption } else { m.body }))
        .text_color(t.color(if header { TextTertiary } else { Text }))
        .when(!header, |e| super::selectable::fill(e, selected, RowKind::Table, t))
        .map(|row| row_rule(row, t))
}
pub fn panel_output(id: &'static str, text: impl Into<SharedString>, scroll: &gpui_kit::ScrollHandle, t: &Theme) -> Scroll {
    let m = &t.metrics;
    let area = div()
        .w_full()
        .min_w_0()
        .flex_none()
        .max_h(px(m.h48 * 4.))
        .bg(t.color(Field))
        .rounded(px(m.radius))
        .p(px(m.spacing[1]))
        .whitespace_normal()
        .text_size(px(m.caption))
        .line_height(px(15. * m.scale))
        .font_family(t.terminal_family.clone())
        .text_color(t.color(TextSecondary));
    super::scroll(id, area, ScrollAxis::Vertical)
        .handle(scroll)
        .child(OutputText(text.into(), scroll.clone()))
}

#[derive(IntoElement)]
struct OutputText(SharedString, gpui_kit::ScrollHandle);

impl RenderOnce for OutputText {
    fn render(self, w: &mut Window, _: &mut App) -> impl IntoElement {
        let Self(text, scroll) = self;
        w.with_global_id("follow".into(), |id, w| {
            w.with_element_state(id, |previous: Option<SharedString>, _| {
                if previous.as_ref() != Some(&text) {
                    scroll.scroll_to_bottom();
                }
                ((), text.clone())
            })
        });
        base::SelectableText::new("output", text)
    }
}

pub struct DetailGroup {
    id: &'static str,
    pub expanded: bool,
    state: Entity<bool>,
    progress: motion::Expansion,
    action: Option<gpui_kit::AnyElement>,
    flush: bool,
}
impl DetailGroup {
    pub fn new(id: &'static str, motion: rokan_app::theme::MotionTokens, w: &mut Window, cx: &mut App) -> Self {
        let state = w.use_keyed_state(id, cx, |_, _| true);
        let expanded = *state.read(cx);
        let progress = motion::expansion((ElementId::from(id), "expansion"), expanded, motion, w, cx);
        Self {
            id,
            expanded,
            state,
            progress,
            action: None,
            flush: false,
        }
    }

    pub fn with_action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    pub fn flush(mut self) -> Self {
        self.flush = true;
        self
    }

    pub fn render(self, title: String, meta: Option<String>, body: Div, t: &Theme) -> Div {
        let m = &t.metrics;
        let state = self.state;
        let label = meta.as_ref().map_or_else(|| title.clone(), |meta| format!("{title} {meta}"));
        let header = disclosure(self.id, label, self.expanded)
            .caret(m.count, Icon)
            .build(t)
            .flex_1()
            .min_w_0()
            .h_full()
            .justify_start()
            .items_center()
            .px(px(m.spacing[2]))
            .gap(px(m.spacing[1]))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(m.body))
                    .font_weight(SEMIBOLD)
                    .text_color(t.color(TextEmphasis))
                    .child(title),
            )
            .when_some(meta, |e, value| {
                e.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(m.caption))
                        .text_color(t.color(TextSecondary))
                        .child(value),
                )
            })
            .on_click(move |_, _, cx| {
                state.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify()
                })
            });
        let body = body.when(!self.flush, |e| e.px(px(m.spacing[2])));
        div()
            .bg(t.color(Panel))
            .border_b(px(m.separator))
            .border_color(t.host_detail_separator)
            .child(div().flex().items_center().h(px(m.h32)).child(header).children(self.action))
            .when(self.progress.shown(), |e| {
                e.child(self.progress.body((ElementId::from(self.id), "body"), body.opacity(self.progress.progress)))
            })
    }
}

#[derive(IntoElement)]
pub(crate) struct DetailSection {
    root: Entity<crate::bridge::Store>,
    id: &'static str,
    title: String,
    meta: Option<String>,
    body: Div,
    flush: bool,
    action: Option<gpui_kit::AnyElement>,
}
impl DetailSection {
    pub(crate) fn with_action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
    pub(crate) fn flush(mut self) -> Self {
        self.flush = true;
        self
    }
}
pub(crate) fn detail_section(root: &Entity<crate::bridge::Store>, id: &'static str, title: String, meta: Option<String>, body: Div) -> DetailSection {
    DetailSection {
        root: root.clone(),
        id,
        title,
        meta,
        body,
        flush: false,
        action: None,
    }
}
impl RenderOnce for DetailSection {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut group = DetailGroup::new(self.id, self.root.read(cx).theme().motion, w, cx);
        group.flush = self.flush;
        group.action = self.action;
        group
            .render(self.title, self.meta, self.body, self.root.read(cx).theme())
            .debug_selector(move || self.id.into())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use std::time::Duration;

    #[derive(IntoElement)]
    struct Body(bool, rokan_app::theme::MotionTokens, gpui_kit::AnyElement);
    impl RenderOnce for Body {
        fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
            let Self(open, m, inner) = self;
            let fold = motion::expansion("probe-body", open, m, w, cx);
            div()
                .when(fold.full_height(), |e| e.debug_selector(|| "probe-full".into()))
                .when(fold.shown(), |e| {
                    e.child(fold.reveal("probe-fold", div().child(inner).debug_selector(|| "probe-body".into()), 100.))
                })
        }
    }
    fn section(f: &Fixture, cx: &mut Context<Fixture>) -> gpui_kit::Div {
        let open = f.events.iter().filter(|e| **e == 0).count() % 2 == 1;
        let header = disclosure("probe", "Probe", open).build(&f.theme).on_click(cx.listener(|f, _, _, cx| {
            f.events.push(0);
            cx.notify()
        }));
        let inner = control("inner", "Inner", &f.theme)
            .h(px(100.))
            .on_click(cx.listener(|f, _, _, cx| {
                f.events.push(1);
                cx.notify()
            }))
            .into_any_element();
        div()
            .w(px(200.))
            .child(header)
            .child(Body(open, f.theme.motion, inner))
            .child(control("after", "After", &f.theme))
    }
    fn focused(cx: &mut VisualTestContext, label: &str) -> bool {
        cx.update(|w, _| w.find_by_label(label).focused() == Some(true))
    }

    #[test]
    fn caret_turns_with_the_fold_unless_motion_is_off() {
        struct Probe(Theme, bool);
        impl Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().id("probe").child(caret(self.1, 16., self.0.color(Icon), &self.0))
            }
        }
        let core = crate::bridge::quiet(rokan_app::backend::mock::MockScenario::Showcase);
        let theme = Theme::new(&core.settings().theme());
        core.shutdown();
        let mut app = crate::bridge::asset_app();
        let mut window = app.open_window(|_, _| Probe(theme, false));
        window.update(|_, w, _| w.activate_window());
        window.draw();
        let mut turn = |open: Option<bool>, after: Duration, reduce: bool| {
            if reduce {
                app.update(|cx| base::set_reduce_motion_preference(base::ReduceMotionPreference::Reduce, cx));
            }
            if let Some(open) = open {
                window.update(|probe, _, cx| {
                    probe.1 = open;
                    cx.notify()
                });
                window.draw();
            }
            app.advance_clock(after);
            window.update(|_, w, cx| w.simulate_next_frame(cx));
            window.draw();
            window.update(|_, w, _| {
                let m = w.painted_scene().monochrome_sprites[0].transformation.rotation_scale;
                m[1][0].atan2(m[0][0]) / std::f32::consts::FRAC_PI_2
            })
        };
        assert_eq!(turn(None, Duration::ZERO, false), 0.);
        let opening = turn(Some(true), Duration::from_millis(60), false);
        assert!(opening > 0. && opening < 1., "{opening}");
        assert!((turn(None, Duration::from_secs(1), false) - 1.).abs() < 1e-4);
        assert_eq!(turn(Some(false), Duration::ZERO, true), 0.);
    }

    #[gpui_kit::test]
    fn lines_of_a_detail_group_stand_in_from_the_edges_like_its_title(cx: &mut TestAppContext) {
        #[derive(IntoElement)]
        struct Group(Entity<Fixture>);
        impl RenderOnce for Group {
            fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
                let group = DetailGroup::new("group", self.0.read(cx).theme.motion, w, cx);
                let theme = &self.0.read(cx).theme;
                let line = key_value_line("line", "Name", "Value", false, theme);
                group
                    .render("Title".into(), None, div().child(line), theme)
                    .w(px(320.))
                    .debug_selector(|| "whole".into())
            }
        }
        let (fixture, cx) = fixture(cx, 100, |_, cx| div().child(Group(cx.entity())));
        let inset = fixture.read_with(cx, |f, _| px(f.theme.metrics.spacing[2]));
        let [whole, caret, title, value] = ["whole", "caret", "title-line", "value-line"].map(|id| cx.debug_bounds(id).unwrap());
        assert_eq!([caret.left(), title.left()], [whole.left() + inset; 2]);
        assert_eq!(value.right(), whole.right() - inset);
    }

    #[gpui_kit::test]
    fn banner_places_buttons_before_dismiss(cx: &mut TestAppContext) {
        let (f, cx) = fixture(cx, 100, |f, cx| {
            let click = |n| cx.listener(move |f: &mut Fixture, _: &gpui_kit::ClickEvent, _, _| f.events.push(n));
            let blocked = button("Cancel", ButtonKind::Secondary, ControlSize::Compact)
                .id("blocked")
                .disabled(true)
                .on_click(click(2));
            div().w(px(500.)).child(
                panel_banner("Title", &f.theme)
                    .dismiss("close", click(3))
                    .button("retry", "Retry", click(1))
                    .action(blocked),
            )
        });
        let order = ["retry", "blocked", "close"];
        let bounds = cx.update(|w, _| order.map(|id| w.find(id).bounds()));
        assert!(bounds[0].right() < bounds[1].left() && bounds[1].right() < bounds[2].left(), "{bounds:?}");
        for id in order {
            click(cx, id)
        }
        f.read_with(cx, |f, _| assert_eq!(f.events, [1, 3]));
    }

    #[gpui_kit::test]
    fn disclosure_toggles_expanded_and_its_content(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, section);
        let expanded = |cx: &mut VisualTestContext| cx.update(|w, _| w.find_by_label("Probe").expanded());
        assert_eq!(expanded(cx), Some(false));
        assert!(cx.debug_bounds("probe-body").is_none());
        click(cx, "probe");
        assert_eq!(expanded(cx), Some(true));
        frame(cx, Duration::from_millis(60));
        let opening = cx.debug_bounds("probe-body").unwrap().size.height;
        assert!(opening > px(0.) && opening < px(100.), "{opening:?}");
        assert!(cx.debug_bounds("probe-full").is_none());
        crate::shot::finish_frames(cx);
        assert_eq!(cx.debug_bounds("probe-body").unwrap().size.height, px(100.));
        click(cx, "probe");
        assert_eq!(expanded(cx), Some(false));
        crate::shot::finish_frames(cx);
        assert!(cx.debug_bounds("probe-body").is_none());
    }

    #[gpui_kit::test]
    fn closing_disclosure_takes_its_content_out_at_once(cx: &mut TestAppContext) {
        let (view, cx) = fixture(cx, 100, section);
        cx.simulate_accessibility_activation();
        let parent = |cx: &mut VisualTestContext| {
            cx.update(|w, _| {
                let tree: serde_json::Value = serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap();
                let nodes = tree["nodes"].as_object().unwrap();
                let inner = nodes.iter().find(|(_, n)| n["aria"]["label"] == "Inner").unwrap().0;
                let (_, parent) = nodes
                    .iter()
                    .find(|(_, n)| n["children"].as_array().is_some_and(|c| c.contains(&inner.as_str().into())))
                    .unwrap();
                (parent["element_id"].clone(), parent["aria"]["role"].clone())
            })
        };
        click(cx, "probe");
        crate::shot::finish_frames(cx);
        assert_ne!(parent(cx).0, r#"Name("probe-fold")"#);
        assert!(focused(cx, "Probe"));
        key(cx, "tab");
        assert!(focused(cx, "Inner"));
        cx.update(|_, cx| {
            view.update(cx, |f, cx| {
                f.events.push(0);
                cx.notify()
            })
        });
        frame(cx, Duration::from_millis(60));
        let closing = cx.debug_bounds("probe-body").unwrap().size.height;
        assert!(closing > px(0.) && closing < px(100.), "{closing:?}");
        assert!(!focused(cx, "Inner"));
        assert_eq!(parent(cx), (r#"Name("probe-fold")"#.into(), "Group".into()));
        key(cx, "tab");
        assert!(focused(cx, "After"));
        key(cx, "shift-tab");
        assert!(focused(cx, "Probe"));
        key(cx, "tab");
        assert!(focused(cx, "After"));
        let inner = cx.debug_bounds("probe-body").unwrap().center();
        cx.simulate_click(inner, gpui_kit::Modifiers::none());
        assert_eq!(view.read_with(cx, |f, _| f.events.clone()), vec![0, 0]);
        crate::shot::finish_frames(cx);
        assert!(cx.debug_bounds("probe-body").is_none());
    }

    #[test]
    fn a_closed_fold_hides_its_subtree() {
        use gpui_kit::Element as _;
        let mut node = gpui_kit::accesskit::Node::new(gpui_kit::Role::Group);
        let closed = super::super::folded("fold", false, div());
        assert_eq!(closed.a11y_role(), Some(gpui_kit::Role::Group));
        closed.write_a11y_info(&mut node);
        assert!(node.is_hidden());
        assert_eq!(super::super::folded("fold", true, div()).a11y_role(), None);
    }

    #[gpui_kit::test]
    fn reduced_disclosure_snaps_to_full_height(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, section);
        cx.update(|_, cx| base::set_reduce_motion_preference(base::ReduceMotionPreference::Reduce, cx));
        click(cx, "probe");
        frame(cx, Duration::from_millis(16));
        assert_eq!(cx.debug_bounds("probe-body").unwrap().size.height, px(100.));
        assert!(cx.debug_bounds("probe-full").is_some());
        click(cx, "probe");
        assert!(cx.debug_bounds("probe-body").is_none());
    }
}
