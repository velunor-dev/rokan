//! Site snapshots belong to one host and one watch. Check firewall coverage on
//! the same connection after saving. A failed advisory read cannot undo a save.
//! Diagnostics stay in the returned result, separate from the activity summary.

use super::*;
use crate::i18n::{Arg, current};
use rokan_core::collect::sites::{ApplyOutcome, NginxStatus, Pending, Selinux, SiteApplied, SiteOverview, SiteRow, Unmanaged};
use rokan_core::zone;

pub(super) fn outcome_text(outcome: &ApplyOutcome) -> Text {
    Text::new(match outcome {
        ApplyOutcome::Applied => "manage-site-applied",
        ApplyOutcome::RootMounted => "manage-site-root-mounted",
        ApplyOutcome::RootReferenced => "manage-site-root-referenced",
        ApplyOutcome::NotRunning => "manage-site-not-running",
        ApplyOutcome::SavedInvalid { .. } => "manage-site-saved-invalid",
    })
}

pub(super) fn result(outcome: ApplyOutcome, revision: Option<u64>, closed_ports: Vec<u16>) -> SiteResult {
    let message = outcome_text(&outcome).render(&current());
    let applied = outcome == ApplyOutcome::Applied;
    let output = match outcome {
        ApplyOutcome::SavedInvalid { output } => Some(output),
        _ => None,
    };
    SiteResult {
        applied,
        ban_pending: false,
        message,
        output,
        revision,
        closed_ports,
    }
}

fn item(row: SiteRow, now: u64, lang: &str) -> SiteItem {
    let type_text = Text::new(match row.kind {
        Some(SiteType::Proxy) => "manage-site-proxy",
        Some(SiteType::Static) => "manage-site-static",
        Some(SiteType::Redirect) => "manage-site-redirect-type",
        None => "manage-site-manual",
    })
    .render(lang);
    let condition_text = Text::new(match row.condition {
        SiteCondition::Enabled => "manage-site-enabled",
        SiteCondition::Disabled => "manage-site-disabled",
        SiteCondition::Edited => "manage-site-edited",
        SiteCondition::Missing => "manage-site-missing",
        SiteCondition::Unloaded => "manage-site-unloaded",
    })
    .render(lang);
    let mut ports = Vec::new();
    for entry in &row.listen {
        if let Some(addr) = entry.split_whitespace().next() {
            let port = addr.rsplit(':').next().filter(|p| p.parse::<u16>().is_ok()).unwrap_or(addr);
            if !ports.contains(&port) {
                ports.push(port);
            }
        }
    }
    let (cert_status, days) = row
        .tls
        .as_ref()
        .and_then(|tls| Some(certs::cert_status(tls.not_before?, tls.not_after?, now)))
        .unzip();
    SiteItem {
        type_text,
        condition_text,
        ports: ports.join(", "),
        days,
        cert_status,
        name: row.name,
        kind: row.kind,
        condition: row.condition,
        revision: row.revision,
        domains: row.domains,
        listen: row.listen,
        tls: row.tls,
        target: row.target,
        file: row.file,
        line: row.line,
        siblings: row.siblings,
        access_log: row.access_log,
    }
}

fn view(data: SiteOverview, truncated: bool) -> SitesView {
    let lang = current();
    let running = data.status == NginxStatus::Running;
    let mut installer = data.installer;
    let state = match data.status {
        NginxStatus::Running | NginxStatus::Stopped => SitesState::Ready,
        NginxStatus::Absent { installer: i } => {
            installer = i;
            SitesState::Absent { installable: i.is_some() }
        }
        NginxStatus::Unmanaged { reason } => SitesState::Unmanaged {
            reason: match reason {
                Unmanaged::NoBinary => Text::new("manage-site-no-binary"),
                Unmanaged::OtherConfig { path } => Text::new("manage-site-other-config").arg("path", Arg::Str(path)),
                Unmanaged::StatusUnknown => Text::new("manage-site-unknown"),
            }
            .render(&lang),
        },
    };
    let ready = matches!(state, SitesState::Ready);
    let files = ready && !matches!(data.pending, Pending::RestoreFailed { .. });
    let permissions = SitePermissions {
        files,
        form: files
            && data.broken.is_none()
            && match data.include {
                IncludeState::Needed { .. } => true,
                IncludeState::Manual { .. } => false,
                IncludeState::Present => data.directory.is_some(),
            },
    };
    let include_text = match &data.include {
        IncludeState::Manual { reason, .. } => {
            let reason = Text::new(match reason {
                IncludeManual::NoHttpBlock => "ui-include-no-http",
                IncludeManual::OtherMainConfig => "ui-include-other-main",
            });
            Some(Text::new("ui-include-manual").arg("reason", Arg::Str(reason.render(&lang))).render(&lang))
        }
        _ => None,
    };
    let mut notices = vec![];
    let mut notice = |kind, text: Text, detail| {
        notices.push(SiteNotice {
            kind,
            text: text.render(&lang),
            detail,
        })
    };
    use SiteNoticeKind as N;
    if ready && data.directory.is_none() && matches!(data.include, IncludeState::Present) {
        notice(N::NoDirectory, Text::new("manage-site-no-directory"), None);
    }
    if let NginxRead::Failed { file, line, problem } = data.read {
        notice(
            N::ReadIncomplete,
            Text::new("manage-site-incomplete")
                .arg("file", Arg::Str(file.clone()))
                .arg("line", Arg::Str(line.to_string()))
                .arg(
                    "reason",
                    Arg::Str(crate::i18n::t(match problem {
                        NginxProblem::Syntax => "manage-cert-syntax",
                        NginxProblem::TooManyFiles => "manage-cert-many",
                        NginxProblem::TooDeep => "manage-cert-deep",
                        NginxProblem::TooLarge => "manage-cert-large",
                        NginxProblem::Unreadable => "manage-cert-unreadable",
                    })),
                ),
            Some(file),
        );
    }
    if data.broken.is_some() {
        notice(N::Broken, Text::new("manage-site-broken"), data.broken);
    }
    match data.pending {
        Pending::None => {}
        Pending::Restored { at } => notice(
            N::Restored,
            Text::new("manage-site-restored"),
            Some(crate::format::short_date_time_in(
                at as i64,
                (crate::monitor::now() / 1000) as i64,
                &zone::system(),
                &lang,
            )),
        ),
        Pending::RestoreFailed { message } => {
            let paths = message.split(", ").filter(|s| s.starts_with('/')).count();
            let text = if paths > 0 {
                Text::new("manage-site-restore-files").arg("count", Arg::Str(paths.to_string()))
            } else {
                Text::new("manage-site-restore-failed")
            };
            notice(N::RestoreFailed, text, Some(message));
        }
    }
    if data.selinux == Selinux::Blocked {
        notice(N::Selinux, Text::new("manage-site-selinux"), None);
    }
    if ready && !running {
        notice(N::Stopped, Text::new("manage-site-stopped"), None);
    }
    let now = crate::monitor::now() / 1000;
    let mut sites: Vec<_> = data.sites.into_iter().map(|row| item(row, now, &lang)).collect();
    fn order(site: &SiteItem) -> (&str, &str, u32) {
        (site.domains.first().map_or("", String::as_str), &site.file, site.line)
    }
    sites.sort_by(|a, b| order(a).cmp(&order(b)));
    let mut outside = sites.iter().filter(|s| s.condition == SiteCondition::Unloaded);
    let unloaded = outside.next().map(|first| {
        let dir = first.file.rsplit_once('/').map_or("", |(dir, _)| dir);
        Text::new("ui-site-not-included")
            .arg("path", Arg::Str(if dir.is_empty() { "/" } else { dir }.into()))
            .arg("count", Arg::Str((1 + outside.count()).to_string()))
            .render(&lang)
    });
    SitesView {
        include: data.include,
        nginx_source: data.nginx_source,
        state,
        running,
        version: data.version,
        permissions,
        include_text,
        unloaded,
        notices,
        sites,
        truncated,
        directory: data.directory,
        installer,
        worker_group: data.worker_group,
        realip: data.realip,
    }
}

fn allows_tcp(entry: &FirewallEntry, port: u16) -> bool {
    let FirewallEntry::Rule { rule, .. } = entry else { return false };
    rule.direction == Direction::In
        && rule.action == RuleAction::Allow
        && rule.protocol != Some(RuleProtocol::Udp)
        && (rule.ports.is_empty() || rule.ports.iter().any(|range| (range.from..=range.to).contains(&port)))
}

impl ManageModel {
    async fn write_site(&self, mut request: ManageRequest) -> Result<SiteResult, ManageFailure> {
        let access = self.access()?;
        if let ManageRequest::SiteSave { link, .. } | ManageRequest::SiteState { link, .. } = &mut request {
            *link = self.inner.ssh_link(access).await;
        }
        let ports = match &request {
            ManageRequest::SiteSave { site, .. } => site.http.into_iter().chain(site.https.as_ref().map(|tls| tls.port)).collect::<Vec<_>>(),
            _ => vec![],
        };
        fn ban_message(data: &SiteApplied) -> &'static str {
            match data.ban_error {
                Some(wire::ManageError::Rejected { .. }) if data.revision.is_some() => "manage-ban-rejected",
                Some(wire::ManageError::SecurityRestoreFailed { .. }) => "manage-ban-restore",
                _ => "manage-ban-pending",
            }
        }
        let (applied, _) = self
            .send_on(access, request, |data: &SiteApplied| {
                Some(if data.ban_pending {
                    Text::new(ban_message(data))
                } else {
                    outcome_text(&data.outcome)
                })
            })
            .await?;
        let mut closed = vec![];
        if !ports.is_empty()
            && let Ok((state, false)) = self.request_on::<FirewallState>(access, ManageRequest::FirewallState { link: None }).await
            && state.enabled
        {
            for port in ports {
                if !state.entries.iter().any(|entry| allows_tcp(entry, port)) {
                    closed.push(port);
                }
            }
        }
        let key = ban_message(&applied);
        if let Some(address) = applied.added_self {
            self.change(|s| s.page.guard.edit(|c| c.added_self = Some(address)));
        }
        let mut result = result(applied.outcome, applied.revision, closed);
        result.ban_pending = applied.ban_pending;
        if result.ban_pending {
            result.message = crate::i18n::t(key);
            if let Some(
                wire::ManageError::Rejected { output }
                | wire::ManageError::SecurityRestoreFailed { message: output }
                | wire::ManageError::Failed { message: output },
            ) = applied.ban_error
            {
                result.output = Some(output);
            }
        }
        Ok(result)
    }
}

impl ManageModel {
    pub(super) async fn refresh_sites(&self) -> Result<Option<bool>, ManageFailure> {
        let access = self.access()?;
        let seq = {
            let mut state = self.inner.state.lock().unwrap();
            state.site_request += 1;
            state.site_request
        };
        let result = self.request_on(access, ManageRequest::SiteList).await;
        if seq != self.inner.state.lock().unwrap().site_request {
            return Ok(None);
        }
        let (data, truncated) = result?;
        let view = view(data, truncated);
        let mut state = self.inner.state.lock().unwrap();
        if state.epoch != access.epoch || seq != state.site_request {
            return Ok(None);
        }
        state.installer = view.installer;
        let version = state.page.sites_version;
        let open = state.page.section == ManageSection::Sites;
        let truncated = open && std::mem::replace(&mut state.page.truncated, view.truncated) != view.truncated;
        let changed = state.place_sites(Some(view)) || truncated;
        let list = version != state.page.sites_version;
        drop(state);
        if changed {
            self.inner.core.notify(ModelId::Manage);
        }
        Ok(Some(list))
    }
    pub(super) async fn load_sites(&self, again: bool) {
        match self.refresh_sites().await {
            Ok(Some(changed)) if self.inspect(|s| s.page.section) == Some(ManageSection::Sites) => {
                if changed || again {
                    self.reload_stats().await;
                }
                self.load_site().await;
            }
            Ok(_) => {}
            Err(e) => self.change(|s| s.page.list_error(&[ManageSection::Sites], e)),
        }
    }
    pub(super) async fn site(&self, name: String) -> Result<SiteDetail, ManageFailure> {
        let (mut data, _) = self.request::<SiteDetail>(ManageRequest::SiteGet { name }).await?;
        for user in &mut data.settings.users {
            user.password = None;
        }
        Ok(data)
    }
    pub(super) async fn site_save(&self, site: SiteSettings, revision: Option<u64>) -> Result<SiteResult, ManageFailure> {
        self.write_site(ManageRequest::SiteSave { link: None, site, revision }).await
    }
    pub(super) async fn site_ban_cleanup(&self, name: String) -> Result<SiteResult, ManageFailure> {
        self.write_site(ManageRequest::SiteBanCleanup { name }).await
    }
    pub(super) async fn site_change(&self, name: String, revision: u64, change: SiteChange) -> Result<SiteResult, ManageFailure> {
        self.write_site(ManageRequest::SiteState {
            link: None,
            name,
            revision,
            change,
        })
        .await
    }
    pub(super) async fn site_restore(&self) -> Result<(), ManageFailure> {
        self.send_on(self.access()?, ManageRequest::SiteRestore, |_: &()| Some(Text::new("manage-site-restored")))
            .await
            .map(|_| ())
    }
    pub(super) async fn site_file(&self, path: String) -> Result<SiteFile, ManageFailure> {
        self.request(ManageRequest::SiteFileRead { path }).await.map(|(file, _)| file)
    }
    pub(super) async fn site_file_write(&self, path: String, digest: String, change: FileChange) -> Result<SiteResult, ManageFailure> {
        self.write_site(ManageRequest::SiteFileWrite { path, digest, change }).await
    }
}

impl ManageModel {
    pub(super) async fn nginx_include(&self) -> Result<String, ManageFailure> {
        let (result, _) = self
            .send_on(
                self.access()?,
                ManageRequest::NginxInclude,
                |data: &rokan_core::collect::sites::IncludeResult| Some(Text::new("manage-include-done").arg("path", Arg::Str(data.backup.clone()))),
            )
            .await?;
        Ok(result.backup)
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn restore_sites(&self) -> Arc<ManageWork> {
        self.repair("manage-site-restore", |m| async move { m.site_restore().await })
    }
    pub fn allow_selinux(&self) -> Arc<ManageWork> {
        self.repair("manage-selinux-allow", |m| async move { m.selinux_allow().await })
    }
}

impl ManageModel {
    fn repair<F: Future<Output = Result<(), ManageFailure>> + Send + 'static>(&self, key: &'static str, run: impl FnOnce(Self) -> F) -> Arc<ManageWork> {
        self.write(
            ManageAction::Site,
            crate::i18n::t(key),
            |_| Some(()),
            |m| {
                let work = run(m.same());
                async move {
                    let result = work.await;
                    m.settle(crate::i18n::t(key), result, ManageSection::Sites, |_| false).await
                }
            },
        )
    }
    pub(super) async fn selinux_allow(&self) -> Result<(), ManageFailure> {
        self.send_on(self.access()?, ManageRequest::SelinuxAllow, |_: &()| Some(Text::new("manage-site-applied")))
            .await
            .map(|_| ())
    }
}
