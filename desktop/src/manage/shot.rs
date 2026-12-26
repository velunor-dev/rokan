//! Mirrors Rokan/ProbeShots.swift. Section hooks own the ready marker for their own pages.
use super::*;
use ShotPage::*;
use rokan_app::backend::mock::MockAgentMode;
const HOST: &str = "5c020000-0000-4000-8000-000000000000";
const MAC: &str = "5c020000-0000-4000-8000-00000000000c";
fn security(name: &str) -> bool {
    name.starts_with("manage-security") && !name.starts_with("manage-security-site")
}
pub(crate) fn setup(page: ShotPage, shell: &Entity<Shell>, w: &mut Window, cx: &mut App) {
    let root = shell.read(cx).store.read(cx);
    let store = root.features.manage.clone();
    let host = match page {
        ManageMac => MAC,
        ManagePluginsRedis
        | ManagePluginsStopped
        | ManagePluginsMemory
        | ManagePluginsAccess
        | ManagePluginsUpdate
        | ManagePluginsRefused
        | ManagePluginsUpdateFailed
        | ManagePluginsUninstallFailed
        | ManagePluginsForce
        | ManageFirewalld
        | ManageSecurityZone
        | ManageSecurityOldFirewall => "5c020000-0000-4000-8000-000000000004",
        ManagePluginsInstallFailed | ManageFirewallAbsent => "5c020000-0000-4000-8000-000000000006",
        _ => HOST,
    };
    if page == ManageStates {
        root.core().mock_agent(host.into(), MockAgentMode::Denied);
    }
    let empty = matches!(page, ManageEmpty | ManageUnselected);
    if !empty {
        root.core().sessions().connect(host.into());
    }
    store.update(cx, |s, cx| {
        s.sample_time = Some(1_795_932_120);
        s.model.set_sample_time(s.sample_time);
        if !empty {
            s.jump(
                host.into(),
                match page {
                    ManageCron | ManageCronEdit => ManageSection::Cron,
                    ManageCerts
                    | ManageCertRenewed
                    | ManageSitesCertUpload
                    | ManageSitesCertReplace
                    | ManageCertIssueDetail
                    | ManageCertIssueCloudDetail
                    | ManageCertIssueManualDetail
                    | ManageCertIssueRenewFailed
                    | ManageCertIssueEarly
                    | ManageCertIssueReplace
                    | ManageCertIssueDeployDetail => ManageSection::Certs,
                    ManageLogs => ManageSection::Logs,
                    ManageSecurityRules
                    | ManageSecurityPolicy
                    | ManageSecurityZone
                    | ManageSecurityOutbound
                    | ManageSecurityOldFirewall
                    | ManageSecurityPing => ManageSection::Firewall,
                    _ if page.name().starts_with("manage-firewall") => ManageSection::Firewall,
                    _ if security(page.name()) => ManageSection::Security,
                    _ => ManageSection::Services,
                },
                cx,
            )
        }
    });
    shell.update(cx, |s, cx| s.show(Some(AppPage::Manage), w, cx));
    if page == ManageRail {
        shell.read(cx).dock().unwrap().clone().update(cx, |d, cx| d.toggle(Dock::Leading, w, cx))
    }
}
pub(crate) fn ready(m: &ManageStore) -> bool {
    m.snapshot.status == ManageStatus::Available
        && m.model.settled()
        && m.count(ManageSection::Services) == Some(14)
        && m.count(ManageSection::Cron) == Some(12)
}
pub fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    let name = page.name();
    type Handler = fn(ShotPage, Entity<Shell>, &mut Window, &mut App);
    let dispatch: Option<Handler> = match page {
        Manage | ManageStates | ManageMac | ManageRail | ManageEmpty | ManageUnselected => None,
        _ if name.starts_with("manage-plugins") => Some(plugins::shot),
        ManageCron | ManageCronEdit => Some(cron::shot),
        ManageLogs => Some(logs::shot),
        ManageConfirmSSH => Some(services::shot),
        ManageSecurityRules | ManageSecurityPolicy | ManageSecurityZone | ManageSecurityOutbound | ManageSecurityOldFirewall | ManageSecurityPing => {
            Some(firewall::shot)
        }
        _ if security(name) => Some(security::shot),
        _ if name.starts_with("manage-firewall") => Some(firewall::shot),
        _ if name.starts_with("manage-site-stats") => Some(stats::shot),
        ManageCertIssueDetail
        | ManageCertIssueCloudDetail
        | ManageCertIssueManualDetail
        | ManageCertIssueRenewFailed
        | ManageCertIssueEarly
        | ManageCertIssueReplace
        | ManageCertIssueDeployDetail => Some(certs::shot),
        ManageSecuritySite
        | ManageSecuritySiteCustom
        | ManageSecuritySiteDirect
        | ManageSecuritySiteMissing
        | ManageSecuritySitePending
        | ManageSitesConfig => Some(sites::shot),
        ManageCertIssueSiteForm | ManageCertIssueSiteMenu => Some(site_form::shot),
        _ if name.starts_with("manage-cert-issue") => Some(issue::shot),
        _ if name.starts_with("manage-cert") => Some(certs::shot),
        _ if name.starts_with("manage-sites-cert") => Some(upload::shot),
        ManageSitesForm | ManageSitesStatic | ManageSitesRedirect => Some(site_form::shot),
        _ => Some(sites::shot),
    };
    if let Some(shot) = dispatch {
        return shot(page, shell, w, cx);
    }
    setup(page, &shell, w, cx);
    let root = shell.read(cx).store.clone();
    let motion = root.read(cx).theme().motion;
    let core = root.read(cx).core().clone();
    w.spawn(cx, async move |cx| {
        let mut installed = false;
        for _ in 0..1200 {
            let Ok((done, install)) = cx.update(|_, cx| {
                let r = root.read(cx);
                let m = r.features.manage.read(cx);
                let loaded = match page {
                    ManageEmpty | ManageUnselected => r.boot().page == AppPage::Manage,
                    ManageStates => m.snapshot.empty.as_ref().is_some_and(|e| e.locked),
                    ManageMac => m.count(ManageSection::Cron) == Some(2) && m.cron.pane.job.is_some() && m.model.settled(),
                    _ => ready(m) && m.services.pane.detail.is_some(),
                };
                (
                    loaded,
                    page == ManageMac && !installed && m.snapshot.system == ManageSystem::Mac && m.snapshot.status == ManageStatus::NotInstalled,
                )
            }) else {
                return;
            };
            if done {
                let _ = cx.update(|w, _| page.after_transition(motion, w));
                return;
            }
            if install {
                if core.monitor().install_agent(MAC.into()).await.is_err() {
                    return;
                }
                installed = true;
            }
            cx.background_executor().timer(Duration::from_millis(10)).await;
        }
    })
    .detach()
}

pub(super) fn section(
    page: ShotPage,
    shell: Entity<Shell>,
    w: &mut Window,
    cx: &mut App,
    mut prepare: impl FnMut(&mut ManageStore, bool, &mut Context<ManageStore>) -> bool + 'static,
) {
    setup(page, &shell, w, cx);
    let root = shell.read(cx).store.read(cx);
    let motion = root.theme().motion;
    let store = root.features.manage.clone();
    w.spawn(cx, async move |cx| {
        for _ in 0..1200 {
            let Ok(done) = cx.update(|w, cx| {
                let attached = shell.read(cx).sheet.is_some();
                let done = store.update(cx, |m, cx| ready(m) && prepare(m, attached, cx));
                if done {
                    page.after_transition(motion, w)
                }
                done
            }) else {
                return;
            };
            if done {
                return;
            }
            cx.background_executor().timer(Duration::from_millis(10)).await;
        }
    })
    .detach()
}
