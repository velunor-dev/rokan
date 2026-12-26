//! Mirrors RokanViews/Sidebar/SidebarTable.swift, SidebarRows.swift and SidebarCells.swift.
use super::*;
use rokan_app::{hosts::HostStatus, sessions::SessionTarget};
use std::ops::Range;

const SCOPES: [(Scope, &str, Glyph); 3] = [
    (Scope::All, "ui-scope-all", Glyph::HardDrives),
    (Scope::Favorites, "ui-scope-favorites", Glyph::Star),
    (Scope::Recent, "ui-scope-recent", Glyph::Clock),
];

impl Sidebar {
    pub(super) fn rows(&self, model: &[Line], range: Range<usize>, fold: Option<&lines::Fold>, w: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let h = s.hosts();
        let sessions = s.sessions();
        let scope = SCOPES.iter().position(|(scope, ..)| *scope == h.scope);
        let mut out = Vec::with_capacity(range.len());
        let animate = |row: AnyElement, index: usize| {
            let Some(f) = fold.filter(|f| f.range.contains(&index)) else { return row };
            let alpha = if f.stagger {
                ui::motion::row_progress(f.progress, index - f.range.start, f.range.len(), theme.motion)
            } else {
                f.progress
            };
            ui::folded(("sidebar-fold", index), f.open, div().size_full().overflow_hidden().opacity(alpha).child(row)).into_any_element()
        };
        let (mut start, mut first) = (0, None);
        for l in model {
            let offset = start;
            start += l.rows();
            if offset >= range.end {
                break;
            }
            if start <= range.start {
                continue;
            }
            let hosts = s.core().hosts();
            let item = match l {
                Line::Scope(i) => {
                    let (target, key, glyph) = SCOPES[*i].clone();
                    let count = [h.total, h.favorites, 0][*i];
                    let button = ui::sidebar_row(
                        ("scope", *i),
                        t(key),
                        icon(glyph, px(m.icon_small), theme.color(Icon)),
                        (count > 0).then(|| count.to_string().into()),
                        scope == Some(*i),
                        theme,
                    )
                    .on_click(move |_, _, _| hosts.set_scope(target.clone()));
                    let first = *first.get_or_insert(*i);
                    ui::sliding_row("sidebar-scope", *i, scope, button, theme).first(first).into_any_element()
                }
                Line::Title(key) => div()
                    .w_full()
                    .flex()
                    .h(px(m.h40))
                    .items_center()
                    .pl(px(m.spacing[2]))
                    .map(ui::heading(theme))
                    .child(div().flex_1().child(t(key)))
                    .when(*key == "ui-nav-forwards", |e| {
                        e.child(
                            ui::icon_button(t("ui-forward-new"), Glyph::Plus, ui::IconButtonSize::Inline)
                                .id("sidebar-forward-new")
                                .look(ui::IconLook::Tool)
                                .on_click(|_, w, cx| w.dispatch_action(Box::new(crate::shortcuts::NewForward { connection: None }), cx))
                                .build(theme),
                        )
                    })
                    .when(*key == "ui-sidebar-groups", |e| {
                        e.child(
                            ui::icon_button(t("ui-group-new"), Glyph::Plus, ui::IconButtonSize::Inline)
                                .on_click(cx.listener(|s, _, w, cx| s.start(None, w, cx)))
                                .build(theme),
                        )
                    })
                    .into_any_element(),
                Line::Name(depth) => {
                    let input = &self.naming.as_ref().unwrap().input;
                    div()
                        .debug_selector(|| "group-naming".into())
                        .pl(px(m.icon * *depth as f32))
                        .child(
                            ui::text_input(input, theme)
                                .on_escape(cx.listener(|s, _, _, cx| {
                                    s.naming = None;
                                    s.error = None;
                                    cx.notify();
                                    cx.stop_propagation()
                                }))
                                .build(),
                        )
                        .into_any_element()
                }
                Line::Group(g, d, open) => self.group(g, *d, *open, s, cx),
                Line::Heading(id, title, d, open) => {
                    let id = id.clone();
                    let open = *open;
                    ui::control(("heading", offset), title.clone(), theme)
                        .w_full()
                        .h(px(m.h32))
                        .justify_start()
                        .pl(px(m.spacing[2] + m.icon * *d as f32))
                        .map(ui::heading(theme))
                        .child(title.clone())
                        .on_click(cx.listener(move |s, _, _, cx| s.toggle(id.clone(), !open, cx)))
                        .into_any_element()
                }
                Line::Hosts(group, depth, _) => {
                    let from = range.start.saturating_sub(offset);
                    let n = range.end.min(start) - offset - from;
                    let page = hosts.group_hosts(group.clone(), from as u32, n as u32);
                    if page.revision != h.revision {
                        break;
                    }
                    for (i, host) in page.hosts.into_iter().enumerate() {
                        let selected = sessions
                            .sessions
                            .iter()
                            .any(|v| Some(&v.id) == sessions.focused.as_ref() && matches!(&v.target,SessionTarget::Ssh{connection,..} if connection==&host.id));
                        let id = host.id.clone();
                        let a = s.overview.clone();
                        let anchor = (self.menu_anchor.as_ref() == Some(&host.id)).then(|| (a.clone(), cx.entity(), host.id.clone()));
                        let (menu, sidebar, target) = (a.clone(), cx.entity(), host.id.clone());
                        let row = ui::sidebar_row(
                            ("sidebar-host", offset + from + i),
                            host.name,
                            overview::cells::dot(&host.status, theme, w, m.spacing[2]),
                            None,
                            selected,
                            theme,
                        )
                        .when(matches!(host.status, HostStatus::Connected { .. }), |e| e.font_weight(ui::SEMIBOLD))
                        .children(
                            crate::monitor::sidebar_usage(&id, s, cx)
                                .map(|(text, color)| div().font_features(ui::numeric()).text_color(theme.color(color)).child(text)),
                        )
                        .debug_selector(|| format!("sidebar-host-{}", host.id))
                        .pl(px(m.spacing[2] + m.icon * *depth as f32))
                        .when_some(anchor, |e, (menu, sidebar, id)| {
                            e.relative().child(ui::context_anchor(move |at, _, cx| {
                                sidebar.update(cx, |s, _| s.menu_anchor = None);
                                menu.update(cx, |s, cx| s.menu(vec![id], at, cx))
                            }))
                        });
                        let row = ui::context_area(row, move |opening, _, cx| match opening {
                            ui::Opening::Pointer(at) => menu.update(cx, |s, cx| s.menu(vec![target.clone()], at, cx)),
                            ui::Opening::Keyboard => sidebar.update(cx, |s, cx| {
                                s.menu_anchor = Some(target.clone());
                                cx.notify()
                            }),
                        })
                        .on_click(move |_, w, cx| {
                            a.update(cx, |s, cx| {
                                if !s.core.focus_host(id.clone()) {
                                    s.open(id.clone(), w, cx)
                                }
                            })
                        });
                        out.push(animate(row.into_any_element(), offset + from + i));
                    }
                    continue;
                }
                Line::Forward(i) => crate::forwards::sidebar_row(&self.store, *i, cx),
                Line::Session(i) => {
                    let session = &sessions.sessions[*i];
                    let title = if session.title.is_empty() {
                        session.name.clone()
                    } else {
                        session.title.clone()
                    };
                    let core = s.core().clone();
                    let id = session.id.clone();
                    let focus = move |_: &mut Window, _: &mut App| {
                        core.sessions().focus(id.clone());
                        core.navigate(AppPage::Terminal)
                    };
                    let switch = focus.clone();
                    let id = session.id.clone();
                    let core = s.core().clone();
                    let row = ui::sidebar_row(
                        ("sidebar-session", *i),
                        title,
                        crate::terminal::session_dot(session.dot, theme),
                        None,
                        false,
                        theme,
                    )
                    .when(session.notice.is_some(), |e| {
                        e.child(icon(Glyph::Bell, px(m.icon_small), theme.color(StatusAlert)))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .max_w(gpui_kit::relative(0.45))
                            .truncate()
                            .text_size(px(m.caption))
                            .text_color(theme.color(TextTertiary))
                            .child(session.name.clone()),
                    )
                    .on_click(move |_, w, cx| focus(w, cx));
                    let menu = vec![
                        ui::MenuItem::new(t("ui-session-switch"), Glyph::TerminalWindow, switch),
                        ui::MenuItem::new(t("ui-close"), Glyph::X, move |_, _| core.sessions().close_session(id.clone())),
                    ];
                    ui::menu(menu).context(("session-menu", *i), row, theme).into_any_element()
                }
                Line::Tags => div()
                    .flex()
                    .flex_wrap()
                    .gap(px(m.spacing[0]))
                    .px(px(m.spacing[1]))
                    .children(h.tag_counts.iter().enumerate().map(|(i, tag)| {
                        let scope = Scope::Tag { tag: tag.name.clone() };
                        let hosts = hosts.clone();
                        let chip = ui::control(("tag", i), tag.name.clone(), theme).rounded(px(m.radius_panel));
                        ui::selectable(chip, h.scope == scope, ui::RowKind::Nav, theme)
                            .child(ui::tag(format!("{} {}", tag.name, tag.count), theme).font_features(ui::numeric()))
                            .on_click(move |_, _, _| hosts.set_scope(scope.clone()))
                    }))
                    .into_any_element(),
            };
            out.push(animate(item, offset))
        }
        out
    }
    fn group(&self, g: &GroupNode, depth: usize, open: bool, s: &Store, cx: &Context<Self>) -> AnyElement {
        let theme = s.theme();
        let m = &theme.metrics;
        let scope = Scope::Group { id: g.id.clone() };
        let selected = s.hosts().scope == scope;
        let key = g.clone();
        let toggle = g.id.clone();
        let row = ui::sidebar_row(
            gpui_kit::SharedString::from(g.id.clone()),
            g.name.clone(),
            icon(Glyph::Folder, px(m.icon_small), theme.color(Icon)),
            Some(g.count.to_string().into()),
            selected,
            theme,
        )
        .debug_selector(|| format!("group-{}", g.name))
        .pl(px(m.h24 + depth as f32 * m.icon))
        .capture_key_down(cx.listener(move |s, e: &gpui_kit::KeyDownEvent, w, cx| {
            match e.keystroke.key.as_str() {
                "right" => s.toggle(Some(key.id.clone()), true, cx),
                "left" => s.toggle(Some(key.id.clone()), false, cx),
                "space" => s.toggle(Some(key.id.clone()), !open, cx),
                "enter" if selected => s.start(Some(&key), w, cx),
                "enter" => s.store.read(cx).core().hosts().set_scope(Scope::Group { id: key.id.clone() }),
                "delete" | "backspace" => s.store.read(cx).overview.clone().update(cx, |s, cx| s.ask(Question::Group(key.clone()), w, cx)),
                _ => return,
            }
            w.prevent_default();
            cx.stop_propagation()
        }))
        .on_click(cx.listener(move |s, _, _, cx| s.store.read(cx).core().hosts().set_scope(scope.clone())));
        let rename = g.clone();
        let view = cx.entity().downgrade();
        let remove = g.clone();
        let a = s.overview.clone();
        let mut delete = ui::MenuItem::new(t("ui-group-delete"), Glyph::Trash, move |w, cx| {
            a.update(cx, |s, cx| s.ask(Question::Group(remove.clone()), w, cx))
        });
        delete.destructive = true;
        let items = vec![
            ui::MenuItem::new(t("ui-group-rename"), Glyph::PencilSimple, move |w, cx| {
                let _ = view.update(cx, |s, cx| s.start(Some(&rename), w, cx));
            }),
            delete,
        ];
        let mut line =
            div()
                .w_full()
                .h(px(m.h32))
                .relative()
                .child(ui::menu(items).context(gpui_kit::SharedString::from(format!("group-menu-{}", g.id)), row, theme));
        if g.count > 0 || s.hosts().groups.iter().any(|c| c.parent.as_ref() == Some(&g.id)) {
            line = line.child(
                ui::control(
                    gpui_kit::SharedString::from(format!("expand-{}", g.id)),
                    t(if open { "ui-group-collapse" } else { "ui-group-expand" }),
                    theme,
                )
                .absolute()
                .top_0()
                .left(px(depth as f32 * m.icon))
                .h(px(m.h32))
                .w(px(m.h24))
                .tab_stop(false)
                .child(ui::caret(open, theme.metrics.icon_small, theme.color(Icon), theme))
                .on_click(cx.listener(move |s, _, _, cx| s.toggle(Some(toggle.clone()), !open, cx))),
            )
        }
        line.into_any_element()
    }
}
