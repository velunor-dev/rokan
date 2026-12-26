//! The form owns the retry key. A challenge is valid only once for the same
//! upload and chain. No private key or diagnostic enters ManageSnapshot.
use super::*;
use crate::app::Zeroizing;
use crate::i18n::{Arg, t, tf};
use sha2::{Digest, Sha256};
use std::{fs, io::Read};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum UploadProblem {
    Key,
    Order,
    Expired,
    Early,
    #[default]
    Other,
}

#[derive(Clone, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct UploadState {
    pub ticket: u64,
    pub replacing: Option<String>,
    pub saved: Option<String>,
    pub message: Option<String>,
    pub output: Option<String>,
    pub problem: UploadProblem,
    pub uncovered: Vec<String>,
}
/// The chain is shown as it was entered, so a private key must not get into that field.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn private_pem(text: &str) -> bool {
    text.contains("PRIVATE KEY-----")
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn upload_limit() -> u32 {
    65536
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn read_upload(path: String) -> Result<String, ManageFailure> {
    let refused = |key| ManageFailure::Invalid { message: t(key) };
    let unreadable = |_| refused("manage-cert-unreadable");
    let limit = upload_limit() as usize;
    if !fs::metadata(&path).map_err(unreadable)?.is_file() {
        return Err(refused("ui-cert-regular"));
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(limit + 1));
    let file = fs::File::open(&path).map_err(unreadable)?;
    file.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(unreadable)?;
    if bytes.len() > limit {
        return Err(refused("manage-cert-too-large"));
    }
    std::str::from_utf8(&bytes).map(str::to_owned).map_err(|_| refused("manage-cert-unreadable"))
}
fn cert_rejection(problem: UploadProblem, message: String, previous: Option<u32>, date: Option<String>) -> String {
    match (problem, previous, date) {
        (UploadProblem::Order, Some(i), _) => tf(
            "ui-cert-chain-order",
            &[("previous", Arg::Str(i.to_string())), ("next", Arg::Str((u64::from(i) + 1).to_string()))],
        ),
        (UploadProblem::Expired | UploadProblem::Early, _, Some(day)) => tf(
            if problem == UploadProblem::Expired {
                "ui-cert-expired-on"
            } else {
                "ui-cert-valid-from"
            },
            &[("date", Arg::Str(day))],
        ),
        _ => message,
    }
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn chain_rejection(problem: UploadProblem, message: String, chain: &str) -> String {
    use UploadProblem::*;
    if !matches!(problem, Order | Expired | Early) {
        return message;
    }
    let Ok(certs) = x509_cert::Certificate::load_pem_chain(chain.trim().as_bytes()) else {
        return message;
    };
    let Some(leaf) = certs.first() else { return message };
    if problem == Order {
        let previous = certs
            .windows(2)
            .position(|pair| pair[0].tbs_certificate().issuer() != pair[1].tbs_certificate().subject())
            .map(|i| i as u32 + 1);
        return cert_rejection(problem, message, previous, None);
    }
    let validity = leaf.tbs_certificate().validity();
    let date = if problem == Expired { validity.not_after } else { validity.not_before }.to_date_time();
    cert_rejection(
        problem,
        message,
        None,
        Some(format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())),
    )
}

fn success(result: CertUploadResult, old: Option<&str>, certs: Option<&CertView>) -> String {
    let Some(id) = old else { return result.message };
    if id != result.id {
        return t("ui-cert-reused");
    }
    let Some(item) = certs.and_then(|v| v.certs.iter().find(|c| matches!(&c.binding,Some(CertRef::Rokan{id:current}) if current==id))) else {
        return result.message;
    };
    let note = if item.usage_incomplete {
        t("manage-cert-incomplete")
    } else if item.used_by.is_empty() {
        t("ui-cert-unused")
    } else if result.applied {
        t("manage-cert-reloaded")
    } else {
        result.message
    };
    format!("{} {note}", tf("ui-cert-replaced", &[("days", Arg::Str(item.days.to_string()))]))
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn begin_upload(&self, replacing: Option<String>) -> u64 {
        let mut s = self.inner.state.lock().unwrap();
        let p = &mut s.page;
        if !matches!(p.section, ManageSection::Sites | ManageSection::Certs) {
            return 0;
        }
        p.next_ticket();
        p.upload_digest = None;
        p.upload = Some(UploadState {
            ticket: p.ticket,
            replacing,
            ..Default::default()
        });
        p.ticket
    }
    pub fn upload_state(&self) -> Option<UploadState> {
        self.visible(|s| s.page.upload.clone())
    }
    pub fn cancel_upload(&self, ticket: u64) {
        self.change(|s| {
            if s.page.upload.as_ref().is_some_and(|u| u.ticket == ticket) {
                s.page.upload = None;
                s.page.upload_digest = None
            }
            false
        })
    }
    pub fn submit_upload(&self, ticket: u64, chain: String, key: String, confirm: bool) -> Arc<ManageWork> {
        let mut key = zeroize::Zeroizing::new(key);
        let Some(u) = self.upload_state().filter(|u| u.ticket == ticket && u.saved.is_none()) else {
            return ManageWork::empty();
        };
        let hash: [u8; 32] = Sha256::digest(chain.as_bytes()).into();
        let label = t(if u.replacing.is_some() { "manage-cert-replace" } else { "manage-cert-upload" });
        self.write(
            ManageAction::Certificate { id: u.replacing.clone() },
            String::new(),
            |s| {
                let p = &mut s.page;
                let upload = p.upload.as_mut().filter(|v| v.ticket == ticket && v.saved.is_none())?;
                if confirm && (upload.uncovered.is_empty() || p.upload_digest != Some(hash)) {
                    return None;
                }
                p.upload_digest = None;
                *upload = UploadState {
                    ticket,
                    replacing: upload.replacing.clone(),
                    ..Default::default()
                };
                Some(())
            },
            |m| async move {
                #[cfg(any(test, feature = "mock"))]
                let injected = m.inner.state.lock().unwrap().page.editing.take_failure(Some(ticket));
                #[cfg(not(any(test, feature = "mock")))]
                let injected: Option<ManageFailure> = None;
                let result = if let Some(error) = injected {
                    Err(error)
                } else {
                    m.cert_upload(u.replacing, chain, std::mem::take(&mut *key), confirm).await
                };
                m.finish(|s| {
                    if let Ok(saved) = &result {
                        s.show_cert(CertTarget::Saved(saved.id.clone()));
                    }
                    let Some(upload) = s.page.upload.as_mut().filter(|v| v.ticket == ticket) else {
                        if let Err(e) = result {
                            s.page.issue = Some(manage_issue(e, label));
                        }
                        return;
                    };
                    match result {
                        Ok(result) => {
                            upload.saved = Some(result.id.clone());
                            upload.message = Some(success(result, upload.replacing.as_deref(), s.certs.as_ref()))
                        }
                        Err(e) => {
                            upload.message = Some(e.to_string());
                            match e {
                                ManageFailure::Certificate { fault, uncovered, .. } => {
                                    upload.problem = fault;
                                    if !confirm && !uncovered.is_empty() {
                                        upload.uncovered = uncovered;
                                        s.page.upload_digest = Some(hash)
                                    }
                                }
                                ManageFailure::Diagnostic { detail, kind, .. } => {
                                    if upload.replacing.is_some() && kind == DiagnosticKind::Rejected {
                                        upload.message = Some(t("ui-cert-replace-failed"))
                                    }
                                    upload.output = Some(detail)
                                }
                                _ => {}
                            }
                        }
                    }
                })
            },
        )
    }
    pub fn delete_certificate(&self, id: String) -> Arc<ManageWork> {
        self.write(
            ManageAction::Certificate { id: Some(id.clone()) },
            t("manage-cert-delete"),
            |s| {
                let mut certs = s.certs.as_ref()?.certs.iter();
                certs
                    .any(|c| matches!(&c.binding, Some(CertRef::Rokan { id: current }) if *current == id))
                    .then_some(())
            },
            |m| {
                let id = id.clone();
                async move {
                    let result = m.cert_delete(id).await;
                    m.settle(t("manage-cert-delete"), result, ManageSection::Certs, |_| false).await
                }
            },
        )
    }
}

#[test]
fn chain_rejection_positions_and_dates() {
    use UploadProblem::*;
    let chain = include_str!("../../../agent/tests/fixtures/certs/chain.pem");
    let rsa = include_str!("../../../agent/tests/fixtures/certs/rsa.pem");
    let (leaf, ca) = chain.split_at(chain.rfind("-----BEGIN CERTIFICATE-----").unwrap());
    let reversed = format!("{ca}{leaf}");
    let order = tf("ui-cert-chain-order", &[("previous", Arg::Str("1".into())), ("next", Arg::Str("2".into()))]);
    for (problem, pem, expected) in [
        (Order, chain, "original"),
        (Order, &reversed, &order),
        (Order, "invalid", "original"),
        (Order, &format!("{reversed}-----BEGIN CERTIFICATE-----\ninvalid"), "original"),
        (Expired, rsa, &tf("ui-cert-expired-on", &[("date", Arg::Str("2027-01-01".into()))])),
        (Early, rsa, &tf("ui-cert-valid-from", &[("date", Arg::Str("2024-01-01".into()))])),
        (Key, rsa, "original"),
    ] {
        assert_eq!(chain_rejection(problem, "original".into(), pem), expected);
    }
}
