//! Mirrors TabBar.swift. Resolve bulk-close targets against the menu's tab order.
use super::{page::*, pane_header::dot};
use crate::icons::icon;
use gpui_kit::{ElementId, SharedString};

#[derive(Clone, Copy)]
enum Close {
    This,
    Others,
    Left,
    Right,
}
impl Close {
    fn includes(self, i: usize, selected: usize) -> bool {
        match self {
            Self::This => i == selected,
            Self::Others => i != selected,
            Self::Left => i < selected,
            Self::Right => i > selected,
        }
    }
}
fn label(s: &SessionView) -> String {
    let mut label = s.title.clone();
    if s.target != SessionTarget::Local && s.name != label {
        label.push_str(" · ");
        label.push_str(&s.name)
    }
    if let Some(n) = s.panes {
        label.push_str(&format!("  ×{n}"))
    }
    if let Some(position) = &s.position {
        label.push_str(" · ");
        label.push_str(position)
    }
    label
}
fn close_menu(store: &Store, selected: usize) -> ui::Menu {
    ui::menu(
        [
            (Close::This, "ui-close"),
            (Close::Others, "ui-close-other-tabs"),
            (Close::Left, "ui-close-left-tabs"),
            (Close::Right, "ui-close-right-tabs"),
        ]
        .into_iter()
        .map(|(side, key)| {
            let ids: Vec<_> = store
                .sessions()
                .tabs
                .iter()
                .enumerate()
                .filter(|(i, _)| side.includes(*i, selected))
                .map(|(_, t)| t.id.clone())
                .collect();
            let disabled = ids.is_empty();
            let sessions = store.core().sessions();
            let mut item = ui::MenuItem::new(t(key), Glyph::X, move |_, _| {
                for id in &ids {
                    sessions.close_tab(id.clone())
                }
            })
            .disabled(disabled);
            if matches!(side, Close::This) {
                item.shortcut = super::toolbar::shortcut(store, rokan_app::shortcuts::ShortcutAction::CloseTab);
            }
            item
        })
        .collect(),
    )
    .separators(vec![1])
}
impl TerminalPage {
    pub(super) fn tabs(&self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut strip = ui::scroll("tabs", div().flex().items_end().min_w_0().flex_1(), ui::ScrollAxis::Horizontal).bare();
        for i in 0..self.store.read(cx).sessions().tabs.len() {
            let id = SharedString::from(self.store.read(cx).sessions().tabs[i].id.clone());
            let open = w.use_keyed_state(id.clone(), cx, |_, _| false);
            let keyboard = w.use_keyed_state(ElementId::NamedChild(ElementId::from(id.clone()).into(), "keyboard".into()), cx, |_, _| false);
            if self.shot == Some(crate::shot::ShotPage::TabMenu) && i == 2.min(self.store.read(cx).sessions().tabs.len() - 1) && !*open.read(cx) {
                open.update(cx, |o, _| *o = true)
            }
            let sample = motion::menu(&("tab-popup", i).into(), *open.read(cx), self.store.read(cx).theme().motion, w, cx);
            let store = self.store.read(cx);
            let snapshot = store.sessions();
            let tab = &snapshot.tabs[i];
            let theme = store.theme();
            let m = &theme.metrics;
            let selected = Some(&tab.id) == snapshot.active.as_ref();
            let sessions = store.core().sessions();
            let select = tab.id.clone();
            let close = tab.id.clone();
            let (context, from_keyboard) = (open.clone(), keyboard.clone());
            let tab_button = ui::control(("select-tab", i), tab.help.clone(), theme)
                .aria_selected(selected)
                .h_full()
                .min_w_0()
                .gap(px(m.spacing[1]))
                .child(
                    div()
                        .debug_selector(move || format!("tab-mark-{i}"))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(m.icon_small))
                        .child(match tab.dot {
                            Some(shown) => dot(shown, theme),
                            None => icon(Glyph::TerminalWindow, px(m.icon_small), theme.color(Icon)).into_any_element(),
                        }),
                )
                .child(div().truncate().child(tab.title.clone()))
                .when(tab.leaves.len() > 1, |e| {
                    e.child(div().text_size(px(m.count)).child(tab.leaves.len().to_string()))
                })
                .when(tab.receiving, |e| {
                    e.child(icon(Glyph::ArrowLineRight, px(m.icon_small), theme.color(StatusWarn)))
                })
                .on_click(move |_, _, _| sessions.select_tab(select.clone()));
            let sessions = store.core().sessions();
            let close_button = super::toolbar::tool("ui-close-tab", Glyph::X)
                .on_click(move |_, _, _| sessions.close_tab(close.clone()))
                .press()
                .build(theme);
            let row = div()
                .id(id)
                .debug_selector(move || format!("session-tab-{i}"))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .max_w(px(192. * m.scale))
                .h(px(m.h28))
                .px(px(m.spacing[2]))
                .group("session-tab")
                .rounded_t(px(m.radius))
                .border_t(px(m.separator))
                .border_x(px(m.separator))
                .border_color(gpui_kit::transparent_black())
                .text_color(theme.color(if selected { TextEmphasis } else { TextSecondary }))
                .when(selected, |e| e.bg(theme.color(Terminal)).border_color(theme.color(Separator)))
                .when(!selected, |e| e.hover(|s| s.bg(theme.color(HoverRow))));
            let row = ui::context_area(row, move |opening, _, cx| {
                from_keyboard.update(cx, |v, _| *v = opening == ui::Opening::Keyboard);
                context.update(cx, |v, cx| {
                    *v = true;
                    cx.notify()
                })
            })
            .child(
                ui::tooltip(("tab-tip", i), tab.help.clone(), tab_button, theme)
                    .min_w_0()
                    .when(selected && self.shot == Some(crate::shot::ShotPage::TooltipTerminalTab), |e| {
                        e.child(ui::pinned(tab.help.clone(), theme))
                    }),
            )
            .child(close_button.when(!selected, |b| b.invisible().group_hover("session-tab", |s| s.visible())))
            .when(*open.read(cx) || sample.opacity > 0., |e| {
                let corner = *keyboard.read(cx);
                e.child(
                    div()
                        .absolute()
                        .when(corner, |d| d.left_0().bottom_0())
                        .when(!corner, |d| d.left(gpui_kit::relative(0.5)).top(gpui_kit::relative(0.5)))
                        .child(close_menu(store, i).controlled(("tab-context", i).into(), open, sample, theme)),
                )
            });
            strip = strip.child(row)
        }
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let focused = store.sessions().focused.as_ref();
        let snapshot = store.sessions();
        let items = snapshot
            .tabs
            .iter()
            .flat_map(|tab| &tab.leaves)
            .filter_map(|id| session(snapshot, id))
            .map(|s| {
                let sessions = store.core().sessions();
                let id = s.id.clone();
                ui::MenuItem::choice(label(s), focused == Some(&s.id), move |_, _| sessions.focus(id.clone()))
            })
            .collect();
        let trigger = ui::control("all-sessions", t("ui-all-sessions"), theme)
            .gap(px(m.spacing[1]))
            .h(px(m.h28))
            .px(px(m.spacing[2]))
            .text_size(px(m.caption))
            .child(icon(Glyph::ListBullets, px(m.icon_small), theme.color(Icon)))
            .child(t("ui-all-sessions"))
            .child(div().text_color(theme.color(TextTertiary)).child(store.sessions().sessions.len().to_string()));
        div()
            .flex()
            .flex_none()
            .items_end()
            .size_full()
            .px(px(m.spacing[2]))
            .bg(theme.color(Panel))
            .border_b(px(m.separator))
            .border_color(theme.color(Separator))
            .child(
                strip.child(
                    super::toolbar::tool("ui-action-new-local-terminal", Glyph::Plus)
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(NewLocalTerminal), cx))
                        .build(theme),
                ),
            )
            .child(ui::menu(items).build("all-menu", trigger, theme))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{draw, wait_until};
    use gpui_kit::test::TestQueryExt as _;

    #[gpui_kit::test]
    fn tabs_share_one_layout_and_keep_a_long_title_inside(cx: &mut gpui_kit::TestAppContext) {
        let (store, shell, cx) = crate::shell::tests::open(cx, rokan_app::backend::mock::MockScenario::Populated { connections: 3, groups: 1 });
        let core = store.read_with(cx, |s, _| s.core().clone());
        let host = core.hosts().command_targets()[0].id.clone();
        core.sessions().connect(host);
        let local = core.sessions().open_local();
        shell.update_in(cx, |s, w, cx| s.show(Some(rokan_app::app::AppPage::Terminal), w, cx));
        let long = "a very long title that does not fit into a tab of the terminal page at all";
        wait_until(cx, |cx| {
            core.mock_feed(local.clone(), format!("\x1b]0;{long}\x07").into_bytes());
            store.read_with(cx, |s, _| s.sessions().tabs.len() == 2 && s.sessions().tabs[1].title.ends_with(long))
        });
        draw(cx);
        let closes = cx.update(|w, _| w.find_all_by_label(&t("ui-close-tab")).iter().map(|e| e.bounds()).collect::<Vec<_>>());
        let place = |mark, row, close: gpui_kit::Bounds<gpui_kit::Pixels>, cx: &mut gpui_kit::VisualTestContext| {
            let [mark, row] = [mark, row].map(|id| cx.debug_bounds(id).unwrap());
            (mark.left() - row.left(), mark.size, row.right() - close.right())
        };
        let ssh = place("tab-mark-0", "session-tab-0", closes[0], cx);
        let local = place("tab-mark-1", "session-tab-1", closes[1], cx);
        assert_eq!(ssh, local);
        crate::shell::tests::shutdown(&store, cx);
    }

    #[test]
    fn tab_bar_menu() {
        for (side, ids) in [(Close::Others, vec![0, 2]), (Close::Left, vec![0]), (Close::Right, vec![2])] {
            assert_eq!((0..3).filter(|&i| side.includes(i, 1)).collect::<Vec<_>>(), ids);
        }
    }
}
