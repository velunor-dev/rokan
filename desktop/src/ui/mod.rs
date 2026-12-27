//! Microsoft YaHei UI lacks intermediate weights. GPUI buttons also default to
//! one em, which clips descenders in rows with hidden overflow.
mod button;
pub mod code_editor;
mod command_line;
mod context_area;
pub mod date_time;
pub mod output_view;
pub use code_editor::{code_editor, site_text, site_text_state};
pub use command_line::*;
pub use output_view::diagnostic;
pub mod chart;
mod checkbox;
pub mod clipboard;
mod clock;
mod dialog;
mod drag;
mod dropdown;
mod empty_state;
mod error_text;
mod fact_sections;
mod focus;
mod fold;
mod icon_button;
mod icon_motion;
mod input_value;
mod key_value;
pub mod list_nav;
mod live_output;
mod marks;
mod menu;
pub mod meter;
pub mod motion;
mod option_list;
pub mod paged;
mod panel;
pub(crate) mod qr;
mod scale_cards;
mod scroll;
mod seg_control;
mod selectable;
mod sheet_header;
mod sidebar_row;
mod spinner;
mod splitter;
mod stack;
mod steps;
mod suggest_input;
mod table;
pub mod table_layout;
mod tabs;
mod text_area;
mod text_input;
mod toast;
mod toggle;
mod tooltip;
mod widths;

pub use button::*;
pub use checkbox::*;
pub use clock::Clock;
pub use context_area::*;
pub use dialog::*;
pub use drag::*;
pub(crate) use dropdown::*;
pub use empty_state::*;
pub use error_text::*;
pub use fact_sections::*;
#[cfg(test)]
pub(crate) fn remeasures(cx: &mut gpui_kit::VisualTestContext) -> usize {
    let before = key_value::MEASURED.get();
    cx.update(|w, _| w.refresh());
    crate::bridge::draw(cx);
    key_value::MEASURED.get() - before
}
pub use focus::*;
pub use fold::{Folded, folded};
pub use icon_button::*;
pub use icon_motion::AnimatedIcon;
pub use input_value::*;
pub use key_value::*;
pub use list_nav::arrows;
pub use live_output::*;
pub use marks::*;
pub use menu::*;
pub use option_list::*;
pub use panel::*;
pub use scale_cards::*;
pub use scroll::*;
pub use seg_control::*;
pub use selectable::*;
pub use sheet_header::*;
pub use sidebar_row::*;
pub use spinner::*;
pub use splitter::*;
pub use stack::*;
pub use steps::*;
pub use suggest_input::*;
pub use table::*;
pub use tabs::*;
pub use text_area::*;
pub use text_input::*;
pub(crate) use toast::Status as Announcement;
pub use toast::{Toast, clear as clear_toast, show as show_toast, show_failure};
pub use toggle::*;
pub use tooltip::*;
pub use widths::*;

use crate::icons::icon;
use crate::theme::{Theme, ThemeColorName::*};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, ElementId, Entity, FontWeight, SharedString, Window, base, div, px};
use rokan_app::icons::Icon as Glyph;

pub(crate) const SEMIBOLD: FontWeight = if cfg!(windows) { FontWeight::BOLD } else { FontWeight::SEMIBOLD };
pub(crate) const MEDIUM: FontWeight = if cfg!(windows) { FontWeight::BOLD } else { FontWeight::MEDIUM };
pub(crate) const ROW_LINE: f32 = 1.4;

pub fn numeric() -> gpui_kit::FontFeatures {
    static DIGITS: std::sync::LazyLock<gpui_kit::FontFeatures> =
        std::sync::LazyLock::new(|| gpui_kit::FontFeatures::new([(gpui_kit::FontFeatureTag::expect_valid(*b"tnum"), 1)]));
    DIGITS.clone()
}

pub fn heading<E: Styled>(theme: &Theme) -> impl Fn(E) -> E + Copy + use<E> {
    let m = &theme.metrics;
    let (size, top, ink) = (px(m.count), px(2. * m.group_offset), theme.color(TextTertiary));
    move |row| row.pt(top).text_size(size).font_weight(MEDIUM).text_color(ink)
}

type Listener<T> = std::rc::Rc<dyn Fn(&T, &mut Window, &mut App)>;

#[cfg(test)]
mod tests {
    pub(super) use super::*;
    pub(super) use crate::bridge::draw;
    use crate::bridge::{quiet, system, wait_until};
    pub(super) use gpui_kit::{
        Div, MouseButton, TestAppContext, VisualTestContext, point,
        test::{TestEventExt, TestQueryExt, TestWindowExt},
    };
    use rokan_app::{app::BootState, backend::mock::MockScenario};

    #[test]
    fn numeric_uses_tabular_figures() {
        assert_eq!(numeric(), gpui_kit::FontFeatures::new([(gpui_kit::FontFeatureTag::expect_valid(*b"tnum"), 1)]));
    }

    pub(super) struct Fixture {
        pub theme: Theme,
        pub input: Entity<base::input::InputState>,
        pub next: Option<Entity<base::input::InputState>>,
        pub events: Vec<usize>,
        pub rendered: std::rc::Rc<std::cell::Cell<usize>>,
        pub ratio: f32,
        pub submitted: SharedString,
        render: fn(&Fixture, &mut Context<Fixture>) -> Div,
    }

    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            (self.render)(self, cx).flex().flex_col().items_start().tab_group().child(presses())
        }
    }

    pub(super) fn fixture(
        cx: &mut TestAppContext,
        scale: u32,
        render: fn(&Fixture, &mut Context<Fixture>) -> Div,
    ) -> (Entity<Fixture>, &mut VisualTestContext) {
        cx.update(|cx| {
            base::init(cx);
            track(cx)
        });
        let core = quiet(MockScenario::Showcase);
        core.start(system());
        wait_until(cx, |_| core.state().boot == BootState::Ready);
        if scale != 100 {
            futures::executor::block_on(core.settings().set_ui_scale(scale)).unwrap();
        }
        let theme = Theme::new(&core.settings().theme());
        core.shutdown();
        let mut fixture = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                let input = input_state("Name", "", false, window, cx);
                on_commit(&input, window, cx, |this: &mut Fixture, text, _, _| this.submitted = text);
                Fixture {
                    theme,
                    input,
                    next: None,
                    events: vec![],
                    rendered: Default::default(),
                    ratio: 0.5,
                    submitted: "".into(),
                    render,
                }
            });
            fixture = Some(view.clone());
            base::Root::new(view, window, cx)
        });
        cx.update(|w, _| w.activate_window());
        draw(cx);
        (fixture.unwrap(), cx)
    }
    struct GlyphBoxes;
    impl gpui_kit::PlatformTextSystem for GlyphBoxes {
        fn add_fonts(&self, fonts: Vec<std::borrow::Cow<'static, [u8]>>) -> gpui_kit::Result<()> {
            gpui_kit::NoopTextSystem.add_fonts(fonts)
        }
        fn all_font_names(&self) -> Vec<String> {
            gpui_kit::NoopTextSystem.all_font_names()
        }
        fn font_id(&self, font: &gpui_kit::Font) -> gpui_kit::Result<gpui_kit::FontId> {
            gpui_kit::NoopTextSystem.font_id(font)
        }
        fn font_metrics(&self, font: gpui_kit::FontId) -> gpui_kit::FontMetrics {
            gpui_kit::NoopTextSystem.font_metrics(font)
        }
        fn typographic_bounds(&self, font: gpui_kit::FontId, glyph: gpui_kit::GlyphId) -> gpui_kit::Result<gpui_kit::Bounds<f32>> {
            gpui_kit::NoopTextSystem.typographic_bounds(font, glyph)
        }
        fn advance(&self, font: gpui_kit::FontId, glyph: gpui_kit::GlyphId) -> gpui_kit::Result<gpui_kit::Size<f32>> {
            gpui_kit::NoopTextSystem.advance(font, glyph)
        }
        fn glyph_for_char(&self, font: gpui_kit::FontId, ch: char) -> Option<gpui_kit::GlyphId> {
            gpui_kit::NoopTextSystem.glyph_for_char(font, ch)
        }
        fn glyph_raster_bounds(&self, glyph: &gpui_kit::RenderGlyphParams) -> gpui_kit::Result<gpui_kit::Bounds<gpui_kit::DevicePixels>> {
            let height = gpui_kit::DevicePixels((f32::from(glyph.font_size) * glyph.scale_factor).round() as i32);
            Ok(gpui_kit::Bounds::new(Default::default(), gpui_kit::size(gpui_kit::DevicePixels(1), height)))
        }
        fn rasterize_glyph(
            &self,
            _: &gpui_kit::RenderGlyphParams,
            bounds: gpui_kit::Bounds<gpui_kit::DevicePixels>,
        ) -> gpui_kit::Result<(gpui_kit::Size<gpui_kit::DevicePixels>, Vec<u8>)> {
            Ok((bounds.size, vec![255; (bounds.size.width.0 * bounds.size.height.0) as usize]))
        }
        fn layout_line(&self, text: &str, size: gpui_kit::Pixels, runs: &[gpui_kit::FontRun]) -> gpui_kit::LineLayout {
            gpui_kit::NoopTextSystem.layout_line(text, size, runs)
        }
        fn recommended_rendering_mode(&self, font: gpui_kit::FontId, size: gpui_kit::Pixels) -> gpui_kit::TextRenderingMode {
            gpui_kit::NoopTextSystem.recommended_rendering_mode(font, size)
        }
    }
    struct Sprites(Theme, fn(&Theme) -> gpui_kit::Stateful<Div>);
    impl Render for Sprites {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            (self.1)(&self.0)
        }
    }
    pub(super) fn sprites(view: fn(&Theme) -> gpui_kit::Stateful<Div>) -> (Theme, Vec<(gpui_kit::Hsla, gpui_kit::ScaledPixels)>) {
        let core = quiet(MockScenario::Showcase);
        let [theme, shown] = [(); 2].map(|_| Theme::new(&core.settings().theme()));
        core.shutdown();
        let mut app = gpui_kit::TestApp::with_text_system_and_assets(std::sync::Arc::new(GlyphBoxes), std::sync::Arc::new(crate::icons::Assets));
        app.update(base::init);
        let mut window = app.open_window(|_, _| Sprites(shown, view));
        window.draw();
        let drawn = window.update(|_, w, _| {
            w.painted_scene()
                .monochrome_sprites
                .iter()
                .map(|s| (s.color, s.bounds.size.height / w.scale_factor()))
                .collect()
        });
        (theme, drawn)
    }
    pub(super) fn fills(s: &Entity<Fixture>, color: crate::theme::ThemeColorName, cx: &mut VisualTestContext) -> usize {
        cx.update(|w, cx| {
            let fill = s.read(cx).theme.color(color);
            let mut shapes: Vec<_> = w
                .painted_scene()
                .quads
                .iter()
                .filter(|q| q.background.as_solid() == Some(fill))
                .map(|q| q.bounds)
                .collect();
            shapes.dedup();
            shapes.len()
        })
    }
    pub(super) fn frame(cx: &mut VisualTestContext, after: std::time::Duration) {
        cx.executor().advance_clock(after);
        cx.update(|w, cx| w.simulate_next_frame(cx));
        draw(cx);
    }
    pub(super) fn click(cx: &mut VisualTestContext, id: impl Into<ElementId>) {
        cx.update(|w, cx| w.click(id, cx));
        draw(cx);
    }
    pub(super) fn key(cx: &mut VisualTestContext, key: &str) {
        cx.update(|w, cx| w.press(key, cx));
        draw(cx);
    }
    pub(super) fn compose(cx: &mut VisualTestContext, input: &Entity<base::input::InputState>, text: &str) {
        cx.update(|w, cx| {
            let input = gpui_kit::ElementInputHandler::new(w.find_by_label("Name").bounds(), input.clone());
            gpui_kit::test::TestInput::new(input, w).compose_text(None, text, None, cx);
        });
        draw(cx);
    }

    #[gpui_kit::test]
    fn panel_output_wraps_and_follows_changes(cx: &mut TestAppContext) {
        #[derive(Default)]
        struct Output(gpui_kit::ScrollHandle);
        impl gpui_kit::Global for Output {}

        let (view, cx) = fixture(cx, 100, |f, cx| {
            let scroll = &cx.default_global::<Output>().0;
            div().w(px(180.)).when(!f.submitted.is_empty(), |e| {
                e.child(panel_output("output", f.submitted.clone(), scroll, &f.theme))
            })
        });
        let scroll = cx.update(|_, cx| cx.global::<Output>().0.clone());
        let set = |text: SharedString, cx: &mut VisualTestContext| {
            view.update(cx, |f, cx| {
                f.submitted = text;
                cx.notify();
            });
            draw(cx);
            scroll.bounds().size.height
        };
        let lines = "line\n".repeat(32);
        assert_eq!(set(lines.clone().into(), cx), px(192.));
        assert!(scroll.max_offset().y > px(0.));
        assert_eq!(scroll.offset().y, -scroll.max_offset().y);
        let one = set("first".into(), cx);
        assert_eq!(scroll.bounds_for_item(0).unwrap().origin - scroll.bounds().origin, point(px(8.), px(8.)));
        assert_eq!(scroll.offset().y, px(0.));
        let two = set("first\nsecond".into(), cx);
        assert_eq!((one, two), (px(31.), px(46.)));
        let wrapped = set("x".repeat(80).into(), cx);
        assert!(wrapped > two && wrapped < px(192.), "{wrapped:?}");
        assert_eq!(scroll.max_offset(), point(px(0.), px(0.)));
        let hit = scroll.bounds().origin + point(px(12.), px(12.));
        cx.simulate_mouse_move(hit, None, Default::default());
        assert!(cx.update(|w, cx| base::TextSelection::is_selectable_at(hit, w, cx)));
        let end = hit + point(px(50.), px(0.));
        cx.simulate_mouse_down(hit, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
        cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
        assert!(!cx.update(base::TextSelection::selected_text).is_empty());
        set(lines.clone().into(), cx);
        assert_eq!(scroll.offset().y, -scroll.max_offset().y);
        scroll.set_offset(point(px(0.), px(0.)));
        set(lines.clone().into(), cx);
        assert_eq!(scroll.offset().y, px(0.));
        set((lines + "last").into(), cx);
        assert_eq!(scroll.offset().y, -scroll.max_offset().y);
        crate::shell::tests::assert_static(cx);
    }

    #[gpui_kit::test]
    fn banner_progress_button_dismiss(cx: &mut TestAppContext) {
        let (f, cx) = fixture(cx, 100, |f, cx| {
            let a = cx.entity();
            let b = a.clone();
            div().child(
                panel_banner("Title", &f.theme)
                    .detail("Detail")
                    .symbol(Glyph::Info)
                    .alert()
                    .progress()
                    .button("action", "Action", move |_, _, cx| a.update(cx, |f, _| f.events.push(1)))
                    .dismiss("close", move |_, _, cx| b.update(cx, |f, _| f.events.push(2))),
            )
        });
        let spinner = cx.debug_bounds("banner-spinner").unwrap();
        let text = cx.debug_bounds("banner-text").unwrap();
        assert!(!text.is_empty());
        assert_eq!(spinner.size.width, px(16.));
        assert_eq!(text.left() - spinner.right(), px(8. + 16. + 8.));
        assert!((spinner.center().y - text.center().y).abs() <= px(1.));
        cx.simulate_visibility_change(gpui_kit::WindowVisibility::Hidden);
        crate::shell::tests::assert_static(cx);
        cx.simulate_visibility_change(gpui_kit::WindowVisibility::Visible);
        draw(cx);
        click(cx, "action");
        click(cx, "close");
        f.read_with(cx, |f, _| assert_eq!(f.events, [1, 2]));
    }
    #[test]
    fn a_caution_is_yellow_with_its_symbol() {
        let (theme, drawn) = sprites(|t| div().id("banner").child(panel_banner("Late", t).detail("Soon").caution()));
        let of = |name| drawn.iter().filter(|(color, _)| *color == theme.color(name)).count();
        assert_eq!((of(StatusWarn), of(TextTertiary)), ("Late".len() + 1, "Soon".len()));
    }
    #[gpui_kit::test]
    fn command_line_copies_on_click_only(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |f, _| {
            div()
                .w(px(280.))
                .child(command_line("copy", "first\nsecond\nthird", &f.theme).debug_selector(|| "command".into()))
        });
        let line = cx.debug_bounds("command").unwrap();
        let preview = cx.debug_bounds("command-preview").unwrap();
        assert!(!preview.is_empty() && preview.intersect(&line) == preview);
        let copy = cx.update(|w, _| w.find("copy").bounds());
        assert_eq!(copy.size, gpui_kit::size(px(24.), px(24.)));
        assert_eq!(copy.top() - line.top(), px(8.));
        assert_eq!(line.right() - copy.right(), px(4.));
        assert_eq!(line.size.height, px(61.));
        assert!(cx.update(|_, cx| cx.read_from_clipboard()).is_none());
        click(cx, "copy");
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().unwrap().text()).as_deref(),
            Some("first\nsecond\nthird")
        );
    }
    #[gpui_kit::test]
    fn inline_more_uses_icon_width(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |f, _| {
            div().child(
                icon_button("More", Glyph::DotsThree, IconButtonSize::Inline)
                    .id("more")
                    .look(IconLook::Bare)
                    .boxed(false)
                    .build(&f.theme),
            )
        });
        assert_eq!(cx.update(|w, _| w.find("more").bounds().size), gpui_kit::size(px(14.), px(24.)));
    }
    fn ink(cx: &mut VisualTestContext, bounds: gpui_kit::Bounds<gpui_kit::Pixels>) -> f32 {
        cx.update(|w, _| {
            let bounds = bounds.scale(w.scale_factor());
            let scene = w.painted_scene();
            let quads = scene.quads.iter().filter(|q| bounds.contains(&q.bounds.center())).flat_map(|q| {
                let border = (q.border_widths.left.0 > 0.).then_some(q.border_color.a);
                q.background.as_solid().map(|c| c.a).into_iter().chain(border)
            });
            let sprites = scene
                .monochrome_sprites
                .iter()
                .filter(|s| bounds.contains(&s.bounds.center()))
                .map(|s| s.color.a);
            quads.chain(sprites).fold(0., f32::max)
        })
    }
    #[gpui_kit::test]
    fn disabled_controls_draw_at_the_theme_opacity(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            let pair = |off: bool| if off { ButtonState::Disabled } else { ButtonState::Normal };
            div()
                .child(button("Enabled", ButtonKind::Secondary, ControlSize::Regular).build(t))
                .child(button("Disabled", ButtonKind::Secondary, ControlSize::Regular).disabled(true).build(t))
                .children([false, true].map(|off| checkbox(if off { "Check off" } else { "Check on" }, true, false, pair(off), t)))
                .children([false, true].map(|off| toggle(if off { "Switch off" } else { "Switch on" }, true, pair(off), t)))
                .children([false, true].map(|off| {
                    let title = if off { "Tab off" } else { "Tab on" };
                    nav_tabs(title, vec![Choice::new(title).disabled(off)], 0, t, |_, _, _| {})
                }))
                .children([false, true].map(|off| {
                    let title = if off { "Pick off" } else { "Pick on" };
                    dropdown(title, vec![Choice::new("Never").disabled(off)], 0, t, |_, _, _| {})
                }))
                .children([false, true].map(|off| {
                    let title = if off { "Trigger off" } else { "Trigger on" };
                    dropdown_trigger(title.into(), Some(&Choice::new("Never")), off, t)
                }))
        });
        let opacity = s.read_with(cx, |s, _| s.theme.metrics.disabled_opacity);
        let by_label = |label: &str, cx: &mut VisualTestContext| cx.update(|w, _| w.find_by_label(label).bounds());
        for (on, off) in [
            ("Enabled", "Disabled"),
            ("Check on", "Check off"),
            ("Switch on", "Switch off"),
            ("Tab on", "Tab off"),
            ("Pick on", "Pick off"),
            ("Trigger on", "Trigger off"),
        ] {
            let (on, off) = (by_label(on, cx), by_label(off, cx));
            let (on, off) = (ink(cx, on), ink(cx, off));
            assert!(on > 0. && (off / on - opacity).abs() < 0.01, "{on} {off}");
        }
    }
    #[gpui_kit::test]
    fn detail_group_header_spans_action(cx: &mut TestAppContext) {
        #[derive(IntoElement)]
        struct Header(Entity<Fixture>);
        impl RenderOnce for Header {
            fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
                let motion = self.0.read(cx).theme.motion;
                DetailGroup::new("section", motion, w, cx)
                    .with_action(control("right", "Right", &self.0.read(cx).theme).size(px(24.)))
                    .render("Logs".into(), None, div(), &self.0.read(cx).theme)
                    .w(px(300.))
            }
        }
        let (fixture, cx) = fixture(cx, 100, |_, cx| div().child(Header(cx.entity())));
        cx.update(|w, cx| {
            let action = w.find("right").bounds();
            let ink = fixture.read(cx).theme.host_detail_separator;
            let width = px(300.).scale(w.scale_factor());
            assert!(w.painted_scene().quads.iter().any(|q| {
                q.bounds.size.width == width
                    && q.bounds.right() >= action.right().scale(w.scale_factor())
                    && (q.background.as_solid() == Some(ink) || q.border_color == ink)
            }));
        });
    }
    #[test]
    fn form_widths_match_mac() {
        assert_eq!(
            [FORM_COMPACT, FORM_SMALL, FORM_CONFIGURATION, FORM_MEDIUM, FORM_LARGE],
            [448., 560., 684., 768., 960.]
        );
    }
    #[gpui_kit::test]
    fn code_editor_line_numbers(cx: &mut TestAppContext) {
        let (f, cx) = fixture(cx, 100, |_, _| div());

        let (state, cx) = cx.add_window_view(|w, cx| {
            let state = code_editor::state("Config", "one\ntwo", true, w, cx);
            EditorTest(state, f)
        });
        struct EditorTest(Entity<base::input::EditorState>, Entity<Fixture>);
        impl Render for EditorTest {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                code_editor(&self.0, &self.1.read(cx).theme)
            }
        }
        draw(cx);
        state.read_with(cx, |v, cx| {
            let s = v.0.read(cx);
            assert!(!s.is_editable());
            assert_eq!(s.text_origin_offset(), Some(px(50.)));
            assert_eq!(input_value(&v.0, cx), "one\ntwo");
        });
    }
    #[gpui_kit::test]
    fn date_time_field_bounds(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |_, _| div());
        cx.update(|w, cx| {
            let time = 1_795_932_120;
            let field = date_time::DateTimeField::new("Date", time, time - 60, time + 60, w, cx);
            for (delta, ok) in [(-86400, false), (-120, false), (-60, true), (0, true), (60, true), (120, false), (86400, false)] {
                field.update(cx, |f, cx| f.set(time + delta, w, cx));
                assert_eq!(field.read(cx).value(cx), ok.then_some(time + delta));
            }
        })
    }
    #[gpui_kit::test]
    fn output_view_follow_prepend_and_cached_matches(cx: &mut TestAppContext) {
        let (f, cx) = fixture(cx, 100, |_, _| div());

        struct Output(output_view::OutputView, Entity<Fixture>);
        impl Render for Output {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let t = &self.1.read(cx).theme;
                div().w_full().h(px(t.metrics.h20 * 6.)).child(self.0.view("output", t))
            }
        }
        let (v, cx) = cx.add_window_view(|_, _| Output(output_view::OutputView::new(1100), f));
        v.update(cx, |v, cx| {
            v.0.keyword("line");
            for i in 0..1000 {
                v.0.append(format!("line {i}"), true)
            }
            cx.notify();
        });
        draw(cx);
        cx.update(|w, _| {
            let scene = w.painted_scene();
            assert!(
                scene
                    .quads
                    .iter()
                    .any(|q| !q.bounds.is_empty() && q.background.as_solid() == Some(gpui_kit::yellow()))
            );
        });
        let scroll = v.read_with(cx, |v, _| v.0.scroll.clone());
        assert_eq!(scroll.is_scrolled_to_end(), Some(true));
        scroll.scroll_to_item_strict(500, gpui_kit::ScrollStrategy::Top);
        draw(cx);
        let first = scroll.logical_scroll_top_index();
        v.update(cx, |v, cx| {
            v.0.prepend(["line -2".into(), "line -1".into()]);
            cx.notify()
        });
        for _ in 0..20 {
            draw(cx)
        }
        assert_eq!(scroll.logical_scroll_top_index(), first + 2);
        v.update(cx, |v, _| {
            v.0.keyword("line");
            assert_eq!(v.0.scans(), 1002);
            v.0.keyword("500");
            assert_eq!(v.0.scans(), 2004);
        });
    }
}
