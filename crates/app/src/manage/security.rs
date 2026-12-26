//! Verify the first newly added port. Remove an old port only from a line
//! already connected to the replacement. A local save failure leaves both listeners.
use super::*;
use crate::i18n::t;

impl ManageModel {
    pub(super) async fn security(&self) -> Result<SecurityState, ManageFailure> {
        let access = self.access()?;
        let (view, _) = self.request_on::<SecurityState>(access, ManageRequest::SecurityState).await?;
        self.inner.set_installer(access, view.installer);
        Ok(view)
    }
    pub(super) async fn security_link(&self) -> Result<SshLink, ManageFailure> {
        self.inner.ssh_link(self.access()?).await.ok_or_else(ManageFailure::unavailable)
    }
    pub(super) async fn security_bans(&self, rule: Option<String>) -> Result<BanList, ManageFailure> {
        self.request(ManageRequest::SecurityBans { rule }).await.map(|v| v.0)
    }
    pub(super) async fn fail2ban(&self) -> Result<(Vec<JailInfo>, Vec<String>), ManageFailure> {
        match self.security().await?.fail2ban {
            Fail2banState::Ready { rules, allow, .. } => Ok((rules, allow)),
            _ => Err(ManageFailure::unavailable()),
        }
    }
    pub(super) async fn security_logins(&self) -> Result<Logins, ManageFailure> {
        self.request(ManageRequest::SecurityLogins).await.map(|v| v.0)
    }
    pub(super) async fn security_ban(&self, address: String, hours: u8) -> Result<SecurityApplied, ManageFailure> {
        let access = self.access()?;
        let link = self.inner.ssh_link(access).await.ok_or_else(ManageFailure::unavailable)?;
        self.request_on(access, ManageRequest::SecurityBan { address, hours, link }).await.map(|v| v.0)
    }
    pub(super) async fn security_unban(&self, address: String) -> Result<(), ManageFailure> {
        self.request(ManageRequest::SecurityUnban { address }).await.map(|v| v.0)
    }
    pub(super) async fn security_allow(&self, addresses: Vec<String>) -> Result<SecurityApplied, ManageFailure> {
        self.request(ManageRequest::SecurityAllow { addresses }).await.map(|v| v.0)
    }
    pub(super) async fn security_jail(&self, jail: JailKind, settings: SiteBan, enabled: bool) -> Result<SecurityApplied, ManageFailure> {
        let access = self.access()?;
        let link = self.inner.ssh_link(access).await.ok_or_else(ManageFailure::unavailable)?;
        self.request_on(access, ManageRequest::SecurityJail { jail, settings, enabled, link })
            .await
            .map(|v| v.0)
    }
    pub(super) async fn ssh_apply(&self, change: SshChange, known: Option<SshSettings>) -> Result<SshOutcome, ManageFailure> {
        let access = self.access()?;
        let link = self.inner.ssh_link(access).await.ok_or_else(ManageFailure::unavailable)?;
        let (state, _) = self.request_on::<SecurityState>(access, ManageRequest::SecurityState).await?;
        let effective = state.ssh.ok_or_else(ManageFailure::unavailable)?.effective;
        if known.is_some_and(|k| k != effective) {
            return Err(ManageFailure::Conflict {
                message: t("manage-security-conflict"),
            });
        }
        let new_port = change.settings.ports.iter().copied().find(|p| !effective.ports.contains(p));
        let old_port = link.port;
        let port = match new_port {
            Some(port) => port,
            None => {
                self.inner
                    .core
                    .backend
                    .connection(access.host)
                    .await
                    .ok()
                    .flatten()
                    .ok_or_else(ManageFailure::unavailable)?
                    .port
            }
        };
        let inner = self.inner.clone();
        self.inner
            .core
            .spawn(async move {
                let result = inner.apply(access, GuardedChange::Ssh { change }, false, Some(port)).await;
                let (outcome, detail) = match result {
                    Ok(FirewallOutcome::Applied) => {
                        if new_port.is_some() && !inner.core.backend.save_ssh_port(access.host, access.line, port).await {
                            (
                                Err(ManageFailure::Failed {
                                    message: t("manage-ssh-save-failed"),
                                }),
                                Some(Text::new("manage-ssh-save-failed")),
                            )
                        } else {
                            if new_port.is_some() {
                                inner.hosts.refresh().await;
                            }
                            (Ok(SshOutcome::Applied { old_port, new_port }), None)
                        }
                    }
                    Ok(FirewallOutcome::Reverted { other_changes }) => (
                        Ok(SshOutcome::Reverted { other_changes }),
                        Some(Text::new(if other_changes {
                            "manage-firewall-reverted-others"
                        } else {
                            "manage-firewall-reverted"
                        })),
                    ),
                    Err((failure, _)) => (Err(failure), Some(Text::new("manage-ssh-failed"))),
                };
                inner.record_management(access, "manage-ssh-settings", format!("SSH {port}"), detail);
                outcome
            })
            .await
            .map_err(|_| ManageFailure::unavailable())?
    }
}
