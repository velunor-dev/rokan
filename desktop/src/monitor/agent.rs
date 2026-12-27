//! Mirrors RokanViews/Monitor/MonitorAgentRow.swift. Keep confirmation tied to the initiating host and lock epoch.
//! The lists of what stops with the agent and of what stays scroll inside a question that scrolls too. Each row has a focus
//! of its own, as the keyboard reveal brings a control into view in every area around it only when the focus goes from one to
//! another.
use super::*;
use crate::sheet;
use MonitorAgentState::*;
use std::{cell::Cell, rc::Rc};

pub fn install_agent(action: &crate::shortcuts::InstallAgent, w: &mut Window, cx: &mut App) {
    if let Some(root) = sheet::root(w, cx) {
        let store = root.read(cx).store.clone();
        change(&store, action.connection.clone(), Change::Install, cx);
    }
}
enum Change {
    Install,
    Uninstall { openssh: bool },
}
fn change(root: &Entity<Store>, id: String, change: Change, cx: &mut App) {
    let s = root.read(cx);
    if s.boot().lock.locked {
        return;
    }
    let monitor = s.core().monitor();
    let model = s.features.monitor.clone();
    model.update(cx, |m, cx| {
        if m.error.take().is_some() {
            cx.notify()
        }
    });
    cx.spawn(async move |cx| {
        let result = match change {
            Change::Install => monitor.install_agent(id.clone()).await,
            Change::Uninstall { openssh } => monitor.uninstall_agent(id.clone(), openssh).await,
        };
        if let Err(e) = result {
            model.update(cx, |m, cx| {
                m.error = Some((id, e.to_string()));
                cx.notify()
            });
        }
    })
    .detach()
}

pub(super) fn uninstall(root: Entity<Store>, connection: String, text: UninstallPrompt, w: &mut Window, cx: &mut App) {
    let remove_openssh = Rc::new(Cell::new(false));
    let chosen = remove_openssh.clone();
    sheet::ask(
        move |theme| {
            let dialog = ui::confirm_dialog(text.title.clone(), text.message.clone(), text.action.clone(), true).compact_text();
            let dialog = if text.openssh.is_some() { dialog.cancel_first() } else { dialog };
            let m = &theme.metrics;
            let warning = text.warning.as_ref().map(|warning| {
                div().debug_selector(|| "monitor-agent-uninstall-warning".into()).w_full().child(
                    ui::warning_text("agent-uninstall-warning", warning.clone(), theme)
                        .font_weight(crate::ui::SEMIBOLD)
                        .text_size(px(m.body))
                        .line_height(px(m.spacing[3])),
                )
            });
            let stops = text.stops_title.as_ref().map(|title| forwards("agent-stop", title, &text.stops, theme));
            let keeps = text.keeps_title.as_ref().map(|title| forwards("agent-keep", title, &text.keeps, theme));
            let openssh = text.openssh.as_ref().map(|option| {
                let chosen = chosen.clone();
                let on = chosen.get();
                let inset = (m.h24 - m.spacing[3]) / 2.;
                div()
                    .debug_selector(|| "agent-uninstall-openssh".into())
                    .flex()
                    .flex_col()
                    .items_start()
                    .child(
                        div()
                            .ml(px(-inset))
                            .child(
                                ui::labeled_checkbox(option.label.clone(), on, false, ui::ButtonState::Normal, theme).on_change(move |_, _, w, _| {
                                    chosen.set(!on);
                                    w.refresh()
                                }),
                            ),
                    )
                    .child(
                        div()
                            .pl(px(m.h24 + m.spacing[1] - inset))
                            .text_size(px(m.caption))
                            .text_color(theme.color(TextTertiary))
                            .child(div().debug_selector(|| "agent-uninstall-openssh-note".into()).child(option.note.clone())),
                    )
            });
            if warning.is_none() && stops.is_none() && keeps.is_none() && openssh.is_none() {
                return dialog;
            }
            let lists = div().flex().flex_col().gap(px(m.spacing[2]));
            dialog.detail(lists.children(warning).children(stops).children(keeps).children(openssh))
        },
        |_| true,
        move |yes, _, cx| {
            if yes {
                change(&root, connection, Change::Uninstall { openssh: remove_openssh.get() }, cx)
            }
        },
        w,
        cx,
    )
}
#[derive(IntoElement)]
struct Forwards {
    id: &'static str,
    title: String,
    heading: gpui_kit::Div,
    rows: Vec<gpui_kit::base::Button>,
    area: ui::Scroll,
}

fn forwards(id: &'static str, title: &str, lines: &[rokan_app::tunnels::HostForwardLine], theme: &Theme) -> Forwards {
    let m = &theme.metrics;
    let rows = lines.iter().enumerate().map(|(i, line)| {
        ui::control((id, i), format!("{} {}, {}", line.port, line.target, line.via), theme)
            .role(gpui_kit::Role::ListItem)
            .debug_selector(move || format!("{id}-{i}"))
            .flex_none()
            .w_full()
            .justify_start()
            .gap(px(m.spacing[1]))
            .h(px(m.h28))
            .px(px(m.spacing[2]))
            .child(
                ui::clipped("port", line.port.clone(), theme)
                    .min_w_0()
                    .max_w(gpui_kit::relative(0.5))
                    .font_family(theme.terminal_family.clone()),
            )
            .child(ui::clipped("target", line.target.clone(), theme).flex_1().min_w_0())
            .child(
                div()
                    .flex_none()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(line.via.clone()),
            )
    });
    let area = div()
        .max_h(px(m.h28 * 8.))
        .mx(px(-m.spacing[2]))
        .border_t(px(m.separator))
        .border_color(theme.color(Hairline));
    Forwards {
        id,
        title: title.to_owned(),
        rows: rows.collect(),
        area: ui::scroll((gpui_kit::ElementId::from(id), "list"), area, ui::ScrollAxis::Vertical),
        heading: div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[0]))
            .text_size(px(m.body))
            .text_color(theme.color(Text))
            .child(div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(title.to_owned())),
    }
}

impl RenderOnce for Forwards {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let len = self.rows.len();
        let state = w.use_keyed_state(self.id, cx, |_, cx| {
            let handles: Vec<_> = (0..len).map(|_| cx.focus_handle()).collect();
            (handles, 0)
        });
        let (handles, last) = state.read(cx).clone();
        let current = handles.iter().position(|handle| handle.is_focused(w)).unwrap_or(last);
        let rows = self.rows.into_iter().zip(&handles).enumerate();
        let rows = rows.map(|(i, (row, handle))| row.track_focus(handle).tab_stop(i == current));
        let list = self.area.role(gpui_kit::Role::List).aria_label(self.title).children(rows);
        self.heading.child(list.on_key_down(move |e, w, cx| {
            if let Some(row) = ui::arrows(Some(current), len).key(e, w, cx) {
                handles[row].focus(w, cx);
                state.update(cx, |state, cx| {
                    state.1 = row;
                    cx.notify()
                })
            }
        }))
    }
}

pub fn confirm(connection: String, w: &mut Window, cx: &mut App) {
    let Some(shell) = sheet::root(w, cx) else { return };
    let root = shell.read(cx).store.clone();
    let s = root.read(cx);
    let guard = crate::lock::Guard::new(s);
    let monitor = s.core().monitor();
    w.spawn(cx, async move |cx| {
        let Some(text) = monitor.uninstall_confirmation(connection.clone()).await else {
            return;
        };
        let _ = cx.update(|w, cx| {
            if guard.valid() && !root.read(cx).boot().lock.locked && sheet::top(shell.read(cx)).is_none() {
                uninstall(root, connection, text, w, cx)
            }
        });
    })
    .detach()
}
pub fn controls(id: &str, agent: &MonitorAgent, s: &Store, cx: &App) -> Div {
    row(id, agent, &agent_actions(agent.state, agent.failed), s, cx)
}
pub fn install_controls(id: &str, agent: &MonitorAgent, s: &Store, cx: &App) -> Div {
    let keys = agent_actions(agent.state, agent.failed);
    row(id, agent, keys.strip_suffix(&[MonitorAction::Uninstall]).unwrap_or(&keys), s, cx)
}
fn row(id: &str, agent: &MonitorAgent, keys: &[MonitorAction], s: &Store, cx: &App) -> Div {
    let theme = s.theme();
    let m = &theme.metrics;

    let busy = agent_busy(agent.state, agent.failed);
    let buttons = div().flex().flex_wrap().gap(px(m.spacing[1])).children(keys.iter().map(|&key| {
        let id = id.to_owned();
        let remove = key == MonitorAction::Uninstall;
        ui::button(
            t(&monitor_action_label(key)),
            if remove && agent.failed {
                ui::ButtonKind::Text
            } else {
                ui::ButtonKind::Secondary
            },
            ui::ControlSize::Compact,
        )
        .id(if remove { "monitor-agent-uninstall" } else { "monitor-agent-install" })
        .on_click(move |_, w, cx| {
            if remove {
                confirm(id.clone(), w, cx)
            } else {
                install_agent(&crate::shortcuts::InstallAgent { connection: id.clone() }, w, cx)
            }
        })
        .build(theme)
    }));
    let error = s.features.monitor.read(cx).error.as_ref().filter(|e| e.0 == id);
    let mut body = div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(m.spacing[1]))
        .px(px(m.spacing[3]))
        .py(px(m.spacing[1]))
        .text_size(px(m.caption))
        .border_t(px(m.separator))
        .border_color(theme.color(Separator))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .when(busy, |e| e.child(ui::spinner(theme)))
                .child(
                    div()
                        .debug_selector(|| "monitor-agent-state".into())
                        .flex_1()
                        .min_w_0()
                        .child(agent.text.clone()),
                ),
        );
    let detail = agent.detail.clone().map(|detail| {
        div()
            .debug_selector(|| "monitor-agent-detail".into())
            .text_color(theme.color(TextTertiary))
            .child(detail)
    });
    if agent.state == Absent {
        body = body.child(div().flex().items_center().children(detail.map(|e| e.flex_1().min_w_0())).child(buttons))
    } else {
        body = body.children(detail);
        if !keys.is_empty() {
            body = body.child(buttons)
        }
    }
    body.when(!agent.note.is_empty(), |e| {
        e.child(
            div()
                .text_color(theme.color(if agent.failed { StatusAlert } else { TextTertiary }))
                .child(agent.note.clone()),
        )
    })
    .when_some(error, |e, (_, msg)| e.child(ui::error_text_small("agent-error", msg.clone(), theme)))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::draw,
        shell::tests::{open, shutdown},
        shot::finish_frames,
    };
    use gpui_kit::{AnyView, TestAppContext, test::TestWindowExt as _};
    use rokan_app::backend::mock::MockScenario;

    fn prompt(stops: u16, keeps: u16) -> UninstallPrompt {
        let line = |port| rokan_app::tunnels::HostForwardLine {
            port: format!("[2001:db8:85a3:0:0:8a2e:370:7334]:{port}/TCP"),
            target: "→ prod-db-01".into(),
            via: "TLS · TCP".into(),
        };
        UninstallPrompt {
            warning: None,
            stops_title: (stops > 0).then(|| "These forwards stop".into()),
            stops: (1..=stops).map(line).collect(),
            keeps_title: (keeps > 0).then(|| "These forwards stay".into()),
            keeps: (1..=keeps).map(line).collect(),
            title: "Remove".into(),
            message: "Remove the agent. ".repeat(1 + 20 * usize::from(stops)),
            action: "Remove".into(),
            openssh: None,
        }
    }

    fn uninstall(root: &Entity<Store>, stops: u16, keeps: u16, w: &mut Window, cx: &mut App) -> AnyView {
        super::uninstall(root.clone(), String::new(), prompt(stops, keeps), w, cx);
        sheet::root(w, cx).unwrap().read(cx).sheet.clone().unwrap()
    }

    #[gpui_kit::test]
    fn confirm_over_a_form_keeps_its_layer_until_the_exit_ends(cx: &mut TestAppContext) {
        struct Form(Entity<Store>);
        impl Render for Form {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                ui::form_dialog("Form", None, div(), div(), self.0.read(cx).theme(), |_, _, _| {})
            }
        }
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        cx.update(|w, _| w.activate_window());
        draw(cx);
        cx.update(|w, cx| {
            assert!(sheet::present(cx.new(|_| Form(store.clone())).into(), w, cx));
            uninstall(&store, 0, 0, w, cx);
        });
        finish_frames(cx);
        let dialogs = |cx: &mut gpui_kit::VisualTestContext| {
            cx.update(|w, _| {
                gpui_kit::test::TestQueryExt::find_all_by_role(w, gpui_kit::Role::Dialog)
                    .iter()
                    .map(|d| (d.label().map(str::to_owned), d.focused()))
                    .collect::<Vec<_>>()
            })
        };
        let remove = (Some("Remove".to_owned()), Some(true));
        assert!(dialogs(cx).contains(&remove));
        cx.update(|w, cx| w.click("dialog-cancel", cx));
        draw(cx);
        let exiting = dialogs(cx);
        assert!(exiting.len() == 2 && exiting.contains(&remove), "{exiting:?}");
        finish_frames(cx);
        assert_eq!(dialogs(cx), [(Some("Form".to_owned()), Some(true))]);
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn the_removal_of_the_agent_lists_every_forward_that_stops_or_stays(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        cx.update(|w, _| w.activate_window());
        cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
        cx.update(|w, cx| uninstall(&store, 24, 2, w, cx));
        finish_frames(cx);
        let press = |key: &str, cx: &mut gpui_kit::VisualTestContext| {
            cx.update(|w, cx| w.press(key, cx));
            finish_frames(cx)
        };
        let shown = |list: &str, i: usize, cx: &mut gpui_kit::VisualTestContext| {
            let row = cx.debug_bounds(format!("{list}-{i}").leak()).unwrap();
            let [dialog, cancel] = ["confirm-dialog", "dialog-cancel"].map(|id| match id {
                "confirm-dialog" => cx.debug_bounds(id).unwrap(),
                _ => cx.update(|w, _| w.find(id).bounds()),
            });
            assert!(
                dialog.top() >= px(0.) && dialog.bottom() <= px(600.) && cancel.bottom() < dialog.bottom(),
                "{dialog:?}"
            );
            row.left() >= dialog.left() && row.right() <= dialog.right() && row.top() >= dialog.top() && row.bottom() <= cancel.top()
        };
        let content = |cx: &mut gpui_kit::VisualTestContext| cx.debug_bounds("dialog-text").unwrap().top();
        let top = content(cx);
        assert!(!shown("agent-stop", 0, cx));
        for (key, end) in [("pagedown", false), ("pageup", true)] {
            for _ in 0..10 {
                press(key, cx)
            }
            assert_eq!((shown("agent-stop", 0, cx), content(cx) == top), (!end, end), "{key}");
        }
        press("tab", cx);
        assert!(shown("agent-stop", 0, cx) && !shown("agent-stop", 23, cx));
        for _ in 0..23 {
            press("down", cx)
        }
        assert!(shown("agent-stop", 23, cx));
        assert_eq!(cx.update(|w, _| w.find(("agent-stop", 23usize)).focused()), Some(true));
        press("tab", cx);
        press("down", cx);
        assert_eq!(cx.update(|w, _| w.find(("agent-keep", 1usize)).focused()), Some(true));
        assert!(shown("agent-keep", 0, cx) && shown("agent-keep", 1, cx));
        cx.update(|w, cx| w.click("dialog-cancel", cx));
        finish_frames(cx);
        cx.update(|w, cx| uninstall(&store, 0, 1, w, cx));
        finish_frames(cx);
        assert!(shown("agent-keep", 0, cx) && cx.update(|w, _| w.try_find(("agent-stop", 0usize)).is_none()));
        assert!(shell.read_with(cx, |s, _| s.sheet.is_some()));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn each_state_says_its_detail_and_offers_its_actions(cx: &mut TestAppContext) {
        struct Rows(Entity<Store>, MonitorAgent);
        impl Render for Rows {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                controls("host", &self.1, self.0.read(cx), cx)
            }
        }
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        for (state, detail, install, uninstall) in [
            (Absent, Some("The agent runs as a Windows service."), Some(MonitorAction::Install), false),
            (Installing, Some("The agent runs as a Windows service."), None, false),
            (Blocked, Some("Security software removed the agent."), Some(MonitorAction::Retry), false),
            (Unsupported, Some("This user is not an administrator."), None, false),
            (Stopped, Some("The agent runs as a Windows service."), Some(MonitorAction::Reinstall), false),
            (Running, None, None, true),
        ] {
            let agent = MonitorAgent {
                state,
                text: "State".into(),
                note: String::new(),
                failed: false,
                detail: detail.map(str::to_owned),
                purpose: None,
                others: 0,
            };
            let view = cx.new(|_| Rows(store.clone(), agent));
            cx.update(|w, cx| assert!(sheet::present(view.into(), w, cx)));
            finish_frames(cx);
            cx.update(|w, _| {
                let label = w.try_find("monitor-agent-install").and_then(|e| e.label().map(str::to_owned));
                assert_eq!(label, install.map(|key| t(&monitor_action_label(key))), "{state:?}");
                assert_eq!(w.try_find("monitor-agent-uninstall").is_some(), uninstall, "{state:?}");
            });
            assert_eq!(cx.debug_bounds("monitor-agent-detail").is_some(), detail.is_some(), "{state:?}");
            #[allow(clippy::disallowed_methods)]
            cx.update(sheet::dismiss);
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_openssh_option_is_off_at_first_and_cancel_has_the_focus(cx: &mut TestAppContext) {
        use gpui_kit::test::TestQueryExt as _;
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        cx.update(|w, _| w.activate_window());
        let core = store.read_with(cx, |s, _| s.core().clone());
        let hosts = futures::executor::block_on(core.mock_desktops(rokan_app::backend::mock::MockDesktopScene::Mixed)).unwrap();
        for host in &hosts {
            core.sessions().connect(host.clone());
        }
        let running = |host: &String| core.monitor().agent(host.clone()).is_some_and(|agent| agent.state == Running);
        crate::shot::settles(cx, |_| hosts.iter().all(running));
        for (host, remove) in hosts.iter().zip([false, true]) {
            let text = UninstallPrompt {
                openssh: Some(OpensshOption {
                    label: "Remove OpenSSH".into(),
                    note: "Rokan can no longer connect.".into(),
                }),
                ..prompt(0, 0)
            };
            assert!(futures::executor::block_on(core.monitor().uninstall_confirmation(host.clone())).is_some());
            cx.update(|w, cx| super::uninstall(store.clone(), host.clone(), text, w, cx));
            finish_frames(cx);
            let checked = |cx: &mut gpui_kit::VisualTestContext| cx.update(|w, _| w.find_all_by_role(gpui_kit::Role::CheckBox)[0].checked());
            assert_eq!(checked(cx), Some(false));
            let [option, mark, label, note] =
                ["agent-uninstall-openssh", "checkbox-mark", "checkbox-label", "agent-uninstall-openssh-note"].map(|id| cx.debug_bounds(id).unwrap().left());
            assert_eq!((mark, note), (option, label));
            assert_eq!(cx.update(|w, _| w.find("dialog-cancel").focused()), Some(true));
            if remove {
                let label = cx.debug_bounds("checkbox-label").unwrap().center();
                cx.simulate_click(label, Default::default());
                finish_frames(cx);
                assert_eq!(checked(cx), Some(true));
            }
            cx.update(|w, cx| w.click("dialog-confirm", cx));
            crate::shot::settles(cx, |_| !running(host));
            crate::shot::settles(cx, |_| core.mock_calls("remove_openssh".into()) == u32::from(remove));
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn finished_exit_removes_only_this_sheet(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        cx.update(|w, _| w.activate_window());
        draw(cx);
        for underlay in [true, false] {
            let (below, exiting) = cx.update(|w, cx| {
                let below = underlay.then(|| cx.new(|_| gpui_kit::Empty).into());
                if let Some(below) = &below {
                    assert!(sheet::present(AnyView::clone(below), w, cx));
                }
                let view = uninstall(&store, 0, 0, w, cx);
                (below.map(|v: AnyView| v.entity_id()), view.entity_id())
            });
            finish_frames(cx);
            cx.update(|w, cx| w.click("dialog-cancel", cx));
            draw(cx);
            let above = (!underlay).then(|| {
                cx.update(|w, cx| {
                    let view: AnyView = cx.new(|_| gpui_kit::Empty).into();
                    assert!(sheet::push(view.clone(), w, cx));
                    view.entity_id()
                })
            });
            finish_frames(cx);
            shell.read_with(cx, |s, _| {
                assert_eq!(s.sheet.as_ref().map(|v| v.entity_id()), below.or(above), "underlay {underlay}");
                assert!(s.underlays.iter().all(|v| v.entity_id() != exiting) && s.underlays.is_empty());
            });
            shell.update(cx, |s, cx| {
                s.sheet = None;
                cx.notify()
            });
        }
        let motion = store.read_with(cx, |s, _| s.theme().motion);
        cx.update(|w, cx| uninstall(&store, 0, 0, w, cx));
        draw(cx);
        ui::assert_motion_timing(cx, "confirm-dialog", motion, |cx| {
            cx.update(|w, cx| w.click("dialog-cancel", cx));
            draw(cx)
        });
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn long_agent_texts_wrap(cx: &mut TestAppContext) {
        struct Narrow(gpui_kit::Entity<Store>, MonitorAgent);
        impl Render for Narrow {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let row = controls("host", &self.1, self.0.read(cx), cx);
                div()
                    .flex()
                    .child(div().debug_selector(|| "narrow".into()).w(px(240.)).flex().flex_col().child(row))
            }
        }
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        for state in [Absent, Installing] {
            let agent = MonitorAgent {
                state,
                text: "Install the agent on this host to keep a day of resource usage while disconnected.".into(),
                detail: Some("The agent runs in the background and is removed with one click at any time.".into()),
                purpose: None,
                note: String::new(),
                failed: false,
                others: 0,
            };
            let store = store.clone();
            let (_, view) = cx.add_window_view(|_, _| Narrow(store, agent));
            draw(view);
            let right = view.debug_bounds("narrow").unwrap().right();
            for text in ["monitor-agent-state", "monitor-agent-detail"] {
                assert!(view.debug_bounds(text).unwrap().right() <= right, "{text}");
            }
        }
        shutdown(&store, cx);
    }
}
