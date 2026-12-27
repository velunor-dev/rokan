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
use gpui_kit::{App, Entity, Window};
#[cfg(test)]
use rokan_app::{app::AppPage, backend::mock::MockScenario};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotPage {
    Welcome,
    WelcomeEmpty,
    KeyStoreUnavailable,
    Overview,
    TooltipTopbar,
    Import,
    Settings,
    SettingsTerminal,
    Tray,
    Pinned,
    SettingsTray,
    SettingsShortcuts,
    SettingsAbout,
    SettingsAboutAvailable,
    SettingsAboutDownloading,
    SettingsAboutFailed,
    SettingsAboutComponents,
    SettingsAboutComponentsFailed,
    SettingsAboutComponentsMissing,
    UpdateAvailable,
    UpdateDownloading,
    UpdateNarrow,
    UpdateHidden,
    QuickCommands,
    OverviewNarrow,
    OverviewCollapsed,
    Columns,
    SidebarHostMenu,
    TooltipHostCell,
    BatchResults,
    Lock,
    SettingsSecurity,
    SettingsKeys,
    SettingsKnownHosts,
    Terminal,
    SplitMenu,
    TabMenu,
    CommandBarMenu,
    TooltipTerminalTab,
    FilesPermissions,
    SearchFiles,
    Document,
    DocumentFind,
    DocumentChanged,
    DocumentLarge,
    DocumentBinary,
    DocumentClose,
    DocumentLocked,
    Transfers,
    TransfersPopover,
    TransferDetail,
    MonitorLocal,
    Widgets,
    AgentStates,
    SudoPrompt,
    AgentUninstall,
    SystemConfig,
    ProcessBars,
    BenchConfirm,
    BenchResult,
    BenchCompare,
    RouteOut,
    RouteBack,
    RouteServers,
    RouteProxy,
    RouteSilent,
    RouteOffline,
    RouteAgent,
    RouteNarrow,
    Costs,
    CostsUnrecorded,
    CostsAdd,
    CostsFormHost,
    CostsFormUsage,
    CostsFormCustom,
    CostsFormRenew,
    CostsFormDomain,
    CostsFormDelete,
    CostsCalendar,
    CostsHostsMenu,
    CostsEmpty,
    CostsFailed,
    CostsManual,
    CostsOffline,
    CostsUnpublished,
    CostsMissing,
    CostsGrace,
    CostsRedemption,
    CostsPinned,
    CostsNarrow,
    OverviewCosts,
    OverviewCostsNone,
    SettingsCosts,
    Plugins,
    PluginsLocal,
    PluginsInstall,
    PluginsRunning,
    PluginsUpdate,
    PluginsFile,
    PluginsReader,
    PluginsRefused,
    PluginsRefusals,
    PluginsSystems,
    PluginsFailures,
    PluginsRemove,
    PluginsNarrow,
    PluginsNarrowInstall,
    PluginsNarrowReader,
    PluginsThemes,
    PluginsCommands,
    PluginsCatppuccin,
    LatencyPanel,
    LatencyPanelHover,
    LatencyPanelGap,
    LatencyPanelQuarter,
    LatencyStatesEmpty,
    LatencyStatesAbsent,
    LatencyStatesOld,
    LatencyStatesSilent,
    LatencyStatesUnresolved,
    LatencyStatesAlerts,
    LatencyStatesFull,
    LatencyStatesConflict,
    LatencyStatesActivity,
    LatencyForm,
    LatencyFormMenu,
    LatencyFormAddress,
    LatencyFormSsh,
    LatencyFormErrors,
    LatencyFormEdit,
    LatencyFormDelete,
    LatencyMatrix,
    LatencyMatrixCard,
    LatencyMatrixMenu,
    LatencyMatrixEmpty,
    LatencyMatrixMany,
    LatencyMatrixNarrow,
    LatencyMutual,
    LatencyMutualAgent,
    LatencyWidget,
    LatencyWidgetTarget,
    LatencyWidgetMenu,
    TunnelForm,
    TunnelFormService,
    TunnelFormWay,
    TunnelFormErrors,
    TunnelFormUdp,
    TunnelFormPrivate,
    TunnelFormPlain,
    TunnelFormWireguard,
    TunnelFormStanding,
    TunnelFormWireguardStanding,
    TunnelFormOffline,
    TunnelFormAbsent,
    TunnelFormOutdated,
    TunnelFormAddress,
    TunnelFormNarrow,
    TunnelConfirm,
    TunnelConfirmReverse,
    TunnelConfirmWireguard,
    TunnelConfirmRunning,
    TunnelConfirmWaiting,
    TunnelConfirmInstalling,
    TunnelConfirmSlow,
    TunnelConfirmFailed,
    TunnelConfirmInstallFailed,
    TunnelConfirmDone,
    TunnelList,
    TunnelListFirewall,
    TunnelListWireguard,
    TunnelStatesConnecting,
    TunnelStatesUnreachable,
    TunnelStatesDiffers,
    TunnelStatesService,
    TunnelStatesLimit,
    TunnelStatesWireguardUnreachable,
    TunnelStatesWireguardDown,
    TunnelStatesWireguardDiffers,
    TunnelStatesWireguardForwardless,
    TunnelStatesTarget,
    TunnelStatesOrphaned,
    TunnelStatesReapply,
    TunnelStatesDelete,
    TunnelStatesPart,
    TunnelStatesUninstall,
    Topology,
    TopologyFaults,
    TopologyEmpty,
    TopologyMany,
    TopologyHost,
    Containers,
    ContainerImages,
    ContainerVolumes,
    ContainerLogs,
    ContainerRun,
    ContainerStates,
    ManageEmpty,
    ManageUnselected,
    ManageSecurity,
    ManageSecurityMissing,
    ManageSecurityInstalling,
    ManageSecurityEpel,
    ManageSecurityConfirmEpel,
    ManageSecurityRhel,
    ManageSecurityOld,
    ManageSecurityStopped,
    ManageSecurityAdded,
    ManageSecurityRemove,
    ManageSecurityBan,
    ManageSecurityRefused,
    ManageSecurityJail,
    ManageSecuritySsh,
    ManageSecuritySocket,
    ManageSecurityPassword,
    ManageSecurityKey,
    ManageSecurityRoot,
    ManageSecurityVerifying,
    ManageSecuritySwitch,
    ManageSecurityClose,
    ManageSecurityOverride,
    ManageSecurityReverted,
    ManageSecurityLogins,
    ManageSecurityTruncated,
    ManageSecurityLoading,
    ManageSecurityEmpty,
    ManageSecurityRules,
    ManageSecurityPolicy,
    ManageSecurityZone,
    ManageSecurityOutbound,
    ManageSecurityOldFirewall,
    ManageSecurityPing,
    ManageSecuritySite,
    ManageSecuritySiteCustom,
    ManageSecuritySiteDirect,
    ManageSecuritySiteMissing,
    ManageSecuritySitePending,
    ManageFirewall,
    ManageFirewallAdd,
    ManageFirewallEdit,
    ManageFirewallReverted,
    ManageFirewalld,
    ManageInstallStale,
    ManageUpgradeConfirm,
    ManageIncludeConfirm,
    ManageIncludeManual,
    ManageFirewallAbsent,
    ManagePackageVersion,
    ManageSiteStats,
    ManageSiteStatsErrors,
    ManageSiteStatsEmpty,
    ManagePlugins,
    ManagePluginsEmpty,
    ManagePluginsPage,
    ManagePluginsRedis,
    ManagePluginsStopped,
    ManagePluginsDelete,
    ManagePluginsMemory,
    ManagePluginsAccess,
    ManagePluginsFieldError,
    ManagePluginsRefusedForm,
    ManagePluginsRunning,
    ManagePluginsScript,
    ManagePluginsDone,
    ManagePluginsInstallFailed,
    ManagePluginsUpdateFailed,
    ManagePluginsUninstallFailed,
    ManagePluginsDamaged,
    ManagePluginsUninstall,
    ManagePluginsUninstallData,
    ManagePluginsForce,
    ManagePluginsNarrowPage,
    ManagePluginsNarrowForm,
    ManagePluginsNarrowTask,
    ManageSites,
    ManageSitesManual,
    ManageSitesForm,
    ManageSitesStatic,
    ManageSitesRedirect,
    ManageSitesConfig,
    ManageSitesRejected,
    ManageSitesHistory,
    ManageSitesDisable,
    ManageSitesDelete,
    ManageSitesEdited,
    ManageSitesMissing,
    ManageSitesAbsent,
    ManageSitesUnsupported,
    ManageSitesInstalling,
    ManageSitesSlow,
    ManageSitesInstalled,
    ManageSitesFailed,
    ManageSitesUnmanaged,
    ManageSitesNoDirectory,
    ManageSitesIncomplete,
    ManageSitesBroken,
    ManageSitesStopped,
    ManageSitesRestored,
    ManageSitesRestoreFailed,
    ManageSitesFirewall,
    ManageSitesSelinux,
    ManageSitesUnloaded,
    ManageSitesCertUpload,
    ManageSitesCertReplace,
    ManageCertIssue,
    ManageCertIssueCloudflare,
    ManageCertIssueManual,
    ManageCertIssueProgress,
    ManageCertIssueWaiting,
    ManageCertIssuePending,
    ManageCertIssueCloudProgress,
    ManageCertIssueDone,
    ManageCertIssueManualDone,
    ManageCertIssueStaging,
    ManageCertIssueUndeployed,
    ManageCertIssueRedirect,
    ManageCertIssueMissing,
    ManageCertIssueAuthorization,
    ManageCertIssueLimit,
    ManageCertIssueTimeout,
    ManageCertIssueDetail,
    ManageCertIssueCloudDetail,
    ManageCertIssueManualDetail,
    ManageCertIssueRenewFailed,
    ManageCertIssueEarly,
    ManageCertIssueReplace,
    ManageCertIssueDeployDetail,
    ManageCertIssueSiteForm,
    ManageCertIssueSiteMenu,
    ManageCertIssueSiteProgress,
    ManageCertIssueSiteDone,
    ManageCertIssueSiteFailed,
    ManageCertIssueSiteConflict,
    ManageCertIssueSiteResume,
    ManageCerts,
    ManageCertRenewed,
    ManageMac,
    Manage,
    ManageRail,
    ManageCron,
    ManageCronEdit,
    ManageLogs,
    ManageStates,
    ManageConfirmSSH,
    Forwards,
    Editor,
    EditorAdvanced,
    WinSetup,
    WinSetupFilled,
    WinSetupError,
    Desktops,
    DesktopsStates,
    DesktopsMany,
    DesktopsOnly,
    DesktopsInspectorClosed,
    DesktopsNarrow,
    DesktopsStatesMore,
    DesktopsHover,
    DesktopsInstalling,
    DesktopsMenu,
    DesktopsColumns,
    DesktopsAsRows,
    DesktopsCollapsed,
    WinSetupEntry,
    WinSetupAny,
    WinSetupBusy,
    WinSetupUnreachable,
    WinSetupMismatch,
    WindowsAgentStates,
    WindowsAgentUninstall,
    FilesWindows,
    ManageWindows,
    ProcessesWindowsMenu,
    AccountSignedOut,
    AccountSignedIn,
    AccountStates,
    AddDevice,
    CloudRestore,
    RecoveryReminder,
    AiKeys,
    AiSecrets,
    AiSecretEdit,
    AiSecretImported,
    AiCalls,
    AiClients,
    AiKeyCreated,
    AiKeyDesktop,
    AiKeyDesktopReadOnly,
    AiKeyDesktopDetail,
    AiCallsDesktop,
    HostDesktopAccess,
    HostDesktopStopped,
}
const PAGES: &[(&str, ShotPage, &str)] = &[
    ("welcome", ShotPage::Welcome, "first-run"),
    ("welcome-empty", ShotPage::WelcomeEmpty, "welcome-empty"),
    ("keystore-unavailable", ShotPage::KeyStoreUnavailable, "keystore-unavailable"),
    ("overview", ShotPage::Overview, "overview"),
    ("tray", ShotPage::Tray, "overview"),
    ("pinned", ShotPage::Pinned, "showcase"),
    ("settings-tray", ShotPage::SettingsTray, "showcase"),
    ("tooltip-topbar", ShotPage::TooltipTopbar, "overview"),
    ("overview-narrow", ShotPage::OverviewNarrow, "overview"),
    ("overview-collapsed", ShotPage::OverviewCollapsed, "overview"),
    ("columns", ShotPage::Columns, "overview"),
    ("sidebar-host-menu", ShotPage::SidebarHostMenu, "overview"),
    ("tooltip-host-cell", ShotPage::TooltipHostCell, "overview"),
    ("batch-results", ShotPage::BatchResults, "showcase"),
    ("lock", ShotPage::Lock, "locked"),
    ("settings-security", ShotPage::SettingsSecurity, "showcase"),
    ("settings-keys", ShotPage::SettingsKeys, "showcase"),
    ("settings-known-hosts", ShotPage::SettingsKnownHosts, "showcase"),
    ("import", ShotPage::Import, "showcase"),
    ("settings", ShotPage::Settings, "showcase"),
    ("settings-terminal", ShotPage::SettingsTerminal, "showcase"),
    ("settings-shortcuts", ShotPage::SettingsShortcuts, "showcase"),
    ("settings-about", ShotPage::SettingsAbout, "showcase"),
    ("settings-about-available", ShotPage::SettingsAboutAvailable, "showcase"),
    ("settings-about-downloading", ShotPage::SettingsAboutDownloading, "showcase"),
    ("settings-about-failed", ShotPage::SettingsAboutFailed, "showcase"),
    ("settings-about-components", ShotPage::SettingsAboutComponents, "showcase"),
    ("settings-about-components-failed", ShotPage::SettingsAboutComponentsFailed, "showcase"),
    ("settings-about-components-missing", ShotPage::SettingsAboutComponentsMissing, "showcase"),
    ("update-available", ShotPage::UpdateAvailable, "showcase"),
    ("update-downloading", ShotPage::UpdateDownloading, "showcase"),
    ("update-narrow", ShotPage::UpdateNarrow, "showcase"),
    ("update-hidden", ShotPage::UpdateHidden, "showcase"),
    ("quick-commands", ShotPage::QuickCommands, "showcase"),
    ("terminal", ShotPage::Terminal, "overview"),
    ("split-menu", ShotPage::SplitMenu, "overview"),
    ("tab-menu", ShotPage::TabMenu, "overview"),
    ("command-bar-menu", ShotPage::CommandBarMenu, "overview"),
    ("tooltip-terminal-tab", ShotPage::TooltipTerminalTab, "overview"),
    ("files-permissions", ShotPage::FilesPermissions, "overview"),
    ("search-files", ShotPage::SearchFiles, "showcase"),
    ("document", ShotPage::Document, "showcase"),
    ("document-find", ShotPage::DocumentFind, "showcase"),
    ("document-changed", ShotPage::DocumentChanged, "showcase"),
    ("document-large", ShotPage::DocumentLarge, "showcase"),
    ("document-binary", ShotPage::DocumentBinary, "showcase"),
    ("document-close", ShotPage::DocumentClose, "showcase"),
    ("document-locked", ShotPage::DocumentLocked, "showcase"),
    ("transfers", ShotPage::Transfers, "overview"),
    ("transfers-popover", ShotPage::TransfersPopover, "overview"),
    ("transfer-detail", ShotPage::TransferDetail, "overview"),
    ("monitor-local", ShotPage::MonitorLocal, "showcase"),
    ("widgets", ShotPage::Widgets, "showcase"),
    ("agent-states", ShotPage::AgentStates, "management"),
    ("sudo-prompt", ShotPage::SudoPrompt, "management"),
    ("agent-uninstall", ShotPage::AgentUninstall, "management"),
    ("system-config", ShotPage::SystemConfig, "showcase"),
    ("process-bars", ShotPage::ProcessBars, "overview"),
    ("bench-confirm", ShotPage::BenchConfirm, "management"),
    ("bench-result", ShotPage::BenchResult, "management"),
    ("bench-compare", ShotPage::BenchCompare, "management"),
    ("route-out", ShotPage::RouteOut, "management"),
    ("route-back", ShotPage::RouteBack, "management"),
    ("route-servers", ShotPage::RouteServers, "management"),
    ("route-proxy", ShotPage::RouteProxy, "management"),
    ("route-silent", ShotPage::RouteSilent, "management"),
    ("route-offline", ShotPage::RouteOffline, "management"),
    ("route-agent", ShotPage::RouteAgent, "management"),
    ("route-narrow", ShotPage::RouteNarrow, "management"),
    ("costs", ShotPage::Costs, "overview"),
    ("costs-unrecorded", ShotPage::CostsUnrecorded, "overview"),
    ("costs-add", ShotPage::CostsAdd, "overview"),
    ("costs-form-host", ShotPage::CostsFormHost, "overview"),
    ("costs-form-usage", ShotPage::CostsFormUsage, "overview"),
    ("costs-form-custom", ShotPage::CostsFormCustom, "overview"),
    ("costs-form-renew", ShotPage::CostsFormRenew, "overview"),
    ("costs-form-domain", ShotPage::CostsFormDomain, "overview"),
    ("costs-form-delete", ShotPage::CostsFormDelete, "overview"),
    ("costs-calendar", ShotPage::CostsCalendar, "overview"),
    ("costs-hosts-menu", ShotPage::CostsHostsMenu, "overview"),
    ("costs-empty", ShotPage::CostsEmpty, "overview"),
    ("costs-failed", ShotPage::CostsFailed, "overview"),
    ("costs-manual", ShotPage::CostsManual, "overview"),
    ("costs-offline", ShotPage::CostsOffline, "overview"),
    ("costs-unpublished", ShotPage::CostsUnpublished, "overview"),
    ("costs-missing", ShotPage::CostsMissing, "overview"),
    ("costs-grace", ShotPage::CostsGrace, "overview"),
    ("costs-redemption", ShotPage::CostsRedemption, "overview"),
    ("costs-pinned", ShotPage::CostsPinned, "overview"),
    ("costs-narrow", ShotPage::CostsNarrow, "overview"),
    ("overview-costs", ShotPage::OverviewCosts, "overview"),
    ("overview-costs-none", ShotPage::OverviewCostsNone, "overview"),
    ("settings-costs", ShotPage::SettingsCosts, "overview"),
    ("plugins", ShotPage::Plugins, "overview"),
    ("plugins-local", ShotPage::PluginsLocal, "overview"),
    ("plugins-install", ShotPage::PluginsInstall, "overview"),
    ("plugins-running", ShotPage::PluginsRunning, "overview"),
    ("plugins-update", ShotPage::PluginsUpdate, "overview"),
    ("plugins-file", ShotPage::PluginsFile, "overview"),
    ("plugins-reader", ShotPage::PluginsReader, "overview"),
    ("plugins-refused", ShotPage::PluginsRefused, "overview"),
    ("plugins-refusals", ShotPage::PluginsRefusals, "overview"),
    ("plugins-systems", ShotPage::PluginsSystems, "overview"),
    ("plugins-failures", ShotPage::PluginsFailures, "overview"),
    ("plugins-remove", ShotPage::PluginsRemove, "overview"),
    ("plugins-narrow", ShotPage::PluginsNarrow, "overview"),
    ("plugins-narrow-install", ShotPage::PluginsNarrowInstall, "overview"),
    ("plugins-narrow-reader", ShotPage::PluginsNarrowReader, "overview"),
    ("plugins-themes", ShotPage::PluginsThemes, "overview"),
    ("plugins-commands", ShotPage::PluginsCommands, "overview"),
    ("plugins-catppuccin", ShotPage::PluginsCatppuccin, "overview"),
    ("latency-panel", ShotPage::LatencyPanel, "overview"),
    ("latency-panel-hover", ShotPage::LatencyPanelHover, "overview"),
    ("latency-panel-gap", ShotPage::LatencyPanelGap, "overview"),
    ("latency-panel-quarter", ShotPage::LatencyPanelQuarter, "overview"),
    ("latency-states-empty", ShotPage::LatencyStatesEmpty, "overview"),
    ("latency-states-absent", ShotPage::LatencyStatesAbsent, "overview"),
    ("latency-states-old", ShotPage::LatencyStatesOld, "overview"),
    ("latency-states-silent", ShotPage::LatencyStatesSilent, "overview"),
    ("latency-states-unresolved", ShotPage::LatencyStatesUnresolved, "overview"),
    ("latency-states-alerts", ShotPage::LatencyStatesAlerts, "overview"),
    ("latency-states-full", ShotPage::LatencyStatesFull, "overview"),
    ("latency-states-conflict", ShotPage::LatencyStatesConflict, "overview"),
    ("latency-states-activity", ShotPage::LatencyStatesActivity, "overview"),
    ("latency-form", ShotPage::LatencyForm, "overview"),
    ("latency-form-menu", ShotPage::LatencyFormMenu, "overview"),
    ("latency-form-address", ShotPage::LatencyFormAddress, "overview"),
    ("latency-form-ssh", ShotPage::LatencyFormSsh, "overview"),
    ("latency-form-errors", ShotPage::LatencyFormErrors, "overview"),
    ("latency-form-edit", ShotPage::LatencyFormEdit, "overview"),
    ("latency-form-delete", ShotPage::LatencyFormDelete, "overview"),
    ("latency-matrix", ShotPage::LatencyMatrix, "overview"),
    ("latency-matrix-card", ShotPage::LatencyMatrixCard, "overview"),
    ("latency-matrix-menu", ShotPage::LatencyMatrixMenu, "overview"),
    ("latency-matrix-empty", ShotPage::LatencyMatrixEmpty, "overview"),
    ("latency-matrix-many", ShotPage::LatencyMatrixMany, "overview"),
    ("latency-matrix-narrow", ShotPage::LatencyMatrixNarrow, "overview"),
    ("latency-mutual", ShotPage::LatencyMutual, "overview"),
    ("latency-mutual-agent", ShotPage::LatencyMutualAgent, "overview"),
    ("latency-widget", ShotPage::LatencyWidget, "overview"),
    ("latency-widget-target", ShotPage::LatencyWidgetTarget, "overview"),
    ("latency-widget-menu", ShotPage::LatencyWidgetMenu, "overview"),
    ("tunnel-form", ShotPage::TunnelForm, "overview"),
    ("tunnel-form-states-service", ShotPage::TunnelFormService, "overview"),
    ("tunnel-form-states-way", ShotPage::TunnelFormWay, "overview"),
    ("tunnel-form-states-errors", ShotPage::TunnelFormErrors, "overview"),
    ("tunnel-form-states-udp", ShotPage::TunnelFormUdp, "overview"),
    ("tunnel-form-states-private", ShotPage::TunnelFormPrivate, "overview"),
    ("tunnel-form-states-plain", ShotPage::TunnelFormPlain, "overview"),
    ("tunnel-form-states-wireguard", ShotPage::TunnelFormWireguard, "overview"),
    ("tunnel-form-states-standing", ShotPage::TunnelFormStanding, "overview"),
    ("tunnel-form-states-wireguard-standing", ShotPage::TunnelFormWireguardStanding, "overview"),
    ("tunnel-form-states-offline", ShotPage::TunnelFormOffline, "overview"),
    ("tunnel-form-states-absent", ShotPage::TunnelFormAbsent, "overview"),
    ("tunnel-form-states-outdated", ShotPage::TunnelFormOutdated, "overview"),
    ("tunnel-form-states-address", ShotPage::TunnelFormAddress, "overview"),
    ("tunnel-form-states-narrow", ShotPage::TunnelFormNarrow, "overview"),
    ("tunnel-confirm", ShotPage::TunnelConfirm, "overview"),
    ("tunnel-confirm-reverse", ShotPage::TunnelConfirmReverse, "overview"),
    ("tunnel-confirm-wireguard", ShotPage::TunnelConfirmWireguard, "overview"),
    ("tunnel-confirm-running", ShotPage::TunnelConfirmRunning, "overview"),
    ("tunnel-confirm-waiting", ShotPage::TunnelConfirmWaiting, "overview"),
    ("tunnel-confirm-installing", ShotPage::TunnelConfirmInstalling, "overview"),
    ("tunnel-confirm-slow", ShotPage::TunnelConfirmSlow, "overview"),
    ("tunnel-confirm-failed", ShotPage::TunnelConfirmFailed, "overview"),
    ("tunnel-confirm-install-failed", ShotPage::TunnelConfirmInstallFailed, "overview"),
    ("tunnel-confirm-done", ShotPage::TunnelConfirmDone, "overview"),
    ("tunnel-list", ShotPage::TunnelList, "overview"),
    ("tunnel-list-firewall", ShotPage::TunnelListFirewall, "overview"),
    ("tunnel-list-wireguard", ShotPage::TunnelListWireguard, "overview"),
    ("tunnel-states-connecting", ShotPage::TunnelStatesConnecting, "overview"),
    ("tunnel-states-unreachable", ShotPage::TunnelStatesUnreachable, "overview"),
    ("tunnel-states-differs", ShotPage::TunnelStatesDiffers, "overview"),
    ("tunnel-states-service", ShotPage::TunnelStatesService, "overview"),
    ("tunnel-states-limit", ShotPage::TunnelStatesLimit, "overview"),
    ("tunnel-states-wireguard-unreachable", ShotPage::TunnelStatesWireguardUnreachable, "overview"),
    ("tunnel-states-wireguard-down", ShotPage::TunnelStatesWireguardDown, "overview"),
    ("tunnel-states-wireguard-differs", ShotPage::TunnelStatesWireguardDiffers, "overview"),
    ("tunnel-states-wireguard-forwardless", ShotPage::TunnelStatesWireguardForwardless, "overview"),
    ("tunnel-states-target", ShotPage::TunnelStatesTarget, "overview"),
    ("tunnel-states-orphaned", ShotPage::TunnelStatesOrphaned, "overview"),
    ("tunnel-states-reapply", ShotPage::TunnelStatesReapply, "overview"),
    ("tunnel-states-delete", ShotPage::TunnelStatesDelete, "overview"),
    ("tunnel-states-part", ShotPage::TunnelStatesPart, "overview"),
    ("tunnel-states-uninstall", ShotPage::TunnelStatesUninstall, "overview"),
    ("topology", ShotPage::Topology, "overview"),
    ("topology-faults", ShotPage::TopologyFaults, "overview"),
    ("topology-empty", ShotPage::TopologyEmpty, "overview"),
    ("topology-many", ShotPage::TopologyMany, "overview"),
    ("topology-host", ShotPage::TopologyHost, "overview"),
    ("containers", ShotPage::Containers, "showcase"),
    ("container-images", ShotPage::ContainerImages, "showcase"),
    ("container-volumes", ShotPage::ContainerVolumes, "showcase"),
    ("container-logs", ShotPage::ContainerLogs, "showcase"),
    ("container-run", ShotPage::ContainerRun, "showcase"),
    ("container-states", ShotPage::ContainerStates, "showcase"),
    ("manage-empty", ShotPage::ManageEmpty, "welcome-empty"),
    ("manage-unselected", ShotPage::ManageUnselected, "populated"),
    ("manage-security", ShotPage::ManageSecurity, "management"),
    ("manage-security-missing", ShotPage::ManageSecurityMissing, "management"),
    ("manage-security-installing", ShotPage::ManageSecurityInstalling, "management"),
    ("manage-security-epel", ShotPage::ManageSecurityEpel, "management"),
    ("manage-security-confirm-epel", ShotPage::ManageSecurityConfirmEpel, "management"),
    ("manage-security-rhel", ShotPage::ManageSecurityRhel, "management"),
    ("manage-security-old", ShotPage::ManageSecurityOld, "management"),
    ("manage-security-stopped", ShotPage::ManageSecurityStopped, "management"),
    ("manage-security-added", ShotPage::ManageSecurityAdded, "management"),
    ("manage-security-remove", ShotPage::ManageSecurityRemove, "management"),
    ("manage-security-ban", ShotPage::ManageSecurityBan, "management"),
    ("manage-security-refused", ShotPage::ManageSecurityRefused, "management"),
    ("manage-security-jail", ShotPage::ManageSecurityJail, "management"),
    ("manage-security-ssh", ShotPage::ManageSecuritySsh, "management"),
    ("manage-security-socket", ShotPage::ManageSecuritySocket, "management"),
    ("manage-security-password", ShotPage::ManageSecurityPassword, "management"),
    ("manage-security-key", ShotPage::ManageSecurityKey, "management"),
    ("manage-security-root", ShotPage::ManageSecurityRoot, "management"),
    ("manage-security-verifying", ShotPage::ManageSecurityVerifying, "management"),
    ("manage-security-switch", ShotPage::ManageSecuritySwitch, "management"),
    ("manage-security-close", ShotPage::ManageSecurityClose, "management"),
    ("manage-security-override", ShotPage::ManageSecurityOverride, "management"),
    ("manage-security-reverted", ShotPage::ManageSecurityReverted, "management"),
    ("manage-security-logins", ShotPage::ManageSecurityLogins, "management"),
    ("manage-security-truncated", ShotPage::ManageSecurityTruncated, "management"),
    ("manage-security-loading", ShotPage::ManageSecurityLoading, "management"),
    ("manage-security-empty", ShotPage::ManageSecurityEmpty, "management"),
    ("manage-security-rules", ShotPage::ManageSecurityRules, "management"),
    ("manage-security-policy", ShotPage::ManageSecurityPolicy, "management"),
    ("manage-security-zone", ShotPage::ManageSecurityZone, "management"),
    ("manage-security-outbound", ShotPage::ManageSecurityOutbound, "management"),
    ("manage-security-old-firewall", ShotPage::ManageSecurityOldFirewall, "management"),
    ("manage-security-ping", ShotPage::ManageSecurityPing, "management"),
    ("manage-security-site", ShotPage::ManageSecuritySite, "management"),
    ("manage-security-site-custom", ShotPage::ManageSecuritySiteCustom, "management"),
    ("manage-security-site-direct", ShotPage::ManageSecuritySiteDirect, "management"),
    ("manage-security-site-missing", ShotPage::ManageSecuritySiteMissing, "management"),
    ("manage-security-site-pending", ShotPage::ManageSecuritySitePending, "management"),
    ("manage-firewall", ShotPage::ManageFirewall, "management"),
    ("manage-firewall-add", ShotPage::ManageFirewallAdd, "management"),
    ("manage-firewall-edit", ShotPage::ManageFirewallEdit, "management"),
    ("manage-firewall-reverted", ShotPage::ManageFirewallReverted, "management"),
    ("manage-firewalld", ShotPage::ManageFirewalld, "management"),
    ("manage-install-stale", ShotPage::ManageInstallStale, "management"),
    ("manage-upgrade-confirm", ShotPage::ManageUpgradeConfirm, "management"),
    ("manage-include-confirm", ShotPage::ManageIncludeConfirm, "management"),
    ("manage-include-manual", ShotPage::ManageIncludeManual, "management"),
    ("manage-firewall-absent", ShotPage::ManageFirewallAbsent, "management"),
    ("manage-package-version", ShotPage::ManagePackageVersion, "management"),
    ("manage-site-stats", ShotPage::ManageSiteStats, "management"),
    ("manage-site-stats-errors", ShotPage::ManageSiteStatsErrors, "management"),
    ("manage-site-stats-empty", ShotPage::ManageSiteStatsEmpty, "management"),
    ("manage-plugins", ShotPage::ManagePlugins, "overview"),
    ("manage-plugins-empty", ShotPage::ManagePluginsEmpty, "overview"),
    ("manage-plugins-page", ShotPage::ManagePluginsPage, "management"),
    ("manage-plugins-redis", ShotPage::ManagePluginsRedis, "management"),
    ("manage-plugins-stopped", ShotPage::ManagePluginsStopped, "management"),
    ("manage-plugins-delete", ShotPage::ManagePluginsDelete, "management"),
    ("manage-plugins-memory", ShotPage::ManagePluginsMemory, "management"),
    ("manage-plugins-access", ShotPage::ManagePluginsAccess, "management"),
    ("manage-plugins-field-error", ShotPage::ManagePluginsFieldError, "management"),
    ("manage-plugins-refused-form", ShotPage::ManagePluginsRefusedForm, "management"),
    ("manage-plugins-running", ShotPage::ManagePluginsRunning, "management"),
    ("manage-plugins-script", ShotPage::ManagePluginsScript, "management"),
    ("manage-plugins-done", ShotPage::ManagePluginsDone, "management"),
    ("manage-plugins-install-failed", ShotPage::ManagePluginsInstallFailed, "management"),
    ("manage-plugins-update-failed", ShotPage::ManagePluginsUpdateFailed, "management"),
    ("manage-plugins-uninstall-failed", ShotPage::ManagePluginsUninstallFailed, "management"),
    ("manage-plugins-damaged", ShotPage::ManagePluginsDamaged, "management"),
    ("manage-plugins-uninstall", ShotPage::ManagePluginsUninstall, "management"),
    ("manage-plugins-uninstall-data", ShotPage::ManagePluginsUninstallData, "management"),
    ("manage-plugins-force", ShotPage::ManagePluginsForce, "management"),
    ("manage-plugins-narrow-page", ShotPage::ManagePluginsNarrowPage, "management"),
    ("manage-plugins-narrow-form", ShotPage::ManagePluginsNarrowForm, "management"),
    ("manage-plugins-narrow-task", ShotPage::ManagePluginsNarrowTask, "management"),
    ("manage-sites", ShotPage::ManageSites, "management"),
    ("manage-sites-manual", ShotPage::ManageSitesManual, "management"),
    ("manage-sites-form", ShotPage::ManageSitesForm, "management"),
    ("manage-sites-static", ShotPage::ManageSitesStatic, "management"),
    ("manage-sites-redirect", ShotPage::ManageSitesRedirect, "management"),
    ("manage-sites-config", ShotPage::ManageSitesConfig, "management"),
    ("manage-sites-rejected", ShotPage::ManageSitesRejected, "management"),
    ("manage-sites-history", ShotPage::ManageSitesHistory, "management"),
    ("manage-sites-disable", ShotPage::ManageSitesDisable, "management"),
    ("manage-sites-delete", ShotPage::ManageSitesDelete, "management"),
    ("manage-sites-edited", ShotPage::ManageSitesEdited, "management"),
    ("manage-sites-missing", ShotPage::ManageSitesMissing, "management"),
    ("manage-sites-absent", ShotPage::ManageSitesAbsent, "management"),
    ("manage-sites-unsupported", ShotPage::ManageSitesUnsupported, "management"),
    ("manage-sites-installing", ShotPage::ManageSitesInstalling, "management"),
    ("manage-sites-slow", ShotPage::ManageSitesSlow, "management"),
    ("manage-sites-installed", ShotPage::ManageSitesInstalled, "management"),
    ("manage-sites-failed", ShotPage::ManageSitesFailed, "management"),
    ("manage-sites-unmanaged", ShotPage::ManageSitesUnmanaged, "management"),
    ("manage-sites-no-directory", ShotPage::ManageSitesNoDirectory, "management"),
    ("manage-sites-incomplete", ShotPage::ManageSitesIncomplete, "management"),
    ("manage-sites-broken", ShotPage::ManageSitesBroken, "management"),
    ("manage-sites-stopped", ShotPage::ManageSitesStopped, "management"),
    ("manage-sites-restored", ShotPage::ManageSitesRestored, "management"),
    ("manage-sites-restore-failed", ShotPage::ManageSitesRestoreFailed, "management"),
    ("manage-sites-firewall", ShotPage::ManageSitesFirewall, "management"),
    ("manage-sites-selinux", ShotPage::ManageSitesSelinux, "management"),
    ("manage-sites-unloaded", ShotPage::ManageSitesUnloaded, "management"),
    ("manage-sites-cert-upload", ShotPage::ManageSitesCertUpload, "management"),
    ("manage-sites-cert-replace", ShotPage::ManageSitesCertReplace, "management"),
    ("manage-cert-issue", ShotPage::ManageCertIssue, "management"),
    ("manage-cert-issue-cloudflare", ShotPage::ManageCertIssueCloudflare, "management"),
    ("manage-cert-issue-manual", ShotPage::ManageCertIssueManual, "management"),
    ("manage-cert-issue-progress", ShotPage::ManageCertIssueProgress, "management"),
    ("manage-cert-issue-waiting", ShotPage::ManageCertIssueWaiting, "management"),
    ("manage-cert-issue-pending", ShotPage::ManageCertIssuePending, "management"),
    ("manage-cert-issue-cloud-progress", ShotPage::ManageCertIssueCloudProgress, "management"),
    ("manage-cert-issue-done", ShotPage::ManageCertIssueDone, "management"),
    ("manage-cert-issue-manual-done", ShotPage::ManageCertIssueManualDone, "management"),
    ("manage-cert-issue-staging", ShotPage::ManageCertIssueStaging, "management"),
    ("manage-cert-issue-undeployed", ShotPage::ManageCertIssueUndeployed, "management"),
    ("manage-cert-issue-redirect", ShotPage::ManageCertIssueRedirect, "management"),
    ("manage-cert-issue-missing", ShotPage::ManageCertIssueMissing, "management"),
    ("manage-cert-issue-authorization", ShotPage::ManageCertIssueAuthorization, "management"),
    ("manage-cert-issue-limit", ShotPage::ManageCertIssueLimit, "management"),
    ("manage-cert-issue-timeout", ShotPage::ManageCertIssueTimeout, "management"),
    ("manage-cert-issue-detail", ShotPage::ManageCertIssueDetail, "management"),
    ("manage-cert-issue-cloud-detail", ShotPage::ManageCertIssueCloudDetail, "management"),
    ("manage-cert-issue-manual-detail", ShotPage::ManageCertIssueManualDetail, "management"),
    ("manage-cert-issue-renew-failed", ShotPage::ManageCertIssueRenewFailed, "management"),
    ("manage-cert-issue-early", ShotPage::ManageCertIssueEarly, "management"),
    ("manage-cert-issue-replace", ShotPage::ManageCertIssueReplace, "management"),
    ("manage-cert-issue-deploy-detail", ShotPage::ManageCertIssueDeployDetail, "management"),
    ("manage-cert-issue-site-form", ShotPage::ManageCertIssueSiteForm, "management"),
    ("manage-cert-issue-site-menu", ShotPage::ManageCertIssueSiteMenu, "management"),
    ("manage-cert-issue-site-progress", ShotPage::ManageCertIssueSiteProgress, "management"),
    ("manage-cert-issue-site-done", ShotPage::ManageCertIssueSiteDone, "management"),
    ("manage-cert-issue-site-failed", ShotPage::ManageCertIssueSiteFailed, "management"),
    ("manage-cert-issue-site-conflict", ShotPage::ManageCertIssueSiteConflict, "management"),
    ("manage-cert-issue-site-resume", ShotPage::ManageCertIssueSiteResume, "management"),
    ("manage-certs", ShotPage::ManageCerts, "management"),
    ("manage-cert-renewed", ShotPage::ManageCertRenewed, "management"),
    ("manage-mac", ShotPage::ManageMac, "management"),
    ("manage", ShotPage::Manage, "management"),
    ("manage-rail", ShotPage::ManageRail, "management"),
    ("manage-cron", ShotPage::ManageCron, "management"),
    ("manage-cron-edit", ShotPage::ManageCronEdit, "management"),
    ("manage-logs", ShotPage::ManageLogs, "management"),
    ("manage-states", ShotPage::ManageStates, "management"),
    ("manage-confirm-ssh", ShotPage::ManageConfirmSSH, "management"),
    ("forwards", ShotPage::Forwards, "showcase"),
    ("editor", ShotPage::Editor, "showcase"),
    ("editor-advanced", ShotPage::EditorAdvanced, "showcase"),
    ("win-setup", ShotPage::WinSetup, "overview"),
    ("win-setup-filled", ShotPage::WinSetupFilled, "overview"),
    ("win-setup-error", ShotPage::WinSetupError, "overview"),
    ("desktops", ShotPage::Desktops, "overview"),
    ("desktops-states", ShotPage::DesktopsStates, "overview"),
    ("desktops-many", ShotPage::DesktopsMany, "overview"),
    ("desktops-only", ShotPage::DesktopsOnly, "overview"),
    ("desktops-inspector-closed", ShotPage::DesktopsInspectorClosed, "overview"),
    ("desktops-narrow", ShotPage::DesktopsNarrow, "overview"),
    ("desktops-states-more", ShotPage::DesktopsStatesMore, "overview"),
    ("desktops-hover", ShotPage::DesktopsHover, "overview"),
    ("desktops-installing", ShotPage::DesktopsInstalling, "overview"),
    ("desktops-menu", ShotPage::DesktopsMenu, "overview"),
    ("desktops-columns", ShotPage::DesktopsColumns, "overview"),
    ("desktops-as-rows", ShotPage::DesktopsAsRows, "overview"),
    ("desktops-collapsed", ShotPage::DesktopsCollapsed, "overview"),
    ("win-setup-entry", ShotPage::WinSetupEntry, "overview"),
    ("win-setup-any", ShotPage::WinSetupAny, "overview"),
    ("win-setup-busy", ShotPage::WinSetupBusy, "overview"),
    ("win-setup-unreachable", ShotPage::WinSetupUnreachable, "overview"),
    ("win-setup-mismatch", ShotPage::WinSetupMismatch, "overview"),
    ("windows-agent-states", ShotPage::WindowsAgentStates, "overview"),
    ("windows-agent-uninstall", ShotPage::WindowsAgentUninstall, "overview"),
    ("files-windows", ShotPage::FilesWindows, "overview"),
    ("manage-windows", ShotPage::ManageWindows, "overview"),
    ("processes-windows-menu", ShotPage::ProcessesWindowsMenu, "overview"),
    ("account-signed-out", ShotPage::AccountSignedOut, "showcase"),
    ("account-signed-in", ShotPage::AccountSignedIn, "showcase"),
    ("account-states", ShotPage::AccountStates, "showcase"),
    ("add-device", ShotPage::AddDevice, "showcase"),
    ("cloud-restore", ShotPage::CloudRestore, "showcase"),
    ("recovery-reminder", ShotPage::RecoveryReminder, "showcase"),
    ("ai-keys", ShotPage::AiKeys, "showcase"),
    ("ai-secrets", ShotPage::AiSecrets, "showcase"),
    ("ai-secret-edit", ShotPage::AiSecretEdit, "showcase"),
    ("ai-secret-imported", ShotPage::AiSecretImported, "showcase"),
    ("ai-calls", ShotPage::AiCalls, "showcase"),
    ("ai-clients", ShotPage::AiClients, "showcase"),
    ("ai-key-created", ShotPage::AiKeyCreated, "showcase"),
    ("ai-key-desktop", ShotPage::AiKeyDesktop, "showcase"),
    ("ai-key-desktop-read-only", ShotPage::AiKeyDesktopReadOnly, "showcase"),
    ("ai-key-desktop-detail", ShotPage::AiKeyDesktopDetail, "showcase"),
    ("ai-calls-desktop", ShotPage::AiCallsDesktop, "showcase"),
    ("host-desktop-access", ShotPage::HostDesktopAccess, "overview"),
    ("host-desktop-stopped", ShotPage::HostDesktopStopped, "overview"),
];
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
    pub(crate) fn after_transition(self, motion: rokan_app::theme::MotionTokens, window: &Window) {
        let duration = motion.page.max(motion.appear_opacity).max(motion.appear_transform).max(motion.reduced_fade);
        window.on_next_frame(move |w, cx| {
            w.spawn(cx, async move |cx| {
                cx.background_executor().timer(std::time::Duration::from_secs_f64(duration)).await;
                let _ = cx.update(|w, _| self.ready(w));
            })
            .detach();
        });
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
#[test]
fn shot_pages_match_mac() {
    for (page, expected) in [
        ("welcome", "first-run"),
        ("welcome-empty", "welcome-empty"),
        ("keystore-unavailable", "keystore-unavailable"),
        ("tooltip-topbar", "overview"),
        ("overview", "overview"),
        ("tray", "overview"),
        ("pinned", "showcase"),
        ("settings-tray", "showcase"),
        ("overview-narrow", "overview"),
        ("overview-collapsed", "overview"),
        ("sidebar-host-menu", "overview"),
        ("tooltip-host-cell", "overview"),
        ("columns", "overview"),
        ("batch-results", "showcase"),
        ("lock", "locked"),
        ("settings-security", "showcase"),
        ("settings-keys", "showcase"),
        ("settings-known-hosts", "showcase"),
        ("import", "showcase"),
        ("settings", "showcase"),
        ("settings-terminal", "showcase"),
        ("settings-shortcuts", "showcase"),
        ("settings-about", "showcase"),
        ("settings-about-available", "showcase"),
        ("settings-about-downloading", "showcase"),
        ("settings-about-failed", "showcase"),
        ("update-available", "showcase"),
        ("update-downloading", "showcase"),
        ("update-narrow", "showcase"),
        ("update-hidden", "showcase"),
        ("quick-commands", "showcase"),
        ("terminal", "overview"),
        ("split-menu", "overview"),
        ("tab-menu", "overview"),
        ("command-bar-menu", "overview"),
        ("tooltip-terminal-tab", "overview"),
        ("files-permissions", "overview"),
        ("search-files", "showcase"),
        ("transfers", "overview"),
        ("transfers-popover", "overview"),
        ("transfer-detail", "overview"),
        ("monitor-local", "showcase"),
        ("widgets", "showcase"),
        ("agent-states", "management"),
        ("sudo-prompt", "management"),
        ("agent-uninstall", "management"),
        ("system-config", "showcase"),
        ("process-bars", "overview"),
        ("bench-confirm", "management"),
        ("bench-result", "management"),
        ("bench-compare", "management"),
        ("route-out", "management"),
        ("route-back", "management"),
        ("route-servers", "management"),
        ("route-proxy", "management"),
        ("route-silent", "management"),
        ("route-offline", "management"),
        ("route-agent", "management"),
        ("route-narrow", "management"),
        ("costs", "overview"),
        ("costs-unrecorded", "overview"),
        ("costs-add", "overview"),
        ("costs-form-host", "overview"),
        ("costs-form-usage", "overview"),
        ("costs-form-custom", "overview"),
        ("costs-form-renew", "overview"),
        ("costs-form-domain", "overview"),
        ("costs-form-delete", "overview"),
        ("costs-calendar", "overview"),
        ("costs-hosts-menu", "overview"),
        ("costs-empty", "overview"),
        ("costs-failed", "overview"),
        ("costs-manual", "overview"),
        ("costs-offline", "overview"),
        ("costs-unpublished", "overview"),
        ("costs-missing", "overview"),
        ("costs-grace", "overview"),
        ("costs-redemption", "overview"),
        ("costs-pinned", "overview"),
        ("costs-narrow", "overview"),
        ("overview-costs", "overview"),
        ("overview-costs-none", "overview"),
        ("settings-costs", "overview"),
        ("plugins", "overview"),
        ("plugins-local", "overview"),
        ("plugins-install", "overview"),
        ("plugins-running", "overview"),
        ("plugins-update", "overview"),
        ("plugins-file", "overview"),
        ("plugins-reader", "overview"),
        ("plugins-refused", "overview"),
        ("plugins-refusals", "overview"),
        ("plugins-systems", "overview"),
        ("plugins-failures", "overview"),
        ("plugins-remove", "overview"),
        ("plugins-narrow", "overview"),
        ("plugins-narrow-install", "overview"),
        ("plugins-narrow-reader", "overview"),
        ("plugins-themes", "overview"),
        ("plugins-commands", "overview"),
        ("plugins-catppuccin", "overview"),
        ("latency-panel", "overview"),
        ("latency-panel-hover", "overview"),
        ("latency-panel-gap", "overview"),
        ("latency-panel-quarter", "overview"),
        ("latency-states-empty", "overview"),
        ("latency-states-absent", "overview"),
        ("latency-states-old", "overview"),
        ("latency-states-silent", "overview"),
        ("latency-states-unresolved", "overview"),
        ("latency-states-alerts", "overview"),
        ("latency-states-full", "overview"),
        ("latency-states-conflict", "overview"),
        ("latency-states-activity", "overview"),
        ("latency-form", "overview"),
        ("latency-form-menu", "overview"),
        ("latency-form-address", "overview"),
        ("latency-form-ssh", "overview"),
        ("latency-form-errors", "overview"),
        ("latency-form-edit", "overview"),
        ("latency-form-delete", "overview"),
        ("latency-matrix", "overview"),
        ("latency-matrix-card", "overview"),
        ("latency-matrix-menu", "overview"),
        ("latency-matrix-empty", "overview"),
        ("latency-matrix-many", "overview"),
        ("latency-matrix-narrow", "overview"),
        ("latency-mutual", "overview"),
        ("latency-mutual-agent", "overview"),
        ("latency-widget", "overview"),
        ("latency-widget-target", "overview"),
        ("latency-widget-menu", "overview"),
        ("tunnel-form", "overview"),
        ("tunnel-form-states-service", "overview"),
        ("tunnel-form-states-way", "overview"),
        ("tunnel-form-states-errors", "overview"),
        ("tunnel-form-states-udp", "overview"),
        ("tunnel-form-states-private", "overview"),
        ("tunnel-form-states-plain", "overview"),
        ("tunnel-form-states-wireguard", "overview"),
        ("tunnel-form-states-standing", "overview"),
        ("tunnel-form-states-wireguard-standing", "overview"),
        ("tunnel-form-states-offline", "overview"),
        ("tunnel-form-states-absent", "overview"),
        ("tunnel-form-states-outdated", "overview"),
        ("tunnel-form-states-address", "overview"),
        ("tunnel-form-states-narrow", "overview"),
        ("tunnel-confirm", "overview"),
        ("tunnel-confirm-reverse", "overview"),
        ("tunnel-confirm-wireguard", "overview"),
        ("tunnel-confirm-running", "overview"),
        ("tunnel-confirm-waiting", "overview"),
        ("tunnel-confirm-installing", "overview"),
        ("tunnel-confirm-slow", "overview"),
        ("tunnel-confirm-failed", "overview"),
        ("tunnel-confirm-install-failed", "overview"),
        ("tunnel-confirm-done", "overview"),
        ("tunnel-list", "overview"),
        ("tunnel-list-firewall", "overview"),
        ("tunnel-list-wireguard", "overview"),
        ("tunnel-states-connecting", "overview"),
        ("tunnel-states-unreachable", "overview"),
        ("tunnel-states-differs", "overview"),
        ("tunnel-states-service", "overview"),
        ("tunnel-states-limit", "overview"),
        ("tunnel-states-wireguard-unreachable", "overview"),
        ("tunnel-states-wireguard-down", "overview"),
        ("tunnel-states-wireguard-differs", "overview"),
        ("tunnel-states-wireguard-forwardless", "overview"),
        ("tunnel-states-target", "overview"),
        ("tunnel-states-orphaned", "overview"),
        ("tunnel-states-reapply", "overview"),
        ("tunnel-states-delete", "overview"),
        ("tunnel-states-part", "overview"),
        ("tunnel-states-uninstall", "overview"),
        ("topology", "overview"),
        ("topology-faults", "overview"),
        ("topology-empty", "overview"),
        ("topology-many", "overview"),
        ("topology-host", "overview"),
        ("containers", "showcase"),
        ("container-images", "showcase"),
        ("container-volumes", "showcase"),
        ("container-logs", "showcase"),
        ("container-run", "showcase"),
        ("container-states", "showcase"),
        ("manage-empty", "welcome-empty"),
        ("manage-unselected", "populated"),
        ("manage-security", "management"),
        ("manage-security-missing", "management"),
        ("manage-security-installing", "management"),
        ("manage-security-epel", "management"),
        ("manage-security-confirm-epel", "management"),
        ("manage-security-rhel", "management"),
        ("manage-security-old", "management"),
        ("manage-security-stopped", "management"),
        ("manage-security-added", "management"),
        ("manage-security-remove", "management"),
        ("manage-security-ban", "management"),
        ("manage-security-refused", "management"),
        ("manage-security-jail", "management"),
        ("manage-security-ssh", "management"),
        ("manage-security-socket", "management"),
        ("manage-security-password", "management"),
        ("manage-security-key", "management"),
        ("manage-security-root", "management"),
        ("manage-security-verifying", "management"),
        ("manage-security-switch", "management"),
        ("manage-security-close", "management"),
        ("manage-security-override", "management"),
        ("manage-security-reverted", "management"),
        ("manage-security-logins", "management"),
        ("manage-security-truncated", "management"),
        ("manage-security-loading", "management"),
        ("manage-security-empty", "management"),
        ("manage-security-rules", "management"),
        ("manage-security-policy", "management"),
        ("manage-security-zone", "management"),
        ("manage-security-outbound", "management"),
        ("manage-security-old-firewall", "management"),
        ("manage-security-ping", "management"),
        ("manage-security-site", "management"),
        ("manage-security-site-custom", "management"),
        ("manage-security-site-direct", "management"),
        ("manage-security-site-missing", "management"),
        ("manage-security-site-pending", "management"),
        ("manage-firewall", "management"),
        ("manage-firewall-add", "management"),
        ("manage-firewall-edit", "management"),
        ("manage-firewall-reverted", "management"),
        ("manage-firewalld", "management"),
        ("manage-install-stale", "management"),
        ("manage-upgrade-confirm", "management"),
        ("manage-include-confirm", "management"),
        ("manage-include-manual", "management"),
        ("manage-firewall-absent", "management"),
        ("manage-package-version", "management"),
        ("manage-site-stats", "management"),
        ("manage-site-stats-errors", "management"),
        ("manage-site-stats-empty", "management"),
        ("manage-plugins", "overview"),
        ("manage-plugins-empty", "overview"),
        ("manage-plugins-page", "management"),
        ("manage-plugins-redis", "management"),
        ("manage-plugins-stopped", "management"),
        ("manage-plugins-delete", "management"),
        ("manage-plugins-memory", "management"),
        ("manage-plugins-access", "management"),
        ("manage-plugins-field-error", "management"),
        ("manage-plugins-refused-form", "management"),
        ("manage-plugins-running", "management"),
        ("manage-plugins-script", "management"),
        ("manage-plugins-done", "management"),
        ("manage-plugins-install-failed", "management"),
        ("manage-plugins-update-failed", "management"),
        ("manage-plugins-uninstall-failed", "management"),
        ("manage-plugins-damaged", "management"),
        ("manage-plugins-uninstall", "management"),
        ("manage-plugins-uninstall-data", "management"),
        ("manage-plugins-force", "management"),
        ("manage-plugins-narrow-page", "management"),
        ("manage-plugins-narrow-form", "management"),
        ("manage-plugins-narrow-task", "management"),
        ("manage-sites", "management"),
        ("manage-sites-manual", "management"),
        ("manage-sites-form", "management"),
        ("manage-sites-static", "management"),
        ("manage-sites-redirect", "management"),
        ("manage-sites-config", "management"),
        ("manage-sites-rejected", "management"),
        ("manage-sites-history", "management"),
        ("manage-sites-disable", "management"),
        ("manage-sites-delete", "management"),
        ("manage-sites-edited", "management"),
        ("manage-sites-missing", "management"),
        ("manage-sites-absent", "management"),
        ("manage-sites-unsupported", "management"),
        ("manage-sites-installing", "management"),
        ("manage-sites-slow", "management"),
        ("manage-sites-installed", "management"),
        ("manage-sites-failed", "management"),
        ("manage-sites-unmanaged", "management"),
        ("manage-sites-no-directory", "management"),
        ("manage-sites-incomplete", "management"),
        ("manage-sites-broken", "management"),
        ("manage-sites-stopped", "management"),
        ("manage-sites-restored", "management"),
        ("manage-sites-restore-failed", "management"),
        ("manage-sites-firewall", "management"),
        ("manage-sites-selinux", "management"),
        ("manage-sites-unloaded", "management"),
        ("manage-sites-cert-upload", "management"),
        ("manage-sites-cert-replace", "management"),
        ("manage-cert-issue", "management"),
        ("manage-cert-issue-cloudflare", "management"),
        ("manage-cert-issue-manual", "management"),
        ("manage-cert-issue-progress", "management"),
        ("manage-cert-issue-waiting", "management"),
        ("manage-cert-issue-pending", "management"),
        ("manage-cert-issue-cloud-progress", "management"),
        ("manage-cert-issue-done", "management"),
        ("manage-cert-issue-manual-done", "management"),
        ("manage-cert-issue-staging", "management"),
        ("manage-cert-issue-undeployed", "management"),
        ("manage-cert-issue-redirect", "management"),
        ("manage-cert-issue-missing", "management"),
        ("manage-cert-issue-authorization", "management"),
        ("manage-cert-issue-limit", "management"),
        ("manage-cert-issue-timeout", "management"),
        ("manage-cert-issue-detail", "management"),
        ("manage-cert-issue-cloud-detail", "management"),
        ("manage-cert-issue-manual-detail", "management"),
        ("manage-cert-issue-renew-failed", "management"),
        ("manage-cert-issue-early", "management"),
        ("manage-cert-issue-replace", "management"),
        ("manage-cert-issue-deploy-detail", "management"),
        ("manage-cert-issue-site-form", "management"),
        ("manage-cert-issue-site-menu", "management"),
        ("manage-cert-issue-site-progress", "management"),
        ("manage-cert-issue-site-done", "management"),
        ("manage-cert-issue-site-failed", "management"),
        ("manage-cert-issue-site-conflict", "management"),
        ("manage-cert-issue-site-resume", "management"),
        ("manage-certs", "management"),
        ("manage-cert-renewed", "management"),
        ("manage-mac", "management"),
        ("manage", "management"),
        ("manage-rail", "management"),
        ("manage-cron", "management"),
        ("manage-cron-edit", "management"),
        ("manage-logs", "management"),
        ("manage-states", "management"),
        ("manage-confirm-ssh", "management"),
        ("forwards", "showcase"),
        ("editor", "showcase"),
        ("editor-advanced", "showcase"),
        ("win-setup", "overview"),
        ("win-setup-filled", "overview"),
        ("win-setup-error", "overview"),
        ("desktops", "overview"),
        ("desktops-states", "overview"),
        ("desktops-many", "overview"),
        ("desktops-only", "overview"),
        ("desktops-inspector-closed", "overview"),
        ("desktops-narrow", "overview"),
        ("desktops-states-more", "overview"),
        ("desktops-hover", "overview"),
        ("desktops-installing", "overview"),
        ("desktops-menu", "overview"),
        ("desktops-columns", "overview"),
        ("desktops-as-rows", "overview"),
        ("desktops-collapsed", "overview"),
        ("win-setup-entry", "overview"),
        ("win-setup-any", "overview"),
        ("win-setup-busy", "overview"),
        ("win-setup-unreachable", "overview"),
        ("win-setup-mismatch", "overview"),
        ("windows-agent-states", "overview"),
        ("windows-agent-uninstall", "overview"),
        ("files-windows", "overview"),
        ("manage-windows", "overview"),
        ("processes-windows-menu", "overview"),
        ("account-signed-out", "showcase"),
        ("account-signed-in", "showcase"),
        ("account-states", "showcase"),
        ("add-device", "showcase"),
        ("cloud-restore", "showcase"),
        ("recovery-reminder", "showcase"),
        ("ai-keys", "showcase"),
        ("ai-secrets", "showcase"),
        ("ai-secret-edit", "showcase"),
        ("ai-secret-imported", "showcase"),
        ("ai-calls", "showcase"),
        ("ai-clients", "showcase"),
        ("ai-key-created", "showcase"),
    ] {
        assert_eq!(scenario(ShotPage::parse(page).unwrap()), expected);
    }
}

async fn prepare_terminal(
    page: ShotPage,
    name: &'static str,
    mut feeds: [Feed; 2],
    shell: Entity<Shell>,
    store: Entity<crate::bridge::Store>,
    cx: &mut gpui_kit::AsyncWindowContext,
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
