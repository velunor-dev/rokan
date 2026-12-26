//! Mirrors ContainersPage.swift. Lifetime follows the page even when the bottom dock covers the center.
use super::*;
use ContainerStatus::*;
pub const TABS: [Tab; 4] = [Tab::Containers, Tab::Images, Tab::Volumes, Tab::Networks];
pub struct Page {
    pub root: Entity<Store>,
    active: bool,
    pub filter: usize,
    pub hidden: [HashSet<usize>; 4],
    pub collapsed: HashSet<String>,
    pub width: f32,
    pub last: Option<String>,
    pub tab: Tab,
    pub scroll: gpui_kit::ListState,
    pub focus: ui::list_nav::ListFocus,
}
impl Page {
    pub fn new(root: Entity<Store>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = root.read(cx).features.containers.clone();
        cx.observe_in(&root, w, |s, _, w, cx| s.sync(w, cx)).detach();
        cx.observe_window_visibility(w, |s, _, w, cx| s.sync(w, cx)).detach();
        cx.observe_in(&store, w, |s, store, w, cx| {
            if !s.active {
                return;
            }
            sheets::present(&s.root, w, cx);
            let c = store.read(cx);
            if c.snapshot.enter_ready
                && let Some(job) = c.model.take_enter()
            {
                enter(&c.model.clone(), Ok(job), w, cx)
            }
        })
        .detach();
        Self {
            root,
            active: false,
            filter: 0,
            hidden: Default::default(),
            collapsed: Default::default(),
            width: 0.,
            last: None,
            tab: Tab::Containers,
            scroll: gpui_kit::ListState::new(0, gpui_kit::ListAlignment::Top, w.viewport_size().height / 2.),
            focus: ui::list_nav::ListFocus::new(cx),
        }
    }
    fn sync(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let s = self.root.read(cx);
        let active = s.boot().page == AppPage::Containers && s.boot().screen == BootScreen::Shell;
        if !active && !self.active {
            return;
        }
        self.active = active;
        let store = s.features.containers.clone();
        let model = s.core().containers();
        if active {
            model.watch_default()
        } else {
            model.unwatch();
            self.last = None;
            self.filter = 0;
            self.collapsed.clear()
        }
        store.update(cx, |c, cx| {
            c.visibility(active && w.visibility().is_visible(), cx);
            c.refresh(cx)
        });
    }
}
pub fn state_view(state: &ContainersSnapshot, host: &str, user: &str, s: &Store) -> Div {
    let theme = s.theme();
    let m = &theme.metrics;
    let mut body = div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(m.spacing[2]))
        .flex_1()
        .text_color(theme.color(TextSecondary))
        .px(px(m.spacing[4]));
    if matches!(state.status, Connecting | Loading) {
        return body.child(t("containers-loading")).children((0..5).map(|_| {
            div()
                .flex()
                .gap(px(m.spacing[3]))
                .children([2., 4., 1.].map(|n| div().w(px(n * m.h44)).h(px(m.spacing[2])).rounded_full().bg(theme.color(HoverRow))))
        }));
    }
    let offline = state.status == ConnectionFailed
        && !state.interactive
        && s.core()
            .hosts()
            .row(state.connection.clone())
            .is_some_and(|r| r.status == rokan_app::hosts::HostStatus::Idle);
    let title = match state.status {
        Idle => t("ui-container-choose"),
        Empty => t("ui-container-empty"),
        NotInstalled => label("ui-container-missing", "host", host),
        PermissionDenied => label("ui-container-denied-user", "user", user),
        DaemonDown => t("ui-container-down"),
        ConnectionFailed if offline => label("ui-container-offline", "host", host),
        ConnectionFailed => t("ui-container-failed"),
        _ => state.message.clone(),
    };
    let detail = match state.status {
        PermissionDenied => label("ui-container-denied-hint", "user", user),
        Empty => t("ui-container-empty-hint"),
        _ if offline => s
            .core()
            .hosts()
            .row(state.connection.clone())
            .filter(|r| !r.last_used.is_empty())
            .map_or_else(|| t("ui-container-connect"), |r| label("ui-container-last", "when", &r.last_used)),
        _ => state.message.clone(),
    };
    body = body
        .child(icon(
            if state.status == PermissionDenied { Glyph::Lock } else { Glyph::Package },
            px(m.icon_small),
            theme.color(Icon),
        ))
        .child(
            div()
                .font_weight(ui::SEMIBOLD)
                .text_color(theme.color(TextEmphasis))
                .text_size(px(m.title))
                .child(title.clone()),
        )
        .when(!detail.is_empty() && detail != title, |e| {
            e.child(div().max_w(px(m.sheet_width * 0.75)).text_center().child(detail))
        });
    if let Some(command) = container_fix(state.status, user) {
        body = body.child(ui::command_line("docker-copy", command, theme).max_w(px(m.sheet_width * 0.75)))
    }
    let model = s.core().containers();
    if state.status == NotInstalled {
        body = body.child(
            ui::button(t("ui-container-install"), Secondary, ui::ControlSize::Regular)
                .on_click(|_, _, cx| cx.open_url("https://docs.docker.com/engine/install/"))
                .build(theme),
        )
    }
    body.when(matches!(state.status, PermissionDenied | DaemonDown | NotInstalled | ConnectionFailed), |e| {
        e.child(
            ui::button(
                t(if offline {
                    "ui-host-action-connect"
                } else if state.status == ConnectionFailed {
                    "ui-retry"
                } else {
                    "ui-container-check"
                }),
                Secondary,
                ui::ControlSize::Regular,
            )
            .on_click(move |_, _, _| model.retry())
            .build(theme),
        )
    })
}
fn toolbar(page: &Page, host: String, c: &ContainersStore, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let state = &c.snapshot;
    let tab = state.tab as usize;
    let ready = matches!(state.status, Ready | Empty);
    let counts = std::iter::once(c.containers.len() as u32).chain(state.counts.iter().copied());
    let narrow = page.width < m.h44 * 16.;
    let choices = ["ui-nav-containers", "ui-container-images", "ui-container-volumes", "ui-container-networks"]
        .into_iter()
        .enumerate()
        .map(|(i, k)| {
            let item = ui::Choice::new(t(k));
            if ready && let Some(n) = counts.clone().nth(i) {
                item.detail(n.to_string())
            } else {
                item
            }
        })
        .collect();
    let model = c.model.clone();
    let tabs = tabs("container-tab", choices, tab, theme, move |i| model.set_tab(TABS[i]));
    let mut bar = ui::panel_header(theme)
        .h(px(m.h44))
        .child(div().truncate().font_weight(crate::ui::SEMIBOLD).child(host))
        .child(tabs)
        .child(div().flex_1());
    if !ready {
        return bar;
    }
    for (kind, k, g) in [
        (ContainerSheet::Pull, "containers-pull", Glyph::ArrowLineDown),
        (ContainerSheet::Run, "containers-run", Glyph::Plus),
        (ContainerSheet::Volume, "containers-create-volume", Glyph::Plus),
        (ContainerSheet::Network, "containers-create-network", Glyph::Plus),
    ] {
        if !match kind {
            ContainerSheet::Pull => tab <= 1,
            ContainerSheet::Run => tab == 0,
            ContainerSheet::Volume => tab == 2,
            ContainerSheet::Network => tab == 3,
        } {
            continue;
        }
        let model = c.model.clone();
        let key = if kind == ContainerSheet::Pull && c.pull.running {
            "ui-container-pulling"
        } else {
            k
        };
        bar = if narrow {
            bar.child(
                ui::icon_button(t(key), g, ui::IconButtonSize::Inline)
                    .id(k)
                    .look(ui::IconLook::Bare)
                    .on_click(move |_, _, _| model.present(Some(kind), String::new()))
                    .build(theme),
            )
        } else {
            bar.child(
                ui::button(t(key), Secondary, ui::ControlSize::Regular)
                    .id(k)
                    .icon(g)
                    .on_click(move |_, _, _| model.present(Some(kind), String::new()))
                    .build(theme),
            )
        }
    }
    let mut menu = vec![];
    if state.tab == Tab::Images {
        let model = c.model.clone();
        menu.push(
            ui::MenuItem::new(t("ui-container-prune"), Glyph::Trash, move |_, _| {
                model.request_action(String::new(), ContainerAction::PruneImages)
            })
            .disabled(
                !c.rows()
                    .iter()
                    .any(|r| matches!(&r.1,ResourceRow::Image(i) if i.image.dangling&&i.disabled_reason.is_none())),
            ),
        )
    }
    let model = c.model.clone();
    menu.push(ui::MenuItem::new(t("containers-prune-system"), Glyph::Trash, move |_, _| model.request_prune()).disabled(state.estimating));
    for item in &mut menu {
        item.destructive = true
    }
    if state.tab == Tab::Images {
        menu.insert(0, ui::MenuItem::header(t("ui-container-cleanup")))
    }
    let model = c.model.clone();
    bar.when(state.estimating, |e| e.child(ui::spinner(theme))).child(more(menu, theme)).child(
        ui::icon_button(t("ui-files-refresh"), Glyph::ArrowClockwise, ui::IconButtonSize::Inline)
            .animate_icon()
            .id("docker-refresh")
            .look(ui::IconLook::Bare)
            .on_click(move |_, _, _| model.refresh())
            .build(theme),
    )
}
impl Render for Page {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.root.read(cx);
        let (tab, motion) = (s.features.containers.read(cx).snapshot.tab, s.theme().motion);
        let shown = ui::motion::swap("container-tab", tab, motion, w, cx);
        let s = self.root.read(cx);
        let c = s.features.containers.read(cx);
        let state = &c.snapshot;
        if state.tab != self.tab {
            self.tab = state.tab;
            self.filter = 0;
            self.last = None;
            self.collapsed.clear()
        }
        let theme = s.theme();
        let host = s.core().hosts().row(state.connection.clone());
        let name = c
            .sample_hosts
            .get(&state.connection)
            .cloned()
            .or_else(|| host.as_ref().map(|r| r.name.clone()))
            .unwrap_or_default();
        let user = if c.sample_hosts.is_empty() {
            host.as_ref().map_or("$USER", |h| h.user.as_str())
        } else {
            "deploy"
        };
        let width = self.width;
        let weak = cx.weak_entity();
        let mut body =
            div()
                .size_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .w_full()
                        .child(toolbar(self, name.clone(), c, theme))
                        .on_children_prepainted(move |bounds, _, cx| {
                            let measured = f32::from(bounds[0].size.width);
                            if width != measured {
                                let weak = weak.clone();
                                cx.defer(move |cx| {
                                    let _ = weak.update(cx, |p, cx| {
                                        p.width = measured;
                                        cx.notify()
                                    });
                                })
                            }
                        }),
                );
        if let Some(error) = &state.error {
            let model = c.model.clone();
            let version = state.disclosure_version;
            body = body.child(
                ui::panel_header(theme)
                    .child(ui::alert_text("containers-error", error.clone(), theme).flex_1().truncate())
                    .child(
                        ui::icon_button(t("ui-close"), Glyph::X, ui::IconButtonSize::Inline)
                            .id("dismiss-error")
                            .look(ui::IconLook::Bare)
                            .on_click(move |_, _, _| model.set_error(None, version))
                            .build(theme),
                    ),
            )
        }
        if state.status == Ready || state.status == Empty && state.tab != Tab::Containers {
            body.child(table::body(self, w, cx).opacity(shown))
        } else {
            body.child(state_view(state, &name, user, s).opacity(shown))
        }
    }
}
