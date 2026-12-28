//! Mirrors Rokan/ProbeShots.swift. Feed only connected, measured panes and wait
//! for the new generation to show the entire reference line before opening menus.
//! GPUI runs frame callbacks before drawing. Refresh the prepared frame and announce it on the next callback.
//! The shot tests capture stdout in the test harness so a missing or repeated marker fails even if the view mounts.
//! Single-window capture excludes GPUI's native popup windows, so every shot keeps its popups inside the window.
//! `shot_tests!` gives every page its own test and child process. A management page waits about 2 s of real time
//! because the monitor's 1 s ticks open the link, then sample, then probe the agent, so serial page loops would take minutes.
//! The tray shots first wait for their pins' monitor readings with a budget of those three ticks plus 5 s, without moving
//! the shot clock, and only then for the shot itself under the flat 5 s: the ticks run in real time, so a loaded run
//! stretches them, while every other wait stays bound to the flat limit.
use crate::shell::Shell;
use gpui_kit::{App, AsyncWindowContext, Entity, Window};
use rokan_app::theme::MotionTokens;
#[cfg(test)]
use rokan_app::{app::AppPage, backend::mock::MockScenario};
macro_rules! pages {
    ($($page:ident $name:literal $scenario:literal,)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ShotPage {
            $($page,)+
        }
        const PAGES: &[(&str, ShotPage, &str)] = &[$(($name, ShotPage::$page, $scenario),)+];
    };
}
pages! {
    Welcome "welcome" "first-run",
    WelcomeEmpty "welcome-empty" "welcome-empty",
    KeyStoreUnavailable "keystore-unavailable" "keystore-unavailable",
    Overview "overview" "overview",
    Tray "tray" "overview",
    Pinned "pinned" "showcase",
    SettingsTray "settings-tray" "showcase",
    TooltipTopbar "tooltip-topbar" "overview",
    OverviewNarrow "overview-narrow" "overview",
    OverviewCollapsed "overview-collapsed" "overview",
    Columns "columns" "overview",
    SidebarHostMenu "sidebar-host-menu" "overview",
    TooltipHostCell "tooltip-host-cell" "overview",
    BatchResults "batch-results" "showcase",
    Lock "lock" "locked",
    SettingsSecurity "settings-security" "showcase",
    SettingsKeys "settings-keys" "showcase",
    SettingsKnownHosts "settings-known-hosts" "showcase",
    Import "import" "showcase",
    Settings "settings" "showcase",
    SettingsTerminal "settings-terminal" "showcase",
    SettingsShortcuts "settings-shortcuts" "showcase",
    SettingsAbout "settings-about" "showcase",
    SettingsAboutAvailable "settings-about-available" "showcase",
    SettingsAboutDownloading "settings-about-downloading" "showcase",
    SettingsAboutFailed "settings-about-failed" "showcase",
    SettingsAboutComponents "settings-about-components" "showcase",
    SettingsAboutComponentsFailed "settings-about-components-failed" "showcase",
    SettingsAboutComponentsMissing "settings-about-components-missing" "showcase",
    UpdateAvailable "update-available" "showcase",
    UpdateDownloading "update-downloading" "showcase",
    UpdateNarrow "update-narrow" "showcase",
    UpdateHidden "update-hidden" "showcase",
    QuickCommands "quick-commands" "showcase",
    Terminal "terminal" "overview",
    SplitMenu "split-menu" "overview",
    TabMenu "tab-menu" "overview",
    CommandBarMenu "command-bar-menu" "overview",
    TooltipTerminalTab "tooltip-terminal-tab" "overview",
    FilesPermissions "files-permissions" "overview",
    SearchFiles "search-files" "showcase",
    Document "document" "showcase",
    DocumentFind "document-find" "showcase",
    DocumentChanged "document-changed" "showcase",
    DocumentLarge "document-large" "showcase",
    DocumentBinary "document-binary" "showcase",
    DocumentClose "document-close" "showcase",
    DocumentLocked "document-locked" "showcase",
    Transfers "transfers" "overview",
    TransfersPopover "transfers-popover" "overview",
    TransferDetail "transfer-detail" "overview",
    MonitorLocal "monitor-local" "showcase",
    Widgets "widgets" "showcase",
    AgentStates "agent-states" "management",
    SudoPrompt "sudo-prompt" "management",
    AgentUninstall "agent-uninstall" "management",
    SystemConfig "system-config" "showcase",
    ProcessBars "process-bars" "overview",
    BenchConfirm "bench-confirm" "management",
    BenchResult "bench-result" "management",
    BenchCompare "bench-compare" "management",
    RouteOut "route-out" "management",
    RouteBack "route-back" "management",
    RouteServers "route-servers" "management",
    RouteProxy "route-proxy" "management",
    RouteSilent "route-silent" "management",
    RouteOffline "route-offline" "management",
    RouteAgent "route-agent" "management",
    RouteNarrow "route-narrow" "management",
    Costs "costs" "overview",
    CostsUnrecorded "costs-unrecorded" "overview",
    CostsAdd "costs-add" "overview",
    CostsFormHost "costs-form-host" "overview",
    CostsFormUsage "costs-form-usage" "overview",
    CostsFormCustom "costs-form-custom" "overview",
    CostsFormRenew "costs-form-renew" "overview",
    CostsFormDomain "costs-form-domain" "overview",
    CostsFormDelete "costs-form-delete" "overview",
    CostsCalendar "costs-calendar" "overview",
    CostsHostsMenu "costs-hosts-menu" "overview",
    CostsEmpty "costs-empty" "overview",
    CostsFailed "costs-failed" "overview",
    CostsManual "costs-manual" "overview",
    CostsOffline "costs-offline" "overview",
    CostsUnpublished "costs-unpublished" "overview",
    CostsMissing "costs-missing" "overview",
    CostsGrace "costs-grace" "overview",
    CostsRedemption "costs-redemption" "overview",
    CostsPinned "costs-pinned" "overview",
    CostsNarrow "costs-narrow" "overview",
    OverviewCosts "overview-costs" "overview",
    OverviewCostsNone "overview-costs-none" "overview",
    SettingsCosts "settings-costs" "overview",
    Plugins "plugins" "overview",
    PluginsLocal "plugins-local" "overview",
    PluginsInstall "plugins-install" "overview",
    PluginsRunning "plugins-running" "overview",
    PluginsUpdate "plugins-update" "overview",
    PluginsFile "plugins-file" "overview",
    PluginsReader "plugins-reader" "overview",
    PluginsRefused "plugins-refused" "overview",
    PluginsRefusals "plugins-refusals" "overview",
    PluginsSystems "plugins-systems" "overview",
    PluginsFailures "plugins-failures" "overview",
    PluginsRemove "plugins-remove" "overview",
    PluginsNarrow "plugins-narrow" "overview",
    PluginsNarrowInstall "plugins-narrow-install" "overview",
    PluginsNarrowReader "plugins-narrow-reader" "overview",
    PluginsThemes "plugins-themes" "overview",
    PluginsCommands "plugins-commands" "overview",
    PluginsCatppuccin "plugins-catppuccin" "overview",
    LatencyPanel "latency-panel" "overview",
    LatencyPanelHover "latency-panel-hover" "overview",
    LatencyPanelGap "latency-panel-gap" "overview",
    LatencyPanelQuarter "latency-panel-quarter" "overview",
    LatencyStatesEmpty "latency-states-empty" "overview",
    LatencyStatesAbsent "latency-states-absent" "overview",
    LatencyStatesOld "latency-states-old" "overview",
    LatencyStatesSilent "latency-states-silent" "overview",
    LatencyStatesUnresolved "latency-states-unresolved" "overview",
    LatencyStatesAlerts "latency-states-alerts" "overview",
    LatencyStatesFull "latency-states-full" "overview",
    LatencyStatesConflict "latency-states-conflict" "overview",
    LatencyStatesActivity "latency-states-activity" "overview",
    LatencyForm "latency-form" "overview",
    LatencyFormMenu "latency-form-menu" "overview",
    LatencyFormAddress "latency-form-address" "overview",
    LatencyFormSsh "latency-form-ssh" "overview",
    LatencyFormErrors "latency-form-errors" "overview",
    LatencyFormEdit "latency-form-edit" "overview",
    LatencyFormDelete "latency-form-delete" "overview",
    LatencyMatrix "latency-matrix" "overview",
    LatencyMatrixCard "latency-matrix-card" "overview",
    LatencyMatrixMenu "latency-matrix-menu" "overview",
    LatencyMatrixEmpty "latency-matrix-empty" "overview",
    LatencyMatrixMany "latency-matrix-many" "overview",
    LatencyMatrixNarrow "latency-matrix-narrow" "overview",
    LatencyMutual "latency-mutual" "overview",
    LatencyMutualAgent "latency-mutual-agent" "overview",
    LatencyWidget "latency-widget" "overview",
    LatencyWidgetTarget "latency-widget-target" "overview",
    LatencyWidgetMenu "latency-widget-menu" "overview",
    TunnelForm "tunnel-form" "overview",
    TunnelFormService "tunnel-form-states-service" "overview",
    TunnelFormWay "tunnel-form-states-way" "overview",
    TunnelFormErrors "tunnel-form-states-errors" "overview",
    TunnelFormUdp "tunnel-form-states-udp" "overview",
    TunnelFormPrivate "tunnel-form-states-private" "overview",
    TunnelFormPlain "tunnel-form-states-plain" "overview",
    TunnelFormWireguard "tunnel-form-states-wireguard" "overview",
    TunnelFormStanding "tunnel-form-states-standing" "overview",
    TunnelFormWireguardStanding "tunnel-form-states-wireguard-standing" "overview",
    TunnelFormOffline "tunnel-form-states-offline" "overview",
    TunnelFormAbsent "tunnel-form-states-absent" "overview",
    TunnelFormOutdated "tunnel-form-states-outdated" "overview",
    TunnelFormAddress "tunnel-form-states-address" "overview",
    TunnelFormNarrow "tunnel-form-states-narrow" "overview",
    TunnelConfirm "tunnel-confirm" "overview",
    TunnelConfirmReverse "tunnel-confirm-reverse" "overview",
    TunnelConfirmWireguard "tunnel-confirm-wireguard" "overview",
    TunnelConfirmRunning "tunnel-confirm-running" "overview",
    TunnelConfirmWaiting "tunnel-confirm-waiting" "overview",
    TunnelConfirmInstalling "tunnel-confirm-installing" "overview",
    TunnelConfirmSlow "tunnel-confirm-slow" "overview",
    TunnelConfirmFailed "tunnel-confirm-failed" "overview",
    TunnelConfirmInstallFailed "tunnel-confirm-install-failed" "overview",
    TunnelConfirmDone "tunnel-confirm-done" "overview",
    TunnelList "tunnel-list" "overview",
    TunnelListFirewall "tunnel-list-firewall" "overview",
    TunnelListWireguard "tunnel-list-wireguard" "overview",
    TunnelStatesConnecting "tunnel-states-connecting" "overview",
    TunnelStatesUnreachable "tunnel-states-unreachable" "overview",
    TunnelStatesDiffers "tunnel-states-differs" "overview",
    TunnelStatesService "tunnel-states-service" "overview",
    TunnelStatesLimit "tunnel-states-limit" "overview",
    TunnelStatesWireguardUnreachable "tunnel-states-wireguard-unreachable" "overview",
    TunnelStatesWireguardDown "tunnel-states-wireguard-down" "overview",
    TunnelStatesWireguardDiffers "tunnel-states-wireguard-differs" "overview",
    TunnelStatesWireguardForwardless "tunnel-states-wireguard-forwardless" "overview",
    TunnelStatesTarget "tunnel-states-target" "overview",
    TunnelStatesOrphaned "tunnel-states-orphaned" "overview",
    TunnelStatesReapply "tunnel-states-reapply" "overview",
    TunnelStatesDelete "tunnel-states-delete" "overview",
    TunnelStatesPart "tunnel-states-part" "overview",
    TunnelStatesUninstall "tunnel-states-uninstall" "overview",
    Topology "topology" "overview",
    TopologyFaults "topology-faults" "overview",
    TopologyEmpty "topology-empty" "overview",
    TopologyMany "topology-many" "overview",
    TopologyHost "topology-host" "overview",
    Containers "containers" "showcase",
    ContainerImages "container-images" "showcase",
    ContainerVolumes "container-volumes" "showcase",
    ContainerLogs "container-logs" "showcase",
    ContainerRun "container-run" "showcase",
    ContainerStates "container-states" "showcase",
    ManageEmpty "manage-empty" "welcome-empty",
    ManageUnselected "manage-unselected" "populated",
    ManageSecurity "manage-security" "management",
    ManageSecurityMissing "manage-security-missing" "management",
    ManageSecurityInstalling "manage-security-installing" "management",
    ManageSecurityEpel "manage-security-epel" "management",
    ManageSecurityConfirmEpel "manage-security-confirm-epel" "management",
    ManageSecurityRhel "manage-security-rhel" "management",
    ManageSecurityOld "manage-security-old" "management",
    ManageSecurityStopped "manage-security-stopped" "management",
    ManageSecurityAdded "manage-security-added" "management",
    ManageSecurityRemove "manage-security-remove" "management",
    ManageSecurityBan "manage-security-ban" "management",
    ManageSecurityRefused "manage-security-refused" "management",
    ManageSecurityJail "manage-security-jail" "management",
    ManageSecuritySsh "manage-security-ssh" "management",
    ManageSecuritySocket "manage-security-socket" "management",
    ManageSecurityPassword "manage-security-password" "management",
    ManageSecurityKey "manage-security-key" "management",
    ManageSecurityRoot "manage-security-root" "management",
    ManageSecurityVerifying "manage-security-verifying" "management",
    ManageSecuritySwitch "manage-security-switch" "management",
    ManageSecurityClose "manage-security-close" "management",
    ManageSecurityOverride "manage-security-override" "management",
    ManageSecurityReverted "manage-security-reverted" "management",
    ManageSecurityLogins "manage-security-logins" "management",
    ManageSecurityTruncated "manage-security-truncated" "management",
    ManageSecurityLoading "manage-security-loading" "management",
    ManageSecurityEmpty "manage-security-empty" "management",
    ManageSecurityRules "manage-security-rules" "management",
    ManageSecurityPolicy "manage-security-policy" "management",
    ManageSecurityZone "manage-security-zone" "management",
    ManageSecurityOutbound "manage-security-outbound" "management",
    ManageSecurityOldFirewall "manage-security-old-firewall" "management",
    ManageSecurityPing "manage-security-ping" "management",
    ManageSecuritySite "manage-security-site" "management",
    ManageSecuritySiteCustom "manage-security-site-custom" "management",
    ManageSecuritySiteDirect "manage-security-site-direct" "management",
    ManageSecuritySiteMissing "manage-security-site-missing" "management",
    ManageSecuritySitePending "manage-security-site-pending" "management",
    ManageFirewall "manage-firewall" "management",
    ManageFirewallAdd "manage-firewall-add" "management",
    ManageFirewallEdit "manage-firewall-edit" "management",
    ManageFirewallReverted "manage-firewall-reverted" "management",
    ManageFirewalld "manage-firewalld" "management",
    ManageInstallStale "manage-install-stale" "management",
    ManageUpgradeConfirm "manage-upgrade-confirm" "management",
    ManageIncludeConfirm "manage-include-confirm" "management",
    ManageIncludeManual "manage-include-manual" "management",
    ManageFirewallAbsent "manage-firewall-absent" "management",
    ManagePackageVersion "manage-package-version" "management",
    ManageSiteStats "manage-site-stats" "management",
    ManageSiteStatsErrors "manage-site-stats-errors" "management",
    ManageSiteStatsEmpty "manage-site-stats-empty" "management",
    ManagePlugins "manage-plugins" "overview",
    ManagePluginsEmpty "manage-plugins-empty" "overview",
    ManagePluginsPage "manage-plugins-page" "management",
    ManagePluginsRedis "manage-plugins-redis" "management",
    ManagePluginsStopped "manage-plugins-stopped" "management",
    ManagePluginsDelete "manage-plugins-delete" "management",
    ManagePluginsMemory "manage-plugins-memory" "management",
    ManagePluginsAccess "manage-plugins-access" "management",
    ManagePluginsFieldError "manage-plugins-field-error" "management",
    ManagePluginsRefusedForm "manage-plugins-refused-form" "management",
    ManagePluginsRunning "manage-plugins-running" "management",
    ManagePluginsScript "manage-plugins-script" "management",
    ManagePluginsDone "manage-plugins-done" "management",
    ManagePluginsInstallFailed "manage-plugins-install-failed" "management",
    ManagePluginsUpdateFailed "manage-plugins-update-failed" "management",
    ManagePluginsUninstallFailed "manage-plugins-uninstall-failed" "management",
    ManagePluginsDamaged "manage-plugins-damaged" "management",
    ManagePluginsUninstall "manage-plugins-uninstall" "management",
    ManagePluginsUninstallData "manage-plugins-uninstall-data" "management",
    ManagePluginsForce "manage-plugins-force" "management",
    ManagePluginsNarrowPage "manage-plugins-narrow-page" "management",
    ManagePluginsNarrowForm "manage-plugins-narrow-form" "management",
    ManagePluginsNarrowTask "manage-plugins-narrow-task" "management",
    ManageSites "manage-sites" "management",
    ManageSitesManual "manage-sites-manual" "management",
    ManageSitesForm "manage-sites-form" "management",
    ManageSitesStatic "manage-sites-static" "management",
    ManageSitesRedirect "manage-sites-redirect" "management",
    ManageSitesConfig "manage-sites-config" "management",
    ManageSitesRejected "manage-sites-rejected" "management",
    ManageSitesHistory "manage-sites-history" "management",
    ManageSitesDisable "manage-sites-disable" "management",
    ManageSitesDelete "manage-sites-delete" "management",
    ManageSitesEdited "manage-sites-edited" "management",
    ManageSitesMissing "manage-sites-missing" "management",
    ManageSitesAbsent "manage-sites-absent" "management",
    ManageSitesUnsupported "manage-sites-unsupported" "management",
    ManageSitesInstalling "manage-sites-installing" "management",
    ManageSitesSlow "manage-sites-slow" "management",
    ManageSitesInstalled "manage-sites-installed" "management",
    ManageSitesFailed "manage-sites-failed" "management",
    ManageSitesUnmanaged "manage-sites-unmanaged" "management",
    ManageSitesNoDirectory "manage-sites-no-directory" "management",
    ManageSitesIncomplete "manage-sites-incomplete" "management",
    ManageSitesBroken "manage-sites-broken" "management",
    ManageSitesStopped "manage-sites-stopped" "management",
    ManageSitesRestored "manage-sites-restored" "management",
    ManageSitesRestoreFailed "manage-sites-restore-failed" "management",
    ManageSitesFirewall "manage-sites-firewall" "management",
    ManageSitesSelinux "manage-sites-selinux" "management",
    ManageSitesUnloaded "manage-sites-unloaded" "management",
    ManageSitesCertUpload "manage-sites-cert-upload" "management",
    ManageSitesCertReplace "manage-sites-cert-replace" "management",
    ManageCertIssue "manage-cert-issue" "management",
    ManageCertIssueCloudflare "manage-cert-issue-cloudflare" "management",
    ManageCertIssueManual "manage-cert-issue-manual" "management",
    ManageCertIssueProgress "manage-cert-issue-progress" "management",
    ManageCertIssueWaiting "manage-cert-issue-waiting" "management",
    ManageCertIssuePending "manage-cert-issue-pending" "management",
    ManageCertIssueCloudProgress "manage-cert-issue-cloud-progress" "management",
    ManageCertIssueDone "manage-cert-issue-done" "management",
    ManageCertIssueManualDone "manage-cert-issue-manual-done" "management",
    ManageCertIssueStaging "manage-cert-issue-staging" "management",
    ManageCertIssueUndeployed "manage-cert-issue-undeployed" "management",
    ManageCertIssueRedirect "manage-cert-issue-redirect" "management",
    ManageCertIssueMissing "manage-cert-issue-missing" "management",
    ManageCertIssueAuthorization "manage-cert-issue-authorization" "management",
    ManageCertIssueLimit "manage-cert-issue-limit" "management",
    ManageCertIssueTimeout "manage-cert-issue-timeout" "management",
    ManageCertIssueDetail "manage-cert-issue-detail" "management",
    ManageCertIssueCloudDetail "manage-cert-issue-cloud-detail" "management",
    ManageCertIssueManualDetail "manage-cert-issue-manual-detail" "management",
    ManageCertIssueRenewFailed "manage-cert-issue-renew-failed" "management",
    ManageCertIssueEarly "manage-cert-issue-early" "management",
    ManageCertIssueReplace "manage-cert-issue-replace" "management",
    ManageCertIssueDeployDetail "manage-cert-issue-deploy-detail" "management",
    ManageCertIssueSiteForm "manage-cert-issue-site-form" "management",
    ManageCertIssueSiteMenu "manage-cert-issue-site-menu" "management",
    ManageCertIssueSiteProgress "manage-cert-issue-site-progress" "management",
    ManageCertIssueSiteDone "manage-cert-issue-site-done" "management",
    ManageCertIssueSiteFailed "manage-cert-issue-site-failed" "management",
    ManageCertIssueSiteConflict "manage-cert-issue-site-conflict" "management",
    ManageCertIssueSiteResume "manage-cert-issue-site-resume" "management",
    ManageCerts "manage-certs" "management",
    ManageCertRenewed "manage-cert-renewed" "management",
    ManageMac "manage-mac" "management",
    Manage "manage" "management",
    ManageRail "manage-rail" "management",
    ManageCron "manage-cron" "management",
    ManageCronEdit "manage-cron-edit" "management",
    ManageLogs "manage-logs" "management",
    ManageStates "manage-states" "management",
    ManageConfirmSSH "manage-confirm-ssh" "management",
    Forwards "forwards" "showcase",
    Editor "editor" "showcase",
    EditorAdvanced "editor-advanced" "showcase",
    WinSetup "win-setup" "overview",
    WinSetupFilled "win-setup-filled" "overview",
    WinSetupError "win-setup-error" "overview",
    Desktops "desktops" "overview",
    DesktopsStates "desktops-states" "overview",
    DesktopsMany "desktops-many" "overview",
    DesktopsOnly "desktops-only" "overview",
    DesktopsInspectorClosed "desktops-inspector-closed" "overview",
    DesktopsNarrow "desktops-narrow" "overview",
    DesktopsStatesMore "desktops-states-more" "overview",
    DesktopsHover "desktops-hover" "overview",
    DesktopsInstalling "desktops-installing" "overview",
    DesktopsMenu "desktops-menu" "overview",
    DesktopsColumns "desktops-columns" "overview",
    DesktopsAsRows "desktops-as-rows" "overview",
    DesktopsCollapsed "desktops-collapsed" "overview",
    WinSetupEntry "win-setup-entry" "overview",
    WinSetupAny "win-setup-any" "overview",
    WinSetupBusy "win-setup-busy" "overview",
    WinSetupUnreachable "win-setup-unreachable" "overview",
    WinSetupMismatch "win-setup-mismatch" "overview",
    WindowsAgentStates "windows-agent-states" "overview",
    WindowsAgentUninstall "windows-agent-uninstall" "overview",
    FilesWindows "files-windows" "overview",
    ManageWindows "manage-windows" "overview",
    ProcessesWindowsMenu "processes-windows-menu" "overview",
    AccountSignedOut "account-signed-out" "showcase",
    AccountSignedIn "account-signed-in" "showcase",
    AccountStates "account-states" "showcase",
    AddDevice "add-device" "showcase",
    CloudRestore "cloud-restore" "showcase",
    RecoveryReminder "recovery-reminder" "showcase",
    AiKeys "ai-keys" "showcase",
    AiSecrets "ai-secrets" "showcase",
    AiSecretEdit "ai-secret-edit" "showcase",
    AiSecretImported "ai-secret-imported" "showcase",
    AiCalls "ai-calls" "showcase",
    AiClients "ai-clients" "showcase",
    AiKeyCreated "ai-key-created" "showcase",
    AiKeyDesktop "ai-key-desktop" "showcase",
    AiKeyDesktopReadOnly "ai-key-desktop-read-only" "showcase",
    AiKeyDesktopDetail "ai-key-desktop-detail" "showcase",
    AiCallsDesktop "ai-calls-desktop" "showcase",
    HostDesktopAccess "host-desktop-access" "overview",
    HostDesktopStopped "host-desktop-stopped" "overview",
}
#[cfg(test)]
#[derive(Default)]
struct ShotReady(bool);
#[cfg(test)]
impl gpui_kit::Global for ShotReady {}

#[cfg(test)]
pub(crate) fn wait_ready(window: &mut gpui_kit::VisualTestContext) {
    crate::bridge::poll_until(|| {
        window.executor().advance_clock(std::time::Duration::from_millis(16));
        crate::bridge::draw(window);
        window.update(|w, cx| {
            w.simulate_next_frame(cx);
            cx.default_global::<ShotReady>().0
        })
    });
}
#[cfg(test)]
pub(crate) fn is_ready(cx: &mut gpui_kit::TestAppContext) -> bool {
    cx.update(|cx| cx.default_global::<ShotReady>().0)
}

impl ShotPage {
    pub(crate) fn name(self) -> &'static str {
        PAGES.iter().find(|p| p.1 == self).unwrap().0
    }
    fn line(self) -> String {
        let name = self.name();
        match name.starts_with("document") {
            true => format!("SHOT {name} ready {}", crate::document::shot::title(self)),
            false => format!("SHOT {name} ready"),
        }
    }
    pub(crate) fn ready(self, window: &Window) {
        window.on_next_frame(move |w, _| {
            w.refresh();
            w.on_next_frame(move |_, _cx| {
                println!("{}", self.line());
                #[cfg(test)]
                {
                    _cx.default_global::<ShotReady>().0 = true;
                }
            });
        });
    }
    pub(crate) fn after_transition(self, motion: MotionTokens, window: &Window) {
        let duration = motion.page.max(motion.appear_opacity).max(motion.appear_transform).max(motion.reduced_fade);
        window.on_next_frame(move |w, cx| {
            w.spawn(cx, async move |cx| {
                cx.background_executor().timer(std::time::Duration::from_secs_f64(duration)).await;
                let _ = cx.update(|w, _| self.ready(w));
            })
            .detach();
        });
    }
    /// Takes `step` every 10 ms until it finds the page shown, or `false` once the budget is spent or the window is gone.
    pub(crate) async fn poll(self, cx: &mut AsyncWindowContext, mut step: impl FnMut(&mut Window, &mut App) -> bool) -> bool {
        for _ in 0..1500 {
            match cx.update(&mut step) {
                Ok(true) => return true,
                Ok(false) => cx.background_executor().timer(std::time::Duration::from_millis(10)).await,
                Err(_) => return false,
            }
        }
        eprintln!("SHOT {}: timed out", self.name());
        false
    }
    pub(crate) async fn wait(self, cx: &mut AsyncWindowContext, mut step: impl FnMut(&mut Window, &mut App) -> bool) {
        self.poll(cx, |w, cx| {
            let done = step(w, cx);
            if done {
                let shell = crate::sheet::root(w, cx).unwrap();
                self.after_transition(shell.read(cx).store.read(cx).theme().motion, w)
            }
            done
        })
        .await;
    }

    pub fn parse(name: &str) -> Option<Self> {
        PAGES.iter().find(|p| p.0 == name).map(|p| p.1)
    }
}
pub fn scenario(page: ShotPage) -> &'static str {
    PAGES.iter().find(|p| p.1 == page).unwrap().2
}
pub fn prepare(page: ShotPage, shell: Entity<Shell>, window: &mut Window, cx: &mut App) {
    gpui_kit::base::set_popups_beyond_window(false, cx);
    #[cfg(test)]
    {
        cx.default_global::<ShotReady>().0 = false;
    }
    match page {
        ShotPage::FilesPermissions | ShotPage::SearchFiles => crate::files::shot::prepare(page, shell, window, cx),
        ShotPage::Transfers | ShotPage::TransfersPopover | ShotPage::TransferDetail => crate::transfers::shot::prepare(page, shell, window, cx),
        ShotPage::MonitorLocal | ShotPage::Widgets | ShotPage::AgentStates | ShotPage::SudoPrompt | ShotPage::AgentUninstall | ShotPage::SystemConfig => {
            crate::monitor::shot::prepare(page, shell, window, cx)
        }
        ShotPage::ProcessBars => crate::processes::shot::prepare(page, shell, window, cx),
        ShotPage::BenchConfirm | ShotPage::BenchResult | ShotPage::BenchCompare => crate::bench::shot::prepare(page, shell, window, cx),
        p if p.name().starts_with("document") => crate::document::shot::prepare(page, shell, window, cx),
        p if p.name().starts_with("latency-") => crate::latency::shot::prepare(page, shell, window, cx),
        p if p.name().starts_with("tunnel-") => crate::tunnels::shot::prepare(page, shell, window, cx),
        p if p.name().starts_with("topology") => crate::topology::shot::prepare(page, shell, window, cx),
        p if p.name().split('-').any(|part| part == "costs") => crate::costs::shot::prepare(page, shell, window, cx),
        ShotPage::ManagePlugins | ShotPage::ManagePluginsEmpty => crate::plugins::shot::prepare(page, shell, window, cx),
        p if p.name().starts_with("plugins") => crate::plugins::shot::prepare(page, shell, window, cx),
        p if p.name().starts_with("route-") => crate::route::shot::prepare(page, shell, window, cx),
        ShotPage::Containers
        | ShotPage::ContainerImages
        | ShotPage::ContainerVolumes
        | ShotPage::ContainerLogs
        | ShotPage::ContainerRun
        | ShotPage::ContainerStates => crate::containers::shot::prepare(page, shell, window, cx),
        p if p.name().contains("windows") => crate::monitor::windows_shot::prepare(page, shell, window, cx),
        p if p.name().starts_with("manage") => crate::manage::shot::prepare(page, shell, window, cx),
        ShotPage::Forwards => crate::forwards::shot::prepare(page, shell, window, cx),
        p if p.name().starts_with("desktops") || p.name().starts_with("host-desktop") => crate::overview::desktops_shot::prepare(page, shell, window, cx),
        ShotPage::Editor | ShotPage::EditorAdvanced => crate::editor::shot::prepare(page, shell, window, cx),
        p if p.name().starts_with("win-setup") => crate::editor::shot::prepare(page, shell, window, cx),
        ShotPage::AccountSignedOut
        | ShotPage::AccountSignedIn
        | ShotPage::AccountStates
        | ShotPage::AddDevice
        | ShotPage::CloudRestore
        | ShotPage::RecoveryReminder => crate::cloud::shot::prepare(page, shell, window, cx),
        ShotPage::AiKeys
        | ShotPage::AiSecrets
        | ShotPage::AiSecretEdit
        | ShotPage::AiSecretImported
        | ShotPage::AiCalls
        | ShotPage::AiClients
        | ShotPage::AiKeyCreated
        | ShotPage::AiKeyDesktop
        | ShotPage::AiKeyDesktopReadOnly
        | ShotPage::AiKeyDesktopDetail
        | ShotPage::AiCallsDesktop => crate::ai::shot::prepare(page, shell, window, cx),
        ShotPage::SettingsAbout
        | ShotPage::SettingsAboutAvailable
        | ShotPage::SettingsAboutDownloading
        | ShotPage::SettingsAboutFailed
        | ShotPage::SettingsAboutComponents
        | ShotPage::SettingsAboutComponentsFailed
        | ShotPage::SettingsAboutComponentsMissing => crate::settings::about::prepare(page, shell, window, cx),
        ShotPage::UpdateAvailable | ShotPage::UpdateDownloading | ShotPage::UpdateNarrow | ShotPage::UpdateHidden => {
            crate::top_bar::prepare(page, shell, window, cx)
        }
        _ => prepare_existing(page, shell, window, cx),
    }
}
fn overview_readings(s: &crate::bridge::Store, cx: &App) -> bool {
    let usage = &s.features.monitor.read(cx).usage;
    usage
        .values()
        .filter(|u| u.cpu.is_some() && u.memory.is_some() && u.disk.is_some() && !u.network_text.is_empty())
        .count()
        >= s.hosts().connected as usize
}

pub(crate) fn prepare_existing(page: ShotPage, shell: Entity<Shell>, window: &mut Window, cx: &mut App) {
    let name = page.name();
    let store = shell.read(cx).store.clone();
    let core = store.read(cx).core().clone();
    if page == ShotPage::OverviewNarrow {
        window.resize(gpui_kit::size(gpui_kit::px(1024.), gpui_kit::px(640.)))
    }
    let overview = scenario(page) == "overview";
    window
        .spawn(cx, async move |cx| {
            if overview {
                if page == ShotPage::OverviewNarrow
                    && let Err(error) = core.settings().set_language(rokan_app::i18n::LanguageChoice::Tag { tag: "en".into() }).await
                {
                    eprintln!("SHOT {name}: {error}");
                    return;
                }
                if let Err(error) = seed(&core).await {
                    eprintln!("SHOT {name}: {error}");
                    return;
                }
                if !core.mock_overview().await {
                    eprintln!("SHOT {name}: mock overview failed");
                    return;
                }
                if matches!(
                    page,
                    ShotPage::SidebarHostMenu
                        | ShotPage::FilesPermissions
                        | ShotPage::Terminal
                        | ShotPage::SplitMenu
                        | ShotPage::TabMenu
                        | ShotPage::CommandBarMenu
                        | ShotPage::TooltipTerminalTab
                ) {
                    let Some(feeds) = terminal_feeds(&core) else {
                        eprintln!("SHOT {name}: split failed");
                        return;
                    };
                    core.navigate(rokan_app::app::AppPage::Terminal);
                    return prepare_terminal(page, name, feeds, shell, store, cx).await;
                }
                if page == ShotPage::OverviewCollapsed {
                    use rokan_app::layout::{Dock, LayoutEdit};
                    for dock in [Dock::Bottom, Dock::Leading] {
                        if let Err(error) = core.settings().edit_layout("overview".into(), vec![], LayoutEdit::Toggle { dock }).wait().await {
                            eprintln!("SHOT {name}: {error}");
                            return;
                        }
                    }
                }
                core.navigate(rokan_app::app::AppPage::Overview);
            }
            if page == ShotPage::Tray {
                core.sessions().open_local();
                let _ = core.ai().refresh_history().wait().await;
                core.navigate(rokan_app::app::AppPage::Overview);
            }
            let mut connected = false;
            let mut started = false;
            if page == ShotPage::Import {
                let _ = cx.update(|w, cx| crate::import::open(&crate::shortcuts::OpenImporter { kind: None }, w, cx));
            }
            if let Err(error) = seed_settings(page, &core).await {
                eprintln!("SHOT {name}: {error}");
                return;
            }
            for _ in 0..500 {
                let Ok(ready) = cx.update(|window, cx| {
                    let s = store.read(cx);
                    let ready = match page {
                        ShotPage::Welcome => !s.import().sources.is_empty(),
                        ShotPage::WelcomeEmpty => !s.hosts().loading && s.hosts().total == 0,
                        ShotPage::KeyStoreUnavailable => matches!(s.boot().screen, rokan_app::app::BootScreen::Problem(_)),
                        ShotPage::BatchResults => {
                            if s.hosts().loading || s.hosts().total == 0 {
                                return false;
                            }
                            if !connected {
                                for id in crate::overview::batch::shot_ids(&core).into_iter().filter(|id| !id.ends_with("0004")) {
                                    core.sessions().connect(id);
                                }
                                connected = true;
                                return false;
                            }
                            if s.hosts().connected < 2 {
                                return false;
                            }
                            if s.boot().page != rokan_app::app::AppPage::Overview {
                                core.navigate(rokan_app::app::AppPage::Overview);
                                return false;
                            }
                            if !started {
                                let a = s.overview.clone();
                                crate::overview::batch::shot(a, window, cx);
                                started = true;
                                return false;
                            }
                            s.batches().first().is_some_and(|r| r.rows.iter().any(|row| row.exit_code == Some(100)))
                                && core
                                    .settings()
                                    .layout("overview".into())
                                    .is_some_and(|l| l.bottom.active.as_deref() == Some("batch-results"))
                        }
                        ShotPage::Tray => {
                            let tray = core.tray().state();
                            if s.boot().page != rokan_app::app::AppPage::Overview {
                                core.navigate(rokan_app::app::AppPage::Overview);
                                return false;
                            }
                            tray.sessions.iter().any(|r| r.local) && tray.forwards.len() >= 2 && tray.transfers_percent.is_some()
                        }
                        ShotPage::SettingsTray => s.boot().page == rokan_app::app::AppPage::Settings && crate::tray::readings(s, cx, 2),
                        ShotPage::Pinned => {
                            if !crate::tray::readings(s, cx, 3) {
                                return false;
                            }
                            if !started {
                                let id = core.pins().state().rows[0].connection.clone();
                                shell.update(cx, |s, cx| s.panel(Some(id), window, cx));
                                started = true;
                                return false;
                            }
                            let d = core.monitor().detail(rokan_app::monitor::MonitorSlot::Pin, None);
                            d.host.is_some() && d.delta.points.len() >= 2
                        }
                        ShotPage::Lock => s.boot().lock.locked,
                        ShotPage::SettingsSecurity | ShotPage::SettingsKeys | ShotPage::SettingsKnownHosts => {
                            if s.boot().page != rokan_app::app::AppPage::Settings {
                                return false;
                            }
                            if !started {
                                started = shell.read(cx).settings.clone().update(cx, |view, cx| view.prepare_shot(page, window, cx));
                                return false;
                            }
                            if page == ShotPage::SettingsSecurity {
                                true
                            } else if s.keys().busy {
                                false
                            } else if page == ShotPage::SettingsKnownHosts {
                                !s.keys().known_hosts.is_empty()
                            } else {
                                let Some(first) = s.keys().keys.first() else { return false };
                                let selected = s.keys().selected.as_ref().is_some_and(|key| key.id == first.id);
                                if !selected {
                                    core.keys().select(first.id.clone());
                                }
                                selected
                            }
                        }
                        ShotPage::Import => shell.read(cx).importer.as_ref().is_some_and(|view| view.read(cx).shows_preview()),
                        ShotPage::Settings | ShotPage::SettingsTerminal | ShotPage::SettingsShortcuts | ShotPage::QuickCommands => {
                            s.boot().page == rokan_app::app::AppPage::Settings
                                && s.quick_groups() == core.settings().quick_groups(String::new())
                                && s.shortcuts() == core.settings().shortcuts()
                        }
                        _ => {
                            if s.boot().page != rokan_app::app::AppPage::Overview {
                                core.navigate(rokan_app::app::AppPage::Overview);
                                false
                            } else {
                                !s.hosts().loading
                                    && s.hosts().connected > 0
                                    && (page != ShotPage::OverviewCollapsed || s.activity().entries.iter().any(|e| e.alert))
                            }
                        }
                    };
                    if ready {
                        if overview && page != ShotPage::OverviewNarrow {
                            let hosts = core.hosts();
                            let first = hosts
                                .rows(0, s.hosts().shown)
                                .rows
                                .into_iter()
                                .find(|r| matches!(r.status, rokan_app::hosts::HostStatus::Connected { .. }));
                            let Some(first) = first else { return false };
                            hosts.select_host(Some(first.id.clone()));
                            if page == ShotPage::Overview && (!crate::processes::shot::ready(s, &first.id, cx) || !overview_readings(s, cx)) {
                                return false;
                            }
                            if page == ShotPage::TooltipHostCell && !overview_readings(s, cx) {
                                return false;
                            }
                            if let Some(output) = s.sessions().sessions.iter().find(|s| s.notice.is_none()) {
                                core.mock_feed(output.id.clone(), b"GET /healthz 200\r\n".to_vec());
                            }
                        }
                        if matches!(
                            page,
                            ShotPage::Settings | ShotPage::SettingsTerminal | ShotPage::SettingsShortcuts | ShotPage::QuickCommands | ShotPage::SettingsTray
                        ) && !shell.read(cx).settings.clone().update(cx, |view, cx| view.prepare_shot(page, window, cx))
                        {
                            return false;
                        }
                        shell.update(cx, |s, cx| {
                            if page == ShotPage::Tray {
                                s.panel(None, window, cx)
                            }
                            s.tooltip = page == ShotPage::TooltipTopbar;
                            s.hosts().update(cx, |v, cx| {
                                v.chooser = page == ShotPage::Columns;
                                v.chooser_at = gpui_kit::point(gpui_kit::px(600.), gpui_kit::px(102.));
                                v.tooltip = page == ShotPage::TooltipHostCell;
                                cx.notify();
                            });
                            cx.notify();
                        });
                        if page == ShotPage::Columns {
                            page.after_transition(shell.read(cx).store.read(cx).theme().motion, window)
                        } else {
                            page.ready(window)
                        }
                    }
                    ready
                }) else {
                    return;
                };
                if ready {
                    return;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(10)).await;
            }
            eprintln!("SHOT {name}: timed out");
        })
        .detach();
}

async fn seed(core: &rokan_app::app::App) -> Result<(), rokan_app::app::AppError> {
    use rokan_app::{
        i18n::t,
        settings::QuickClick::{Execute, Fill},
    };
    for (name, command, click) in [
        ("ui-shot-disk-usage", "df -h", Fill),
        ("ui-monitor-memory", "free -m", Fill),
        ("ui-shot-container-list", "docker ps", Execute),
        ("ui-shot-nginx-status", "systemctl status nginx", Execute),
        ("ui-shot-nginx-log", "tail -f /var/log/nginx/error.log", Execute),
        ("ui-shot-update-packages", "sudo apt update", Fill),
    ] {
        let group = if click == Execute { t("ui-shot-troubleshoot") } else { String::new() };
        core.settings().save_quick_command(None, t(name), command.into(), group, click).await?;
    }
    Ok(())
}
#[cfg(test)]
macro_rules! shot_tests {
    ($run:ident: $($page:ident $(($($arg:expr),+))?),+ $(,)?) => {
        #[allow(non_snake_case)]
        mod $run {
            use super::*;
            $(
                #[gpui_kit::test]
                fn $page(cx: &mut gpui_kit::TestAppContext) {
                    let page = $crate::shot::ShotPage::$page;
                    if !$crate::shot::check_output(&[page]) {
                        $run(cx, page $($(, $arg)+)?)
                    }
                }
            )+
        }
    };
}
#[cfg(test)]
pub(crate) use shot_tests;
#[cfg(test)]
pub(crate) fn check_output(pages: &[ShotPage]) -> bool {
    if std::env::var_os("ROKAN_SHOT_TEST_CHILD").is_some() {
        return false;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap(), "--nocapture", "--format", "terse"])
        .env("ROKAN_SHOT_TEST_CHILD", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    for &page in pages {
        let line = page.line();
        assert_eq!(stdout.lines().filter(|s| *s == line).count(), 1, "{line} in {stdout}");
    }
    true
}

#[cfg(test)]
pub(crate) fn finish_frames(cx: &mut gpui_kit::VisualTestContext) {
    for _ in 0..5 {
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        cx.update(|w, cx| w.simulate_next_frame(cx));
        crate::bridge::draw(cx);
    }
}

#[cfg(test)]
pub(crate) fn settles(cx: &mut gpui_kit::VisualTestContext, mut held: impl FnMut(&mut gpui_kit::VisualTestContext) -> bool) {
    crate::bridge::poll_until(|| {
        finish_frames(cx);
        held(cx)
    })
}

#[cfg(test)]
pub(crate) fn press(key: &str, cx: &mut gpui_kit::VisualTestContext) {
    use gpui_kit::test::TestWindowExt as _;
    cx.update(|w, cx| w.press(key, cx));
    finish_frames(cx)
}

#[cfg(test)]
pub(crate) fn tab_to(id: impl Into<gpui_kit::ElementId>, cx: &mut gpui_kit::VisualTestContext) {
    use gpui_kit::test::TestWindowExt as _;
    let id = id.into();
    cx.update(|w, cx| {
        for _ in 0..200 {
            if w.find(id.clone()).focused() == Some(true) {
                return;
            }
            w.focus_next(cx);
            w.render_frame(cx)
        }
        panic!("no tab stop is {id:?}")
    })
}

#[cfg(test)]
shot_tests!(prepared_shots_show_the_requested_surface:
    Welcome(MockScenario::FirstRun, AppPage::Overview, "welcome"),
    AccountSignedOut(MockScenario::Showcase, AppPage::Settings, "cloud-account-card"),
    AccountSignedIn(MockScenario::Showcase, AppPage::Settings, "cloud-status"),
    AccountStates(MockScenario::Showcase, AppPage::Settings, "cloud-retry"),
    AddDevice(MockScenario::Showcase, AppPage::Settings, "cloud-qr"),
    CloudRestore(MockScenario::Showcase, AppPage::Settings, "compact-dialog"),
    RecoveryReminder(MockScenario::Showcase, AppPage::Settings, "compact-dialog"),
    SettingsSecurity(MockScenario::Showcase, AppPage::Settings, "ui-security-auto-lock"),
    SettingsKeys(MockScenario::Showcase, AppPage::Settings, "key-detail"),
    SettingsKnownHosts(MockScenario::Showcase, AppPage::Settings, "known-hosts-tab"),
    Overview(MockScenario::Overview, AppPage::Overview, "detail-processes"),
    Columns(MockScenario::Overview, AppPage::Overview, "overview-columns-panel"),
    OverviewCollapsed(MockScenario::Overview, AppPage::Overview, "activity-alerts"),
    TooltipTopbar(MockScenario::Overview, AppPage::Overview, "tooltip-shot"),
    TooltipHostCell(MockScenario::Overview, AppPage::Overview, "tooltip-shot"),
    UpdateAvailable(MockScenario::Showcase, AppPage::Overview, "update-slot"),
    UpdateDownloading(MockScenario::Showcase, AppPage::Overview, "update-slot"),
    UpdateNarrow(MockScenario::Showcase, AppPage::Overview, "update-slot"),
    UpdateHidden(MockScenario::Showcase, AppPage::Overview, "toast"),
    SidebarHostMenu(MockScenario::Overview, AppPage::Terminal, "host-menu"),
    BatchResults(MockScenario::Showcase, AppPage::Overview, "batch-show"),
    SearchFiles(MockScenario::Showcase, AppPage::Overview, "ui-search-files"),
    Transfers(MockScenario::Overview, AppPage::Transfers, "transfer-group"),
    TransfersPopover(MockScenario::Overview, AppPage::Overview, "transfers-popover"),
    TransferDetail(MockScenario::Overview, AppPage::Transfers, "transfer-chart"),
    Forwards(MockScenario::Showcase, AppPage::Forwards, "forward-chart"),
    Editor(MockScenario::Showcase, AppPage::Overview, "editor-password"),
    EditorAdvanced(MockScenario::Showcase, AppPage::Overview, "editor-proxy-host"),
    WinSetup(MockScenario::Overview, AppPage::Overview, "sheet-windows-setup"),
    WinSetupFilled(MockScenario::Overview, AppPage::Overview, "sheet-windows-setup"),
    WinSetupError(MockScenario::Overview, AppPage::Overview, "win-setup-error"),
    WinSetupEntry(MockScenario::Overview, AppPage::Overview, "editor-password"),
    WinSetupAny(MockScenario::Overview, AppPage::Overview, "win-setup-any-warning"),
    WinSetupBusy(MockScenario::Overview, AppPage::Overview, "win-setup-busy"),
    WinSetupUnreachable(MockScenario::Overview, AppPage::Overview, "win-setup-error"),
    WinSetupMismatch(MockScenario::Overview, AppPage::Overview, "win-setup-error"),
    WindowsAgentStates(MockScenario::Overview, AppPage::Overview, "windows-agent-5"),
    WindowsAgentUninstall(MockScenario::Overview, AppPage::Overview, "agent-uninstall-openssh"),
    FilesWindows(MockScenario::Overview, AppPage::Terminal, "files-table"),
    ManageWindows(MockScenario::Overview, AppPage::Manage, "ui-manage-search-services"),
    ProcessesWindowsMenu(MockScenario::Overview, AppPage::Terminal, "menu-label"),
    AiKeys(MockScenario::Showcase, AppPage::Ai, "ai-keys"),
    AiCalls(MockScenario::Showcase, AppPage::Ai, "ai-calls"),
    AiKeyCreated(MockScenario::Showcase, AppPage::Ai, "ai-key-created"),
    AiKeyDesktop(MockScenario::Showcase, AppPage::Ai, "ai-desktop-hosts"),
    AiKeyDesktopReadOnly(MockScenario::Showcase, AppPage::Ai, "ai-desktop-hosts"),
    AiKeyDesktopDetail(MockScenario::Showcase, AppPage::Ai, "ai-inspector"),
    AiCallsDesktop(MockScenario::Showcase, AppPage::Ai, "ai-calls"),
    AiClients(MockScenario::Showcase, AppPage::Ai, "ai-clients"),
    AiSecrets(MockScenario::Showcase, AppPage::Ai, "ai-secrets"),
    AiSecretEdit(MockScenario::Showcase, AppPage::Ai, "ai-secret-edit"),
    AiSecretImported(MockScenario::Showcase, AppPage::Ai, "ai-secret-imported"),
);
#[cfg(test)]
fn prepared_shots_show_the_requested_surface(
    cx: &mut gpui_kit::TestAppContext,
    page: ShotPage,
    scenario: MockScenario,
    expected: AppPage,
    selector: &'static str,
) {
    use crate::{
        bridge::{draw, poll_until},
        shell::tests::{open, shutdown},
    };
    let (store, shell, window) = open(cx, scenario);
    window.update(|w, cx| {
        cx.set_global(ShotReady::default());
        prepare(page, shell, w, cx);
    });
    let begun = window.executor().now();
    let popup = matches!(
        page,
        ShotPage::AddDevice | ShotPage::CloudRestore | ShotPage::RecoveryReminder | ShotPage::Columns | ShotPage::TransfersPopover
    );
    let m = store.read_with(window, |s, _| s.theme().motion);
    let transition = m.page.max(m.appear_opacity).max(m.appear_transform).max(m.reduced_fade);
    let mut started = None;
    let mut step = 16;
    poll_until(|| {
        window.executor().advance_clock(std::time::Duration::from_millis(step));
        draw(window);
        let ready = window.update(|w, cx| {
            w.simulate_next_frame(cx);
            cx.global::<ShotReady>().0
        });
        let now = window.executor().now();
        let painted = store.read_with(window, |s, cx| match page {
            ShotPage::Overview => s.hosts().selected.as_ref().is_some_and(|r| {
                let rows = s.features.processes.read(cx).summary(&r.id);
                overview_readings(s, cx) && rows.len() == 3 && rows[0].pid == 1205 && rows.iter().all(|r| r.cpu_permille.is_some())
            }),
            ShotPage::Forwards => {
                let state = &s.features.forwards.read(cx).snapshot;
                if state.running == 2 {
                    started.get_or_insert(now);
                }
                state.running == 2
                    && state.sort.column == "name"
                    && state.sort.ascending
                    && state.rows.first().is_some_and(|r| Some(&r.id) == state.selection.as_ref() && r.open == 3)
            }
            ShotPage::SettingsKeys => !s.keys().busy && s.keys().selected.as_ref().is_some_and(|key| key.id == s.keys().keys[0].id),
            ShotPage::SettingsKnownHosts => !s.keys().busy && !s.keys().known_hosts.is_empty(),
            _ => true,
        }) && window.debug_bounds(selector).is_some();
        assert!(!ready || painted, "{page:?} reported ready before {selector}");
        assert!(
            !ready || !popup || now.duration_since(begun).as_secs_f64() >= transition,
            "{page:?} reported ready before its popup finished entering"
        );
        if painted && page == ShotPage::Forwards {
            step = if now.duration_since(started.unwrap()).as_secs() >= 17 { 100 } else { 500 };
        }
        ready
    });
    if page == ShotPage::Forwards {
        let elapsed = window.executor().now().duration_since(started.unwrap()).as_secs_f64();
        assert!((17.5..19.).contains(&elapsed), "ready after {elapsed} s");
    }
    for _ in 0..3 {
        window.executor().advance_clock(std::time::Duration::from_secs(1));
        draw(window);
        window.update(|w, cx| w.simulate_next_frame(cx));
    }
    assert_eq!(store.read_with(window, |s, _| s.boot().page), expected);
    assert!(
        !window.update(|_, cx| gpui_kit::base::popups_beyond_window(cx)),
        "the capture sees only the window"
    );
    let bounds = window.debug_bounds(selector).unwrap();
    assert!(bounds.bottom() <= window.update(|w, _| w.viewport_size().height));
    if page == ShotPage::Transfers {
        assert!(window.debug_bounds("transfer-chart").is_none());
    }
    if page == ShotPage::UpdateHidden {
        assert!(window.debug_bounds("update-slot").is_none());
    }
    if page == ShotPage::Forwards {
        use gpui_kit::test::TestWindowExt as _;
        assert_eq!(window.update(|w, _| w.find_all("forward-action-copy-address").len()), 2);
    }
    if page == ShotPage::SettingsKeys {
        let header = window.debug_bounds("keys-tab").unwrap();
        assert_eq!(bounds.right(), header.right());
        assert_eq!(bounds.top(), header.bottom());
        use gpui_kit::test::{TestQueryExt, TestWindowExt};
        let name = window.debug_bounds("deployment-name-0").unwrap();
        let public = window.debug_bounds("key-public").unwrap();
        let algorithm = window.debug_bounds("ui-key-algorithm").unwrap();
        let source = window.debug_bounds("ui-key-source").unwrap();
        window.update(|w, cx| {
            let m = &store.read(cx).theme().metrics;
            assert_eq!(source.top() - algorithm.top(), gpui_kit::px(m.h28 + m.spacing[2]));
            let copy = w.find("key-copy").bounds();
            assert!(copy.left() == public.left() && copy.right() < public.right(), "{copy:?} {public:?}");
            assert_eq!(w.find("key-deploy").bounds().size.height, gpui_kit::px(m.h32));
            let resume = w.find_by_label(&rokan_app::i18n::t("ui-deploy-resume")).bounds();
            assert!(name.right() <= resume.left() && name.top() == resume.top(), "{name:?} {resume:?}");
        });
    }
    if page == ShotPage::BatchResults {
        use gpui_kit::test::TestQueryExt;
        let show = crate::overview::arg("ui-batch-show", "count", "8".into());
        assert!(window.update(|w, _| w.try_find_by_label(&show).is_some()));
        assert!(window.debug_bounds("hosts-header-host").is_some());
        let panel = window.debug_bounds("batch-selected").unwrap();
        let inset = store.read_with(window, |s, _| gpui_kit::px(s.theme().metrics.spacing[2]));
        for id in ["selected-detail-0", "selected-detail-1", "selected-detail-2"] {
            let detail = window.debug_bounds(id).unwrap();
            assert_eq!(detail.right(), panel.right() - inset);
        }
        let preview = window.debug_bounds("batch-preview-2").unwrap();
        let list = window.debug_bounds("results-list").unwrap();
        assert!(preview.right() < list.right());
    }
    shutdown(&store, window);
}
async fn prepare_terminal(
    page: ShotPage,
    name: &'static str,
    mut feeds: [Feed; 2],
    shell: Entity<Shell>,
    store: Entity<crate::bridge::Store>,
    cx: &mut AsyncWindowContext,
) {
    use std::time::Duration;
    for _ in 0..500 {
        let Ok(ready) = cx.update(|_, cx| {
            let s = store.read(cx);
            let terminal = shell.read(cx).terminal_page.read(cx);
            let ready = feeds.iter_mut().all(|feed| feed.ready(s, terminal, cx))
                && s.sessions().focused.as_ref() == Some(&feeds[1].id)
                && s.sessions().sessions.iter().any(|v| v.id == feeds[0].id && v.notice.is_some());
            let monitor = s.features.monitor.read(cx);
            if !ready
                || page == ShotPage::Terminal
                    && (!crate::monitor::shot::can_seed(monitor)
                        || !crate::monitor::store::target(s, monitor).is_some_and(|id| crate::processes::shot::ready(s, id, cx)))
            {
                return false;
            }
            if page == ShotPage::SidebarHostMenu {
                use rokan_app::hosts::HostAction;
                let Some(group) = s.hosts().groups.iter().find(|g| g.parent.is_none() && g.members > 0) else {
                    return false;
                };
                let Some(host) = s.core().hosts().group_hosts(Some(group.id.clone()), 0, 1).hosts.pop() else {
                    return false;
                };
                let ids = vec![host.id];
                let actions = crate::overview::actions::available(s, &ids);
                if ![HostAction::Edit, HostAction::DuplicateConnection]
                    .iter()
                    .all(|action| actions.iter().any(|item| item.action == *action && item.enabled))
                {
                    return false;
                }
                let m = &s.theme().metrics;
                let point = gpui_kit::point(
                    gpui_kit::px(m.sidebar_width * 0.5),
                    gpui_kit::px(m.h44 + m.h32 * 1.5 + m.h32 + m.spacing[3] + m.spacing[1]),
                );
                s.overview.clone().update(cx, |a, cx| a.menu(ids, point, cx));
            }
            true
        }) else {
            return;
        };
        if ready {
            if matches!(page, ShotPage::FilesPermissions | ShotPage::Terminal) {
                let Ok(files) = cx.update(|_, cx| store.read(cx).core().files()) else {
                    return;
                };
                if let Err(e) = async {
                    files.open(feeds[1].id.clone()).await?;
                    files.go(feeds[1].id.clone(), "/root/app".into()).await
                }
                .await
                {
                    eprintln!("SHOT {name}: {e}");
                    return;
                }
                let b = files.focused_state(None);
                let Some(place) = b.place.filter(|p| p.dir == "/root/app" && p.session == feeds[1].id) else {
                    continue;
                };
                files.select_ids(place, vec!["compose.yaml".into()]);
            }
            let Ok(motion) = cx.update(|w, cx| {
                if page == ShotPage::FilesPermissions {
                    crate::files::shot::permissions(store.clone(), w, cx)
                }
                crate::monitor::shot::seed(&store, cx);
                shell.read(cx).terminal_page.clone().update(cx, |p, cx| {
                    p.shot = Some(page);
                    cx.notify()
                });
                store.read(cx).theme().motion
            }) else {
                return;
            };
            let _ = cx.update(|w, _| page.after_transition(motion, w));
            return;
        }
        cx.background_executor().timer(Duration::from_millis(10)).await;
    }
    eprintln!("SHOT {name}: timed out waiting for terminal output");
}

struct Feed {
    id: String,
    title: &'static str,
    bytes: Vec<u8>,
    line: String,
    generation: u64,
}
impl Feed {
    fn ready(&mut self, store: &crate::bridge::Store, terminal: &crate::terminal::page::TerminalPage, cx: &App) -> bool {
        let Some(session) = store.sessions().sessions.iter().find(|v| v.id == self.id) else {
            return false;
        };
        let Some(view) = terminal.views.get(&self.id).map(|v| v.read(cx)) else {
            return false;
        };
        if session.status != rokan_app::sessions::SessionStatus::Connected {
            return false;
        }
        if self.generation == 0 {
            if view.drawn_generation() > 0 && usize::from(view.grid().0) >= self.line.len() && store.core().mock_feed(self.id.clone(), self.bytes.clone()) {
                self.generation = view.drawn_generation();
            }
            return false;
        }
        view.drawn_generation() > self.generation && session.title == self.title && session.cwd.as_deref() == Some("~/app") && view.has_line(&self.line)
    }
}
fn terminal_feeds(core: &rokan_app::app::App) -> Option<[Feed; 2]> {
    use rokan_app::{
        i18n::t,
        sessions::{Axis, SessionTarget},
    };
    let sessions = core.sessions();
    let first = sessions.state().sessions.into_iter().find(|s| s.notice.is_some())?;
    let SessionTarget::Ssh { name, .. } = first.target else { return None };
    let second = sessions.split(first.id.clone(), Axis::Horizontal, false).ok()?;
    let gray = "\x1b[38;2;150;145;138m";
    let green = "\x1b[38;2;143;207;159m";
    let blue = "\x1b[38;2;138;180;232m";
    let yellow = "\x1b[38;2;226;184;102m";
    let dim = "\x1b[38;2;179;174;163m";
    let link = "\x1b[4;38;2;138;180;232m";
    let reset = "\x1b[0m";
    let edited = t("ui-shot-claude-edited");
    let claude = [
        format!("{green}root@{name}{gray}:{blue}~/app{gray}$ {reset}claude"),
        format!("{gray}> {}{reset}", t("ui-shot-claude-ask")),
        String::new(),
        format!("{green}●{reset} {edited} {link}src/health.rs{reset} {green}+4{reset} {yellow}−2{reset}"),
        format!("{green}●{reset} {edited} {link}tests/health.rs{reset} {green}+18{reset}"),
        format!("{green}●{reset} {} cargo test health", t("ui-shot-claude-run")),
        format!("{dim}  test timeout_is_five_seconds ... {green}ok{reset}"),
        format!("{dim}  test unhealthy_after_timeout ... {green}ok{reset}"),
        format!("{dim}  2 passed; 0 failed; finished in 1.42s{reset}"),
        String::new(),
        format!("{yellow}{}{reset}", t("ui-shot-claude-commit")),
        format!("{dim}  {}{reset}", t("ui-shot-claude-choices")),
        format!("{gray}>{reset} "),
    ]
    .join("\r\n");
    let warn = format!("slow query 812ms {link}query.rs:118{reset}");
    let journal = [
        ("11", "GET /health 200 3ms"),
        ("14", "GET /api/orders 200 41ms"),
        ("15", warn.as_str()),
        ("19", "GET /health 200 2ms"),
        ("23", "POST /api/orders 201 67ms"),
        ("27", "GET /health 200 3ms"),
        ("31", "worker picked job 48213"),
        ("32", "job 48213 done 911ms"),
        ("35", "GET /health 200 2ms"),
        ("38", "GET /api/users/71 200 12ms"),
        ("43", "GET /health 200 2ms"),
    ]
    .map(|(sec, msg)| {
        let (color, level) = if sec == "15" { (yellow, "WARN") } else { (blue, "INFO") };
        format!("{gray}14:02:{sec}{reset} {color}{level}{reset}  {msg}")
    })
    .join("\r\n");
    Some(
        [
            (first.id, "claude", claude, format!("root@{name}:~/app$ claude")),
            (second, "journalctl -fu app", journal, "14:02:11 INFO  GET /health 200 3ms".to_owned()),
        ]
        .map(|(id, title, text, line)| Feed {
            id,
            title,
            bytes: format!("\x1b]0;{title}\x07\x1b]7;file://{name}/root/app\x07\x1b[2J\x1b[H{text}").into_bytes(),
            line,
            generation: 0,
        }),
    )
}

#[gpui_kit::test]
fn terminal_shot_preparation(cx: &mut gpui_kit::TestAppContext) {
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open, shutdown},
    };
    use ShotPage::*;
    use gpui_kit::test::{TestQueryExt, TestWindowExt};
    use rokan_app::{backend::mock::MockScenario, i18n::t};
    let pages = [Terminal, FilesPermissions, SplitMenu, CommandBarMenu, TabMenu, TooltipTerminalTab];
    if check_output(&pages) {
        return;
    }
    for page in pages {
        let (store, shell, cx) = open(cx, MockScenario::Overview);
        let terminal = shell.read_with(cx, |s, _| s.terminal_page.clone());
        cx.update(|w, cx| {
            w.activate_window();
            prepare(page, shell, w, cx);
        });
        wait_until(cx, |cx| {
            cx.executor().advance_clock(std::time::Duration::from_millis(10));
            terminal.read_with(cx, |p, _| p.shot == Some(page))
        });
        draw(cx);
        cx.update(|w, cx| w.simulate_next_frame(cx));
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        draw(cx);
        cx.update(|w, cx| w.simulate_next_frame(cx));
        draw(cx);
        finish_frames(cx);
        if page == Terminal {
            let space = cx.debug_bounds("monitor-process-space").unwrap();
            let list = cx.debug_bounds("monitor-process-list").unwrap();
            assert!(list.bottom() <= space.bottom() && space.bottom() - list.bottom() < gpui_kit::px(22.));
            assert_eq!(list.size.height, gpui_kit::px(5. * 22.));
        }
        cx.update(|w, cx| {
            if page == Terminal {
                let m = store.read(cx).features.monitor.read(cx);
                assert!(m.seeded);
                assert!(m.points.iter().all(|p| !p.gap && p.cpu.is_some() && p.rx.is_some()));
                assert!(m.points.iter().take(100).any(|p| p.rx > Some(1_000_000)));
            }
            assert_eq!(crate::status_bar::StatusBar::counts(store.read(cx)), (5, 6));
            w.find("files");
            w.find("monitor");
            let state = store.read(cx).sessions();
            let tab = &state.tabs[0];
            assert_eq!(state.active.as_ref(), Some(&tab.id));
            assert_eq!(tab.title, "db-1");
            assert_eq!(tab.leaves.len(), 2);
            assert_eq!(tab.focused, tab.leaves[1]);
            let views = &terminal.read(cx).views;
            if page == Terminal {
                use gpui_kit::Focusable as _;
                assert!(views[&tab.focused].read(cx).focus_handle(cx).is_focused(w));
            }
            assert!(!gpui_kit::base::popups_beyond_window(cx));
            assert!(views[&tab.leaves[0]].read(cx).text().contains("2 passed; 0 failed"));
            assert!(views[&tab.leaves[1]].read(cx).text().contains("14:02:43"));
            let labels: &[&str] = match page {
                SplitMenu => &[
                    "ui-split-left",
                    "ui-pane-move-down",
                    "ui-expand-pane",
                    "ui-pane-move-new-tab",
                    "ui-duplicate-split",
                    "ui-close-pane",
                ],
                TabMenu => &["ui-close-other-tabs", "ui-close-left-tabs", "ui-close-right-tabs"],
                _ => &[],
            };
            for label in labels {
                assert!(!w.find_all_by_label(&t(label)).is_empty(), "{page:?}: {label}");
            }
            if page == SplitMenu {
                let split = w.find_all_by_label(&t("ui-split"))[0].bounds();
                let menu = w.find_by_label(&t("ui-split-left")).bounds();
                assert!(menu.origin.x >= split.origin.x && menu.origin.x <= split.right(), "{menu:?} {split:?}");
            }
            if page == CommandBarMenu {
                let item = |label, tip| format!("{} — {}", t(label), t(tip));
                assert!(!w.find_all_by_label(&item("ui-action-end-session", "ui-tip-end-session")).is_empty());
                let menu = w.find_by_label(&item("ui-action-command-bar", "ui-tip-command-bar")).bounds();
                assert!(w.find_all_by_label(&t("ui-more")).iter().any(|el| {
                    let button = el.bounds();
                    menu.origin.x >= button.origin.x && menu.origin.x <= button.right() && menu.origin.y >= button.bottom()
                }));
            }
            if page == TabMenu {
                assert_eq!(state.tabs[2].title, "cache-2");
                let tab = w.find(("select-tab", 2_usize)).bounds();
                let item = w.find_by_label(&t("ui-close-other-tabs")).bounds();
                assert!(item.origin.x >= tab.origin.x && item.origin.x <= tab.right(), "{item:?} {tab:?}");
            }
            if page == TooltipTerminalTab {
                w.find_by_label(&format!("db-1\njournalctl -fu app\n{}", t("session-notice-bell")));
            }
        });
        if page == FilesPermissions {
            assert!(cx.debug_bounds("files-mode-sheet").is_some())
        }
        if page == TooltipTerminalTab {
            let tip = cx.debug_bounds("tooltip-shot").unwrap();
            let tab = cx.update(|w, _| w.find_by_label(&format!("db-1\njournalctl -fu app\n{}", t("session-notice-bell"))).bounds());
            assert!(
                tip.top() > tab.bottom() && tip.left() > tab.left() && tip.left() < tab.right(),
                "{tip:?} {tab:?}"
            );
        }
        if page == Terminal {
            let point = cx.update(|w, _| w.find("commands").bounds().center());
            cx.simulate_click(point, gpui_kit::Modifiers::none());
            crate::bridge::poll_until(|| {
                draw(cx);
                cx.update(|w, _| !w.find_all_by_label(&format!("{} df -h", t("ui-shot-disk-usage"))).is_empty())
            });
        }
        shutdown(&store, cx);
    }
}

pub(crate) async fn seed_pins(core: &rokan_app::app::App, count: usize) -> Result<(), rokan_app::app::AppError> {
    let pins = core.pins();
    for n in [0, 1, 8].into_iter().take(count) {
        pins.pin(format!("5c020000-0000-4000-8000-{n:012x}")).await?;
    }
    Ok(())
}

async fn seed_settings(page: ShotPage, core: &rokan_app::app::App) -> Result<(), rokan_app::app::AppError> {
    use rokan_app::shortcuts::{Modifier, ShortcutAction};
    match page {
        ShotPage::Pinned | ShotPage::SettingsTray => {
            use rokan_app::pins::{PinMetric::*, PinStyle};
            seed_pins(core, 3).await?;
            if page == ShotPage::Pinned {
                return Ok(());
            }
            let pins = core.pins();
            pins.set_metric_order(vec![Memory, Cpu, Disk]).await?;
            pins.set_metrics(vec![Memory, Cpu]).await?;
            pins.set_style(PinStyle::Bars).await?;
        }
        ShotPage::QuickCommands => seed(core).await?,
        ShotPage::SettingsShortcuts => {
            let extra = if cfg!(windows) { Modifier::Shift } else { Modifier::Control };
            core.settings()
                .set_shortcut(ShortcutAction::ToggleSidebar, "S".into(), vec![Modifier::Primary, extra])
                .await?;
        }
        ShotPage::Settings | ShotPage::SettingsTerminal | ShotPage::SettingsSecurity | ShotPage::SettingsKeys | ShotPage::SettingsKnownHosts => {}
        _ => return Ok(()),
    }
    core.navigate(rokan_app::app::AppPage::Settings);
    Ok(())
}

#[cfg(test)]
#[gpui_kit::test]
fn tray_shots_ready(cx: &mut gpui_kit::TestAppContext) {
    use crate::shell::tests::{open, shutdown};
    use rokan_app::backend::mock::MockScenario;
    let shots = [
        ("tray", MockScenario::Overview, "tray-panel", 0),
        ("pinned", MockScenario::Showcase, "pin-panel", 3),
        ("settings-tray", MockScenario::Showcase, "ui-pin-servers", 2),
    ];
    if check_output(&shots.map(|s| ShotPage::parse(s.0).unwrap())) {
        return;
    }
    for (name, scenario, id, pins) in shots {
        let (store, shell, window) = open(cx, scenario);
        window.update(|w, cx| {
            cx.set_global(ShotReady::default());
            prepare(ShotPage::parse(name).unwrap(), shell, w, cx);
        });
        crate::bridge::poll_within(std::time::Duration::from_secs(3 + 5), || {
            window.run_until_parked();
            store.read_with(window, |s, cx| crate::tray::readings(s, cx, pins))
        });
        wait_ready(window);
        assert!(window.debug_bounds(id).is_some(), "{name}");
        shutdown(&store, window);
    }
}
