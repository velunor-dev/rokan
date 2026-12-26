//! Keep job output outside snapshots. Only the stream that completed a renewal
//! can supply its fresh validity period. Checks and dismissal are scoped by host.
//! Jobs live as long as the connection. `package_state` shows a job only in its own section.
use super::*;
use crate::i18n::{Arg, t, tf};
use crate::sessions::ConfirmText;

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Installation {
    pub package: Package,
    pub installer: Installer,
    pub action: PackageAction,
    pub slow: bool,
    pub done: Option<InstallChunk>,
    pub failure: Option<InstallFailure>,
    pub installed_now: bool,
    pub checking: bool,
    pub upgrading: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PackagePrompt {
    pub ticket: u64,
    pub text: ConfirmText,
    pub line: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PackagePane {
    pub version: u64,
    pub stream: u64,
    pub job: Option<Installation>,
    pub banner: Option<InstallBanner>,
    pub prompt: Option<PackagePrompt>,
    pub include_backup: Option<String>,
    pub include_output: Option<String>,
    pub rejected_version: Option<String>,
    pub draft_ticket: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RenewalState {
    pub name: String,
    pub running: bool,
    pub refresh_issue: Option<String>,
    pub result: Option<String>,
    pub outcome: Option<RenewOutcome>,
    pub reload_failed: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RenewalPane {
    pub version: u64,
    pub stream: u64,
    pub job: Option<RenewalState>,
    pub issue: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PackageLabels {
    pub name: String,
    pub version: Option<String>,
    pub checked: Option<String>,
    pub source: String,
    pub note: Option<String>,
    pub update_title: String,
    pub check_title: String,
}

#[derive(Default)]
pub(crate) struct Tail {
    pub text: String,
    pub end: u64,
    pub truncated: bool,
}
impl Tail {
    pub fn append(&mut self, value: &str) {
        self.text.push_str(value);
        self.end += value.len() as u64;
        if self.text.len() > 65536 {
            let excess = self.text.len() - 65536;
            let start = boundary(&self.text, excess);
            self.text.drain(..start);
            self.truncated = true;
        }
    }
    pub fn block(&self, version: u64) -> (u64, u64, &[u8], bool) {
        (version, self.end - self.text.len() as u64, self.text.as_bytes(), self.truncated)
    }
}

#[derive(Clone)]
enum Choice {
    Upgrade(Package, PackageAction),
    Include(IncludeState),
}
#[derive(Default)]
pub(super) struct Jobs {
    pub packages: PackagePane,
    pub renewal: RenewalPane,
    pub install_output: Tail,
    pub renew_output: Tail,
    pub package_version: u64,
    pub renewal_version: u64,
    choice: Option<Choice>,
    previous: Option<String>,
    dismissed: Option<(Package, PackageAction, InstallChunk)>,
}

impl Jobs {
    pub fn leave(&mut self) {
        let pane = &mut self.packages;
        if pane.prompt.take().is_some() | pane.draft_ticket.take().is_some() {
            self.package_version += 1;
        }
        self.choice = None;
    }
    pub fn reconnect(&mut self) -> Self {
        let mut next = Self {
            package_version: self.package_version + u64::from(self.packages != PackagePane::default()),
            renewal_version: self.renewal_version,
            ..Self::default()
        };
        if self.renewal.job.as_ref().is_some_and(|j| j.running) {
            next.renewal = std::mem::take(&mut self.renewal);
            next.renew_output = std::mem::take(&mut self.renew_output);
            next.renewal_version += u64::from(next.renewal.issue.take().is_some());
        } else if self.renewal != RenewalPane::default() {
            next.renewal_version += 1;
        }
        next
    }
    pub fn install(&mut self, version: Option<String>, chunk: InstallChunk) -> (bool, Option<Package>) {
        let mut refresh = None;
        let pane = &mut self.packages;
        match chunk {
            InstallChunk::Idle => {
                if pane.job.take().is_none() {
                    return (false, None);
                }
                self.install_output = Tail::default();
            }
            InstallChunk::Started { package, installer, action } => {
                if pane
                    .job
                    .as_ref()
                    .is_some_and(|j| j.package == package && j.installer == installer && j.action == action && !j.slow && j.done.is_none())
                    && self.install_output.end == 0
                {
                    return (false, None);
                }
                self.install_output = Tail::default();
                pane.stream = self.package_version + 1;
                self.previous = version;
                pane.job = Some(Installation {
                    package,
                    installer,
                    action,
                    slow: false,
                    done: None,
                    failure: None,
                    installed_now: false,
                    checking: action == PackageAction::Check,
                    upgrading: installer == Installer::Pacman && matches!(action, PackageAction::Update | PackageAction::InstallWithUpgrade),
                });
            }
            InstallChunk::Output { text } => {
                if pane.job.is_none() || text.is_empty() {
                    return (false, None);
                }
                self.install_output.append(&text)
            }
            InstallChunk::Slow => {
                let Some(job) = pane.job.as_mut().filter(|j| !j.slow) else {
                    return (false, None);
                };
                job.slow = true
            }
            InstallChunk::Done { failure, installed, .. } => {
                let Some(job) = pane.job.as_mut().filter(|j| j.done.is_none()) else {
                    return (false, None);
                };
                if self
                    .dismissed
                    .as_ref()
                    .is_some_and(|(p, a, d)| job.package == *p && job.action == *a && d == &chunk)
                    || job.checking && failure.is_none()
                {
                    pane.job = None;
                    self.install_output = Tail::default();
                } else {
                    job.checking = false;
                    job.failure = failure;
                    job.done = Some(chunk);
                    job.installed_now = matches!(job.action, PackageAction::Install | PackageAction::InstallWithUpgrade) && failure.is_none();
                    let news = job.package != Package::Nginx || installed && (job.action == PackageAction::Update || self.previous.is_none());
                    refresh = (job.action != PackageAction::Check && news).then_some(job.package);
                }
            }
        }
        self.package_version += 1;
        (true, refresh)
    }
    pub fn cut(&mut self, stream: Stream) -> bool {
        let (tail, version) = if stream == Stream::Renewal {
            (&mut self.renew_output, &mut self.renewal_version)
        } else {
            (&mut self.install_output, &mut self.package_version)
        };
        let changed = !std::mem::replace(&mut tail.truncated, true);
        *version += u64::from(changed);
        changed
    }
    pub fn renewal_lost(&mut self, error: ManageFailure) -> bool {
        self.renewal.issue = Some(error.to_string());
        self.renewal_version += 1;
        true
    }
    pub fn renew(&mut self, chunk: RenewChunk, days: Option<i64>, error: Option<ManageFailure>) -> bool {
        let p = &mut self.renewal;
        let had_issue = p.issue.take().is_some();

        match chunk {
            RenewChunk::Idle => {
                if let Some(job) = p.job.as_mut().filter(|j| j.running) {
                    job.result = Some(t("ui-cert-interrupted"));
                    job.running = false;
                } else if !had_issue {
                    return false;
                }
            }
            RenewChunk::Started { name, .. } => {
                if !had_issue && p.job.as_ref().is_some_and(|j| j.running && j.name == name) && self.renew_output.end == 0 {
                    return false;
                }
                p.stream = self.renewal_version + 1;
                p.job = Some(RenewalState::new(name));
                self.renew_output = Tail::default();
            }
            RenewChunk::Output { text } => {
                if text.is_empty() || p.job.is_none() {
                    return false;
                }
                self.renew_output.append(&text)
            }
            RenewChunk::Done {
                ref name, outcome, ref reload, ..
            } => {
                if p.job.as_ref().is_none_or(|j| j.name != *name) {
                    p.stream = self.renewal_version + 1;
                    p.job = Some(RenewalState::new(name.clone()));
                    self.renew_output = Tail::default()
                }
                let job = p.job.as_mut().unwrap();
                job.running = false;
                job.outcome = Some(outcome);
                job.refresh_issue = error.map(|e| tf("ui-cert-refresh-failed", &[("reason", Arg::Str(e.to_string()))]));
                job.reload_failed = matches!(reload, Some(Reload::Failed { .. }));
                job.result = Some(certs::renew_result(chunk, days));
            }
        }
        self.renewal_version += 1;
        true
    }
}

impl RenewalState {
    fn new(name: String) -> Self {
        Self {
            name,
            running: true,
            refresh_issue: None,
            result: None,
            outcome: None,
            reload_failed: false,
        }
    }
}

impl State {
    pub(super) fn running_package(&self) -> Option<Package> {
        self.jobs.packages.job.as_ref().filter(|j| j.done.is_none()).map(|j| j.package)
    }
    pub(super) fn job_running(&self, stream: Stream) -> bool {
        match stream {
            Stream::Log => false,
            Stream::Package => self.running_package().is_some(),
            Stream::Order => self.running_order().is_some(),
            Stream::Renewal => self.renewing(),
            Stream::Plugin => self.running_plugin().is_some(),
        }
    }

    pub(super) fn renew(&mut self, chunk: RenewChunk, days: Option<i64>, error: Option<ManageFailure>) -> bool {
        let name = |s: &Self| s.jobs.renewal.job.as_ref().map(|j| j.name.clone());
        let old = name(self);
        let changed = self.jobs.renew(chunk, days, error);
        if let Some(new) = name(self).filter(|n| old.as_ref() != Some(n)) {
            self.show_cert(CertTarget::Renewed(new));
        }
        changed
    }
    pub(super) fn complete_include(&mut self, ticket: u64, result: Result<String, ManageFailure>) {
        let create = self.editable(true) && self.sites.as_ref().is_some_and(|v| v.include == IncludeState::Present);
        let j = &mut self.jobs;
        match result {
            Ok(path) => {
                j.packages.include_backup = Some(path);
                j.packages.draft_ticket = create.then_some(ticket);
            }
            Err(ManageFailure::Diagnostic { detail, .. }) => j.packages.include_output = Some(detail),
            Err(e) => self.page.issue = Some(manage_issue(e, t("manage-include"))),
        }
        j.package_version += 1;
    }
    fn installer_for(&self, package: Package) -> Option<Installer> {
        let guard = &self.page.guard;
        match package {
            Package::Nginx => self.sites.as_ref()?.installer,
            Package::Ufw | Package::Firewalld | Package::WireGuard => guard.firewall.as_ref()?.installer,
            Package::Fail2ban { .. } => guard.security.state.as_ref()?.installer,
        }
    }
    fn can_renew(&self, name: &str, mode: RenewMode) -> bool {
        self.jobs.renewal.issue.is_none()
            && !self.refused(&ManageAction::Renew)
            && self.certs.as_ref().is_some_and(|v| {
                v.certbot.is_some()
                    && v.certs.iter().any(|c| {
                        c.certbot
                            .as_ref()
                            .is_some_and(|bot| bot.name == name && (mode != RenewMode::Test || bot.test_available))
                    })
            })
    }
}

impl State {
    fn prompt(&mut self, choice: Choice, text: ConfirmText, line: Option<String>) {
        let ticket = self.page.next_ticket();
        self.jobs.choice = Some(choice);
        self.jobs.packages.prompt = Some(PackagePrompt { ticket, text, line });
        self.jobs.package_version += 1;
    }
}

pub(super) fn home(package: Package) -> ManageSection {
    match package {
        Package::Nginx => ManageSection::Sites,
        Package::Ufw | Package::Firewalld | Package::WireGuard => ManageSection::Firewall,
        Package::Fail2ban { .. } => ManageSection::Security,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn package_labels(
    package: Package,
    installer: Installer,
    action: PackageAction,
    check: Option<PackageCheck>,
    time: Option<String>,
    source: PackageSource,
    checking: bool,
) -> PackageLabels {
    let official = source == PackageSource::Official;
    let update = if installer != Installer::Pacman {
        "ui-package-update"
    } else if matches!(action, PackageAction::Install | PackageAction::InstallWithUpgrade) {
        "ui-package-upgrade-and-install"
    } else {
        "ui-package-upgrade-system"
    };
    PackageLabels {
        name: package_name(package),
        version: check.map(|c| match c.version.available {
            Some(v) => tf("ui-package-available", &[("version", Arg::Str(v))]),
            None => t("ui-package-latest"),
        }),
        checked: time.map(|v| tf("ui-package-checked-at", &[("time", Arg::Str(v))])),
        source: t(if official { "ui-package-source-official" } else { "ui-package-source-system" }),
        note: official.then(|| t("ui-package-official-note")),
        update_title: t(update),
        check_title: t(if checking { "ui-package-checking" } else { "ui-package-check" }),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn package_name(package: Package) -> String {
    match package {
        Package::Nginx => "nginx",
        Package::Ufw => "ufw",
        Package::Firewalld => "firewalld",
        Package::Fail2ban { .. } => "fail2ban",
        Package::WireGuard => "wireguard-tools",
    }
    .into()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn package_state(&self) -> PackagePane {
        self.visible(|s| {
            let j = &s.jobs;
            let mut p = j.packages.clone();
            p.version = j.package_version;
            p.job = p.job.filter(|job| home(job.package) == s.page.section);
            if p.job
                .as_ref()
                .is_some_and(|job| job.package == Package::Nginx && job.action == PackageAction::Update && job.failure == Some(InstallFailure::Other))
                && let Some(v) = &s.sites
                && v.running
                && j.previous.is_some()
                && v.version != j.previous
                && v.notices.iter().any(|n| n.kind == SiteNoticeKind::Broken)
            {
                p.rejected_version = v.version.clone()
            }
            let port = s.page.guard.firewall.as_ref().and_then(|fw| fw.ssh_port);
            p.banner = p
                .job
                .as_ref()
                .and_then(|job| banner::banner(job, s.page.section, p.rejected_version.as_ref(), port));
            p
        })
    }
    pub fn renewal_state(&self) -> RenewalPane {
        self.visible(|s| RenewalPane {
            version: s.jobs.renewal_version,
            ..s.jobs.renewal.clone()
        })
    }
    pub fn force_renewal_text(&self, name: String, days: i64) -> ConfirmText {
        ConfirmText {
            title: tf("ui-cert-force-title", &[("name", Arg::Str(name))]),
            message: tf("ui-cert-force-detail", &[("days", Arg::Str(days.to_string()))]),
            action: t("manage-cert-force"),
        }
    }
    pub fn can_renew(&self, name: String) -> bool {
        self.visible(|s| s.can_renew(&name, RenewMode::Normal))
    }
    pub fn renew(&self, name: String, mode: RenewMode) -> Arc<ManageWork> {
        self.write(
            ManageAction::Renew,
            t(certs::renew_key(mode)),
            |s| s.can_renew(&name, mode).then_some(()),
            |m| {
                let name = name.clone();
                async move {
                    let result = m.cert_renew(name.clone(), mode).await;
                    let started = result.is_ok();
                    m.finish(|s| match result {
                        Ok(()) => {
                            s.renew(RenewChunk::Started { name, mode }, None, None);
                        }
                        Err(e) => s.page.issue = Some(manage_issue(e, t(certs::renew_key(mode)))),
                    });
                    if started {
                        m.watch_job(Stream::Renewal, true);
                    }
                }
            },
        )
    }
    pub fn request_package(&self, package: Package, action: PackageAction) -> Arc<ManageWork> {
        if action == PackageAction::InstallWithUpgrade
            || action == PackageAction::Update && self.visible(|s| s.installer_for(package)) == Some(Installer::Pacman)
        {
            self.change(|s| {
                if s.refused(&ManageAction::Package { package }) || s.jobs.choice.is_some() || s.installer_for(package) != Some(Installer::Pacman) {
                    return false;
                }
                s.prompt(
                    Choice::Upgrade(package, action),
                    ConfirmText {
                        title: t("ui-upgrade-confirm-title"),
                        message: t("ui-upgrade-confirm-body"),
                        action: t(if action == PackageAction::InstallWithUpgrade {
                            "ui-upgrade-confirm-action"
                        } else {
                            "ui-upgrade-confirm-update"
                        }),
                    },
                    None,
                );
                true
            });
            return ManageWork::empty();
        }
        self.run_package(package, action, None)
    }
    pub fn request_new_site(&self) -> bool {
        let mut create = false;
        self.change(|s| {
            if !s.editable(true) || s.jobs.choice.is_some() {
                return false;
            }
            let include = s.sites.as_ref().unwrap().include.clone();
            let cleared = s.jobs.packages.include_output.take().is_some();
            match &include {
                IncludeState::Needed { path, line } => {
                    s.prompt(
                        Choice::Include(include.clone()),
                        ConfirmText {
                            title: t("ui-include-confirm-title"),
                            message: tf("ui-include-confirm-body", &[("path", Arg::Str(path.clone()))]),
                            action: t("ui-include-confirm-action"),
                        },
                        Some(line.clone()),
                    );
                    true
                }
                _ => {
                    create = include == IncludeState::Present;
                    s.jobs.package_version += u64::from(cleared);
                    cleared
                }
            }
        });
        create
    }
    pub fn answer_package(&self, ticket: u64, accept: bool) -> Arc<ManageWork> {
        let Some(choice) = self.visible(|s| {
            let j = &s.jobs;
            j.packages.prompt.as_ref().filter(|p| p.ticket == ticket).and(j.choice.clone())
        }) else {
            return ManageWork::empty();
        };
        if !accept {
            self.change(|s| s.jobs.consume(ticket));
            return ManageWork::empty();
        }
        match choice {
            Choice::Upgrade(package, action) => self.run_package(package, action, Some(ticket)),
            Choice::Include(include) => self.write(
                ManageAction::Site,
                t("manage-include"),
                |s| {
                    if !s.editable(true) || s.sites.as_ref()?.include != include || !s.jobs.consume(ticket) {
                        return None;
                    }
                    s.jobs.packages.include_backup = None;
                    Some(())
                },
                |m| async move {
                    let result = m.nginx_include().await;
                    if result.is_ok() {
                        m.load_sites(false).await;
                    }
                    m.finish(|s| s.complete_include(ticket, result));
                },
            ),
        }
    }
    pub fn dismiss_install(&self) {
        self.change(|s| {
            let j = &mut s.jobs;
            let Some(job) = j.packages.job.as_ref().filter(|job| home(job.package) == s.page.section) else {
                return false;
            };
            let Some(done) = job.done.clone() else { return false };
            j.dismissed = Some((job.package, job.action, done));
            j.packages.job = None;
            j.install_output = Tail::default();
            j.package_version += 1;
            true
        })
    }
    pub fn dismiss_include(&self) {
        self.change(|s| {
            let j = &mut s.jobs;
            let changed = j.packages.include_backup.take().is_some();
            j.package_version += u64::from(changed);
            changed
        })
    }
}

impl Jobs {
    fn consume(&mut self, ticket: u64) -> bool {
        if self.packages.prompt.as_ref().is_none_or(|q| q.ticket != ticket) {
            return false;
        }
        self.packages.prompt = None;
        self.choice = None;
        self.package_version += 1;
        true
    }
}
impl ManageModel {
    fn run_package(&self, package: Package, action: PackageAction, ticket: Option<u64>) -> Arc<ManageWork> {
        let label = t(match action {
            PackageAction::Check => "manage-package-check",
            PackageAction::Update => "manage-package-update",
            _ => "manage-package-install",
        });
        let installer = self.visible(|s| s.installer_for(package));
        self.write(
            ManageAction::Package { package },
            label.clone(),
            |s| {
                let installer = installer?;
                let j = &mut s.jobs;
                let consent = action == PackageAction::InstallWithUpgrade || installer == Installer::Pacman && action == PackageAction::Update;
                if consent {
                    if installer != Installer::Pacman || !matches!(j.choice, Some(Choice::Upgrade(p, a)) if p == package && a == action) || !j.consume(ticket?)
                    {
                        return None;
                    }
                } else if ticket.is_some() || j.choice.is_some() {
                    return None;
                }
                j.dismissed = None;
                Some(())
            },
            |m| async move {
                let result = m.package(package, action).await;
                let started = result.is_ok();
                m.finish(|s| match (result, installer) {
                    (Ok(()), Some(installer)) => {
                        let version = s.sites.as_ref().and_then(|v| v.version.clone());
                        s.jobs.install(version, InstallChunk::Started { package, installer, action });
                    }
                    (Err(e), _) => s.page.issue = Some(manage_issue(e, label)),
                    _ => {}
                });
                if started {
                    m.watch_job(Stream::Package, true);
                }
            },
        )
    }
    pub(super) async fn installed(&self, package: Package) {
        match package {
            Package::Nginx => self.load_sites(false).await,
            Package::Fail2ban { .. } => self.load_security().await,
            Package::Ufw | Package::Firewalld | Package::WireGuard => {
                self.load_firewall().await;
            }
        }
    }
}

#[cfg(any(test, feature = "mock"))]
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn sample_install(&self, chunk: InstallChunk) {
        self.change(|s| {
            let version = s.sites.as_ref().and_then(|v| v.version.clone());
            s.jobs.install(version, chunk).0
        })
    }
    pub fn sample_renewal(&self, chunk: RenewChunk, days: Option<i64>) {
        self.change(|s| s.renew(chunk, days, None))
    }
}

fn boundary(text: &str, excess: usize) -> usize {
    let at = text.ceil_char_boundary(excess);
    let mut cursor = unicode_segmentation::GraphemeCursor::new(at, text.len(), true);
    if cursor.is_boundary(text, 0).unwrap() {
        at
    } else {
        cursor.next_boundary(text, 0).unwrap().unwrap_or(text.len())
    }
}
