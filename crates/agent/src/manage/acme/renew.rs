//! Each pass shares the manual job slot. Retry an already signed replacement
//! before placing another order. Use the certificate's actual lifetime.
use crate::manage::{
    Manager,
    certs::{store, x509},
};
use rokan_collect::{
    manage::{ManageError, ManageRequest},
    sites::{IssuedMeta, Validation},
};
use std::{
    io, thread,
    time::{Duration, Instant},
};

fn due(meta: &IssuedMeta, start: u64, end: u64, now: u64) -> bool {
    meta.validation == Validation::Http
        && meta.auto_renew
        && meta.next_attempt.is_none_or(|next| now >= next)
        && end.saturating_sub(now).saturating_mul(3) < end.saturating_sub(start)
}

pub(in crate::manage) fn check(manager: &Manager, now: u64) -> Result<(), ManageError> {
    if manager.issue.running() {
        return Err(ManageError::Busy);
    }
    for (id, dir) in store::inventory(manager)? {
        manager.limits.check()?;
        let request = if store::pending(&dir).is_some() {
            let Ok((meta, _)) = store::plan(&dir.join("pending")) else { continue };
            if meta.issued.is_none_or(|i| i.validation != Validation::Http || !i.auto_renew)
                || store::metadata(&dir)
                    .ok()
                    .and_then(|m| m.issued)
                    .and_then(|i| i.next_attempt)
                    .is_some_and(|next| now < next)
            {
                continue;
            }
            ManageRequest::CertIssueDeploy { cert: id }
        } else {
            let Ok(meta) = store::metadata(&dir) else { continue };
            let Some(issued) = meta.issued else { continue };
            let Ok(cert) = x509::read(&dir.join("fullchain.pem")) else { continue };
            if !due(&issued, cert.not_before, cert.not_after, now) {
                continue;
            }
            ManageRequest::CertIssue {
                domains: meta.domains,
                validation: Validation::Http,
                email: None,
                staging: false,
                renew: Some(id),
                site: None,
            }
        };
        match super::start(manager, request) {
            Ok(_) => {
                while manager.issue.running() {
                    manager.limits.check()?;
                    thread::sleep(Duration::from_millis(250));
                }
            }
            Err(ManageError::Busy) => return Err(ManageError::Busy),
            Err(_) => continue,
        }
    }
    Ok(())
}

pub(crate) fn schedule(manager: &Manager) -> io::Result<()> {
    if manager.native_mac() {
        return Ok(());
    }
    let manager = manager.clone();
    thread::Builder::new().spawn(move || {
        thread::sleep(Duration::from_secs(300));
        while manager.limits.check().is_ok() {
            let next = Instant::now() + Duration::from_secs(86400);
            let _ = check(&manager, crate::now());
            thread::sleep(next.saturating_duration_since(Instant::now()));
        }
    })?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_threshold_backoff_and_validation() {
        let mut meta = IssuedMeta {
            validation: Validation::Http,
            auto_renew: true,
            staging_account: false,
            last_attempt: None,
            next_attempt: None,
        };
        assert!(!due(&meta, 100, 190, 160));
        assert!(due(&meta, 100, 190, 161));
        assert!(due(&meta, 100, 191, 161));
        meta.next_attempt = Some(170);
        assert!(!due(&meta, 100, 190, 169));
        assert!(due(&meta, 100, 190, 170));
        meta.validation = Validation::Dns;
        assert!(!due(&meta, 100, 190, 190));
        meta.validation = Validation::Http;
        meta.auto_renew = false;
        assert!(!due(&meta, 100, 190, 190));
    }
}
