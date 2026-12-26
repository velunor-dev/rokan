//! Only localized summaries are suitable for activity. Keep diagnostics and
//! domain confirmation data in typed errors for the open sheet.
use super::*;
use crate::i18n::{self, Arg, current, t};
use rokan_core::collect::manage::ManageError;
use rokan_core::collect::sites::{CertFault, SiteFault};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DiagnosticKind {
    #[default]
    Other,
    Rejected,
    Reload,
    Overridden,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error))]
pub enum ManageFailure {
    Site {
        issue: SiteIssue,
    },
    Diagnostic {
        message: String,
        detail: String,
        kind: DiagnosticKind,
    },
    Certificate {
        message: String,
        fault: UploadProblem,
        uncovered: Vec<String>,
    },
    Invalid {
        message: String,
    },
    Conflict {
        message: String,
    },
    Lockout {
        message: String,
    },
    Failed {
        message: String,
    },
}

impl std::fmt::Display for ManageFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Site { issue } => f.write_str(&issue.message),
            Self::Diagnostic { message, .. }
            | Self::Certificate { message, .. }
            | Self::Invalid { message }
            | Self::Conflict { message }
            | Self::Lockout { message }
            | Self::Failed { message } => f.write_str(message),
        }
    }
}
impl std::error::Error for ManageFailure {}

impl ManageFailure {
    pub(super) fn invalid() -> Self {
        Self::Invalid { message: t("manage-invalid") }
    }
    pub(super) fn unavailable() -> Self {
        Self::Failed {
            message: t("manage-unavailable"),
        }
    }
    pub(super) fn transport(error: ManageFault) -> Self {
        let key = match error {
            ManageFault::NeedsUpdate => "manage-needs-update",
            ManageFault::Busy => "manage-busy",
            ManageFault::Timeout => "manage-timeout",
            ManageFault::Invalid => return Self::invalid(),
            ManageFault::AppOutdated => "monitor-agent-app-outdated",
            ManageFault::Denied => "monitor-agent-denied",
            ManageFault::Unavailable => return Self::unavailable(),
        };
        Self::Failed { message: t(key) }
    }

    pub(super) fn agent(error: ManageError) -> Self {
        match error {
            ManageError::Invalid => Self::invalid(),
            ManageError::Conflict => Self::Conflict { message: t("manage-changed") },
            ManageError::NotFound => Self::Failed {
                message: t("manage-not-found"),
            },
            ManageError::Timeout => Self::transport(ManageFault::Timeout),
            ManageError::Busy => Self::transport(ManageFault::Busy),
            ManageError::UserUnavailable => Self::Failed {
                message: t("manage-user-unavailable"),
            },
            ManageError::Site { fault } => Self::Site { issue: issue(&fault) },
            ManageError::Cert { fault } => Self::Certificate {
                message: cert_fault(&fault).render(&current()),
                fault: match fault {
                    CertFault::Order => UploadProblem::Order,
                    CertFault::Expired => UploadProblem::Expired,
                    CertFault::NotYetValid => UploadProblem::Early,
                    CertFault::Key | CertFault::KeyEncrypted | CertFault::KeyKind | CertFault::Mismatch => UploadProblem::Key,
                    _ => UploadProblem::Other,
                },
                uncovered: match fault {
                    CertFault::Uncovered { domains } => domains,
                    _ => vec![],
                },
            },
            ManageError::Unavailable { reason: Some(detail) } => Self::Diagnostic {
                message: t("manage-unavailable"),
                detail,
                kind: DiagnosticKind::Other,
            },
            ManageError::Unavailable { reason: None } | ManageError::SshLockout | ManageError::Listen { .. } => Self::unavailable(),
            ManageError::SshSettingLockout { reason } => Self::Invalid { message: t(lockout(reason)) },
            ManageError::BanRefused { reason } => Self::Invalid { message: t(refused(reason)) },
            ManageError::RuntimeDiffers => Self::Invalid {
                message: t("manage-fw-save-runtime"),
            },
            ManageError::SecurityRestoreFailed { message: detail } => Self::Diagnostic {
                message: t("manage-security-restore"),
                detail,
                kind: DiagnosticKind::Other,
            },
            ManageError::SshOverridden { setting, files } => Self::Diagnostic {
                message: t(match setting.as_str() {
                    "password" => "manage-override-password",
                    "pubkey" => "manage-override-key",
                    "port" => "manage-override-port",
                    "root" => "manage-override-root",
                    _ => "manage-ssh-overridden",
                }),
                detail: files.join("\n"),
                kind: DiagnosticKind::Overridden,
            },
            error @ (ManageError::Rejected { .. }
            | ManageError::SiteCommand { .. }
            | ManageError::Broken { .. }
            | ManageError::ReloadFailed { .. }
            | ManageError::RevertFailed { .. }
            | ManageError::InUse { .. }) => {
                let message = site_error(&error).unwrap().render(&current());
                let kind = match error {
                    ManageError::Rejected { .. } => DiagnosticKind::Rejected,
                    ManageError::ReloadFailed { .. } => DiagnosticKind::Reload,
                    _ => DiagnosticKind::Other,
                };
                match error {
                    ManageError::Rejected { output: detail }
                    | ManageError::SiteCommand { output: detail }
                    | ManageError::Broken { output: detail }
                    | ManageError::ReloadFailed { message: detail }
                    | ManageError::RevertFailed { message: detail } => Self::Diagnostic { message, detail, kind },
                    _ => Self::Failed { message },
                }
            }
            ManageError::Failed { message } => Self::Failed { message },
            ManageError::Plugin { fault } => Self::plugin(&fault, "", None),
        }
    }
}

pub(super) fn issue(fault: &SiteFault) -> SiteIssue {
    let (field, text) = site_fault(fault);
    SiteIssue {
        field,
        message: text.render(&current()),
    }
}

pub(super) fn site_fault(fault: &SiteFault) -> (SiteField, Text) {
    use SiteFault::*;
    use SiteField as F;
    let value = |key, v: &str| Text::new(key).arg("value", Arg::Str(v.into()));
    match fault {
        Name => (F::Name, Text::new("manage-site-name")),
        NameTaken => (F::Name, Text::new("manage-site-name-taken")),
        Domains => (F::Domains, Text::new("manage-site-domains")),
        Domain { value: v } => (F::Domains, value("manage-site-domain", v)),
        DomainTaken { domain, port, site } => (
            F::DomainTaken,
            Text::new("manage-site-domain-taken")
                .arg("domain", Arg::Str(domain.clone()))
                .arg("port", Arg::Str(port.to_string()))
                .arg("site", Arg::Str(site.clone())),
        ),
        Listen => (F::Https, Text::new("manage-site-listen")),
        Port { .. } => (F::Http, Text::new("manage-site-port")),
        PortBusy { port, process } => (
            F::PortBusy,
            Text::new("manage-site-port-busy")
                .arg("port", Arg::Str(port.to_string()))
                .arg("process", Arg::Str(process.clone())),
        ),
        Proxies => (F::Proxies, Text::new("manage-site-proxies")),
        Path { value: v } => (F::Proxies, value("manage-site-path", v)),
        PathRepeated { value: v } => (F::Rules, value("manage-site-path-repeated", v)),
        Target { .. } => (F::Proxies, Text::new("manage-site-target")),
        Root => (F::Root, Text::new("manage-site-root")),
        RootMissing => (F::Root, Text::new("manage-site-root-missing")),
        Index => (F::Index, Text::new("manage-site-index")),
        Redirect => (F::Redirect, Text::new("manage-site-redirect")),
        User { value: v } => (F::Users, value("manage-site-user", v)),
        UserPassword { value: v } => (F::Users, value("manage-site-user-password", v)),
        NoWorkerGroup => (F::NoWorker, Text::new("manage-site-no-worker")),
        OriginUnsupported => (F::Origin, Text::new("manage-origin-unsupported")),
        OriginRange { value: v } => (F::Origin, value("manage-origin-range", v)),
        BanNeedsLimit => (F::Ban, Text::new("manage-ban-limit")),
        Limit => (F::Limit, Text::new("manage-site-limit")),
        Custom => (F::Custom, Text::new("manage-site-custom")),
        Cert => (F::Cert, Text::new("manage-site-cert")),
        NoDirectory => (F::Name, Text::new("manage-site-no-directory")),
        TooMany => (F::Domains, Text::new("manage-site-too-many")),
    }
}

pub(super) fn cert_fault(fault: &CertFault) -> Text {
    use CertFault::*;
    Text::new(match fault {
        Chain => "manage-cert-chain",
        Order => "manage-cert-order",
        NotYetValid => "manage-cert-not-yet-valid",
        Expired => "manage-cert-expired",
        Key => "manage-cert-key",
        KeyEncrypted => "manage-cert-key-encrypted",
        KeyKind => "manage-cert-key-kind",
        Mismatch => "manage-cert-mismatch",
        Uncovered { domains } => return Text::new("manage-cert-uncovered").arg("domains", Arg::Str(i18n::list(domains, &current()))),
    })
}

pub(super) fn site_error(error: &ManageError) -> Option<Text> {
    use ManageError::*;
    Some(match error {
        Rejected { .. } => Text::new("manage-site-rejected"),
        SiteCommand { .. } => Text::new("manage-site-command"),
        Broken { .. } => Text::new("manage-site-broken"),
        ReloadFailed { .. } => Text::new("manage-site-reload-failed"),
        RevertFailed { .. } => Text::new("manage-site-restore-failed"),
        InUse { sites } if sites.is_empty() => Text::new("manage-cert-incomplete"),
        InUse { sites } => Text::new("manage-cert-in-use").arg("sites", Arg::Str(i18n::list(sites, &current()))),
        _ => return None,
    })
}

pub(super) fn issue_text(reason: &IssueFault) -> String {
    use IssueFault::*;
    t(match reason {
        Probe { .. } => "manage-issue-probe",
        WildcardNeedsDns => "manage-issue-wildcard",
        RateLimited { .. } => "manage-issue-limit",
        Authorization { .. } => "manage-issue-auth",
        DnsTimeout => "manage-issue-dns-timeout",
        CaUnreachable => "manage-issue-ca-unreachable",
        CaResponse => "manage-issue-ca-response",
        OrderTimeout => "manage-issue-timeout",
        Aborted => "manage-issue-aborted",
        Busy => "manage-busy",
        Restarted => "manage-issue-restarted",
        Storage => "manage-issue-storage",
        Deployment => "manage-issue-deployment",
    })
}

pub(super) fn lockout(reason: wire::SettingLockout) -> &'static str {
    match reason {
        wire::SettingLockout::Root => "manage-ssh-root",
        wire::SettingLockout::Password => "manage-ssh-password",
        wire::SettingLockout::Pubkey => "manage-ssh-pubkey",
    }
}
pub(super) fn refused(reason: wire::BanReason) -> &'static str {
    match reason {
        wire::BanReason::Current => "manage-ban-current",
        wire::BanReason::Allowed => "manage-ban-allowed",
    }
}
