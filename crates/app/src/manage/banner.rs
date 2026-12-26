//! The package banner is complete text: the clients only lay it out. A pacman
//! signature failure hides the output, since the command that repairs the keyring
//! takes its place. A rejected signing key hides it because nothing ran.

use super::*;
use crate::i18n::{Arg, t, tf};
use PackageAction::*;

const KEYRING: &str = "pacman -Sy --needed archlinux-keyring && pacman -Su";

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum InstallBanner {
    Running {
        title: String,
        detail: Option<String>,
    },
    Done {
        title: String,
        detail: Option<String>,
        backup: Option<String>,
    },
    Failed {
        title: String,
        detail: Option<String>,
        button: String,
        toggles_output: bool,
        shows_output: bool,
        command: Option<String>,
    },
}

fn named(key: &str, package: Package) -> String {
    tf(key, &[("name", Arg::Str(package_name(package)))])
}

fn offers_upgrade(job: &Installation) -> bool {
    job.installer == Installer::Pacman && job.action == Install && matches!(job.failure, Some(InstallFailure::StaleMirror | InstallFailure::UpgradeRequired))
}

fn running(job: &Installation, section: ManageSection) -> InstallBanner {
    if job.slow {
        return InstallBanner::Running {
            title: t("ui-site-slow"),
            detail: Some(t("ui-site-slow-note")),
        };
    }
    let security = section == ManageSection::Security;
    let title = match job.action {
        Check => t("ui-package-checking"),
        InstallWithUpgrade => named("ui-package-upgrading", job.package),
        Update if job.upgrading => t("ui-package-upgrade-running"),
        Update => named("ui-package-updating", job.package),
        Install if section == ManageSection::Firewall => named("ui-fw-installing", job.package),
        Install => t(if security { "ui-sec-installing" } else { "ui-site-installing" }),
    };
    let detail = match job.action {
        _ if job.upgrading => Some("ui-package-upgrade-note"),
        Update if security => Some("ui-package-fail2ban-restart"),
        Update if job.package == Package::Nginx => Some("ui-package-nginx-restart"),
        Update => None,
        _ => Some("ui-site-install-note"),
    };
    InstallBanner::Running { title, detail: detail.map(t) }
}

fn done(job: &Installation, section: ManageSection, ready: bool, notes: &[InstallNote], ssh_port: Option<u16>) -> InstallBanner {
    let firewall = section == ManageSection::Firewall;
    let title = match job.action {
        Update if job.upgrading => t("ui-package-upgraded"),
        Update => named("ui-package-updated", job.package),
        _ if firewall => format!("{} {}", package_name(job.package), t("ui-firewall-installed-inactive")),
        _ if job.upgrading && ready => named("ui-package-upgraded-installed", job.package),
        _ if section == ManageSection::Security => t("ui-sec-installed"),
        _ => t("ui-site-installed"),
    };
    let mut backup = None;
    let mut lines: Vec<_> = notes
        .iter()
        .map(|note| match note {
            InstallNote::RepoUnsupported => t("manage-install-note-repo-unsupported"),
            InstallNote::RepoUnreachable => t("manage-install-note-repo-unreachable"),
            InstallNote::IncludeAdded { backup: path } => {
                backup = Some(path.clone());
                tf("manage-install-note-include", &[("path", Arg::Str(path.clone()))])
            }
        })
        .collect();
    if job.upgrading {
        lines.push(t("ui-package-reboot"))
    }
    if let Some(port) = ssh_port.filter(|_| firewall && job.action != Update) {
        lines.push(tf("ui-fw-install-note", &[("port", Arg::Str(port.to_string()))]))
    }
    InstallBanner::Done {
        title,
        detail: (!lines.is_empty()).then(|| lines.join("\n")),
        backup,
    }
}

fn failed(job: &Installation, section: ManageSection, fault: InstallFailure, ready: [bool; 3], code: Option<i32>, rejected: Option<&String>) -> InstallBanner {
    let signature = fault == InstallFailure::Signature;
    let keyring = signature && job.installer == Installer::Pacman;
    let upgrade = offers_upgrade(job);
    let reason = t(match fault {
        InstallFailure::UpgradeRequired => "manage-install-failed-upgrade-required",
        InstallFailure::StaleMirror => "manage-install-failed-stale",
        InstallFailure::Locked => "manage-install-failed-locked",
        InstallFailure::Signature => "manage-install-failed-signature",
        InstallFailure::UntrustedKey => "manage-install-failed-untrusted-key",
        InstallFailure::Other => follow::other_failure(job.action),
    });
    let (title, detail) = if let Some(version) = rejected {
        (
            tf("ui-package-nginx-invalid", &[("version", Arg::Str(version.clone()))]),
            Some(t("ui-package-nginx-old")),
        )
    } else if matches!(job.action, Check | Update) {
        let title = t(if job.action == Check {
            "ui-package-check-error"
        } else {
            "ui-package-update-error"
        });
        let detail = if keyring { t("ui-package-keyring") } else { reason };
        (title, (fault != InstallFailure::Other).then_some(detail))
    } else if fault == InstallFailure::Other {
        let security = section == ManageSection::Security;
        let mut title = match ready {
            _ if section == ManageSection::Firewall => reason,
            [_, true, true] => reason,
            [false, ..] => t(if security { "ui-sec-install-failed" } else { "ui-site-install-failed" }),
            [_, true, _] => t(if security { "ui-sec-start-failed" } else { "ui-site-start-failed" }),
            _ => t(if security { "ui-sec-enable-failed" } else { "ui-site-enable-failed" }),
        };
        if let Some(code) = code {
            title.push_str(" · ");
            title.push_str(&tf("ui-site-exit", &[("code", Arg::Str(code.to_string()))]))
        }
        (title, Some(t("ui-site-logs-note")))
    } else {
        let reason = if keyring { t("ui-package-signature") } else { reason };
        let detail = match fault {
            InstallFailure::StaleMirror if upgrade => Some("ui-package-stale-note"),
            _ if keyring => Some("ui-package-keyring"),
            InstallFailure::UntrustedKey => Some("ui-package-untrusted-note"),
            _ => None,
        };
        (tf("ui-package-install-error", &[("reason", Arg::Str(reason))]), detail.map(t))
    };
    let toggles_output = rejected.is_some() || signature && !keyring;
    InstallBanner::Failed {
        title,
        detail,
        button: t(if toggles_output {
            "ui-site-output"
        } else if upgrade {
            "ui-package-upgrade-and-install"
        } else {
            "ui-retry"
        }),
        toggles_output,
        shows_output: !keyring && fault != InstallFailure::UntrustedKey,
        command: keyring.then(|| KEYRING.into()),
    }
}

pub(super) fn banner(job: &Installation, section: ManageSection, rejected: Option<&String>, ssh_port: Option<u16>) -> Option<InstallBanner> {
    match &job.done {
        None => (!job.checking).then(|| running(job, section)),
        Some(InstallChunk::Done {
            installed,
            enabled,
            started,
            code,
            failure: Some(fault),
            ..
        }) => Some(failed(job, section, *fault, [*installed, *enabled, *started], *code, rejected)),
        Some(InstallChunk::Done { enabled, started, notes, .. }) if job.action != Check => Some(done(job, section, *enabled && *started, notes, ssh_port)),
        _ => None,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn retry_package(&self) -> Arc<ManageWork> {
        let Some((package, action, need)) = self.visible(|s| {
            let job = s.jobs.packages.job.as_ref().filter(|j| j.failure.is_some())?;
            let action = if offers_upgrade(job) { InstallWithUpgrade } else { job.action };
            let fresh = s.page.section == ManageSection::Security && action == Install;
            Some((job.package, action, s.page.guard.security.install_need.filter(|_| fresh)))
        }) else {
            return ManageWork::empty();
        };
        match need {
            Some(EpelNeed::Available) => {
                self.set_security_sheet(Some(SecuritySheet::Epel));
                ManageWork::empty()
            }
            Some(EpelNeed::Unsupported) => self.refresh(false),
            _ => self.request_package(package, action),
        }
    }
}
