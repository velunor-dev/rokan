//! Plugin rows and tabs share a single publication. Only embedded bundles supply icon paths.
use super::*;
use gpui_kit::{ScrollHandle, SharedString};
use rokan_app::plugins::{
    list::{PluginButton, PluginCommand, PluginRow, PluginStatus},
    page::{PluginBlock, PluginPage, PluginTable, plugin_columns},
};
use ui::{ButtonKind, ControlSize, paged::PagedRows};

#[derive(Default)]
pub struct State {
    menu_sample: Option<(bool, std::rc::Rc<ui::MenuSample>)>,
    pub(super) layout: plugin_page::Layout,
    pub(super) announce_end: bool,
    pub(super) reading: Option<usize>,
    pub(super) output: ui::LiveOutput,
    pub(super) job: install::JobOutput,
    pub(super) shows_output: bool,
    pub(super) pending_output: bool,
    pub(super) pane: PluginsPane,
    pub(super) page: Option<PluginPage>,
    pub(super) dialog: Option<PluginDialog>,
    pub(super) rows: HashMap<String, PagedRows<plugin_page::Row>>,
    pub(super) language: String,
    list: Vec<Row>,
    tabs: Vec<usize>,
    selected: usize,
    cursor: Option<usize>,
    focus_tab: std::cell::Cell<bool>,
    scroll: ScrollHandle,
}
struct Row {
    id: SharedString,
    tab: SharedString,
    action: SharedString,
    icon: Option<SharedString>,
    label: SharedString,
    name: SharedString,
    summary: SharedString,
    source: SharedString,
    version: SharedString,
    status: SharedString,
    note: Option<SharedString>,
    dot: ui::Status,
    ink: crate::theme::ThemeColorName,
    status_ink: crate::theme::ThemeColorName,
}
impl From<&PluginRow> for Row {
    fn from(r: &PluginRow) -> Self {
        let dot = match r.dot {
            ManageDot::Ok => ui::Status::Ok,
            ManageDot::Alert => ui::Status::Alert,
            ManageDot::Warn => ui::Status::Warn,
            ManageDot::Offline => ui::Status::Offline,
        };
        let mut label = format!("{}, {}", r.name, r.status_text);
        if let Some(n) = &r.note {
            label.push_str(", ");
            label.push_str(n);
        }
        Self {
            id: r.id.clone().into(),
            tab: format!("plugins-tab-item-{}", r.id).into(),
            action: format!("plugins-action-{}", r.id).into(),
            icon: r.icon.as_ref().map(|_| format!("plugins/{}.svg", r.id).into()),
            label: label.into(),
            name: r.name.clone().into(),
            summary: r.summary.clone().into(),
            source: r.source.clone().into(),
            version: r.version.clone().unwrap_or_else(|| "—".into()).into(),
            status: r.status_text.clone().into(),
            note: r.note.clone().map(Into::into),
            dot,
            ink: if r.status == PluginStatus::Unsupported { TextTertiary } else { Text },
            status_ink: match r.status {
                PluginStatus::NotInstalled | PluginStatus::Unsupported => TextTertiary,
                _ => dot.text(),
            },
        }
    }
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
            let cursor = self.cursor.and_then(|i| next.rows.iter().position(|r| r.id == self.list[i].id.as_ref()));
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
            if self.pane.selected != next.selected || self.cursor.is_some() && cursor.is_none() || running(&self.pane) && !running(&next) {
                self.focus_tab.set(true);
            }
            self.cursor = cursor;
            self.list = next.rows.iter().map(Row::from).collect();
            self.tabs = next.rows.iter().enumerate().filter_map(|(i, r)| r.tab.then_some(i)).collect();
            self.selected = self
                .tabs
                .iter()
                .position(|&i| Some(&next.rows[i].id) == next.selected.as_ref())
                .map_or(0, |i| i + 1);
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
            let next = model.plugin_dialog();
            if plugin_sheets::ticket(&self.dialog) != plugin_sheets::ticket(&next) {
                self.reading = None;
            }
            self.dialog = next
        }
        let output = (pane || old.plugin_output_version != n.plugin_output_version) && self.output_visible();
        self.pending_output |= output;
        pane || page || dialog || output
    }
    fn active(&self) -> Option<&PluginRow> {
        self.selected.checked_sub(1).map(|i| &self.pane.rows[self.tabs[i]])
    }
    pub(super) fn toolbar(root: &Entity<Store>, w: &mut Window, cx: &mut App) -> common::ManageToolbar {
        let entry = w
            .use_keyed_state("plugins-entry", cx, |_, cx| cx.focus_handle().tab_stop(false))
            .read(cx)
            .clone();
        let theme = root.read(cx).theme();
        let store = &root.read(cx).features.manage;
        let s = &store.read(cx).plugins;
        let m = &theme.metrics;
        let mut items = Vec::new();
        let mut separator = None;
        if let Some(r) = s.active() {
            for b in &r.menu {
                let glyph = match b.command {
                    PluginCommand::Files => Glyph::Folder,
                    PluginCommand::Uninstall | PluginCommand::ForceRemove => Glyph::Trash,
                    _ => Glyph::ArrowClockwise,
                };
                let owner = store.clone();
                let id = r.id.clone();
                let command = b.command;
                let mut item = ui::MenuItem::new(b.title.clone(), glyph, move |_, cx| run(&owner, id.clone(), command, cx)).disabled(b.blocked.is_some());
                item.destructive = b.danger;
                if b.danger && separator.is_none() && !items.is_empty() {
                    separator = Some(items.len())
                }
                items.push(item)
            }
        } else {
            let root = root.clone();
            let b = &s.pane.install_file;
            let mut item = ui::MenuItem::new(b.title.clone(), Glyph::FolderPlus, move |_, cx| pick(&root, cx)).disabled(b.blocked.is_some());
            item.id = Some("plugins-install-file".into());
            items.push(item)
        }
        let actions = (!items.is_empty()).then(|| {
            let trigger = ui::icon_button(t("plugin-view-more"), Glyph::DotsThree, ui::IconButtonSize::Toolbar)
                .id("plugins-more")
                .look(ui::IconLook::Bare)
                .trigger(theme);
            let mut menu = ui::menu(items)
                .separators(separator.into_iter().collect())
                .action("plugins-commands", trigger, theme);
            if let Some((false, sample)) = &s.menu_sample {
                menu.sample = Some(sample.clone())
            }
            menu.into_any_element()
        });
        let title: SharedString = sidebar::title(ManageSection::Plugins).into();
        let mut run = w.text_style().to_run(title.len());
        run.font.weight = ui::SEMIBOLD;
        let heading = f32::from(w.text_system().shape_line(title, px(m.title), &[run], None).width.ceil());
        let room = width(w, cx)
            - m.h32 * (1. + f32::from(actions.is_some()))
            - m.spacing[2]
            - m.spacing[0]
            - m.spacing[3]
            - m.spacing[1] * (3. + f32::from(actions.is_some()))
            - heading;
        let tab = |i: usize| {
            if i == 0 {
                ui::Choice::new(t("plugin-view-list"))
            } else {
                let idx = s.tabs[i - 1];
                let r = &s.pane.rows[idx];
                let mut choice = ui::Choice::new(s.list[idx].name.clone());
                choice.help = Some(r.name.clone());
                if r.busy {
                    choice.mark(ui::TabMark::Busy)
                } else if r.dot == ManageDot::Alert {
                    choice.mark(ui::TabMark::Alert)
                } else {
                    choice
                }
            }
        };
        let widths: Vec<_> = (0..=s.tabs.len()).map(|i| tab(i).width(i == s.selected, theme, w)).collect();
        let gap = m.spacing[3];
        let shown = ui::fitting(&widths, gap, m.h32, room, Some(s.selected));
        let selected = shown.iter().position(|&i| i == s.selected).unwrap();
        let mut strip = ui::panel_tabs("plugins-tabs", gap, shown.iter().copied().map(tab).collect(), selected, theme, |j, b| {
            let owner = store.clone();
            let row = shown[j].checked_sub(1).map(|i| &s.list[s.tabs[i]]);
            let id = row.map(|r| r.id.clone());
            b.id(row.map_or_else(|| SharedString::from("plugins-tab-list"), |r| r.tab.clone()))
                .when_some(row, |b, r| b.aria_description(r.status.clone()))
                .on_click(move |_, _, cx| select(&owner, id.as_ref(), cx))
        })
        .sliding(true);
        if shown.len() < widths.len() {
            let mut menu_id = String::from("plugins-overflow");
            let mut marked = false;
            let mut items = vec![];
            for (i, &idx) in s.tabs.iter().enumerate() {
                if shown.contains(&(i + 1)) {
                    continue;
                }
                let r = &s.list[idx];
                let id = r.id.clone();
                menu_id.push('/');
                menu_id.push_str(&r.id);
                marked |= tab(i + 1).mark.is_some();
                let owner = store.clone();
                let mut item = ui::MenuItem::new(r.name.clone(), Glyph::Puzzle, move |_, cx| select(&owner, Some(&id), cx));
                item.id = Some(SharedString::from(format!("plugins-overflow-{}", r.id)).into());
                item.svg = r.icon.clone();
                items.push(item)
            }
            let trigger = ui::icon_button(t("plugin-view-tab-more"), Glyph::DotsThree, ui::IconButtonSize::Toolbar)
                .id("plugins-tab-more")
                .look(ui::IconLook::Bare)
                .badge(marked)
                .trigger(theme);
            let count = items.len();
            let mut menu = ui::menu(items).action(SharedString::from(menu_id), trigger, theme);
            if let Some((true, sample)) = &s.menu_sample {
                menu.sample = Some(sample.clone())
            }
            strip = strip.trailing(m.h32, count, menu)
        }
        let filters = div().id("plugins-strip").track_focus(&entry).ml(px(gap)).child(strip);
        if s.dialog.is_none() && s.focus_tab.replace(false) {
            w.on_next_frame(move |w, cx| focus_tab(entry, w, cx));
        }
        common::ManageToolbar {
            filters: Some(filters.into_any_element()),
            actions,
        }
    }
}
fn focus_tab(entry: gpui_kit::FocusHandle, w: &mut Window, cx: &mut App) {
    if !entry.is_rendered(w) {
        return;
    }
    if sheet::root(w, cx).is_some_and(|sh| !sh.read(cx).leaving.is_empty()) {
        w.on_next_frame(move |w, cx| focus_tab(entry, w, cx));
    } else if !ui::any_dialog(w.window_handle().window_id(), cx) {
        entry.focus(w, cx);
        w.focus_next(cx)
    }
}
fn width(w: &Window, cx: &App) -> f32 {
    sheet::root(w, cx)
        .and_then(|sh| sh.read(cx).dock())
        .map_or(0., |dock| dock.read(cx).center_width(w, cx))
}
fn pick(root: &Entity<Store>, cx: &mut App) {
    let guard = crate::lock::Guard::new(root.read(cx));
    let owner = root.read(cx).features.manage.clone();
    owner.update(cx, |m, cx| {
        let generation = m.generation;
        let picker = crate::lock::choose_file(cx);
        cx.spawn(async move |weak, cx| {
            let result = picker.await;
            guard.apply(&weak, cx, |m, cx| {
                if generation != m.generation {
                    return;
                }
                match result {
                    Ok(Some(path)) => m.started(m.model.open_plugin_file(path.to_string_lossy().into_owned()), cx),
                    Ok(None) => {}
                    Err(message) => {
                        m.local_issue = Some(ManageIssue {
                            message,
                            action: String::new(),
                            detail: None,
                        });
                        cx.notify()
                    }
                }
            });
        })
        .detach()
    })
}
fn select(store: &Entity<ManageStore>, id: Option<&SharedString>, cx: &mut App) {
    store.update(cx, |m, cx| m.started(m.model.select_plugin(id.map(ToString::to_string)), cx))
}
pub(super) fn run(store: &Entity<ManageStore>, id: String, command: PluginCommand, cx: &mut App) {
    store.update(cx, |m, cx| m.started(m.model.run_plugin_command(id, command), cx))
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
        .child(ui::clipped("plugins-headline", s.active().map_or(&s.pane.headline, |r| &r.headline).clone(), theme).min_w_0());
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
        PluginView::Page => body = body.child(plugin_page::page(root.clone(), state, width(w, cx))),
        PluginView::List => body = body.child(list(store, state, width(w, cx), theme)),
        PluginView::Notice { title, detail, raw, button } => {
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
fn list(store: &Entity<ManageStore>, state: &ManageStore, width: f32, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let s = &state.plugins;
    let widths = plugin_columns(PluginTable::List, &[], width, m.scale);
    let cell = |i: usize| div().w(px(widths[i])).flex_none().truncate();
    let head = ui::panel_table_row(true, false, theme)
        .flex_none()
        .child(cell(0).child(t("plugin-view-name")))
        .when(widths[1] > 0., |e| {
            e.child(cell(1).debug_selector(|| "plugins-summary".into()).child(t("plugin-view-summary")))
        })
        .child(cell(2).child(t("plugin-view-source")))
        .child(cell(3).child(t("plugin-view-version")))
        .child(cell(4).child(t("plugin-view-status")));
    let owner = store.clone();
    let mut area = div().debug_selector(|| "plugins-list".into());
    for (i, r) in s.list.iter().enumerate() {
        let data = &s.pane.rows[i];
        let current = s.cursor == Some(i);
        let ink = theme.color(Icon);
        let svg = match &r.icon {
            Some(path) => gpui_kit::svg().path(path.clone()).size(px(m.icon)).text_color(ink),
            None => icon(Glyph::Puzzle, px(m.icon), ink),
        };
        let line = ui::panel_table_row(false, current, theme)
            .child(
                cell(0).flex().items_center().gap(px(m.spacing[1])).child(svg.flex_none()).child(
                    ui::clipped("name", r.name.clone(), theme)
                        .min_w_0()
                        .text_ellipsis_middle()
                        .text_color(theme.color(r.ink)),
                ),
            )
            .when(widths[1] > 0., |e| {
                e.child(
                    ui::clipped("summary", r.summary.clone(), theme)
                        .w(px(widths[1]))
                        .text_color(theme.color(TextSecondary)),
                )
            })
            .child(
                ui::clipped("source", r.source.clone(), theme)
                    .w(px(widths[2]))
                    .text_color(theme.color(TextSecondary)),
            )
            .child(
                ui::clipped("version", r.version.clone(), theme)
                    .w(px(widths[3]))
                    .font_family(theme.terminal_family.clone())
                    .text_color(theme.color(if data.version.is_some() { r.ink } else { TextTertiary })),
            )
            .child(
                cell(4)
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[1]))
                    .when(data.busy, |e| e.child(ui::spinner(theme)))
                    .when(!data.busy, |e| e.child(ui::status_dot("plugins-dot", r.dot, theme)))
                    .child(ui::clipped("status", r.status.clone(), theme).min_w_0().text_color(theme.color(r.status_ink)))
                    .when_some(r.note.clone(), |e, n| {
                        e.child(ui::clipped("note", n, theme).min_w_0().text_color(theme.color(TextTertiary)))
                    }),
            )
            .child(
                cell(5)
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(m.spacing[1]))
                    .when_some(data.button.as_ref(), |e, b| {
                        let button = command(store, &data.id, b, ControlSize::Compact).id(r.action.clone()).build(theme);
                        let owner = store.clone();
                        e.child(
                            div()
                                .id("plugins-action")
                                .on_key_down(move |e, w, cx| {
                                    owner.update(cx, |m, cx| {
                                        if let Some(next) = ui::arrows(Some(i), m.plugins.list.len())
                                            .reveal(&m.plugins.scroll)
                                            .focus(m.list.row())
                                            .key(e, w, cx)
                                        {
                                            m.plugins.cursor = Some(next);
                                            cx.notify()
                                        }
                                    })
                                })
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(button),
                        )
                    })
                    .when(data.tab, |e| e.child(ui::caret(false, m.icon_small, ink, theme))),
            );
        let click = store.clone();
        let id = r.id.clone();
        let trigger = ui::control(id.clone(), r.label.clone(), theme)
            .w_full()
            .h(px(m.h32))
            .child(line)
            .when(data.tab, |e| e.on_click(move |_, _, cx| select(&click, Some(&id), cx)));
        area = area.child(ui::list_nav::rove(
            ui::row_semantics(trigger, current, ui::RowKind::Table),
            current,
            &state.list,
        ))
    }
    area = area.child(
        div()
            .p(px(m.spacing[2]))
            .text_size(px(m.caption))
            .text_color(theme.color(TextTertiary))
            .line_height(px(m.h20))
            .children(s.pane.notes.iter().map(|n| div().child(n.clone()))),
    );
    let rows = ui::list_nav::roving(
        ui::scroll("plugins-rows", area, ui::ScrollAxis::Vertical).handle(&s.scroll),
        &state.list,
        s.cursor.is_some(),
        ui::RowKind::Table,
        t("plugin-view-list"),
    )
    .flex_1()
    .min_h_0()
    .on_key_down(move |e, w, cx| {
        owner.update(cx, |m, cx| {
            let s = &mut m.plugins;
            if let Some(i) = ui::arrows(s.cursor, s.list.len()).reveal(&s.scroll).focus(m.list.row()).key(e, w, cx) {
                s.cursor = Some(i);
                cx.notify()
            }
        })
    });
    div().flex_1().min_h_0().flex().flex_col().child(head).child(rows)
}
pub(super) fn shot(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    use ShotPage::*;
    use rokan_app::backend::mock::PluginScene as S;
    let scene = match page {
        ManagePluginsEmpty | ManagePluginsConfirm | ManagePluginsReader | ManagePluginsNarrowConfirm | ManagePluginsNarrowReader => Some(S::None),
        ManagePluginsTabs => Some(S::Many),
        ManagePluginsStopped => Some(S::Stopped),
        ManagePluginsRunning | ManagePluginsNarrowTask => Some(S::Running),
        ManagePluginsScript => Some(S::RunningScript),
        ManagePluginsDone => Some(S::Done),
        ManagePluginsInstallFailed => Some(S::InstallFailed),
        ManagePluginsUpdateFailed => Some(S::UpdateFailed),
        ManagePluginsUninstallFailed | ManagePluginsForce => Some(S::UninstallFailed),
        ManagePluginsDamaged => Some(S::Damaged),
        ManagePluginsRefused => Some(S::Refused),
        _ => None,
    };
    if page.name().starts_with("manage-plugins-narrow") {
        w.resize(gpui_kit::size(px(960.), px(600.)))
    } else if page == ManagePluginsTabs {
        w.resize(gpui_kit::size(px(960.), w.viewport_size().height))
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
                    store.update(cx, |m, cx| m.set_section(ManageSection::Plugins, cx));
                    return false;
                }
                let s = &m.plugins;
                if m.section() != ManageSection::Plugins || s.pane.loading || s.pane.rows.is_empty() {
                    return false;
                }
                let id = if page == ManagePluginsScript {
                    "node-exporter"
                } else if host.ends_with('0') {
                    "postgresql"
                } else {
                    "redis"
                };
                let list = matches!(
                    page,
                    ManagePlugins
                        | ManagePluginsEmpty
                        | ManagePluginsNarrow
                        | ManagePluginsTabs
                        | ManagePluginsFile
                        | ManagePluginsConfirm
                        | ManagePluginsReader
                        | ManagePluginsNarrowReader
                        | ManagePluginsNarrowConfirm
                );
                if !list && s.pane.selected.as_deref() != Some(id) {
                    store.update(cx, |m, cx| m.started(m.model.select_plugin(Some(id.into())), cx));
                    return false;
                }
                if list && s.pane.view != PluginView::List {
                    return false;
                }
                if !list {
                    match page {
                        ManagePluginsDamaged => return matches!(s.pane.view, PluginView::Notice { button: Some(_), .. }),
                        ManagePluginsRunning
                        | ManagePluginsScript
                        | ManagePluginsNarrowTask
                        | ManagePluginsInstallFailed
                        | ManagePluginsUninstallFailed
                        | ManagePluginsForce => {
                            if s.pane.view != PluginView::Task || s.pane.task.as_ref().is_none_or(|t| t.has_output && s.job.bytes.is_empty()) {
                                return false;
                            }
                        }
                        _ => {
                            if s.pane.view != PluginView::Page
                                || s.page.as_ref().is_none_or(|p| {
                                    p.id != id
                                        || p.blocks.iter().any(|b| match b {
                                            PluginBlock::Table { load, .. } | PluginBlock::Status { load, .. } => {
                                                load.loading || !load.loaded && load.failure.is_none()
                                            }
                                            _ => false,
                                        })
                                })
                            {
                                return false;
                            }
                            if matches!(page, ManagePluginsDone | ManagePluginsUpdateFailed) && s.pane.task.is_none() {
                                return false;
                            }
                        }
                    }
                }
                match page {
                    ManagePlugins | ManagePluginsStopped | ManagePluginsTabs => {
                        if let Some((_, sample)) = &s.menu_sample {
                            return sample.ready.get();
                        }
                        if s.focus_tab.get() {
                            return false;
                        }
                        store.update(cx, |m, cx| {
                            m.plugins.menu_sample = Some((page == ManagePluginsTabs, Default::default()));
                            cx.notify()
                        });
                        return false;
                    }
                    ManagePluginsEmpty
                    | ManagePluginsNarrow
                    | ManagePluginsPage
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
                            ManagePluginsFile => m
                                .model
                                .open_plugin_file(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/fixture-1.0.0.tar.gz").into()),
                            _ => m.model.run_plugin_command(
                                id.into(),
                                match page {
                                    ManagePluginsUpdate | ManagePluginsRefused => PluginCommand::Update,
                                    ManagePluginsUninstall | ManagePluginsUninstallData => PluginCommand::Uninstall,
                                    ManagePluginsForce => PluginCommand::ForceRemove,
                                    _ => PluginCommand::Install,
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
                    Some(PluginDialog::Install { confirm }) => {
                        if let Ok(reader) = view.clone().downcast::<plugin_sheets::Reader>() {
                            return reader.read(cx).editor.is_some();
                        }
                        let Ok(review) = view.downcast::<plugin_sheets::Review>() else { return false };
                        if !review.read(cx).matches(confirm.ticket) {
                            return false;
                        }
                        match page {
                            ManagePluginsReader | ManagePluginsNarrowReader => {
                                if s.reading.is_none()
                                    && let Some(index) = confirm.files.files.iter().position(|f| f.path == "server.js")
                                {
                                    store.update(cx, |m, cx| {
                                        m.plugins.reading = Some(index);
                                        cx.notify()
                                    })
                                }
                                false
                            }
                            ManagePluginsRefused => {
                                if confirm.ready && !answered {
                                    answered = true;
                                    let ticket = confirm.ticket;
                                    store.update(cx, |m, cx| m.started(m.model.answer_plugin_install(ticket, true, vec![]), cx))
                                }
                                false
                            }
                            _ => true,
                        }
                    }
                    Some(PluginDialog::Refused { ticket, .. }) => {
                        page == ManagePluginsRefused && view.downcast::<plugin_sheets::Review>().is_ok_and(|v| v.read(cx).matches(*ticket))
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
    use gpui_kit::{
        TestAppContext, VisualTestContext,
        test::{TestQueryExt, TestWindowExt},
    };
    use rokan_app::backend::mock::PluginScene as S;
    pub(in crate::manage) fn scene(cx: &mut TestAppContext, scene: S) -> (Scene, &mut VisualTestContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Services);
        assert!(s.core.mock_plugins(host(0), scene));
        s.store.update(cx, |m, cx| m.set_section(ManageSection::Plugins, cx));
        s.wait(cx, |m| m.model.settled());
        draw(cx);
        (s, cx)
    }
    pub(in crate::manage) fn click(cx: &mut VisualTestContext, id: impl Into<gpui_kit::ElementId>) {
        let id = id.into();
        cx.update(|w, cx| w.click(id, cx));
        draw(cx)
    }
    #[gpui_kit::test]
    fn list_shows_every_status(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::None);
        for scenario in [
            S::None,
            S::Stopped,
            S::InstallFailed,
            S::UpdateFailed,
            S::UninstallFailed,
            S::Damaged,
            S::Running,
        ] {
            assert!(s.core.mock_plugins(host(0), scenario));
            futures::executor::block_on(s.core.manage().refresh_plugins().wait());
            s.store.update(cx, |m, cx| m.update(cx));
            s.wait(cx, |m| m.model.settled());
            draw(cx);
            let pane = s.store.read_with(cx, |m, _| m.plugins.pane.clone());
            assert!(!pane.rows.is_empty());
            for r in pane.rows {
                cx.update(|w, cx| {
                    let row = w.find(gpui_kit::SharedString::from(r.id.clone()));
                    assert!(row.label().unwrap().contains(&r.status_text));
                    if !r.busy {
                        let status = match r.dot {
                            ManageDot::Ok => ui::Status::Ok,
                            ManageDot::Offline => ui::Status::Offline,
                            ManageDot::Alert => ui::Status::Alert,
                            ManageDot::Warn => ui::Status::Warn,
                        };
                        assert_eq!(
                            w.within(gpui_kit::SharedString::from(r.id)).find("plugins-dot").label(),
                            Some(s.root.read(cx).theme().status_names[status as usize].as_ref())
                        );
                    }
                });
            }
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn failed_and_absent_rows_have_their_own_colors(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::None);
        let mut row = s.store.read_with(cx, |m, _| m.plugins.pane.rows[0].clone());
        for (status, dot, ink, status_ink) in [
            (PluginStatus::Installed, ManageDot::Ok, Text, Text),
            (PluginStatus::Installing, ManageDot::Offline, Text, Text),
            (PluginStatus::NotInstalled, ManageDot::Offline, Text, TextTertiary),
            (PluginStatus::Unsupported, ManageDot::Offline, TextTertiary, TextTertiary),
            (PluginStatus::InstallFailed, ManageDot::Alert, Text, ui::Status::Alert.text()),
        ] {
            (row.status, row.dot) = (status, dot);
            let shown = Row::from(&row);
            assert_eq!((shown.ink, shown.status_ink), (ink, status_ink), "{status:?}");
        }
        row.version = None;
        assert_eq!(Row::from(&row).version, "—");
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn tabs_follow_the_list(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::Many);
        cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
        draw(cx);
        let pane = s.core.manage().plugins_state();
        let mut x = px(0.);
        for r in pane.rows.iter().filter(|r| r.tab) {
            if let Some(b) = cx.update(|w, _| {
                w.try_find(gpui_kit::SharedString::from(format!("plugins-tab-item-{}", r.id)))
                    .map(|v| v.bounds())
            }) {
                assert!(b.left() > x);
                x = b.left();
            }
        }
        assert!(x > px(0.));
        cx.update(|w, _| assert!(w.try_find("plugins-tab-more").is_some()));
        let id = pane.rows.last().unwrap().id.clone();
        click(cx, "plugins-tab-more");
        crate::shot::finish_frames(cx);
        click(cx, SharedString::from(format!("plugins-overflow-{id}")));
        draw(cx);
        assert!(
            cx.update(|w, _| w.try_find(gpui_kit::SharedString::from(format!("plugins-tab-item-{id}"))))
                .is_some()
        );
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn other_plugin_task_disables_install(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::Running);
        cx.update(|w, _| assert_eq!(w.find("plugins-action-redis").disabled(), Some(true)));
        assert!(s.core.manage().plugins_state().install_file.blocked.is_some());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn sidebar_count_turns_to_alert(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::Damaged);
        assert!(cx.debug_bounds("manage-plugins-alert").is_some());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn summary_hides_when_narrow(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::None);
        for (width, shown) in [(1440., true), (960., false)] {
            cx.simulate_resize(gpui_kit::size(px(width), px(600.)));
            draw(cx);
            assert!(cx.debug_bounds("plugins-list").is_some());
            assert_eq!(cx.debug_bounds("plugins-summary").is_some(), shown);
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn file_choice_reaches_the_model(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::None);
        for path in [
            None,
            Some(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../vendor/plugins/packages/redis-1.0.2.tar.gz")),
        ] {
            click(cx, "plugins-more");
            crate::shot::finish_frames(cx);
            click(cx, "plugins-install-file");
            let chosen = path.is_some();
            cx.simulate_path_prompt_response(move |_| path.map(|p| vec![p]));
            cx.run_until_parked();
            if chosen {
                s.wait(cx, |m| matches!(m.model.plugin_dialog(), Some(PluginDialog::Refused { refresh: false, .. })))
            } else {
                assert!(s.core.manage().plugin_dialog().is_none());
            }
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn damaged_offers_removal(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::Damaged);
        click(cx, "postgresql");
        click(cx, "plugins-notice-action");
        s.wait(
            cx,
            |m| matches!(m.model.plugin_dialog(),Some(PluginDialog::Uninstall{confirm}) if confirm.force),
        );
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn inline_action_does_not_open_the_row(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 4, ManageSection::Plugins);
        let r = s
            .core
            .manage()
            .plugins_state()
            .rows
            .into_iter()
            .find(|r| r.status == PluginStatus::UpdateAvailable)
            .unwrap();
        assert!(r.tab && r.button.as_ref().unwrap().command == PluginCommand::Update);
        click(cx, "plugins-action-redis");
        assert!(s.core.manage().plugins_state().selected.is_none());
        assert!(s.core.manage().plugin_dialog().is_some());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn language_change_draws_again(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::None);
        s.store.update(cx, |m, cx| {
            m.plugins.language.clear();
            m.plugins.list[0].label = "old language".into();
            m.update(cx)
        });
        draw(cx);
        s.store.read_with(cx, |m, _| {
            assert!(!m.plugins.language.is_empty());
            assert!(m.plugins.list[0].label.contains(&m.plugins.pane.rows[0].status_text));
        });
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn plugin_ids_never_alias_fixed_tabs(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::Stopped);
        let mut row = s.core.manage().plugins_state().rows.remove(0);
        for id in ["list", "more"] {
            row.id = id.into();
            assert_ne!(Row::from(&row).tab.as_ref(), format!("plugins-tab-{id}"))
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn failed_list_has_no_close(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::None);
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
    fn arrows_start_at_the_focused_button(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::None);
        let id = s.store.read_with(cx, |m, _| m.plugins.list[1].action.clone());
        for _ in 0..60 {
            if cx.update(|w, cx| {
                if w.find(id.clone()).focused() == Some(true) {
                    true
                } else {
                    w.focus_next(cx);
                    false
                }
            }) {
                break;
            }
            draw(cx)
        }
        cx.update(|w, cx| {
            assert_eq!(w.find(id).focused(), Some(true));
            w.press("up", cx)
        });
        draw(cx);
        assert_eq!(s.store.read_with(cx, |m, _| m.plugins.cursor), Some(0));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn overflow_entries_keep_identity(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::Many);
        cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
        draw(cx);
        click(cx, "plugins-tab-more");
        crate::shot::finish_frames(cx);
        let last = s.core.manage().plugins_state().rows.into_iter().rfind(|r| r.tab).unwrap();
        click(cx, gpui_kit::SharedString::from(format!("plugins-overflow-{}", last.id)));
        assert_eq!(s.core.manage().plugins_state().selected, Some(last.id));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn headline_uses_clipped_text(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::None);
        crate::shot::finish_frames(cx);
        cx.update(|w, _| w.activate_window());
        let long = "longname".repeat(40);
        s.store.update(cx, |m, cx| {
            m.plugins.pane.headline = long.clone();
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
        assert_eq!(s.store.read_with(cx, |m, _| m.plugins.pane.headline.clone()), long);
        assert!(cx.debug_bounds(format!("tooltip: {long}").leak()).is_some(), "{at:?}");
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn overflow_reorder_cannot_change_target(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::Many);
        cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
        draw(cx);
        click(cx, "plugins-tab-more");
        crate::shot::finish_frames(cx);
        cx.update(|w, cx| w.press("up", cx));
        draw(cx);
        cx.update(|w, _| assert_eq!(w.find(gpui_kit::SharedString::from("plugins-overflow-zabbix-agent")).selected(), Some(true)));
        let id = s.store.update(cx, |m, cx| {
            let t = &mut m.plugins.tabs;
            let n = t.len();
            let id = m.plugins.pane.rows[t[n - 1]].id.clone();
            t.swap(n - 1, n - 2);
            cx.notify();
            id
        });
        draw(cx);
        cx.update(|w, _| {
            let rows = w.find_all_by_role(gpui_kit::Role::MenuItem);
            assert!(rows.iter().all(|r| r.selected() != Some(true) || r.label() == Some("Zabbix Agent")))
        });
        cx.update(|w, cx| w.press("enter", cx));
        draw(cx);
        assert!(s.core.manage().plugins_state().selected.is_none_or(|selected| selected == id));
        shutdown(&s.root, cx)
    }
    crate::shot::shot_tests!(plugin_shots:
        ManagePlugins,
        ManagePluginsEmpty,
        ManagePluginsTabs,
        ManagePluginsPage,
        ManagePluginsRedis,
        ManagePluginsStopped,
        ManagePluginsDelete,
        ManagePluginsMemory,
        ManagePluginsAccess,
        ManagePluginsFieldError,
        ManagePluginsRefusedForm,
        ManagePluginsConfirm,
        ManagePluginsFile,
        ManagePluginsReader,
        ManagePluginsUpdate,
        ManagePluginsRefused,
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
        ManagePluginsNarrow,
        ManagePluginsNarrowPage,
        ManagePluginsNarrowForm,
        ManagePluginsNarrowConfirm,
        ManagePluginsNarrowReader,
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
            ManagePlugins | ManagePluginsEmpty | ManagePluginsNarrow | ManagePluginsTabs => "plugins-list",
            ManagePluginsDelete | ManagePluginsRefused | ManagePluginsUninstall | ManagePluginsUninstallData | ManagePluginsForce => "confirm-dialog",
            ManagePluginsFieldError => "plugins-error-password",
            ManagePluginsRefusedForm => "plugins-refused",
            ManagePluginsNarrowForm => "plugins-error-name",
            ManagePluginsMemory
            | ManagePluginsAccess
            | ManagePluginsReader
            | ManagePluginsNarrowReader
            | ManagePluginsFile
            | ManagePluginsConfirm
            | ManagePluginsNarrowConfirm
            | ManagePluginsUpdate => "form-dialog",
            ManagePluginsRunning | ManagePluginsScript | ManagePluginsNarrowTask | ManagePluginsInstallFailed | ManagePluginsUninstallFailed => {
                "plugins-output"
            }
            ManagePluginsDamaged => "plugins-headline",
            _ => "plugins-page",
        };
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
        cx.update(|w, _| match page {
            ManagePlugins => assert!(w.try_find("plugins-install-file").is_some()),
            ManagePluginsTabs => {
                assert_eq!(w.viewport_size().width, px(960.));
                assert!(w.try_find("plugins-overflow-zabbix-agent").is_some())
            }
            ManagePluginsReader | ManagePluginsNarrowReader => assert!(w.try_find("plugins-back").is_some()),
            _ => {}
        });
        shutdown(&s.root, cx)
    }
}
