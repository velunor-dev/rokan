//! Mirrors CertIssue.swift and CertOrder. DNS catalog entries contain references only.
//! The wizard keeps the order state it last showed, job and flags alike, so it still draws the same while its exit plays
//! after closing drops the order.
use super::*;
use base::input::{EditorState, InputEvent, InputState};
use rokan_app::ai::{PlatformSecretRow, SecretPlatform};
use ui::{
    ButtonKind::{Primary, Secondary},
    Choice,
    ControlSize::Regular,
};
const CLOCK: &str = "issue-deadline";
const TOKEN: &str = "CLOUDFLARE_API_TOKEN";

struct DnsChoice {
    value: String,
    title: String,
}
impl DnsChoice {
    fn mode(&self) -> DnsMode {
        let (secret, variable) = self.value.split_once('/').unwrap();
        DnsMode::Cloudflare {
            secret: secret.into(),
            variable: variable.into(),
        }
    }
}
fn dns_choices(rows: &[PlatformSecretRow]) -> Vec<DnsChoice> {
    let mut result = vec![];
    for row in rows.iter().filter(|r| r.platform == SecretPlatform::Cloudflare) {
        let token = row.vars.iter().any(|v| v == TOKEN);
        for v in &row.vars {
            if !token || v == TOKEN {
                result.push(DnsChoice {
                    value: format!("{}/{v}", row.id),
                    title: format!("Cloudflare · {}", row.name),
                })
            }
        }
    }
    result
}
fn site_of(j: &OrderJob) -> Option<&IssueSite> {
    j.request.as_ref()?.site.as_ref()
}
fn flags(j: &OrderJob) -> OrderFlags {
    order_flags(j.state.clone(), site_of(j).is_some(), j.message.is_some(), j.deploying.clone())
}
fn target(detail: &SiteDetail) -> IssueSite {
    IssueSite {
        name: detail.settings.name.clone(),
        revision: detail.revision,
        port: 443,
        redirect: true,
        hsts: false,
        http2: true,
    }
}
#[derive(Default, Clone)]
pub struct State {
    pub(super) active: bool,
    pub(super) pane: OrderPane,
    pub(super) flags: OrderFlags,
    unsaved: Option<String>,
    progress: OrderProgress,
}
impl State {
    fn state(&self) -> Option<&IssueState> {
        self.pane.current.as_ref()?.state.as_ref()
    }
    pub(super) fn clear(&mut self) {
        *self = Self::default()
    }
    pub(super) fn sync(&mut self, model: &ManageModel, certs: Option<&CertView>, n: &ManageSnapshot) -> bool {
        if !matches!(n.section, ManageSection::Sites | ManageSection::Certs) || n.status != ManageStatus::Available {
            return false;
        }
        self.pane = model.order_state();
        self.flags = self.pane.current.as_ref().map(flags).unwrap_or_default();
        self.active = self.state().is_some() && !self.flags.finished;
        let mut issued = None;
        self.unsaved = None;
        if let Some(IssueState::Done { cert, staging: false, .. } | IssueState::Issued { cert, .. }) = self.state()
            && let Some(v) = certs
        {
            issued = v.certs.iter().find(|c| certs::id(c) == Some(cert)).cloned();
            self.unsaved = v.unsaved.iter().find(|id| *id == cert).cloned()
        }
        self.progress = self
            .pane
            .current
            .as_ref()
            .map(|j| order_progress(j, issued, self.unsaved.is_some()))
            .unwrap_or_default();
        true
    }
}
pub(super) fn open_issue_wizard(store: &Entity<Store>, cx: &mut App) {
    store.read(cx).features.manage.clone().update(cx, |m, cx| {
        if let Some(j) = m.model.order_state().current {
            m.model.show_order(j.ticket, true)
        } else {
            m.model.request_certificate()
        }
        m.update(cx)
    })
}
pub(super) fn open_site_order(store: &Entity<Store>, w: &mut Window, cx: &mut App) {
    let manage = store.read(cx).features.manage.clone();
    let left = manage.update(cx, |m, cx| {
        let left = m.model.open_site_order();
        m.update(cx);
        left
    });
    if left == SiteOrder::Shown {
        return;
    }
    site_form::edit(&manage, w, cx);
    if let SiteOrder::Bind { cert, site } = left
        && let Some(form) = manage.read(cx).sites.form.clone()
    {
        form.update(cx, |f, cx| f.bind(&site, cert, w, cx))
    }
}
#[derive(Clone, Copy)]
enum Action {
    Close,
    Background,
    Continue,
    Force,
    Abort,
    Deploy,
    Production,
    Retry,
    Edit,
    Apply,
}
impl ManageStore {
    pub(super) fn order_clock(&mut self, cx: &mut Context<Self>) {
        if self.visible && self.sample_time.is_none() && self.order.pane.visible && matches!(self.order.state(), Some(IssueState::WaitingDns { .. })) {
            self.every(CLOCK, Duration::from_secs(1), |_, cx| cx.notify(), cx)
        } else {
            self.cancel(CLOCK)
        }
    }
    fn launch(&mut self, req: IssueRequest, cx: &mut Context<Self>) {
        if let Some(job) = &self.order.pane.current {
            self.started(self.model.start_order(job.ticket, req), cx)
        }
    }
    fn order_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(j) = &self.order.pane.current else { return };
        let (ticket, model) = (j.ticket, &self.model);
        match action {
            Action::Background => model.show_order(ticket, false),
            Action::Close | Action::Edit if !self.order.flags.binding_site => model.close_order(ticket),
            Action::Force | Action::Continue | Action::Abort if !j.observing => {
                model.continue_order(ticket, matches!(action, Action::Force), matches!(action, Action::Abort));
            }
            Action::Deploy => {
                if let Some(id) = self.order.flags.undeployed.clone() {
                    model.retry_deployment(ticket, id);
                }
            }
            Action::Production | Action::Retry if !j.observing => {
                let Some(mut req) = j.request.clone() else { return };
                if matches!(action, Action::Retry) && req.site.is_none() && req.renew.is_none() {
                    model.revise_order(ticket)
                } else {
                    req.staging &= matches!(action, Action::Retry);
                    return self.launch(req, cx);
                }
            }
            _ => return,
        }
        self.update(cx)
    }
}
pub(super) fn wanted(m: &ManageStore, keys: &mut Vec<SheetKey>) {
    if m.order.pane.visible
        && let Some(j) = &m.order.pane.current
    {
        keys.push(SheetKey::Order(j.ticket))
    }
}
pub(super) fn build(key: &SheetKey, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    let SheetKey::Order(ticket) = *key else { return None };
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    Some(cx.new(|cx| Wizard::new(root, store.clone(), ticket, w, cx)).into())
}
struct Wizard {
    root: Entity<Store>,
    store: Entity<ManageStore>,
    ticket: u64,
    domains: Entity<EditorState>,
    email: Entity<InputState>,
    staging: bool,
    dns: bool,
    provider: DnsMode,
    options: Arc<[DnsChoice]>,
    selected: usize,
    check: OrderCheck,
    empty: bool,
    shown: Option<State>,
}
impl Wizard {
    fn new(root: Entity<Store>, store: Entity<ManageStore>, ticket: u64, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let order = &store.read(cx).order;
        let blank = order.state().is_none();
        let req = order.pane.current.as_ref().filter(|_| blank).and_then(|j| j.request.as_ref());
        let staging = req.is_some_and(|r| r.staging);
        let provider = req.and_then(|r| r.dns.clone());
        let names = req.map(|r| r.domains.join("\n")).unwrap_or_default();
        let address = req.and_then(|r| r.email.clone()).unwrap_or_default();
        let empty = names.is_empty();
        let domains = ui::site_text_state(t("ui-cert-domains"), names.clone(), w, cx);
        domains.update(cx, |i, cx| i.set_placeholder("example.com\nwww.example.com", w, cx));
        let email = ui::input_state(t("ui-issue-email"), "ops@example.com", false, w, cx);
        ui::fill_input(&email, address.clone(), w, cx);
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let mut form = Self {
            root,
            store,
            ticket,
            domains,
            email,
            staging,
            dns: provider.is_some(),
            provider: provider.unwrap_or(DnsMode::Manual),
            options: Arc::default(),
            selected: 0,
            check: check_order(names, address),
            empty,
            shown: None,
        };
        if blank {
            cx.subscribe(&form.domains, |f, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    f.validate(cx)
                }
            })
            .detach();
            cx.subscribe(&form.email, |f, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    f.validate(cx)
                }
            })
            .detach();
            let ai = form.root.read(cx).features.ai.clone();
            form.providers(ai.read(cx).secrets());
            cx.observe(&ai, |f, ai, cx| {
                f.providers(ai.read(cx).secrets());
                cx.notify()
            })
            .detach();
            let reload = form.root.read(cx).core().ai().reload(false);
            cx.spawn(async move |_, _| {
                let _ = reload.wait().await;
            })
            .detach()
        }
        form
    }
    fn providers(&mut self, rows: &[PlatformSecretRow]) {
        self.options = dns_choices(rows).into();
        self.selected = self.options.iter().position(|o| o.mode() == self.provider).unwrap_or(self.options.len());
        if self.selected == self.options.len() {
            self.provider = DnsMode::Manual
        }
    }
    fn validate(&mut self, cx: &mut Context<Self>) {
        let domains = ui::input_value(&self.domains, cx);
        self.empty = domains.is_empty();
        self.check = check_order(domains.to_string(), ui::input_value(&self.email, cx).to_string());
        cx.notify()
    }
    fn act(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        let m = self.store.read(cx);
        if !m.visible || !m.order.pane.visible || m.order.pane.current.as_ref().is_none_or(|j| j.ticket != self.ticket) {
            return;
        }
        if matches!(action, Action::Apply) {
            if self.check.problem.is_some() || m.order.state().is_some() {
                return;
            }
            let req = order_request(
                ui::input_value(&self.domains, cx).to_string(),
                ui::input_value(&self.email, cx).to_string(),
                self.staging,
                self.dns,
                self.provider.clone(),
                None,
                None,
            );
            self.store.update(cx, |m, cx| m.launch(req, cx))
        } else {
            self.store.update(cx, |m, cx| m.order_action(action, cx));
            if matches!(action, Action::Edit) {
                site_form::edit(&self.store, w, cx)
            }
        }
    }
}
pub(super) fn cloud_sample(rows: &[PlatformSecretRow]) -> Option<DnsMode> {
    dns_choices(rows).first().map(DnsChoice::mode)
}
pub(super) fn sample(page: ShotPage, m: &mut ManageStore, provider: DnsMode, cx: &mut Context<ManageStore>) {
    use ShotPage::*;
    let cloud = matches!(page, ManageCertIssueCloudflare | ManageCertIssueCloudProgress);
    let dns = cloud
        || matches!(
            page,
            ManageCertIssueManual | ManageCertIssueWaiting | ManageCertIssuePending | ManageCertIssueManualDone | ManageCertIssueTimeout
        );
    let staging = matches!(page, ManageCertIssueManual | ManageCertIssueStaging);
    let resume = page == ManageCertIssueSiteResume;
    let site = if matches!(page, ManageCertIssueSiteConflict | ManageCertIssueSiteResume) {
        if resume {
            m.sites.preview_http()
        }
        Some(target(m.sites.pane.detail.as_ref().unwrap()))
    } else if m.section() == ManageSection::Sites {
        Some(IssueSite {
            name: "example.com".into(),
            revision: 1,
            port: 443,
            redirect: true,
            hsts: false,
            http2: true,
        })
    } else {
        None
    };
    let req = order_request(
        if resume {
            m.sites.pane.detail.as_ref().unwrap().settings.domains.join("\n")
        } else if dns {
            "example.com\n*.example.com".into()
        } else {
            "example.com\nwww.example.com".into()
        },
        "ops@example.com".into(),
        staging,
        dns,
        if cloud { provider } else { DnsMode::Manual },
        None,
        site,
    );
    let now = m.now() as u64;
    let waiting = || IssueState::WaitingDns {
        records: ["gfj9XqR16kE7Kd2sUa0", "Lq3vR8c18LhmP0wXc7"]
            .map(|s| DnsRecord {
                name: "_acme-challenge.example.com".into(),
                value: s.into(),
            })
            .into(),
        deadline: now + 522,
    };
    let state = match page {
        ManageCertIssue | ManageCertIssueCloudflare | ManageCertIssueManual => {
            let failed = IssueState::Failed { reason: IssueFault::Aborted };
            m.model.sample_order(failed, false, Some(req));
            m.model.revise_order(m.model.order_state().current.unwrap().ticket);
            return m.update(cx);
        }
        ManageCertIssueProgress | ManageCertIssueSiteProgress => IssueState::Running { step: IssueStep::Validate },
        ManageCertIssueCloudProgress | ManageCertIssueWaiting | ManageCertIssuePending => waiting(),
        ManageCertIssueDone | ManageCertIssueManualDone | ManageCertIssueSiteDone | ManageCertIssueSiteConflict | ManageCertIssueStaging => IssueState::Done {
            cert: if staging { String::new() } else { "example".into() },
            staging,
            bound: req.site.as_ref().map(|_| {
                if page == ManageCertIssueSiteConflict {
                    BindOutcome::Conflict
                } else {
                    BindOutcome::Bound
                }
            }),
        },
        ManageCertIssueUndeployed => IssueState::Issued {
            cert: "example".into(),
            deploy: DeployFault::Config,
        },
        _ => IssueState::Failed {
            reason: match page {
                ManageCertIssueRedirect | ManageCertIssueMissing | ManageCertIssueSiteFailed => IssueFault::Probe {
                    domain: "www.example.com".into(),
                    status: Some(if page == ManageCertIssueRedirect { 301 } else { 404 }),
                    body: String::new(),
                },
                ManageCertIssueAuthorization => IssueFault::Authorization {
                    detail: "Invalid response from http://example.com/.well-known/acme-challenge/token: 404".into(),
                },
                ManageCertIssueLimit => IssueFault::RateLimited { next: now + 86400 },
                ManageCertIssueTimeout => IssueFault::DnsTimeout,
                ManageCertIssueSiteResume => IssueFault::CaUnreachable,
                _ => unreachable!(),
            },
        },
    };
    if matches!(page, ManageCertIssueManualDone | ManageCertIssueTimeout) {
        m.model.sample_order(waiting(), false, Some(req));
        m.model.sample_order(state, false, None)
    } else {
        m.model.sample_order(state, page == ManageCertIssuePending, Some(req))
    }
    if resume {
        m.model.close_order(m.model.order_state().current.unwrap().ticket)
    }
    m.sync(m.model.state(), cx);
    if matches!(page, ManageCertIssueDone | ManageCertIssueManualDone | ManageCertIssueSiteDone) {
        let mut cert = m.certs.view.as_ref().unwrap().certs[0].clone();
        (cert.issuer, cert.days, cert.status) = ("Let's Encrypt E7".into(), 90, CertStatus::Ok);
        m.order.progress = order_progress(m.order.pane.current.as_ref().unwrap(), Some(cert), false)
    }
}
pub(super) fn shot(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    use ShotPage::*;
    if matches!(
        page,
        ManageCertIssueDetail
            | ManageCertIssueCloudDetail
            | ManageCertIssueManualDetail
            | ManageCertIssueRenewFailed
            | ManageCertIssueEarly
            | ManageCertIssueReplace
            | ManageCertIssueDeployDetail
    ) {
        return certs::shot(page, shell, w, cx);
    }
    sites::shot(page, shell, w, cx)
}

fn hint(msg: String, theme: &Theme) -> Div {
    div().text_color(theme.color(TextTertiary)).text_size(px(theme.metrics.caption)).child(msg)
}
fn records(records: &[DnsRecord], theme: &Theme) -> Div {
    let m = &theme.metrics;
    let row = || div().flex().items_start().gap(px(m.spacing[1])).p(px(m.spacing[2]));
    let mut table = div()
        .debug_selector(|| "issue-records".into())
        .flex()
        .flex_col()
        .rounded(px(m.radius))
        .border(px(m.separator))
        .border_color(theme.color(Hairline))
        .child(
            row()
                .debug_selector(|| "issue-record-header".into())
                .child(hint(t("ui-site-type"), theme).w(px(m.h56)).flex_none())
                .child(hint(t("ui-issue-name-value"), theme)),
        );
    for (i, record) in records.iter().enumerate() {
        let index = (i + 1).to_string();
        let mut fields = div().flex_1().min_w_0().flex().flex_col().gap(px(m.spacing[1]));
        for (kind, text, label) in [
            ("name", &record.name, tf("ui-issue-copy-name", &[("index", Arg::Str(index.clone()))])),
            (
                "value",
                &record.value,
                tf("ui-issue-copy", &[("name", Arg::Str(record.name.clone())), ("index", Arg::Str(index))]),
            ),
        ] {
            let text = text.clone();
            fields = fields.child(
                div()
                    .id((kind, i))
                    .flex()
                    .items_start()
                    .gap(px(m.spacing[1]))
                    .child(div().flex_1().min_w_0().child(base::SelectableText::new("txt", text.clone())))
                    .child(
                        ui::icon_button(label, Glyph::Copy, ui::IconButtonSize::Inline)
                            .id("issue-copy")
                            .look(ui::IconLook::Bare)
                            .on_click(move |_, _, cx| ui::clipboard::copy(text.clone(), cx))
                            .build(theme),
                    ),
            );
        }
        table = table.child(
            row()
                .debug_selector(move || format!("issue-record-{i}"))
                .border_t(px(m.separator))
                .border_color(theme.color(Hairline))
                .font_family(theme.terminal_family.clone())
                .child(div().w(px(m.h56)).flex_none().child("TXT"))
                .child(fields),
        );
    }
    table
}

impl Wizard {
    fn form(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let dns = self.dns || self.check.wildcard;
        let note = if !dns {
            "ui-issue-file-note"
        } else if self.provider == DnsMode::Manual {
            "ui-issue-manual-note"
        } else {
            "ui-issue-cloud-note"
        };
        let group = || div().flex().flex_col().gap(px(m.spacing[1]));
        let invalid = !self.empty && self.check.invalid;
        let domains = group()
            .child(hint(t("ui-cert-domains"), theme))
            .child(ui::site_text(&self.domains, m.h24 * 2., invalid, ui::ControlSize::Regular, theme, cx).debug_selector(|| "issue-domains".into()))
            .child(hint(t("ui-issue-domains"), theme));
        let method = group()
            .child(hint(t("ui-issue-validation"), theme))
            .child(
                ui::seg_control(
                    "issue-validation",
                    vec![
                        Choice::new(t("ui-issue-http")).disabled(self.check.wildcard).help(t("ui-tip-issue-http")),
                        Choice::new(t("ui-issue-dns")).help(t("ui-tip-issue-dns")),
                    ],
                    dns as usize,
                    Regular,
                    theme,
                    cx.listener(|f, i: &usize, _, cx| {
                        f.dns = *i == 1;
                        cx.notify()
                    }),
                )
                .self_start(),
            )
            .child(hint(t(note), theme));
        let mut body = div().flex().flex_col().gap(px(m.spacing[3])).child(domains).child(method);
        if dns {
            let label = t("ui-issue-platform");
            let selected = self.selected;
            let options = self.options.clone();
            let title = options.get(selected).map_or_else(|| t("ui-issue-manual"), |o| o.title.clone());
            let trigger = ui::dropdown_trigger(label.clone().into(), Some(&Choice::new(title)), false, theme).w_full();
            let owner = cx.entity();
            body = body.child(group().child(hint(label, theme)).child(ui::tooltip(
                "issue-platform-tip",
                t("ui-tip-issue-platform"),
                ui::deferred_menu("issue-platform", trigger, selected, self.root.clone(), cx, move || {
                    (0..=options.len())
                        .map(|i| {
                            let option = options.get(i);
                            let title = option.map_or_else(|| t("ui-issue-manual"), |o| o.title.clone());
                            let provider = option.map_or(DnsMode::Manual, DnsChoice::mode);
                            let owner = owner.clone();
                            let mut item = ui::MenuItem::choice(title, selected == i, move |_, cx| {
                                owner.update(cx, |f, cx| {
                                    f.provider = provider.clone();
                                    f.selected = i;
                                    cx.notify()
                                })
                            });
                            if let Some(o) = option {
                                item.shortcut = Some(o.value.split_once('/').unwrap().1.to_owned())
                            }
                            item
                        })
                        .collect()
                }),
                theme,
            )))
        }
        let owner = cx.entity();
        body = body
            .child(
                group()
                    .child(ui::text_input(&self.email, theme).mono(true).label(t("ui-issue-email")).build())
                    .child(hint(t("ui-issue-email-note"), theme)),
            )
            .child(div().flex().child(ui::tooltip(
                "issue-staging-tip",
                t("ui-tip-issue-staging"),
                ui::labeled_checkbox(t("ui-issue-staging"), self.staging, false, ui::ButtonState::Normal, theme).on_change(move |_, _, _, cx| {
                    owner.update(cx, |f, cx| {
                        f.staging = !f.staging;
                        cx.notify()
                    })
                }),
                theme,
            )));
        if !self.empty
            && let Some(problem) = &self.check.problem
        {
            body = body.child(ui::alert_text("issue-problem", problem.clone(), theme).text_size(px(m.body)))
        }
        body
    }
    fn progress(&self, m: &ManageStore, order: &State, j: &OrderJob, theme: &Theme) -> Div {
        let mut body = div().flex().flex_col().gap(px(theme.metrics.spacing[3]));
        let view = &order.progress;
        if !view.steps.is_empty() {
            body = body.child(ui::step_list(&view.steps, m.now() as u64, theme))
        }
        if let Some(failure) = &view.failure {
            let mut banner = ui::panel_banner(failure.title.clone(), theme).warning();
            if let Some(detail) = &failure.detail {
                banner = banner.detail(detail.clone())
            }
            body = body.child(banner)
        }
        if let Some(id) = order.unsaved.clone() {
            let store = self.store.clone();
            let mut banner = ui::panel_banner(t("ui-issue-unsaved"), theme).warning();
            if !m.refused(ManageAction::Dns { cert: id.clone() }) {
                banner = banner.button("issue-save", t("ui-issue-save-retry"), move |_, _, cx| {
                    store.update(cx, |m, cx| m.started(m.model.retry_dns(id.clone()), cx))
                })
            }
            body = body.child(banner)
        }
        if j.pending {
            body = body.child(ui::panel_banner(t("ui-issue-pending"), theme).warning())
        }
        if let Some(title) = &view.records_title {
            body = body.child(title.clone()).child(records(&j.records, theme))
        }
        if let Some(message) = &j.message {
            body = body.child(ui::panel_banner(message.clone(), theme).warning())
        }
        body
    }
}
impl Render for Wizard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use Action::*;
        let m = self.store.read(cx);
        if m.order.pane.current.as_ref().is_some_and(|j| j.ticket == self.ticket) {
            self.shown = Some(m.order.clone())
        }
        let Some((order, j)) = self.shown.as_ref().and_then(|o| Some((o, o.pane.current.as_ref()?))) else {
            return div().into_any_element();
        };
        let theme = self.root.read(cx).theme();
        let met = &theme.metrics;
        let req = j.request.as_ref();
        let site = site_of(j);
        let mut title = t(if site.is_some() {
            "manage-site-create"
        } else if req.is_some_and(|r| r.renew.is_some()) {
            "manage-issue-renew"
        } else {
            "manage-issue-start"
        });
        if let Some(name) = req.and_then(|r| r.domains.first()) {
            title += " · ";
            title += name
        }
        let body = if j.state.is_some() {
            self.progress(m, order, j, theme)
        } else {
            self.form(theme, cx)
        };
        let mut actions = ui::actions_row(theme);
        let button = |id: &'static str, label: &str, kind, action: Action| {
            ui::button(t(label), kind, Regular)
                .id(id)
                .disabled(match action {
                    Apply => self.check.problem.is_some() || m.refused(ManageAction::Issue { staging: self.staging }),
                    Deploy | Production => m.refused(ManageAction::Issue { staging: false }),
                    Retry => req.is_some_and(|r| (r.site.is_some() || r.renew.is_some()) && m.refused(ManageAction::Issue { staging: r.staging })),
                    Continue => j.checking,
                    _ => false,
                })
                .on_click(cx.listener(move |f, _, w, cx| f.act(action, w, cx)))
                .build(theme)
        };
        let close = || button("issue-close", "ui-close", Secondary, Close);
        let background = || button("issue-background", "ui-container-background", Secondary, Background);
        let flags = &order.flags;
        let mut default = None;
        if j.state.is_none() {
            let terms = t("ui-issue-terms");
            let link = ui::control("issue-terms", terms.clone(), theme)
                .h(px(met.h24))
                .text_size(px(met.caption))
                .text_color(theme.link)
                .child(terms)
                .on_click(|_, _, cx| cx.open_url("https://letsencrypt.org/repository/"));
            actions = actions
                .child(link)
                .child(div().flex_1())
                .child(button("issue-cancel", "ui-cancel", Secondary, Close))
                .child(button("issue-apply", "ui-issue-apply", Primary, Apply));
            default = Some(Apply);
        } else if flags.conflict {
            if site.is_some_and(|s| m.sites.pane.detail.as_ref().is_some_and(|d| d.settings.name == s.name)) {
                actions = actions.child(button("issue-edit", "ui-issue-site-edit", Secondary, Edit))
            }
            actions = actions.child(button("issue-close", "ui-close", Primary, Close));
            default = Some(Close)
        } else if flags.finished {
            if flags.undeployed.is_some() {
                actions = actions.child(close()).child(button("issue-deploy", &flags.retry_key, Primary, Deploy));
                default = Some(Deploy)
            } else if let Some(IssueState::Done { staging, .. }) = j.state {
                if staging && !j.observing {
                    actions = actions
                        .child(close())
                        .child(button("issue-production", "ui-issue-production", Primary, Production));
                    default = Some(Production)
                } else {
                    actions = actions.child(button("issue-done", "ui-done", Primary, Close));
                    default = Some(Close)
                }
            } else {
                if site.is_some() {
                    actions = actions.child(hint(t("ui-issue-site-failed"), theme).flex_1())
                }
                actions = actions.child(close());
                if !j.observing {
                    actions = actions.child(button("issue-retry", "ui-issue-retry", Primary, Retry));
                    default = Some(Retry)
                }
            }
        } else if matches!(j.state, Some(IssueState::WaitingDns { .. })) && !j.observing {
            actions = actions.child(button("issue-abort", "ui-issue-cancel", Secondary, Abort)).child(div().flex_1());
            if j.pending {
                actions = actions.child(button("issue-force", "ui-issue-force", Secondary, Force))
            }
            let manual = req.is_some_and(|r| r.dns == Some(DnsMode::Manual));
            if !manual {
                actions = actions.child(background())
            }
            if manual || j.pending || j.checking {
                actions = actions.child(button(
                    "issue-continue",
                    if j.pending { "ui-issue-wait" } else { "ui-issue-continue" },
                    Primary,
                    Continue,
                ));
                if !j.checking {
                    default = Some(Continue)
                }
            }
        } else if matches!(j.state, Some(IssueState::Idle)) {
            actions = actions.child(close())
        } else {
            actions = actions.child(background())
        }
        let width = if j.pending { ui::FORM_SMALL } else { ui::FORM_COMPACT } * met.scale;
        ui::form_dialog(
            title,
            None,
            ui::scroll("issue-content", div().max_h(px(met.h32 * 16.)).child(body), ui::ScrollAxis::Vertical),
            actions,
            theme,
            cx.listener(move |f, yes: &bool, w, cx| {
                if !yes {
                    f.act(Close, w, cx)
                } else if let Some(action) = default {
                    f.act(action, w, cx)
                }
            }),
        )
        .width(width)
        .into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::super::tests::Scene;
    use super::*;
    use crate::{bridge::lock_hidden, shell::tests::shutdown};
    use futures::executor::block_on;
    use gpui_kit::Focusable as _;
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
    fn begin(s: &Scene, cx: &mut VisualTestContext) {
        cx.update(|_, cx| open_issue_wizard(&s.root, cx));
        s.wait(cx, |m| m.order.pane.visible)
    }
    fn manual(s: &Scene, cx: &mut VisualTestContext) {
        cx.update(|w, cx| w.click("cert-issue", cx));
        s.wait(cx, |m| m.order.pane.visible);
        crate::bridge::wait_until(cx, |cx| s.shell.read_with(cx, |sh, _| sh.sheet.is_some()));
        let wizard = s.shell.read_with(cx, |sh, _| sh.sheet.clone().unwrap().downcast::<Wizard>().ok().unwrap());
        wizard.update_in(cx, |f, w, cx| {
            ui::fill_input(&f.domains, "example.test\n*.example.test", w, cx);
            ui::fill_input(&f.email, "ops@example.test", w, cx);
            f.staging = true;
            f.validate(cx);
            assert!(f.check.wildcard && f.check.problem.is_none());
            f.act(Action::Apply, w, cx)
        });
        s.wait(cx, |m| m.order.pane.current.as_ref().is_some_and(|j| j.records.len() == 2))
    }
    #[gpui_kit::test]
    fn site_menu_opens_wizard_with_selected_domains(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        s.store.update(cx, |m, cx| m.select_site(1, cx));
        s.wait(cx, |m| m.sites.pane.detail.is_some() && m.model.settled());
        crate::bridge::draw(cx);
        cx.update(|w, cx| w.click("site-more", cx));
        for key in ["down", "down", "enter"] {
            crate::bridge::draw(cx);
            cx.update(|w, cx| w.press(key, cx));
        }
        s.wait(cx, |m| m.order.pane.visible);
        crate::shot::finish_frames(cx);
        assert!(cx.debug_bounds("issue-domains").is_some());
        s.store.read_with(cx, |m, _| {
            let request = m.order.pane.current.as_ref().unwrap().request.as_ref();
            assert_eq!(request.unwrap().domains, m.sites.pane.detail.as_ref().unwrap().settings.domains)
        });
        let wizard = s.shell.read_with(cx, |sh, _| sh.sheet.clone().unwrap().downcast::<Wizard>().ok().unwrap());
        let domains = wizard.read_with(cx, |f, _| f.domains.clone());
        super::super::tests::assert_tab_leaves(&domains, cx);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn enter_on_the_terms_opens_them_and_orders_nothing(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Certs);
        cx.update(|w, cx| w.click("cert-issue", cx));
        s.wait(cx, |m| m.order.pane.visible);
        crate::bridge::wait_until(cx, |cx| s.shell.read_with(cx, |sh, _| sh.sheet.is_some()));
        let wizard = s.shell.read_with(cx, |sh, _| sh.sheet.clone().unwrap().downcast::<Wizard>().ok().unwrap());
        wizard.update_in(cx, |f, w, cx| {
            ui::fill_input(&f.domains, "example.test", w, cx);
            ui::fill_input(&f.email, "ops@example.test", w, cx);
            f.validate(cx);
            assert!(f.check.problem.is_none())
        });
        crate::shot::tab_to("issue-terms", cx);
        crate::shot::press("enter", cx);
        assert_eq!(cx.opened_url().as_deref(), Some("https://letsencrypt.org/repository/"));
        s.store.read_with(cx, |m, _| {
            assert!(m.order.pane.visible && m.order.pane.current.as_ref().is_none_or(|j| j.state.is_none()))
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn issue_form_and_manual_dns(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Certs);
        assert!(check_order("invalid name".into(), "".into()).problem.is_some());
        manual(&s, cx);
        crate::shot::finish_frames(cx);
        let table = cx.debug_bounds("issue-records").unwrap();
        let header = cx.debug_bounds("issue-record-header").unwrap();
        let first = cx.debug_bounds("issue-record-0").unwrap();
        let second = cx.debug_bounds("issue-record-1").unwrap();
        assert!(table.contains(&header.center()) && table.contains(&second.center()));
        assert_eq!(first.top(), header.bottom());
        assert_eq!(second.top(), first.bottom());
        assert!(first.size.height >= px(80.));
        s.store.update(cx, |m, cx| {
            let j = m.order.pane.current.as_ref().unwrap();
            assert_eq!(j.records[0].name, j.records[1].name);
            m.model.sample_order(j.state.clone().unwrap(), true, None);
            m.sync(m.model.state(), cx);
            assert!(m.order.pane.current.as_ref().unwrap().pending);
            m.order_action(Action::Force, cx);
        });
        s.wait(cx, |m| matches!(m.order.state(), Some(IssueState::Done { staging: true, .. })));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn closing_a_finished_order_keeps_its_actions_while_the_exit_plays(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Certs);
        manual(&s, cx);
        s.store.update(cx, |m, cx| {
            m.model.sample_order(m.order.state().unwrap().clone(), true, None);
            m.sync(m.model.state(), cx);
            m.order_action(Action::Force, cx);
        });
        s.wait(cx, |m| matches!(m.order.state(), Some(IssueState::Done { staging: true, .. })));
        cx.update(|w, _| w.activate_window());
        crate::shot::finish_frames(cx);
        let actions = |cx: &mut VisualTestContext| cx.update(|w, _| ["issue-production", "issue-background"].map(|id| w.try_find(id).is_some()));
        assert_eq!(actions(cx), [true, false]);
        cx.update(|w, cx| w.click("issue-close", cx));
        crate::bridge::draw(cx);
        assert!(s.store.read_with(cx, |m, _| m.order.pane.current.is_none()));
        assert_eq!(actions(cx), [true, false]);
        crate::shot::finish_frames(cx);
        assert!(s.shell.read_with(cx, |sh, _| sh.sheet.is_none()));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn closing_manual_dns_aborts_only_the_owned_request(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Certs);
        manual(&s, cx);
        s.store.update(cx, |m, cx| m.order_action(Action::Close, cx));
        s.wait(cx, |m| matches!(m.order.state(), Some(IssueState::Failed { reason: IssueFault::Aborted })));
        assert!(!s.core.manage().order_state().visible);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn order_backgrounds_and_resumes(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Certs);
        manual(&s, cx);
        let ticket = s.core.manage().order_state().current.unwrap().ticket;
        s.store.update(cx, |m, cx| {
            assert!(m.timers.contains_key(CLOCK));
            m.set_visible(true, false, cx);
            assert!(!m.timers.contains_key(CLOCK));
            m.set_visible(true, true, cx);
            m.order_action(Action::Background, cx);
            assert!(!m.timers.contains_key(CLOCK));
        });
        s.wait(cx, |m| m.model.settled() && !m.order.pane.visible);
        begin(&s, cx);
        assert_eq!(s.core.manage().order_state().current.unwrap().ticket, ticket);
        shutdown(&s.root, cx)
    }
    #[test]
    fn dns_choices_reference_secrets_by_id() {
        let mut row = PlatformSecretRow {
            id: "abc".into(),
            name: "ops".into(),
            vars: vec!["OTHER".into(), TOKEN.into()],
            platform: SecretPlatform::Cloudflare,
            note: String::new(),
            last_used_at: None,
            key_count: 2,
        };
        for (vars, n) in [(vec!["OTHER", TOKEN], 1), (vec!["ONE", "TWO"], 2)] {
            row.vars = vars.into_iter().map(String::from).collect();
            let names = dns_choices(std::slice::from_ref(&row));
            assert_eq!(names.len(), n);
            assert_eq!(names[0].title, "Cloudflare · ops");
            assert_eq!(names[0].value, if n == 1 { "abc/CLOUDFLARE_API_TOKEN" } else { "abc/ONE" });
        }
        row.platform = SecretPlatform::Other;
        assert!(dns_choices(&[row]).is_empty());
    }
    #[gpui_kit::test]
    fn cloud_renewal_reuses_the_selected_account_only_after_confirmation(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Certs);
        begin(&s, cx);
        crate::bridge::wait_until(cx, |cx| s.root.read_with(cx, |r, cx| !r.features.ai.read(cx).secrets().is_empty()));
        let provider = s.root.read_with(cx, |r, cx| dns_choices(r.features.ai.read(cx).secrets())[0].mode());
        s.store.update(cx, |m, cx| {
            m.launch(
                order_request("*.Example.test.".into(), String::new(), false, false, provider.clone(), None, None),
                cx,
            )
        });
        s.wait(cx, |m| m.certs.view.as_ref().unwrap().certs.iter().any(|c| c.dns.as_ref() == Some(&provider)));
        let model = s.core.manage();
        let cert = model
            .certs_pane(0)
            .list
            .unwrap()
            .certs
            .into_iter()
            .find(|c| c.dns.as_ref() == Some(&provider))
            .unwrap();
        s.store.update(cx, |m, cx| m.order_action(Action::Close, cx));
        block_on(model.request_renewal(cert.clone(), false).wait());
        assert!(model.order_state().current.is_none());
        block_on(model.request_renewal(cert, true).wait());
        let req = model.order_state().current.unwrap().request.unwrap();
        assert_eq!(req.domains, ["*.example.test"]);
        assert_eq!(req.dns, Some(provider));
        assert!(req.renew.is_some());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn issuing_after_http_respects_closing_the_order(cx: &mut TestAppContext) {
        for name in ["new.example.test", "keep.example.test"] {
            let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
            let form = site_form::tests::draft(&s, name, cx);
            let keep = name.starts_with("keep");
            form.update_in(cx, |f, w, cx| f.configure_request(w, cx));
            if !keep {
                site_form::tests::reject_save(
                    &s,
                    &form,
                    ManageFailure::Diagnostic {
                        message: t("manage-site-rejected"),
                        detail: "nginx: test:7".into(),
                        kind: DiagnosticKind::Rejected,
                    },
                    cx,
                );
                assert!(s.store.read_with(cx, |m, _| m.sites.form.is_none()));
                s.wait(cx, |m| {
                    m.sites.form.as_ref() == Some(&form) && m.order.pane.current.is_none() && m.model.settled()
                });
            }
            form.update_in(cx, |f, w, cx| f.save(w, cx));
            s.store
                .update(cx, |m, cx| m.order_action(if keep { Action::Close } else { Action::Background }, cx));
            s.wait(cx, |m| m.order.flags.finished);
            s.store.read_with(cx, |m, _| {
                assert!(!m.order.pane.visible);
                assert_eq!(m.order.flags.kept, keep);
                assert_eq!(m.order.pane.sites.contains_key(name), keep);
            });
            s.wait(cx, |m| {
                m.model.settled()
                    && m.sites
                        .pane
                        .detail
                        .as_ref()
                        .is_some_and(|d| d.settings.name == name && d.settings.https.is_none() == keep)
            });
            let detail = s.core.manage().sites_pane(0).detail.unwrap();
            if keep {
                let Some(IssueState::Done { cert, .. }) = s.core.manage().order_state().current.unwrap().state else {
                    panic!()
                };
                cx.update(|w, cx| open_site_order(&s.root, w, cx));
                let draft = s.store.read_with(cx, |m, _| m.sites.form.clone().unwrap());
                draft.read_with(cx, |f, _| f.check_binding(cert));
            } else {
                let tls = detail.settings.https.unwrap();
                assert!(tls.hsts && tls.port == 8443);
                begin(&s, cx);
                s.store.update(cx, |m, cx| {
                    m.model.sample_order(
                        IssueState::Done {
                            cert: "saved".into(),
                            staging: false,
                            bound: Some(BindOutcome::Conflict),
                        },
                        false,
                        None,
                    );
                    m.sync(m.model.state(), cx);
                    assert!(m.order.flags.conflict && m.order.pane.sites.contains_key(name))
                })
            }
            shutdown(&s.root, cx)
        }
    }
    #[gpui_kit::test]
    fn resume_http_only_site_after_closing_and_failure(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let form = site_form::tests::draft(&s, "resume.example.test", cx);
        form.update_in(cx, |f, w, cx| f.save(w, cx));
        s.wait(cx, |m| {
            m.sites.pane.detail.as_ref().is_some_and(|d| d.settings.name == "resume.example.test") && m.model.settled()
        });
        let d = s.core.manage().sites_pane(0).detail.unwrap();
        let site = target(&d);
        let req = order_request(site.name.clone(), String::new(), false, false, DnsMode::Manual, None, Some(site.clone()));
        s.store.update(cx, |m, cx| {
            m.model.sample_order(IssueState::Running { step: IssueStep::Probe }, false, Some(req.clone()));
            m.sync(m.model.state(), cx);
            m.order_action(Action::Close, cx);
            assert!(m.order.pane.sites.contains_key(&site.name))
        });
        let ticket = s.core.manage().order_state().current.unwrap().ticket;
        cx.update(|w, cx| open_site_order(&s.root, w, cx));
        assert_eq!(s.core.manage().order_state().current.unwrap().ticket, ticket);
        s.store.update(cx, |m, cx| {
            m.model.sample_order(
                IssueState::Failed {
                    reason: IssueFault::CaUnreachable,
                },
                false,
                None,
            );
            m.sync(m.model.state(), cx);
            m.order_action(Action::Close, cx)
        });
        cx.update(|w, cx| open_site_order(&s.root, w, cx));
        s.wait(cx, |m| {
            matches!(
                m.order.state(),
                Some(IssueState::Done {
                    bound: Some(BindOutcome::Bound),
                    ..
                })
            )
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn form_and_order_close_on_lock(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        site_form::tests::draft(&s, "shop", cx);
        begin(&s, cx);
        block_on(s.core.set_password(None, "temporary-password".into())).unwrap();
        lock_hidden(&s.root, cx);
        s.wait(cx, |m| m.sites.form.is_none() && m.order.pane.current.is_none());
        assert!(s.shell.read_with(cx, |sh, _| sh.sheet.is_none() && sh.underlays.is_empty()));
        shutdown(&s.root, cx)
    }

    crate::shot::shot_tests!(issue_shots:
        ManageCertIssue,
        ManageCertIssueCloudflare,
        ManageCertIssueManual,
        ManageCertIssueProgress,
        ManageCertIssueWaiting,
        ManageCertIssuePending,
        ManageCertIssueCloudProgress,
        ManageCertIssueDone,
        ManageCertIssueManualDone,
        ManageCertIssueStaging,
        ManageCertIssueUndeployed,
        ManageCertIssueRedirect,
        ManageCertIssueMissing,
        ManageCertIssueAuthorization,
        ManageCertIssueLimit,
        ManageCertIssueTimeout,
        ManageCertIssueSiteProgress,
        ManageCertIssueSiteDone,
        ManageCertIssueSiteFailed,
        ManageCertIssueSiteConflict,
        ManageCertIssueSiteResume,
    );
    fn issue_shots(cx: &mut TestAppContext, page: ShotPage) {
        use ShotPage::*;
        let (s, cx) = Scene::open(cx, rokan_app::backend::mock::MockScenario::Management);
        cx.update(|w, cx| crate::shot::prepare(page, s.shell.clone(), w, cx));
        crate::shot::wait_ready(cx);
        if page == ManageCertIssue {
            cx.update(|w, cx| {
                let wizard = s.shell.read(cx).sheet.clone().unwrap().downcast::<Wizard>().ok().unwrap();
                assert!(wizard.read(cx).domains.focus_handle(cx).is_focused(w));
            });
            assert_eq!(cx.debug_bounds("issue-domains").unwrap().size.height, px(64.));
        }
        if matches!(
            page,
            ManageCertIssueWaiting | ManageCertIssuePending | ManageCertIssueManualDone | ManageCertIssueTimeout
        ) {
            assert!(cx.debug_bounds("issue-records").is_some(), "{page:?}");
        }
        s.store.read_with(cx, |m, _| {
            assert!(!m.timers.contains_key(CLOCK));
            if page == ManageCertIssueSiteResume {
                assert!(m.sites.pane.log.is_some());
                assert!(!m.order.pane.sites.is_empty());
                let detail = m.sites.pane.detail.as_ref().unwrap();
                let row = m.sites.row().unwrap();
                assert_eq!(row.name.as_ref(), Some(&detail.settings.name));
                assert!(row.tls.is_none() && detail.settings.https.is_none())
            } else {
                assert!(m.order.pane.visible)
            }
        });
        shutdown(&s.root, cx)
    }
}
