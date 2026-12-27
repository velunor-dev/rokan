//! Mirrors ManageSites.swift, Sites.swift and ProbeShots.swift. Rebuild labels only
//! when the inventory changes.
use super::site_sheets::Prompt;
pub(super) use super::site_sheets::{build, wanted};
use super::*;
use gpui_kit::{SharedString, UniformListScrollHandle};
use std::rc::Rc;
use ui::{ButtonKind, ControlSize, MenuItem};
const MAIN: &str = "/etc/nginx/nginx.conf";

#[derive(Default)]
pub struct State {
    pub(super) view: Option<SitesView>,
    pub(super) pane: SitesPane,
    pub(super) form: Option<Entity<site_form::Form>>,
    pub(super) history_times: Vec<String>,
    pub(super) config: Option<config::Draft>,
    pub(super) prompt: Option<Prompt>,
    pub(super) saving: bool,
    rows: Rc<[Row]>,
    counts: [SharedString; 3],
    search: Option<common::ManageSearch>,
    dismissed: Option<SiteNotice>,
    hide_source: bool,
    checked: Option<String>,
    output: Option<common::Output>,
    include: Option<(SharedString, common::Output)>,
    scroll: UniformListScrollHandle,
}
#[derive(Clone)]
struct Row {
    id: SharedString,
    domain: SharedString,
    expiry: SharedString,
    label: SharedString,
    target: SharedString,
}
impl State {
    pub(super) fn has_managed(&self) -> bool {
        (self.pane.handwritten as usize) < self.rows.len()
    }
    pub(super) fn clear(&mut self) {
        *self = Self::default()
    }
    pub(super) fn sync(&mut self, model: &ManageModel, _: &ManageSnapshot, n: &ManageSnapshot, _: &mut Context<ManageStore>) -> bool {
        if n.section != ManageSection::Sites || n.status != ManageStatus::Available {
            return false;
        }
        self.checked = model.package_check(Package::Nginx).as_ref().and_then(install::checked_time);
        let mut pane = model.sites_pane(self.pane.version);
        if let Some(view) = pane.list.take() {
            let (total, manual) = (view.sites.len(), pane.handwritten as usize);
            self.counts = [total, total - manual, manual].map(|n| n.to_string().into());
            self.receive(view)
        }
        self.place(pane);
        true
    }
    fn place(&mut self, pane: SitesPane) {
        let shown = |p: &SitesPane| p.detail.as_ref().map(|d| (d.settings.name.clone(), d.revision));
        if shown(&pane) != shown(&self.pane) {
            self.prompt = None
        }
        if pane.reveal != self.pane.reveal {
            if pane.query != self.pane.query {
                self.search = None
            }
            if let Some(row) = pane.rows.iter().position(|i| Some(*i) == pane.selected) {
                self.scroll.scroll_to_item(row, gpui_kit::ScrollStrategy::Center)
            }
        }
        self.history_times = pane.detail.iter().flat_map(|d| &d.history).map(|item| manage_time(item.at, false)).collect();
        self.pane = pane
    }
    pub(super) fn row(&self) -> Option<&SiteItem> {
        self.view.as_ref()?.sites.get(self.pane.selected? as usize)
    }
    pub(super) fn permissions(&self) -> SitePermissions {
        self.view.as_ref().map(|v| v.permissions).unwrap_or_default()
    }
    pub(super) fn preview_http(&mut self) {
        let settings = &mut self.pane.detail.as_mut().unwrap().settings;
        settings.https = None;
        settings.http = Some(80);
        let mut view = self.view.take().unwrap();
        let row = &mut view.sites[self.pane.selected.unwrap() as usize];
        row.domains = settings.domains.clone();
        row.listen = vec!["80".into()];
        row.ports = "80".into();
        row.tls = None;
        row.days = None;
        row.cert_status = None;
        self.receive(view)
    }
    fn receive(&mut self, view: SitesView) {
        self.include = view.include_text.clone().map(|text| {
            let line = if let IncludeState::Manual { line, .. } = &view.include {
                line.clone()
            } else {
                String::new()
            };
            (text.into(), line.into())
        });
        self.rows = view
            .sites
            .iter()
            .map(|r| {
                let domain = site_domain(r);
                let expiry = r.cert_status.zip(r.days).map_or_else(|| "—".into(), |(s, d)| cert_expiry(s, d, false));
                let label = format!("{domain} · {} · {} · {} · {expiry}", r.type_text, r.condition_text, r.ports);
                Row {
                    id: site_row_id(r).into(),
                    domain: domain.into(),
                    label: label.into(),
                    expiry: expiry.into(),
                    target: r.target.clone().unwrap_or_else(|| "—".into()).into(),
                }
            })
            .collect();
        self.view = Some(view)
    }
}
impl ManageStore {
    pub(super) fn select_site(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.sites.view.as_ref().and_then(|v| v.sites.get(index)) {
            self.started(self.model.select_site(row), cx)
        }
    }
    fn filter_sites(&mut self, manual: Option<bool>, query: String, cx: &mut Context<Self>) {
        self.started(self.model.filter_sites(manual, query), cx)
    }
    fn move_site(&mut self, e: &gpui_kit::KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let rows = &self.sites.pane.rows;
        let current = rows.iter().position(|i| Some(*i) == self.sites.pane.selected);
        if let Some(next) = ui::arrows(current, rows.len()).reveal(&self.sites.scroll).focus(self.list.row()).key(e, w, cx) {
            self.select_site(rows[next] as usize, cx)
        }
    }
    fn show_site_log(&mut self, cx: &mut Context<Self>) {
        self.model.show_site_log();
        self.update(cx)
    }
    pub(super) fn finish_edit(
        &mut self,
        work: Arc<ManageWork>,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, EditResult, &mut Context<Self>) + 'static,
    ) {
        self.sites.saving = true;
        self.started(work.clone(), cx);
        self.after(
            async move {
                work.wait().await;
                work
            },
            cx,
            move |m, work, cx| {
                m.sites.saving = false;
                apply(m, m.model.edit_result(work), cx)
            },
        )
    }
    pub(super) fn can_edit(&self) -> bool {
        self.sites.permissions().form && !self.refused(ManageAction::Site)
    }
    pub(super) fn change_site(&mut self, change: SiteChange, cx: &mut Context<Self>) {
        let Some(detail) = &self.sites.pane.detail else { return };
        let work = self.model.change_site(detail.settings.name.clone(), detail.revision, change);
        self.sites.prompt = None;
        self.started(work, cx)
    }
    fn retry_ban(&mut self, cx: &mut Context<Self>) {
        if let Some(SavedSite { name, result }) = &self.sites.pane.saved {
            self.started(self.model.retry_ban(name.clone(), result.revision), cx)
        }
    }
}
pub(super) fn stats_picker(store: &Entity<ManageStore>, root: &Entity<Store>, cx: &App) -> AnyElement {
    let m = store.read(cx);
    let rows = m.sites.rows.clone();
    let all = SharedString::from(t("ui-stats-all-sites"));
    let selected = m.stats.index.map_or(0, |i| i + 1);
    let title = m.stats.index.map_or_else(|| all.clone(), |i| rows[i].domain.clone());
    let trigger = ui::dropdown_trigger(t("ui-site-tab-sites").into(), Some(&ui::Choice::new(title)), false, root.read(cx).theme()).w_full();
    let owner = store.clone();
    let version = m.snapshot.sites_version;
    ui::deferred_menu("stats-sites", trigger, selected, root.clone(), cx, move || {
        std::iter::once(all)
            .chain(rows.iter().map(|r| r.domain.clone()))
            .enumerate()
            .map(|(i, title)| {
                let owner = owner.clone();
                MenuItem::choice(title, i == selected, move |_, cx| {
                    owner.update(cx, |m, cx| {
                        if version == m.snapshot.sites_version {
                            m.show_stats(i.checked_sub(1), m.stats.pane.range, cx)
                        }
                    })
                })
            })
            .collect()
    })
    .into_any_element()
}
pub(super) fn sync_search(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) {
    let s = &store.read(cx).sites;
    if s.view.is_some() && s.search.is_none() {
        let search = common::ManageSearch::new("ui-cert-search", store, w, cx, |m, q, cx| m.filter_sites(m.sites.pane.manual, q, cx));
        store.update(cx, |m, _| m.sites.search = Some(search));
    }
}
impl State {
    pub(super) fn toolbar(root: &Entity<Store>, w: &mut Window, cx: &mut App) -> common::ManageToolbar {
        let store = &root.read(cx).features.manage;
        let m = store.read(cx);
        let s = &m.sites;
        if m.stats.pane.visible {
            return stats::toolbar(root, w, cx);
        }
        let theme = root.read(cx).theme();
        let met = &theme.metrics;
        let mut toolbar = common::ManageToolbar::default();
        let Some(v) = &s.view else {
            return toolbar;
        };
        let permissions = s.permissions();
        let ready = v.state == SitesState::Ready;
        if ready {
            let [all, managed, manual] = &s.counts;
            let owner = store.clone();
            toolbar.filters = Some(
                ui::seg_control(
                    "sites-filter",
                    vec![
                        ui::Choice::new(t("ui-manage-all")).detail(all.clone()),
                        ui::Choice::new("Rokan").detail(managed.clone()),
                        ui::Choice::new(t("manage-site-manual")).detail(manual.clone()),
                    ],
                    s.pane.manual.map_or(0, |b| 1 + b as usize),
                    ControlSize::Compact,
                    theme,
                    move |i, _, cx| owner.update(cx, |m, cx| m.filter_sites([None, Some(false), Some(true)][*i], m.sites.pane.query.clone(), cx)),
                )
                .into_any_element(),
            );
        }
        if ready || !v.sites.is_empty() {
            let main = store.clone();
            let service = store.clone();
            let menu = ui::menu(vec![
                MenuItem::new(t("ui-site-main"), Glyph::PencilSimple, move |_, cx| {
                    main.update(cx, |m, cx| m.open_config(MAIN.into(), cx))
                })
                .disabled(!permissions.files),
                MenuItem::new(t("ui-site-service"), Glyph::Power, move |_, cx| {
                    service.update(cx, |m, cx| {
                        m.model.show_nginx();
                        m.sync(m.model.state(), cx)
                    })
                }),
            ])
            .build(
                "nginx-menu",
                ui::icon_button(t("ui-more"), Glyph::DotsThree, ui::IconButtonSize::Inline)
                    .id("nginx-more")
                    .look(ui::IconLook::Bare)
                    .boxed(false)
                    .trigger(theme),
                theme,
            );
            let mut actions = div()
                .flex()
                .gap(px(met.spacing[1]))
                .items_center()
                .children(s.search.as_ref().map(|search| search.view(theme)))
                .child(create_button(store, theme, cx));
            if ready && let Some(service) = s.pane.nginx.clone() {
                let owner = store.clone();
                let start = ManageAction::Service {
                    scope: service.scope,
                    unit: service.unit.clone(),
                    action: ServiceAction::Start,
                };
                actions = actions.child(
                    ui::button(t("manage-start"), ButtonKind::Secondary, ControlSize::Regular)
                        .icon(Glyph::Play)
                        .id("nginx-start")
                        .disabled(m.refused(start) || !permissions.files)
                        .on_click(move |_, _, cx| owner.update(cx, |m, cx| m.started(m.model.request_service(service.clone(), ServiceAction::Start), cx)))
                        .build(theme),
                )
            }
            toolbar.actions = Some(actions.child(menu).into_any_element());
        }
        toolbar
    }
    pub(super) fn inspector_header(root: &Entity<Store>, _: &mut Window, cx: &mut App) -> Option<common::InspectorHeader> {
        let store = &root.read(cx).features.manage;
        let m = store.read(cx);
        let s = &m.sites;
        let row = s.rows.get(s.pane.selected? as usize)?;
        let theme = root.read(cx).theme();
        let title = div()
            .debug_selector(|| "site-title".into())
            .flex()
            .items_center()
            .gap(px(theme.metrics.spacing[1]))
            .child(icon(Glyph::Globe, px(theme.metrics.icon), theme.color(Icon)).flex_none())
            .child(div().flex_1().min_w_0().truncate().text_ellipsis_middle().child(row.domain.clone()))
            .into_any_element();
        let actions = s.pane.detail.as_ref().map(|_| {
            let prompt = |key: &str, glyph, prompt| {
                let owner = store.clone();
                MenuItem::new(t(key) + "…", glyph, move |_, cx| owner.update(cx, |m, cx| m.prompt_site(prompt, cx)))
            };
            let history = prompt("ui-site-history", Glyph::ClockCounterClockwise, Prompt::History);
            let mut delete = prompt("ui-delete", Glyph::Trash, Prompt::Delete).disabled(!m.can_edit());
            delete.destructive = true;
            let owner = store.clone();
            let stats = MenuItem::new(t("ui-stats-view"), Glyph::ListBullets, move |_, cx| {
                owner.update(cx, |m, cx| {
                    if let Some(i) = m.sites.pane.selected {
                        m.show_stats(Some(i as usize), m.stats.pane.range, cx)
                    }
                })
            });
            let root = root.clone();
            let issue = MenuItem::new(t("manage-issue-start") + "…", Glyph::Plus, move |w, cx| open_site_order(&root, w, cx));
            ui::menu(vec![stats, issue, history, delete])
                .separators(vec![3])
                .build(
                    "site-options",
                    ui::icon_button(t("ui-more"), Glyph::DotsThree, ui::IconButtonSize::Inline)
                        .id("site-more")
                        .look(ui::IconLook::Bare)
                        .boxed(false)
                        .trigger(theme),
                    theme,
                )
                .into_any_element()
        });
        Some(common::InspectorHeader { title, actions })
    }
}
pub(super) fn page(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> AnyElement {
    let Some(shell) = sheet::root(w, cx) else { return div().into_any_element() };
    let root = shell.read(cx).store.clone();
    let width = shell.read(cx).dock().map_or(0., |dock| dock.read(cx).center_width(w, cx));
    let theme = root.read(cx).theme();
    let m = store.read(cx);
    let s = &m.sites;
    let met = &theme.metrics;
    let mut body = div().flex().flex_col().size_full().text_size(px(met.body)).text_color(theme.color(Text));
    let installation = || install::view(store, theme, cx);
    if m.stats.pane.visible {
        return stats::page(store, width, &root, cx);
    }
    let Some(v) = &s.view else {
        return body.child(installation()).into_any_element();
    };
    let controls = |installer| install::PackageControls {
        package: Package::Nginx,
        installer,
    };
    if v.state == SitesState::Ready {
        let labels = package_labels(
            Package::Nginx,
            v.installer.unwrap_or(Installer::Apt),
            PackageAction::Update,
            None,
            s.checked.clone(),
            v.nginx_source.clone().unwrap_or(PackageSource::System),
            false,
        );
        let title = [
            Some(m.snapshot.name.clone()),
            v.version.as_ref().map(|v| format!("nginx {v}")),
            v.nginx_source.as_ref().map(|_| labels.source),
            Some(t(if v.running { "ui-manage-running" } else { "ui-site-stopped" })),
            v.directory
                .as_ref()
                .map(|d| tf("ui-site-directory", &[("path", Arg::Str(d.clone()))]))
                .or_else(|| matches!(v.include, IncludeState::Needed { .. }).then(|| t("ui-include-needed"))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        body = body.child(
            common::info_header(theme)
                .child(div().flex_1().min_w_0().truncate().text_ellipsis_middle().child(title))
                .when_some(v.installer, |e, i| e.child(controls(i).view(store, theme, cx))),
        );
        if let Some(note) = labels.note
            && !s.hide_source
        {
            let owner = store.clone();
            let mut banner = ui::panel_banner(note, theme);
            if let Some(checked) = labels.checked {
                banner = banner.detail(checked);
            }
            body = body.child(banner.dismiss("nginx-source", move |_, _, cx| {
                owner.update(cx, |m, cx| {
                    m.sites.hide_source = true;
                    cx.notify()
                })
            }))
        }
    }
    if m.packages.pane.job.is_some() {
        body = body.child(installation());
    }
    if let SitesState::Absent { installable } = v.state {
        if m.packages.pane.job.is_none() {
            let message = if !installable {
                "ui-site-no-package"
            } else if v.installer == Some(Installer::Pacman) {
                "ui-site-package-arch"
            } else {
                "ui-site-package"
            };
            let width = if installable { met.h48 * 5. } else { met.h32 * 8. };
            let mut empty = empty(t("ui-site-absent"), Some((t(message), width)), Glyph::Globe, theme);
            if installable && let Some(i) = v.installer {
                empty = empty.child(controls(i).install("nginx-install", t("manage-nginx-install"), store, theme, cx))
            }
            body = body.child(empty)
        }
        return body.into_any_element();
    }
    if let SitesState::Unmanaged { reason } = &v.state {
        body = body.child(ui::panel_banner(reason.clone(), theme).symbol(Glyph::Warning).detail(t("ui-site-read-only")))
    }
    body = body.child(notices(store, v, theme, cx));
    let wide = width >= met.h32 * 21.;
    let count = s.pane.rows.len();
    body = body.child(columns(None, wide, false, theme));
    let owner = store.clone();
    let table = ui::list_nav::roving(div().id("sites-table"), &m.list, s.pane.selected.is_some(), ui::RowKind::Table, t("ui-sites"))
        .flex_1()
        .min_h_0()
        .on_key_down(move |e, w, cx| owner.update(cx, |m, cx| m.move_site(e, w, cx)));
    if count == 0 {
        return body
            .child(table.child(ui::empty_state(None, t("ui-search-empty"), None, theme).size_full()))
            .into_any_element();
    }
    let owner = store.clone();
    let list = ui::uniform_list("site-rows", count, move |range, _, cx| {
        let m = owner.read(cx);
        let theme = root.read(cx).theme();
        let s = &m.sites;
        range
            .map(|i| {
                let idx = s.pane.rows[i] as usize;
                let row = &s.view.as_ref().unwrap().sites[idx];
                let data = &s.rows[idx];
                let current = s.pane.selected == Some(idx as u32);
                let click = owner.clone();
                let pick = owner.clone();
                let stats = owner.clone();
                let trigger = ui::row_semantics(ui::control(data.id.clone(), data.label.clone(), theme), current, ui::RowKind::Table)
                    .w_full()
                    .h(px(theme.metrics.h32))
                    .child(columns(Some((row, data)), wide, current, theme))
                    .on_click(move |_, _, cx| click.update(cx, |m, cx| m.select_site(idx, cx)));
                let item = MenuItem::new(t("ui-stats-view"), Glyph::ListBullets, move |_, cx| {
                    stats.update(cx, |m, cx| m.show_stats(Some(idx), m.stats.pane.range, cx))
                });
                div().h(px(theme.metrics.h32)).child(
                    ui::menu(vec![item])
                        .rove(current, &m.list, move |cx| pick.update(cx, |m, cx| m.select_site(idx, cx)))
                        .context(("site-menu", idx), trigger, theme),
                )
            })
            .collect()
    })
    .handle(&s.scroll)
    .size_full();
    body.child(table.child(list)).into_any_element()
}

pub(super) fn create_button(store: &Entity<ManageStore>, theme: &Theme, cx: &App) -> ui::ButtonFace {
    let m = store.read(cx);
    let owner = store.clone();
    ui::button(t("manage-site-create"), ButtonKind::Secondary, ControlSize::Regular)
        .id("site-new")
        .icon(Glyph::Plus)
        .disabled(!m.can_edit())
        .on_click(move |_, w, cx| site_form::open(&owner, w, cx))
        .build(theme)
}
pub(super) fn empty(title: String, detail: Option<(String, f32)>, glyph: Glyph, theme: &Theme) -> gpui_kit::Stateful<Div> {
    let m = &theme.metrics;
    ui::empty_state(Some(glyph), title, detail.map(|(text, width)| (text.into(), width)), theme)
        .flex_1()
        .pt(px(m.spacing[4]))
}
fn columns(row: Option<(&SiteItem, &Row)>, wide: bool, current: bool, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let cell = |width| div().w(px(width)).flex_none().truncate().text_ellipsis_middle();
    let mut name = div().flex().flex_1().min_w_0().items_center().gap(px(m.spacing[1]));
    let mut line = ui::panel_table_row(row.is_none(), current, theme);
    let Some((r, data)) = row else {
        return line
            .child(name.child(t("ui-cert-domains")))
            .child(cell(m.h44 * 2.).child(t("ui-site-type")))
            .when(wide, |e| {
                e.child(cell(m.h20 * 4.).child(t("ui-editor-port")))
                    .child(cell(m.h24 * 9.).child(t("ui-site-target-column")))
            })
            .child(cell(m.h32 * 4.).child(t("ui-cert-file")));
    };
    let status = match site_dot(r) {
        ManageDot::Ok => ui::Status::Ok,
        ManageDot::Offline => ui::Status::Offline,
        ManageDot::Warn => ui::Status::Warn,
        ManageDot::Alert => ui::Status::Alert,
    };
    name = name
        .child(ui::status_dot("status", status, theme))
        .child(ui::clipped("domain", data.domain.clone(), theme).text_ellipsis_middle().min_w_0())
        .when(r.domains.len() > 1, |e| e.child(format!("+{}", r.domains.len() - 1)));
    if r.condition != SiteCondition::Enabled {
        let disabled = r.condition == SiteCondition::Disabled;
        if disabled {
            line = line.text_color(theme.color(TextTertiary))
        }
        name = name.child(
            div()
                .flex_none()
                .text_color(theme.color(if disabled { TextTertiary } else { StatusWarn }))
                .child(r.condition_text.clone()),
        )
    }
    let color = match r.cert_status {
        Some(CertStatus::Soon) => StatusWarn,
        Some(CertStatus::Expired | CertStatus::Urgent) => TextAlert,
        _ => TextSecondary,
    };
    line.child(name)
        .child(cell(m.h44 * 2.).child(r.type_text.clone()))
        .when(wide, |e| {
            e.child(cell(m.h20 * 4.).child(r.ports.clone())).child(
                ui::clipped("target", data.target.clone(), theme)
                    .w(px(m.h24 * 9.))
                    .flex_none()
                    .text_ellipsis_middle()
                    .font_family(theme.terminal_family.clone())
                    .text_color(theme.color(TextSecondary)),
            )
        })
        .child(cell(m.h32 * 4.).text_color(theme.color(color)).child(data.expiry.clone()))
}
fn pending(store: &Entity<ManageStore>, result: &SiteResult, theme: &Theme, cx: &App) -> Div {
    let owner = store.clone();
    let m = store.read(cx);
    let mut banner = ui::panel_banner(result.message.clone(), theme).alert();
    if m.can_edit() {
        banner = banner.button("ban-retry", t("ui-retry"), move |_, _, cx| owner.update(cx, |m, cx| m.retry_ban(cx)))
    }
    div()
        .child(banner)
        .when_some(result.output.clone(), |e, text| e.child(ui::diagnostic("ban-output", text, theme)))
}
fn notices(store: &Entity<ManageStore>, view: &SitesView, theme: &Theme, cx: &App) -> Div {
    use SiteNoticeKind::*;
    let m = store.read(cx);
    let s = &m.sites;
    let edit = s.permissions().files;
    let free = !m.refused(ManageAction::Site);
    let mut body = div().flex().flex_col().flex_none();
    if let Some((message, output)) = &s.include {
        let line = output.text();
        body = body
            .child(
                ui::panel_banner(message.clone(), theme)
                    .symbol(Glyph::Warning)
                    .button("include-copy", t("ui-menu-copy"), move |_, _, cx| ui::clipboard::copy(line.to_string(), cx)),
            )
            .child(output.view("include-line", theme))
    }
    if m.packages.pane.job.is_none() {
        body = body.child(install::view(store, theme, cx));
    }
    let open = |path: String| {
        let owner = store.clone();
        move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| owner.update(cx, |m, cx| m.open_config(path.clone(), cx))
    };
    let output = |text: Option<String>| {
        let owner = store.clone();
        move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
            owner.update(cx, |m, cx| {
                m.sites.output = text.clone().map(Into::into);
                cx.notify()
            })
        }
    };
    for notice in &view.notices {
        let owner = store.clone();
        let mut b = ui::panel_banner(notice.text.clone(), theme);
        match notice.kind {
            NoDirectory => {
                b = b.detail(t("ui-site-include"));
                if edit {
                    b = b.button("site-main", t("ui-site-main-short"), open(MAIN.into()))
                }
            }
            Broken => {
                if m.packages.pane.rejected_version.is_some() {
                    continue;
                }
                b = b
                    .warning()
                    .detail(t("ui-site-repair"))
                    .button("site-broken", t("ui-site-output"), output(notice.detail.clone()))
            }
            Stopped => b = b.detail(t("ui-site-stopped-note")),
            RestoreFailed => {
                b = b.warning().detail(
                    [notice.detail.clone(), Some(t("ui-site-check-files"))]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
                if free && view.state == SitesState::Ready {
                    b = b.button("site-restore", t("manage-site-restore"), move |_, _, cx| {
                        owner.update(cx, |m, cx| m.started(m.model.restore_sites(), cx))
                    })
                }
            }
            Restored => {
                if s.dismissed.as_ref() == Some(notice) {
                    continue;
                }
                if let Some(detail) = notice.detail.clone() {
                    b = b.detail(detail)
                }
                let notice = notice.clone();
                b = b.dismiss("restored-dismiss", move |_, _, cx| {
                    owner.update(cx, |m, cx| {
                        m.sites.dismissed = Some(notice.clone());
                        cx.notify()
                    })
                })
            }
            Selinux => {
                b = b.detail(t("ui-site-selinux-note")).symbol(Glyph::Warning);
                if edit && free {
                    b = b.button("site-selinux", t("ui-site-allow"), move |_, _, cx| {
                        owner.update(cx, |m, cx| m.started(m.model.allow_selinux(), cx))
                    })
                }
            }
            ReadIncomplete => {
                b = b.symbol(Glyph::Warning).detail(t("ui-site-read-note"));
                if edit && let Some(path) = notice.detail.clone() {
                    b = b.button("site-repair", t("ui-site-edit-config") + "…", open(path))
                }
            }
        }
        body = body.child(b)
    }
    if let Some(title) = &view.unloaded {
        let mut b = ui::panel_banner(title.clone(), theme).warning();
        if edit {
            b = b.button("site-unloaded", t("ui-site-main-short"), open(MAIN.into()))
        }
        body = body.child(b)
    }
    body = body.children(security::added(store, theme, cx));
    if let Some(SavedSite { name, result: r }) = &s.pane.saved {
        if r.ban_pending {
            if !s.pane.detail.as_ref().is_some_and(|d| d.settings.name == *name) {
                body = body.child(pending(store, r, theme, cx))
            }
        } else {
            let owner = store.clone();
            let mut b = ui::panel_banner(r.message.clone(), theme);
            if r.output.is_some() {
                b = b
                    .alert()
                    .detail(t("ui-site-not-reloaded"))
                    .button("site-output", t("ui-site-output"), output(r.output.clone()))
            } else {
                if !name.is_empty() && r.applied {
                    b = b.detail(tf("ui-site-applied", &[("name", Arg::Str(name.clone()))]))
                }
                b = b.symbol(Glyph::Check).dismiss("site-result-close", move |_, _, cx| {
                    owner.update(cx, |m, cx| {
                        m.model.dismiss_saved_site();
                        m.update(cx)
                    })
                })
            }
            body = body.child(b)
        }
        if !r.closed_ports.is_empty() {
            let ports = r.closed_ports.clone();
            let text = tf(
                "ui-site-closed",
                &[
                    (
                        "ports",
                        Arg::Str(ports.iter().map(u16::to_string).collect::<Vec<_>>().join(&t("list-separator"))),
                    ),
                    ("name", Arg::Str(name.clone())),
                ],
            );
            let owner = store.clone();
            let mut b = ui::panel_banner(text, theme).symbol(Glyph::Warning);
            if !m.refused(ManageAction::Firewall) {
                b = b.button("site-ports", t("ui-site-open"), move |_, _, cx| {
                    owner.update(cx, |m, cx| m.started(m.model.open_site_ports(ports.clone()), cx))
                })
            }
            body = body.child(b)
        }
    }
    if let Some(text) = &s.output {
        body = body
            .child(ui::panel_banner(t("ui-site-output"), theme).dismiss("output-close", output(None)))
            .child(text.with_copy("site-output-text", "copy-output", theme))
    }
    body
}
pub(super) fn edit(store: &Entity<ManageStore>, toggle: bool, w: &mut Window, cx: &mut App) {
    let m = store.read(cx);
    if !m.can_edit() {
        return;
    }
    let Some(d) = &m.sites.pane.detail else { return };
    let prompt = match m.sites.row().map(|r| r.condition) {
        Some(SiteCondition::Edited) => Prompt::Edited,
        Some(SiteCondition::Missing) => Prompt::Missing,
        _ if !toggle => return site_form::edit(store, w, cx),
        _ if !d.enabled => return store.update(cx, |m, cx| m.change_site(SiteChange::Enable, cx)),
        _ => Prompt::Disable,
    };
    store.update(cx, |m, cx| m.prompt_site(prompt, cx))
}
pub(super) fn inspector(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    let theme = root.read(cx).theme();
    let met = &theme.metrics;
    let m = store.read(cx);
    let s = &m.sites;
    let r = s.row()?;
    let p = s.permissions();
    let mut body = div().flex().flex_col().w_full().text_color(theme.color(Text)).text_size(px(met.body));
    let mut buttons = div().flex().items_center().gap(px(met.spacing[1])).p(px(met.spacing[2]));
    let action = |id: &'static str, text: String, icon, enabled: bool| {
        ui::button(text, ButtonKind::Secondary, ControlSize::Regular)
            .icon(icon)
            .disabled(!enabled)
            .id(id)
    };
    if let Some(detail) = &s.pane.detail {
        let (id, key, glyph) = if detail.enabled {
            ("site-disable", "ui-site-disable", Glyph::Pause)
        } else {
            ("site-enable", "ui-site-enable", Glyph::Play)
        };
        for (id, label, glyph, toggle) in [("site-edit", t("ui-menu-edit") + "…", Glyph::PencilSimple, false), (id, t(key), glyph, true)] {
            let owner = store.clone();
            buttons = buttons.child(
                div().debug_selector(move || id.into()).child(
                    action(id, label, glyph, m.can_edit())
                        .on_click(move |_, w, cx| edit(&owner, toggle, w, cx))
                        .build(theme),
                ),
            )
        }
    } else if r.name.is_none() {
        let owner = store.clone();
        let path = r.file.clone();
        buttons = buttons.child(
            div().debug_selector(|| "site-config".into()).child(
                action("site-config", t("ui-site-edit-config") + "…", Glyph::PencilSimple, p.files)
                    .on_click(move |_, _, cx| owner.update(cx, |m, cx| m.open_config(path.clone(), cx)))
                    .build(theme),
            ),
        )
    }
    let owner = store.clone();
    buttons = buttons.child(
        div().debug_selector(|| "site-logs".into()).child(
            action("site-logs", t("ui-manage-logs"), Glyph::TextAlignLeft, s.pane.log.is_some())
                .on_click(move |_, _, cx| owner.update(cx, |m, cx| m.show_site_log(cx)))
                .build(theme),
        ),
    );
    body = body.child(buttons);
    let section = |key: &'static str, n: Option<usize>, body: Div| ui::detail_section(&root, key, t(key), n.map(|n| n.to_string()), body);
    let line = |key: &'static str, value: String, mono| ui::key_value_line(key, t(key), value, mono, theme);
    let flag = |on| t(if on { "ui-site-on" } else { "ui-site-off" });
    if let Some(d) = &s.pane.detail {
        let c = &d.settings;
        if let Some(SavedSite { name, result }) = &s.pane.saved
            && result.ban_pending
            && *name == c.name
        {
            body = body.child(pending(store, result, theme, cx))
        }
        let limit = c
            .limit
            .as_ref()
            .map(|l| {
                tf(
                    "ui-sec-limit-summary",
                    &[("rate", Arg::Str(l.rate.to_string())), ("burst", Arg::Str(l.burst.to_string()))],
                )
            })
            .unwrap_or_else(|| flag(false));
        let ban = c
            .ban
            .as_ref()
            .map(|b| {
                tf(
                    "ui-sec-ban-summary",
                    &[
                        ("count", Arg::Str(b.maxretry.to_string())),
                        ("seconds", Arg::Str(b.findtime.to_string())),
                        ("duration", Arg::Str(security_duration(b.bantime))),
                    ],
                )
            })
            .unwrap_or_else(|| flag(false));
        let origin = match &c.origin {
            Some(SiteOrigin::Cloudflare) => "Cloudflare".into(),
            Some(SiteOrigin::Custom { .. }) => t("ui-sec-custom"),
            None => t("ui-sec-direct"),
        };
        let mut source = line("ui-sec-origin", origin, false).into_any_element();
        if c.origin.is_none() {
            source = ui::tooltip("site-direct-tip", t("ui-tip-origin-direct"), source, theme).into_any_element()
        }
        body = body.child(section(
            "ui-site-access",
            None,
            div()
                .child(line("ui-site-limit", limit, false))
                .child(line("ui-sec-limit", ban, false))
                .child(source),
        ));
        if c.https.is_none() {
            let pending = m.order.pane.sites.get(&c.name);
            if !c.users.is_empty() {
                body = body.child(ui::panel_banner(t(if pending.is_some() { "ui-issue-plain" } else { "ui-site-plain" }), theme).alert())
            }
            if let Some(job) = pending {
                let owner = root.clone();
                let (mut banner, key) = match &job.state {
                    Some(IssueState::Done {
                        bound: Some(BindOutcome::Conflict),
                        ..
                    }) => (ui::panel_banner(t("ui-issue-site-conflict"), theme).alert(), "ui-issue-site-edit"),
                    Some(IssueState::Issued { deploy, .. }) => (
                        ui::panel_banner(m.model.deployment_failure(*deploy, false), theme)
                            .detail(t("ui-issue-site-failed"))
                            .alert(),
                        if *deploy == DeployFault::Download {
                            "ui-issue-fetch"
                        } else {
                            "ui-issue-deploy-retry"
                        },
                    ),
                    Some(IssueState::Done { bound: None, .. }) => (ui::panel_banner(t("ui-issue-kept"), theme), "ui-issue-resume"),
                    _ => (ui::panel_banner(t("ui-issue-site-incomplete"), theme), "ui-issue-resume"),
                };
                if !matches!(job.state, Some(IssueState::Issued { .. })) || !m.refused(ManageAction::Issue { staging: false }) {
                    banner = banner.button("site-resume", t(key), move |_, w, cx| open_site_order(&owner, w, cx))
                }
                body = body.child(banner)
            }
        }
    }
    if r.name.is_none() {
        body = body.child(
            div()
                .px(px(met.spacing[2]))
                .pb(px(met.spacing[2]))
                .text_color(theme.color(TextSecondary))
                .text_size(px(met.caption))
                .child(t("ui-site-manual-note")),
        )
    }
    body = body.child(section(
        "ui-cert-domains",
        Some(r.domains.len()),
        div().font_family(theme.terminal_family.clone()).children(
            r.domains
                .iter()
                .enumerate()
                .map(|(i, name)| div().min_h(px(met.h24)).child(base::SelectableText::new(("domain", i), name.clone()))),
        ),
    ));
    let mut info = div();
    if s.pane.detail.is_some() {
        info = info
            .child(line("ui-site-type", r.type_text.clone(), false))
            .child(line("ui-manage-status", r.condition_text.clone(), false))
    }
    info = info.child(line("ui-site-listen", r.listen.join(", "), true));
    if let Some(d) = &s.pane.detail {
        if let Some(tls) = &d.settings.https {
            info = info.child(line("ui-site-redirect-https", flag(tls.redirect), false)).child(ui::key_value_line(
                "site-http2",
                "HTTP/2",
                flag(tls.http2),
                false,
                theme,
            ))
        }
        info = info.child(line("ui-site-password", flag(!d.settings.users.is_empty()), false))
    }
    if let Some(target) = &r.target
        && r.kind != Some(SiteType::Proxy)
    {
        info = info.child(ui::key_value_line("site-target", site_target_label(r), target.clone(), true, theme))
    }
    body = body.child(section("ui-sites", None, info));
    if let Some(d) = &s.pane.detail
        && !d.settings.proxies.is_empty()
    {
        body = body.child(section(
            "ui-site-forward",
            Some(d.settings.proxies.len()),
            div().children(d.settings.proxies.iter().map(|proxy| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(met.spacing[1]))
                    .h(px(met.h32))
                    .font_family(theme.terminal_family.clone())
                    .child(proxy.path.clone())
                    .child(div().flex_1())
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_color(theme.color(TextSecondary))
                            .child(proxy.target.clone()),
                    )
                    .when(proxy.websocket, |e| e.child(ui::mark("WebSocket", theme)))
            })),
        ))
    }
    if let Some(tls) = &r.tls {
        let mut cert = div();
        if let Some(c) = &s.pane.cert {
            let owner = store.clone();
            let name = cert_primary_name(c);
            let button = ui::control("site-certificate", format!("{} {name}", t("ui-cert-file")), theme)
                .debug_selector(|| "site-certificate".into())
                .text_color(theme.color(StatusInfo))
                .child(name)
                .on_click(move |_, _, cx| {
                    owner.update(cx, |m, cx| {
                        m.model.show_site_cert();
                        m.update(cx)
                    })
                });
            cert = cert
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .h(px(met.h28))
                        .text_color(theme.color(TextTertiary))
                        .child(t("ui-cert-file"))
                        .child(button),
                )
                .child(line("ui-cert-issuer", c.issuer.clone(), false))
                .child(line("ui-cert-expiry", cert_site_expiry(c), false))
        }
        if !tls.path.is_empty() {
            cert = cert.child(line("ui-site-cert-path", tls.path.clone(), true))
        }
        body = body.child(section("ui-cert-file", None, cert))
    }
    let mut files = div()
        .child(line("ui-site-config", r.file.clone(), true))
        .when_some(r.access_log.clone(), |e, path| e.child(line("ui-site-log", path, true)));
    if s.pane.detail.is_some() {
        if let Some(last) = s.history_times.first() {
            files = files.child(line("ui-site-modified", last.clone(), false))
        }
        let owner = store.clone();
        files = files.child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .h(px(met.h28))
                .text_color(theme.color(TextTertiary))
                .child(t("ui-site-history"))
                .child(
                    ui::button(t("ui-site-view-history"), ButtonKind::Text, ControlSize::Compact)
                        .id("site-history")
                        .on_click(move |_, _, cx| owner.update(cx, |m, cx| m.prompt_site(Prompt::History, cx)))
                        .build(theme),
                ),
        )
    } else if r.name.is_none() {
        files = files
            .child(line(
                "ui-container-location",
                tf("ui-site-line", &[("line", Arg::Str(r.line.to_string()))]),
                false,
            ))
            .child(line(
                "ui-site-others",
                if r.siblings.is_empty() {
                    t("ui-shortcut-none")
                } else {
                    r.siblings.join(", ")
                },
                false,
            ))
    }
    Some(
        ui::scroll("site-inspector", div().size_full(), ui::ScrollAxis::Vertical)
            .edge_fade(Panel, theme)
            .bg(theme.color(Panel))
            .child(body.child(section("ui-panel-files", None, files)))
            .into_any_element(),
    )
}
pub(super) fn shot(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    use ShotPage::*;
    let suffix = match page {
        ManageSitesAbsent | ManageSitesUnsupported | ManageSitesInstalling | ManageSitesSlow | ManageSitesFailed => 4,
        ManageSitesUnmanaged => 5,
        ManageInstallStale | ManageUpgradeConfirm | ManageIncludeConfirm | ManageIncludeManual => 6,
        _ => 0,
    };
    let host = format!("5c020000-0000-4000-8000-00000000000{suffix}");
    let root = shell.read(cx).store.read(cx);
    let order = page.name().starts_with("manage-cert-issue") && !matches!(page, ManageCertIssueSiteForm | ManageCertIssueSiteMenu);
    let section = if order && !page.name().starts_with("manage-cert-issue-site-") {
        ManageSection::Certs
    } else {
        ManageSection::Sites
    };
    let reload = order.then(|| root.core().ai().reload(false));
    let ai = root.features.ai.clone();
    let motion = root.theme().motion;
    let store = root.features.manage.clone();
    root.core().sessions().connect(host.clone());
    store.update(cx, |m, cx| {
        m.sample_time = Some(1_795_932_120);
        m.model.set_sample_time(m.sample_time);
        m.jump(host.clone(), section, cx)
    });
    shell.update(cx, |s, cx| s.show(Some(AppPage::Manage), w, cx));
    w.spawn(cx, async move |cx| {
        if let Some(reload) = reload {
            let _ = reload.wait().await;
        }
        let mut settled = None;
        let mut active = false;
        let mut started = false;
        let mut prepared = false;
        let mut form = false;
        for _ in 0..1200 {
            let mut stopped = false;
            let Ok(done) = cx.update(|w, cx| {
                let m = store.read(cx);
                if m.snapshot.connection != host || m.section() != section || !m.visible {
                    stopped = active || shell.read(cx).store.read(cx).boot().lock.locked;
                    return false;
                }
                active = true;
                if !started {
                    if m.snapshot.status != ManageStatus::Available || !m.model.settled() || m.sites.view.is_none() && m.certs.view.is_none() {
                        return false;
                    }
                    let state = m.model.state();
                    let versions = (state.sites_version, state.certs_version, state.connection_version);
                    if versions != (m.snapshot.sites_version, m.snapshot.certs_version, m.snapshot.connection_version) {
                        settled = None;
                        return false;
                    }
                    if settled != Some(versions) {
                        settled = Some(versions);
                        return false;
                    }
                    if order {
                        if matches!(page, ManageCertIssueSiteResume | ManageCertIssueSiteConflict) {
                            let proxy = m.sites.view.as_ref().unwrap().sites.iter().position(|r| r.kind == Some(SiteType::Proxy));
                            if m.sites.pane.selected.map(|i| i as usize) != proxy {
                                store.update(cx, |m, cx| m.select_site(proxy.unwrap(), cx));
                                return false;
                            }
                            if m.sites.pane.detail.is_none() {
                                return false;
                            }
                        }
                        let Some(cloud) = issue::cloud_sample(ai.read(cx).secrets()) else {
                            return false;
                        };
                        store.update(cx, |m, cx| issue::sample(page, m, cloud, cx));
                        started = true;
                        return false;
                    }
                    form = site_form::sample(page, &store, w, cx);
                    if !form {
                        store.update(cx, |m, cx| prepare_sample(page, m, cx));
                    }
                    started = true;
                    return false;
                }
                if page == ManageCertIssueSiteMenu {
                    return m
                        .sites
                        .form
                        .as_ref()
                        .and_then(|form| form.read(cx).menu_sample.as_ref())
                        .is_some_and(|sample| sample.ready.get());
                }
                if form || order {
                    return page == ManageCertIssueSiteResume || shell.read(cx).sheet.is_some();
                }
                if matches!(page, ManageSiteStats | ManageSiteStatsErrors | ManageSiteStatsEmpty) {
                    if !m.model.settled() || m.stats.report.is_none() {
                        return false;
                    }
                    if page != ManageSiteStatsErrors {
                        return true;
                    }
                    if m.stats.pane.detail != StatsDetail::Errors {
                        store.update(cx, |m, cx| m.stats_detail(StatsDetail::Errors, cx));
                        return false;
                    }
                    return m.stats.errors.is_some();
                }
                let prompt = match page {
                    ManageSitesHistory => Some(Prompt::History),
                    ManageSitesDisable => Some(Prompt::Disable),
                    ManageSitesDelete => Some(Prompt::Delete),
                    ManageSitesEdited => Some(Prompt::Edited),
                    ManageSitesMissing => Some(Prompt::Missing),
                    _ => None,
                };
                if !prepared {
                    if suffix == 0 && !matches!(page, ManageSitesManual | ManageSitesConfig) && m.sites.pane.detail.is_none() {
                        return false;
                    }
                    if page == ManageSitesConfig && m.sites.config.is_none() {
                        return false;
                    }
                    if page == ManagePackageVersion && m.model.package_check(Package::Nginx).is_none_or(|c| c.version.available.is_none()) {
                        return false;
                    }
                    store.update(cx, |m, cx| {
                        if let Some(prompt) = prompt {
                            m.prompt_site(prompt, cx)
                        }
                        if page == ManageSitesConfig {
                            let mut file = m.sites.config.take().unwrap().file;
                            file.path = "/etc/nginx/sites-available/mail".into();
                            file.sites = vec!["mail.example.com (80)".into(), "mail.example.com (443)".into()];
                            file.content = r#"server {
    listen 80;
    listen [::]:80;
    server_name mail.example.com webmail.example.com;
    return 301 https://$host$request_uri;
}

server {
    listen 443 ssl;
    listen [::]:443 ssl;
    server_name mail.example.com webmail.example.com;

    ssl_certificate /etc/ssl/mail/fullchain.pem;
    ssl_certificate_key /etc/ssl/mail/privkey.pem;

    location / {
        proxy_pass http://127.0.0.1:8025;
        proxy_set_header Host $host;
    }
}"#
                            .into();
                            m.sites.config = Some(config::Draft::new(file, m.sites.view.as_ref().unwrap()));
                            cx.notify()
                        }
                        if page == ManageSecuritySitePending {
                            let s = &mut m.sites;
                            let d = s.pane.detail.as_mut().unwrap();
                            let c = &mut d.settings;
                            c.domains = vec!["shop.example.com".into()];
                            c.limit = Some(SiteLimit { rate: 20, burst: 40 });
                            c.ban = Some(SiteBan {
                                maxretry: 30,
                                findtime: 60,
                                bantime: 3600,
                            });
                            c.origin = Some(SiteOrigin::Cloudflare);
                            let i = s.pane.selected.unwrap() as usize;
                            s.view.as_mut().unwrap().sites[i].domains = c.domains.clone();
                            Rc::make_mut(&mut s.rows)[i].domain = c.domains[0].clone().into();
                            s.pane.saved = Some(SavedSite {
                                name: c.name.clone(),
                                result: SiteResult {
                                    ban_pending: true,
                                    applied: false,
                                    message: t("manage-ban-rejected"),
                                    output: None,
                                    revision: Some(d.revision),
                                    closed_ports: vec![],
                                },
                            });
                            cx.notify()
                        }
                        if page == ManageSitesFirewall {
                            m.sites.pane.saved = Some(SavedSite {
                                name: m.sites.row().unwrap().domains[0].clone(),
                                result: SiteResult {
                                    ban_pending: false,
                                    applied: true,
                                    message: t("manage-site-applied"),
                                    output: None,
                                    revision: None,
                                    closed_ports: vec![443],
                                },
                            });
                            cx.notify()
                        }
                        if page == ManageSitesStopped {
                            m.sites.pane.nginx = m.services.rows.iter().find(|r| r.unit == "nginx.service").cloned();
                            cx.notify()
                        }
                    });
                    prepared = true;
                    return false;
                }
                if prompt.is_some() || matches!(page, ManageSitesConfig | ManageUpgradeConfirm | ManageIncludeConfirm) {
                    return shell.read(cx).sheet.is_some();
                }
                true
            }) else {
                return;
            };
            if stopped {
                return;
            }
            if done {
                let _ = cx.update(|w, _| page.after_transition(motion, w));
                return;
            }
            cx.background_executor()
                .timer(Duration::from_millis(if !started && settled.is_some() { 300 } else { 10 }))
                .await;
        }
    })
    .detach()
}
fn prepare_sample(page: ShotPage, m: &mut ManageStore, cx: &mut Context<ManageStore>) {
    use ShotPage::*;
    use SiteNoticeKind::*;
    let mut v = m.sites.view.clone().unwrap();
    let stale = matches!(page, ManageInstallStale | ManageUpgradeConfirm);
    let diagnostic = "nginx: [emerg] unknown directive in /etc/nginx/conf.d/rokan-api.example.com.conf:3";
    let notice = |kind, text, detail| vec![SiteNotice { kind, text, detail }];
    let proxy = v.sites.iter().position(|r| r.kind == Some(SiteType::Proxy));
    let mut select = proxy;
    match page {
        ManageInstallStale | ManageUpgradeConfirm => {
            v.state = SitesState::Absent { installable: true };
            v.version = None;
            v.sites.clear();
            v.running = false;
            select = None;
        }
        ManageIncludeManual => {
            if let IncludeState::Needed { line, .. } = v.include {
                v.include = IncludeState::Manual {
                    line,
                    reason: IncludeManual::NoHttpBlock,
                };
                v.permissions.form = false;
                v.include_text = Some(tf("ui-include-manual", &[("reason", Arg::Str(t("ui-include-no-http")))]))
            }
        }
        ManageIncludeConfirm => {
            m.model.request_new_site();
        }
        ManageSitesUnsupported => {
            v.installer = None;
            v.state = SitesState::Absent { installable: false }
        }
        ManageSitesConfig | ManageSitesManual | ManageSitesUnmanaged => select = v.sites.iter().position(|r| r.name.is_none()),
        ManageSitesDelete => select = v.sites.iter().position(|r| r.kind == Some(SiteType::Static)),
        ManageSitesEdited | ManageSitesUnloaded => {
            let r = &mut v.sites[proxy.unwrap()];
            (r.condition, r.condition_text) = if page == ManageSitesEdited {
                (SiteCondition::Edited, t("manage-site-edited"))
            } else {
                let path = r.file.rsplit_once('/').unwrap().0.into();
                v.unloaded = Some(tf("ui-site-not-included", &[("path", Arg::Str(path)), ("count", Arg::Str("1".into()))]));
                (SiteCondition::Unloaded, t("manage-site-unloaded"))
            }
        }
        ManageSitesNoDirectory => {
            v.directory = None;
            v.permissions.form = false;
            v.notices = notice(NoDirectory, t("manage-site-no-directory"), None)
        }
        ManageSitesBroken => {
            v.permissions.form = false;
            v.notices = notice(Broken, t("manage-site-broken"), Some(diagnostic.into()))
        }
        ManageSitesStopped => {
            v.running = false;
            v.notices = notice(Stopped, t("manage-site-stopped"), None)
        }
        ManageSitesIncomplete => {
            let path = v.sites.iter().find(|r| r.name.is_none()).unwrap().file.clone();
            v.notices = notice(
                ReadIncomplete,
                tf(
                    "manage-site-incomplete",
                    &[
                        ("file", Arg::Str(path.clone())),
                        ("line", Arg::Str("41".into())),
                        ("reason", Arg::Str(t("manage-cert-syntax"))),
                    ],
                ),
                Some(path),
            );
        }
        ManageSitesRestored => {
            v.notices = notice(
                Restored,
                t("manage-site-restored"),
                Some(tf("time-today", &[("time", Arg::Str("13:58".into()))])),
            )
        }
        ManageSitesRestoreFailed => {
            v.permissions.form = false;
            v.notices = notice(
                RestoreFailed,
                tf("manage-site-restore-files", &[("count", Arg::Str("1".into()))]),
                Some(v.sites[proxy.unwrap()].file.clone()),
            )
        }
        ManageSitesSelinux => v.notices = notice(Selinux, t("manage-site-selinux"), None),
        ManagePackageVersion => select = v.sites.iter().position(|r| r.name.as_deref() == Some("example.com")).or(proxy),
        _ => {}
    }
    if let Some(i) = select {
        m.select_site(i, cx)
    }
    m.sites.receive(v);
    if matches!(page, ManageSiteStats | ManageSiteStatsErrors | ManageSiteStatsEmpty) {
        stats::sample(page, m, cx);
        return;
    }
    if page == ManageSitesConfig {
        m.open_config(m.sites.row().unwrap().file.clone(), cx)
    }
    if stale || matches!(page, ManageSitesInstalling | ManageSitesSlow | ManageSitesFailed | ManageSitesInstalled) {
        m.model.sample_install(InstallChunk::Started {
            package: Package::Nginx,
            installer: if stale { Installer::Pacman } else { Installer::Apt },
            action: PackageAction::Install,
        });
        if page != ManageSitesInstalled {
            let text = if stale {
                "resolving dependencies...\nlooking for conflicting packages...\n:: Retrieving packages...\nerror: failed retrieving file 'nginx-1.30.8-1-x86_64.pkg.tar.zst' from geo.mirror.pkgbuild.com : The requested URL returned error: 404\nerror: failed to commit transaction (failed to retrieve some files)"
            } else {
                "Selecting previously unselected package nginx-common.\nUnpacking nginx-common…"
            };
            m.model.sample_install(InstallChunk::Output { text: text.into() });
        }
        if page == ManageSitesSlow {
            m.model.sample_install(InstallChunk::Slow)
        }
        if stale || matches!(page, ManageSitesFailed | ManageSitesInstalled) {
            let ok = page == ManageSitesInstalled;
            m.model.sample_install(InstallChunk::Done {
                installed: ok,
                enabled: ok,
                started: ok,
                code: Some(if ok { 0 } else { 1 }),
                failure: (!ok).then_some(if stale { InstallFailure::StaleMirror } else { InstallFailure::Other }),
                notes: vec![],
                version: None,
            })
        }
    }
    if matches!(page, ManageUpgradeConfirm | ManagePackageVersion) {
        let action = if page == ManageUpgradeConfirm {
            PackageAction::InstallWithUpgrade
        } else {
            PackageAction::Check
        };
        m.started(m.model.request_package(Package::Nginx, action), cx)
    }
    m.sync(m.model.state(), cx);
    cx.notify()
}
#[cfg(test)]
mod tests {
    use super::super::{site_sheets::Prompt, tests::Scene};
    use super::*;
    use crate::{
        bridge::{draw, lock_hidden, wait_until},
        shell::tests::{assert_static, shutdown},
    };
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
    use rokan_app::backend::mock::MockScenario;

    fn selected(cx: &mut TestAppContext, index: usize) -> (Scene, &mut VisualTestContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        s.store.update(cx, |m, cx| m.select_site(index, cx));
        s.wait(cx, |m| m.sites.pane.detail.is_some() && m.model.settled());
        draw(cx);
        (s, cx)
    }
    #[gpui_kit::test]
    fn manual_include_banner_copies_snippet(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 6, ManageSection::Sites);
        s.store.update(cx, |m, cx| prepare_sample(ShotPage::ManageIncludeManual, m, cx));
        draw(cx);
        assert_eq!(cx.debug_bounds("include-line").unwrap().size.height, px(31.));
        cx.update(|w, cx| {
            w.click("include-copy", cx);
            let IncludeState::Manual { line, .. } = &s.store.read(cx).sites.view.as_ref().unwrap().include else {
                panic!()
            };
            assert_eq!(cx.read_from_clipboard().unwrap().text().as_ref(), Some(line));
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn certificate_link_reveals_exact_binding(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 1);
        let used = s.store.read_with(cx, |m, _| m.sites.row().unwrap().tls.clone().unwrap());
        s.store.update(cx, |m, cx| {
            m.model.filter_certs(true, "none".into());
            m.update(cx)
        });
        cx.update(|w, cx| w.click("site-certificate", cx));
        s.wait(cx, |m| m.section() == ManageSection::Certs && m.certs.item().is_some());
        s.store.read_with(cx, |m, _| {
            let cert = m.certs.item().unwrap();
            assert!(cert.binding.is_some() && cert.binding == used.cert || cert.paths.contains(&used.path));
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn site_sidebar_and_inspector_actions(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        s.store.read_with(cx, |m, _| {
            assert_eq!(m.count(ManageSection::Sites), Some(4));
            let rows = &m.sites.view.as_ref().unwrap().sites;
            assert_eq!(
                rows.iter().map(site_domain).collect::<Vec<_>>(),
                [
                    t("ui-site-default"),
                    "api.example.com".into(),
                    "docs.example.com".into(),
                    "old.example.net".into()
                ]
            );
            assert_eq!(rows[1].ports, "80, 443");
            assert_eq!(rows[1].days, Some(9));
            assert_eq!(rows[3].condition, SiteCondition::Disabled);
            assert!(m.sites.pane.log.is_none());
        });
        assert!(cx.debug_bounds("site-config").is_some());
        assert!(cx.debug_bounds("site-edit").is_none());
        s.store.update(cx, |m, cx| m.select_site(1, cx));
        s.wait(cx, |m| m.sites.pane.detail.is_some());
        draw(cx);
        for id in ["site-edit", "site-disable", "site-logs", "site-certificate"] {
            assert!(cx.debug_bounds(id).is_some(), "{id}");
        }
        assert!(cx.debug_bounds("site-config").is_none());
        let toolbar = cx.debug_bounds("manage-toolbar").unwrap();
        let header = cx.debug_bounds("manage-inspector-header").unwrap();
        cx.update(|w, _| {
            for bounds in [w.find(("sites-filter", 0usize)).bounds(), w.find("site-new").bounds()] {
                assert!(toolbar.contains(&bounds.center()));
            }
            assert!(header.contains(&w.find("site-more").bounds().center()));
        });
        assert!(header.contains(&cx.debug_bounds("site-title").unwrap().center()));
        assert!(cx.debug_bounds("site-edit").unwrap().top() >= header.bottom());
        assert_static(cx);
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn sites_availability_and_installation(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 4, ManageSection::Sites);
        s.store.update(cx, |m, cx| {
            let view = m.sites.view.as_ref().unwrap();
            assert_eq!(view.state, SitesState::Absent { installable: true });
            assert_eq!(view.installer, Some(Installer::Dnf));
            assert!(!m.sites.permissions().files);
            m.started(m.model.request_package(Package::Nginx, PackageAction::Install), cx);
        });
        s.wait(cx, |m| m.sites.view.as_ref().unwrap().running && m.sites.permissions().form);
        shutdown(&s.root, cx);
        let (s, cx) = Scene::ready(cx, 5, ManageSection::Sites);
        s.store.read_with(cx, |m, _| {
            assert!(matches!(&m.sites.view.as_ref().unwrap().state,SitesState::Unmanaged{reason} if reason.contains("/usr/local/nginx")));
            assert!(!m.sites.permissions().files && !m.sites.permissions().form);
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn site_actions_and_owned_directory(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 2);
        s.store.read_with(cx, |m, _| {
            let mut d = m.sites.pane.detail.clone().unwrap();
            assert_eq!(removable_root(d.clone()).as_deref(), Some("/var/www/docs.example.com"));
            d.settings.root = Some("/srv/docs".into());
            assert!(removable_root(d).is_none());
        });
        for (change, condition) in [(SiteChange::Disable, SiteCondition::Disabled), (SiteChange::Enable, SiteCondition::Enabled)] {
            s.store.update(cx, |m, cx| m.change_site(change, cx));
            s.wait(cx, |m| {
                m.model.settled() && m.sites.pane.detail.is_some() && m.sites.row().is_some_and(|r| r.condition == condition)
            });
        }
        assert_eq!(s.store.read_with(cx, |m, _| m.sites.pane.detail.as_ref().unwrap().history.len()), 3);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn site_prompts_confirm(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 2);
        for prompt in [Prompt::Disable, Prompt::Delete, Prompt::Edited, Prompt::Missing] {
            let calls = s.core.mock_calls("manage".into());
            s.store.update(cx, |m, cx| m.prompt_site(prompt, cx));
            wait_until(cx, |cx| s.shell.read_with(cx, |sh, _| sh.sheet.is_some()));
            crate::shot::finish_frames(cx);
            if matches!(prompt, Prompt::Edited | Prompt::Missing) {
                cx.update(|w, _| {
                    let other = w.find("site-alternative").bounds();
                    let cancel = w.find("dialog-cancel").bounds();
                    assert_eq!(other.center().y, cancel.center().y);
                    assert!(other.right() < cancel.left());
                })
            }
            cx.update(|w, cx| w.press("escape", cx));
            s.wait(cx, |m| m.sites.prompt.is_none());
            assert_eq!(calls, s.core.mock_calls("manage".into()));
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn sheets_the_store_drops_play_their_exit(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 2);
        let shown = |cx: &mut VisualTestContext| s.shell.read_with(cx, |sh, _| sh.sheet.is_some());
        s.store.update(cx, |m, cx| m.prompt_site(Prompt::History, cx));
        wait_until(cx, |cx| s.shell.read_with(cx, |sh, _| sh.sheet.is_some()));
        ui::assert_exit_plays(cx, shown, |cx| cx.update(|w, cx| w.click("history-close", cx)));
        cx.update(|_, cx| super::super::issue::open_issue_wizard(&s.root, cx));
        s.wait(cx, |m| m.order.pane.visible);
        ui::assert_exit_plays(cx, shown, |cx| cx.update(|w, cx| w.click("issue-cancel", cx)));
        assert!(s.store.read_with(cx, |m, _| m.sites.prompt.is_none() && m.order.pane.current.is_none()));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn site_sheets_close_on_lock(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 2);
        s.store.update(cx, |m, cx| m.prompt_site(Prompt::History, cx));
        wait_until(cx, |cx| s.shell.read_with(cx, |sh, _| sh.sheet.is_some()));
        futures::executor::block_on(s.core.set_password(None, "temporary-password".into())).unwrap();
        lock_hidden(&s.root, cx);
        s.wait(cx, |m| m.sites.prompt.is_none() && m.sites.view.is_none());
        assert!(s.shell.read_with(cx, |sh, _| sh.sheet.is_none()));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn deleted_site_can_retry_ban_cleanup_without_revision(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 1);
        for (name, failed) in [("removed", false), ("api.example.com", true)] {
            s.store.update(cx, |m, cx| {
                m.sites.pane.saved = Some(SavedSite {
                    name: name.into(),
                    result: SiteResult {
                        ban_pending: true,
                        applied: true,
                        message: t("manage-ban-pending"),
                        output: None,
                        revision: None,
                        closed_ports: vec![],
                    },
                });
                m.retry_ban(cx)
            });
            s.wait(cx, |m| {
                m.model.settled() && (m.issue().is_some() || !m.sites.pane.saved.as_ref().unwrap().result.ban_pending)
            });
            s.store.read_with(cx, |m, _| {
                assert_eq!(m.issue().is_some(), failed);
                assert_eq!(m.sites.pane.saved.as_ref().unwrap().result.ban_pending, failed);
            });
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn site_log_keeps_requested_path_and_manual_target_labels(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 1);
        s.store.update(cx, |m, cx| {
            let mut manual = m.sites.view.as_ref().unwrap().sites[0].clone();
            assert_eq!(site_target_label(&manual), t("ui-site-root"));
            manual.target = Some("http://127.0.0.1:8025".into());
            assert_eq!(site_target_label(&manual), t("ui-site-forward-target"));
            assert_eq!(m.sites.pane.log.as_deref(), Some("nginx/rokan-api.example.com.access.log"));
            m.show_site_log(cx)
        });
        s.wait(cx, |m| m.section() == ManageSection::Logs && m.model.settled());
        assert_eq!(s.core.manage().log_state().path.as_deref(), Some("nginx/rokan-api.example.com.access.log"));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn site_pending_ban_shows_affected_site(cx: &mut TestAppContext) {
        if crate::shot::check_output(&[ShotPage::ManageSecuritySitePending]) {
            return;
        }
        let (s, cx) = Scene::open(cx, MockScenario::Management);
        cx.update(|w, cx| crate::shot::prepare(ShotPage::ManageSecuritySitePending, s.shell.clone(), w, cx));
        crate::shot::wait_ready(cx);
        s.store.read_with(cx, |m, _| {
            assert_eq!(m.sites.row().unwrap().domains, ["shop.example.com"]);
            let settings = &m.sites.pane.detail.as_ref().unwrap().settings;
            assert_eq!(settings.limit.as_ref().unwrap().rate, 20);
            assert_eq!(settings.ban.as_ref().unwrap().maxretry, 30);
            assert_eq!(settings.origin, Some(SiteOrigin::Cloudflare));
            assert_eq!(m.sites.pane.saved.as_ref().unwrap().result.message, t("manage-ban-rejected"));
        });
        shutdown(&s.root, cx)
    }
    crate::shot::shot_tests!(site_shots:
        ManageSites,
        ManageSitesManual,
        ManageSitesHistory,
        ManageSitesDisable,
        ManageSitesDelete,
        ManageSitesEdited,
        ManageSitesMissing,
        ManageSitesAbsent,
        ManageSitesUnsupported,
        ManageSitesInstalling,
        ManageSitesSlow,
        ManageSitesInstalled,
        ManageSitesFailed,
        ManageSitesUnmanaged,
        ManageSitesNoDirectory,
        ManageSitesIncomplete,
        ManageSitesBroken,
        ManageSitesStopped,
        ManageSitesRestored,
        ManageSitesRestoreFailed,
        ManageSitesFirewall,
        ManageSitesSelinux,
        ManageSitesUnloaded,
        ManageInstallStale,
        ManageUpgradeConfirm,
        ManageIncludeConfirm,
        ManageIncludeManual,
        ManagePackageVersion,
    );
    fn site_shots(cx: &mut TestAppContext, page: ShotPage) {
        use ShotPage::*;
        let (s, cx) = Scene::open(cx, MockScenario::Management);
        cx.update(|w, cx| crate::shot::prepare(page, s.shell.clone(), w, cx));
        crate::shot::wait_ready(cx);
        s.store.read_with(cx, |m, cx| {
            assert_eq!(m.section(), ManageSection::Sites);
            let v = m.sites.view.as_ref().unwrap();
            match page {
                ManageSites => assert_eq!(m.sites.pane.detail.as_ref().unwrap().settings.name, "api.example.com"),
                ManageSitesManual => assert!(m.sites.row().unwrap().name.is_none()),
                ManageSitesInstalling | ManageSitesSlow | ManageSitesInstalled | ManageSitesFailed | ManageInstallStale => {
                    assert!(m.packages.pane.job.is_some())
                }
                ManageSitesUnloaded => assert_eq!(m.sites.row().unwrap().condition, SiteCondition::Unloaded),
                ManageSitesAbsent | ManageSitesUnsupported => assert_eq!(
                    v.state,
                    SitesState::Absent {
                        installable: page == ManageSitesAbsent
                    }
                ),
                ManageSitesUnmanaged => assert!(matches!(v.state, SitesState::Unmanaged { .. })),
                ManageIncludeConfirm => {
                    assert!(s.shell.read(cx).sheet.is_some());
                    assert_eq!(m.sites.pane.selected, Some(0));
                }
                ManageIncludeManual => assert!(matches!(v.include, IncludeState::Manual { .. })),
                ManagePackageVersion => {
                    assert!(m.model.package_check(Package::Nginx).unwrap().version.available.is_some());
                    assert!(m.sites.checked.is_some());
                }
                ManageSitesFirewall => assert_eq!(m.sites.pane.saved.as_ref().unwrap().result.closed_ports, [443]),
                ManageSitesHistory | ManageSitesDisable | ManageSitesDelete | ManageSitesEdited | ManageSitesMissing | ManageUpgradeConfirm => {
                    assert!(s.shell.read(cx).sheet.is_some())
                }
                _ => assert!(!v.notices.is_empty(), "{page:?}"),
            }
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn an_empty_filter_keeps_focus_on_the_site_list(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 1);
        let held = |cx: &mut VisualTestContext| cx.update(|w, cx| w.focused(cx).is_some_and(|f| f.is_rendered(w)));
        s.store.update_in(cx, |m, w, cx| m.list.row().focus(w, cx));
        draw(cx);
        assert!(held(cx));
        s.store.update(cx, |m, cx| m.filter_sites(None, "no such site".into(), cx));
        draw(cx);
        draw(cx);
        assert!(held(cx), "the empty list dropped the focus");
        s.store.update(cx, |m, cx| m.filter_sites(None, String::new(), cx));
        draw(cx);
        let before = s.store.read_with(cx, |m, _| m.sites.pane.selected);
        cx.simulate_keystrokes("down");
        assert_ne!(s.store.read_with(cx, |m, _| m.sites.pane.selected), before);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn site_filter_preserves_selection_and_moves_with_visible_rows(cx: &mut TestAppContext) {
        let (s, cx) = selected(cx, 1);
        s.store.update_in(cx, |m, w, cx| {
            m.filter_sites(Some(false), String::new(), cx);
            assert_eq!(m.sites.row().unwrap().name.as_deref(), Some("api.example.com"));
            let down = gpui_kit::KeyDownEvent {
                keystroke: gpui_kit::Keystroke::parse("down").unwrap(),
                is_held: false,
                prefer_character_input: false,
            };
            m.move_site(&down, w, cx);
            assert_eq!(m.sites.row().unwrap().name.as_deref(), Some("docs.example.com"));
            m.filter_sites(None, "OLD".into(), cx);
            assert_eq!(m.sites.row().unwrap().name.as_deref(), Some("old.example.net"));
            m.filter_sites(Some(true), "OLD".into(), cx);
            assert!(m.sites.row().is_none());
        });
        shutdown(&s.root, cx)
    }
}
