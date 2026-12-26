//! Mirrors Certs.swift and ProbeShots.swift. A row is keyed by its first path: the agent merges
//! certificates by fingerprint and gives each path to one certificate or one unreadable entry.
use super::*;
use common::{ManageSearch, ManageToolbar};
use gpui_kit::{ScrollStrategy, SharedString, UniformListScrollHandle};
use sheets::OrderKind;
use std::collections::BTreeMap;

pub(super) fn id(c: &CertItem) -> Option<&str> {
    match &c.binding {
        Some(CertRef::Rokan { id }) => Some(id),
        _ => None,
    }
}
fn bot(c: &CertItem) -> Option<&str> {
    c.certbot.as_ref().map(|b| b.name.as_str())
}
struct Row {
    path: SharedString,
    name: SharedString,
    expiry: SharedString,
    source: SharedString,
    issuer: SharedString,
    dot: ui::Status,
}
impl Row {
    fn new(c: &CertItem) -> Self {
        Self {
            path: c.paths.first().cloned().unwrap_or_default().into(),
            name: cert_primary_name(c).into(),
            expiry: cert_expiry(c.status, c.days, false).into(),
            source: c.source.clone().into(),
            issuer: c.issuer.clone().into(),
            dot: match cert_dot(c) {
                ManageDot::Ok => ui::Status::Ok,
                ManageDot::Warn => ui::Status::Warn,
                ManageDot::Alert => ui::Status::Alert,
                ManageDot::Offline => ui::Status::Offline,
            },
        }
    }
    fn color(&self) -> crate::theme::ThemeColorName {
        match self.dot {
            ui::Status::Ok => Text,
            ui::Status::Warn => StatusWarn,
            _ => TextAlert,
        }
    }
}
struct Deployment {
    ticket: u64,
    name: String,
    reason: String,
    renewal: String,
    retry: String,
}
impl Deployment {
    fn new(model: &ManageModel, ticket: u64, name: String, fault: DeployFault) -> Self {
        let retry = t(if fault == DeployFault::Download {
            "ui-issue-fetch"
        } else {
            "ui-issue-deploy-retry"
        });
        Self {
            ticket,
            name,
            reason: model.deployment_failure(fault, false),
            renewal: model.deployment_failure(fault, true),
            retry,
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Delete,
    Force,
    Renew,
    Replace,
}

#[derive(Default)]
pub struct State {
    pub(super) view: Option<CertView>,
    pub(super) pane: CertsPane,
    rows: Vec<Row>,
    dns_names: HashMap<String, SharedString>,
    trouble: Vec<(SharedString, SharedString)>,
    input: Option<ManageSearch>,
    scroll: UniformListScrollHandle,
    renewal: RenewalPane,
    renewal_lines: Option<(SharedString, Option<SharedString>)>,
    output: install::JobOutput,
    can_renew: bool,
    detail: Detail,
    upload_time: Option<(CertItem, Option<String>)>,
    pub(super) question: Option<(Action, CertItem)>,
    undeployed: BTreeMap<String, Deployment>,
    order: Option<(u64, String, bool)>,
    cloud: Option<(String, String)>,
    pub(super) upload: Option<upload::Draft>,
    pub(super) result: Option<String>,
}
impl State {
    pub(super) fn clear(&mut self) {
        *self = Self::default()
    }
    pub(super) fn item(&self) -> Option<&CertItem> {
        self.view.as_ref()?.certs.get(self.pane.selected? as usize)
    }
    pub(super) fn uploaded_index(&self) -> Option<usize> {
        self.view.as_ref()?.certs.iter().position(|c| c.origin == Some(CertOrigin::Uploaded))
    }
    fn receive(&mut self, v: CertView) {
        self.rows = v.certs.iter().map(Row::new).collect();
        self.dns_names = v
            .certs
            .iter()
            .zip(&self.rows)
            .filter_map(|(c, row)| Some((id(c)?.to_owned(), row.name.clone())))
            .collect();
        self.trouble = v
            .unreadable
            .iter()
            .map(|r| {
                let reason = t(match r.problem {
                    CertProblem::NotRegular => "ui-cert-regular",
                    CertProblem::TooLarge => "manage-cert-large",
                    CertProblem::NotCertificate => "ui-cert-invalid",
                    CertProblem::Unreadable => "manage-cert-unreadable",
                });
                (r.path.clone().into(), tf("ui-cert-trouble", &[("reason", Arg::Str(reason))]).into())
            })
            .collect();
        self.view = Some(v)
    }
    fn place(&mut self, pane: CertsPane) {
        if pane.reveal != self.pane.reveal {
            if pane.query != self.pane.query {
                self.input = None
            }
            if let Some(row) = pane.rows.iter().position(|i| Some(*i) == pane.selected) {
                self.scroll.scroll_to_item(row, ScrollStrategy::Center)
            }
        }
        self.pane = pane;
        if self.question.as_ref().is_some_and(|(_, c)| self.item() != Some(c)) {
            self.question = None
        }
    }
    pub(super) fn sync(&mut self, model: &ManageModel, old: &ManageSnapshot, n: &ManageSnapshot, _: &mut Context<ManageStore>) -> bool {
        if !matches!(n.section, ManageSection::Certs | ManageSection::Sites) {
            return false;
        }
        if self.view.is_none() || old.cert_version != n.cert_version {
            let mut pane = model.certs_pane(self.pane.version);
            if let Some(view) = pane.list.take() {
                self.receive(view)
            }
            self.place(pane)
        }
        if n.section != ManageSection::Certs {
            return true;
        }
        if old.section != n.section || old.renewal_version != n.renewal_version || self.renewal.version != n.renewal_version {
            let next = model.renewal_state();
            self.output.read(model, OutputSource::Renew, next.stream, next.version);
            self.renewal_lines = next.job.as_ref().and_then(|job| job.result.as_deref()).map(|result| {
                let mut lines = result.splitn(2, '\n');
                (lines.next().unwrap_or_default().into(), lines.next().map(Into::into))
            });
            self.renewal = next;
        }
        if old.order_version != n.order_version || old.section != n.section {
            let pane = model.order_state();
            self.order = pane.current.as_ref().and_then(|j| {
                if pane.visible || j.state.is_none() || matches!(j.state, Some(IssueState::Issued { .. })) {
                    return None;
                }
                let done = order_flags(j.state.clone(), false, j.message.is_some(), j.deploying.clone()).finished;
                let name = j
                    .request
                    .as_ref()
                    .and_then(|r| r.domains.first())
                    .cloned()
                    .unwrap_or_else(|| t("manage-issue-start"));
                Some((j.ticket, name, done))
            });
            self.undeployed.clear();
            for (key, j) in pane.retries {
                if let Some(IssueState::Issued { deploy, .. }) = j.state {
                    let name = j
                        .request
                        .and_then(|r| r.domains.into_iter().next())
                        .unwrap_or_else(|| t("manage-issue-deployment"));
                    self.undeployed.insert(key, Deployment::new(model, j.ticket, name, deploy));
                }
            }
        }
        self.detail = Detail::new(self, model);
        self.can_renew = self.item().and_then(bot).is_some_and(|name| model.can_renew(name.into()));
        true
    }
    pub(super) fn toolbar(root: &Entity<Store>, _: &mut Window, cx: &mut App) -> ManageToolbar {
        let theme = root.read(cx).theme();
        let store = &root.read(cx).features.manage;
        let m = store.read(cx);
        let s = &m.certs;
        let view = s.view.as_ref();
        let choices = vec![
            ui::Choice {
                id: Some("cert-all"),
                ..ui::Choice::new(t("ui-manage-all")).detail(view.map_or(0, |v| v.certs.len()).to_string())
            },
            ui::Choice {
                id: Some("cert-attention"),
                ..ui::Choice::new(t("ui-cert-attention")).detail(view.map_or(0, |v| v.attention).to_string())
            },
        ];
        let owner = store.clone();
        let filters = ui::seg_control(
            "cert-filter",
            choices,
            s.pane.attention as usize,
            ui::ControlSize::Compact,
            theme,
            move |i, _, cx| {
                owner.update(cx, |m, cx| {
                    m.model.filter_certs(*i == 1, m.certs.pane.query.clone());
                    m.update(cx)
                })
            },
        );
        let mut actions = div()
            .flex()
            .items_center()
            .gap(px(theme.metrics.spacing[1]))
            .children(s.input.as_ref().map(|i| i.view(theme).min_w_0()));
        for (issue, key, g, tip, button) in [
            (true, "manage-issue-start", Glyph::Plus, "ui-tip-cert-issue", "cert-issue"),
            (false, "manage-cert-upload", Glyph::Export, "ui-tip-cert-upload", "cert-upload"),
        ] {
            let owner = store.clone();
            let root = root.clone();
            let b = ui::button(t(key), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                .icon(g)
                .id(button)
                .disabled(!issue && m.refused(ManageAction::Certificate { id: None }))
                .on_click(move |_, w, cx| {
                    if issue {
                        open_issue_wizard(&root, cx)
                    } else {
                        upload::open(&owner, None, w, cx)
                    }
                })
                .help(t(tip))
                .build(theme);
            actions = actions.child(b)
        }
        ManageToolbar {
            filters: Some(filters.into_any_element()),
            actions: Some(actions.into_any_element()),
        }
    }
    pub(super) fn inspector_header(root: &Entity<Store>, _: &mut Window, cx: &mut App) -> Option<common::InspectorHeader> {
        let r = root.read(cx);
        let theme = r.theme();
        let s = &r.features.manage.read(cx).certs;
        let name = s.rows.get(s.pane.selected? as usize)?.name.clone();
        let title = div()
            .debug_selector(|| "cert-title".into())
            .text_size(px(theme.metrics.body))
            .flex()
            .items_center()
            .gap(px(theme.metrics.spacing[1]))
            .child(icon(Glyph::SealCheck, px(theme.metrics.icon), theme.color(Icon)))
            .child(
                ui::clipped("cert-name", name, theme)
                    .text_ellipsis_middle()
                    .font_family(theme.terminal_family.clone())
                    .min_w_0(),
            );
        Some(common::InspectorHeader {
            title: title.into_any_element(),
            actions: None,
        })
    }
}
impl ManageStore {
    pub(super) fn select_cert(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(cert) = self.certs.view.as_ref().and_then(|v| v.certs.get(index)) {
            self.model.select_cert(cert);
            self.update(cx)
        }
    }
    fn read_upload_time(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.certs.item().filter(|c| c.origin == Some(CertOrigin::Uploaded)) else {
            return;
        };
        if !self.visible || self.certs.upload_time.as_ref().is_some_and(|(read, _)| read == c) {
            return;
        }
        let Some(key) = id(c).map(str::to_owned) else { return };
        let cert = c.clone();
        self.certs.upload_time = Some((cert.clone(), None));
        let model = self.model.clone();
        self.after(async move { model.cert_uploaded_at(key).await }, cx, move |m, stamp, _| {
            if let Some((read, time)) = &mut m.certs.upload_time
                && *read == cert
            {
                *time = Some(stamp.map(|v| manage_time(v, false)).unwrap_or_else(|| t("ui-cert-unreadable")))
            }
        })
    }
}
pub(super) fn inputs(root: &Entity<Store>, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) {
    if store.read(cx).certs.input.is_none() {
        let input = ManageSearch::new("ui-cert-search", store, w, cx, |m, text, cx| {
            m.model.filter_certs(m.certs.pane.attention, text);
            m.update(cx)
        });
        store.update(cx, |m, _| m.certs.input = Some(input))
    }
    store.update(cx, |m, cx| m.read_upload_time(cx));
    let s = &store.read(cx).certs;
    if let Some(DnsMode::Cloudflare { secret, .. }) = s.item().and_then(|c| c.dns.as_ref())
        && s.cloud.as_ref().is_none_or(|(id, _)| id != secret)
    {
        let key = secret.clone();
        let ai = root.read(cx).core().ai();
        store.update(cx, |m, cx| {
            m.certs.cloud = Some((key.clone(), "DNS · Cloudflare".into()));
            let generation = m.generation;
            cx.spawn(async move |weak, cx| {
                if let Ok(rows) = ai.platform_secrets().await
                    && let Some(row) = rows.into_iter().find(|r| r.id == key)
                {
                    let _ = weak.update(cx, |m, cx| {
                        if generation == m.generation
                            && let Some((id, name)) = &mut m.certs.cloud
                            && *id == key
                        {
                            *name = tf("ui-issue-cloud", &[("name", Arg::Str(row.name))]);
                            cx.notify()
                        }
                    });
                }
            })
            .detach()
        })
    }
}
fn renew(m: &mut ManageStore, mode: RenewMode, cx: &mut Context<ManageStore>) {
    if let Some(name) = m.certs.item().and_then(bot) {
        m.started(m.model.renew(name.into(), mode), cx)
    }
}
fn ask(m: &mut ManageStore, action: Action, cx: &mut Context<ManageStore>) {
    let Some(c) = m.certs.item().cloned() else { return };
    if action == Action::Renew && !early_renewal(c.not_before, c.not_after, m.now() as u64) {
        m.started(m.model.request_renewal(c, false), cx);
    } else {
        m.certs.question = Some((action, c));
        cx.notify()
    }
}

fn columns(row: Option<(&Row, &CertItem)>, selected: bool, theme: &Theme) -> Div {
    let d = &theme.metrics;
    let label = |key, field: fn(&Row) -> &SharedString| row.map_or_else(|| SharedString::from(t(key)), |(l, _)| field(l).clone());
    let name = label("ui-cert-domains", |l| &l.name);
    let issuer = label("ui-cert-issuer", |l| &l.issuer);
    let mut domain = div().flex().items_center().gap(px(d.spacing[1])).flex_1().min_w_0();
    if let Some((l, _)) = row {
        domain = domain.child(ui::status_dot("status", l.dot, theme))
    }
    domain = domain.child(ui::clipped("domain", name, theme).text_ellipsis_middle().min_w_0());
    if let Some((_, c)) = row
        && c.names.len() > 1
    {
        domain = domain.child(div().text_color(theme.color(TextTertiary)).child(format!("+{}", c.names.len() - 1)))
    }
    ui::panel_table_row(row.is_none(), selected, theme)
        .child(domain)
        .child(
            div()
                .w(px(d.h56 * 3.))
                .text_color(theme.color(row.map_or(TextTertiary, |(r, _)| r.color())))
                .child(label("ui-cert-expiry", |r| &r.expiry)),
        )
        .child(div().w(px(d.h44 * 2.)).truncate().child(label("ui-manage-source", |r| &r.source)))
        .child(
            ui::tooltip(
                "issuer",
                if row.is_none() { t("ui-tip-cert-issuer").into() } else { issuer.clone() },
                div().truncate().text_color(theme.color(TextTertiary)).child(issuer),
                theme,
            )
            .flex_1()
            .max_w(px(d.h32 * 8.))
            .min_w_0(),
        )
}
fn deployment<'a>(key: &str, job: &Deployment, detail: Option<bool>, store: &Entity<ManageStore>, refused: bool, theme: &'a Theme) -> ui::PanelBanner<'a> {
    let mut banner = match detail {
        None => ui::panel_banner(job.name.clone(), theme).detail(job.reason.clone()),
        Some(true) => ui::panel_banner(job.renewal.clone(), theme).detail(t("ui-issue-renew-old")),
        Some(false) => ui::panel_banner(job.reason.clone(), theme),
    };
    let (owner, ticket, key) = (store.clone(), job.ticket, key.to_owned());
    banner = banner.warning();
    if refused {
        return banner;
    }
    banner.button(("retry-deploy", ticket as usize), job.retry.clone(), move |_, _, cx| {
        owner.update(cx, |m, cx| m.started(m.model.retry_deployment(ticket, key.clone()), cx))
    })
}
pub(super) fn page(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> AnyElement {
    let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
    let theme = root.read(cx).theme();
    let d = &theme.metrics;
    let m = store.read(cx);
    let s = &m.certs;
    let mut body = div().size_full().flex().flex_col().text_size(px(d.body)).text_color(theme.color(Text));
    if let Some((ticket, name, done)) = &s.order {
        let mut banner = ui::panel_banner(if *done { name.clone() } else { t("manage-issue-start") }, theme);
        if !done {
            banner = banner.progress()
        }
        let (owner, ticket) = (store.clone(), *ticket);
        body = body.child(banner.button("issue-progress", t("ui-issue-progress"), move |_, _, cx| {
            owner.update(cx, |m, cx| {
                m.model.show_order(ticket, true);
                m.update(cx)
            })
        }))
    }
    let selected = s.item().and_then(id);
    let refused = m.refused(ManageAction::Issue { staging: false });
    for (key, job) in &s.undeployed {
        if selected != Some(key) {
            body = body.child(deployment(key, job, None, store, refused, theme))
        }
    }
    let Some(v) = &s.view else { return body.into_any_element() };
    for (i, key) in v.unsaved.iter().enumerate() {
        let owner = store.clone();
        let key = key.clone();
        let mut banner = ui::panel_banner(t("ui-issue-unsaved"), theme).alert();
        if let Some(name) = s.dns_names.get(&key) {
            banner = banner.detail(name.clone())
        } else if let Some(job) = s.undeployed.get(&key) {
            banner = banner.detail(job.name.clone())
        }
        if !m.refused(ManageAction::Dns { cert: key.clone() }) {
            banner = banner.button(("retry-dns", i), t("ui-issue-save-retry"), move |_, _, cx| {
                owner.update(cx, |m, cx| m.started(m.model.retry_dns(key.clone()), cx))
            })
        }
        body = body.child(banner)
    }
    if s.pane.missing {
        body = body.child(ui::panel_banner(t("manage-not-found"), theme).alert().symbol(Glyph::Warning));
    }
    if let Some(result) = &s.result {
        let owner = store.clone();
        body = body.child(
            ui::panel_banner(result.clone(), theme)
                .symbol(Glyph::Check)
                .dismiss("cert-result", move |_, _, cx| {
                    owner.update(cx, |m, cx| {
                        m.certs.result = None;
                        cx.notify()
                    })
                }),
        )
    }
    if let Some(error) = &s.renewal.issue {
        let owner = store.clone();
        body = body.child(
            ui::panel_banner(error.clone(), theme)
                .alert()
                .button("reattach", t("ui-cert-reattach"), move |_, _, cx| {
                    owner.update(cx, |m, cx| m.refresh(false, cx))
                }),
        )
    } else if s.renewal.job.as_ref().is_some_and(|j| j.running && s.item().and_then(bot) != Some(&j.name)) {
        body = body.child(ui::panel_banner(t("ui-cert-renewing"), theme).progress())
    }
    let mut meta = m.snapshot.name.clone();
    if let Some(ver) = &v.certbot {
        meta.push_str(" · certbot");
        if !ver.is_empty() {
            meta.push(' ');
            meta.push_str(ver)
        }
    }
    if v.nginx == NginxRead::Read {
        meta.push_str(" · ");
        meta.push_str(&t("ui-cert-nginx"))
    }
    body = body.child(
        common::info_header(theme)
            .child(div().flex_1().min_w_0().truncate().text_ellipsis_middle().child(meta))
            .when(root.read(cx).settings().cert_notice, |e| {
                e.child(div().flex_none().pr(px(d.spacing[2])).child(t("ui-cert-daily")))
            }),
    );
    if let NginxRead::Failed { file, line, problem } = &v.nginx {
        let reason = t(match problem {
            NginxProblem::Syntax => "manage-cert-syntax",
            NginxProblem::TooManyFiles => "manage-cert-many",
            NginxProblem::TooLarge => "manage-cert-large",
            NginxProblem::TooDeep => "manage-cert-deep",
            NginxProblem::Unreadable => "manage-cert-unreadable",
        });
        body = body.child(ui::panel_banner(t("ui-cert-nginx-error"), theme).alert().detail(tf(
            "ui-cert-line",
            &[
                ("file", Arg::Str(file.clone())),
                ("line", Arg::Str(line.to_string())),
                ("reason", Arg::Str(reason)),
            ],
        )))
    }
    let (owner, keys) = (store.clone(), store.clone());
    let list = ui::list_nav::roving(div().id("cert-list"), &m.list, s.pane.selected.is_some(), ui::RowKind::Table, t("ui-certs"))
        .flex_1()
        .min_h_0()
        .on_key_down(move |event, w, cx| {
            keys.update(cx, |m, cx| {
                let s = &m.certs;
                let rows = &s.pane.rows;
                let current = rows.iter().position(|i| Some(*i) == s.pane.selected);
                if let Some(pos) = ui::arrows(current, rows.len()).reveal(&s.scroll).focus(m.list.row()).key(event, w, cx) {
                    m.select_cert(rows[pos] as usize, cx)
                }
            })
        });
    if v.certs.is_empty() && v.unreadable.is_empty() && v.pending.is_empty() {
        return body
            .child(
                list.flex().flex_col().child(
                    ui::empty_state(
                        Some(Glyph::SealCheck),
                        t("ui-cert-empty"),
                        Some((t("ui-cert-empty-detail").into(), d.detail_max)),
                        theme,
                    )
                    .flex_1()
                    .justify_center(),
                ),
            )
            .into_any_element();
    }
    body = body.child(columns(None, false, theme));
    let count = s.pane.rows.len() + s.pane.unreadable.len();
    if count == 0 {
        return body.child(list.child(common::empty_search(theme))).into_any_element();
    }
    body.child(list.child(ui::output_view::rows("cert-rows", count, &s.scroll, false, move |range, _, cx| {
        let s = &owner.read(cx).certs;
        let theme = root.read(cx).theme();
        let d = &theme.metrics;
        range
            .map(|i| {
                if let Some(&index) = s.pane.rows.get(i) {
                    let index = index as usize;
                    let row = &s.rows[index];
                    let c = &s.view.as_ref().unwrap().certs[index];
                    let selected = s.pane.selected == Some(index as u32);
                    let store = owner.clone();
                    let b = ui::control(row.path.clone(), row.name.clone(), theme);
                    let b = ui::row_semantics(ui::list_nav::rove(b, selected, &owner.read(cx).list), selected, ui::RowKind::Table)
                        .w_full()
                        .child(columns(Some((row, c)), selected, theme))
                        .on_click(move |_, _, cx| store.update(cx, |m, cx| m.select_cert(index, cx)));
                    div().child(b).into_any_element()
                } else {
                    let (path, reason) = &s.trouble[s.pane.unreadable[i - s.pane.rows.len()] as usize];
                    ui::panel_table_row(false, false, theme)
                        .id(path.clone())
                        .child(ui::status_dot("status", ui::Status::Offline, theme))
                        .child(
                            ui::clipped("cert-path", path.clone(), theme)
                                .text_ellipsis_middle()
                                .font_family(theme.terminal_family.clone())
                                .min_w_0()
                                .flex_1(),
                        )
                        .child(div().w(px(d.h56 * 3.)))
                        .child(
                            ui::clipped("cert-error", reason.clone(), theme)
                                .flex_1()
                                .max_w(px(d.h44 * 2. + d.h32 * 8. + d.spacing[1])),
                        )
                        .into_any_element()
                }
            })
            .collect()
    })))
    .into_any_element()
}

fn date(stamp: u64) -> String {
    jiff::Timestamp::from_second(stamp as i64)
        .map(|v| v.to_zoned_datetime(jiff::tz::TimeZone::UTC).date().to_string())
        .unwrap_or_else(|_| "—".into())
}
#[derive(Default)]
struct Detail {
    valid: SharedString,
    last: SharedString,
    next: Option<SharedString>,
    failed: Option<(SharedString, SharedString)>,
    unsaved: bool,
    sites: Vec<CertSite>,
}
impl Detail {
    fn new(s: &State, model: &ManageModel) -> Self {
        let Some(c) = s.item() else { return Self::default() };
        let mut d = Self {
            valid: format!("{} → {}", date(c.not_before), date(c.not_after)).into(),
            last: "—".into(),
            unsaved: id(c).is_some_and(|key| s.view.as_ref().unwrap().unsaved.iter().any(|v| v == key)),
            ..Self::default()
        };
        if let Some(meta) = &c.issued {
            d.next = meta.next_attempt.map(|v| manage_time(v, false).into());
            if let Some(a) = &meta.last_attempt {
                d.last = format!("{} · {}", manage_time(a.at, false), t(if a.ok { "ui-issue-ok" } else { "ui-failed" })).into();
            }
            d.failed = renewal_failure(meta).map(|f| (f.title.into(), f.detail.unwrap_or_default().into()))
        }
        d.sites = model.cert_sites(c);
        d
    }
}
fn controls(store: &Entity<ManageStore>, c: &CertItem, theme: &Theme, cx: &App) -> Div {
    let m = store.read(cx);
    let s = &m.certs;
    let d = &theme.metrics;
    let mut body = div().flex().flex_col().p(px(d.spacing[2])).gap(px(d.spacing[1]));
    let mut bar = div().flex().items_center().flex_wrap().gap(px(d.spacing[1]));
    let button = |label: String| ui::button(label, ui::ButtonKind::Secondary, ui::ControlSize::Regular);
    if let Some(key) = id(c) {
        let job = s.undeployed.get(key);
        for (action, title, g, tip) in [
            (Action::Renew, "manage-cert-renew", Glyph::ArrowClockwise, "ui-tip-cert-renew"),
            (Action::Replace, "ui-shortcut-replace", Glyph::Export, "ui-tip-cert-replace"),
            (Action::Delete, "ui-delete", Glyph::Trash, "ui-tip-cert-delete"),
        ] {
            if action == Action::Renew && c.issued.is_none() {
                continue;
            }
            let owner = store.clone();
            let disabled = if action == Action::Renew {
                job.is_some() || m.refused(ManageAction::Issue { staging: false })
            } else {
                m.refused(ManageAction::Certificate { id: Some(key.into()) })
            };
            let b = button(t(title) + "…")
                .icon(g)
                .id(tip)
                .disabled(disabled)
                .on_click(move |_, w, cx| {
                    if action == Action::Replace
                        && let Some(cert) = owner.read(cx).certs.item().filter(|c| c.issued.is_none()).cloned()
                    {
                        upload::open(&owner, Some(cert), w, cx)
                    } else {
                        owner.update(cx, |m, cx| ask(m, action, cx))
                    }
                })
                .help(t(tip))
                .build(theme);
            bar = bar.child(b)
        }
        body = body.child(bar);
        if let Some(job) = job {
            body = body.child(deployment(
                key,
                job,
                Some(c.can_bind),
                store,
                m.refused(ManageAction::Issue { staging: false }),
                theme,
            ))
        } else if let Some((title, note)) = &s.detail.failed {
            body = body.child(ui::panel_banner(title.clone(), theme).detail(note.clone()).warning());
        } else if c.issued.as_ref().is_some_and(|v| v.validation == Validation::Dns) && !matches!(c.dns, Some(DnsMode::Cloudflare { .. })) && !s.detail.unsaved
        {
            body = body.child(ui::panel_banner(t("ui-issue-manual-renew"), theme))
        }
        return body;
    }
    let note = |text: String, color| div().text_size(px(d.caption)).text_color(theme.color(color)).child(text);
    let Some(b) = &c.certbot else {
        return body.child(note(t("ui-cert-unmanaged"), TextTertiary));
    };
    let job = s.renewal.job.as_ref().filter(|j| j.name == b.name);
    if job.is_some_and(|j| j.running) && s.renewal.issue.is_none() {
        body = body
            .child(ui::panel_banner(t("ui-cert-renewing"), theme).progress())
            .child(note(t("ui-cert-running"), TextTertiary))
    } else {
        for (key, mode) in [("manage-cert-renew", RenewMode::Normal), ("manage-cert-test", RenewMode::Test)] {
            let owner = store.clone();
            let test = mode == RenewMode::Test;
            let mut btn = button(t(key))
                .id(key)
                .disabled(!s.can_renew || test && !b.test_available)
                .on_click(move |_, _, cx| owner.update(cx, |m, cx| renew(m, mode, cx)));
            if !test {
                btn = btn.icon(Glyph::ArrowClockwise)
            }
            bar = if test {
                bar.child(btn.help(t("ui-tip-cert-test")).build(theme))
            } else {
                bar.child(btn.build(theme))
            }
        }
        body = body.child(bar)
    }
    if s.view.as_ref().unwrap().certbot.is_none() {
        body = body.child(note(t("ui-cert-missing"), TextTertiary))
    }
    if let Some(text) = cert_renewal_note(c)
        && !job.is_some_and(|j| j.outcome == Some(RenewOutcome::TimedOut))
    {
        body = body.child(note(text, StatusWarn))
    }
    if !b.test_available {
        body = body.child(tf("ui-cert-no-test", &[("issuer", Arg::Str(c.issuer.clone()))]))
    }
    if let Some(j) = job {
        if let Some((text, reload)) = &s.renewal_lines {
            let (g, color) = match j.outcome {
                Some(RenewOutcome::Renewed | RenewOutcome::Passed) => (Glyph::Check, StatusOk),
                Some(RenewOutcome::NotDue) => (Glyph::Clock, Icon),
                _ => (Glyph::Warning, TextAlert),
            };
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(d.spacing[1]))
                    .debug_selector(|| "cert-renew-result".into())
                    .child(icon(g, px(d.icon), theme.color(color)).flex_none())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(theme.color(if color == TextAlert { TextAlert } else { Text }))
                            .child(text.clone()),
                    ),
            );
            if let Some(reload) = reload {
                body = body.child(
                    div()
                        .debug_selector(|| "cert-reload-result".into())
                        .text_size(px(d.caption))
                        .text_color(theme.color(if j.reload_failed { StatusWarn } else { TextSecondary }))
                        .child(reload.clone()),
                );
            }
            if j.outcome == Some(RenewOutcome::Passed) {
                body = body.child(note(t("ui-cert-passed-detail"), TextTertiary))
            }
            if j.outcome == Some(RenewOutcome::NotDue) {
                let owner = store.clone();
                let force = ui::button(t("ui-cert-force"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                    .help(t("ui-tip-cert-force"))
                    .disabled(!s.can_renew)
                    .on_click(move |_, _, cx| owner.update(cx, |m, cx| ask(m, Action::Force, cx)))
                    .build(theme);
                body = body
                    .child(note(tf("ui-cert-not-due-detail", &[("days", Arg::Str(c.days.to_string()))]), TextSecondary))
                    .child(force)
            }
        }
        if let Some(issue) = &j.refresh_issue {
            body = body.child(note(issue.clone(), StatusWarn))
        }
        if s.output.truncated {
            body = body.child(note(t("ui-cert-truncated"), TextTertiary))
        }
        if !s.output.bytes.is_empty() {
            body = body.child(s.output.lines.view("cert-output", theme))
        }
    }
    body
}
pub(super) fn inspector(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    let theme = root.read(cx).theme();
    let s = &store.read(cx).certs;
    let c = s.item()?;
    let d = &theme.metrics;
    let fields = || div().px(px(d.spacing[3]));
    let line = |key, value: String| ui::key_value_line(key, t(key), value, false, theme);
    let domains = fields()
        .font_family(theme.terminal_family.clone())
        .font_weight(ui::SEMIBOLD)
        .children(c.names.iter().enumerate().map(|(i, name)| {
            div()
                .id(("cert-domain", i))
                .flex()
                .items_center()
                .min_h(px(d.h24))
                .child(base::SelectableText::new("domain", name.clone()))
        }));
    let mut body = ui::scroll("cert-inspector", div().size_full(), ui::ScrollAxis::Vertical)
        .edge_fade(Panel, theme)
        .text_size(px(d.body))
        .text_color(theme.color(Text))
        .child(controls(store, c, theme, cx))
        .child(ui::detail_section(
            &root,
            "domains",
            t("ui-cert-domains"),
            Some(c.names.len().to_string()),
            domains,
        ));
    let mut info = fields()
        .child(line("ui-manage-status", cert_expiry(c.status, c.days, true)).text_color(theme.color(s.rows[s.pane.selected? as usize].color())))
        .child(line("ui-cert-issuer", c.issuer.clone()))
        .child(ui::key_value_line("ui-cert-valid", t("ui-cert-valid"), s.detail.valid.clone(), false, theme));
    if let Some(b) = &c.certbot {
        info = info.child(
            line(
                "ui-cert-auto",
                match &b.auto {
                    AutoRenew::Enabled { by } => format!("{} · {by}", t("ui-manage-enabled")),
                    AutoRenew::NotFound => t("ui-cert-no-job"),
                    AutoRenew::Impossible => t("ui-cert-impossible"),
                },
            )
            .when(!matches!(b.auto, AutoRenew::Enabled { .. }), |v| v.text_color(theme.color(StatusWarn))),
        )
    }
    if let Some(meta) = &c.issued {
        let cloud = matches!(c.dns, Some(DnsMode::Cloudflare { .. }));
        let validation = if meta.validation == Validation::Http {
            t("ui-issue-http")
        } else if let Some(DnsMode::Cloudflare { secret, .. }) = &c.dns {
            s.cloud
                .as_ref()
                .filter(|v| &v.0 == secret)
                .map_or_else(|| "DNS · Cloudflare".into(), |v| v.1.clone())
        } else {
            t("ui-issue-manual-dns")
        };
        info = info
            .child(line("ui-manage-source", t("ui-issue-origin")))
            .child(line("ui-issue-validation", validation))
            .child(line(
                "ui-cert-auto",
                t(if s.detail.unsaved {
                    "ui-issue-unsaved"
                } else if meta.validation == Validation::Http && meta.auto_renew {
                    "ui-issue-auto"
                } else if cloud {
                    "ui-issue-cloud-auto"
                } else {
                    "ui-issue-manual-auto"
                }),
            ))
            .child(ui::key_value_line("ui-issue-last", t("ui-issue-last"), s.detail.last.clone(), false, theme));
        if let Some(next) = &s.detail.next {
            info = info.child(ui::key_value_line("ui-issue-next", t("ui-issue-next"), next.clone(), false, theme))
        }
    }
    if c.origin == Some(CertOrigin::Uploaded) {
        info = info.child(line("ui-manage-source", "Rokan · ".to_owned() + &t("ui-transfers-upload")))
    }
    if c.public == Some(false) {
        info = info.child(line("ui-cert-trust", t("ui-cert-untrusted")).text_color(theme.color(StatusWarn)))
    }
    info = info
        .child(line("ui-keys-tab", c.key.clone()))
        .child(ui::key_value_line("ui-cert-serial", t("ui-cert-serial"), c.serial.clone(), true, theme))
        .child(ui::key_value_line(
            "ui-cert-fingerprint",
            t("ui-cert-fingerprint"),
            c.fingerprint.clone(),
            true,
            theme,
        ));
    body = body.child(ui::detail_section(&root, "certificate", t("ui-cert-file"), None, info));
    if c.usage_incomplete {
        body = body.child(ui::panel_banner(t("manage-cert-incomplete"), theme).alert())
    }
    if !s.detail.sites.is_empty() {
        let mut sites = div();
        for (i, CertSite { name, ports, target }) in s.detail.sites.iter().enumerate() {
            let owner = store.clone();
            let target = target.clone();
            let row = ui::control(("cert-site", i), name.clone(), theme)
                .w_full()
                .h(px(d.h28))
                .px(px(d.spacing[2]))
                .gap(px(d.spacing[1]))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(theme.terminal_family.clone())
                        .child(name.clone()),
                )
                .child(
                    div()
                        .max_w(px(d.dock_min))
                        .truncate()
                        .text_size(px(d.caption))
                        .font_weight(gpui_kit::FontWeight::NORMAL)
                        .font_features(ui::numeric())
                        .text_color(theme.color(TextTertiary))
                        .child(ports.clone()),
                )
                .when_some(target, |row, target| {
                    row.on_click(move |_, _, cx| {
                        owner.update(cx, |m, cx| {
                            m.model.show_site(target.clone());
                            m.update(cx)
                        })
                    })
                });
            sites = sites.child(row)
        }
        if c.used_by.is_empty() {
            sites = sites.child(
                fields()
                    .text_size(px(d.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(t("ui-cert-sites-note")),
            )
        }
        body = body.child(ui::detail_section(
            &root,
            "sites",
            t("ui-cert-sites"),
            Some(s.detail.sites.len().to_string()),
            sites,
        ))
    }
    let mut files = fields().children(c.paths.iter().enumerate().map(|(i, path)| {
        div()
            .id(("path", i))
            .child(ui::key_value_line("ui-cert-file", t("ui-cert-file"), path.clone(), true, theme))
    }));
    if c.origin == Some(CertOrigin::Uploaded) && id(c).is_some() {
        files = files.child(line(
            "ui-cert-upload-time",
            s.upload_time.as_ref().and_then(|(_, time)| time.clone()).unwrap_or_else(|| "…".into()),
        ))
    }
    if let Some(b) = &c.certbot {
        files = files.child(line(
            "ui-cert-auth",
            if b.authenticator == "nginx" {
                t("ui-cert-plugin")
            } else {
                b.authenticator.clone()
            },
        ));
        if b.hooks {
            files = files.child(line("ui-cert-hooks", t("ui-manage-enabled")))
        }
    }
    Some(
        body.child(ui::detail_section(&root, "files", t("ui-panel-files"), None, files))
            .into_any_element(),
    )
}
pub(super) fn wanted(m: &ManageStore, keys: &mut Vec<SheetKey>) {
    if let Some((action, c)) = &m.certs.question {
        let key = c.fingerprint.clone();
        keys.push(match action {
            Action::Delete => SheetKey::DeleteCert(key),
            Action::Force => SheetKey::ForceRenewal(key),
            Action::Renew => SheetKey::OrderConfirm(key, OrderKind::Renew),
            Action::Replace => SheetKey::OrderConfirm(key, OrderKind::Replace),
        })
    }
}
pub(super) fn build(key: &SheetKey, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    if !matches!(key, SheetKey::DeleteCert(_) | SheetKey::ForceRenewal(_) | SheetKey::OrderConfirm(..)) {
        return None;
    }
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    let m = store.read(cx);
    let (action, c) = m.certs.question.as_ref()?;
    let name = cert_primary_name(c);
    let named = |key| tf(key, &[("name", Arg::Str(name.clone()))]);
    let text = match action {
        Action::Delete => (named("ui-cert-delete-title"), t("ui-cert-delete-detail"), t("manage-cert-delete")),
        Action::Force => {
            let q = m.model.force_renewal_text(name, c.days);
            (q.title, q.message, q.action)
        }
        Action::Renew => (
            named("ui-issue-early"),
            tf(
                if c.issued.as_ref().is_some_and(|v| v.auto_renew) {
                    "ui-issue-early-note"
                } else {
                    "ui-issue-manual-early"
                },
                &[("days", Arg::Str(c.days.to_string()))],
            ),
            t("manage-cert-renew"),
        ),
        Action::Replace => (t("ui-issue-replace"), named("ui-issue-replace-note"), t("ui-issue-replace-go")),
    };
    let action = *action;
    Some(cx.new(|_| Confirmation { root, action, text }).into())
}
struct Confirmation {
    root: Entity<Store>,
    action: Action,
    text: (String, String, String),
}
impl Render for Confirmation {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.root.read(cx).features.manage.clone();
        let action = self.action;
        let (life, exit, send) = sheets::life(w, cx, move |yes, w, cx| {
            let replace = owner.update(cx, |m, cx| {
                let (a, c) = m.certs.question.take()?;
                cx.notify();
                if !yes || a != action || m.certs.item() != Some(&c) {
                    return None;
                }
                match a {
                    Action::Delete if !c.usage_incomplete && c.used_by.is_empty() => m.started(m.model.delete_certificate(id(&c)?.into()), cx),
                    Action::Delete => {}
                    Action::Force => renew(m, RenewMode::Force, cx),
                    Action::Renew => m.started(m.model.request_renewal(c, true), cx),
                    Action::Replace => return Some(c),
                }
                None
            });
            if replace.is_some() {
                upload::open(&owner, replace, w, cx)
            }
        });
        let root = self.root.read(cx);
        let theme = root.theme();
        if action == Action::Delete
            && let Some((_, c)) = &root.features.manage.read(cx).certs.question
            && (c.usage_incomplete || !c.used_by.is_empty())
        {
            let mut body = div();
            if c.usage_incomplete {
                body = body.child(t("manage-cert-incomplete"))
            }
            if !c.used_by.is_empty() {
                body = body.child(tf("manage-cert-in-use", &[("sites", Arg::Str(c.used_by.join(&t("list-separator"))))]))
            }
            let close = send.clone();
            let button = ui::button(t("ui-close"), ui::ButtonKind::Primary, ui::ControlSize::Regular)
                .on_click(move |_, _, cx| close(false, cx))
                .build(theme);
            return ui::form_dialog(t("manage-cert-delete-blocked"), None, body, button, theme, move |_, _, cx| send(false, cx))
                .width(ui::FORM_COMPACT * theme.metrics.scale)
                .life(life)
                .on_exit(exit)
                .into_any_element();
        }
        let (title, note, go) = &self.text;
        ui::confirm_dialog(title.clone(), note.clone(), go.clone(), matches!(action, Action::Delete | Action::Force))
            .life(life)
            .on_exit(exit)
            .build(theme, move |yes, _, cx| send(*yes, cx))
            .into_any_element()
    }
}
pub(super) fn shot(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    use ShotPage::*;
    let ai = shell.read(cx).store.read(cx).core().ai();
    if page == ManageCertIssueCloudDetail {
        let work = ai.reload(false);
        cx.spawn(async move |_| work.wait().await).detach()
    }
    let mut prepared = false;
    shot::section(page, shell, w, cx, move |m, attached, cx| {
        if prepared {
            return match page {
                ManageCertRenewed => m
                    .certs
                    .renewal
                    .job
                    .as_ref()
                    .is_some_and(|j| j.outcome == Some(RenewOutcome::Renewed) && j.result.is_some()),
                ManageCertIssueEarly | ManageCertIssueReplace => attached,
                _ => true,
            };
        }
        let Some(v) = &m.certs.view else { return false };
        if matches!(page, ManageCerts | ManageCertRenewed) {
            let Some(i) = v.certs.iter().position(|c| bot(c) == Some("example.com")) else {
                return false;
            };
            m.select_cert(i, cx);
            if page == ManageCertRenewed {
                renew(m, RenewMode::Force, cx)
            }
        } else {
            let Some(i) = m.certs.uploaded_index() else { return false };
            let mut view = v.clone();
            let c = &mut view.certs[i];
            let failed = page == ManageCertIssueRenewFailed;
            let now = m.now() as u64;
            c.dns = match page {
                ManageCertIssueManualDetail => Some(DnsMode::Manual),
                ManageCertIssueCloudDetail => {
                    let Some(r) = ai
                        .catalog()
                        .secrets
                        .into_iter()
                        .find(|r| r.platform == rokan_app::ai::SecretPlatform::Cloudflare)
                    else {
                        return false;
                    };
                    m.certs.cloud = Some((r.id.clone(), tf("ui-issue-cloud", &[("name", Arg::Str(r.name))])));
                    Some(DnsMode::Cloudflare {
                        secret: r.id,
                        variable: "CLOUDFLARE_API_TOKEN".into(),
                    })
                }
                _ => None,
            };
            c.names = vec!["example.com".into(), "www.example.com".into()];
            c.dns_names = Some(c.names.clone());
            c.binding = Some(CertRef::Rokan { id: "example".into() });
            c.origin = Some(CertOrigin::Issued);
            c.issuer = "Let's Encrypt E7".into();
            c.used_by = vec!["example.com".into()];
            c.days = 62;
            c.not_after = now + 62 * 86400;
            c.not_before = c.not_after - 90 * 86400;
            c.status = CertStatus::Ok;
            c.issued = Some(IssuedMeta {
                validation: if c.dns.is_none() { Validation::Http } else { Validation::Dns },
                staging_account: false,
                auto_renew: c.dns.is_none(),
                last_attempt: Some(Attempt {
                    at: if failed { now - 3600 } else { c.not_before },
                    ok: !failed,
                    reason: failed.then(|| IssueFault::Authorization {
                        detail: "Invalid response from http://example.com/.well-known/acme-challenge/token: 404".into(),
                    }),
                }),
                next_attempt: failed.then_some(now + 82800),
            });
            m.select_cert(i, cx);
            m.certs.receive(view);
            m.certs.detail = Detail::new(&m.certs, &m.model);
            match page {
                ManageCertIssueEarly => ask(m, Action::Renew, cx),
                ManageCertIssueReplace => ask(m, Action::Replace, cx),
                ManageCertIssueDeployDetail => {
                    m.certs
                        .undeployed
                        .insert("example".into(), Deployment::new(&m.model, 0, "example.com".into(), DeployFault::Config));
                }
                _ => {}
            }
        }
        prepared = true;
        cx.notify();
        false
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{bridge::draw, manage::tests::Scene, shell::tests::shutdown};
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};

    pub(in crate::manage) fn ready(cx: &mut TestAppContext, section: ManageSection) -> (Scene, &mut VisualTestContext) {
        let (s, cx) = Scene::ready(cx, 0, section);
        s.wait(cx, |m| m.certs.item().is_some() && m.model.settled());
        (s, cx)
    }

    #[gpui_kit::test]
    fn certs_filter_and_inspector(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, ManageSection::Certs);
        draw(cx);
        cx.update(|w, cx| w.click("cert-attention", cx));
        s.store.update(cx, |m, cx| {
            m.model.sample_renewal(
                RenewChunk::Started {
                    name: "example.com".into(),
                    mode: RenewMode::Normal,
                },
                None,
            );
            m.update(cx);
            let c = &m.certs;
            assert!(c.pane.attention);
            let rows = &c.view.as_ref().unwrap().certs;
            assert_eq!(
                c.pane.rows,
                rows.iter()
                    .enumerate()
                    .filter_map(|(i, r)| (r.status.attention() || bot(r) == Some("example.com")).then_some(i as u32))
                    .collect::<Vec<_>>()
            );
            assert!(c.pane.unreadable.is_empty());
        });
        draw(cx);
        assert!(cx.debug_bounds("cert-title").is_some());
        assert!(cx.debug_bounds("value-ui-cert-issuer").is_some());
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn renewal_output_reaches_the_selected_certificate(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, ManageSection::Certs);
        s.store.update(cx, |m, cx| {
            assert_eq!(m.count(ManageSection::Certs), Some(2));
            assert!(!m.certs.can_renew);
            let i = m.certs.view.as_ref().unwrap().certs.iter().position(|r| bot(r) == Some("example.com")).unwrap();
            m.select_cert(i, cx);
            renew(m, RenewMode::Force, cx)
        });
        s.wait(cx, |m| m.certs.renewal.job.as_ref().is_some_and(|j| j.outcome == Some(RenewOutcome::Renewed)));
        draw(cx);
        let first = cx.debug_bounds("cert-renew-result").unwrap();
        let reload = cx.debug_bounds("cert-reload-result").unwrap();
        assert_eq!(first.left(), reload.left());
        assert!(reload.top() >= first.bottom());
        s.store.update(cx, |m, cx| {
            assert!(m.certs.output.lines.text().contains("Congratulations"));
            assert_eq!(m.certs.item().unwrap().days, 90);
            assert!(m.certs.can_renew);
            m.set_section(ManageSection::Firewall, cx);
            assert!(m.certs.output.bytes.is_empty());
        });
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn renewal_selection_reveals_filtered_certificate(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, ManageSection::Certs);
        s.store.update(cx, |m, cx| {
            m.model.filter_certs(false, "absent.invalid".into());
            m.update(cx);
            assert!(m.certs.item().is_none());
            m.model.sample_renewal(
                RenewChunk::Started {
                    name: "example.com".into(),
                    mode: RenewMode::Normal,
                },
                None,
            );
            m.sync(m.model.state(), cx);
            assert_eq!(m.certs.item().and_then(bot), Some("example.com"));
        });
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn unreadable_upload_time_is_explicit(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, ManageSection::Certs);
        s.store.update(cx, |m, cx| {
            let i = m.certs.uploaded_index().unwrap();
            m.select_cert(i, cx)
        });
        s.wait(cx, |m| {
            m.certs
                .upload_time
                .as_ref()
                .is_some_and(|(_, time)| time.as_deref() == Some(&t("ui-cert-unreadable")))
        });
        draw(cx);
        assert!(cx.debug_bounds("value-ui-cert-upload-time").is_some());
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn cert_delete_replace_and_force_ask_first(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, ManageSection::Certs);
        for action in [Action::Delete, Action::Replace, Action::Force] {
            s.store.update(cx, |m, cx| {
                let i = if action == Action::Force {
                    m.certs.view.as_ref().unwrap().certs.iter().position(|r| bot(r) == Some("example.com")).unwrap()
                } else {
                    m.certs.uploaded_index().unwrap()
                };
                m.select_cert(i, cx);
                ask(m, action, cx)
            });
            draw(cx);
            assert!(s.shell.read_with(cx, |s, _| s.sheet.is_some()));
            cx.simulate_keystrokes("escape");
            draw(cx);
            s.wait(cx, |m| m.certs.question.is_none());
        }
        shutdown(&s.root, cx)
    }
    crate::shot::shot_tests!(certificate_shots:
        ManageSitesCertUpload,
        ManageSitesCertReplace,
        ManageCerts,
        ManageCertRenewed,
        ManageCertIssueDetail,
        ManageCertIssueCloudDetail,
        ManageCertIssueManualDetail,
        ManageCertIssueRenewFailed,
        ManageCertIssueEarly,
        ManageCertIssueReplace,
        ManageCertIssueDeployDetail,
    );
    fn certificate_shots(cx: &mut TestAppContext, page: ShotPage) {
        use ShotPage::*;
        let (s, cx) = Scene::open(cx, rokan_app::backend::mock::MockScenario::Management);
        cx.update(|w, cx| crate::shot::prepare(page, s.shell.clone(), w, cx));
        crate::shot::wait_ready(cx);
        assert!(cx.debug_bounds("cert-title").is_some(), "{page:?}");
        if matches!(page, ManageCertIssueEarly | ManageCertIssueReplace) {
            assert!(s.shell.read_with(cx, |sh, _| sh.sheet.is_some()));
        }
        if page == ManageCertIssueReplace {
            cx.update(|w, cx| w.press("enter", cx));
            s.wait(cx, |m| m.certs.upload.as_ref().is_some_and(|d| d.replacing.as_ref() == m.certs.item()));
            s.store.read_with(cx, |m, _| {
                assert_eq!(m.certs.item().unwrap().origin, Some(CertOrigin::Issued));
                assert!(!m.order.pane.visible)
            });
        }
        if page == ManageCertIssueRenewFailed {
            s.store.read_with(cx, |m, _| {
                let detail = &m.certs.detail;
                let next = tf("ui-issue-next-note", &[("time", Arg::Str(detail.next.as_ref().unwrap().to_string()))]);
                let previous = t("ui-issue-previous");
                assert_eq!(
                    detail.failed.as_ref().unwrap().1.as_str(),
                    format!("Invalid response from http://example.com/.well-known/acme-challenge/token: 404 {previous} {next}")
                );
            });
        }
        shutdown(&s.root, cx)
    }
}
