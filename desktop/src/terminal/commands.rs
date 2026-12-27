//! Mirrors CommandPanel.swift. Reordering never crosses a group boundary.
//! The group of a plugin is read-only: its commands cannot be moved, and are only ever filled in.
use super::{command_bar::Apply, page::*};
use gpui_kit::{
    SharedString,
    base::input::{InputEvent, InputState},
};
use rokan_app::{
    i18n::{Arg, tf},
    settings::{QuickClick, QuickCommand, QuickGroup},
};
use std::collections::HashSet;

#[derive(Clone, PartialEq)]
struct Drag {
    group: String,
    id: String,
}

pub(super) struct Commands {
    store: Entity<Store>,
    filter: Option<Entity<InputState>>,
    groups: Vec<QuickGroup>,
    collapsed: HashSet<String>,
    error: Option<String>,
}
impl Commands {
    pub(super) fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let mut epoch = store.read(cx).lock_epoch;
        cx.observe(&store, move |s: &mut Self, store, cx| {
            if epoch != store.read(cx).lock_epoch {
                epoch = store.read(cx).lock_epoch;
                s.filter = None;
                s.collapsed.clear();
                s.error = None;
            }
            s.refresh(cx)
        })
        .detach();
        Self {
            groups: store.read(cx).quick_groups().to_vec(),
            store,
            filter: None,
            collapsed: HashSet::new(),
            error: None,
        }
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.filter.as_ref().map(|input| ui::input_value(input, cx).to_string());
        self.groups = self.store.read(cx).core().settings().quick_groups(query.unwrap_or_default());
        cx.notify()
    }
    fn reorder(&mut self, drag: &Drag, group: &str, id: &str, cx: &mut Context<Self>) {
        if drag.group != group || drag.id == id {
            return;
        }
        let settings = self.store.read(cx).core().settings();
        let guard = crate::lock::Guard::new(self.store.read(cx));
        let from = drag.id.clone();
        let to = id.to_owned();
        cx.spawn(async move |weak, cx| {
            let result = settings.move_quick_command(from, to).await;
            guard.apply(&weak, cx, |s, cx| {
                s.error = result.err().map(|e| e.to_string());
                cx.notify()
            });
        })
        .detach()
    }
    fn row(&self, item: &QuickCommand, list: Option<&ui::DragList<Drag>>, disabled: bool, cx: &Context<Self>) -> AnyElement {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let apply = |click| {
            let store = self.store.clone();
            let line = item.command.clone();
            move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| store.update(cx, |_, cx| cx.emit(Apply(line.clone(), click)))
        };
        let id = item.id.clone();
        let actions = div()
            .absolute()
            .right_0()
            .top_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(m.spacing[1]))
            .bg(theme.color(HoverRow))
            .child(
                ui::button(t("ui-quick-fill"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                    .disabled(disabled)
                    .on_click(apply(QuickClick::Fill))
                    .build(theme),
            )
            .when(list.is_some(), |e| {
                e.child(
                    ui::button(t("ui-batch-execute"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                        .icon(Glyph::Play)
                        .disabled(disabled)
                        .on_click(apply(QuickClick::Execute))
                        .build(theme),
                )
            });
        let row = div()
            .relative()
            .id(SharedString::from(id.clone()))
            .child(ui::RowHover)
            .h(px(m.h48))
            .hover(|s| s.bg(theme.color(HoverRow)))
            .child(
                ui::control("apply", format!("{} {}", item.name, item.command), theme)
                    .gap(px(m.spacing[0]))
                    .size_full()
                    .flex_col()
                    .items_start()
                    .px(px(m.spacing[2]))
                    .disabled(disabled)
                    .on_click(apply(item.click))
                    .child(
                        div()
                            .flex()
                            .gap(px(m.spacing[1]))
                            .child(div().truncate().child(item.name.clone()))
                            .when(item.click == QuickClick::Execute, |e| {
                                e.child(div().text_size(px(m.caption)).text_color(theme.color(StatusWarn)).child(t("ui-quick-direct")))
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(theme.terminal_family.clone())
                            .text_size(px(m.caption))
                            .text_color(theme.color(TextTertiary))
                            .child(item.command.clone()),
                    ),
            )
            .child(ui::hover_actions(actions, false, theme));
        let Some(list) = list else { return row.into_any_element() };
        let group = item.group.clone();
        let drag = list.item(Drag { group, id });
        let row = drag.handle(row);
        drag.row(row).into_any_element()
    }
}
fn manage(w: &mut Window, cx: &mut App) {
    w.dispatch_action(
        Box::new(OpenSettings {
            category: Some("quick-commands".into()),
        }),
        cx,
    )
}
pub(super) fn destination(snapshot: &SessionsSnapshot) -> (String, bool) {
    if snapshot.sync_input {
        let count = super::sync::receiving(snapshot);
        return (label_count("ui-sync-active".into(), count), count == 0);
    }
    match snapshot.focused.as_deref().and_then(|id| session(snapshot, id)) {
        Some(s) => (
            tf("ui-quick-target", &[("name", Arg::Str(s.name.clone()))]),
            s.status != SessionStatus::Connected,
        ),
        None => (t("ui-monitor-none"), true),
    }
}
impl Render for Commands {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = self.filter.get_or_insert_with(|| {
            let label = t("ui-quick-filter");
            let input = ui::input_state(label.clone(), label, false, w, cx);
            cx.subscribe(&input, |s, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    s.refresh(cx)
                }
            })
            .detach();
            input
        });
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let tokens = theme.motion;
        let mut root = div().size_full().flex().flex_col().child(
            ui::panel_header(theme)
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(ui::text_input(input, theme).icon(Glyph::MagnifyingGlass).search_field(false)),
                )
                .child(
                    ui::icon_button(t("ui-quick-create"), Glyph::Plus, ui::IconButtonSize::Inline)
                        .on_click(|_, w, cx| manage(w, cx))
                        .build(theme),
                )
                .child(ui::menu(vec![ui::MenuItem::new(t("ui-quick-manage"), Glyph::Gear, manage)]).build(
                    "quick-options",
                    super::toolbar::tool("ui-more", Glyph::DotsThree).trigger(theme),
                    theme,
                )),
        );
        let snapshot = store.sessions();
        let (target, disabled) = destination(snapshot);
        let footer = div()
            .id("quick-target")
            .role(gpui_kit::Role::Status)
            .px(px(m.spacing[2]))
            .h(px(m.h28))
            .truncate()
            .text_size(px(m.caption))
            .text_color(theme.color(if snapshot.sync_input { StatusWarn } else { TextTertiary }))
            .aria_label(target.clone())
            .child(target);
        if let Some(e) = &self.error {
            root = root.child(ui::error_text("commands-error", e.clone(), theme))
        }
        let mut list = ui::scroll("quick-list", div().flex_1().min_h_0(), ui::ScrollAxis::Vertical);
        if store.quick_groups().is_empty() {
            list = list.child(
                div()
                    .p(px(m.spacing[3]))
                    .flex()
                    .flex_col()
                    .gap(px(m.spacing[2]))
                    .child(t("ui-quick-empty"))
                    .child(t("ui-quick-empty-note"))
                    .child(
                        ui::button(t("ui-quick-create"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                            .on_click(|_, w, cx| manage(w, cx))
                            .build(theme),
                    ),
            )
        } else if self.groups.is_empty() {
            list = list.child(div().p(px(m.spacing[2])).child(t("ui-quick-no-results")))
        }
        let row_height = m.h48;
        let groups = self
            .groups
            .iter()
            .map(|group| {
                let closed = self.collapsed.contains(&group.name);
                let name = group.name.clone();
                let group_id = SharedString::from(format!("quick-{name}"));
                let selector = group_id.clone();
                let header = ui::disclosure(group_id.clone(), group.title.clone(), !closed)
                    .build(theme)
                    .debug_selector(move || selector.to_string())
                    .w_full()
                    .h(px(m.h28))
                    .justify_start()
                    .gap(px(m.spacing[1]))
                    .px(px(m.spacing[2]))
                    .map(ui::heading(theme))
                    .font_features(ui::numeric())
                    .child(group.title.clone())
                    .child(group.items.len().to_string())
                    .when(group.plugin, |e| {
                        let from = t("ui-plugins-from");
                        e.aria_description(from.clone())
                            .child(div().ml_auto().font_weight(gpui_kit::FontWeight::NORMAL).child(from))
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if !s.collapsed.remove(&name) {
                            s.collapsed.insert(name.clone());
                        }
                        cx.notify()
                    }));
                let drag = ui::DragList::new(
                    group_id.clone(),
                    gpui_kit::Axis::Vertical,
                    theme,
                    cx.listener(|p, (from, to): &(Drag, Drag), _, cx| p.reorder(from, &to.group, &to.id, cx)),
                );
                let drag = (!group.plugin).then_some(&drag);
                let children = group.items.iter().map(|row| self.row(row, drag, disabled, cx)).collect::<Vec<_>>();
                (group_id, header, closed, children)
            })
            .collect::<Vec<_>>();
        for (index, (id, header, closed, children)) in groups.into_iter().enumerate() {
            let count = children.len();
            let fold = motion::expansion(id, !closed, tokens, w, cx).rows(count);
            let fades = fold.fades("quick-row", index, w, cx);
            list = list.child(header);
            if fold.shown() {
                let mut body = div().overflow_hidden().h(px(fold.height(count as f32 * row_height)));
                for (i, row) in children.into_iter().enumerate() {
                    body = body.child(div().h(px(row_height)).opacity(fades.row(i)).child(row));
                }
                list = list.child(fold.body(("quick-body", index), body));
            }
        }
        root.child(list).child(footer)
    }
}
#[gpui_kit::test]
fn lock_forgets_quick_filter(cx: &mut gpui_kit::TestAppContext) {
    let (store, _, core, cx) = super::page::tests::fixture(cx);
    futures::executor::block_on(core.set_password(None, "test".into())).unwrap();
    let panel = cx.update(|w, cx| {
        cx.new(|cx| {
            let mut panel = Commands::new(store.clone(), cx);
            let input = ui::input_state(t("ui-quick-filter"), t("ui-quick-filter"), false, w, cx);
            ui::fill_input(&input, "query", w, cx);
            panel.filter = Some(input);
            panel
        })
    });
    futures::executor::block_on(core.lock());
    let drag = Drag {
        group: "g".into(),
        id: "a".into(),
    };
    panel.update(cx, |s, cx| s.reorder(&drag, "g", "b", cx));
    crate::bridge::wait_until(cx, |cx| panel.read_with(cx, |s, _| s.filter.is_none()));
    cx.run_until_parked();
    assert!(panel.read_with(cx, |s, _| s.error.is_none()));
    crate::shell::tests::shutdown(&store, cx);
}
#[gpui_kit::test]
fn fill_over_execute_sends_only_fill(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    struct Row(Entity<Commands>, Vec<QuickClick>);
    impl Render for Row {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0.update(cx, |panel, cx| {
                let drag = ui::DragList::new("test", gpui_kit::Axis::Vertical, panel.store.read(cx).theme(), |_, _, _| {});
                let item = QuickCommand {
                    id: "direct".into(),
                    name: "Direct".into(),
                    command: "test".into(),
                    group: String::new(),
                    click: QuickClick::Execute,
                    modified: 0,
                };
                div().w(px(420.)).child(panel.row(&item, Some(&drag), false, cx))
            })
        }
    }
    let store = super::page::tests::fixture(cx).0;
    let (row, cx) = cx.add_window_view(|_, cx| {
        cx.subscribe(&store, |row: &mut Row, _, event: &Apply, _| row.1.push(event.1)).detach();
        Row(cx.new(|cx| Commands::new(store.clone(), cx)), Vec::new())
    });
    cx.update(|w, _| w.activate_window());
    crate::bridge::draw(cx);
    cx.simulate_mouse_move(gpui_kit::point(px(30.), px(22.)), None, Default::default());
    crate::shot::finish_frames(cx);
    let at = cx.update(|w, _| w.find(SharedString::from(t("ui-quick-fill"))).bounds().center());
    cx.simulate_mouse_move(at, None, Default::default());
    cx.simulate_click(at, Default::default());
    assert_eq!(row.read_with(cx, |row, _| row.1.clone()), [QuickClick::Fill]);
    crate::shell::tests::shutdown(&store, cx);
}
