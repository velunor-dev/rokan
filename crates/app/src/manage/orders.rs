//! Keep UI orders by host. Only the owned, line-bound request can be
//! continued or aborted. Inventory and site retries reference the same ticket.
//! After a disconnect, the saved ID is only a lookup key. A miss releases
//! the site for retry before any frames from the latest task are consumed.
//! Until an order has its ID, or when its start failed, the server only reports other ones, so that changes nothing here.
//! A message ends an order, except while it waits for DNS: there it is a request that failed and can be repeated.
//! Opening the order of a site decides what is left to do from the revision just read,
//! and starting it checks that revision again.
use super::*;
use crate::i18n::{Arg, t, tf};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn order_request(
    domains: String,
    email: String,
    staging: bool,
    dns: bool,
    provider: DnsMode,
    renew: Option<String>,
    site: Option<IssueSite>,
) -> IssueRequest {
    let c = check_order(domains, email.clone());
    IssueRequest {
        domains: c.names,
        email: (!email.trim().is_empty()).then(|| email.trim().into()),
        staging,
        dns: (dns || c.wildcard).then_some(provider),
        renew,
        site,
    }
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn early_renewal(before: u64, after: u64, now: u64) -> bool {
    after > now && after > before && after - now >= (after - before).div_ceil(3)
}

#[derive(Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OrderJob {
    pub ticket: u64,
    pub request: Option<IssueRequest>,
    pub state: Option<IssueState>,
    pub records: Vec<DnsRecord>,
    pub pending: bool,
    pub checking: bool,
    pub observing: bool,
    pub message: Option<String>,
    pub deploying: Option<String>,
}
#[derive(Clone, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OrderFlags {
    pub finished: bool,
    pub kept: bool,
    pub conflict: bool,
    pub binding_site: bool,
    pub undeployed: Option<String>,
    pub retry_key: String,
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn order_flags(state: Option<IssueState>, site: bool, failed: bool, deploying: Option<String>) -> OrderFlags {
    let finished = match state {
        Some(IssueState::WaitingDns { .. }) => false,
        Some(IssueState::Done { .. } | IssueState::Failed { .. } | IssueState::Issued { .. }) => true,
        _ => failed,
    };
    OrderFlags {
        finished,
        kept: site
            && matches!(
                state,
                Some(IssueState::Done {
                    staging: false,
                    bound: None,
                    ..
                })
            ),
        conflict: matches!(
            state,
            Some(IssueState::Done {
                bound: Some(BindOutcome::Conflict),
                ..
            })
        ),
        binding_site: site && !finished && matches!(state, Some(IssueState::Running { step: IssueStep::Deploy })),
        retry_key: if matches!(
            state,
            Some(IssueState::Issued {
                deploy: DeployFault::Download,
                ..
            })
        ) {
            "ui-issue-fetch"
        } else {
            "ui-issue-deploy-retry"
        }
        .into(),
        undeployed: if let Some(IssueState::Issued { cert, .. }) = state {
            Some(cert)
        } else {
            deploying
        },
    }
}
impl OrderJob {
    fn new(request: Option<IssueRequest>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            ticket: NEXT.fetch_add(1, Ordering::Relaxed),
            request,
            ..Default::default()
        }
    }
    pub(super) fn site(&self) -> Option<&IssueSite> {
        self.request.as_ref()?.site.as_ref()
    }
    pub(super) fn flags(&self) -> OrderFlags {
        order_flags(self.state.clone(), self.site().is_some(), self.message.is_some(), self.deploying.clone())
    }
    pub(super) fn active(&self) -> bool {
        self.state.is_some() && !self.flags().finished
    }
}
#[derive(Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OrderPane {
    pub current: Option<OrderJob>,
    pub visible: bool,
    pub sites: HashMap<String, OrderJob>,
    pub retries: HashMap<String, OrderJob>,
}
#[derive(Default)]
pub(super) struct Orders {
    pub(super) pane: OrderPane,
    pub(super) task: Option<String>,
    pub(super) replay: Option<String>,
    withdraw: bool,
    aborting: bool,
}
impl Orders {
    fn recover(&mut self) {
        if let Some(mut job) = self.pane.current.take()
            && let Some(site) = job.site().cloned()
        {
            job.observing = false;
            job.checking = false;
            job.state = Some(IssueState::Idle);
            job.message = None;
            self.pane.sites.insert(site.name, job);
        }
        self.pane.visible = false;
        self.task = None;
        self.replay = None;
        self.withdraw = false;
        self.aborting = false;
    }

    fn remember(&mut self) {
        let Some(j) = &self.pane.current else { return };
        if let Some(site) = j.site() {
            if matches!(j.state, Some(IssueState::Done { .. })) && !j.flags().kept && !j.flags().conflict {
                self.pane.sites.remove(&site.name);
            } else {
                self.pane.sites.insert(site.name.clone(), j.clone());
            }
        }
        if let Some(cert) = j.flags().undeployed {
            self.pane.retries.insert(cert, j.clone());
        }
    }
    fn receive(&mut self, state: IssueState, pending: bool, started: bool) -> bool {
        if self.pane.current.is_none() {
            let mut j = match &state {
                IssueState::Issued { cert, .. } => self.pane.retries.get(cert).cloned().unwrap_or_else(|| OrderJob::new(None)),
                IssueState::Idle => return false,
                _ if started => OrderJob::new(None),
                _ => return false,
            };
            j.observing = true;
            self.pane.current = Some(j);
            self.task = None
        }
        let j = self.pane.current.as_mut().unwrap();
        if j.state.is_none() && !j.observing {
            return false;
        }
        if state == IssueState::Idle {
            self.recover();
            return false;
        }
        let running = !j.flags().finished;
        if let IssueState::WaitingDns { records, .. } = &state {
            j.records = records.clone()
        }
        if let IssueState::Done { cert, .. } = &state {
            j.deploying = None;
            self.pane.retries.remove(cert);
        }
        j.state = Some(state);
        j.pending = pending;
        j.checking = false;
        j.message = None;
        let done = running && j.flags().finished;
        self.remember();
        done
    }
    fn inventory(&mut self, list: &[PendingCert]) -> bool {
        let mut retries = HashMap::new();
        for row in list {
            let mut j = self
                .pane
                .retries
                .get(&row.cert)
                .or_else(|| self.pane.sites.values().find(|j| j.flags().undeployed.as_ref() == Some(&row.cert)))
                .cloned()
                .unwrap_or_else(|| OrderJob::new(None));
            if !self.pane.current.as_ref().is_some_and(|c| c.ticket == j.ticket && c.active()) {
                let req = j
                    .request
                    .get_or_insert_with(|| order_request(String::new(), String::new(), false, false, DnsMode::Manual, None, None));
                req.domains = row.domains.clone();
                req.dns = (row.validation == Validation::Dns).then_some(DnsMode::Manual);
                j.state = Some(IssueState::Issued {
                    cert: row.cert.clone(),
                    deploy: row.deploy,
                });
            }
            retries.insert(row.cert.clone(), j);
        }
        if retries == self.pane.retries {
            return false;
        }
        self.pane.retries = retries;
        true
    }
}
pub(super) fn deployment_text(reason: DeployFault, renewal: bool) -> String {
    let text = issue::deploy_text(reason);
    if reason == DeployFault::Download {
        return text;
    }
    let key = if renewal { "ui-issue-renew-not-deployed" } else { "ui-issue-undeployed" };
    tf(key, &[("reason", Arg::Str(text))])
}
impl State {
    pub(super) fn detach_order(&mut self) {
        if let Some(o) = self.host.and_then(|h| self.orders.get_mut(&h)) {
            o.pane.visible = false;
            if let Some(id) = o.task.take() {
                o.replay = Some(id);
            }
            o.aborting = false;
            o.withdraw = false;
            if let Some(j) = o.pane.current.as_mut() {
                if !j.active() || o.replay.is_none() {
                    if j.active() {
                        o.recover()
                    } else {
                        o.pane.current = None;
                        o.replay = None;
                    }
                } else {
                    j.observing = true;
                    j.checking = false;
                    o.remember()
                }
            }
        }
    }
    pub(super) fn order_without_id(&self) -> bool {
        self.host
            .and_then(|h| self.orders.get(&h))
            .is_some_and(|o| o.task.is_none() && o.pane.current.as_ref().is_some_and(|j| !j.observing && j.state.is_some()))
    }
    pub(super) fn observe_order(&mut self) -> bool {
        let Some(o) = self.host.and_then(|h| self.orders.get_mut(&h)).filter(|o| o.task.is_some()) else {
            return false;
        };
        let Some(j) = o.pane.current.as_mut().filter(|j| j.active() && !j.observing) else {
            return false;
        };
        j.observing = true;
        j.checking = false;
        o.remember();
        self.page.order_version += 1;
        true
    }
    pub(super) fn recover_order(&mut self) {
        if let Some(o) = self.host.and_then(|h| self.orders.get_mut(&h)) {
            o.recover();
            self.page.order_version += 1;
        }
    }
    pub(super) fn running_order(&self) -> Option<bool> {
        self.order_at_work().map(|job| job.request.as_ref().is_some_and(|r| r.staging))
    }
    pub(super) fn reissuing(&self, cert: &str) -> bool {
        self.order_at_work()
            .and_then(|job| job.request.as_ref())
            .is_some_and(|r| !r.staging && r.renew.as_deref() == Some(cert))
    }
    fn order_at_work(&self) -> Option<&OrderJob> {
        let job = self.orders.get(&self.host?)?.pane.current.as_ref()?;
        (job.active() && job.state != Some(IssueState::Idle)).then_some(job)
    }
    pub(super) fn undeployed(&self, cert: &str) -> bool {
        self.host.and_then(|h| self.orders.get(&h)).is_some_and(|o| o.pane.retries.contains_key(cert))
    }
    pub(super) fn renewing(&self) -> bool {
        self.jobs.renewal.job.as_ref().is_some_and(|j| j.running)
    }
    pub(super) fn inventory(&mut self, rows: &[PendingCert]) {
        if let Some(host) = self.host
            && self.orders.entry(host).or_default().inventory(rows)
        {
            self.page.order_version += 1
        }
    }
    pub(super) fn order_event(&mut self, state: IssueState, pending: bool, started: bool) -> bool {
        let Some(host) = self.host else { return false };
        let o = self.orders.entry(host).or_default();
        let before = o.pane.current.clone();
        let issued = match &state {
            IssueState::Done { cert, staging: false, .. } => Some(cert.clone()),
            _ => None,
        };
        let refresh = o.receive(state, pending, started);
        if before != o.pane.current {
            self.page.order_version += 1
        }
        if refresh && let Some(cert) = issued {
            self.show_cert(CertTarget::Saved(cert));
        }
        refresh
    }
    pub(super) fn order_failed(&mut self, message: String) -> bool {
        if let Some(o) = self.host.and_then(|h| self.orders.get_mut(&h))
            && let Some(j) = o.pane.current.as_mut().filter(|j| j.active())
        {
            if matches!(j.state, Some(IssueState::WaitingDns { .. })) {
                j.state = Some(IssueState::Failed { reason: IssueFault::Aborted });
            }
            j.message = Some(message);
            j.checking = false;
            o.remember();
            self.page.order_version += 1;
            return true;
        }
        false
    }
    pub(super) fn site_order(&mut self, req: IssueRequest) -> Option<u64> {
        let host = self.host?;
        let o = self.orders.entry(host).or_default();
        let mut j = OrderJob::new(Some(req));
        j.state = Some(IssueState::Idle);
        let ticket = j.ticket;
        o.pane.current = Some(j);
        o.pane.visible = true;
        o.task = None;
        o.replay = None;
        o.withdraw = false;
        o.remember();
        self.page.order_version += 1;
        Some(ticket)
    }
    pub(super) fn saved_order(&mut self, ticket: u64, revision: Option<u64>) -> Option<IssueRequest> {
        let o = self.orders.get_mut(&self.host?)?;
        let job = o.pane.current.as_mut().filter(|j| j.ticket == ticket && j.state == Some(IssueState::Idle))?;
        let req = job.request.as_mut()?;
        let site = req.site.as_mut()?;
        self.page.order_version += 1;
        if let Some(revision) = revision {
            site.revision = revision;
            let req = req.clone();
            job.state = Some(IssueState::Running { step: IssueStep::Probe });
            o.remember();
            Some(req)
        } else {
            o.pane.sites.remove(&site.name);
            o.pane.current = None;
            o.pane.visible = false;
            None
        }
    }
    pub(super) fn forget_site(&mut self, name: &str) {
        if self
            .host
            .and_then(|h| self.orders.get_mut(&h))
            .is_some_and(|o| o.pane.sites.remove(name).is_some())
        {
            self.page.order_version += 1
        }
    }
}
impl ManageModel {
    fn edit_order(&self, apply: impl FnOnce(&mut Orders) -> bool) {
        self.change(|s| {
            let Some(host) = s.host else { return false };
            let changed = apply(s.orders.entry(host).or_default());
            s.page.order_version += u64::from(changed);
            changed
        })
    }
    pub(super) async fn refresh_order(&self) {
        self.load_certs().await;
        if self.order_state().current.is_some_and(|j| j.site().is_some()) {
            self.load_sites(false).await;
        }
    }
    pub(super) async fn run_order(&self, ticket: u64, mut request: IssueRequest, deploy: Option<String>) {
        if self.inspect(|s| s.host.and_then(|h| s.orders.get(&h)).is_some_and(|o| o.withdraw)) == Some(true) {
            request.site = None
        }
        let binding = request.site.is_some();
        let result = if let Some(cert) = deploy {
            self.cert_issue_deploy(cert).await
        } else {
            self.cert_issue(request).await
        };
        let started = result.is_ok();
        let mut cancel = None;
        self.finish(|s| {
            let Some(o) = s.host.and_then(|h| s.orders.get_mut(&h)) else { return };
            let Some(j) = o.pane.current.as_mut().filter(|j| j.ticket == ticket) else {
                return;
            };
            match result {
                Ok(id) => {
                    cancel = (o.withdraw && binding).then(|| id.clone());
                    o.task = Some(id);
                }
                Err(e) => {
                    j.message = Some(e.to_string());
                    o.remember();
                    s.page.order_version += 1
                }
            }
        });
        if let Some(id) = cancel {
            self.withdraw(id, ticket)
        }
        if started {
            self.watch_job(Stream::Order, true);
        }
    }
    fn withdraw(&self, id: String, ticket: u64) {
        let Ok(a) = self.access() else { return };
        let m = ManageModel {
            inner: self.inner.clone(),
            bound: Some((a, 0, Scope::Connection)),
        };
        self.inner.core.spawn(async move {
            if m.cert_issue_continue(id.clone(), true).await.is_err() {
                m.change(|s| {
                    let Some(o) = s.orders.get_mut(&a.host) else { return false };
                    if o.task.as_ref() != Some(&id) || o.pane.current.as_ref().is_none_or(|j| j.ticket != ticket) {
                        return false;
                    }
                    o.withdraw = false;
                    s.page.error(ManageFailure::Failed {
                        message: t("ui-issue-cancel-bind"),
                    })
                });
            }
        });
    }
    fn new_order(&self, request: Option<IssueRequest>) {
        self.edit_order(|o| {
            if !o.pane.current.as_ref().is_some_and(OrderJob::active) {
                o.pane.current = Some(OrderJob::new(request));
                o.task = None;
                o.replay = None;
                o.withdraw = false
            }
            o.pane.visible = true;
            true
        })
    }
}

/// What opening the order of a site leaves to the client.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SiteOrder {
    Shown,
    Edit,
    Bind { cert: String, site: IssueSite },
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn deployment_failure(&self, reason: DeployFault, renewal: bool) -> String {
        deployment_text(reason, renewal)
    }
    pub fn order_state(&self) -> OrderPane {
        self.visible(|s| s.host.and_then(|h| s.orders.get(&h)).map(|o| o.pane.clone()).unwrap_or_default())
    }
    pub fn show_order(&self, ticket: u64, visible: bool) {
        self.edit_order(|o| {
            if o.pane.visible == visible || o.pane.current.as_ref().is_none_or(|j| j.ticket != ticket) {
                return false;
            }
            o.pane.visible = visible;
            true
        });
    }
    pub fn request_certificate(&self) {
        self.new_order(None)
    }
    /// Opens a finished order again as a new request.
    pub fn revise_order(&self, ticket: u64) {
        if let Some(job) = self.order_state().current.filter(|j| j.ticket == ticket) {
            self.new_order(job.request)
        }
    }
    pub fn open_site_order(&self) -> SiteOrder {
        let Some((detail, pane)) = self.visible(|s| {
            Some((
                s.page.editing.detail.clone()?,
                s.orders.get(&s.host?).map(|o| o.pane.clone()).unwrap_or_default(),
            ))
        }) else {
            return SiteOrder::Shown;
        };
        let SiteDetail { settings, revision, .. } = detail;
        let Some((j, site)) = pane
            .sites
            .get(&settings.name)
            .filter(|_| settings.https.is_none())
            .and_then(|j| Some((j, j.site()?)))
        else {
            let domains = settings.domains.join("\n");
            self.new_order(Some(order_request(domains, String::new(), false, false, DnsMode::Manual, None, None)));
            return SiteOrder::Shown;
        };
        let f = j.flags();
        let current = pane.current.as_ref().is_some_and(|c| c.ticket == j.ticket);
        if current && (pane.visible || !f.finished && j.state != Some(IssueState::Idle)) {
            self.show_order(j.ticket, true);
        } else if f.conflict || site.revision != revision {
            return SiteOrder::Edit;
        } else if f.kept
            && let Some(IssueState::Done { cert, .. }) = &j.state
        {
            return SiteOrder::Bind {
                cert: cert.clone(),
                site: site.clone(),
            };
        } else if let Some(cert) = f.undeployed {
            self.retry_deployment(j.ticket, cert);
        } else {
            self.resume_order(settings.name, revision);
        }
        SiteOrder::Shown
    }
    pub fn start_order(&self, ticket: u64, input: IssueRequest) -> Arc<ManageWork> {
        self.launch(ticket, input, None)
    }
}
impl ManageModel {
    pub(super) fn resume_order(&self, name: String, revision: u64) -> Arc<ManageWork> {
        let mut start = None;
        self.change(|s| {
            let Some(o) = s.host.and_then(|h| s.orders.get_mut(&h)) else { return false };
            let Some(mut j) = o
                .pane
                .sites
                .get(&name)
                .filter(|j| j.site().is_some_and(|site| site.revision == revision))
                .cloned()
            else {
                return false;
            };
            if o.pane.current.as_ref().is_some_and(|c| c.ticket != j.ticket && c.active()) {
                return false;
            }
            if j.state == Some(IssueState::Idle) || j.flags().finished && j.flags().undeployed.is_none() {
                j.observing = false;
                start = j.request.clone().map(|r| (j.ticket, r))
            }
            o.pane.current = Some(j);
            o.pane.visible = true;
            s.page.order_version += 1;
            true
        });
        if let Some((ticket, input)) = start {
            return self.start_order(ticket, input);
        }
        self.watch_job(Stream::Order, false);
        ManageWork::empty()
    }
    fn launch(&self, ticket: u64, input: IssueRequest, renew: Option<CertItem>) -> Arc<ManageWork> {
        let candidate = if renew.is_some() {
            Some(OrderJob { ticket, ..Default::default() })
        } else {
            self.visible(|s| s.orders.get(&s.host?)?.pane.current.clone())
        };
        let Some(j) = candidate.filter(|j| j.ticket == ticket && !j.observing && (!j.active() || j.state == Some(IssueState::Idle))) else {
            return ManageWork::empty();
        };
        let deploy = j.flags().undeployed;
        if deploy.is_none()
            && let Some(problem) = check_order(input.domains.join("\n"), input.email.clone().unwrap_or_default()).problem
        {
            self.edit_order(|o| {
                if let Some(j) = o.pane.current.as_mut().filter(|j| j.ticket == ticket) {
                    j.message = Some(problem);
                    return true;
                }
                false
            });
            return ManageWork::empty();
        }
        let staging = input.staging && deploy.is_none();
        self.write(
            ManageAction::Issue { staging },
            t(if deploy.is_some() { "ui-issue-deploy-retry" } else { "manage-issue-start" }),
            |s| {
                let site = input.site.as_ref().filter(|_| deploy.is_none());
                let changed = site.is_some_and(|site| {
                    let list = s.sites.iter().flat_map(|v| &v.sites);
                    s.sites.is_some() && !list.clone().any(|r| r.name.as_ref() == Some(&site.name) && r.revision == Some(site.revision))
                });
                if let Some(cert) = renew {
                    if !s.certs.as_ref()?.certs.contains(&cert) {
                        return None;
                    }
                    let o = s.orders.entry(s.host?).or_default();
                    o.pane.current = Some(j);
                    o.pane.visible = true;
                }
                let o = s.orders.get_mut(&s.host?)?;
                let j = o
                    .pane
                    .current
                    .as_mut()
                    .filter(|j| j.ticket == ticket && !j.observing && (!j.active() || j.state == Some(IssueState::Idle)))?;
                if j.site() != input.site.as_ref() || j.flags().undeployed != deploy {
                    return None;
                }
                if changed {
                    j.message = Some(t("ui-site-conflict"));
                    o.remember();
                    s.page.order_version += 1;
                    return None;
                }
                if j.state != Some(IssueState::Idle) {
                    o.withdraw = false
                }
                j.request = Some(input.clone());
                j.pending = false;
                j.checking = false;
                j.message = None;
                j.deploying = deploy.clone();
                if deploy.is_none() {
                    j.records.clear()
                }
                j.state = Some(IssueState::Running {
                    step: if deploy.is_some() {
                        IssueStep::Deploy
                    } else if input.dns.is_none() {
                        IssueStep::Probe
                    } else {
                        IssueStep::Account
                    },
                });
                o.task = None;
                o.replay = None;
                o.aborting = false;
                o.remember();
                s.page.order_version += 1;
                Some(())
            },
            |m| {
                let request = input.clone();
                let deploy = deploy.clone();
                async move { m.run_order(ticket, request, deploy).await }
            },
        )
    }
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn close_order(&self, ticket: u64) {
        let mut cancel = None;
        let mut abort = false;
        self.edit_order(|o| {
            let Some(j) = o.pane.current.as_ref().filter(|j| j.ticket == ticket) else {
                return false;
            };
            let changed = o.pane.visible;
            o.pane.visible = false;
            if !j.active() {
                o.pane.current = None;
                o.task = None;
                o.replay = None;
                return true;
            }
            if !j.observing {
                if matches!(j.state, Some(IssueState::WaitingDns { .. })) {
                    abort = true
                } else if j.site().is_some() && !j.flags().binding_site && !o.withdraw {
                    o.withdraw = true;
                    cancel = o.task.clone()
                }
            }
            changed
        });
        if abort {
            self.continue_order(ticket, false, true);
        } else if let Some(id) = cancel {
            self.withdraw(id, ticket)
        }
    }
    pub fn continue_order(&self, ticket: u64, force: bool, abort: bool) -> Arc<ManageWork> {
        let Some((id, records, pending)) = self.visible(|s| {
            let o = s.orders.get(&s.host?)?;
            let j = o.pane.current.as_ref()?;
            Some((o.task.clone()?, j.records.clone(), j.pending))
        }) else {
            return ManageWork::empty();
        };
        self.read(
            Scope::Connection,
            |s| {
                let o = s.orders.get_mut(&s.host?)?;
                let j = o.pane.current.as_mut()?;
                if j.ticket != ticket
                    || j.observing
                    || o.task.as_ref() != Some(&id)
                    || o.aborting
                    || j.checking && !abort
                    || !matches!(j.state, Some(IssueState::WaitingDns { .. }))
                {
                    return None;
                }
                o.aborting = abort;
                j.checking = true;
                j.pending = false;
                j.message = None;
                s.page.order_version += 1;
                Some(true)
            },
            |m| {
                let id = id.clone();
                async move {
                    let result = async {
                        if !abort && !force && m.dns_check(records).await? == DnsCheck::Pending {
                            return Ok(true);
                        }
                        m.cert_issue_continue(id, abort).await.map(|_| false)
                    }
                    .await;
                    m.edit_order(|o| {
                        let Some(j) = o
                            .pane
                            .current
                            .as_mut()
                            .filter(|j| j.ticket == ticket && !j.observing && matches!(j.state, Some(IssueState::WaitingDns { .. })))
                        else {
                            return false;
                        };
                        match result {
                            Ok(false) if abort => {
                                o.aborting = false;
                            }
                            Ok(false) => return false,
                            Ok(true) => j.pending = true,
                            Err(e) => {
                                o.aborting = false;
                                o.pane.visible = true;
                                j.pending = pending;
                                j.message = Some(e.to_string())
                            }
                        }
                        j.checking = false;
                        true
                    })
                }
            },
        )
    }
    pub fn retry_deployment(&self, ticket: u64, cert: String) -> Arc<ManageWork> {
        let mut input = None;
        self.change(|s| {
            if s.refuse(&ManageAction::Issue { staging: false }, &t("ui-issue-deploy-retry")).is_some() {
                return true;
            }
            let Some(o) = s.host.and_then(|h| s.orders.get_mut(&h)) else { return false };

            let Some(mut j) = o.pane.retries.get(&cert).filter(|j| j.ticket == ticket).cloned() else {
                return false;
            };
            j.observing = false;
            s.page.order_version += 1;
            input = j.request.clone();
            o.pane.current = Some(j);
            o.pane.visible = true;
            true
        });
        if let Some(req) = input {
            self.start_order(ticket, req)
        } else {
            ManageWork::empty()
        }
    }
    pub fn retry_dns(&self, cert: String) -> Arc<ManageWork> {
        self.write(
            ManageAction::Dns { cert: cert.clone() },
            t("ui-issue-save-retry"),
            |s| s.certs.as_ref()?.unsaved.contains(&cert).then_some(()),
            |m| {
                let cert = cert.clone();
                async move {
                    let result = m.retry_dns_save(cert).await;
                    m.load_certs().await;
                    m.finish(|s| {
                        if let Err(e) = result {
                            s.page.issue = Some(manage_issue(e, t("ui-issue-save-retry")));
                        }
                    })
                }
            },
        )
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn request_renewal(&self, cert: CertItem, confirmed: bool) -> Arc<ManageWork> {
        let (Some(CertRef::Rokan { id }), Some(issued)) = (&cert.binding, &cert.issued) else {
            return ManageWork::empty();
        };
        if !confirmed && early_renewal(cert.not_before, cert.not_after, crate::monitor::now() / 1000) {
            return ManageWork::empty();
        }
        let req = IssueRequest {
            domains: cert.dns_names.as_ref().unwrap_or(&cert.names).clone(),
            email: None,
            site: None,
            renew: Some(id.clone()),
            staging: false,
            dns: (issued.validation == Validation::Dns).then_some(cert.dns.clone().unwrap_or(DnsMode::Manual)),
        };
        self.launch(OrderJob::new(None).ticket, req, Some(cert))
    }
}
#[cfg(any(test, feature = "mock"))]
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn sample_order(&self, state: IssueState, pending: bool, request: Option<IssueRequest>) {
        self.change(|s| {
            if let Some(req) = request {
                s.site_order(req);
            }
            s.order_event(state, pending, true);
            true
        })
    }
}
