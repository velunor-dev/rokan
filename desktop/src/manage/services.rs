//! Mirrors ManageStore.syncServices and Services.swift. The services of a Windows host can only be read and have no detail,
//! so the core selects none; `browsed` is the row the arrows go on from there.
use super::*;
use ServiceAction::*;
use common::{ManageRow, ManageSearch, ManageToolbar};
use gpui_kit::{SharedString, UniformListScrollHandle};

fn dot(row: &Service) -> ui::Status {
    match service_dot(row) {
        ManageDot::Ok => ui::Status::Ok,
        ManageDot::Alert => ui::Status::Alert,
        ManageDot::Warn => ui::Status::Warn,
        ManageDot::Offline => ui::Status::Offline,
    }
}
struct Labels {
    unit: SharedString,
    description: SharedString,
    status: SharedString,
    startup: SharedString,
    dot: ui::Status,
}
impl Labels {
    fn new(row: &Service) -> Self {
        Self {
            unit: row.unit.clone().into(),
            description: row.description.clone().into(),
            status: service_status(row).into(),
            startup: service_startup(row).into(),
            dot: dot(row),
        }
    }
}

pub struct State {
    pub(super) pane: ServicePane,
    pub(super) rows: Arc<[Service]>,
    labels: Vec<Labels>,
    recent: Vec<(SharedString, SharedString)>,
    filter: usize,
    search: String,
    input: Option<ManageSearch>,
    collapsed: Vec<ManageScope>,
    user_issue: bool,
    pub(super) view: ServiceView,
    browsed: Option<(ManageScope, String)>,
    scroll: UniformListScrollHandle,
    #[cfg(test)]
    builds: usize,
}
impl Default for State {
    fn default() -> Self {
        Self {
            pane: Default::default(),
            rows: Default::default(),
            labels: vec![],
            recent: vec![],
            filter: 0,
            search: String::new(),
            input: None,
            collapsed: vec![],
            user_issue: false,
            view: ServiceView {
                counts: vec![0; 3],
                groups: vec![],
                order: vec![],
            },
            browsed: None,
            scroll: Default::default(),
            #[cfg(test)]
            builds: 0,
        }
    }
}
impl State {
    pub(super) fn toolbar(root: &Entity<Store>, _: &mut Window, cx: &mut App) -> ManageToolbar {
        let root = root.read(cx);
        let theme = root.theme();
        let store = &root.features.manage;
        let m = store.read(cx);
        let s = &m.services;
        let choices = [
            ("manage-filter-0", "ui-manage-all"),
            ("manage-filter-1", "ui-manage-running"),
            ("manage-filter-2", "ui-manage-failed"),
        ]
        .into_iter()
        .zip(&s.view.counts)
        .map(|((id, k), n)| ui::Choice {
            id: Some(id),
            ..ui::Choice::new(t(k)).detail(n.to_string())
        })
        .collect();
        let owner = store.clone();
        let filter = ui::seg_control("manage-filter", choices, s.filter, ui::ControlSize::Compact, theme, move |i, _, cx| {
            owner.update(cx, |m, cx| {
                if m.services.filter != *i {
                    m.services.filter = *i;
                    m.services.rebuild();
                    cx.notify()
                }
            })
        });
        ManageToolbar {
            filters: Some(filter.into_any_element()),
            actions: s
                .input
                .as_ref()
                .map(|i| i.view(theme).debug_selector(|| "ui-manage-search-services".into()).into_any_element()),
        }
    }
    pub(super) fn inspector_header(root: &Entity<Store>, _: &mut Window, cx: &mut App) -> Option<common::InspectorHeader> {
        let root = root.read(cx);
        let store = &root.features.manage;
        let m = store.read(cx);
        let row = m.services.pane.selected.as_ref()?;
        let theme = root.theme();
        let title = div()
            .debug_selector(|| "service-title".into())
            .flex()
            .items_center()
            .gap(px(theme.metrics.spacing[1]))
            .child(ui::status_dot("service-status", dot(row), theme))
            .child(div().min_w_0().truncate().child(row.unit.clone()));
        Some(common::InspectorHeader {
            title: title.into_any_element(),
            actions: Some(actions(store, row, false, m, theme).into_any_element()),
        })
    }
    fn chosen(&self, row: &Service) -> bool {
        match &self.browsed {
            Some((scope, unit)) => (row.scope, &row.unit) == (*scope, unit),
            None => self.pane.selected.as_ref() == Some(row),
        }
    }
    pub(super) fn clear(&mut self) {
        *self = Self::default()
    }
    pub(super) fn sync(&mut self, model: &ManageModel, _: &ManageSnapshot, n: &ManageSnapshot, _: &mut Context<ManageStore>) -> bool {
        for _ in 0..2 {
            if let Some(changed) = self.receive(model.service_state(), n.user_issue.is_some(), |i, l| model.service_rows(i, l)) {
                return changed;
            }
        }
        false
    }
    fn receive(&mut self, pane: ServicePane, issue: bool, mut read: impl FnMut(u32, u32) -> ServiceBlock) -> Option<bool> {
        let reload = self.pane.version != pane.version || self.rows.len() != pane.count as usize;
        if reload {
            let mut rows = Vec::with_capacity(pane.count as usize);
            while rows.len() < pane.count as usize {
                let block = read(rows.len() as u32, 200);
                if block.version != pane.version || block.rows.is_empty() {
                    return None;
                }
                rows.extend(block.rows);
            }
            self.labels = rows.iter().map(Labels::new).collect();
            self.rows = rows.into();
        }
        let rebuild = (reload && (pane.count > 0 || self.pane.count > 0)) || issue != self.user_issue;
        if rebuild {
            self.user_issue = issue;
            self.rebuild()
        }
        if self.pane.detail != pane.detail {
            self.recent = pane
                .detail
                .iter()
                .flat_map(|d| &d.recent)
                .map(|entry| (journal_time(entry, true).into(), entry.message.clone().into()))
                .collect();
        }
        let changed = rebuild || self.pane != pane;
        self.pane = pane;
        Some(changed)
    }
    fn rebuild(&mut self) {
        #[cfg(test)]
        {
            self.builds += 1
        }
        let filter = [ServiceFilter::All, ServiceFilter::Running, ServiceFilter::Failed][self.filter];
        self.view = service_view(&self.rows, filter, &self.search, &self.collapsed, self.user_issue);
    }
    fn search(m: &mut ManageStore, text: String, cx: &mut Context<ManageStore>) {
        if m.services.search != text {
            m.services.search = text;
            m.services.rebuild();
            cx.notify()
        }
    }
}
fn request(m: &mut ManageStore, row: Service, action: ServiceAction, cx: &mut Context<ManageStore>) {
    m.started(m.model.request_service(row, action), cx)
}
fn refused(m: &ManageStore, row: &Service) -> impl Fn(ServiceAction) -> bool {
    let [stop, other] = [Stop, Start].map(|action| {
        m.refused(ManageAction::Service {
            scope: row.scope,
            unit: row.unit.clone(),
            action,
        })
    });
    move |a| if matches!(a, Stop | Restart) { stop } else { other }
}
fn select(m: &mut ManageStore, row: Service, cx: &mut Context<ManageStore>) {
    if m.snapshot.system == ManageSystem::Windows {
        m.services.browsed = Some((row.scope, row.unit));
        return cx.notify();
    }
    m.model.select_service(row);
    m.update(cx)
}
fn show_logs(m: &mut ManageStore, row: &Service, cx: &mut Context<ManageStore>) {
    m.model.show_service_logs(row);
    m.update(cx)
}
fn columns(row: Option<(&Service, &Labels)>, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let label = |key: &str, get: fn(&Labels) -> &SharedString| row.map_or_else(|| t(key).into(), |(_, l)| get(l).clone());
    let mut line = common::columns(row.is_none(), theme);
    let unit = label("ui-manage-name", |l| &l.unit);
    let description = label("ui-manage-description", |l| &l.description);
    line = line
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .w(px(m.h28 * 8.))
                .when_some(row, |d, (_, l)| d.child(ui::status_dot("status", l.dot, theme)))
                .child(ui::clipped("service-name", unit, theme).min_w_0().text_ellipsis_middle()),
        )
        .child(
            div()
                .w(px(m.h44 * 2.))
                .truncate()
                .when_some(row, |d, (_, l)| d.text_color(theme.color(l.dot.text())))
                .child(label("ui-manage-status", |l| &l.status)),
        );
    let startup = div().w(px(m.h44 * 2.)).truncate().child(label("ui-manage-startup", |l| &l.startup));
    if row.is_some_and(|(r, _)| r.unit_file_state == "static") {
        line = line.child(ui::tooltip("service-static", t("ui-tip-unit-static"), startup, theme))
    } else {
        line = line.child(startup)
    }
    line.child(ui::clipped("service-description", description, theme).flex_1().min_w_0())
        .when(row.is_none(), |d| d.child(div().w(px(m.h28 * 3.))))
}
fn actions(store: &Entity<ManageStore>, row: &Service, inline: bool, m: &ManageStore, theme: &Theme) -> Div {
    let invoke = |action| {
        let (store, row) = (store.clone(), row.clone());
        move |cx: &mut App| store.update(cx, |m, cx| request(m, row.clone(), action, cx))
    };
    let active = row.active == "active";
    let refused = refused(m, row);
    let mut bar = div().flex().items_center();
    let id = |key: &'static str, header: &'static str| if inline { key } else { header };
    if !inline {
        bar = bar.gap(px(theme.metrics.spacing[1]));
    }
    if active && inline {
        for (a, key, g) in [(Restart, "manage-restart", Glyph::ArrowClockwise), (Stop, "manage-stop", Glyph::Stop)] {
            let run = invoke(a);
            bar = bar.child(
                ui::icon_button(format!("{} {}", t(key), row.unit), g, ui::IconButtonSize::Inline)
                    .id(key)
                    .look(ui::IconLook::Bare)
                    .disabled(refused(a))
                    .on_click(move |_, _, cx| run(cx))
                    .build(theme),
            )
        }
    } else if active {
        let run = invoke(Stop);
        bar = bar.child(
            ui::icon_button(
                format!("{} {}…", t("ui-manage-stop-service"), row.unit),
                Glyph::StopFill,
                ui::IconButtonSize::Inline,
            )
            .id("manage-service-stop")
            .look(ui::IconLook::Bare)
            .disabled(refused(Stop))
            .on_click(move |_, _, cx| run(cx))
            .build(theme),
        )
    } else {
        let run = invoke(Start);
        bar = bar.child(
            ui::button(service_action_title(Start), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                .id(id("start", "manage-service-start"))
                .icon(Glyph::Play)
                .disabled(refused(Start))
                .on_click(move |_, _, cx| run(cx))
                .build(theme),
        )
    }
    let mut items = vec![];
    let mut sep = vec![];
    for (show, a) in [
        (!active, Start),
        (true, Restart),
        (active, Reload),
        (row.unit_file_state == "disabled", Enable),
        (row.unit_file_state == "enabled", Disable),
        (active, Stop),
    ] {
        if !show {
            continue;
        }
        let mut title = service_action_title(a);
        if matches!(a, Restart | Stop | Disable) {
            title.push('…')
        }
        let run = invoke(a);
        let glyph = match a {
            Start => Glyph::Play,
            Stop => Glyph::Stop,
            Restart => Glyph::ArrowClockwise,
            Reload => Glyph::ArrowCounterClockwise,
            Enable | Disable => Glyph::Power,
        };
        let mut item = ui::MenuItem::new(title, glyph, move |_, cx| run(cx));
        item.disabled = refused(a);
        item.destructive = matches!(a, Stop | Disable);
        if item.destructive && sep.is_empty() {
            sep.push(items.len());
        }
        items.push(item)
    }
    let trigger = ui::icon_button(format!("{} {}", t("ui-more"), row.unit), Glyph::DotsThree, ui::IconButtonSize::Inline)
        .id(id("service-more", "manage-service-more"))
        .look(ui::IconLook::Bare)
        .boxed(false)
        .trigger(theme);
    bar.child(ui::menu(items).separators(sep).build(id("service-menu", "manage-service-menu"), trigger, theme))
}

pub(super) fn inputs(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) {
    if store.read(cx).services.input.is_none() {
        let input = ManageSearch::new("ui-manage-search-services", store, w, cx, State::search);
        store.update(cx, |m, _| m.services.input = Some(input));
    }
}
pub(super) fn page(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> AnyElement {
    let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
    let motion = root.read(cx).theme().motion;
    let mut groups = common::Groups::default();
    for scope in [ManageScope::System, ManageScope::User] {
        let s = &store.read(cx).services;
        let Some(i) = s.view.groups.iter().position(|g| g.scope == scope) else {
            continue;
        };
        let count = s.view.groups[i].rows.len() + usize::from(scope == ManageScope::User && s.user_issue);
        let open = !s.collapsed.contains(&scope);
        let fold = ui::motion::expansion(("services-expand", scope as usize), open, motion, w, cx);
        groups.add(i, ("service-group", scope as usize).into(), count, fold);
    }
    let s = &store.read(cx).services;
    let theme = root.read(cx).theme();

    let body = div().size_full().flex().flex_col().child(columns(None, theme));
    if s.view.groups.is_empty() {
        groups.empty(common::empty_search(theme))
    }
    let (owner, keys, root) = (store.clone(), store.clone(), root.clone());
    let m = store.read(cx);
    body.child(groups.table(
        "services",
        &s.scroll,
        Some((
            &m.list,
            s.view.order.iter().any(|i| s.chosen(&s.rows[*i as usize])),
            t("ui-manage-services").into(),
        )),
        move |g, i, cx| {
            let m = owner.read(cx);
            let theme = root.read(cx).theme();
            let s = &m.services;
            let group = &s.view.groups[g];
            let scope = group.scope;
            let user = scope == ManageScope::User;
            let Some(i) = i else {
                let title = if user {
                    format!("{} {}", t("ui-manage-user-services"), m.account())
                } else {
                    t("ui-manage-system-services")
                };
                let open = !s.collapsed.contains(&scope);
                let owner = owner.clone();
                return common::header(title, Some(group.rows.len()), open, theme, move |_, _, cx| {
                    owner.update(cx, |m, cx| {
                        let s = &mut m.services;
                        if open {
                            s.collapsed.push(scope)
                        } else {
                            s.collapsed.retain(|v| *v != scope)
                        }
                        s.rebuild();
                        cx.notify()
                    })
                });
            };
            let warning = user && s.user_issue;
            if warning && i == 0 {
                return div()
                    .h(px(theme.metrics.h32))
                    .child(ui::panel_banner(m.snapshot.user_issue.as_ref().unwrap().message.clone(), theme).alert());
            }
            let id = group.rows[i - usize::from(warning)] as usize;
            let row = &s.rows[id];
            let ops = if m.snapshot.system == ManageSystem::Windows {
                div()
            } else {
                actions(&owner, row, true, m, theme)
            };
            let owner = owner.clone();
            let selected = row.clone();
            let face = ManageRow {
                current: s.chosen(row),
                persistent: row.active == "failed",
                list: m.list.clone(),
            };
            div().child(face.view(
                s.labels[id].unit.clone(),
                s.labels[id].unit.clone(),
                columns(Some((row, &s.labels[id])), theme),
                ops,
                theme,
                move |_, _, cx| owner.update(cx, |m, cx| select(m, selected.clone(), cx)),
            ))
        },
        move |event, w, cx| {
            keys.update(cx, |m, cx| {
                let s = &m.services;
                let pos = s.view.order.iter().position(|i| s.chosen(&s.rows[*i as usize]));
                let id = s.view.order[ui::arrows(pos, s.view.order.len()).focus(m.list.row()).key(event, w, cx)?];
                let row = s.rows[id as usize].clone();
                let g = s.view.groups.iter().position(|g| g.scope == row.scope)?;
                let i = s.view.groups[g].rows.iter().position(|v| *v == id)? + usize::from(row.scope == ManageScope::User && s.user_issue);
                select(m, row, cx);
                Some((g, i))
            })
        },
    ))
    .into_any_element()
}

pub(super) fn inspector(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    let motion = root.read(cx).theme().motion;
    let status = ui::DetailGroup::new("service-status", motion, w, cx);
    let recent = ui::DetailGroup::new("service-recent", motion, w, cx);
    let theme = root.read(cx).theme();
    let m = store.read(cx);
    let pane = &m.services.pane;
    let row = pane.selected.as_ref()?;
    let dim = &theme.metrics;
    let invoke = |a| {
        let owner = store.clone();
        let row = row.clone();
        move |cx: &mut App| owner.update(cx, |m, cx| request(m, row.clone(), a, cx))
    };
    let refused = refused(m, row);
    let mut body = ui::scroll("service-inspector", div().size_full(), ui::ScrollAxis::Vertical)
        .edge_fade(Panel, theme)
        .text_size(px(dim.body))
        .text_color(theme.color(Text));
    if row.active == "active" {
        let mut bar = ui::panel_header(theme).h(px(dim.h44));
        for a in [Restart, Reload] {
            let run = invoke(a);
            let mut button = ui::button(
                if a == Restart {
                    service_action_title(a) + "…"
                } else {
                    service_action_title(a)
                },
                ui::ButtonKind::Secondary,
                ui::ControlSize::Regular,
            );
            if a == Restart {
                button = button.icon(Glyph::ArrowClockwise)
            }
            bar = bar.child(button.disabled(refused(a)).on_click(move |_, _, cx| run(cx)).build(theme))
        }
        body = body.child(bar)
    }
    let line = |key, value: String| {
        let mode = if key == "ui-manage-main-process" {
            ui::Truncation::Tail
        } else {
            ui::Truncation::Middle
        };
        ui::key_value_line_with_truncation(key, t(key), if value.is_empty() { "—".into() } else { value }, true, mode, theme)
    };
    let mut fields = div()
        .px(px(dim.spacing[3]))
        .child(line("ui-manage-status", format!("{} · {} ({})", service_status(row), row.active, row.sub)));
    if let Some(d) = &pane.detail {
        let process = [d.main_pid.map(|n| n.to_string()), Some(d.command.clone())]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        fields = fields
            .child(line("ui-manage-main-process", process))
            .child(line("ui-manage-started", d.started.map(|n| manage_started(n, m.now())).unwrap_or_default()))
            .child(line("ui-manage-memory", d.memory.map(rokan_app::format::bytes).unwrap_or_default()))
            .child(line("ui-manage-unit-file", d.fragment_path.clone()));
    }
    if matches!(row.unit_file_state.as_str(), "enabled" | "disabled") {
        let enabled = row.unit_file_state == "enabled";
        let action = if enabled { Disable } else { Enable };
        let run = invoke(action);
        fields = fields.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(px(dim.h28))
                .text_color(theme.color(TextTertiary))
                .child(t("ui-manage-startup"))
                .child(
                    ui::toggle(
                        t("ui-manage-startup"),
                        enabled,
                        if refused(action) {
                            ui::ButtonState::Disabled
                        } else {
                            ui::ButtonState::Normal
                        },
                        theme,
                    )
                    .on_change(move |_, _, _, cx| run(cx)),
                ),
        );
    } else {
        fields = fields.child(line("ui-manage-startup", service_startup(row)))
    }
    let owner = store.clone();
    let row = row.clone();
    let view = ui::button(t("ui-manage-view-logs"), ui::ButtonKind::Text, ui::ControlSize::Compact)
        .icon(Glyph::ArrowRight)
        .on_click(move |_, _, cx| owner.update(cx, |m, cx| show_logs(m, &row, cx)))
        .build(theme);
    let logs = div()
        .px(px(dim.spacing[3]))
        .when_some(pane.detail.as_ref().and_then(|d| d.recent_error.as_ref()), |e, err| {
            e.child(ui::alert_text(
                "services-load-error",
                format!("{} · {}", t("ui-manage-load-error"), err.message),
                theme,
            ))
        })
        .children(m.services.recent.iter().map(|(time, message)| {
            div()
                .flex()
                .items_center()
                .gap(px(dim.spacing[1]))
                .h(px(dim.h20))
                .text_size(px(dim.caption))
                .font_family(theme.terminal_family.clone())
                .child(div().flex_none().text_color(theme.color(TextTertiary)).child(time.clone()))
                .child(div().truncate().child(message.clone()))
        }));
    Some(
        body.child(status.render(t("ui-manage-status"), None, None, fields, theme))
            .child(
                recent
                    .with_action(view)
                    .render(t("ui-manage-recent"), Some(m.services.recent.len().to_string()), None, logs, theme),
            )
            .into_any_element(),
    )
}

pub(super) fn wanted(m: &ManageStore, keys: &mut Vec<SheetKey>) {
    if let Some(q) = &m.services.pane.pending {
        keys.push(SheetKey::Service(q.ticket))
    }
}
pub(super) fn build(key: &SheetKey, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    let SheetKey::Service(ticket) = key else { return None };
    let q = store.read(cx).services.pane.pending.clone().filter(|q| q.ticket == *ticket)?;
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    Some(cx.new(|_| Confirmation(root, q)).into())
}
struct Confirmation(Entity<Store>, ServiceQuestion);
impl Render for Confirmation {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.0.read(cx).features.manage.clone();
        let q = &self.1;
        let ticket = q.ticket;
        let (life, exit, send) = sheets::life(w, cx, move |yes, _, cx| {
            owner.update(cx, |m, cx| m.started(m.model.answer_service(ticket, yes), cx))
        });
        let theme = self.0.read(cx).theme();
        let owner = &self.0.read(cx).features.manage;
        let (title, note, action) = match q.action {
            Restart => ("ui-manage-restart-title", "ui-manage-restart-note", "ui-manage-restart-service"),
            Disable => ("ui-manage-disable-title", "ui-manage-disable-note", "ui-manage-disable-service"),
            _ => (
                "ui-manage-stop-title",
                if q.service.unit == "nginx.service" {
                    "ui-manage-nginx-note"
                } else {
                    "ui-manage-stop-note"
                },
                "ui-manage-stop-service",
            ),
        };
        let note = if q.disconnect && q.action == Stop {
            tf("ui-manage-ssh-stop-note", &[("name", Arg::Str(owner.read(cx).snapshot.name.clone()))])
        } else {
            t(note)
        };
        let mut dialog = ui::confirm_dialog(tf(title, &[("unit", Arg::Str(q.service.unit.clone()))]), note, t(action), true);
        if q.disconnect {
            dialog = dialog.detail(
                div().child(
                    ui::warning_text("ssh-warning", t("ui-manage-disconnect-warning"), theme)
                        .debug_selector(|| "ssh-warning".into())
                        .text_size(px(theme.metrics.body)),
                ),
            );
        }
        dialog.life(life).on_exit(exit).build(theme, move |yes, _, cx| send(*yes, cx))
    }
}

fn ssh(m: &ManageStore) -> Option<Service> {
    m.services.rows.iter().find(|r| r.unit == "ssh.service").cloned()
}
pub(super) fn shot(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    shot::section(page, shell, w, cx, |m, attached, cx| {
        let Some(row) = ssh(m) else { return false };
        let Some(d) = &m.services.pane.detail else { return false };
        if d.service != row {
            if m.services.pane.selected.as_ref() != Some(&row) {
                select(m, row, cx)
            }
            return false;
        }
        if m.services.pane.pending.is_none() {
            request(m, row, Stop, cx);
            return false;
        }
        attached
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bridge::draw, manage::tests::Scene, shell::tests::shutdown};
    use gpui_kit::{TestAppContext, test::TestWindowExt};

    #[gpui_kit::test]
    fn services_view_cached_until_inputs_change(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Services);
        for _ in 0..20 {
            draw(cx)
        }
        s.store.update(cx, |m, cx| {
            assert_eq!(m.services.builds, 1);
            State::search(m, "ssh.service".into(), cx);
        });
        draw(cx);
        s.store.read_with(cx, |m, _| {
            assert_eq!(m.services.builds, 2);
            assert_eq!(m.services.view.order.len(), 1);
        });
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn service_rows_retry_on_version_mismatch(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Services);
        s.store.read_with(cx, |m, _| {
            let row = m.services.rows[0].clone();
            let mut state = State::default();
            let pane = ServicePane {
                count: 201,
                version: 3,
                ..Default::default()
            };
            for change in [true, false] {
                let result = state.receive(pane.clone(), false, |offset, limit| {
                    assert_eq!(limit, 200);
                    ServiceBlock {
                        version: if change && offset > 0 { 4 } else { 3 },
                        rows: vec![row.clone(); (201 - offset).min(limit) as usize],
                    }
                });
                assert_eq!(result.is_some(), !change);
                assert_eq!(state.rows.len(), if change { 0 } else { 201 });
            }
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn failed_service_action_follows_inspector_visibility(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Services);
        s.store.update(cx, |m, cx| {
            let row = m.services.rows.iter().find(|r| r.unit == "nginx.service").unwrap().clone();
            request(m, row, ServiceAction::Restart, cx);
        });
        s.wait(cx, |m| m.model.settled() && m.issue().is_some());
        s.store.read_with(cx, |m, _| assert!(m.issue().unwrap().action.contains("nginx.service")));
        for visible in [true, false] {
            if !visible {
                cx.update(|w, cx| s.shell.read(cx).dock().unwrap().clone().update(cx, |d, cx| d.toggle(Dock::Trailing, w, cx)));
            }
            draw(cx);
            let header = cx.debug_bounds(if visible { "manage-inspector-header" } else { "manage-toolbar" }).unwrap();
            let dismiss = cx.update(|w, _| w.find("manage-dismiss").bounds().center());
            assert!(dismiss.x >= header.left() && dismiss.x <= header.right() && dismiss.y > header.bottom());
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn service_confirmation_names_the_action(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Services);
        for (action, key) in [
            (Stop, "ui-manage-stop-service"),
            (Restart, "ui-manage-restart-service"),
            (Disable, "ui-manage-disable-service"),
        ] {
            cx.update(|w, cx| {
                let service = ssh(s.store.read(cx)).unwrap();
                let q = ServiceQuestion {
                    ticket: 1,
                    action,
                    service,
                    disconnect: true,
                };
                let dialog = cx.new(|_| Confirmation(s.root.clone(), q));
                sheet::push(dialog.into(), w, cx);
            });
            draw(cx);
            #[allow(clippy::disallowed_methods)]
            cx.update(|w, cx| {
                assert_eq!(w.find("dialog-confirm").label(), Some(t(key).as_str()));
                sheet::dismiss(w, cx)
            });
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn service_stop_confirms_with_ssh_warning(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Services);
        s.store.update(cx, |m, cx| select(m, ssh(m).unwrap(), cx));
        s.wait(cx, |m| m.services.pane.detail.as_ref().is_some_and(|d| d.service.unit == "ssh.service"));
        draw(cx);
        let before = s.core.mock_calls("manage".into());
        cx.update(|w, cx| w.click("manage-service-stop", cx));
        s.wait(cx, |m| m.services.pane.pending.as_ref().is_some_and(|q| q.disconnect));
        draw(cx);
        assert!(cx.debug_bounds("ssh-warning").is_some());
        cx.simulate_keystrokes("escape");
        draw(cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        draw(cx);
        s.wait(cx, |m| m.services.pane.pending.is_none());
        assert_eq!(s.core.mock_calls("manage".into()), before);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn service_logs_jump_sets_filter(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Services);
        s.store.update(cx, |m, cx| {
            let row = ssh(m).unwrap();
            show_logs(m, &row, cx);
            assert_eq!(m.section(), ManageSection::Logs);
            let p = m.model.log_state();
            assert!(!p.files_mode);
            assert_eq!(p.filter.unit.as_deref(), Some("ssh.service"));
            assert_eq!((p.filter.scope, p.interval), (row.scope, JournalInterval::Hour));
        });
        shutdown(&s.root, cx)
    }
}
