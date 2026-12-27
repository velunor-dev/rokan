//! A plugin of the host: its page, or the task that installs, updates or removes it. The list of the sidebar comes with every
//! snapshot, the rest is read only while a plugin is shown. What installs or updates goes to `Plugins`, which asks for
//! consent with the dialogs of the page of all plugins; the rest belongs to the host.
use super::*;
use rokan_app::plugins::{
    list::{PluginButton, PluginCommand, PluginRow},
    page::{PluginBlock, PluginPage},
};
use ui::{ButtonKind, ControlSize, paged::PagedRows};

#[derive(Default)]
pub struct State {
    menu_sample: Option<std::rc::Rc<ui::MenuSample>>,
    pub(super) layout: plugin_page::Layout,
    pub(super) announce_end: bool,
    pub(super) output: ui::LiveOutput,
    pub(super) job: install::JobOutput,
    pub(super) shows_output: bool,
    pub(super) pending_output: bool,
    pub(super) pane: PluginsPane,
    pub(super) page: Option<PluginPage>,
    pub(super) dialog: Option<PluginDialog>,
    pub(super) rows: HashMap<String, PagedRows<plugin_page::Row>>,
    pub(super) language: String,
}
impl State {
    pub(super) fn clear(&mut self) {
        *self = Self::default()
    }
    pub(super) fn sync(&mut self, model: &ManageModel, old: &ManageSnapshot, n: &ManageSnapshot, reset: bool) -> bool {
        let lang = rokan_app::i18n::current();
        let reset = reset || self.language != lang;
        let pane = reset || old.plugins_version != n.plugins_version || old.work_version != n.work_version;
        let mut page = reset || old.plugin_page_version != n.plugin_page_version;
        if pane {
            self.language = lang;
            let next = model.plugins_state();
            if self.pane.selected != next.selected || self.pane.task.as_ref().map(|t| (t.run, t.stream)) != next.task.as_ref().map(|t| (t.run, t.stream)) {
                self.job = Default::default();
                self.output = Default::default();
                self.shows_output = false;
            }
            if self.pane.selected != next.selected {
                self.rows.clear();
                self.layout = Default::default();
                page = true;
            }
            let running = |pane: &PluginsPane| pane.task.as_ref().is_some_and(|t| t.tone == rokan_app::plugins::task::PluginTone::Running);
            self.announce_end = old.connection == n.connection
                && old.connection_version == n.connection_version
                && running(&self.pane)
                && !running(&next)
                && self
                    .pane
                    .task
                    .as_ref()
                    .zip(next.task.as_ref())
                    .is_some_and(|(a, b)| a.id == b.id && a.run.is_some() && a.run == b.run);
            self.pane = next;
        }
        if page {
            self.page = model.plugin_page();
            self.layout.sync(self.page.as_ref());
            let mut rows = HashMap::new();
            for block in self.page.iter().flat_map(|p| &p.blocks) {
                if let PluginBlock::Table { query, count, version, .. } = block {
                    let mut cache = self.rows.remove(query).unwrap_or_default();
                    cache.update(*version, *count, vec![*version; count.div_ceil(200) as usize]);
                    rows.insert(query.clone(), cache);
                }
            }
            self.rows = rows;
        }
        let dialog = reset || old.plugin_dialog_version != n.plugin_dialog_version;
        if dialog {
            self.dialog = model.plugin_dialog()
        }
        let output = (pane || old.plugin_output_version != n.plugin_output_version) && self.output_visible();
        self.pending_output |= output;
        pane || page || dialog || output
    }
    fn active(&self) -> Option<&PluginRow> {
        self.pane.rows.iter().find(|r| Some(&r.id) == self.pane.selected.as_ref())
    }
    pub(super) fn toolbar(root: &Entity<Store>, _: &mut Window, cx: &mut App) -> common::ManageToolbar {
        let theme = root.read(cx).theme();
        let store = &root.read(cx).features.manage;
        let s = &store.read(cx).plugins;
        let Some(row) = s.active().filter(|row| !row.menu.is_empty()) else {
            return Default::default();
        };
        let separator = row.menu.iter().position(|b| b.danger).filter(|at| *at > 0);
        let items = row.menu.iter().map(|b| {
            let (owner, id, command) = (store.clone(), row.id.clone(), b.command);
            let item = ui::MenuItem::new(b.title.clone(), crate::plugins::glyph(command), move |_, cx| {
                run(&owner, id.clone(), command, cx)
            });
            let mut item = item.disabled(b.blocked.is_some());
            item.destructive = b.danger;
            item
        });
        let trigger = ui::icon_button(t("plugin-view-more"), Glyph::DotsThree, ui::IconButtonSize::Toolbar)
            .id("plugins-more")
            .look(ui::IconLook::Bare)
            .trigger(theme);
        let mut menu = ui::menu(items.collect())
            .separators(separator.into_iter().collect())
            .action("plugins-commands", trigger, theme);
        menu.sample = s.menu_sample.clone();
        common::ManageToolbar {
            filters: None,
            actions: Some(menu.into_any_element()),
        }
    }
}
impl ManageStore {
    pub(crate) fn shows_plugin(&self, id: &str) -> bool {
        let loading = |block: &PluginBlock| match block {
            PluginBlock::Table { load, .. } | PluginBlock::Status { load, .. } => load.loading || !load.loaded && load.failure.is_none(),
            _ => false,
        };
        let page = self.plugins.page.as_ref().filter(|page| page.id == id);
        self.plugins.pane.view == Some(PluginView::Page) && page.is_some_and(|page| !page.blocks.iter().any(loading))
    }
}
fn width(w: &Window, cx: &App) -> f32 {
    sheet::root(w, cx)
        .and_then(|sh| sh.read(cx).dock())
        .map_or(0., |dock| dock.read(cx).center_width(w, cx))
}
fn run(store: &Entity<ManageStore>, id: String, command: PluginCommand, cx: &mut App) {
    use PluginCommand::*;
    store.update(cx, |m, cx| match command {
        Install | Update | Reinstall => m.library.run(id, command, Some(m.snapshot.connection.clone())),
        _ => m.started(m.model.run_plugin_command(id, command), cx),
    })
}
pub(super) fn dismiss(store: &Entity<ManageStore>, cx: &mut App) {
    store.update(cx, |m, cx| {
        m.model.dismiss_plugin_notice();
        m.update(cx)
    })
}
pub(super) fn command(store: &Entity<ManageStore>, id: &str, b: &PluginButton, size: ControlSize) -> ui::Button {
    let owner = store.clone();
    let id = id.to_owned();
    let command = b.command;
    let button = ui::button(b.title.clone(), ButtonKind::Secondary, size).on_click(move |_, _, cx| {
        cx.stop_propagation();
        run(&owner, id.clone(), command, cx)
    });
    match &b.blocked {
        Some(reason) => button.blocked(reason.clone().into()),
        None => button,
    }
}
pub(super) fn page(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> AnyElement {
    let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
    let theme = root.read(cx).theme();
    let m = &theme.metrics;
    let state = store.read(cx);
    let s = &state.plugins;
    let mut info = common::info_header(theme)
        .pr(px(m.spacing[2]))
        .debug_selector(|| "plugins-headline".into())
        .child(ui::clipped("plugins-headline", s.active().map_or_else(String::new, |r| r.headline.clone()), theme).min_w_0());
    if s.pane.loading {
        info = info.child(ui::spinner(theme))
    }
    if let Some(stamp) = s.page.as_ref().and_then(|p| p.read_at) {
        info = info.child(div().flex_1()).child(
            div()
                .font_features(ui::numeric())
                .child(tf("plugin-view-read-at", &[("time", Arg::Str(run_label(stamp as u64, stamp).time))])),
        )
    }
    if let Some(r) = s.active()
        && let Some(button) = &r.update
    {
        info = info
            .when(s.page.as_ref().is_none_or(|p| p.read_at.is_none()), |e| e.child(div().flex_1()))
            .when_some(r.update_text.clone(), |e, text| {
                e.child(div().text_color(theme.color(TextSecondary)).child(text))
            })
            .child(command(store, &r.id, button, ControlSize::Compact).id("plugins-update").build(theme))
    }
    let mut body = div()
        .size_full()
        .flex()
        .flex_col()
        .text_size(px(m.body))
        .text_color(theme.color(Text))
        .child(info);
    if let Some(n) = &s.pane.notice {
        let store = store.clone();
        body = body.child(
            ui::panel_banner(n.clone(), theme)
                .dismiss("plugins-dismiss", move |_, _, cx| dismiss(&store, cx))
                .into_element()
                .id("plugins-notice-banner")
                .role(gpui_kit::Role::Status)
                .aria_label(n.clone()),
        )
    }
    if let Some(task) = &s.pane.task {
        body = body.child(plugin_task::banner(store, task, s, theme))
    }
    body = body.child(firewall::feedback(store, s.pane.port_note.as_deref(), theme, cx));
    if s.output_visible() {
        return body.child(plugin_task::output(store, state, theme)).into_any_element();
    }
    match &s.pane.view {
        Some(PluginView::Page) => body = body.child(plugin_page::page(root.clone(), state, width(w, cx))),
        Some(PluginView::Notice { title, detail, raw, button }) => {
            let empty = ui::empty_state(Some(Glyph::Warning), title.clone(), Some((detail.clone().into(), m.h44 * 10.)), theme)
                .when_some(raw.as_ref(), |e, r| {
                    e.child(
                        div()
                            .font_family(theme.terminal_family.clone())
                            .text_size(px(m.caption))
                            .child(base::SelectableText::new("plugins-raw", r.clone())),
                    )
                })
                .when_some(button.as_ref(), |e, b| {
                    e.child(
                        command(store, &s.active().unwrap().id, b, ControlSize::Regular)
                            .id("plugins-notice-action")
                            .build(theme),
                    )
                });
            body = body.child(ui::scroll(
                "plugins-notice",
                div()
                    .flex_1()
                    .min_h_0()
                    .child(div().min_h_full().flex().flex_col().justify_center().child(empty)),
                ui::ScrollAxis::Vertical,
            ))
        }
        _ => {}
    }
    body.into_any_element()
}
pub(super) fn shot(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    use ShotPage::*;
    use rokan_app::backend::mock::PluginScene as S;
    let scene = match page {
        ManagePluginsStopped => Some(S::Stopped),
        ManagePluginsRunning | ManagePluginsNarrowTask => Some(S::Running),
        ManagePluginsScript => Some(S::RunningScript),
        ManagePluginsDone => Some(S::Done),
        ManagePluginsInstallFailed => Some(S::InstallFailed),
        ManagePluginsUpdateFailed => Some(S::UpdateFailed),
        ManagePluginsUninstallFailed | ManagePluginsForce => Some(S::UninstallFailed),
        ManagePluginsDamaged => Some(S::Damaged),
        _ => None,
    };
    if page.name().starts_with("manage-plugins-narrow") {
        w.resize(gpui_kit::size(px(960.), px(600.)))
    }
    shot::setup(page, &shell, w, cx);
    let root = shell.read(cx).store.read(cx);
    let store = root.features.manage.clone();
    let core = root.core().clone();
    let motion = root.theme().motion;
    w.spawn(cx, async move |cx| {
        let mut started = false;
        let mut prepared = false;
        let mut answered = false;
        for _ in 0..1200 {
            let Ok(done) = cx.update(|w, cx| {
                let m = store.read(cx);
                if m.snapshot.status != ManageStatus::Available || !m.model.settled() {
                    return false;
                }
                let host = m.snapshot.connection.as_str();
                if !started {
                    if let Some(scene) = scene
                        && !core.mock_plugins(host.into(), scene)
                    {
                        return false;
                    }
                    started = true;
                    store.update(cx, |m, cx| m.started(m.model.refresh_plugins(), cx));
                    return false;
                }
                let s = &m.plugins;
                let id = if page == ManagePluginsScript {
                    "node-exporter"
                } else if host.ends_with('0') {
                    "postgresql"
                } else {
                    "redis"
                };
                if m.section() != ManageSection::Plugins || s.pane.selected.as_deref() != Some(id) {
                    if m.snapshot.plugins_nav.iter().any(|p| p.id == id) {
                        store.update(cx, |m, cx| m.started(m.model.select_plugin(Some(id.into())), cx));
                    }
                    return false;
                }
                if s.pane.loading {
                    return false;
                }
                match page {
                    ManagePluginsDamaged => return matches!(s.pane.view, Some(PluginView::Notice { button: Some(_), .. })),
                    ManagePluginsRunning
                    | ManagePluginsScript
                    | ManagePluginsNarrowTask
                    | ManagePluginsInstallFailed
                    | ManagePluginsUninstallFailed
                    | ManagePluginsForce => {
                        if s.pane.view != Some(PluginView::Task) || s.pane.task.as_ref().is_none_or(|t| t.has_output && s.job.bytes.is_empty()) {
                            return false;
                        }
                    }
                    _ => {
                        if !m.shows_plugin(id) {
                            return false;
                        }
                        if matches!(page, ManagePluginsDone | ManagePluginsUpdateFailed) && s.pane.task.is_none() {
                            return false;
                        }
                    }
                }
                match page {
                    ManagePluginsStopped => {
                        if let Some(sample) = &s.menu_sample {
                            return sample.ready.get();
                        }
                        store.update(cx, |m, cx| {
                            m.plugins.menu_sample = Some(Default::default());
                            cx.notify()
                        });
                        return false;
                    }
                    ManagePluginsPage
                    | ManagePluginsRedis
                    | ManagePluginsNarrowPage
                    | ManagePluginsRunning
                    | ManagePluginsScript
                    | ManagePluginsNarrowTask
                    | ManagePluginsInstallFailed
                    | ManagePluginsUninstallFailed
                    | ManagePluginsDone
                    | ManagePluginsUpdateFailed => return shell.read(cx).sheet.is_none(),
                    _ => {}
                }
                if !prepared {
                    prepared = true;
                    store.update(cx, |m, cx| {
                        let work = match page {
                            ManagePluginsDelete => m.model.request_plugin_action("drop_database".into(), Some("billing".into())),
                            ManagePluginsAccess => m.model.request_plugin_action("access".into(), None),
                            ManagePluginsMemory => m.model.request_plugin_action("memory".into(), None),
                            ManagePluginsNarrowForm => m.model.request_plugin_action("create_database".into(), None),
                            ManagePluginsFieldError | ManagePluginsRefusedForm => m.model.request_plugin_action("create_role".into(), None),
                            _ => m.model.run_plugin_command(
                                id.into(),
                                if page == ManagePluginsForce {
                                    PluginCommand::ForceRemove
                                } else {
                                    PluginCommand::Uninstall
                                },
                            ),
                        };
                        m.started(work, cx)
                    });
                    return false;
                }
                let Some(view) = shell.read(cx).sheet.clone().filter(|v| ui::shows_dialog(v.entity_id(), cx)) else {
                    return false;
                };
                match s.dialog.as_ref() {
                    Some(PluginDialog::Action { form }) => {
                        let Ok(entity) = view.downcast::<plugin_form::Form>() else { return false };
                        if !matches!(page, ManagePluginsNarrowForm | ManagePluginsFieldError | ManagePluginsRefusedForm) {
                            return true;
                        }
                        if answered {
                            return page != ManagePluginsRefusedForm || form.issue.is_some();
                        }
                        answered = true;
                        entity.update(cx, |v, cx| v.sample(page, w, cx));
                        false
                    }
                    Some(PluginDialog::Uninstall { confirm }) => {
                        let Ok(review) = view.downcast::<plugin_sheets::Review>() else { return false };
                        if !review.read(cx).matches(confirm.ticket) {
                            return false;
                        }
                        if page == ManagePluginsUninstallData && !review.read(cx).ticks[2] {
                            review.update(cx, |v, cx| {
                                v.ticks[2] = true;
                                cx.notify()
                            });
                            return false;
                        }
                        true
                    }
                    _ => false,
                }
            }) else {
                return;
            };
            if done {
                let _ = cx.update(|w, _| page.after_transition(motion, w));
                return;
            }
            cx.background_executor().timer(Duration::from_millis(10)).await;
        }
    })
    .detach()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{
        bridge::draw,
        manage::tests::{Scene, host},
        shell::tests::shutdown,
    };
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
    use rokan_app::backend::mock::PluginScene as S;
    pub(in crate::manage) fn scene(cx: &mut TestAppContext, scene: S) -> (Scene, &mut VisualTestContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Services);
        assert!(s.core.mock_plugins(host(0), scene));
        s.store.update(cx, |m, cx| m.started(m.model.refresh_plugins(), cx));
        s.wait(cx, |m| m.model.settled());
        crate::shot::finish_frames(cx);
        (s, cx)
    }
    pub(in crate::manage) fn click(cx: &mut VisualTestContext, id: impl Into<gpui_kit::ElementId>) {
        let id = id.into();
        cx.update(|w, cx| w.click(id, cx));
        draw(cx)
    }
    #[gpui_kit::test]
    fn sidebar_lists_the_plugins_of_the_host(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::None);
        for scenario in [S::None, S::Stopped, S::Damaged, S::Running] {
            assert!(s.core.mock_plugins(host(0), scenario));
            futures::executor::block_on(s.core.manage().refresh_plugins().wait());
            s.store.update(cx, |m, cx| m.update(cx));
            crate::shot::finish_frames(cx);
            let nav = s.core.manage().state().plugins_nav;
            assert_eq!(cx.debug_bounds("manage-plugins-install").is_some(), nav.is_empty(), "{scenario:?}");
            for p in nav {
                let id = format!("manage-plugin-{}", p.id);
                let alert = cx.debug_bounds(format!("{id}-alert").leak());
                assert_eq!(alert.is_some(), p.alert && !p.busy, "{scenario:?} {id}");
                let label = p.mark.map_or_else(|| p.name.clone(), |mark| format!("{} · {mark}", p.name));
                cx.update(|w, _| assert_eq!(w.find(gpui_kit::SharedString::from(id)).label(), Some(label.as_str())));
            }
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn sidebar_opens_a_plugin_and_the_page_of_all(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::Stopped);
        cx.update(|w, _| w.activate_window());
        click(cx, "manage-plugin-postgresql");
        s.wait(cx, |m| m.shows_plugin("postgresql"));
        crate::shot::finish_frames(cx);
        cx.update(|w, _| {
            assert_eq!(w.find("manage-plugin-postgresql").selected(), Some(true));
            assert_ne!(w.find("manage-services").selected(), Some(true));
            assert_eq!(
                w.find("manage-plugins-add").label(),
                Some(format!("{}…", t("plugin-task-label-install")).as_str())
            );
        });
        crate::shot::press("up", cx);
        cx.update(|w, _| assert_eq!(w.find("manage-certs").focused(), Some(true), "one list for the arrow keys"));
        click(cx, "manage-plugins-add");
        crate::bridge::wait_until(cx, |cx| s.shell.read_with(cx, |sh, _| sh.page() == AppPage::Plugins));
        let plugins = s.core.plugins();
        plugins.run("redis".into(), PluginCommand::Install, None);
        let chosen = |target: &rokan_app::plugins::model::PluginTarget| target.on && target.host == host(0);
        crate::bridge::wait_until(cx, |_| match plugins.dialog() {
            Some(rokan_app::plugins::model::PluginsDialog::Install { confirm }) => confirm.targets.iter().any(chosen),
            _ => false,
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn damaged_offers_removal(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::Damaged);
        s.select("postgresql", cx);
        click(cx, "plugins-notice-action");
        s.wait(
            cx,
            |m| matches!(m.model.plugin_dialog(),Some(PluginDialog::Uninstall{confirm}) if confirm.force),
        );
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn failed_list_has_no_close(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::Stopped);
        s.select("postgresql", cx);
        s.store.update(cx, |m, cx| {
            m.plugins.pane.issue = Some(ManageIssue {
                message: "failed".into(),
                action: String::new(),
                detail: None,
            });
            cx.notify()
        });
        draw(cx);
        cx.update(|w, _| assert!(w.try_find("manage-dismiss").is_none()));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn headline_uses_clipped_text(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::Stopped);
        s.select("postgresql", cx);
        cx.update(|w, _| w.activate_window());
        let long = "longname".repeat(40);
        s.store.update(cx, |m, cx| {
            m.plugins.pane.rows[0].headline = long.clone();
            cx.notify()
        });
        draw(cx);
        cx.simulate_mouse_move(gpui_kit::point(px(400.), px(400.)), None, Default::default());
        draw(cx);
        let at = cx.debug_bounds("plugins-headline").unwrap().center();
        cx.simulate_mouse_move(at, None, Default::default());
        draw(cx);
        draw(cx);
        cx.executor().advance_clock(Duration::from_millis(500));
        draw(cx);
        draw(cx);
        assert_eq!(s.store.read_with(cx, |m, _| m.plugins.pane.rows[0].headline.clone()), long);
        assert!(cx.debug_bounds(format!("tooltip: {long}").leak()).is_some(), "{at:?}");
        shutdown(&s.root, cx)
    }
    crate::shot::shot_tests!(plugin_shots:
        ManagePluginsPage,
        ManagePluginsRedis,
        ManagePluginsStopped,
        ManagePluginsDelete,
        ManagePluginsMemory,
        ManagePluginsAccess,
        ManagePluginsFieldError,
        ManagePluginsRefusedForm,
        ManagePluginsRunning,
        ManagePluginsScript,
        ManagePluginsDone,
        ManagePluginsInstallFailed,
        ManagePluginsUpdateFailed,
        ManagePluginsUninstallFailed,
        ManagePluginsDamaged,
        ManagePluginsUninstall,
        ManagePluginsUninstallData,
        ManagePluginsForce,
        ManagePluginsNarrowPage,
        ManagePluginsNarrowForm,
        ManagePluginsNarrowTask,
    );
    fn plugin_shots(cx: &mut TestAppContext, page: ShotPage) {
        use ShotPage::*;
        let (s, cx) = Scene::open(cx, rokan_app::backend::mock::MockScenario::Management);
        cx.update(|w, cx| crate::shot::prepare(page, s.shell.clone(), w, cx));
        let size = cx.update(|w, _| w.bounds().size);
        cx.simulate_resize(size);
        crate::shot::wait_ready(cx);
        assert_eq!(s.store.read_with(cx, |m, _| m.section()), ManageSection::Plugins);
        if page.name().starts_with("manage-plugins-narrow") {
            cx.update(|w, _| assert_eq!(w.viewport_size(), gpui_kit::size(px(960.), px(600.))));
        }
        let selector = match page {
            ManagePluginsDelete | ManagePluginsUninstall | ManagePluginsUninstallData | ManagePluginsForce => "confirm-dialog",
            ManagePluginsFieldError => "plugins-error-password",
            ManagePluginsRefusedForm => "plugins-refused",
            ManagePluginsNarrowForm => "plugins-error-name",
            ManagePluginsMemory | ManagePluginsAccess => "form-dialog",
            ManagePluginsRunning | ManagePluginsScript | ManagePluginsNarrowTask | ManagePluginsInstallFailed | ManagePluginsUninstallFailed => {
                "plugins-output"
            }
            ManagePluginsDamaged => "plugins-headline",
            _ => "plugins-page",
        };
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
        shutdown(&s.root, cx)
    }
}
