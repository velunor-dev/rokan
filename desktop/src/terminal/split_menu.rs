//! Mirrors SplitMenu.swift. The menu belongs to the pane that opened it.
use super::page::*;
use crate::icons::icon;
use gpui_kit::{Anchor, ElementId, SharedString};
use rokan_app::shortcuts::ShortcutAction;
const DIRECTIONS: [(Axis, bool, Glyph, &str, &str); 4] = [
    (Axis::Horizontal, true, Glyph::SquareHalfMirror, "ui-split-left", "ui-pane-move-left"),
    (Axis::Horizontal, false, Glyph::SquareHalf, "ui-split-right", "ui-pane-move-right"),
    (Axis::Vertical, true, Glyph::SquareHalfBottomFlip, "ui-split-up", "ui-pane-move-up"),
    (Axis::Vertical, false, Glyph::SquareHalfBottom, "ui-split-down", "ui-pane-move-down"),
];

#[derive(IntoElement)]
pub(super) struct SplitMenu {
    pub page: Entity<TerminalPage>,
    pub id: String,
    pub generation: u64,
    pub epoch: u64,
    pub shot: bool,
}
impl SplitMenu {
    fn list(&self, popup: Option<Entity<base::PopoverState>>, cx: &App) -> Div {
        let page = self.page.read(cx);
        let store = page.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let Some(tab) = active(store.sessions()) else { return div() };
        let alone = tab.leaves.len() < 2;
        let expanded = page.expanded.contains(&tab.id);
        let click = |op| {
            let popup = popup.clone();
            let page = self.page.downgrade();
            let id = self.id.clone();
            let stamp = (self.generation, self.epoch);
            move |_: &gpui_kit::ClickEvent, w: &mut Window, cx: &mut App| {
                if let Some(popup) = &popup {
                    popup.update(cx, |p, cx| p.dismiss(w, cx))
                }
                let _ = page.update(cx, |page, cx| {
                    if session(page.store.read(cx).sessions(), &id).is_some_and(|s| (s.generation, s.epoch) == stamp) {
                        page.op(&id, op, w, cx)
                    }
                });
            }
        };
        let inert = popup.is_none();
        let mut menu = ui::floating(theme).w(px(m.split_menu_width)).p(px(m.spacing[0])).flex().flex_col();
        let divider = || div().mx(px(m.spacing[1])).my(px(m.spacing[0])).h(px(m.separator)).bg(theme.color(Border));
        for (moving, label) in [(false, "ui-split-new"), (true, "ui-split-move")] {
            let disabled = moving && alone;
            menu = menu
                .child(
                    div()
                        .px(px(m.spacing[1]))
                        .py(px(m.spacing[0]))
                        .text_color(theme.color(TextTertiary))
                        .text_size(px(m.caption))
                        .child(t(label)),
                )
                .child(
                    div()
                        .flex()
                        .px(px(m.spacing[1]))
                        .pb(px(m.spacing[0]))
                        .children(DIRECTIONS.map(|(axis, before, glyph, split, mov)| {
                            let (label, op) = if moving {
                                (mov, Op::Move(axis, before))
                            } else {
                                (split, Op::Split(axis, before))
                            };
                            ui::icon_button(t(label), glyph, ui::IconButtonSize::Toolbar)
                                .id(label)
                                .frame(m.h28, m.radius_panel)
                                .disabled(disabled || inert)
                                .on_click(click(op))
                                .build(theme)
                                .w(px(m.split_tile_width))
                        })),
                )
                .child(divider());
        }
        for (label, op, disabled, glyph, action) in [
            (
                if expanded { "ui-restore-pane" } else { "ui-expand-pane" },
                Op::Expand,
                alone,
                Glyph::ArrowsOut,
                Some(ShortcutAction::ExpandPane),
            ),
            (
                "ui-pane-move-new-tab",
                Op::NewTab,
                alone,
                Glyph::AppWindow,
                Some(ShortcutAction::MovePaneToNewTab),
            ),
            ("ui-duplicate-split", Op::Split(Axis::Horizontal, false), false, Glyph::CopySimple, None),
            ("ui-close-pane", Op::Close, false, Glyph::X, Some(ShortcutAction::ClosePane)),
        ] {
            if matches!(op, Op::Close) {
                menu = menu.child(divider())
            }
            menu = menu.child(
                ui::control(label, t(label), theme)
                    .disabled(disabled || inert)
                    .h(px(m.h28))
                    .rounded(px(m.radius_panel))
                    .text_color(theme.color(if disabled { TextDisabled } else { Text }))
                    .when(!disabled, |e| e.hover(|s| s.bg(theme.color(HoverRow))))
                    .on_click(click(op))
                    .w_full()
                    .justify_start()
                    .px(px(m.spacing[1]))
                    .gap(px(m.spacing[2]))
                    .text_size(px(m.body))
                    .child(icon(glyph, px(m.icon), theme.color(if disabled { TextDisabled } else { TextEmphasis })))
                    .child(div().min_w_0().flex_1().truncate().child(t(label)))
                    .when_some(action.and_then(|a| super::toolbar::shortcut(store, a)), |e, shortcut| {
                        e.child(div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(shortcut))
                    }),
            );
        }
        menu
    }
}
impl RenderOnce for SplitMenu {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = ElementId::from(SharedString::from(format!("split-{}", self.id)));
        let state = w.use_keyed_state(id.clone(), cx, |_, _| false);
        let open = *state.read(cx) || self.shot;
        let theme = self.page.read(cx).store.read(cx).theme();
        let (tokens, gap, width) = (theme.motion, theme.metrics.spacing[0], theme.metrics.split_menu_width);
        let trigger = super::toolbar::tool("ui-split", Glyph::SquareSplitHorizontal)
            .selected(open)
            .press()
            .build(theme);
        let sample = motion::menu(&id, open, tokens, w, cx);
        let rise = sample.rise();
        let popup = base::Popover::new(id.clone())
            .anchor(Anchor::TopLeft)
            .offset(px(gap))
            .open(open)
            .on_position(sample.place())
            .trigger_with(move |_, _, _| trigger.into_any_element())
            .on_open_change(move |show, _, cx| {
                state.update(cx, |v, cx| {
                    *v = *show;
                    cx.notify()
                })
            });
        let surface = move |list: Div| list.opacity(sample.opacity).top(px(rise)).w(px(width));
        if !open && sample.opacity > 0. {
            return base::Popup::new((id, "exit"), popup)
                .anchor(Anchor::TopLeft)
                .offset(px(gap))
                .content(surface(self.list(None, cx)))
                .into_any_element();
        }
        popup.content(move |_, _, cx| surface(self.list(Some(cx.entity()), cx))).into_any_element()
    }
}
#[gpui_kit::test]
fn split_menu_actions(cx: &mut gpui_kit::TestAppContext) {
    use super::page::tests::{fixture, ready};
    use crate::{bridge::draw, shell::tests::shutdown};
    use gpui_kit::{
        MouseButton,
        test::{TestEventExt, TestWindowExt},
    };
    let (store, page, core, cx) = fixture(cx);
    let sessions = core.sessions();
    for (i, (_, _, _, split, _)) in DIRECTIONS.iter().enumerate() {
        let first = sessions.open_local();
        ready(&page, &first, cx);
        for (key, axis, before) in [(*split, i / 2, i % 2 == 0), (DIRECTIONS[i ^ 2].4, 1 - i / 2, i % 2 == 0)] {
            draw(cx);
            cx.update(|w, cx| {
                let point = w.find_all(SharedString::from(t("ui-split")))[0].bounds().center();
                w.pointer_down(point, MouseButton::Left, cx);
                w.pointer_up(point, MouseButton::Left, cx);
            });
            draw(cx);
            draw(cx);
            cx.update(|w, cx| w.click(key, cx));
            let state = sessions.state();
            let tab = active(&state).unwrap();
            assert_eq!(tab.leaves.len(), 2, "{key}");
            assert!(
                matches!(tab.layout, Pane::Split {axis: found, ..} if found == if axis == 0 { Axis::Horizontal } else { Axis::Vertical }),
                "{key}"
            );
            assert_eq!(tab.leaves[usize::from(!before)], tab.focused, "{key}");
            ready(&page, &tab.focused, cx);
        }
    }
    shutdown(&store, cx);
}
