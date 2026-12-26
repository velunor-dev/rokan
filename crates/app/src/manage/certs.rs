//! Only first issuance can surface a pending chain as a certificate row.
//! A renewal keeps the installed path and remains usable until replacement.
//! Use seconds for both relative thresholds. Whole days are only for display.
//! The agent owns renewal, including nginx reload. Only a followed completion
//! produces an activity entry, since an unfollowed job has no local result.
//! shortcut: the agent replays Done without a job ID. Identical results from other
//! clients are indistinguishable until a start or Idle is seen. Cross-client
//! attribution would require a job ID in the protocol.

use super::*;
use crate::i18n::{Arg, current};
use crate::monitor::now;

const DAY: u64 = 86400;

pub(crate) fn cert_status(not_before: u64, not_after: u64, now: u64) -> (CertStatus, i64) {
    let days = ((i128::from(not_after) - i128::from(now)) / i128::from(DAY)) as i64;
    let status = if not_after <= not_before || now >= not_after {
        CertStatus::Expired
    } else if now < not_before {
        CertStatus::NotYet
    } else {
        let total = not_after - not_before;
        let left = not_after - now;
        if left <= (total / 10).min(7 * DAY) {
            CertStatus::Urgent
        } else if left <= (total / 4).min(30 * DAY) {
            CertStatus::Soon
        } else {
            CertStatus::Ok
        }
    };
    (status, days)
}

impl CertStatus {
    pub fn attention(self) -> bool {
        matches!(self, Self::Soon | Self::Urgent | Self::Expired)
    }
}

pub(crate) fn view(mut list: wire::CertList, now: u64) -> CertView {
    list.certs.sort_by_key(|c| c.not_after);
    let certs: Vec<_> = list
        .certs
        .into_iter()
        .map(|c| {
            let (status, days) = cert_status(c.not_before, c.not_after, now);
            let hooks_note = c.certbot.as_ref().is_some_and(|b| b.hooks || b.authenticator == "standalone");
            let source = if c.rokan.as_ref().is_some_and(|r| r.issued.is_some()) {
                "Rokan".into()
            } else if c.rokan.as_ref().is_some_and(|r| r.origin == CertOrigin::Uploaded) {
                crate::i18n::t("ui-transfers-upload")
            } else if c.certbot.is_none() {
                "nginx".into()
            } else if c.sites.is_empty() {
                "certbot".into()
            } else {
                crate::i18n::t("ui-cert-both")
            };
            CertItem {
                source,
                issued: c.rokan.as_ref().and_then(|r| r.issued.clone()),
                dns: None,
                can_bind: c.binding.is_some() && !(c.rokan.is_some() && c.paths.iter().any(|p| p.ends_with("/pending/fullchain.pem"))),
                usage_incomplete: c.rokan.as_ref().is_some_and(|r| r.incomplete),
                dns_names: c.dns_names,
                binding: c.binding,
                origin: c.rokan.as_ref().map(|r| r.origin),
                public: c.rokan.as_ref().map(|r| r.public),
                used_by: c.rokan.map(|r| r.used_by).unwrap_or_default(),
                names: c.names,
                issuer: c.issuer,
                not_before: c.not_before,
                not_after: c.not_after,
                serial: c.serial,
                fingerprint: c.fingerprint,
                key: c.key,
                paths: c.paths,
                certbot: c.certbot,
                sites: c.sites,
                status,
                days,
                hooks_note,
            }
        })
        .collect();
    CertView {
        pending: list.pending,
        unsaved: vec![],
        attention: certs.iter().filter(|c| c.status.attention()).count() as u32,
        certs,
        unreadable: list.unreadable.into_iter().map(|(path, problem)| CertTrouble { path, problem }).collect(),
        certbot: list.certbot,
        nginx: list.nginx,
    }
}

pub(super) fn reload_text(reload: &Reload) -> Text {
    match reload {
        Reload::Done => Text::new("manage-cert-reloaded"),
        Reload::NotRunning => Text::new("manage-cert-not-running"),
        Reload::Failed { message } => Text::new("manage-cert-reload-failed").arg("reason", Arg::Str(message.clone())),
    }
}

pub(super) fn renew_key(mode: RenewMode) -> &'static str {
    match mode {
        RenewMode::Normal => "manage-cert-renew",
        RenewMode::Test => "manage-cert-test",
        RenewMode::Force => "manage-cert-force",
    }
}

fn outcome_text(outcome: RenewOutcome, code: Option<i32>, days: Option<i64>) -> Text {
    match outcome {
        RenewOutcome::Renewed => match days {
            Some(days) => Text::new("manage-cert-renewed-days").arg("days", Arg::Num(days)),
            None => Text::new("manage-cert-renewed"),
        },
        RenewOutcome::NotDue => Text::new("manage-cert-not-due"),
        RenewOutcome::Passed => Text::new("manage-cert-passed"),
        RenewOutcome::Failed => match code {
            Some(code) => Text::new("manage-cert-exit").arg("code", Arg::Num(code.into())),
            None => Text::new("manage-cert-failed"),
        },
        RenewOutcome::TimedOut => Text::new("manage-cert-timeout"),
    }
}

impl CertView {
    pub(super) fn domain(&self, id: &str) -> Option<String> {
        self.certs
            .iter()
            .find(|item| matches!(&item.binding, Some(CertRef::Rokan { id: current }) if current == id))
            .and_then(|item| item.names.first().cloned())
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn cert_sites(&self, cert: &CertItem) -> Vec<CertSite> {
        self.visible(|s| {
            let rows = s.sites.iter().flat_map(|v| &v.sites);
            if !cert.used_by.is_empty() {
                return cert
                    .used_by
                    .iter()
                    .map(|name| {
                        let ports = rows.clone().find(|r| r.name.as_ref() == Some(name)).map(|r| r.ports.clone());
                        CertSite {
                            name: name.clone(),
                            ports: ports.unwrap_or_default(),
                            target: s.site_link(SiteTarget::Named { name: name.clone() }),
                        }
                    })
                    .collect();
            }
            cert.sites
                .iter()
                .map(|block| CertSite {
                    name: if block.global {
                        crate::i18n::t("ui-cert-global")
                    } else {
                        block.names.join(", ")
                    },
                    ports: block.listen.join(", "),
                    target: (!block.global)
                        .then(|| {
                            s.site_link(SiteTarget::Block {
                                names: block.names.clone(),
                                listen: block.listen.clone(),
                            })
                        })
                        .flatten(),
                })
                .collect()
        })
    }

    pub async fn cert_uploaded_at(&self, id: String) -> Option<u64> {
        let access = self.access().ok()?;
        {
            let state = self.inner.state.lock().unwrap();
            state
                .certs
                .as_ref()?
                .certs
                .iter()
                .find(|cert| cert.origin == Some(CertOrigin::Uploaded) && matches!(&cert.binding, Some(CertRef::Rokan { id: key }) if key == &id))?;
        }
        let modified = self.inner.core.backend.cert_modified(access.line, id).await?;
        self.inner.current(access).then_some(modified)
    }
}

impl ManageModel {
    pub(super) async fn cert_upload(&self, id: Option<String>, chain: String, key: String, confirm: bool) -> Result<CertUploadResult, ManageFailure> {
        use rokan_core::collect::sites::CertStored;
        let key = Secret::from(key);
        if chain.len().max(key.expose().len()) > super::upload::upload_limit() as usize {
            return Err(ManageFailure::Invalid {
                message: crate::i18n::t("manage-cert-too-large"),
            });
        }
        let access = self.access()?;
        let request = ManageRequest::CertUpload { id, chain, key, confirm };
        let action = write_label(&request).unwrap();
        let mut target = write_target(&request, self.inner.state.lock().unwrap().certs.as_ref());
        let inner = self.inner.clone();
        self.inner
            .core
            .spawn(async move {
                if !inner.current(access) {
                    return Err(ManageFailure::unavailable());
                }
                let result = inner.exchange::<CertStored>(access, request).await;
                let detail = match &result {
                    Ok((stored, _)) => {
                        let model = ManageModel {
                            bound: None,
                            inner: inner.clone(),
                        };
                        if let Ok(Some(view)) = model.refresh_certs(access).await
                            && let Some(domain) = view.domain(&stored.id)
                        {
                            target = domain;
                        }
                        sites::outcome_text(&stored.outcome)
                    }
                    Err((_, key)) => Text::new(key),
                };
                inner.record_result(access, action, target, result.is_err(), Some(detail));
                if !inner.current(access) {
                    return Err(ManageFailure::unavailable());
                }
                let (stored, _) = result.map_err(|(e, _)| e)?;
                Ok(CertUploadResult {
                    id: stored.id,
                    applied: stored.outcome == rokan_core::collect::sites::ApplyOutcome::Applied,
                    message: sites::outcome_text(&stored.outcome).render(&current()),
                })
            })
            .await
            .map_err(|_| ManageFailure::unavailable())?
    }

    pub(super) async fn cert_delete(&self, id: String) -> Result<(), ManageFailure> {
        let access = self.access()?;
        if self.inner.state.lock().unwrap().certs.is_none() {
            let _ = self.refresh_certs(access).await;
        }
        self.send_on(access, ManageRequest::CertDelete { id }, |_: &()| Some(Text::new("manage-site-applied")))
            .await?;
        let _ = self.refresh_certs(access).await;
        Ok(())
    }

    pub(super) async fn cert_renew(&self, name: String, mode: RenewMode) -> Result<(), ManageFailure> {
        let access = self.access()?;
        self.request_on::<()>(access, ManageRequest::CertRenew { name, mode }).await?;
        self.inner.recorded_renewals.lock().unwrap().remove(&access.host);
        Ok(())
    }
}

pub(super) fn renew_result(chunk: RenewChunk, days: Option<i64>) -> String {
    let RenewChunk::Done { outcome, code, reload, .. } = chunk else {
        return String::new();
    };
    let lang = current();
    let first = outcome_text(outcome, code, days).render(&lang);
    match (outcome, reload) {
        (RenewOutcome::Renewed, Some(reload)) => format!("{first}\n{}", reload_text(&reload).render(&lang)),
        _ => first,
    }
}

impl ManageModel {
    pub(super) async fn refresh_certs(&self, access: Access) -> Result<Option<CertView>, ManageFailure> {
        let inner = &self.inner;
        let (sequence, request) = {
            let mut state = inner.state.lock().unwrap();
            if state.epoch != access.epoch || state.line != Some(access.line) {
                return Err(ManageFailure::unavailable());
            }
            state.cert_request += 1;
            (state.cert_request, inner.core.begin_cert_check(access.host, false))
        };
        let result = self.request_on(access, ManageRequest::CertList).await;
        if inner.state.lock().unwrap().cert_request != sequence {
            return Ok(None);
        }
        let (list, truncated) = result?;
        let mut view = view(list, now() / 1000);
        inner.attach_dns(access, &mut view, truncated).await?;
        let changed = {
            let mut state = inner.state.lock().unwrap();
            if state.epoch != access.epoch || state.cert_request != sequence {
                return Ok(None);
            }
            let orders = state.page.order_version;
            state.inventory(&view.pending);
            state.place_certs(Some(view.clone())) || orders != state.page.order_version
        };
        if let Some(request) = request
            && !truncated
        {
            inner.core.update_certs(access.host, inner.hosts.name(access.host), request, &view);
        }
        if changed {
            inner.core.notify(ModelId::Manage);
        }
        Ok(Some(view))
    }
    pub(super) async fn load_certs(&self) {
        let Ok(access) = self.access() else { return };
        if let Err(e) = self.refresh_certs(access).await {
            self.change(|s| s.page.list_error(&[ManageSection::Certs], e));
        }
    }
}

impl Inner {
    pub(super) async fn renewal_done(self: &Arc<Self>, access: Access, chunk: &RenewChunk) -> Result<Option<CertView>, ManageFailure> {
        if !self.current(access) {
            return Ok(None);
        }
        if matches!(chunk, RenewChunk::Idle) {
            self.recorded_renewals.lock().unwrap().remove(&access.host);
            return Ok(None);
        }
        let RenewChunk::Done {
            name,
            mode,
            outcome,
            code,
            reload,
        } = chunk
        else {
            return Ok(None);
        };
        let action = renew_key(*mode);
        let detail = match outcome {
            RenewOutcome::Failed | RenewOutcome::TimedOut => Some(outcome_text(*outcome, *code, None)),
            RenewOutcome::Renewed => reload.as_ref().filter(|r| matches!(r, Reload::Failed { .. })).map(reload_text),
            _ => None,
        };
        let previous = self.recorded_renewals.lock().unwrap().insert(access.host, chunk.clone());
        if previous.as_ref() != Some(chunk) {
            self.record_management(access, action, name.clone(), detail);
        }
        ManageModel {
            bound: None,
            inner: self.clone(),
        }
        .refresh_certs(access)
        .await
    }
}
