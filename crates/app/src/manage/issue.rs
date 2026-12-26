//! A host owns one issuance stream independently of the UI subscription. Only
//! the initiating client can drive DNS. Keep vault values out of task state,
//! activity and diagnostics, and fetch the token again for cleanup.
use super::*;
use crate::i18n::t;
use dns::Dns;
use rokan_core::{collect::sites::domain_key, platform_secrets::Platform};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use tokio::sync::{mpsc, watch};
use zeroize::Zeroizing;

pub(super) struct Owned {
    access: Access,
    id: String,
    updates: watch::Receiver<FollowUpdate>,
}
impl Owned {
    fn matches(&self, a: Access) -> bool {
        self.access.generation == a.generation && self.access.line == a.line && self.access.epoch == a.epoch
    }
}
fn failure(key: &str) -> ManageFailure {
    ManageFailure::Failed { message: t(key) }
}
impl FollowUpdate {
    pub(super) fn issue(state: IssueState) -> Self {
        Self::Issue { state, pending: false }
    }
    pub(super) fn active(&self) -> bool {
        matches!(
            self,
            Self::Issue {
                state: IssueState::Running { .. } | IssueState::WaitingDns { .. },
                ..
            }
        )
    }
}

impl ManageModel {
    pub(super) async fn cert_issue(&self, request: IssueRequest) -> Result<String, ManageFailure> {
        self.submit_issue(Some(request), None).await
    }
    pub(super) async fn retry_dns_save(&self, cert: String) -> Result<(), ManageFailure> {
        let a = self.access()?;
        let row = self
            .inner
            .unsaved_dns
            .lock()
            .unwrap()
            .get(&(a.host, cert))
            .cloned()
            .ok_or_else(ManageFailure::invalid)?;
        let list = self.refresh_certs(a).await?.ok_or_else(ManageFailure::unavailable)?;
        if !self.inner.current(a) || !list.unsaved.contains(&row.cert) {
            return Err(ManageFailure::invalid());
        }
        self.inner.save_dns(a, row).await
    }
    pub(super) async fn cert_issue_deploy(&self, cert: String) -> Result<String, ManageFailure> {
        self.submit_issue(None, Some(cert)).await
    }
    pub(super) async fn cert_issue_continue(&self, id: String, abort: bool) -> Result<(), ManageFailure> {
        let access = self.access()?;
        if !self.inner.issues.lock().unwrap().get(&access.host).is_some_and(|job| {
            job.matches(access)
                && job.id == id
                && match &*job.updates.borrow() {
                    FollowUpdate::Issue {
                        state: IssueState::WaitingDns { .. },
                        ..
                    } => true,
                    FollowUpdate::Issue {
                        state: IssueState::Running { .. },
                        ..
                    } => abort,
                    _ => false,
                }
        }) {
            return Err(ManageFailure::invalid());
        }
        self.request_on::<()>(access, ManageRequest::CertIssueContinue { id, abort }).await.map(|_| ())
    }
    pub(super) async fn dns_check(&self, records: Vec<DnsRecord>) -> Result<DnsCheck, ManageFailure> {
        let access = self.access()?;
        if !self.inner.issues.lock().unwrap().get(&access.host).is_some_and(|job| {
            job.matches(access)
                && matches!(&*job.updates.borrow(),FollowUpdate::Issue{state:IssueState::WaitingDns{records:current,..},..} if current==&records)
        }) {
            return Err(ManageFailure::invalid());
        }
        let core = &self.inner.core;
        let result = core
            .runtime
            .spawn(Dns::new(core).poll(records))
            .await
            .map_err(|_| ManageFailure::unavailable())?;
        if !self.inner.current(access) {
            return Err(ManageFailure::unavailable());
        }
        Ok(result)
    }
}

pub(super) fn deploy_text(reason: DeployFault) -> String {
    t(match reason {
        DeployFault::Busy => "manage-busy",
        DeployFault::Config => "ui-issue-config",
        DeployFault::Reload => "manage-issue-reload",
        DeployFault::Storage => "manage-issue-storage",
        DeployFault::Restarted => "manage-issue-restarted",
        DeployFault::Download => "manage-issue-download",
        DeployFault::Bind => "manage-issue-bind",
    })
}

impl Inner {
    pub(super) fn owned_issue(&self, access: Access, expected: Option<&str>) -> Option<watch::Receiver<FollowUpdate>> {
        self.issues
            .lock()
            .unwrap()
            .get(&access.host)
            .filter(|job| job.matches(access) && expected.is_none_or(|id| id == job.id))
            .map(|job| job.updates.clone())
    }
    pub(super) fn forget_finished(&self, a: Access) {
        let mut jobs = self.issues.lock().unwrap();
        if jobs.get(&a.host).is_some_and(|job| job.matches(a) && !job.updates.borrow().active()) {
            jobs.remove(&a.host);
        }
    }
    fn live(&self, a: Access) -> bool {
        self.core.admit().is_ok()
            && self.core.unlocked() == Some(a.generation)
            && self.monitor.management(a.host) == Some((a.line, Some(ManageStatus::Available)))
    }
    async fn token(&self, mode: &DnsMode) -> Result<Zeroizing<String>, ManageFailure> {
        let invalid = || failure("manage-issue-token");
        let DnsMode::Cloudflare { secret, variable } = mode else {
            return Err(invalid());
        };
        let id = Uuid::parse_str(secret).map_err(|_| invalid())?;
        let name = if variable.is_empty() { "CLOUDFLARE_API_TOKEN" } else { variable };
        if !self
            .core
            .backend
            .platform_secrets()
            .await
            .map_err(|_| invalid())?
            .iter()
            .any(|(s, _)| s.id == id && s.platform == Platform::Cloudflare && s.vars.iter().any(|v| v == name))
        {
            return Err(invalid());
        }
        self.core
            .backend
            .secret_values(id)
            .await
            .map_err(|_| invalid())?
            .into_iter()
            .find(|(k, v)| k == name && !v.is_empty())
            .map(|(_, v)| v)
            .ok_or_else(invalid)
    }
    async fn start_issue(
        self: &Arc<Self>,
        access: Access,
        mut req: Option<IssueRequest>,
        deploy: Option<String>,
        background: bool,
    ) -> Result<String, ManageFailure> {
        let (request, action, target, step) = if let Some(r) = &mut req {
            for name in &mut r.domains {
                *name = domain_key(name);
                if !dns::valid_host(name.strip_prefix("*.").unwrap_or(name)) {
                    return Err(ManageFailure::invalid());
                }
            }
            if let Some(id) = &r.renew
                && let Some(old) = self
                    .core
                    .settings
                    .dns_renewals()
                    .into_iter()
                    .find(|row| row.host == access.host.to_string() && row.cert == *id && same_domains(&row.domains, &r.domains))
            {
                r.domains = old.domains;
            }
            if let Some(mode @ DnsMode::Cloudflare { .. }) = &r.dns {
                self.token(mode).await?;
            }
            let validation = if r.dns.is_some() { Validation::Dns } else { Validation::Http };
            (
                ManageRequest::CertIssue {
                    domains: r.domains.clone(),
                    validation,
                    email: r.email.take(),
                    staging: r.staging,
                    renew: r.renew.clone(),
                    site: r.site.take(),
                },
                if r.renew.is_some() { "manage-issue-renew" } else { "manage-issue-start" },
                r.domains.join(", "),
                if r.dns.is_none() { IssueStep::Probe } else { IssueStep::Account },
            )
        } else {
            let cert = deploy.ok_or_else(ManageFailure::invalid)?;
            let target = self.state.lock().unwrap().certs.as_ref().and_then(|v| v.domain(&cert)).unwrap_or_default();
            (ManageRequest::CertIssueDeploy { cert }, "manage-issue-deploy", target, IssueStep::Deploy)
        };
        if !self.live(access) || (!background && !self.current(access)) {
            return Err(ManageFailure::unavailable());
        }
        if self.owned_issue(access, None).is_some_and(|rx| rx.borrow().active()) {
            return Err(failure("manage-busy"));
        }
        let (id, _) = self.exchange::<String>(access, request).await.map_err(|(e, _)| {
            self.record_result(access, action, target.clone(), true, None);
            e
        })?;
        let (tx, updates) = watch::channel(FollowUpdate::issue(IssueState::Running { step }));
        self.issues.lock().unwrap().insert(
            access.host,
            Owned {
                access,
                id: id.clone(),
                updates,
            },
        );
        let inner = self.clone();
        let job = id.clone();
        self.core.runtime.spawn(async move {
            let mut ids = vec![];
            let lost = AtomicBool::new(false);
            let result = inner.drive(access, &job, req.as_ref(), &tx, (&mut ids, &lost), background).await;
            if !ids.is_empty()
                && let Some(mode) = req.as_ref().and_then(|r| r.dns.as_ref())
            {
                let removed = inner.remove_dns(mode, ids).await;
                inner.record_result(access, "manage-issue-remove", target.clone(), !removed, None);
            }
            let success = matches!(result, Ok(IssueState::Done { .. }));
            inner.record_result(access, action, target, !success, None);
            let update = match result {
                Ok(state) => FollowUpdate::issue(state),
                Err(error) if lost.into_inner() => FollowUpdate::Lost { error },
                Err(error) => FollowUpdate::Failed { error },
            };
            tx.send_replace(update);
        });
        Ok(id)
    }
    async fn save_dns(&self, a: Access, row: DnsRenewal) -> Result<(), ManageFailure> {
        let key = (a.host, row.cert.clone());
        let saved = self.core.unlocked() == Some(a.generation)
            && self
                .core
                .settings
                .edit_dns(|rows| {
                    rows.retain(|old| old.host != row.host || old.cert != row.cert);
                    rows.push(row.clone())
                })
                .await
                .is_ok();
        let mut failed = self.unsaved_dns.lock().unwrap();
        if saved {
            failed.remove(&key);
            Ok(())
        } else {
            failed.insert(key, row);
            Err(failure("manage-issue-save"))
        }
    }
    async fn remove_dns(&self, mode: &DnsMode, ids: Vec<String>) -> bool {
        let Ok(token) = self.token(mode).await else { return false };
        let dns = Dns::new(&self.core);
        matches!(tokio::task::spawn_blocking(move || dns.remove(&token, &ids)).await, Ok(Ok(())))
    }
    async fn drive(
        self: &Arc<Self>,
        a: Access,
        id: &str,
        req: Option<&IssueRequest>,
        updates: &watch::Sender<FollowUpdate>,
        (ids, lost): (&mut Vec<String>, &AtomicBool),
        background: bool,
    ) -> Result<IssueState, ManageFailure> {
        let (tx, mut rx) = mpsc::channel(4);
        let transfer = self
            .core
            .backend
            .manage(a.host, a.line, ManageRequest::CertIssueView { id: Some(id.into()) }, Some(tx));
        let receive = async {
            let mut polling = None;
            let mut batch: Option<Vec<DnsRecord>> = None;
            let mut last_step = None;
            loop {
                let body = tokio::select! {
                    biased;
                    body=rx.recv()=>body.ok_or_else(||{lost.store(true,Relaxed);ManageFailure::unavailable()})?,
                    check=async{let (future,_)=polling.as_mut().unwrap();future.await},if polling.is_some()=>{
                        let (_,state)=polling.take().unwrap();
                        let abort=!self.live(a)||(background&&check==DnsCheck::Pending);
                        if check==DnsCheck::Pending&&!abort{
                            updates.send_replace(FollowUpdate::Issue{state,pending:true});
                        }else{
                            self.exchange::<()>(a,ManageRequest::CertIssueContinue{id:id.into(),abort}).await.map_err(|e|e.0)?;
                        }
                        continue
                    }
                };
                let (state, truncated) = decode::<IssueState>(&body).map_err(|e| e.0)?;
                if truncated {
                    return Err(ManageFailure::invalid());
                }
                let regression = match &state {
                    IssueState::Running { step } => {
                        let back = last_step.is_some_and(|prev| (*step as u8) < prev)
                            || batch.is_some() && matches!(step, IssueStep::Probe | IssueStep::Account | IssueStep::Order);
                        last_step = Some(*step as u8);
                        back
                    }
                    IssueState::WaitingDns { records, .. } => {
                        if last_step.is_some_and(|s| s >= IssueStep::Validate as u8) {
                            true
                        } else if let Some(first) = &batch {
                            if first.len() == records.len() && first.iter().all(|r| records.contains(r)) {
                                continue;
                            }
                            true
                        } else {
                            false
                        }
                    }
                    _ => false,
                };
                if regression {
                    let _ = self.exchange::<()>(a, ManageRequest::CertIssueContinue { id: id.into(), abort: true }).await;
                    return Err(failure("manage-issue-mismatch"));
                }
                polling = None;
                match &state {
                    IssueState::Running { .. } => {
                        updates.send_replace(FollowUpdate::issue(state));
                    }
                    IssueState::WaitingDns { records, .. } => {
                        batch = Some(records.clone());
                        let automatic = match self.prepare_dns(a, req, records, ids).await {
                            Ok(auto) => auto,
                            Err(error) => {
                                let _ = self.exchange::<()>(a, ManageRequest::CertIssueContinue { id: id.into(), abort: true }).await;
                                return Err(error);
                            }
                        };
                        updates.send_replace(FollowUpdate::issue(state.clone()));
                        if automatic {
                            polling = Some((Box::pin(Dns::new(&self.core).poll(records.clone())), state));
                        }
                    }
                    IssueState::Issued { cert, .. } | IssueState::Done { cert, staging: false, .. } => {
                        if let Some(r) = req
                            && !r.staging
                            && let Some(mode) = &r.dns
                        {
                            let row = DnsRenewal {
                                host: a.host.to_string(),
                                cert: cert.clone(),
                                domains: r.domains.clone(),
                                mode: mode.clone(),
                            };
                            let _ = self.save_dns(a, row).await;
                        }
                        return Ok(state);
                    }
                    _ => return Ok(state),
                }
            }
        };
        tokio::pin!(transfer, receive);
        tokio::select! {
            result=&mut receive=>result,
            result=&mut transfer=>{
                let received=receive.await;
                match result{
                    Ok(bytes) if !bytes.is_empty()=>Err(decode::<IssueState>(&bytes).err().map_or_else(ManageFailure::invalid,|e|e.0)),
                    Ok(_)=>received,
                    Err(fault)=>{lost.store(true,Relaxed);Err(self.fault(a,fault))}
                }
            }
        }
    }
    async fn prepare_dns(&self, a: Access, req: Option<&IssueRequest>, records: &[DnsRecord], ids: &mut Vec<String>) -> Result<bool, ManageFailure> {
        let invalid = || failure("manage-issue-mismatch");
        let req = req.filter(|r| dns::matches_domains(&r.domains, records)).ok_or_else(invalid)?;
        let mode = req.dns.as_ref().ok_or_else(invalid)?;
        if !self.live(a) {
            return Err(ManageFailure::unavailable());
        }
        if mode == &DnsMode::Manual {
            return Ok(false);
        }
        let token = self.token(mode).await?;
        let dns = Dns::new(&self.core);
        let records = records.to_vec();
        let (created, paths) = tokio::task::spawn_blocking(move || {
            let mut paths = vec![];
            (dns.create(&records, &token, &mut paths), paths)
        })
        .await
        .map_err(|_| failure("manage-issue-provider"))?;
        ids.extend(paths);
        self.record_result(a, "manage-issue-create", req.domains.join(", "), created.is_err(), None);
        created.map_err(|_| failure("manage-issue-provider"))?;
        Ok(true)
    }
}

fn same_domains(a: &[String], b: &[String]) -> bool {
    let normalized = |names: &[String]| {
        let mut keys = names.iter().map(|n| domain_key(n)).collect::<Vec<_>>();
        keys.sort_unstable();
        keys
    };
    normalized(a) == normalized(b)
}
fn applies(view: &CertView, row: &DnsRenewal) -> bool {
    view.pending
        .iter()
        .any(|p| p.cert == row.cert && p.validation == Validation::Dns && same_domains(&row.domains, &p.domains))
        || view.certs.iter().any(|c| {
            matches!(&c.binding,Some(CertRef::Rokan{id}) if id==&row.cert)
                && c.issued.as_ref().is_some_and(|i| i.validation == Validation::Dns)
                && same_domains(&row.domains, c.dns_names.as_ref().unwrap_or(&c.names))
        })
}
impl Inner {
    pub(super) async fn attach_dns(&self, a: Access, view: &mut CertView, truncated: bool) -> Result<Vec<DnsRenewal>, ManageFailure> {
        if !self.live(a) {
            return Err(ManageFailure::unavailable());
        }
        view.unsaved = self
            .unsaved_dns
            .lock()
            .unwrap()
            .iter()
            .filter(|((host, _), r)| *host == a.host && applies(view, r))
            .map(|(_, r)| r.cert.clone())
            .collect();
        let mut rows = self.core.settings.dns_renewals();
        rows.retain(|r| r.host == a.host.to_string());
        let mut stale = vec![];
        rows.retain(|row| {
            if applies(view, row) {
                if let Some(c) = view.certs.iter_mut().find(|c| matches!(&c.binding,Some(CertRef::Rokan{id}) if id==&row.cert)) {
                    c.dns = Some(row.mode.clone());
                }
                return !view.unsaved.contains(&row.cert);
            }
            if truncated || !view.unreadable.is_empty() {
                return false;
            }
            stale.push(row.clone());
            false
        });
        if !stale.is_empty() {
            self.core
                .settings
                .edit_dns(|items| items.retain(|row| !stale.contains(row)))
                .await
                .map_err(|_| failure("manage-issue-save"))?;
        }
        Ok(rows)
    }
}
impl ManageModel {
    async fn submit_issue(&self, request: Option<IssueRequest>, cert: Option<String>) -> Result<String, ManageFailure> {
        let inner = self.inner.clone();
        let access = self.access()?;
        let result = self
            .inner
            .core
            .spawn(async move { inner.start_issue(access, request, cert, false).await })
            .await
            .map_err(|_| ManageFailure::unavailable())?;
        if !self.inner.current(access) {
            return Err(ManageFailure::unavailable());
        }
        result
    }
    pub(crate) fn start_dns(self: &Arc<Self>) {
        let model = Arc::downgrade(self);
        let wake = self.inner.core.dns_wake.clone();
        self.inner.core.runtime.spawn(async move {
            let mut seen = std::collections::HashMap::new();
            loop {
                wake.notified().await;
                let Some(model) = model.upgrade() else { return };
                let inner = &model.inner;
                let Some(generation) = inner.core.unlocked() else {
                    seen.clear();
                    continue;
                };
                let connected = inner.monitor.connected();
                seen.retain(|host, _| connected.iter().any(|(h, _)| h == host));
                let rows = inner.core.settings.dns_renewals();
                for (host, line) in connected {
                    if seen.get(&host) == Some(&(generation, line)) {
                        continue;
                    }
                    if !rows.iter().any(|r| r.host == host.to_string()) {
                        seen.insert(host, (generation, line));
                        continue;
                    }
                    match inner.monitor.management(host) {
                        Some((_, None)) => inner.monitor.probe_management(host),
                        Some((current, Some(ManageStatus::Available))) if current == line => {
                            seen.insert(host, (generation, line));
                            let model = model.clone();
                            inner.core.runtime.spawn(async move {
                                model.check_dns(host, line, crate::monitor::now() / 1000).await;
                            });
                        }
                        _ => {}
                    }
                }
            }
        });
    }

    pub(super) async fn check_dns(&self, host: Uuid, line: Line, now: u64) {
        let inner = &self.inner;
        let Some(generation) = inner.core.unlocked() else { return };
        let a = Access {
            host,
            line,
            generation,
            epoch: inner.state.lock().unwrap().epoch,
        };
        if !inner.live(a) {
            return;
        }
        let notice = inner.core.begin_cert_check(host, false);
        let Ok((list, false)) = inner.exchange(a, ManageRequest::CertList).await else {
            return;
        };
        let mut view = certs::view(list, now);
        let Ok(rows) = inner.attach_dns(a, &mut view, false).await else { return };
        if let Some(request) = notice {
            inner.core.update_certs(host, inner.hosts.name(host), request, &view)
        }
        for row in rows {
            if !matches!(row.mode, DnsMode::Cloudflare { .. }) {
                continue;
            }
            let cert = view.certs.iter().find(|c| matches!(&c.binding,Some(CertRef::Rokan{id}) if id==&row.cert));
            if cert.and_then(|c| c.issued.as_ref()?.next_attempt).is_some_and(|next| now < next) {
                continue;
            }
            if !inner.live(a) {
                return;
            }
            let (req, deploy) = if view.pending.iter().any(|v| v.cert == row.cert) {
                (None, Some(row.cert))
            } else if cert.is_some_and(|c| c.not_after.saturating_sub(now).saturating_mul(3) < c.not_after.saturating_sub(c.not_before)) {
                (
                    Some(IssueRequest {
                        domains: row.domains,
                        dns: Some(row.mode),
                        email: None,
                        renew: Some(row.cert),
                        staging: false,
                        site: None,
                    }),
                    None,
                )
            } else {
                continue;
            };
            if inner.start_issue(a, req, deploy, true).await.is_ok()
                && let Some(mut job) = inner.owned_issue(a, None)
            {
                while job.borrow_and_update().active() {
                    if job.changed().await.is_err() {
                        break;
                    }
                }
            }
        }
    }
}
