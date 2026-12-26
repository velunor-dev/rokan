//! A line owns a request, but expiry history belongs to the host across reconnects.
//! Page refreshes and daily checks share the same clock and request ordering.
//! Retry incomplete requests on the next minute tick. Only accepted, complete
//! scans start the 24-hour interval. A late reply cannot undo a renewal or recreate alerts after the switch is cleared.

use crate::app::{Core, ModelId};
use crate::hosts::Hosts;
use crate::i18n::{Arg, Text, current};
use crate::manage::{CertStatus, CertView, ManageStatus, NginxRead, certs, decode};
use crate::monitor::{Monitor, now};
use rokan_core::collect::manage::ManageRequest;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CertAlert {
    pub id: String,
    pub serial: u64,
    pub connection: String,
    pub title: String,
    pub body: String,
}

#[derive(Default)]
pub(crate) struct CertWatch {
    hosts: BTreeMap<Uuid, History>,
    serial: u64,
    request: u64,
}

#[derive(Default)]
struct History {
    checked: Option<u64>,
    attempted: u64,
    request: u64,
    alerts: BTreeMap<String, (CertStatus, CertAlert)>,
}

pub(crate) fn alert_body(domain: &str, status: CertStatus, days: i64) -> Text {
    let text = if status == CertStatus::Expired {
        Text::new("cert-alert-expired")
    } else {
        Text::new("cert-alert-soon").arg("days", Arg::Num(days))
    };
    text.arg("domain", Arg::Str(domain.into()))
}

impl CertWatch {
    pub(crate) fn alerts(&self) -> Vec<CertAlert> {
        self.hosts.values().flat_map(|h| h.alerts.values().map(|(_, a)| a.clone())).collect()
    }

    pub(crate) fn clear(&mut self) {
        self.hosts.clear();
    }

    fn update(&mut self, host: Uuid, title: String, request: u64, view: &CertView) -> bool {
        let Some(history) = self.hosts.get_mut(&host).filter(|h| h.request == request) else {
            return false;
        };
        let complete = view.unreadable.is_empty() && !matches!(view.nginx, NginxRead::Failed { .. });
        if complete {
            history.checked = Some(now() / 1000);
        }
        let mut previous = std::mem::take(&mut history.alerts);
        let mut changed = false;
        for cert in &view.certs {
            let Some(domain) = cert.names.first().filter(|s| !s.is_empty()) else {
                continue;
            };
            if !cert.status.attention() || history.alerts.contains_key(domain) {
                continue;
            }
            if let Some((status, alert)) = previous.remove(domain)
                && (status == cert.status || status == CertStatus::Expired || (status == CertStatus::Urgent && cert.status == CertStatus::Soon))
            {
                history.alerts.insert(domain.clone(), (status, alert));
                continue;
            }
            self.serial += 1;
            let alert = CertAlert {
                id: format!("cert-{host}-{domain}"),
                serial: self.serial,
                connection: host.to_string(),
                title: title.clone(),
                body: alert_body(domain, cert.status, cert.days).render(&current()),
            };
            history.alerts.insert(domain.clone(), (cert.status, alert));
            changed = true;
        }
        if !complete {
            for cert in &view.certs {
                if let Some(domain) = cert.names.first()
                    && !cert.status.attention()
                    && previous.remove(domain).is_some()
                {
                    changed = true;
                }
            }
            history.alerts.append(&mut previous);
        }
        changed || !previous.is_empty()
    }
}

impl Core {
    pub(crate) fn begin_cert_check(&self, host: Uuid, daily: bool) -> Option<u64> {
        let mut watch = self.cert_watch.lock().unwrap();
        if !self.settings.cert_notice() {
            return None;
        }
        let time = now() / 1000;
        if daily
            && watch
                .hosts
                .get(&host)
                .is_some_and(|h| time.saturating_sub(h.attempted) < 60 || h.checked.is_some_and(|last| time.saturating_sub(last) < 86400))
        {
            return None;
        }
        watch.request += 1;
        let request = watch.request;
        let history = watch.hosts.entry(host).or_default();
        history.request = request;
        history.attempted = time;
        history.checked = None;
        Some(request)
    }

    pub(crate) fn forget_certs(&self, host: Uuid) {
        self.cert_watch.lock().unwrap().hosts.remove(&host);
        self.notify(ModelId::CertAlerts);
    }

    pub(crate) fn update_certs(&self, host: Uuid, title: String, request: u64, view: &CertView) {
        if self.cert_watch.lock().unwrap().update(host, title, request, view) {
            self.notify(ModelId::CertAlerts);
        }
    }

    async fn check_certs(&self, monitor: &Monitor, hosts: &Hosts) {
        let Some(generation) = self.unlocked() else { return };
        if !self.settings.cert_notice() {
            return;
        }
        for (host, line) in monitor.connected().into_iter().filter(|(host, _)| !monitor.windows(*host)) {
            if self.admit().is_err() || self.unlocked() != Some(generation) || !self.settings.cert_notice() {
                return;
            }
            match monitor.management(host) {
                Some((_, None)) => {
                    monitor.probe_management(host);
                    continue;
                }
                Some((current, Some(ManageStatus::Available))) if current == line => {}
                _ => continue,
            }
            let Some(request) = self.begin_cert_check(host, true) else { continue };
            if let Ok(bytes) = self.backend.manage(host, line, ManageRequest::CertList, None).await
                && let Ok((list, false)) = decode(&bytes)
                && self.unlocked() == Some(generation)
                && monitor.management(host) == Some((line, Some(ManageStatus::Available)))
            {
                self.update_certs(host, hosts.name(host), request, &certs::view(list, now() / 1000));
            }
        }
    }
}

pub(crate) fn start(core: &Arc<Core>, monitor: &Arc<Monitor>, hosts: &Arc<Hosts>) {
    let runtime = core.runtime.clone();
    let (core, monitor, hosts) = (Arc::downgrade(core), Arc::downgrade(monitor), Arc::downgrade(hosts));
    runtime.spawn(async move {
        let period = Duration::from_secs(60);
        let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            let (Some(core), Some(monitor), Some(hosts)) = (core.upgrade(), monitor.upgrade(), hosts.upgrade()) else {
                return;
            };
            if core.admit().is_err() {
                return;
            }
            core.check_certs(&monitor, &hosts).await;
        }
    });
}

#[cfg(test)]
impl crate::app::App {
    pub(crate) async fn check_certs(&self) {
        self.core.check_certs(&self.monitor(), &self.hosts()).await;
    }
}
