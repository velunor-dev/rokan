//! Mirrors TerminalToolbar.swift. Keep the split control available on inactive panes.
use super::{page::*, split_menu::SplitMenu};
pub(super) fn shortcut(store: &Store, action: rokan_app::shortcuts::ShortcutAction) -> Option<String> {
    store
        .shortcuts()
        .iter()
        .find(|s| s.action == action && !s.key.is_empty())
        .map(|s| display(s, std::env::consts::OS))
}
pub(super) fn tool(label: &str, glyph: Glyph) -> ui::IconButton {
    ui::icon_button(t(label), glyph, ui::IconButtonSize::Inline).look(ui::IconLook::Tool)
}
fn help(op: Op) -> Option<String> {
    Some(t(match op {
        Op::Duplicate => "ui-tip-duplicate-session",
        Op::SyncInput => "ui-sync-input-help",
        Op::ToggleBar => "ui-tip-command-bar",
        Op::End => "ui-tip-end-session",
        _ => return None,
    }))
}
impl TerminalPage {
    pub(super) fn toolbar(&self, tab: &TabView, s: &SessionView, compact: bool, cx: &Context<Self>) -> Div {
        let theme = self.store.read(cx).theme();
        let focused = s.id == tab.focused;
        let button = |label: &'static str, glyph, op| {
            let id = s.id.clone();
            tool(label, glyph)
                .when(matches!(op, Op::SyncInput), |b| b.selected(self.store.read(cx).sessions().sync_input))
                .when_some(help(op), |b, help| b.help(help))
                .on_click(cx.listener(move |p, _, w, cx| p.op(&id, op, w, cx)))
                .press()
                .build(theme)
        };
        div()
            .flex()
            .items_center()
            .flex_none()
            .when(focused && !compact, |e| {
                e.child(button("ui-duplicate-session", Glyph::CopySimple, Op::Duplicate))
            })
            .child(SplitMenu {
                page: cx.entity(),
                id: s.id.clone(),
                generation: s.generation,
                epoch: s.epoch,
                shot: self.shot == Some(crate::shot::ShotPage::SplitMenu) && tab.leaves.first() == Some(&s.id),
            })
            .when(focused && !compact, |e| {
                e.child(button("ui-action-sync-input", Glyph::Broadcast, Op::SyncInput))
                    .child(button("ui-action-find", Glyph::MagnifyingGlass, Op::Find))
            })
            .when(focused, |e| {
                let run = |op| {
                    let page = cx.weak_entity();
                    let id = s.id.clone();
                    move |w: &mut Window, cx: &mut App| {
                        let _ = page.update(cx, |p, cx| p.op(&id, op, w, cx));
                    }
                };
                let tipped = |mut item: ui::MenuItem, op| {
                    item.hint = help(op).map(Into::into);
                    item
                };
                let mut items = Vec::new();
                if compact {
                    items.extend(
                        [
                            ("ui-duplicate-session", Glyph::CopySimple, Op::Duplicate),
                            ("ui-action-sync-input", Glyph::Broadcast, Op::SyncInput),
                            ("ui-action-find", Glyph::MagnifyingGlass, Op::Find),
                        ]
                        .map(|(key, glyph, op)| tipped(ui::MenuItem::new(t(key), glyph, run(op)), op)),
                    )
                }
                items.push(tipped(
                    ui::MenuItem::choice(t("ui-action-command-bar"), self.bar_visible(cx), run(Op::ToggleBar)),
                    Op::ToggleBar,
                ));
                if s.keeping && s.status == SessionStatus::Connected {
                    let ending = self.store.read(cx).sessions().ending.is_some();
                    items.push(tipped(
                        ui::MenuItem::new(t("ui-action-end-session"), Glyph::StopCircle, run(Op::End)).disabled(ending),
                        Op::End,
                    ))
                }
                let trigger = tool("ui-more", Glyph::DotsThree).trigger(theme);
                let menu = ui::menu(items);
                if self.shot == Some(crate::shot::ShotPage::CommandBarMenu) {
                    e.child(
                        base::Popup::new("more-menu", trigger)
                            .offset(px(theme.metrics.spacing[0]))
                            .content(ui::floating(theme).child(menu.list(theme))),
                    )
                } else {
                    e.child(menu.build("more-menu", trigger, theme))
                }
            })
            .when(tab.leaves.len() > 1, |e| e.child(button("ui-close-pane", Glyph::X, Op::Close)))
    }
}
