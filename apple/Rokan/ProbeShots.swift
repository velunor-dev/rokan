// Captures mock pages for visual comparison. scripts/shots.sh extracts and evaluates the standalone ShotPage
// declaration in Debug order. Keep it self-contained and pair each page with its required launch scenario.
// NSEvent.mouseEvent defaults to button zero even for rightMouseUp, which can activate the underlying SwiftUI button.
// Keep the window uncovered for display links and inspector updates. Allow two listings for process CPU because the first has no baseline.
// The monitor updates an old agent by itself, and what that attempt says would stand in the form of a forward. An agent
// that is installed but does not run is as good as an old one there, and nothing is tried with it.
// Failed vault opens release the directory lock. A language switch then applies in memory but cannot be saved.
// mockOverview returns when the core is ready; the stores get its sessions a moment later.
// An unfocused terminal draws more slowly than the window. Wait for the sample row before capturing it.
// Idle windows can stop delivering display ticks. Allow two refresh intervals for layout
// after transitions finish, regardless of unrelated cursor, chart or system layer updates.
// Scale the container on small screens to preserve dock layout width. Composite sheets via screen coordinates
// at backing scale. The local plugin is package::write of the agent's fixtures/plugins/fixture
// (see plugin("1.0.0") in crates/agent/tests/e2e_plugins.rs). ShotHost substitutes for system status items. Shut down directly to avoid quit prompts.
#if ROKAN_MOCK
import AppKit
import Darwin
import RokanCore
import RokanKit
import RokanTerminal
import RokanViews
import SwiftUI

enum ShotPage: String, CaseIterable {
    case overview
    case overviewNarrow = "overview-narrow"
    case overviewCollapsed = "overview-collapsed"
    case columns, tray, pinned, lock, terminal
    case splitMenu = "split-menu"
    case sidebarHostMenu = "sidebar-host-menu"
    case tabMenu = "tab-menu"
    case commandBarMenu = "command-bar-menu"
    case processBars = "process-bars"
    case manageEmpty = "manage-empty"
    case manageUnselected = "manage-unselected"
    case filesPermissions = "files-permissions"
    case transfers, forwards, settings
    case transfersPopover = "transfers-popover"
    case settingsMenuBar = "settings-menu-bar"
    case settingsTerminal = "settings-terminal"
    case settingsSecurity = "settings-security"
    case settingsKeys = "settings-keys"
    case settingsKnownHosts = "settings-known-hosts"
    case settingsShortcuts = "settings-shortcuts"
    case settingsAbout = "settings-about"
    case settingsAboutComponents = "settings-about-components"
    case settingsAboutComponentsFailed = "settings-about-components-failed"
    case settingsAboutComponentsMissing = "settings-about-components-missing"
    case updateAvailable = "update-available"
    case updateDownloading = "update-downloading"
    case updateNarrow = "update-narrow"
    case updateHidden = "update-hidden"
    #if !ROKAN_PERF
    case recoveryReminder = "recovery-reminder"
    case accountSignedOut = "account-signed-out"
    case accountSignedIn = "account-signed-in"
    case accountStates = "account-states"
    case addDevice = "add-device"
    case cloudRestore = "cloud-restore"
    #endif
    case searchFiles = "search-files"
    case editor
    case editorAdvanced = "editor-advanced"
    #if !ROKAN_PERF
    case tooltipHostCell = "tooltip-host-cell"
    case tooltipTerminalTab = "tooltip-terminal-tab"
    case tooltipTopbar = "tooltip-topbar"
    case aiKeys = "ai-keys"
    case aiSecrets = "ai-secrets"
    case aiSecretEdit = "ai-secret-edit"
    case aiSecretImported = "ai-secret-imported"
    case aiCalls = "ai-calls"
    case aiClients = "ai-clients"
    case aiKeyCreated = "ai-key-created"
    case aiCallsDesktop = "ai-calls-desktop"
    case aiKeyDesktop = "ai-key-desktop"
    case aiKeyDesktopReadOnly = "ai-key-desktop-read-only"
    case aiKeyDesktopDetail = "ai-key-desktop-detail"
    case agentStates = "agent-states"
    case sudoPrompt = "sudo-prompt"
    case agentUninstall = "agent-uninstall"
    case manageSecurity = "manage-security"
    case manageSecurityMissing = "manage-security-missing"
    case manageSecurityInstalling = "manage-security-installing"
    case manageSecurityEpel = "manage-security-epel"
    case manageSecurityConfirmEpel = "manage-security-confirm-epel"
    case manageSecurityRhel = "manage-security-rhel"
    case manageSecurityOld = "manage-security-old"
    case manageSecurityStopped = "manage-security-stopped"
    case manageSecurityAdded = "manage-security-added"
    case manageSecurityRemove = "manage-security-remove"
    case manageSecurityBan = "manage-security-ban"
    case manageSecurityRefused = "manage-security-refused"
    case manageSecurityJail = "manage-security-jail"
    case manageSecuritySsh = "manage-security-ssh"
    case manageSecuritySocket = "manage-security-socket"
    case manageSecurityPassword = "manage-security-password"
    case manageSecurityKey = "manage-security-key"
    case manageSecurityRoot = "manage-security-root"
    case manageSecurityVerifying = "manage-security-verifying"
    case manageSecuritySwitch = "manage-security-switch"
    case manageSecurityClose = "manage-security-close"
    case manageSecurityOverride = "manage-security-override"
    case manageSecurityReverted = "manage-security-reverted"
    case manageSecurityLogins = "manage-security-logins"
    case manageSecurityTruncated = "manage-security-truncated"
    case manageSecurityLoading = "manage-security-loading"
    case manageSecurityEmpty = "manage-security-empty"
    case manageSecurityRules = "manage-security-rules"
    case manageSecurityForwards = "manage-security-forwards"
    case manageSecurityPolicy = "manage-security-policy"
    case manageSecurityZone = "manage-security-zone"
    case manageSecurityOutbound = "manage-security-outbound"
    case manageSecurityOldFirewall = "manage-security-old-firewall"
    case manageSecurityPing = "manage-security-ping"
    case manageSecuritySite = "manage-security-site"
    case manageSecuritySiteCustom = "manage-security-site-custom"
    case manageSecuritySiteDirect = "manage-security-site-direct"
    case manageSecuritySiteMissing = "manage-security-site-missing"
    case manageSecuritySitePending = "manage-security-site-pending"
    case manageFirewall = "manage-firewall"
    case manageFirewallAdd = "manage-firewall-add"
    case manageFirewallEdit = "manage-firewall-edit"
    case manageFirewallReverted = "manage-firewall-reverted"
    case manageFirewalld = "manage-firewalld"
    case manageInstallStale = "manage-install-stale"
    case manageUpgradeConfirm = "manage-upgrade-confirm"
    case manageIncludeConfirm = "manage-include-confirm"
    case manageIncludeManual = "manage-include-manual"
    case manageFirewallAbsent = "manage-firewall-absent"
    case managePackageVersion = "manage-package-version"
    case manageSiteStats = "manage-site-stats"
    case manageSiteStatsErrors = "manage-site-stats-errors"
    case manageSiteStatsEmpty = "manage-site-stats-empty"
    case managePlugins = "manage-plugins"
    case managePluginsEmpty = "manage-plugins-empty"
    case managePluginsPage = "manage-plugins-page"
    case managePluginsRedis = "manage-plugins-redis"
    case managePluginsStopped = "manage-plugins-stopped"
    case managePluginsDelete = "manage-plugins-delete"
    case managePluginsMemory = "manage-plugins-memory"
    case managePluginsAccess = "manage-plugins-access"
    case managePluginsFieldError = "manage-plugins-field-error"
    case managePluginsRefusedForm = "manage-plugins-refused-form"
    case managePluginsRunning = "manage-plugins-running"
    case managePluginsScript = "manage-plugins-script"
    case managePluginsDone = "manage-plugins-done"
    case managePluginsInstallFailed = "manage-plugins-install-failed"
    case managePluginsUpdateFailed = "manage-plugins-update-failed"
    case managePluginsUninstallFailed = "manage-plugins-uninstall-failed"
    case managePluginsDamaged = "manage-plugins-damaged"
    case managePluginsUninstall = "manage-plugins-uninstall"
    case managePluginsUninstallData = "manage-plugins-uninstall-data"
    case managePluginsForce = "manage-plugins-force"
    case managePluginsNarrowPage = "manage-plugins-narrow-page"
    case managePluginsNarrowForm = "manage-plugins-narrow-form"
    case managePluginsNarrowTask = "manage-plugins-narrow-task"
    case manageSites = "manage-sites"
    case manageSitesManual = "manage-sites-manual"
    case manageSitesForm = "manage-sites-form"
    case manageSitesStatic = "manage-sites-static"
    case manageSitesRedirect = "manage-sites-redirect"
    case manageSitesConfig = "manage-sites-config"
    case manageSitesRejected = "manage-sites-rejected"
    case manageSitesHistory = "manage-sites-history"
    case manageSitesDisable = "manage-sites-disable"
    case manageSitesDelete = "manage-sites-delete"
    case manageSitesEdited = "manage-sites-edited"
    case manageSitesMissing = "manage-sites-missing"
    case manageSitesAbsent = "manage-sites-absent"
    case manageSitesUnsupported = "manage-sites-unsupported"
    case manageSitesInstalling = "manage-sites-installing"
    case manageSitesSlow = "manage-sites-slow"
    case manageSitesInstalled = "manage-sites-installed"
    case manageSitesFailed = "manage-sites-failed"
    case manageSitesUnmanaged = "manage-sites-unmanaged"
    case manageSitesNoDirectory = "manage-sites-no-directory"
    case manageSitesIncomplete = "manage-sites-incomplete"
    case manageSitesBroken = "manage-sites-broken"
    case manageSitesStopped = "manage-sites-stopped"
    case manageSitesRestored = "manage-sites-restored"
    case manageSitesRestoreFailed = "manage-sites-restore-failed"
    case manageSitesFirewall = "manage-sites-firewall"
    case manageSitesSelinux = "manage-sites-selinux"
    case manageSitesUnloaded = "manage-sites-unloaded"
    case manageSitesCertUpload = "manage-sites-cert-upload"
    case manageSitesCertReplace = "manage-sites-cert-replace"
    case manageCertIssue = "manage-cert-issue"
    case manageCertIssueCloudflare = "manage-cert-issue-cloudflare"
    case manageCertIssueManual = "manage-cert-issue-manual"
    case manageCertIssueProgress = "manage-cert-issue-progress"
    case manageCertIssueWaiting = "manage-cert-issue-waiting"
    case manageCertIssuePending = "manage-cert-issue-pending"
    case manageCertIssueCloudProgress = "manage-cert-issue-cloud-progress"
    case manageCertIssueDone = "manage-cert-issue-done"
    case manageCertIssueManualDone = "manage-cert-issue-manual-done"
    case manageCertIssueStaging = "manage-cert-issue-staging"
    case manageCertIssueUndeployed = "manage-cert-issue-undeployed"
    case manageCertIssueRedirect = "manage-cert-issue-redirect"
    case manageCertIssueMissing = "manage-cert-issue-missing"
    case manageCertIssueAuthorization = "manage-cert-issue-authorization"
    case manageCertIssueLimit = "manage-cert-issue-limit"
    case manageCertIssueTimeout = "manage-cert-issue-timeout"
    case manageCertIssueDetail = "manage-cert-issue-detail"
    case manageCertIssueCloudDetail = "manage-cert-issue-cloud-detail"
    case manageCertIssueManualDetail = "manage-cert-issue-manual-detail"
    case manageCertIssueRenewFailed = "manage-cert-issue-renew-failed"
    case manageCertIssueEarly = "manage-cert-issue-early"
    case manageCertIssueReplace = "manage-cert-issue-replace"
    case manageCertIssueDeployDetail = "manage-cert-issue-deploy-detail"
    case manageCertIssueSiteForm = "manage-cert-issue-site-form"
    case manageCertIssueSiteMenu = "manage-cert-issue-site-menu"
    case manageCertIssueSiteProgress = "manage-cert-issue-site-progress"
    case manageCertIssueSiteDone = "manage-cert-issue-site-done"
    case manageCertIssueSiteFailed = "manage-cert-issue-site-failed"
    case manageCertIssueSiteConflict = "manage-cert-issue-site-conflict"
    case manageCertIssueSiteResume = "manage-cert-issue-site-resume"
    case manageCerts = "manage-certs"
    case manageCertRenewed = "manage-cert-renewed"
    case manageMac = "manage-mac"
    case manage
    case manageRail = "manage-rail"
    case manageCron = "manage-cron"
    case manageCronEdit = "manage-cron-edit"
    case manageLogs = "manage-logs"
    case manageStates = "manage-states"
    case manageConfirmSSH = "manage-confirm-ssh"
    case containers
    case containerImages = "container-images"
    case containerVolumes = "container-volumes"
    case containerLogs = "container-logs"
    case containerRun = "container-run"
    case containerStates = "container-states"
    #endif
    case importer = "import"
    case welcome
    case welcomeEmpty = "welcome-empty"
    case keyStoreDenied = "keystore-denied"
    case keyStoreUnavailable = "keystore-unavailable"
    case keyStoreWaiting = "keystore-waiting"
    #if !ROKAN_PERF
    case components
    case batchResults = "batch-results"
    case quickCommands = "quick-commands"
    case widgets
    case monitorLocal = "monitor-local"
    case benchConfirm = "bench-confirm"
    case benchResult = "bench-result"
    case benchCompare = "bench-compare"
    case routeOut = "route-out"
    case routeBack = "route-back"
    case routeServers = "route-servers"
    case routeProxy = "route-proxy"
    case routeSilent = "route-silent"
    case routeOffline = "route-offline"
    case routeAgent = "route-agent"
    case routeNarrow = "route-narrow"
    case systemConfig = "system-config"
    case latencyPanel = "latency-panel"
    case latencyPanelDay = "latency-panel-day"
    case latencyPanelQuarter = "latency-panel-quarter"
    case latencyStatesEmpty = "latency-states-empty"
    case latencyStatesAbsent = "latency-states-absent"
    case latencyStatesOutdated = "latency-states-outdated"
    case latencyStatesSilent = "latency-states-silent"
    case latencyStatesUnresolved = "latency-states-unresolved"
    case latencyStatesAlerts = "latency-states-alerts"
    case latencyStatesFull = "latency-states-full"
    case latencyStatesActivity = "latency-states-activity"
    case latencyForm = "latency-form"
    case latencyFormMenu = "latency-form-menu"
    case latencyFormTyped = "latency-form-typed"
    case latencyFormTcp = "latency-form-tcp"
    case latencyFormErrors = "latency-form-errors"
    case latencyFormChanged = "latency-form-changed"
    case latencyFormConflict = "latency-form-conflict"
    case latencyFormDelete = "latency-form-delete"
    case latencyMatrix = "latency-matrix"
    case latencyMatrixCell = "latency-matrix-cell"
    case latencyMatrixEmpty = "latency-matrix-empty"
    case latencyMatrixMany = "latency-matrix-many"
    case latencyMatrixNarrow = "latency-matrix-narrow"
    case latencyMutual = "latency-mutual"
    case latencyMutualSkipped = "latency-mutual-skipped"
    case latencyMutualMenu = "latency-mutual-menu"
    case latencyWidget = "latency-widget"
    case latencyWidgetTarget = "latency-widget-target"
    case latencyWidgetMenu = "latency-widget-menu"
    case tunnelForm = "tunnel-form"
    case tunnelFormService = "tunnel-form-states-service"
    case tunnelFormWay = "tunnel-form-states-way"
    case tunnelFormErrors = "tunnel-form-states-errors"
    case tunnelFormUdp = "tunnel-form-states-udp"
    case tunnelFormReverse = "tunnel-form-states-reverse"
    case tunnelFormPrivate = "tunnel-form-states-private"
    case tunnelFormPlain = "tunnel-form-states-plain"
    case tunnelFormStanding = "tunnel-form-states-standing"
    case tunnelFormOffline = "tunnel-form-states-offline"
    case tunnelFormAbsent = "tunnel-form-states-absent"
    case tunnelFormOutdated = "tunnel-form-states-outdated"
    case tunnelFormAddress = "tunnel-form-states-address"
    case tunnelFormNarrow = "tunnel-form-states-narrow"
    case tunnelFormWireGuard = "tunnel-form-states-wireguard"
    case tunnelFormWireGuardStanding = "tunnel-form-states-wireguard-standing"
    case tunnelConfirm = "tunnel-confirm"
    case tunnelConfirmReverse = "tunnel-confirm-reverse"
    case tunnelConfirmCountdown = "tunnel-confirm-countdown"
    case tunnelConfirmRunning = "tunnel-confirm-running"
    case tunnelConfirmSlow = "tunnel-confirm-slow"
    case tunnelConfirmFailed = "tunnel-confirm-failed"
    case tunnelConfirmDone = "tunnel-confirm-done"
    case tunnelConfirmWireGuard = "tunnel-confirm-wireguard"
    case tunnelConfirmInstalling = "tunnel-confirm-installing"
    case tunnelConfirmInstallFailed = "tunnel-confirm-install-failed"
    case tunnelList = "tunnel-list"
    case tunnelListFirewall = "tunnel-list-firewall"
    case tunnelStatesConnecting = "tunnel-states-connecting"
    case tunnelStatesUnreachable = "tunnel-states-unreachable"
    case tunnelStatesDiffers = "tunnel-states-differs"
    case tunnelStatesService = "tunnel-states-service"
    case tunnelStatesLimit = "tunnel-states-limit"
    case tunnelStatesTarget = "tunnel-states-target"
    case tunnelStatesOrphaned = "tunnel-states-orphaned"
    case tunnelStatesReapply = "tunnel-states-reapply"
    case tunnelStatesDelete = "tunnel-states-delete"
    case tunnelStatesPart = "tunnel-states-part"
    case tunnelStatesUninstall = "tunnel-states-uninstall"
    case tunnelStatesWireGuard = "tunnel-states-wireguard"
    case tunnelStatesWireGuardUnreachable = "tunnel-states-wireguard-unreachable"
    case tunnelStatesWireGuardDiffers = "tunnel-states-wireguard-differs"
    case tunnelStatesWireGuardDown = "tunnel-states-wireguard-down"
    case tunnelStatesWireGuardForwardless = "tunnel-states-wireguard-forwardless"
    case plugins
    case pluginsLocal = "plugins-local"
    case pluginsCatppuccin = "plugins-catppuccin"
    case pluginsInstall = "plugins-install"
    case pluginsFile = "plugins-file"
    case pluginsReader = "plugins-reader"
    case pluginsRefused = "plugins-refused"
    case pluginsRunning = "plugins-running"
    case pluginsUpdate = "plugins-update"
    case pluginsRefusals = "plugins-refusals"
    case pluginsSystems = "plugins-systems"
    case pluginsFailures = "plugins-failures"
    case pluginsRemove = "plugins-remove"
    case pluginsNarrow = "plugins-narrow"
    case pluginsNarrowInstall = "plugins-narrow-install"
    case pluginsNarrowReader = "plugins-narrow-reader"
    case pluginsThemes = "plugins-themes"
    case pluginsCommands = "plugins-commands"
    case topology
    case topologyFaults = "topology-faults"
    case topologyEmpty = "topology-empty"
    case topologyMany = "topology-many"
    case topologyHost = "topology-host"
    case costs
    case costsUnrecorded = "costs-unrecorded"
    case costsAdd = "costs-add"
    case costsFormHost = "costs-form-host"
    case costsFormUsage = "costs-form-usage"
    case costsFormCustom = "costs-form-custom"
    case costsFormRenew = "costs-form-renew"
    case costsFormDomain = "costs-form-domain"
    case costsFormDelete = "costs-form-delete"
    case costsCalendar = "costs-calendar"
    case costsCalendarRenew = "costs-calendar-renew"
    case costsHostsMenu = "costs-hosts-menu"
    case costsEmpty = "costs-empty"
    case costsFailed = "costs-failed"
    case costsManual = "costs-manual"
    case costsOffline = "costs-offline"
    case costsUnpublished = "costs-unpublished"
    case costsMissing = "costs-missing"
    case costsGrace = "costs-grace"
    case costsRedemption = "costs-redemption"
    case costsPinned = "costs-pinned"
    case costsNarrow = "costs-narrow"
    case overviewCosts = "overview-costs"
    case overviewCostsNone = "overview-costs-none"
    case settingsCosts = "settings-costs"
    case windowsSetup = "windows-setup"
    case windowsSetupEntry = "windows-setup-entry"
    case windowsSetupFilled = "windows-setup-filled"
    case windowsSetupAny = "windows-setup-any"
    case windowsSetupIncomplete = "windows-setup-incomplete"
    case windowsSetupUnreachable = "windows-setup-unreachable"
    case windowsSetupMismatch = "windows-setup-mismatch"
    case windowsSetupBusy = "windows-setup-busy"
    case desktops
    case desktopsNarrow = "desktops-narrow"
    case desktopsOverview = "desktops-overview"
    case desktopsStates = "desktops-states"
    case desktopsStatesMore = "desktops-states-more"
    case desktopsInspectorClosed = "desktops-inspector-closed"
    case desktopsHover = "desktops-hover"
    case desktopsMany = "desktops-many"
    case desktopsOnly = "desktops-only"
    case desktopsMenu = "desktops-menu"
    case desktopsColumns = "desktops-columns"
    case desktopsAsRows = "desktops-as-rows"
    case desktopsCollapsed = "desktops-collapsed"
    case hostDesktopAccess = "host-desktop-access"
    case hostDesktopStopped = "host-desktop-stopped"
    case windowsAgentStates = "windows-agent-states"
    case windowsAgentUninstall = "windows-agent-uninstall"
    case document
    case documentFind = "document-find"
    case documentChanged = "document-changed"
    case documentLarge = "document-large"
    case documentBinary = "document-binary"
    case documentClose = "document-close"
    case documentLocked = "document-locked"
    #endif

    var scenario: String {
        switch self {
        case .welcome: "first-run"
        case .welcomeEmpty, .manageEmpty: "welcome-empty"
        case .manageUnselected: "populated"
        case .sidebarHostMenu, .tabMenu, .commandBarMenu, .processBars: "overview"
        case .keyStoreDenied, .keyStoreUnavailable, .keyStoreWaiting: rawValue
        case .lock: "locked"
        case .overview, .overviewNarrow, .overviewCollapsed, .columns, .tray, .terminal, .splitMenu, .filesPermissions, .transfers, .transfersPopover: "overview"
        #if !ROKAN_PERF
        case .tooltipHostCell, .tooltipTerminalTab, .tooltipTopbar: "overview"
        case .benchConfirm, .benchResult, .benchCompare, .agentStates, .sudoPrompt, .agentUninstall, .manageMac: "management"
        case .routeOut, .routeBack, .routeServers, .routeProxy, .routeSilent, .routeOffline, .routeAgent, .routeNarrow: "management"
        case .latencyPanel, .latencyPanelDay, .latencyPanelQuarter, .latencyStatesEmpty, .latencyStatesAbsent, .latencyStatesOutdated,
             .latencyStatesSilent, .latencyStatesUnresolved, .latencyStatesAlerts,
             .latencyStatesFull, .latencyStatesActivity, .latencyForm, .latencyFormMenu, .latencyFormTyped,
             .latencyFormTcp, .latencyFormErrors, .latencyFormChanged, .latencyFormConflict, .latencyFormDelete,
             .latencyMatrix, .latencyMatrixCell, .latencyMatrixEmpty, .latencyMatrixMany, .latencyMatrixNarrow,
             .latencyMutual, .latencyMutualSkipped, .latencyMutualMenu, .latencyWidget, .latencyWidgetTarget,
             .latencyWidgetMenu: "overview"
        case _ where rawValue.hasPrefix("tunnel-") || rawValue.hasPrefix("topology") || rawValue.contains("costs")
            || rawValue.hasPrefix("windows-") || rawValue.hasPrefix("desktops") || rawValue.hasPrefix("plugins"): "overview"
        case .managePlugins, .managePluginsEmpty: "overview"
        case _ where rawValue.hasPrefix("manage-plugins-"): "management"
        case .manageInstallStale, .manageUpgradeConfirm, .manageIncludeConfirm, .manageIncludeManual, .managePackageVersion,
             .manageSiteStats, .manageSiteStatsErrors, .manageSiteStatsEmpty,
             .manageSites, .manageSitesManual, .manageSitesForm, .manageSitesStatic,
             .manageSitesRedirect, .manageSitesConfig, .manageSitesRejected, .manageSitesHistory,
             .manageSitesDisable, .manageSitesDelete, .manageSitesEdited, .manageSitesMissing,
             .manageSitesAbsent, .manageSitesUnsupported, .manageSitesInstalling, .manageSitesSlow,
             .manageSitesInstalled, .manageSitesFailed, .manageSitesUnmanaged, .manageSitesNoDirectory,
             .manageSitesIncomplete, .manageSitesBroken, .manageSitesStopped, .manageSitesRestored,
             .manageSitesRestoreFailed, .manageSitesFirewall, .manageSitesSelinux, .manageSitesUnloaded,
             .manageSitesCertUpload, .manageSitesCertReplace: "management"
        case .manageCertIssue, .manageCertIssueCloudflare, .manageCertIssueManual,
             .manageCertIssueProgress, .manageCertIssueWaiting, .manageCertIssuePending,
             .manageCertIssueCloudProgress, .manageCertIssueDone, .manageCertIssueManualDone,
             .manageCertIssueStaging, .manageCertIssueUndeployed, .manageCertIssueRedirect,
             .manageCertIssueMissing, .manageCertIssueAuthorization, .manageCertIssueLimit,
             .manageCertIssueTimeout, .manageCertIssueDetail, .manageCertIssueCloudDetail,
             .manageCertIssueManualDetail, .manageCertIssueRenewFailed, .manageCertIssueEarly,
             .manageCertIssueReplace, .manageCertIssueDeployDetail, .manageCertIssueSiteForm,
             .manageCertIssueSiteMenu, .manageCertIssueSiteProgress, .manageCertIssueSiteDone,
             .manageCertIssueSiteFailed, .manageCertIssueSiteConflict, .manageCertIssueSiteResume: "management"
        case .manageSecurity, .manageSecurityMissing, .manageSecurityInstalling, .manageSecurityEpel, .manageSecurityConfirmEpel,
             .manageSecurityRhel, .manageSecurityOld, .manageSecurityStopped, .manageSecurityAdded, .manageSecurityRemove,
             .manageSecurityBan, .manageSecurityRefused, .manageSecurityJail, .manageSecuritySsh, .manageSecuritySocket,
             .manageSecurityPassword, .manageSecurityKey, .manageSecurityRoot, .manageSecurityVerifying, .manageSecuritySwitch,
             .manageSecurityClose, .manageSecurityOverride, .manageSecurityReverted, .manageSecurityLogins, .manageSecurityTruncated,
             .manageSecurityLoading, .manageSecurityEmpty, .manageSecurityRules, .manageSecurityForwards, .manageSecurityPolicy,
             .manageSecurityZone, .manageSecurityOutbound, .manageSecurityOldFirewall, .manageSecurityPing,
             .manageSecuritySite, .manageSecuritySiteCustom, .manageSecuritySiteDirect, .manageSecuritySiteMissing,
             .manageSecuritySitePending: "management"
        case .manageFirewallAbsent, .manageFirewall, .manageFirewallAdd, .manageFirewallEdit, .manageFirewallReverted, .manageFirewalld, .manageCerts, .manageCertRenewed: "management"
        case .manage, .manageRail, .manageCron, .manageCronEdit, .manageLogs, .manageStates, .manageConfirmSSH: "management"
        #endif
        default: "showcase"
        }
    }
}

extension Probe {
    static func rightClick(at point: NSPoint, in window: NSWindow) {
        for type in [NSEvent.EventType.rightMouseDown, .rightMouseUp] {
            guard let event = NSEvent.mouseEvent(
                with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
            )?.cgEvent else { fail("missing context click") }
            event.setIntegerValueField(.mouseEventButtonNumber, value: 1)
            guard let click = NSEvent(cgEvent: event) else { fail("missing secondary button event") }
            window.sendEvent(click)
        }
    }

    func shoot(_ page: ShotPage, path: String) async throws {
        guard var window = controller.window, var content = window.contentView else { Self.fail("missing screenshot window") }
        let timeout = Task {
            try await Task.sleep(for: .seconds(page.rawValue == "tunnel-confirm-slow" ? 110 : 50))
            Self.fail("timed out capturing \(page.rawValue)")
        }
        defer { timeout.cancel() }
        delegate.raise(page: nil)
        window.orderFrontRegardless()
        let expected = switch page {
        case .welcome, .keyStoreDenied, .keyStoreUnavailable, .keyStoreWaiting: page.rawValue
        case .lock: "locked"
        default: "shell"
        }
        let display = await Self.until(
            "the screen for \(page.rawValue) (visible=\(controller.state.visible), display=\(window.screen != nil))"
        ) {
            Self.name(model.screen) == expected && controller.state.visible ? window.screen : nil
        }
        let narrow = page.rawValue.contains("plugins-narrow") || page.rawValue.hasPrefix("document") || ["route-narrow", "tunnel-form-states-narrow"].contains(page.rawValue)
        let design = narrow ? NSSize(width: 960, height: 600) :
            ["overview-narrow", "update-narrow", "latency-matrix-narrow", "costs-narrow", "desktops-narrow"].contains(page.rawValue) ? NSSize(width: 1024, height: 640) : MainWindowController.designSize
        let room = window.contentRect(forFrameRect: display.visibleFrame).size
        let scale = CGFloat(model.settings.theme.metrics.scale)
        let layout = NSSize(width: design.width * scale, height: design.height * scale)
        let fit = min(scale, room.width / design.width, room.height / design.height)
        let steps = (design.width * fit / 8).rounded(.down)
        let size = NSSize(width: steps * 8, height: steps * 5)
        window.setContentSize(size)
        if size != layout {
            content.setBoundsSize(layout)
            for view in content.subviews { view.frame = content.bounds }
        }

        if let language = ProcessInfo.processInfo.environment["ROKAN_SHOT_LANG"] {
            do {
                try await model.settings.setLanguage(.tag(tag: language))
            } catch {
                guard case .problem = model.screen, currentLanguage() == language else { throw error }
            }
            _ = await Self.until("the \(language) labels") { Labels.shared.language == language ? true : nil }
        }
        var panes: [(view: TerminalView, line: String)] = []
        func ringingSession() async -> SessionView {
            await Self.until("the ringing session") { sessions.snapshot.sessions.first { $0.notice != nil } }
        }
        func feedTerminal(_ id: String, text: String, line: String) async {
            let view: TerminalView = await Self.until("the connected pane for \(id)") {
                guard sessions.snapshot.sessions.contains(where: { $0.id == id && $0.status == .connected }) else { return nil }
                return Self.find(in: content) { (v: TerminalView) in
                    v.sessionID == id && v.grid.cols >= line.count && v.drawnGeneration > 0
                }
            }
            let generation = view.drawnGeneration
            guard app.mockFeed(session: id, bytes: Data(text.utf8)) else { Self.fail("mockFeed failed") }
            _ = await Self.until("the drawn line in \(id)") {
                view.drawnGeneration > generation && Self.drawnRow(line, in: view) != nil ? true : nil
            }
            panes.append((view, line))
        }

        let existingSessions = Set(sessions.snapshot.sessions.map(\.id))
        let existingRuns = Set(model.batchRuns.map(\.id))
        var pinned: [String] = []
        var controllers: [AnyObject] = []
        switch page {
        #if !ROKAN_PERF
        case .manageSecurity, .manageSecurityMissing, .manageSecurityInstalling, .manageSecurityEpel, .manageSecurityConfirmEpel,
             .manageSecurityRhel, .manageSecurityOld, .manageSecurityStopped, .manageSecurityAdded, .manageSecurityRemove,
             .manageSecurityBan, .manageSecurityRefused, .manageSecurityJail, .manageSecuritySsh, .manageSecuritySocket,
             .manageSecurityPassword, .manageSecurityKey, .manageSecurityRoot, .manageSecurityVerifying, .manageSecuritySwitch,
             .manageSecurityClose, .manageSecurityOverride, .manageSecurityReverted, .manageSecurityLogins, .manageSecurityTruncated,
             .manageSecurityLoading, .manageSecurityEmpty, .manageSecurityRules, .manageSecurityForwards, .manageSecurityPolicy,
             .manageSecurityZone, .manageSecurityOutbound, .manageSecurityOldFirewall, .manageSecurityPing,
             .manageSecuritySite, .manageSecuritySiteCustom, .manageSecuritySiteDirect, .manageSecuritySiteMissing,
             .manageSecuritySitePending:
            await prepareSecurity(page, window: window)
        case .routeOut, .routeBack, .routeServers, .routeProxy, .routeSilent, .routeOffline, .routeAgent, .routeNarrow:
            await prepareRoute(page, window: window)
        case .latencyPanel, .latencyPanelDay, .latencyPanelQuarter, .latencyStatesEmpty, .latencyStatesAbsent, .latencyStatesOutdated,
             .latencyStatesSilent, .latencyStatesUnresolved, .latencyStatesAlerts,
             .latencyStatesFull, .latencyStatesActivity, .latencyForm, .latencyFormMenu, .latencyFormTyped,
             .latencyFormTcp, .latencyFormErrors, .latencyFormChanged, .latencyFormConflict, .latencyFormDelete,
             .latencyMatrix, .latencyMatrixCell, .latencyMatrixEmpty, .latencyMatrixMany, .latencyMatrixNarrow,
             .latencyMutual, .latencyMutualSkipped, .latencyMutualMenu, .latencyWidget, .latencyWidgetTarget,
             .latencyWidgetMenu:
            try await prepareLatency(page, window: window)
        case .tunnelForm, .tunnelFormService, .tunnelFormWay, .tunnelFormErrors, .tunnelFormUdp, .tunnelFormReverse, .tunnelFormPrivate,
             .tunnelFormPlain, .tunnelFormStanding, .tunnelFormOffline, .tunnelFormAbsent, .tunnelFormOutdated,
             .tunnelFormAddress, .tunnelFormNarrow, .tunnelConfirm, .tunnelConfirmReverse, .tunnelConfirmCountdown, .tunnelConfirmRunning,
             .tunnelConfirmSlow, .tunnelConfirmFailed, .tunnelConfirmDone, .tunnelList, .tunnelListFirewall,
             .tunnelStatesConnecting, .tunnelStatesUnreachable, .tunnelStatesDiffers, .tunnelStatesService,
             .tunnelStatesLimit, .tunnelStatesTarget, .tunnelStatesOrphaned, .tunnelStatesReapply, .tunnelStatesDelete,
             .tunnelStatesPart, .tunnelStatesUninstall, .tunnelFormWireGuard, .tunnelFormWireGuardStanding, .tunnelConfirmWireGuard,
             .tunnelConfirmInstalling, .tunnelConfirmInstallFailed, .tunnelStatesWireGuard, .tunnelStatesWireGuardUnreachable,
             .tunnelStatesWireGuardDiffers, .tunnelStatesWireGuardDown, .tunnelStatesWireGuardForwardless:
            await prepareTunnels(page, window: window)
        case .topology, .topologyFaults, .topologyEmpty, .topologyMany, .topologyHost:
            await prepareTopology(page, window: window)
        case .costs, .costsUnrecorded, .costsAdd, .costsFormHost, .costsFormUsage, .costsFormCustom, .costsFormRenew,
             .costsFormDomain, .costsFormDelete, .costsCalendar, .costsCalendarRenew, .costsHostsMenu, .costsEmpty, .costsFailed,
             .costsManual, .costsOffline, .costsUnpublished, .costsMissing, .costsGrace, .costsRedemption, .costsPinned,
             .costsNarrow, .overviewCosts, .overviewCostsNone, .settingsCosts:
            await prepareCosts(page, window: window)
        case .windowsSetup, .windowsSetupEntry, .windowsSetupFilled, .windowsSetupAny, .windowsSetupIncomplete, .windowsSetupUnreachable,
             .windowsSetupMismatch, .windowsSetupBusy:
            try await prepareWindowsSetup(page, window: window)
        case .desktops, .desktopsNarrow, .desktopsOverview, .desktopsStates, .desktopsMany, .desktopsOnly, .desktopsMenu, .desktopsColumns, .desktopsAsRows,
             .desktopsCollapsed, .desktopsStatesMore, .desktopsInspectorClosed, .desktopsHover, .hostDesktopAccess, .hostDesktopStopped, .windowsAgentStates,
             .windowsAgentUninstall:
            await prepareDesktops(page, window: window)
        case .document, .documentFind, .documentChanged, .documentLarge, .documentBinary, .documentClose, .documentLocked:
            window = try await prepareDocument(page, size: size)
            content = window.contentView!
        case .aiSecrets, .aiSecretEdit, .aiSecretImported:
            let ai = stores.ai
            ai.section = .secrets
            model.page = .ai
            await ai.reload()
            _ = await Self.until("the platform secret") { ai.selectedSecret }
            if page != .aiSecrets {
                await ai.previewSecret(path: "/home/mock/project/sample.env")
                ai.acceptImport()
                ai.secretDraft?.name = "production"
                ai.secretDraft?.platform = .cloudflare
                _ = await Self.until("the platform secret editor") { window.attachedSheet }
                if page == .aiSecretImported {
                    if let draft = ai.secretDraft { await ai.saveSecret(draft)?.value }
                    _ = await Self.until("the saved import notice") { window.attachedSheet == nil ? ai.importedPath : nil }
                }
            }
        case .aiKeys, .aiCalls, .aiClients, .aiKeyCreated:
            let ai = stores.ai
            await ai.configureMcp(true, port: ai.servers.mcpPort)
            ai.section = page == .aiCalls ? .calls : page == .aiClients ? .clients : .keys
            model.page = .ai
            await ai.reload()
            _ = await Self.until("the access keys") { ai.keys.count == 4 && !ai.history.isEmpty ? true : nil }
            if page == .aiKeys, let grouped = ai.keys.first(where: { if case .groups = $0.scope { true } else { false } }) {
                ai.selection = grouped.id
            }
            if page == .aiKeyCreated {
                let id = await Self.until("the first access target") { hosts.commandTargets().first?.id }
                ai.edit()
                await ai.saveKey(ticket: ai.presentation, id: nil, name: "Claude Code", tier: .readOnly, scope: .connections(ids: [id]), expiresAt: nil)?.value
                _ = await Self.until("the created key sheet") { window.attachedSheet }
            }
        case .aiCallsDesktop, .aiKeyDesktop, .aiKeyDesktopReadOnly, .aiKeyDesktopDetail:
            let ai = stores.ai
            await ai.configureMcp(true, port: ai.servers.mcpPort)
            ai.section = page == .aiCallsDesktop ? .calls : .keys
            model.page = .ai
            guard await app.mockDesktops(scene: .mixed) != nil, let id = app.mockDesktopCalls() else { Self.fail("mockDesktopCalls failed") }
            await ai.reload()
            var key = await Self.until("the calls of the key") { ai.history.count == 8 ? ai.keys.first { $0.id == id } : nil }
            ai.selection = id
            if page == .aiKeyDesktop || page == .aiKeyDesktopReadOnly {
                if page == .aiKeyDesktopReadOnly { key.tier = .readOnly }
                ai.edit(key)
                _ = await Self.until("the form of the key") { window.attachedSheet }
            }
        case .manageCertIssue, .manageCertIssueCloudflare, .manageCertIssueManual,
             .manageCertIssueProgress, .manageCertIssueWaiting, .manageCertIssuePending,
             .manageCertIssueCloudProgress, .manageCertIssueDone, .manageCertIssueManualDone,
             .manageCertIssueStaging, .manageCertIssueUndeployed, .manageCertIssueRedirect,
             .manageCertIssueMissing, .manageCertIssueAuthorization, .manageCertIssueLimit,
             .manageCertIssueTimeout, .manageCertIssueDetail, .manageCertIssueCloudDetail,
             .manageCertIssueManualDetail, .manageCertIssueRenewFailed, .manageCertIssueEarly,
             .manageCertIssueReplace, .manageCertIssueDeployDetail, .manageCertIssueSiteForm,
             .manageCertIssueSiteMenu, .manageCertIssueSiteProgress, .manageCertIssueSiteDone,
             .manageCertIssueSiteFailed, .manageCertIssueSiteConflict, .manageCertIssueSiteResume:
            try await prepareIssue(page, window: window)
        case .managePlugins, .managePluginsEmpty, .plugins, .pluginsLocal, .pluginsCatppuccin, .pluginsInstall, .pluginsFile, .pluginsReader,
             .pluginsRefused, .pluginsRunning, .pluginsUpdate, .pluginsRefusals, .pluginsSystems, .pluginsFailures, .pluginsRemove, .pluginsNarrow,
             .pluginsNarrowInstall, .pluginsNarrowReader, .pluginsThemes, .pluginsCommands:
            try await preparePlugins(page, window: window)
        case .managePluginsPage, .managePluginsRedis, .managePluginsStopped, .managePluginsDelete, .managePluginsMemory,
             .managePluginsAccess, .managePluginsFieldError, .managePluginsRefusedForm,
             .managePluginsRunning, .managePluginsScript, .managePluginsDone, .managePluginsInstallFailed,
             .managePluginsUpdateFailed, .managePluginsUninstallFailed, .managePluginsDamaged, .managePluginsUninstall,
             .managePluginsUninstallData, .managePluginsForce, .managePluginsNarrowPage,
             .managePluginsNarrowForm, .managePluginsNarrowTask:
            await prepareHostPlugins(page, window: window)
        case .manageInstallStale, .manageUpgradeConfirm, .manageIncludeConfirm, .manageIncludeManual, .managePackageVersion,
             .manageSiteStats, .manageSiteStatsErrors, .manageSiteStatsEmpty,
             .manageSites, .manageSitesManual, .manageSitesForm, .manageSitesStatic,
             .manageSitesRedirect, .manageSitesConfig, .manageSitesRejected, .manageSitesHistory,
             .manageSitesDisable, .manageSitesDelete, .manageSitesEdited, .manageSitesMissing,
             .manageSitesAbsent, .manageSitesUnsupported, .manageSitesInstalling, .manageSitesSlow,
             .manageSitesInstalled, .manageSitesFailed, .manageSitesUnmanaged, .manageSitesNoDirectory,
             .manageSitesIncomplete, .manageSitesBroken, .manageSitesStopped, .manageSitesRestored,
             .manageSitesRestoreFailed, .manageSitesFirewall, .manageSitesSelinux, .manageSitesUnloaded,
             .manageSitesCertUpload, .manageSitesCertReplace:
            try await prepareSites(page, window: window)
        case .manageFirewallAbsent, .manageFirewall, .manageFirewallAdd, .manageFirewallEdit, .manageFirewallReverted, .manageFirewalld, .manageCerts, .manageCertRenewed:
            let store = stores.manage
            let suffix = page == .manageFirewallAbsent ? "6" : page == .manageFirewalld ? "4" : "0"
            let connection = "5c020000-0000-4000-8000-00000000000" + suffix
            _ = await Self.until("the management host") { hosts.commandTargets().first { $0.id == connection } }
            sessions.connect(connection: connection)
            store.watch(connection)
            store.section = page == .manageCerts || page == .manageCertRenewed ? .certs : .firewall
            model.page = .manage
            if store.section == .certs {
                store.select(await Self.until("the managed certificate", seconds: 12) {
                    store.certs?.certs.first { $0.certbot?.name == "example.com" }
                })
                if page == .manageCertRenewed {
                    if let work = store.renew(.force) { await store.wait(work) }
                    _ = await Self.until("renewal and reload") { store.renewal?.outcome == .renewed ? store.renewal?.result : nil }
                }
            } else {
                let fw = await Self.until("the firewall", seconds: 12) { store.firewall }
                if page == .manageFirewallAbsent {
                    guard fw.installPackage == .ufw else { Self.fail("expected the ufw installation offer") }
                } else if page == .manageFirewallAdd || page == .manageFirewallEdit {
                    if page == .manageFirewallAdd {
                        var draft = ruleDraft(kind: .ufw, old: nil)
                        draft.action = .deny
                        draft = checkRule(draft: draft, previous: .allow).draft
                        draft.source = "203.0.113.0/24"
                        store.ruleEditor = draft
                    } else {
                        let db = fw.entries.compactMap(\.editableRule).first { $0.ports.first?.from == 5432 }
                        guard let db else { Self.fail("missing database rule") }
                        store.ruleEditor = ruleDraft(kind: .ufw, old: db)
                    }
                    _ = await Self.until("the firewall editor") { window.attachedSheet }
                } else if page == .manageFirewallReverted {
                    let rule = RokanCore.Rule(direction: .in, action: .deny, ports: [], protocol: nil, source: "198.51.100.0/24", label: nil, comment: nil)
                    store.sampleNotice(.reverted(change: .firewall(change: .add(rule: rule, first: true)), others: false))
                }
            }
        case .manage, .manageRail, .manageCron, .manageCronEdit, .manageLogs, .manageStates, .manageConfirmSSH, .manageMac:
            let store = stores.manage
            store.sampleTime = Date(timeIntervalSince1970: 1_795_932_120)
            let connection = page == .manageMac ? "5c020000-0000-4000-8000-00000000000c" : "5c020000-0000-4000-8000-000000000000"
            _ = await Self.until("the management host") { hosts.commandTargets().first { $0.id == connection } }
            if page == .manageStates {
                guard app.mockAgent(connection: connection, mode: .denied) else { Self.fail("authorization setup failed") }
            }
            sessions.connect(connection: connection)
            store.watch(connection)
            store.section = page == .manageCron || page == .manageCronEdit ? .cron : page == .manageLogs ? .logs : .services
            model.page = .manage
            if page == .manageStates {
                _ = await Self.until("the agent authorization action") { store.snapshot.empty?.locked == true ? store.snapshot.empty : nil }
                break
            }
            if page == .manageMac {
                _ = await Self.until("the Mac probe") { store.snapshot.system == .mac && store.snapshot.status == .notInstalled ? true : nil }
                try await monitor.installAgent(connection: connection)
                _ = await Self.until("the Mac schedule") { store.section == .cron && store.jobCount == 2 ? store.job : nil }
                break
            }
            _ = await Self.until("the management lists", seconds: 12) {
                store.snapshot.status == .available && store.services.count == 14 && store.jobCount == 12 ? true : nil
            }
            if page == .manageLogs {
                _ = await Self.until("the journal") { store.journal.first }
            } else if page == .manageCronEdit {
                let entry = await Self.until("the user schedule") { store.cron?.groups.first { $0.source == .user }?.entries.first }
                await store.wait(store.edit(.user, entry: entry))
                _ = await Self.until("the schedule editor") { window.attachedSheet }
            } else if page != .manageCron {
                _ = await Self.until("the service details") { store.detail }
                if page == .manageRail {
                    await controller.state.toggleDock(.leading, page: .manage, settings: model.settings)
                }
                if page == .manageConfirmSSH {
                    let ssh = await Self.until("SSH") { store.services.first { $0.unit == "ssh.service" } }
                    await store.wait(store.select(ssh))
                    await store.wait(store.request(ssh, .stop))
                    _ = await Self.until("the SSH confirmation") { window.attachedSheet }
                }
            }
        case .containers, .containerImages, .containerVolumes, .containerLogs, .containerRun, .containerStates:
            let store = stores.containers
            let names = ["prod-web-01", "prod-web-02", "prod-db-01", "test-api-01", "test-worker-01", "nas-home", "pi-lab", "vps-tokyo"]
            store.sampleHosts = Dictionary(uniqueKeysWithValues: zip(stores.hosts.commandTargets().map(\.id).sorted(), names))
            let connection = page == .containerStates ? "5c020000-0000-4000-8000-000000000001" : "5c020000-0000-4000-8000-000000000000"
            let status: ContainerStatus = page == .containerStates ? .permissionDenied : .ready
            guard app.mockContainers(connection: connection, status: status) else { Self.fail("missing mock Docker host") }
            store.watch(connection)
            model.page = .containers
            _ = await Self.until("the container host") { store.snapshot.status == status ? true : nil }
            if page == .containerStates { break }
            if page == .containerImages || page == .containerVolumes {
                store.changeTab(page == .containerImages ? .images : .volumes)
                _ = await Self.until("five Docker resources") { store.visibleIDs.count == 5 ? true : nil }
                break
            }
            _ = await Self.until("the app-web details and logs") {
                store.snapshot.details?.name == "app-web" && !store.logs.lines.isEmpty ? true : nil
            }
            if page == .containerRun {
                store.sampleRun = true
                store.present(.run, image: "acme/app:2.4.1")
                _ = await Self.until("the new container sheet") { window.attachedSheet }
            }
        case .monitorLocal, .agentStates, .sudoPrompt, .agentUninstall, .systemConfig, .benchConfirm, .benchResult, .benchCompare:
            let local = page == .monitorLocal
            let remote = page == .agentUninstall ? "5c020000-0000-4000-8000-00000000000b" : "5c020000-0000-4000-8000-000000000000"
            let connection = local ? monitor.localId : remote
            if page == .sudoPrompt {
                guard app.mockAgent(connection: connection, mode: .password) else { Self.fail("sudo setup failed") }
            }
            if page == .agentUninstall {
                guard app.mockMonitor(connection: connection, mode: .demo) else { Self.fail("monitor setup failed") }
            }
            if [.benchConfirm, .benchResult, .benchCompare].contains(page) {
                guard app.mockAgent(connection: connection, mode: .running) else { Self.fail("benchmark agent setup failed") }
            }
            let id = local ? sessions.openLocal() : sessions.connect(connection: connection)
            model.page = .terminal
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            if local { NSApp.activate(ignoringOtherApps: true) }
            _ = await Self.until("the monitor readings", seconds: 10) {
                if local { monitor.watchLocal(visible: true) }
                return monitor.connection == connection && monitor.host?.gpus.count == (local ? 1 : page == .agentUninstall ? 0 : 2) && monitor.points.count > 1 ? true : nil
            }
            let prompt = local ? "dev@MacBook-Pro ~/code/rokan % " : page == .agentUninstall ? "mock@web-12:~/app$ " : "deploy@prod-web-01:~/app$ "
            let sample = local
                ? "cargo build --release\r\n   Compiling rokan-core v0.1.0\r\n   Compiling rokan-app v0.1.0\r\n    Finished `release` profile [optimized] target(s) in 48.21s"
                : page == .agentUninstall
                ? "systemctl is-active redis-server\r\nactive"
                : "nvidia-smi --query-gpu=name,utilization.gpu --format=csv\r\nname, utilization.gpu [%]\r\nNVIDIA L4, 87 %\r\nNVIDIA L4, 34 %"
            let text = "\u{1b}[2J\u{1b}[H\(prompt)\(sample)\r\n\(prompt)"
            await feedTerminal(id, text: text, line: sample.components(separatedBy: "\r\n").last ?? sample)
            monitor.seedChartHistory()
            if local {
                await controller.state.toggleDock(.bottom, page: .terminal, settings: model.settings)
                let processes = stores.processes
                _ = await Self.until("local process CPU and network traffic with the GPU collapsed", seconds: 15) { () -> NSObject? in
                    monitor.watchLocal(visible: true)
                    guard processes.snapshot.connection == connection, processes.rows.row(at: 0)?.cpu.isEmpty == false,
                          Self.element("monitor-gpu", in: window) != nil, Self.element("monitor-gpu-chart", in: window) == nil,
                          monitor.points.contains(where: { ($0.rx ?? 0) > 0 && ($0.tx ?? 0) > 0 }) else { return nil }
                    return Self.element("monitor-network-chart", in: window)
                }
            } else if page == .sudoPrompt {
                _ = await Self.until("the install action") { Self.element("monitor-agent-install", in: window) }
                try await monitor.installAgent(connection: connection)
                _ = await Self.until("the sudo password field") {
                    window.attachedSheet.flatMap { Self.element("prompt-password", in: $0) }
                }
            } else if page == .agentStates || page == .agentUninstall {
                let tab = await Self.until("the system tab") { Self.element("dock-tab-system", in: window) }
                _ = tab.perform(NSSelectorFromString("accessibilityPerformPress"))
                let button = await Self.until("the running agent") { Self.element("monitor-agent-uninstall", in: window) }
                if page == .agentUninstall {
                    _ = button.perform(NSSelectorFromString("accessibilityPerformPress"))
                    _ = await Self.until("the other accounts warning") {
                        window.attachedSheet.flatMap { Self.element("monitor-agent-uninstall-warning", in: $0) }
                    }
                }
            } else {
                controller.state.previewBench = page != .systemConfig
                let tab = await Self.until("the system tab") { Self.element("dock-tab-system", in: window) }
                _ = tab.perform(NSSelectorFromString("accessibilityPerformPress"))
                if page == .systemConfig {
                    _ = await Self.until("the GPU configuration") { Self.element("system-config-gpu", in: window) }
                } else {
                    let (button, target) = switch page {
                    case .benchConfirm: ("bench-open", "bench-start")
                    case .benchResult: ("bench-history-0", "bench-result-copy")
                    default: ("bench-compare", "bench-compare-copy")
                    }
                    let action = await Self.until(button) { Self.element(button, in: window) }
                    _ = action.perform(NSSelectorFromString("accessibilityPerformPress"))
                    let sheet = await Self.until("the benchmark sheet") { window.attachedSheet }
                    _ = await Self.until(target) { Self.element(target, in: sheet) }
                    if page == .benchConfirm {
                        _ = await Self.until("the checked network option") {
                            let toggle = Self.element("bench-net", in: sheet)
                            return (toggle?.value(forKey: "accessibilityValue") as? NSNumber)?.boolValue == true ? toggle : nil
                        }
                    }
                }
            }
        case .widgets:
            try await model.settings.setMonitorWidgets([
                MonitorWidget(id: "cpu", style: .line), MonitorWidget(id: "memory", style: .ring), MonitorWidget(id: "disk", style: .bar),
            ])
            let connection = "5c020000-0000-4000-8000-000000000000"
            sessions.connect(connection: connection)
            controller.state.editingWidgets = true
            model.page = .terminal
            _ = await Self.until("monitor widget samples", seconds: 10) {
                monitor.connection == connection && monitor.host != nil && monitor.points.count > 1 ? true : nil
            }
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            monitor.seedChartHistory()
            _ = await Self.until("the monitor editor") { Self.element("widgets-done", in: window) }
        case .quickCommands:
            try await seedQuickCommands()
            controller.state.previewQuickID = model.settings.quickGroups.flatMap(\.items).first { $0.command.hasPrefix("tail ") }?.id
            controller.state.settingsCategory = .quickCommands
            model.page = .settings
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            _ = await Self.until("the quick command editor") { Self.element("quick-save", in: window) }
        case .batchResults:
            _ = await showHosts(size: nil)
            let selected = hosts.commandTargets().filter { $0.id.hasSuffix("0000") || $0.id.hasSuffix("0002") }
            for host in selected { sessions.connect(connection: host.id) }
            let monitor = monitor
            _ = await Self.until("readings for both connected targets", seconds: 10) {
                let connected = Set(hosts.commandTargets().filter(\.connected).map(\.id))
                return selected.count == 2 && selected.allSatisfy { connected.contains($0.id) && monitor.usage[$0.id]?.cpu != nil } ? true : nil
            }
            await controller.state.showBatchResults(app: model, hosts: hosts)
            _ = await Self.until("the expanded batch result") {
                model.batchRuns.first?.rows.contains { $0.exitCode == 100 } == true &&
                    model.settings.layout(page: "overview")?.bottom.active == "batch-results" ? true : nil
            }
        case .components:
            try await model.settings.setLanguage(.tag(tag: "zh-Hans"))
            _ = await Self.until("the gallery language") { Labels.shared.language == "zh-Hans" ? true : nil }
            let gallery = ComponentsGallery()
                .environment(model.settings)
                .frame(width: design.width, height: design.height)
                .scaleEffect(scale)
            let hosting = NSHostingView(rootView: gallery)
            hosting.sizingOptions = []
            hosting.safeAreaRegions = []
            hosting.frame = content.bounds
            content.addSubview(hosting)
        case .tooltipHostCell, .tooltipTopbar: fallthrough
        #endif
        case .overview, .overviewNarrow, .overviewCollapsed, .columns, .tray:
            try await seedQuickCommands()
            guard await app.mockOverview() else { Self.fail("mockOverview failed") }
            let table = await showHosts(size: nil)
            if page == .overviewNarrow {
                try await model.settings.setLanguage(.tag(tag: "en"))
                _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
                _ = await Self.until("the page overflow menu") { Self.element("nav-more", in: window) }
                break
            }
            let monitor = monitor
            _ = await Self.until("the overview readings and alert") {
                let measured = monitor.usage.values.filter { !$0.cpuText.isEmpty && !$0.osText.isEmpty }.count
                return measured == 5 && hosts.snapshot.alerting == 1 ? true : nil
            }
            let selected = await Self.until("the first connected host") { () -> (row: Int, id: String)? in
                (0..<hosts.displayCount).compactMap { display -> (row: Int, id: String)? in
                    guard case .host(let index) = hosts.item(at: display), let row = hosts.row(at: index),
                          case .connected = row.status, controller.state.hostTable.hostID(at: display) == row.id else { return nil }
                    return (display, row.id)
                }.first
            }
            table.selectRowIndexes([selected.row], byExtendingSelection: false)
            _ = await Self.until(
                "the host detail's readings (selected=\(hosts.selected?.id == selected.id), following=\(monitor.connection == selected.id), "
                    + "visible=\(controller.state.visible), collapsed=\(controller.state.dockAuto["overview"]?.contains(.trailing) == true))"
            ) {
                hosts.selected?.id == selected.id && monitor.connection == selected.id && monitor.host != nil ? true : nil
            }
            let processes = stores.processes
            _ = await Self.until("the host detail's process CPU", seconds: 10) {
                processes.snapshot.connection == selected.id && processes.rows.row(at: 0).map { !$0.cpu.isEmpty } == true ? true : nil
            }
            guard let output = sessions.snapshot.sessions.first(where: { $0.notice == nil })?.id,
                  app.mockFeed(session: output, bytes: Data("GET /healthz 200\r\n".utf8)) else { Self.fail("mockFeed failed") }
            _ = await Self.until("terminal output") {
                sessions.snapshot.sessions.contains { $0.id == output && $0.dot == .output } ? true : nil
            }
            switch page {
            case .overviewCollapsed:
                for dock in [Dock.bottom, .leading] {
                    await controller.state.toggleDock(dock, page: .overview, settings: model.settings)
                }
            case .columns:
                _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
                let header = await Self.until("the header of the hosts") { Self.find(in: content) { (view: NSTableHeaderView) in
                    view.visibleRect.width > 0 && view.tableView?.accessibilityIdentifier() == "hosts-table"
                } }
                _ = header.accessibilityPerformShowMenu()
                _ = await Self.until("the column chooser") { Self.element("overview-columns-panel", in: window) }
            case .tray:
                let local = sessions.openLocal()
                _ = await Self.until("the tray's local session in the sidebar") {
                    Self.find(in: content) { (view: NSView) in view.accessibilityIdentifier() == "sidebar-session-\(local)" }
                }
                let tray = stores.tray
                _ = await Self.until("the tray's sessions, forwards and transfers") {
                    tray.refresh()
                    return tray.snapshot.sessions.contains(where: { $0.local }) && tray.snapshot.forwards.count >= 2 && tray.snapshot.transfersPercent != nil ? true : nil
                }
                let host = ShotHost()
                controllers.append(StatusController(host: host, model: model, stores: stores, actions: TrayActions(
                    focus: { _ in }, raise: { _ in }, lock: {}, quit: {}, startForward: { _ in }, stopForward: { _ in }, busyQuitting: { false }
                )))
                host.clicked?()
                guard let panel = host.content else { Self.fail("the tray panel did not open") }
                Self.overlay([panel], in: content)
                _ = await Self.until("the tray's call history") { stores.ai.history.isEmpty ? nil : true }
            default: break
            }
        #if !ROKAN_PERF
        case .tooltipTerminalTab: fallthrough
        #endif
        case .terminal, .splitMenu, .sidebarHostMenu, .tabMenu, .commandBarMenu, .filesPermissions:
            guard await app.mockOverview() else { Self.fail("mockOverview failed") }
            let ringing = await ringingSession()
            model.page = .terminal
            guard case .ssh(let connection, let name) = ringing.target,
                  let second = sessions.split(session: ringing.id, axis: .horizontal) else { Self.fail("split failed") }
            let gray = "\u{1b}[38;2;150;145;138m", green = "\u{1b}[38;2;143;207;159m", blue = "\u{1b}[38;2;138;180;232m"
            let yellow = "\u{1b}[38;2;226;184;102m", dim = "\u{1b}[38;2;179;174;163m", link = "\u{1b}[4;38;2;138;180;232m", reset = "\u{1b}[0m"
            let prompt = "root@\(name):~/app$ claude"
            let claude = [
                "\(green)root@\(name)\(gray):\(blue)~/app\(gray)$\(reset) claude",
                "\(gray)> \(L("ui-shot-claude-ask"))\(reset)",
                "",
                "\(green)●\(reset) \(L("ui-shot-claude-edited")) \(link)src/health.rs\(reset) \(green)+4\(reset) \(yellow)−2\(reset)",
                "\(green)●\(reset) \(L("ui-shot-claude-edited")) \(link)tests/health.rs\(reset) \(green)+18\(reset)",
                "\(green)●\(reset) \(L("ui-shot-claude-run")) cargo test health",
                "\(dim)  test timeout_is_five_seconds ... \(green)ok\(reset)",
                "\(dim)  test unhealthy_after_timeout ... \(green)ok\(reset)",
                "\(dim)  2 passed; 0 failed; finished in 1.42s\(reset)",
                "",
                "\(yellow)\(L("ui-shot-claude-commit"))\(reset)",
                "\(dim)  \(L("ui-shot-claude-choices"))\(reset)",
            ].joined(separator: "\r\n") + "\r\n\(gray)>\(reset) "
            let log = [
                ("14:02:11", "INFO", "GET /health 200 3ms"), ("14:02:14", "INFO", "GET /api/orders 200 41ms"),
                ("14:02:15", "WARN", "slow query 812ms \(link)query.rs:118\(reset)"), ("14:02:19", "INFO", "GET /health 200 2ms"),
                ("14:02:23", "INFO", "POST /api/orders 201 67ms"), ("14:02:27", "INFO", "GET /health 200 3ms"),
                ("14:02:31", "INFO", "worker picked job 48213"), ("14:02:32", "INFO", "job 48213 done 911ms"),
                ("14:02:35", "INFO", "GET /health 200 2ms"), ("14:02:38", "INFO", "GET /api/users/71 200 12ms"),
                ("14:02:43", "INFO", "GET /health 200 2ms"),
            ]
            let journal = log.map { "\(gray)\($0.0)\(reset) \($0.1 == "WARN" ? yellow : blue)\($0.1)\(reset)  \($0.2)" }.joined(separator: "\r\n")
            let feeds = [
                (ringing.id, "claude", claude, prompt),
                (second, "journalctl -fu app", journal, "14:02:11 INFO  GET /health 200 3ms"),
            ]
            for (id, title, text, line) in feeds {
                let osc = "\u{1b}]0;\(title)\u{07}\u{1b}]7;file://\(name)/root/app\u{07}\u{1b}[2J\u{1b}[H"
                await feedTerminal(id, text: osc + text, line: line)
            }
            let monitor = monitor
            _ = await Self.until("the pane titles, the bell and the latency") {
                let views = sessions.snapshot.sessions
                let titled = feeds.allSatisfy { feed in views.contains { $0.id == feed.0 && $0.title == feed.1 && $0.cwd == "~/app" } }
                let usage = monitor.usage[connection]
                return titled && views.contains { $0.id == ringing.id && $0.notice != nil }
                    && usage.map { !$0.latencyText.isEmpty && !$0.cpuText.isEmpty } == true ? true : nil
            }
            let processes = stores.processes
            _ = await Self.until("the monitor's process CPU", seconds: 10) {
                processes.snapshot.connection == connection && processes.rows.row(at: 0).map { !$0.cpu.isEmpty } == true ? true : nil
            }
            #if !ROKAN_PERF
            monitor.seedChartHistory()
            #endif
            if page == .sidebarHostMenu {
                _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
                let host: NSView = await Self.until("a sidebar host") {
                    Self.find(in: content) { (view: NSView) in
                        view.accessibilityIdentifier().hasPrefix("sidebar-host-") && !view.visibleRect.isEmpty
                    }
                }
                let rect = host.visibleRect
                Self.rightClick(at: host.convert(NSPoint(x: rect.midX, y: rect.midY), to: nil), in: window)
                _ = await Self.until("the host menu") { Self.element("host-action-edit", in: window) }
                break
            }
            if page == .tabMenu || page == .commandBarMenu {
                _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
                if page == .tabMenu {
                    let tabs = sessions.snapshot.tabs
                    let tab = tabs[min(2, tabs.count - 1)]
                    let button = await Self.until("the tab title") { Self.element("tab-\(tab.id)", in: window) }
                    guard let frame = button.value(forKey: "accessibilityFrame") as? NSValue else { Self.fail("missing tab frame") }
                    let rect = window.convertFromScreen(frame.rectValue)
                    Self.rightClick(at: NSPoint(x: rect.midX, y: rect.midY), in: window)
                    _ = await Self.until("the tab menu") { Self.element("ui-close-other-tabs", in: window) }
                } else {
                    let button = await Self.until("the toolbar menu") { Self.element("toolbar-more", in: window) }
                    _ = button.perform(NSSelectorFromString("accessibilityPerformPress"))
                    _ = await Self.until("the command bar checkmark") { Self.element("toolbar-command-bar", in: window) }
                }
                break
            }
            if page == .splitMenu {
                _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
                let button = await Self.until("the left pane's split button") { Self.element("pane-split-\(ringing.id)", in: window) }
                _ = button.perform(NSSelectorFromString("accessibilityPerformPress"))
                _ = await Self.until("the open split menu") { Self.element("split-menu-left", in: window) }
            }
            if page != .splitMenu {
                let files = stores.files
                let place = await Self.until("the listed /root/app") { () -> FilesPlace? in
                    files.snapshot.status == .ready && files.snapshot.path == "/root/app" ? files.place : nil
                }
                files.select(ids: ["compose.yaml"], at: place)
                guard page == .filesPermissions else { break }
                guard case .success(let modes) = await files.modes(at: place, rows: ["compose.yaml"]) else { Self.fail("modes failed") }
                _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
                controller.state.openPermissions(at: place, revision: files.snapshot.revision, rows: [(id: "compose.yaml", name: "compose.yaml")], modes: modes)
                _ = await Self.until("the laid out files-mode-sheet") { () -> NSWindow? in
                    guard let sheet = window.attachedSheet else { return nil }
                    sheet.layoutIfNeeded()
                    return Self.element("files-mode-sheet", in: sheet) != nil ? sheet : nil
                }
                panes.removeAll()
            }
        case .transfers:
            guard await app.mockOverview() else { Self.fail("mockOverview failed") }
            model.page = .transfers
            let store = stores.transfers
            let first = await Self.until("the two running transfers") {
                store.snapshot.running == 2 ? store.pages(.page).first?.id : nil
            }
            store.selection = first
            _ = await Self.until("15 speed samples of the first transfer", seconds: 25) {
                store.row(first).map { $0.rates.compactMap(\.self).count >= 15 } == true ? true : nil
            }
        case .transfersPopover:
            guard await app.mockOverview() else { Self.fail("mockOverview failed") }
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            model.page = .overview
            _ = await Self.until("the two running transfers") { stores.transfers.snapshot.running == 2 ? true : nil }
            let button = await Self.until("the transfers button") { Self.element("nav-transfers", in: window) }
            _ = button.perform(NSSelectorFromString("accessibilityPerformPress"))
            _ = await Self.until("the transfers list") { Self.element("popover-transfers-view-all", in: window) }
            try await Task.sleep(for: .milliseconds(500))
        case .forwards:
            model.page = .forwards
            let store = stores.forwards
            _ = await Self.until("the forward rules") { !store.snapshot.loading && store.snapshot.rows.count >= 2 ? true : nil }
            try await store.setSort(column: "name", ascending: true).get()
            let ids = await Self.until("the rules sorted by name") {
                store.snapshot.sort.column == "name" ? store.snapshot.rows.prefix(2).map(\.id) : nil
            }
            for id in ids {
                try await store.start(id).get()
            }
            _ = await Self.until("two running forwards") {
                store.snapshot.rows.filter { ids.contains($0.id) && $0.state == .running }.count == 2 ? true : nil
            }
            store.selection = ids[0]
            var bytes: [(sent: UInt64, received: UInt64)] = [(0, 0), (0, 0)]
            for second in 0..<20 {
                for (index, id) in ids.enumerated() {
                    let wave = UInt64((second * 7 + index * 3) % 11)
                    bytes[index].sent += 4_000 + wave * 600
                    bytes[index].received += 60_000 + wave * 9_000
                    _ = app.mockForwardStep(
                        forward: id, step: .traffic(open: 3, total: 5, sent: bytes[index].sent, received: bytes[index].received)
                    )
                }
                try? await Task.sleep(for: .seconds(1))
            }
        case .pinned, .settingsMenuBar:
            let pins = stores.pins
            let monitor = monitor
            try await pins.setShowNames(true).get()
            pinned = [0, 1, 8].map { "5c020000-0000-4000-8000-" + String(format: "%012x", $0) }
            for id in pinned { try await pins.pin(id).get() }
            if page == .settingsMenuBar {
                try await pins.setMetricOrder([.memory, .cpu, .disk]).get()
                try await pins.setMetrics([.memory, .cpu]).get()
                try await pins.setStyle(.bars).get()
                controller.state.settingsCategory = .menuBar
                model.page = .settings
                let preview = pinned.prefix(2)
                _ = await Self.until("the menu bar preview readings", seconds: 15) {
                    preview.allSatisfy { monitor.usage[$0]?.cpu != nil && monitor.usage[$0]?.memory != nil } ? true : nil
                }
                break
            }
            var hosts: [ShotHost] = []
            let items = PinnedController(model: model, stores: stores, actions: PinnedActions(
                raise: { _ in }, focus: { _ in }, connect: { _ in "" }, showFiles: {}
            )) {
                let host = ShotHost()
                hosts.append(host)
                return host
            }
            controllers.append(items)
            var read: Set<ObjectIdentifier> = []
            var style = PinStyle.bars
            items.onReading = { id, _ in
                if pins.snapshot.style == style { read.insert(id) }
            }
            var strips: [NSView] = []
            for next in [PinStyle.bars, .rings, .number] {
                style = next
                read = []
                try await pins.setStyle(next).get()
                let shown = await Self.until("live \(next) icons of three pinned hosts", seconds: 15) { () -> [ShotHost]? in
                    let live = hosts.filter { !$0.removed }
                    return live.count == 3 && Set(live.map(ObjectIdentifier.init)).isSubset(of: read) ? live.reversed() : nil
                }
                let row = NSStackView(views: shown.flatMap { host -> [NSView] in
                    let icon = NSImageView(image: host.image!)
                    let title = NSTextField(labelWithString: host.title ?? "")
                    title.font = .systemFont(ofSize: 11)
                    return [icon, title]
                })
                row.spacing = 6
                row.edgeInsets = NSEdgeInsets(top: 3, left: 10, bottom: 3, right: 10)
                strips.append(row)
            }
            items.onReading = nil
            guard let first = hosts.last(where: { !$0.removed }) else { Self.fail("no pinned host") }
            first.clicked?()
            guard let panel = first.content else { Self.fail("the pinned panel did not open") }
            let pinnedMonitor = stores.pinnedMonitor
            _ = await Self.until("the pinned panel's readings", seconds: 15) {
                pinnedMonitor.connection == pinned[0] && pinnedMonitor.host != nil && pinnedMonitor.points.count >= 2
                    && monitor.usage[pinned[0]]?.cpu != nil ? true : nil
            }
            #if !ROKAN_PERF
            pinnedMonitor.seedChartHistory()
            #endif
            let styles = NSStackView(views: strips)
            styles.orientation = .vertical
            styles.alignment = .leading
            styles.spacing = 6
            styles.wantsLayer = true
            styles.layer?.backgroundColor = NSColor(white: 0.12, alpha: 1).cgColor
            Self.overlay([styles, panel], in: content)
        case .lock:
            _ = await Self.until("the focused lock password") { () -> NSSecureTextField? in
                guard let field: NSSecureTextField = Self.find(in: content, { _ in true }),
                      let editor = field.currentEditor(), window.firstResponder === editor else { return nil }
                return field
            }
        case .settingsKeys, .settingsKnownHosts, .settingsTerminal, .settingsSecurity:
            controller.state.settingsCategory = switch page {
            case .settingsKeys, .settingsKnownHosts: .keys
            case .settingsTerminal: .terminal
            default: .security
            }
            model.page = .settings
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            if page == .settingsKeys {
                let keys = stores.keys
                let first = await Self.until("the keys") { keys.snapshot.keys.first?.id }
                let row = await Self.until("the first key's row") { Self.element("key-\(first)", in: window) }
                _ = row.perform(NSSelectorFromString("accessibilityPerformPress"))
                _ = await Self.until("the key detail") { Self.element("key-public", in: window) }
            }
            if page == .settingsKnownHosts {
                let keys = stores.keys
                _ = await Self.until("the keys and trusted hosts") {
                    !keys.snapshot.keys.isEmpty && !keys.snapshot.knownHosts.isEmpty ? true : nil
                }
                let tab = await Self.until("the Known Hosts tab") { Self.element("keys-tab-known-hosts", in: window) }
                _ = tab.perform(NSSelectorFromString("accessibilityPerformPress"))
                _ = await Self.until("the trusted host rows") {
                    let rows = keys.snapshot.knownHosts
                    return !rows.isEmpty && rows.allSatisfy { row in
                        Self.element("known-host-\(row.authority)-\(row.fingerprint)", in: window) != nil
                    } ? true : nil
                }
            }
        case .settings:
            controller.state.settingsCategory = .appearance
            model.page = .settings
        #if !ROKAN_PERF
        case .accountSignedOut, .accountSignedIn, .accountStates, .addDevice, .cloudRestore, .recoveryReminder:
            model.cloud.previewAccount(
                signedIn: page != .accountSignedOut, failed: page == .accountStates,
                code: page == .addDevice ? "4821 9037 K3Q7M-ZP2XA-9DWHT-R4LCN-BE6VF-Y" : nil, restore: page == .cloudRestore, reminder: page == .recoveryReminder
            )
            controller.state.settingsCategory = .account
            model.page = .settings
            if page == .addDevice || page == .cloudRestore || page == .recoveryReminder {
                _ = await Self.until("the cloud sheet") { window.attachedSheet }
            }
        #endif
        case .updateAvailable, .updateDownloading, .updateNarrow, .updateHidden:
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            model.page = .overview
            delegate.updates?.sample(page == .updateDownloading ? .downloading(version: "0.2.0") : .available(version: "0.2.0"))
            let button = await Self.until("the update button") { Self.element("topbar-update", in: window) }
            if page == .updateHidden {
                let actions = button.value(forKey: "accessibilityCustomActions") as? [NSAccessibilityCustomAction] ?? []
                guard actions.first?.handler?() == true else { Self.fail("missing hide action") }
                _ = await Self.until("the message") { controller.state.toasts.panel }
                _ = await Self.until("the hidden update button") { Self.element("topbar-update", in: window) == nil ? true : nil }
            }
            try await Task.sleep(for: .milliseconds(500))
        case .settingsAbout, .settingsAboutComponents, .settingsAboutComponentsFailed, .settingsAboutComponentsMissing:
            controller.state.settingsCategory = .about
            model.page = .settings
            guard page != .settingsAbout else { break }
            app.mockComponentsMissing(missing: page == .settingsAboutComponentsMissing)
            if page == .settingsAboutComponentsFailed { app.mockFailNext(call: "components") }
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            let button = await Self.until("the component list button") { Self.element("about-view-all", in: window) }
            _ = button.perform(NSSelectorFromString("accessibilityPerformPress"))
            _ = await Self.until("the component list") { window.attachedSheet }
        case .settingsShortcuts:
            let settings = model.settings
            try await settings.setShortcut(.toggleSidebar, key: "S", modifiers: [.primary, .control])
            controller.state.settingsCategory = .shortcuts
            model.page = .settings
            controller.state.recordShortcut(.find, key: "K", modifiers: [.primary], settings: settings)
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            _ = await Self.until("the shortcut conflict") { Self.element("shortcut-replace", in: window) }
        case .searchFiles:
            let files = stores.files
            let session = sessions.connect(connection: "5c020000-0000-4000-8000-000000000000")
            _ = await Self.until("the connected session") {
                sessions.snapshot.sessions.contains { $0.id == session && $0.status == .connected } ? true : nil
            }
            guard await files.open(session: session).message == nil else { Self.fail("files open failed") }
            let place = await Self.until("the home listing") { files.snapshot.status == .ready ? files.place : nil }
            let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            try await stores.transfers.download(at: place, rows: ["notes.txt", "backup.tar.gz"], to: directory.path).get()
            let query = "/home/mock/"
            let result = await Self.until("recent files with sizes") {
                let hits = files.search(query).filter { $0.kind == .file && !$0.size.isEmpty }
                return hits.count == 2 ? hits.first : nil
            }
            model.page = .overview
            controller.state.focusSearch()
            let (typing, panel) = await Self.until("the search field editor") { () -> (NSTextView, NSWindow)? in
                for owner in [window] + (window.childWindows ?? []) {
                    guard let root = owner.contentView,
                          let field: NSTextField = Self.find(in: root, { $0.accessibilityIdentifier() == "global-search-input" }),
                          let panel = field.window, let editor = field.currentEditor() as? NSTextView,
                          editor.isFieldEditor, panel.firstResponder === editor, editor.delegate === field else { continue }
                    return (editor, panel)
                }
                return nil
            }
            typing.insertText(query, replacementRange: NSRange(location: NSNotFound, length: 0))
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            _ = await Self.until("the file result") { Self.element("search-result-\(result.id)", in: panel) }
        case .editor, .editorAdvanced:
            let editor = stores.editor
            if page == .editor {
                try await editor.open(id: nil, group: nil).get()
                for (field, value) in [(EditorField.user, "deploy"), (.host, "203.0.113.26"), (.port, "22")] {
                    editor.setText(field: field, value: value)
                }
                editor.setAuth(auth: [.password])
            } else {
                try await editor.open(id: "5c020000-0000-4000-8000-000000000003", group: nil).get()
            }
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            controller.state.sheet = .editor
            let sheet = await Self.until("the laid out sheet-editor") { () -> NSWindow? in
                guard let sheet = window.attachedSheet else { return nil }
                sheet.layoutIfNeeded()
                return Self.hasEditor(in: sheet) ? sheet : nil
            }
            if page == .editorAdvanced {
                let network = await Self.until("the Network section") { Self.element("editor-section-network", in: sheet) }
                _ = network.perform(NSSelectorFromString("accessibilityPerformPress"))
                _ = await Self.until("the jump host row") { Self.element("editor-jump-0", in: sheet) }
            } else {
                let password = await Self.until("the password field") {
                    sheet.contentView.flatMap { Self.find(in: $0) { (_: NSSecureTextField) in true } }
                }
                sheet.makeFirstResponder(password)
                let typing = await Self.until("the password field editor") { password.currentEditor() as? NSTextView }
                typing.insertText("deploy-pass", replacementRange: NSRange(location: NSNotFound, length: 0))
                _ = await Self.until("the typed password") { password.stringValue.isEmpty ? nil : true }
            }
        case .keyStoreDenied, .keyStoreUnavailable, .keyStoreWaiting:
            break
        case .processBars:
            guard await app.mockOverview() else { Self.fail("mockOverview failed") }
            let ringing = await ringingSession()
            guard case .ssh(let connection, _) = ringing.target else { Self.fail("missing mock host") }
            sessions.focus(session: ringing.id)
            let layout = settled(stored: nil, panels: [PanelSlot(id: "processes", dock: .trailing)])
            let moved = movePanel(layout: layout, panel: "processes", dock: .bottom)
            try await model.settings.editLayout(page: "terminal", panels: [], edit: .replace(layout: moved)).get()
            model.page = .terminal
            controller.state.maximized.insert("terminal")
            let processes = stores.processes
            _ = await Self.until("process CPU and memory columns", seconds: 10) { () -> NSTableView? in
                guard processes.snapshot.connection == connection,
                      processes.rows.prefix(6).contains(where: { $0.cpuPermille != nil && $0.memoryPermille != nil }) else { return nil }
                return Self.find(in: content) { (table: NSTableView) in
                    table.accessibilityIdentifier() == "processes-table" && table.column(withIdentifier: .init("cpu")) >= 0
                        && table.column(withIdentifier: .init("memory")) >= 0
                }
            }
        case .manageEmpty, .manageUnselected:
            _ = await Self.until("the management host list") {
                let snapshot = stores.hosts.snapshot
                return !snapshot.loading && (snapshot.total == 0) == (page == .manageEmpty) ? true : nil
            }
            model.page = .manage
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            let id = page == .manageEmpty ? "manage-add-host" : "manage-host"
            _ = await Self.until(id) { Self.element(id, in: window) }
        case .welcomeEmpty:
            _ = await Self.until("the empty host list") {
                let snapshot = stores.hosts.snapshot
                return !snapshot.loading && snapshot.total == 0 ? true : nil
            }
        case .welcome:
            let importer = stores.importer
            _ = await Self.until("the import sources") { importer.snapshot.sources.isEmpty ? nil : true }
        case .importer:
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            controller.state.openImporter()
            let sheet = await Self.until("the laid out sheet-importer") { () -> NSWindow? in
                guard let sheet = window.attachedSheet else { return nil }
                sheet.layoutIfNeeded()
                return Self.element("sheet-importer", in: sheet) != nil ? sheet : nil
            }
            _ = await Self.until("the import preview") { Self.element("import-summary", in: sheet) != nil ? true : nil }
        }

        let settle = 2 / Double(display.maximumFramesPerSecond)
        var quietSince = CACurrentMediaTime()
        _ = await Self.until("transitions for \(page.rawValue) (pending=\(ShotMotion.pending))") { () -> Bool? in
            window.displayIfNeeded()
            var sheet = window.attachedSheet
            var moving = false
            while let current = sheet {
                current.displayIfNeeded()
                moving = moving || ShotMotion.animating(current.contentView?.layer)
                sheet = current.attachedSheet
            }
            CATransaction.flush()
            if ShotMotion.pending > 0 || ShotMotion.animating(controller.state.toasts.panel?.contentView?.layer) || ShotMotion.animating(content.layer) || moving {
                quietSince = CACurrentMediaTime()
                return nil
            }
            return CACurrentMediaTime() - quietSince >= settle ? true : nil
        }
        guard content.frame.size == size, content.bounds.size == layout else {
            Self.fail("unexpected content size: \(content.frame.size), layout: \(content.bounds.size)")
        }
        #if !ROKAN_PERF
        switch page {
        case .tooltipHostCell:
            guard let table = Self.find(in: content, { (view: NSTableView) in view.accessibilityIdentifier() == "hosts-table" }),
                  let cell = table.view(atColumn: table.column(withIdentifier: .init("cpu")), row: table.selectedRow, makeIfNecessary: false)
            else { Self.fail("missing selected host CPU cell") }
            let note = "CPU usage includes all application workers on this host. During the nightly backup, " +
                "check the process list before restarting a worker."
            TooltipShot.setNote(note, on: cell, theme: model.settings.theme)
            Self.showTooltip(note, in: cell, frame: cell.convert(cell.bounds, to: nil))
        case .tooltipTerminalTab, .tooltipTopbar:
            let identifier: String
            if page == .tooltipTerminalTab {
                guard let tab = sessions.activeTab else { Self.fail("missing active tab") }
                identifier = "tab-\(tab.id)"
            } else {
                identifier = "nav-settings"
            }
            _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
            let button = await Self.until(identifier) { Self.element(identifier, in: window) }
            guard let frame = button.value(forKey: "accessibilityFrame") as? NSValue,
                  let text = button.value(forKey: "accessibilityHelp") as? String else { Self.fail("missing tooltip for \(identifier)") }
            Self.showTooltip(text, in: content, frame: window.convertFromScreen(frame.rectValue))
        case .latencyPanel:
            guard let chart = Self.element("latency-chart", in: window) else { Self.fail("missing the chart") }
            _ = await Self.until("the marked part") { () -> Bool? in
                _ = chart.perform(NSSelectorFromString("accessibilityPerformDecrement"))
                return (chart.value(forKey: "accessibilityValue") as? String)?.contains("153") == true ? true : nil
            }
        case .routeOut:
            guard let text = model.route.snapshot?.rows.first(where: { $0.others > 0 })?.addresses, let view = window.attachedSheet?.contentView,
                  Self.find(in: view, { (target: NSView) -> Bool in
                      let frame = target.convert(target.bounds, to: nil)
                      return TooltipShot.show(target, at: NSPoint(x: frame.midX, y: frame.midY), text: text)
                  }) != nil else { Self.fail("missing tooltip of the other addresses") }
        default: break
        }
        #endif
        try Self.capture(
            content, window: window, toast: controller.state.toasts.panel, panes: panes, lights: narrow || design.width < MainWindowController.designSize.width,
            editor: [.editor, .editorAdvanced, .importer, .filesPermissions].contains(page) ? model.settings.theme.spacing(2) : nil, path: path
        )
        #if !ROKAN_PERF
        if case .running = model.tunnels.form?.stage {
            _ = app.mockRelease(call: "reachable")
            model.tunnels.update { $0.cancel() }
        }
        #endif
        for run in model.batchRuns where !existingRuns.contains(run.id) {
            for row in run.rows where row.status == .running {
                model.batches.stop(run: run.id, host: row.target.id)
            }
        }
        for document in delegate.documentWindows?.windows ?? [] { document.close() }
        for session in sessions.snapshot.sessions where !existingSessions.contains(session.id) {
            sessions.closeSession(session: session.id)
        }
        for host in controllers.compactMap({ $0 as? PinnedController }) { host.dismiss() }
        for id in pinned { try await stores.pins.unpin(id).get() }
        await stores.forwards.stopAll()
        while let row = stores.transfers.pages(nil).first { stores.transfers.remove(row.id) }
        _ = await Self.until("shot sessions closed and tray idle") {
            stores.tray.refresh()
            return sessions.snapshot.sessions.allSatisfy { existingSessions.contains($0.id) } && !stores.tray.snapshot.busy ? true : nil
        }
        model.shutdown()
        Self.emit("SHOT \(page.rawValue) \(path)")
        exit(0)
    }

    #if !ROKAN_PERF
    private static func showTooltip(_ text: String, in view: NSView, frame: NSRect) {
        let point = NSPoint(x: frame.midX, y: frame.midY)
        guard find(in: view, { TooltipShot.show($0, at: point, text: text) }) != nil else { fail("missing tooltip at \(point)") }
    }

    private func prepareRoute(_ page: ShotPage, window: NSWindow) async {
        func host(_ name: String) async -> String {
            await Self.until(name) { stores.hosts.commandTargets().first { $0.name == name }?.id }
        }
        let (web, api) = await (host("prod-web-01"), host("test-api-01"))
        var agents: [(String, MockAgentMode)] = [(web, .running)]
        if page == .routeServers { agents.append((api, .running)) }
        if page == .routeAgent { agents.append((await host("nas-home"), .absent)) }
        for (id, mode) in agents {
            guard app.mockAgent(connection: id, mode: mode) else { Self.fail("route agent setup failed") }
            stores.sessions.connect(connection: id)
            _ = await Self.until("the agent of \(id)", seconds: 12) {
                model.bench.availability(id) == (mode == .absent ? .needsAgent : .ready) ? true : nil
            }
        }
        let scene: MockRouteScene = switch page {
        case .routeServers: .servers
        case .routeProxy: .proxy
        case .routeSilent: .silent
        case .routeOffline: .cut
        default: .home
        }
        app.mockRoutes(scene: scene)
        model.page = .overview
        _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
        stores.hosts.selected = stores.hosts.hosts.row(id: web)
        let entry = page == .routeOffline ? RouteEntry.terminal(connection: await host("test-worker-01")) : .host(connection: web)
        controller.state.route = entry
        let sheet = await Self.until("the route sheet") { window.attachedSheet }
        _ = await Self.until("the route end") { Self.element("route-end", in: sheet) }
        let route = model.route
        switch page {
        case .routeBack: route.update { $0.select(side: .back) }
        case .routeServers:
            route.update {
                $0.setStart(place: .host(connection: web))
                $0.setEnd(place: .host(connection: api))
                $0.setTcp(tcp: true)
                $0.setPort(text: "443")
            }
        case .routeProxy:
            route.update {
                $0.setEnd(place: .address(text: "8.8.8.8"))
                $0.setTcp(tcp: true)
                $0.setPort(text: "443")
            }
        case .routeAgent: route.update { $0.setStart(place: .host(connection: agents[1].0)) }
        default: break
        }
        if page == .routeAgent {
            _ = await Self.until("the missing agent") { Self.element("route-install", in: sheet) }
            return
        }
        _ = await Self.until("the route") { () -> Bool? in
            guard let shown = route.snapshot, !shown.rows.isEmpty, shown.cards.allSatisfy({ !$0.busy }),
                  shown.networks.state == .ready || page == .routeOffline else { return nil }
            return Self.element("route-row-\(shown.rows.last?.hop ?? "")", in: sheet) == nil ? nil : true
        }
    }

    private func prepareLatency(_ page: ShotPage, window: NSWindow) async throws {
        let (latency, sessions, hosts) = (model.latency, stores.sessions, stores.hosts)
        let scene: MockLatencyScene = switch page {
        case .latencyStatesEmpty, .latencyMatrixEmpty: .empty
        case .latencyStatesSilent: .silent
        case .latencyStatesUnresolved: .unresolved
        case .latencyStatesAlerts, .latencyStatesActivity: .alerts
        case .latencyStatesFull: .full
        case .latencyMatrixMany: .many
        case .latencyStatesOutdated: .outdated
        default: .boards
        }
        guard await app.mockLatency(scene: scene) else { Self.fail("mockLatency failed") }
        _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
        func press(_ id: String, in root: NSObject? = nil) async {
            let element = await Self.until(id) { Self.element(id, in: root ?? window) }
            _ = element.perform(NSSelectorFromString("accessibilityPerformPress"))
        }
        func id(_ name: String) async -> String {
            await Self.until(name) { hosts.commandTargets().first { $0.name == name }?.id }
        }
        let (web, db, api) = await (id("prod-web-01"), id("prod-db-01"), id(page == .latencyMatrixMany ? "prod-web-02" : "test-api-01"))
        let names = ["latency-matrix", "latency-mutual", "latency-form"].contains(where: page.rawValue.hasPrefix) && page != .latencyFormDelete
            ? page == .latencyMatrixEmpty ? ["prod-web-01", "prod-web-02", "prod-db-01"]
            : page == .latencyMatrixMany ? hosts.commandTargets().map(\.name)
            : ["prod-web-02", "prod-db-01", "test-api-01", "nas-home", "prod-web-01"]
            : ["prod-web-01"]
        if page == .latencyStatesAbsent {
            guard app.mockAgent(connection: web, mode: .absent) else { Self.fail("agent setup failed") }
        }
        for name in names {
            let host = await id(name)
            sessions.connect(connection: host)
            _ = await Self.until("the targets of \(name)", seconds: 12) {
                hosts.commandTargets().contains { $0.id == host && $0.connected } && !latency.panel(host).loading ? true : nil
            }
        }
        func target(_ index: Int) async -> UInt32 {
            await Self.until("the target \(index)") { latency.panel(web).rows.count > index ? latency.panel(web).rows[index].id : nil }
        }
        func edit(_ changes: LatencyFormChange...) {
            for change in changes { latency.update { $0.editForm(change: change) } }
        }
        func showPanel(_ widgets: [MonitorWidget]) async throws {
            try await model.settings.setMonitorWidgets(widgets)
            let open = LayoutEdit.collapseDetail(defaults: monitorSections(items: widgets), id: "targets", on: false)
            try await model.settings.editLayout(page: "terminal", panels: [], edit: open).get()
            if let session = sessions.snapshot.sessions.first(where: { if case .ssh(web, _) = $0.target { true } else { false } }) { sessions.focus(session: session.id) }
            model.page = .terminal
            let monitor = monitor
            _ = await Self.until("the monitor readings", seconds: 10) { monitor.connection == web && monitor.points.count > 1 ? true : nil }
            monitor.seedChartHistory()
        }

        if page.rawValue.hasPrefix("latency-matrix") {
            model.page = .overview
            model.settings.setOverviewMode(.matrix)
            hosts.selected = hosts.hosts.row(id: web)
            _ = await Self.until("the matrix") { Self.element("latency-cell-\(web)-\(db)", in: window) }
            switch page {
            case .latencyMatrixCell:
                await press("latency-cell-\(web)-\(api)")
                _ = await Self.until("the popover") { Self.element("latency-cell-chart", in: window) }
            case .latencyMatrixMany:
                guard let content = window.contentView, let scroll = Self.find(in: content, { (view: NSScrollView) in
                    view.hasHorizontalScroller && (view.documentView?.frame.width ?? 0) > view.contentSize.width + 1
                }) else { Self.fail("missing the scrolled matrix") }
                scroll.contentView.scroll(to: NSPoint(x: 210, y: 0))
                scroll.reflectScrolledClipView(scroll.contentView)
            case .latencyMatrixNarrow:
                _ = await Self.until("the switch at rest") { ShotMotion.pending == 0 ? true : nil }
                await controller.state.toggleDock(.leading, page: .overview, settings: model.settings)
                await press("overview-more")
                _ = await Self.until("the overflow menu") { Self.element("overview-matrix", in: window) }
            default: break
            }
            return
        }
        switch page {
        case .latencyMutual, .latencyMutualSkipped:
            model.page = .overview
            let ends = page == .latencyMutual ? [web, await id("prod-web-02"), api] : [web, db, await id("nas-home")]
            latency.update { $0.openMutual(hosts: ends) }
            _ = await Self.until("the directions") { latency.mutual?.canStart == true ? window.attachedSheet : nil }
        case .latencyMutualMenu:
            let table = await showHosts(size: nil)
            let ends = [web, await id("prod-web-02"), api]
            let rows = await Self.until("the hosts of the menu") { () -> IndexSet? in
                let rows = (0..<hosts.displayCount).filter { controller.state.hostTable.hostID(at: $0).map(ends.contains) == true }
                return rows.count == ends.count ? IndexSet(rows) : nil
            }
            table.selectRowIndexes(rows, byExtendingSelection: false)
            guard let key = NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, characters: "\u{f735}", charactersIgnoringModifiers: "\u{f735}",
                isARepeat: false, keyCode: 110
            ) else { Self.fail("missing the menu key") }
            table.keyDown(with: key)
            _ = await Self.until("the menu of the hosts") { Self.element("host-action-monitor-latency", in: window) }
        case .latencyStatesActivity:
            model.page = .overview
        case .latencyWidget, .latencyWidgetTarget, .latencyWidgetMenu:
            let api = await target(1)
            if page == .latencyWidgetTarget { latency.update { $0.setSource(connection: web, id: api) } }
            try await showPanel([MonitorWidget(id: "latency", style: .line), MonitorWidget(id: "memory", style: .bar)])
            _ = await Self.until("the latency widget") { Self.element("widget-chart-latency", in: window) }
            if page == .latencyWidgetMenu { await press("latency-source") }
        case .latencyForm, .latencyFormMenu, .latencyFormTyped, .latencyFormTcp, .latencyFormErrors:
            latency.update { $0.openForm(connection: web, target: .new) }
            let sheet = await Self.until("the form") { window.attachedSheet }
            switch page {
            case .latencyFormMenu: await press("latency-target", in: sheet)
            case .latencyFormTyped: edit(.type, .address(text: "192.0.2.150"), .name(text: "Office"))
            case .latencyFormErrors:
                edit(.type, .address(text: "203.0.113.999"), .left(field: .address), .tcp(on: true), .port(text: "70000"), .left(field: .port),
                     .loss(text: "0"), .left(field: .loss), .alertDelay(on: true), .left(field: .delay))
            default:
                edit(.choose(connection: await id("prod-web-02")))
                if page == .latencyFormTcp { edit(.tcp(on: true), .port(text: "22")) }
            }
        case .latencyFormChanged, .latencyFormConflict:
            let office = await target(2)
            latency.update { $0.openForm(connection: web, target: .edit(id: office)) }
            _ = await Self.until("the form") { window.attachedSheet }
            if page == .latencyFormChanged {
                edit(.address(text: "192.0.2.141"), .alertDelay(on: true), .delay(text: "80"))
            } else {
                guard app.mockLatencyEdit(connection: web, id: office) else { Self.fail("mockLatencyEdit failed") }
                edit(.loss(text: "20"))
                latency.update { $0.saveForm() }
                _ = await Self.until("the conflict") { latency.form?.canReload == true ? true : nil }
            }
        default:
            try await showPanel([MonitorWidget(id: "network", style: .value)])
            _ = await Self.until("the targets") { Self.element("monitor-targets", in: window) }
            let (open, range): (Int?, LatencyRange) = switch page {
            case .latencyPanel: (1, .hour)
            case .latencyPanelDay: (0, .day)
            case .latencyPanelQuarter: (1, .quarter)
            case .latencyStatesSilent: (2, .day)
            case .latencyStatesUnresolved: (2, .hour)
            case .latencyStatesAlerts, .latencyFormDelete: (2, .hour)
            default: (nil, .hour)
            }
            guard let open else { return }
            let opened = await target(open)
            latency.update {
                $0.expand(connection: web, id: opened)
                $0.setRange(connection: web, range: range)
            }
            _ = await Self.until("the history") { latency.panel(web).expanded?.loading == false ? Self.element("latency-chart", in: window) : nil }
            if page == .latencyFormDelete {
                await press("latency-delete")
                _ = await Self.until("the confirmation") { window.attachedSheet }
            }
        }
    }

    private func prepareCosts(_ page: ShotPage, window: NSWindow) async {
        let (costs, hosts, sessions) = (stores.costs, stores.hosts, stores.sessions)
        _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
        let states: [ShotPage] = [.costsManual, .costsOffline, .costsUnpublished, .costsMissing, .costsGrace, .costsRedemption, .costsPinned]
        let state = states.firstIndex(of: page)
        let scene: MockCostScene = switch page {
        case .costsAdd: .adding
        case .costsEmpty: .empty
        case .costsFailed: .failed
        default: state == nil ? .board : .states
        }
        guard await app.mockLatency(scene: .boards), await app.mockCosts(scene: scene) else { Self.fail("mockCosts failed") }
        func cost(_ index: Int) -> String { "5c080000-0000-4000-8000-" + String(format: "%012x", index) }
        func press(_ id: String, in root: NSObject? = nil) async {
            let element = await Self.until(id) { Self.element(id, in: root ?? window) }
            _ = element.perform(NSSelectorFromString("accessibilityPerformPress"))
        }
        func host(_ name: String) async -> String {
            await Self.until(name) { hosts.commandTargets().first { $0.name == name }?.id }
        }
        func edit(_ changes: CostFormChange...) {
            for change in changes { costs.update { $0.editForm(change: change) } }
        }
        func form(_ start: CostFormStart) async -> NSWindow {
            costs.update { $0.openForm(start: start) }
            return await Self.until("the form") { window.attachedSheet }
        }
        let connected = page == .overviewCostsNone ? ["nas-home"] : ["prod-web-01", "prod-web-02", "prod-db-01"]
        for name in connected {
            let id = await host(name)
            sessions.connect(connection: id)
            _ = await Self.until("\(name) online", seconds: 12) { hosts.commandTargets().contains { $0.id == id && $0.connected } ? true : nil }
        }

        switch page {
        case .settingsCosts:
            controller.state.settingsCategory = .costs
            model.page = .settings
            _ = await Self.until("the settings of the costs") { Self.element("settings-cost-currency", in: window) }
            return
        case .overviewCosts, .overviewCostsNone:
            model.page = .overview
            guard case .success = await model.settings.editColumns(
                table: "hosts", defs: hosts.snapshot.columns, edit: .visible(id: "expires", on: true)
            ) else { Self.fail("the column stayed hidden") }
            hosts.selected = hosts.hosts.row(id: await host(connected[0]))
            _ = await Self.until("the costs of the host") {
                page == .overviewCosts ? Self.element("host-detail-cost-\(cost(2))-0", in: window) : Self.element("host-detail-cost-add", in: window)
            }
            return
        default: model.page = .costs
        }
        _ = await Self.until("the costs") { costs.snapshot.loaded || page == .costsFailed && costs.snapshot.error != nil ? true : nil }

        switch page {
        case .costs, .costsNarrow:
            costs.update { $0.select(id: cost(page == .costs ? 2 : 6)) }
            _ = await Self.until("the detail") { costs.snapshot.detail }
        case .costsUnrecorded:
            costs.update { $0.show(scope: .unrecorded) }
            let first = await Self.until("the hosts without a record") { costs.snapshot.unrecorded.first?.connection }
            _ = await Self.until("their rows") { Self.element("cost-add-\(first)", in: window) }
        case .costsAdd:
            _ = await form(.domains)
            let answered = ["example.net", "example.app", "example.cn", "example.de", "shop.example.net"]
            edit(.domains(text: answered.joined(separator: "\n")), .left(field: .domains))
            _ = await Self.until("the answers", seconds: 12) { costs.form?.results.last?.removable == true ? true : nil }
            edit(.domains(text: (answered.dropLast() + ["example.io", answered[4]]).joined(separator: "\n")), .left(field: .domains),
                 .amount(text: "12.18"), .currency(code: "USD"), .left(field: .amount))
            _ = await Self.until("the silent registry") { costs.form?.results.contains(where: \.busy) == true ? true : nil }
        case .costsFormHost, .costsHostsMenu:
            let sheet = await form(.host(connection: nil))
            for name in connected.prefix(page == .costsFormHost ? 3 : 2) { edit(.host(connection: await host(name), on: true)) }
            if page == .costsHostsMenu {
                await press("cost-hosts", in: sheet)
                let last = await host("test-api-01")
                _ = await Self.until("the menu of the hosts") { Self.element("cost-host-\(last)", in: sheet) }
            } else {
                edit(.vendor(text: "Hetzner"), .amount(text: "38.70"), .currency(code: "EUR"), .cycle(cycle: .month), .due(text: "2027-01-01"),
                     .autoRenew(on: true))
            }
        case .costsFormUsage:
            _ = await form(.host(connection: nil))
            edit(.name(text: "render-gpu"), .vendor(text: "AWS"), .cycle(cycle: .usage), .amount(text: "30.00"), .currency(code: "USD"))
        case .costsFormCustom, .costsCalendar:
            let sheet = await form(.host(connection: nil))
            edit(.name(text: "hk-backup"), .vendor(text: "Vultr"), .amount(text: "65.00"), .currency(code: "USD"), .due(text: "2028-02-10"))
            if page == .costsCalendar {
                await press("cost-due-calendar", in: sheet)
                _ = await Self.until("the calendar") { Self.element("cost-due-month", in: sheet) }
            } else {
                edit(.cycle(cycle: .custom), .every(text: "18"), .unit(unit: .month))
            }
        case .costsFormRenew, .costsCalendarRenew:
            let sheet = await form(.renew(id: cost(1)))
            if page == .costsCalendarRenew {
                await press("cost-due-calendar", in: sheet)
                _ = await Self.until("the calendar") { Self.element("cost-due-month", in: sheet) }
            }
        case .costsFormDomain:
            _ = await form(.edit(id: cost(7)))
            edit(.source(source: .manual), .due(text: "2027-06-30"))
        case .costsFormDelete:
            costs.update { $0.select(id: cost(2)) }
            await press("cost-detail-more")
            await press("cost-delete")
            _ = await Self.until("the confirmation") { window.attachedSheet }
        case .costsEmpty, .costsFailed:
            _ = await Self.until("the message") { Self.element(page.rawValue, in: window) }
        default:
            costs.update { $0.select(id: cost(state!)) }
            _ = await Self.until("the detail") { Self.element("cost-detail-name", in: window) }
        }
    }

    private func prepareTopology(_ page: ShotPage, window: NSWindow) async {
        let (tunnels, hosts) = (model.tunnels, stores.hosts)
        let scene: MockTunnelScene = switch page {
        case .topologyFaults: .topologyFaults
        case .topologyEmpty: .topologyEmpty
        case .topologyMany: .topologyMany
        default: .topology
        }
        guard await app.mockTunnels(scene: scene) else { Self.fail("mockTunnels failed") }
        _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
        let names = page == .topologyMany
            ? await Self.until("the hosts of the scene") { hosts.commandTargets().count == 14 ? hosts.commandTargets().map(\.name) : nil }
            : ["prod-web-01", "prod-web-02", "prod-db-01", "test-api-01", "nas-home"]
        for name in names {
            stores.sessions.connect(connection: await Self.until(name) { hosts.commandTargets().first { $0.name == name }?.id })
        }
        model.page = .overview
        model.settings.setOverviewMode(.topology)
        _ = await Self.until("the claim") { Self.element("topology-graph", in: window) }
        let topology = await Self.until("the topology", seconds: 12) {
            let topology = tunnels.topology(hosts.shown())
            return !topology.loading && topology.links.isEmpty == (page == .topologyEmpty)
                && (topology.hosts + topology.idle).filter(\.connected).count == names.count ? topology : nil
        }
        switch page {
        case .topology:
            let link = topology.links.first { topology.hosts[Int($0.ends.from)].name == "prod-web-01" && topology.hosts[Int($0.ends.to)].name == "prod-db-01" }
            tunnels.update { $0.selectLink(key: link?.key) }
        case .topologyHost:
            hosts.selected = topology.hosts.first { $0.name == "prod-web-02" }?.connection.flatMap(hosts.hosts.row)
        case .topologyMany: await controller.state.toggleDock(.leading, page: .overview, settings: model.settings)
        default: break
        }
        try? await Task.sleep(for: .milliseconds(500))
    }

    private func prepareWindowsSetup(_ page: ShotPage, window: NSWindow) async throws {
        let setup = model.windowsSetup
        _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
        if page == .windowsSetupEntry {
            try await stores.editor.open(id: nil, group: nil).get()
            controller.state.sheet = .editor
            _ = await Self.until("the entry") { window.attachedSheet.flatMap { Self.element("editor-windows", in: $0) } }
            return
        }
        try await setup.open(group: nil).get()
        setup.update {
            switch page {
            case .windowsSetupAny: $0.setSource(source: .any)
            case .windowsSetupFilled, .windowsSetupUnreachable, .windowsSetupMismatch, .windowsSetupBusy:
                $0.setInfo(text: "li@192.168.1.40:22 SHA256:TlXanakcMvRniYeplmhLLJ1G0MTb9X2BEPF4izNYqkA")
                $0.setName(name: "office-pc")
            case .windowsSetupIncomplete: $0.setInfo(text: "li@192.168.1.40:22 SHA256:TlXana")
            default: break
            }
        }
        controller.state.sheet = .windowsSetup
        let sheet = await Self.until("the setup") { window.attachedSheet.flatMap { Self.element("windows-setup-copy", in: $0) == nil ? nil : $0 } }
        switch page {
        case .windowsSetupUnreachable: app.mockTrialNext(trial: .unreachable)
        case .windowsSetupMismatch: app.mockTrialNext(trial: .keyMismatch)
        case .windowsSetupBusy: app.mockTrialNext(trial: .pending)
        case .windowsSetupIncomplete: break
        default: return
        }
        let button = await Self.until("the button") { Self.element("windows-setup-connect", in: sheet) }
        _ = button.perform(NSSelectorFromString("accessibilityPerformPress"))
        _ = await Self.until("the answer") {
            page == .windowsSetupBusy ? setup.snapshot.busy.map { _ in true } : Self.element("windows-setup-info-error", in: sheet).map { _ in true }
        }
    }

    private func prepareDocument(_ page: ShotPage, size: NSSize) async throws -> NSWindow {
        _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
        let (files, host) = (stores.files, "5c020000-0000-4000-8000-000000000000")
        let (dir, name) = switch page {
        case .documentLarge: ("/var/log/nginx", "access.log")
        case .documentBinary: ("/usr/local/bin", "app")
        default: ("/etc/nginx/conf.d", "example.conf")
        }
        let session = sessions.connect(connection: host)
        _ = await Self.until("the connected session") {
            sessions.snapshot.sessions.contains { $0.id == session && $0.status == .connected } ? true : nil
        }
        guard await files.open(session: session).message == nil, await files.go(session: session, path: dir).message == nil else {
            Self.fail("files open failed")
        }
        let place = await Self.until("the listing of \(dir)") { files.snapshot.status == .ready && files.snapshot.path == dir ? files.place : nil }
        let document = try stores.documents.open(at: place, row: name).get()
        delegate.documentWindows?.show(document, from: DocumentSource(openExternal: { nil }, download: { nil }))
        let window = await Self.until("the document window") { delegate.documentWindows?.windows.first }
        window.setContentSize(size)
        if page == .documentBinary {
            _ = await Self.until("the binary page") { Self.element("document-binary", in: window) }
            return window
        }

        let content = window.contentView!
        func press(_ code: UInt16, _ modifiers: NSEvent.ModifierFlags = .command) {
            guard let key = NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0, windowNumber: window.windowNumber, context: nil,
                characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: code
            ), window.performKeyEquivalent(with: key) else { Self.fail("the document ignored key \(code)") }
        }
        func type(_ text: String, into identifier: String) async -> NSTextView {
            let editor = await Self.until("the editor of \(identifier)") {
                Self.find(in: content) { (field: NSTextField) in field.accessibilityIdentifier() == identifier }?.currentEditor() as? NSTextView
            }
            editor.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0))
            return editor
        }
        let text = await Self.until("the text") {
            Self.find(in: content) { (view: NSTextView) in
                view.accessibilityIdentifier() == "document-text" && !view.string.isEmpty && (view.isEditable || page == .documentLarge)
            }
        }
        if page == .documentLarge {
            press(37)
            await type("50%", into: "document-goto").doCommand(by: #selector(NSResponder.insertNewline(_:)))
            _ = await Self.until("the middle of the file") {
                Self.element("document-position", in: window).flatMap { ($0.value(forKey: "accessibilityValue") as? String)?.hasPrefix("50%") == true ? true : nil }
            }
        } else {
            let value = (text.string as NSString).range(of: "30d")
            text.insertText("30d", replacementRange: value)
            text.setSelectedRange(NSRange(location: value.location - "expires ".count + 3, length: 0))
        }
        _ = await Self.until("the colours") {
            text.layoutManager?.temporaryAttribute(.foregroundColor, atCharacterIndex: page == .documentLarge ? text.selectedRange().location : 0, effectiveRange: nil)
        }
        switch page {
        case .documentFind:
            press(3, [.command, .option])
            _ = await type("location", into: "document-find-text")
            _ = await Self.until("the matches") { Self.element("document-find-text-note", in: window) }
        case .documentChanged:
            guard app.mockPut(connection: host, path: "\(dir)/\(name)", entry: .file(size: 20, modified: 1, mode: 0o644)) else { Self.fail("mockPut failed") }
            press(1)
            _ = await Self.until("the notice") { Self.element("document-overwrite", in: window) }
        case .documentClose:
            press(13)
            _ = await Self.until("the question") { window.attachedSheet }
        case .documentLocked:
            try await app.setPassword(current: nil, newPassword: "shot")
            await model.lockApp()
            _ = await Self.until("the lock") { Self.element("document-unlock", in: window) }
        default: break
        }
        return window
    }

    private func prepareDesktops(_ page: ShotPage, window: NSWindow) async {
        let (hosts, desktops) = (stores.hosts, model.desktops)
        let scene: MockDesktopScene = switch page {
        case .desktopsStates, .desktopsStatesMore, .windowsAgentStates: .states
        case .desktopsMany: .many
        case .desktopsOnly: .only
        case .desktopsOverview: .overview
        default: .mixed
        }
        if scene == .overview, await !app.mockOverview() { Self.fail("mockOverview failed") }
        guard let ids = await app.mockDesktops(scene: scene) else { Self.fail("mockDesktops failed") }
        _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
        if page == .windowsAgentStates {
            let id = await Self.until("the host that installs") { hosts.commandTargets().first { $0.name == "pc-newer-agent" }?.id }
            if !app.mockAgent(connection: id, mode: .installing) { Self.fail("mockAgent failed") }
        }
        for id in ids { stores.sessions.connect(connection: id) }
        if page == .windowsAgentUninstall {
            model.page = .terminal
            let tab = await Self.until("the system tab") { Self.element("dock-tab-system", in: window) }
            _ = tab.perform(NSSelectorFromString("accessibilityPerformPress"))
            _ = await Self.until("the running agent", seconds: 12) { Self.element("monitor-agent-uninstall", in: window) }
            guard let host = ids.last(where: { stores.monitor.agent(connection: $0)?.state == .running }), let confirmer = delegate.confirmer
            else { Self.fail("no running agent") }
            Task { await stores.monitor.askAboutOpenssh(connection: host, confirmer: confirmer) }
            _ = await Self.until("the OpenSSH option") {
                window.attachedSheet.flatMap { Self.element("monitor-agent-uninstall-option", in: $0) }
            }
            return
        }
        model.page = .overview
        model.settings.setOverviewMode(.list)
        guard let content = window.contentView else { Self.fail("missing the content") }
        if page == .windowsAgentStates {
            let agents: [(name: String, state: MonitorAgentState)] = [
                ("pc-no-agent", .absent), ("pc-newer-agent", .installing), ("pc-standard-user", .unsupported), ("pc-old-windows", .unsupported),
                ("pc-agent-stopped", .stopped),
            ]
            var shown: [(name: String, id: String)] = []
            for (name, state) in agents {
                let id = await Self.until(name) { hosts.commandTargets().first { $0.name == name }?.id }
                hosts.selected = hosts.hosts.row(id: id)
                _ = await Self.until("the agent of \(name)", seconds: 12) { stores.monitor.agent(connection: id)?.state == state ? true : nil }
                shown.append((name, id))
            }
            let gallery = AgentGallery(hosts: shown).environment(model.settings).environment(controller.state).environment(stores.monitor)
            let hosting = NSHostingView(rootView: gallery)
            hosting.sizingOptions = []
            hosting.safeAreaRegions = []
            hosting.frame = content.bounds
            content.addSubview(hosting)
            return
        }
        let closed: [Dock] = switch page {
        case .desktopsStates, .desktopsStatesMore: [.leading, .trailing, .bottom]
        case .desktopsInspectorClosed: [.trailing]
        default: []
        }
        for dock in closed { await controller.state.toggleDock(dock, page: .overview, settings: model.settings) }
        _ = await Self.until("the cards", seconds: 12) { hosts.desktops().count >= ids.count && desktops.picture(ids[0]) != nil ? true : nil }
        switch page {
        case .desktops, .desktopsNarrow: hosts.selected = hosts.hosts.row(id: ids[0])
        case .desktopsOverview:
            hosts.selected = hosts.hosts.row(id: ids[0])
            let processes = stores.processes
            _ = await Self.until("the host detail's process CPU", seconds: 10) {
                processes.snapshot.connection == ids[0] && processes.rows.row(at: 0).map { !$0.cpu.isEmpty } == true ? true : nil
            }
        case .hostDesktopAccess, .hostDesktopStopped:
            let stopped = page == .hostDesktopStopped
            let access = DesktopAccess(allowed: !stopped, stoppedAt: stopped ? UInt64(Date.now.timeIntervalSince1970) - 300 : nil)
            guard app.mockDesktopAccess(host: ids[0], access: access) else { Self.fail("mockDesktopAccess failed") }
            hosts.selected = hosts.hosts.row(id: ids[0])
            _ = await Self.until("the access of AI") { Self.element(stopped ? "host-detail-ai-again" : "host-detail-ai", in: window) }
        case .desktopsStatesMore:
            let scroll = await Self.until("the cards that scroll") {
                Self.find(in: content) { (view: NSScrollView) in
                    !(view.documentView is NSTableView) && view.frame.width > content.bounds.width / 2
                        && (view.documentView?.frame.height ?? 0) > view.contentSize.height + 1
                }
            }
            scroll.contentView.scroll(to: NSPoint(x: 0, y: (scroll.documentView?.frame.height ?? 0) - scroll.contentSize.height))
            scroll.reflectScrolledClipView(scroll.contentView)
        case .desktopsHover:
            let card = await Self.until("the card") { Self.element("desktop-\(ids[0])", in: window) }
            guard let frame = (card.value(forKey: "accessibilityFrame") as? NSValue)?.rectValue,
                  let move = NSEvent.mouseEvent(
                      with: .mouseMoved, location: window.convertPoint(fromScreen: NSPoint(x: frame.midX, y: frame.midY)), modifierFlags: [],
                      timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                      clickCount: 0, pressure: 0
                  ) else { Self.fail("missing the place of the card") }
            _ = await Self.until("the buttons of the card") {
                for view in content.subviews { view.mouseEntered(with: move) }
                return Self.element("desktop-more-\(ids[0])", in: window)
            }
        case .desktopsMenu:
            hosts.selected = hosts.hosts.row(id: ids[0])
            let more = await Self.until("the menu button") { Self.element("desktop-more-\(ids[0])", in: window) }
            _ = more.perform(NSSelectorFromString("accessibilityPerformPress"))
        case .desktopsColumns:
            let heading = await Self.until("the heading of the cards") { Self.element("desktops-heading", in: window) }
            _ = heading.perform(NSSelectorFromString("accessibilityPerformShowMenu"))
            _ = await Self.until("the column chooser") { Self.element("columns-desktops", in: window) }
        case .desktopsAsRows: model.settings.setDesktopCards(false)
        case .desktopsCollapsed: hosts.toggleDesktops()
        default: break
        }
        try? await Task.sleep(for: .milliseconds(1500))
    }

    private func prepareTunnels(_ page: ShotPage, window: NSWindow) async {
        let (tunnels, manage, hosts) = (model.tunnels, stores.manage, stores.hosts)
        let scene: MockTunnelScene = switch page {
        case .tunnelFormStanding: .standing
        case .tunnelConfirmRunning, .tunnelConfirmSlow: .slow
        case .tunnelConfirmFailed: .failing
        case .tunnelListFirewall, .tunnelStatesTarget, .tunnelStatesDelete, .tunnelStatesPart: .list
        case .tunnelStatesConnecting: .connecting
        case .tunnelStatesUnreachable: .unreachable
        case .tunnelStatesDiffers, .tunnelStatesReapply: .differs
        case .tunnelStatesService: .noService
        case .tunnelStatesLimit: .limit
        case .tunnelStatesOrphaned: .orphaned
        case .tunnelFormWireGuardStanding: .wireGuardStanding
        case .tunnelConfirmInstalling: .installing
        case .tunnelConfirmInstallFailed: .locked
        case .tunnelList, .tunnelStatesUninstall, .tunnelStatesWireGuard: .wireGuard
        case .tunnelStatesWireGuardUnreachable: .wireGuardUnreachable
        case .tunnelStatesWireGuardDiffers: .wireGuardDiffers
        case .tunnelStatesWireGuardDown: .wireGuardDown
        case .tunnelStatesWireGuardForwardless: .wireGuardForwardless
        default: .fresh
        }
        guard await app.mockTunnels(scene: scene) else { Self.fail("mockTunnels failed") }
        _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
        func press(_ id: String, in root: NSObject? = nil) async {
            let element = await Self.until(id) { Self.element(id, in: root ?? window) }
            _ = element.perform(NSSelectorFromString("accessibilityPerformPress"))
        }
        func id(_ name: String) async -> String {
            await Self.until(name) { hosts.commandTargets().first { $0.name == name }?.id }
        }
        let far = switch page {
        case .tunnelFormReverse, .tunnelConfirmReverse, .tunnelStatesUnreachable: "nas-home"
        case .tunnelFormPrivate: "test-api-01"
        case .tunnelFormUdp, .tunnelFormPlain, .tunnelStatesDiffers, .tunnelStatesReapply, .tunnelFormWireGuard, .tunnelFormWireGuardStanding,
             .tunnelConfirmWireGuard, .tunnelConfirmInstalling, .tunnelConfirmInstallFailed, .tunnelStatesWireGuard,
             .tunnelStatesWireGuardUnreachable, .tunnelStatesWireGuardDiffers, .tunnelStatesWireGuardDown,
             .tunnelStatesWireGuardForwardless: "prod-web-02"
        case .tunnelFormOffline, .tunnelFormAbsent: "test-worker-01"
        case .tunnelFormOutdated: "pi-lab"
        default: "prod-db-01"
        }
        let entry = await id([.tunnelStatesTarget, .tunnelStatesOrphaned].contains(page) ? "prod-db-01" : "prod-web-01")
        let others = page == .tunnelStatesPart ? [] : ["prod-db-01", "prod-web-02", "nas-home"] + (page == .tunnelFormOffline ? [] : [far])
        if page == .tunnelFormOutdated, !app.mockAgent(connection: await id(far), mode: .stopped) { Self.fail("mockAgent failed") }
        for name in ["prod-web-01"] + Set(others).sorted() {
            let host = await id(name)
            stores.sessions.connect(connection: host)
            _ = await Self.until("the connection to \(name)", seconds: 12) {
                hosts.commandTargets().contains { $0.id == host && $0.connected } ? true : nil
            }
        }
        if page == .tunnelStatesUninstall {
            if let session = stores.sessions.snapshot.sessions.first(where: { if case .ssh(entry, _) = $0.target { true } else { false } }) {
                stores.sessions.focus(session: session.id)
            }
            model.page = .terminal
            await press("dock-tab-system")
            await press("monitor-agent-uninstall")
            _ = await Self.until("the forwards that stop") { window.attachedSheet.flatMap { Self.element("stopped-forwards", in: $0) } }
            return
        }
        model.page = .manage
        manage.watch(entry)
        _ = await Self.until("the management page", seconds: 12) { manage.snapshot.connection == entry && manage.snapshot.status == .available ? true : nil }
        manage.section = .firewall
        await manage.refresh()
        manage.showForwards(true)
        _ = await Self.until("the forwards") { manage.firewall != nil && tunnels.forwards(entry).shown ? true : nil }

        if page.rawValue.hasPrefix("tunnel-form") || page.rawValue.hasPrefix("tunnel-confirm") {
            await prepareTunnelForm(page, far: await id(far), press: press, window: window)
            return
        }
        func row(_ target: String) async -> HostForwardRow {
            await Self.until("the forward to \(target)", seconds: 12) { tunnels.forwards(entry).rows.first { $0.target == target } }
        }
        if ![.tunnelStatesTarget, .tunnelStatesOrphaned, .tunnelStatesPart].contains(page) {
            manage.selectForward(await row(far).key)
            _ = await Self.until("what the other host says", seconds: 20) {
                tunnels.forwards(entry).detail?.sections.flatMap(\.facts).compactMap(\.note).count == (page == .tunnelStatesLimit ? 1 : 0) ? true : nil
            }
        }
        switch page {
        case .tunnelStatesTarget:
            _ = await Self.until("the way back", seconds: 12) { tunnels.forwards(entry).incoming.first?.button }
        case .tunnelStatesOrphaned:
            _ = await Self.until("the banner", seconds: 12) { tunnels.forwards(entry).banners.first }
        case .tunnelListFirewall:
            manage.selectForward(await row("10.0.3.8").key)
        case .tunnelStatesReapply:
            manage.selectForward(await row(far).key)
            await press("tunnel-banner-action")
            _ = await Self.until("the confirmation", seconds: 12) { window.attachedSheet.flatMap { Self.element("tunnel-next", in: $0) } }
        case .tunnelStatesWireGuardDiffers, .tunnelStatesWireGuardDown, .tunnelStatesWireGuardForwardless:
            _ = await Self.until("the way to apply again", seconds: 12) { tunnels.forwards(entry).detail?.banner?.button }
        case .tunnelStatesDelete, .tunnelStatesPart:
            manage.selectForward(await row(far).key)
            await press("tunnel-delete")
            _ = await Self.until("the question") { window.attachedSheet.flatMap { Self.element("tunnel-delete-confirm", in: $0) } }
        default:
            manage.selectForward(await row(far).key)
        }
    }

    private func prepareTunnelForm(_ page: ShotPage, far: String, press: (String, NSObject?) async -> Void, window: NSWindow) async {
        let tunnels = model.tunnels
        func edit(_ changes: TunnelChange...) {
            for change in changes { tunnels.update { $0.edit(change: change) } }
        }
        await press("fw-forward-add", nil)
        let sheet = await Self.until("the form") { window.attachedSheet }
        if page == .tunnelFormAddress {
            edit(.target(target: .address), .port(text: "2201"), .source(text: "10.0.0.0/8"), .address(text: "10.0.3.8"), .toPort(text: "22"))
            return
        }
        edit(.target(target: .host), .host(connection: far))
        if [.tunnelFormOffline, .tunnelFormAbsent, .tunnelFormOutdated].contains(page) {
            edit(.port(text: "5432"))
            _ = await Self.until("the reason", seconds: 12) { tunnels.form?.missing?.action }
            return
        }
        if page == .tunnelFormUdp { edit(.protocol(udp: true)) }
        let service = switch page {
        case .tunnelFormPlain, .tunnelFormWireGuard, .tunnelFormWireGuardStanding, .tunnelConfirmWireGuard, .tunnelConfirmInstalling,
             .tunnelConfirmInstallFailed: "node"
        case .tunnelFormPrivate: "redis-server"
        case .tunnelFormUdp: "systemd-resolve"
        case .tunnelFormReverse, .tunnelConfirmReverse: "synology"
        default: "postgres"
        }
        let chosen = await Self.until("the services", seconds: 12) { () -> TunnelServiceRow? in
            tunnels.form?.services.first { $0.name == service }
        }
        let (port, source) = switch page {
        case .tunnelFormErrors: ("443", "10.0.0.0/33")
        case .tunnelForm, .tunnelConfirm: (chosen.port, "10.0.0.0/8")
        default: (chosen.port, "")
        }
        edit(.port(text: port), .source(text: source), chosen.change)
        switch page {
        case .tunnelFormService: await press("tunnel-service", sheet)
        case .tunnelFormWay: await press("tunnel-way", sheet)
        case .tunnelFormPlain: edit(.port(text: "8081"), .via(via: .plain))
        case .tunnelFormWireGuard, .tunnelConfirmWireGuard, .tunnelConfirmInstalling, .tunnelConfirmInstallFailed:
            edit(.port(text: "8081"), .via(via: .wireGuard))
        case .tunnelFormWireGuardStanding: edit(.port(text: "8081"))
        case .tunnelFormStanding: edit(.port(text: "6379"))
        default: break
        }
        guard page.rawValue.hasPrefix("tunnel-confirm") else { return }
        tunnels.update { _ = $0.next() }
        guard ![.tunnelConfirm, .tunnelConfirmReverse, .tunnelConfirmWireGuard].contains(page) else { return }
        if page == .tunnelConfirmCountdown, !app.mockHold(call: "reachable") { Self.fail("mockHold failed") }
        tunnels.update { $0.start() }
        _ = await Self.until("the state of the setup", seconds: 80) { () -> Bool? in
            switch tunnels.form?.stage {
            case .running(let steps, let slow): 
                switch page {
                case .tunnelConfirmSlow: slow.map { _ in true }
                case .tunnelConfirmCountdown: steps.contains { $0.deadline != nil } ? true : nil
                case .tunnelConfirmInstalling: steps.contains { $0.mark == .running && $0.detail != nil } ? true : nil
                default: steps.count > 3 && steps[3].mark == .running ? true : nil
                }
            case .failed: [.tunnelConfirmFailed, .tunnelConfirmInstallFailed].contains(page) ? true : nil
            case .done: page == .tunnelConfirmDone ? true : nil
            default: nil
            }
        }
    }

    private func preparePlugins(_ page: ShotPage, window: NSWindow) async throws {
        let (plugins, manage) = (stores.plugins, stores.manage)
        _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
        let scene: MockPluginsScene = switch page {
        case .pluginsRunning: .installing
        case .pluginsRefusals: .refusals
        case .pluginsSystems: .systems
        case .pluginsFailures: .failures
        default: .home
        }
        guard await app.mockPluginsPage(scene: scene), await app.mockOverview() else { Self.fail("mockPluginsPage failed") }
        func host(_ name: String) async -> String {
            await Self.until("\(name) online", seconds: 12) { stores.hosts.commandTargets().first { $0.name == name && $0.connected }?.id }
        }
        func press(_ id: String, in root: NSWindow) async {
            let element = await Self.until(id) { Self.element(id, in: root) }
            _ = element.perform(NSSelectorFromString("accessibilityPerformPress"))
        }
        func install() -> PluginInstall? {
            guard case .install(let install) = plugins.dialog else { return nil }
            return install
        }
        func run(_ id: String, _ command: PluginCommand) { plugins.update { $0.run(id: id, command: command, host: nil) } }
        func sheet() async -> NSWindow { await Self.until("the dialog") { window.attachedSheet } }
        func judged() async {
            let checking = L("plugin-list-checking")
            _ = await Self.until("the judged hosts", seconds: 12) { install()?.targets.allSatisfy { $0.note != checking } == true ? true : nil }
        }

        func details() async { _ = await Self.until("the details") { Self.element("plugin-detail-name", in: window) } }

        plugins.update { $0.open() }
        switch page {
        case .managePlugins, .managePluginsEmpty:
            manage.watch(await host(page == .managePlugins ? "prod-db-01" : "prod-web-01"))
            model.page = .manage
            _ = await Self.until("the management page", seconds: 12) { manage.snapshot.status == .available ? true : nil }
            guard page == .managePlugins else {
                _ = await Self.until("the offer to install a plugin") { Self.element("manage-plugins-install", in: window) }
                return
            }
            await press("manage-plugin-postgresql", in: window)
            await loadedPage("postgresql")
            return
        case .pluginsThemes:
            controller.state.settingsCategory = .appearance
            model.page = .settings
            await press("theme", in: window)
            _ = await Self.until("the themes of the plugin") { Self.element("theme-catppuccin/mocha", in: window) }
            return
        case .pluginsCommands:
            run("docker-commands", .install)
            let group = await Self.until("the commands of the plugin") { model.settings.quickGroups.first(where: \.plugin) }
            let connection = await host("prod-web-01")
            model.page = .terminal
            stores.sessions.connect(connection: connection)
            await press("dock-tab-commands", in: window)
            _ = await Self.until("the group of the plugin") { Self.element("quick-row-\(group.items[0].id)", in: window) }
            return
        default: model.page = .plugins
        }
        _ = await Self.until("the list of plugins") { Self.element("plugin-row-postgresql", in: window) }
        switch page {
        case .pluginsLocal, .pluginsCatppuccin, .pluginsRemove:
            if page != .pluginsLocal { try await model.settings.setTheme("catppuccin/mocha") }
            plugins.update { $0.select(id: "catppuccin") }
            await details()
            if page == .pluginsRemove {
                run("catppuccin", .uninstall)
                _ = await sheet()
            }
        case .pluginsInstall, .pluginsReader, .pluginsNarrowInstall, .pluginsNarrowReader:
            run("postgresql", .install)
            let dialog = await sheet()
            await judged()
            guard let ticket = install()?.confirm.ticket else { Self.fail("missing installation") }
            for name in ["prod-web-01", "prod-web-02"] {
                let id = await host(name)
                plugins.update { $0.setTarget(ticket: ticket, host: id, on: true) }
            }
            if page == .pluginsReader || page == .pluginsNarrowReader {
                await press("plugin-files", in: dialog)
                _ = await Self.until("the loaded file") { () -> NSTextView? in
                    guard let reader = dialog.attachedSheet, let view = reader.contentView,
                          Self.element("plugin-reader-back", in: reader) != nil else { return nil }
                    return Self.find(in: view) { (editor: NSTextView) in !editor.string.isEmpty }
                }
            }
        case .pluginsFile:
            let archive = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
                .appendingPathComponent("Fixtures/fixture-1.0.0.tar.gz")
            plugins.update { $0.openFile(path: archive.path) }
            _ = await sheet()
        case .pluginsRefused:
            plugins.update { $0.openFile(path: "/missing.tar.gz") }
            _ = await sheet()
        case .pluginsUpdate:
            _ = await Self.until("the hosts with Redis", seconds: 12) { plugins.snapshot.rows.first { $0.id == "redis" && $0.button?.command == .update } }
            run("redis", .update)
            _ = await sheet()
            _ = await Self.until("the update") { install()?.targets.contains(where: \.on) == true ? true : nil }
        case .pluginsRefusals, .pluginsSystems:
            run("redis", .install)
            _ = await sheet()
            guard let open = install(), let index = open.versions?.choices.first(where: { $0.title.contains("8.4") })?.index else { Self.fail("missing version") }
            plugins.update { $0.setVersion(ticket: open.confirm.ticket, index: UInt32(index)) }
            await judged()
        case .pluginsRunning:
            let hosts = [await host("prod-web-01"), await host("prod-web-02")]
            plugins.update { $0.select(id: "postgresql") }
            app.mockPluginsInstall(id: "postgresql", hosts: hosts)
            _ = await Self.until("one installation and one failure", seconds: 12) {
                let rows = plugins.snapshot.detail?.hosts?.rows ?? []
                return rows.contains(where: \.busy) && rows.contains(where: \.alert) ? true : nil
            }
        case .pluginsFailures:
            plugins.update { $0.select(id: "redis") }
            _ = await Self.until("the failed host") { plugins.snapshot.detail?.hosts?.rows.contains(where: \.alert) == true ? true : nil }
        default:
            _ = await Self.until("the hosts with PostgreSQL", seconds: 12) {
                plugins.snapshot.rows.first { $0.id == "postgresql" && $0.status == labelCount(id: "plugin-home-hosts", n: 2) }
            }
            plugins.update { $0.select(id: "postgresql") }
            if page != .pluginsNarrow { await details() }
        }
    }

    private func loadedPage(_ id: String) async {
        let store = stores.manage
        _ = await Self.until("the loaded plugin page") { () -> Bool? in
            guard let data = store.plugins.page, data.id == id, !store.plugins.pane.loading else { return nil }
            for block in data.blocks {
                switch block {
                case .status(_, _, let load, _, _), .table(_, _, let load, _, _, _, _, _):
                    if load.loading || (!load.loaded && load.failure == nil) { return nil }
                default: break
                }
            }
            return true
        }
    }

    private func prepareHostPlugins(_ page: ShotPage, window: NSWindow) async {
        let store = stores.manage
        let host = switch page {
        case .managePluginsInstallFailed: "6"
        case .managePluginsRedis, .managePluginsStopped, .managePluginsMemory, .managePluginsAccess,
             .managePluginsUpdateFailed, .managePluginsUninstallFailed, .managePluginsForce: "4"
        default: "0"
        }
        let scene: PluginScene? = switch page {
        case .managePluginsStopped: .stopped
        case .managePluginsRunning, .managePluginsNarrowTask: .running
        case .managePluginsScript: .runningScript
        case .managePluginsDone: .done
        case .managePluginsInstallFailed: .installFailed
        case .managePluginsUpdateFailed: .updateFailed
        case .managePluginsUninstallFailed, .managePluginsForce: .uninstallFailed
        case .managePluginsDamaged: .damaged
        default: nil
        }
        let connection = "5c020000-0000-4000-8000-00000000000" + host
        _ = await Self.until("the plugin host") { stores.hosts.commandTargets().first { $0.id == connection } }
        stores.sessions.connect(connection: connection)
        store.watch(connection)
        _ = await Self.until("the connected plugin host", seconds: 12) { store.snapshot.status == .available ? true : nil }
        if let scene, !app.mockPlugins(connection: connection, scene: scene) { Self.fail("missing plugin scene for \(page.rawValue)") }
        model.page = .manage
        _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
        await store.refresh()
        let id = page == .managePluginsScript ? "node-exporter" : host == "0" ? "postgresql" : "redis"
        func press(_ identifier: String, in root: NSWindow) async {
            let button = await Self.until(identifier) { Self.element(identifier, in: root) }
            _ = button.perform(NSSelectorFromString("accessibilityPerformPress"))
        }
        func sheet(_ identifier: String, focus: String? = nil) async -> NSWindow {
            let dialog = await Self.until(identifier) { () -> NSWindow? in
                guard let sheet = window.attachedSheet, Self.element(identifier, in: sheet) != nil else { return nil }
                return sheet
            }
            if let focus {
                if !dialog.isKeyWindow {
                    NSApp.activate(ignoringOtherApps: true)
                    dialog.makeKey()
                }
                _ = await Self.until("initial focus on \(focus), key=\(dialog.isKeyWindow)") { () -> Bool? in
                    guard !(dialog.firstResponder is NSTextView), let button = Self.element(focus, in: dialog) else { return nil }
                    return button.value(forKey: "isAccessibilityFocused") as? Bool == true ? true : nil
                }
            }
            return dialog
        }
        _ = await Self.until("the plugin in the sidebar") { Self.element("manage-plugin-\(id)", in: window) }
        await store.wait(store.selectPlugin(id))
        if store.plugins.pane.view == .page { await loadedPage(id) }
        switch page {
        case .managePluginsStopped:
            await press("plugin-more", in: window)
            _ = await Self.until("plugin removal") { Self.element("plugin-menu-uninstall", in: window) }
        case .managePluginsDelete:
            await store.wait(store.requestPluginAction("drop_database", row: "billing"))
            _ = await sheet("plugin-form-confirm", focus: "plugin-form-cancel")
        case .managePluginsMemory, .managePluginsAccess:
            await store.wait(store.requestPluginAction(page == .managePluginsMemory ? "memory" : "access"))
            _ = await sheet("plugin-form-confirm", focus: "plugin-form-cancel")
        case .managePluginsFieldError, .managePluginsRefusedForm, .managePluginsNarrowForm:
            let database = page == .managePluginsNarrowForm
            await store.wait(store.requestPluginAction(database ? "create_database" : "create_role"))
            let dialog = await sheet("plugin-form-confirm")
            guard let draft = store.plugins.draft else { Self.fail("missing plugin form") }
            if page == .managePluginsRefusedForm {
                draft.edit("name", text: "billing")
                draft.edit("password", text: "private-test-pass")
                guard let work = store.submitPluginForm(draft) else { Self.fail("role submission failed") }
                await store.wait(work)
                guard case .action(let form) = store.plugins.dialog, form.issue != nil else { Self.fail("expected a role refusal") }
            } else {
                draft.edit("name", text: database ? "Orders-2026" : "pg_orders")
                draft.leave("name")
                if database { draft.edit("owner", text: "app") }
                else { draft.edit("password", text: "short"); draft.leave("password") }
                let field = database ? "name" : "password"
                _ = await Self.until("the field error") { Self.element("plugin-field-\(field)-error", in: dialog) }
            }
        case .managePluginsUninstall, .managePluginsUninstallData, .managePluginsForce:
            if let work = store.runPlugin(id, page == .managePluginsForce ? .forceRemove : .uninstall) { await store.wait(work) }
            let dialog = await sheet("plugin-uninstall-confirm", focus: "plugin-uninstall-cancel")
            if page == .managePluginsUninstallData {
                await press("plugin-data", in: dialog)
                _ = await Self.until("the selected data option") { () -> Bool? in
                    guard let tick = Self.element("plugin-data", in: dialog) else { return nil }
                    return (tick.value(forKey: "accessibilityValue") as? NSNumber)?.boolValue == true ? true : nil
                }
            }
        case .managePluginsRunning, .managePluginsScript, .managePluginsNarrowTask, .managePluginsInstallFailed,
             .managePluginsUninstallFailed, .managePluginsUpdateFailed, .managePluginsDone:
            _ = await Self.until("the plugin task and its output") { () -> Bool? in
                guard let task = store.plugins.pane.task, !task.hasOutput || !store.plugins.output.bytes.isEmpty else { return nil }
                return store.plugins.pane.view != .task || Self.element("plugin-copy-output", in: window) != nil ? true : nil
            }
        case .managePluginsDamaged:
            _ = await Self.until("damaged plugin removal") { Self.element("plugin-button-\(id)", in: window) }
        default: break
        }
    }

    private func prepareSecurity(_ page: ShotPage, window: NSWindow) async {
        let store = stores.manage
        let sites = page.rawValue.hasPrefix("manage-security-site")
        let zone = page == .manageSecurityZone || page == .manageSecurityOldFirewall
        let firewall = zone || [.manageSecurityRules, .manageSecurityForwards, .manageSecurityPolicy,
                                .manageSecurityOutbound, .manageSecurityPing].contains(page)
        let connection = "5c020000-0000-4000-8000-00000000000" + (zone ? "4" : "0")
        _ = await Self.until("the security host") { stores.hosts.commandTargets().first { $0.id == connection } }
        stores.sessions.connect(connection: connection)
        store.watch(connection)
        store.section = sites ? .sites : firewall ? .firewall : .security
        model.page = .manage
        _ = await Self.until("security data", seconds: 12) {
            (sites ? store.sites != nil : store.firewall != nil) ? true : nil
        }
        await store.refresh()
        store.follow(false)
        if page == .manageSecurityInstalling { await settleFollows(store) }
        if sites {
            if page == .manageSecuritySitePending {
                await store.previewPendingBan()
            } else {
                let draft = SiteDraft()
                draft.name = "shop"
                draft.domains = "shop.example.com"
                draft.proxies[0].target = "http://127.0.0.1:3000"
                draft.previewSecurity = true
                draft.limited = true
                draft.banning = page != .manageSecuritySiteMissing
                draft.proxied = draft.banning && page != .manageSecuritySiteDirect
                draft.customProxy = page == .manageSecuritySiteCustom
                draft.ranges = "10.0.0.0/8\n192.0.2.10"
                if page == .manageSecuritySiteMissing {
                    store.sites?.realip = false
                    store.sampleSecurity { $0.state?.fail2ban = .missing(epel: .none) }
                }
                store.siteDraft = draft
            }
        } else if firewall, var fw = store.firewall {
            fw.forwards = [Forward(protocol: .tcp, port: 8443, source: nil, toAddress: nil, toPort: 443),
                           Forward(protocol: .tcp, port: 2201, source: "10.0.0.0/8", toAddress: "10.0.3.8", toPort: 22),
                           Forward(protocol: .udp, port: 51820, source: nil, toAddress: "10.0.3.9", toPort: 51820)]
            var draft = ruleDraft(kind: zone ? .firewalld : .ufw, old: nil)
            if zone {
                fw.version = "0.8"
                fw.outbound = false
                fw.incoming = nil
            } else {
                draft.direction = .out
                draft.action = .deny
                draft = checkRule(draft: draft, previous: .allow).draft
                draft.ports = "25"
                draft.comment = L("ui-sec-mail")
                draft.proto = .tcp
                if case .add(let rule, _) = checkRule(draft: draft, previous: draft.action).change {
                    fw.entries.insert(.rule(rule: rule, listener: nil, current: false, sole: false), at: 2)
                }
            }
            store.sampleFirewall(fw)
            switch page {
            case .manageSecurityForwards: store.showForwards(true)
            case .manageSecurityPolicy, .manageSecurityZone: store.securitySheet = .policy
            case .manageSecurityOutbound, .manageSecurityOldFirewall: store.ruleEditor = draft
            case .manageSecurityPing: store.requestFirewall(.ping(block: true))
            default: break
            }
        } else {
            securitySample(page, store)
        }
        if store.securitySheet != nil || store.siteDraft != nil || store.ruleEditor != nil || store.firewallConfirmation != nil {
            _ = await Self.until("security sheet") { window.attachedSheet }
        }
    }

    private func securitySample(_ page: ShotPage, _ store: ManageStore) {
        let now: UInt64 = 1_795_932_120
        let address = "198.51.100.23"
        store.sampleTime = Date(timeIntervalSince1970: Double(now))
        store.sampleSecurity { $0.link = SshLink(port: 22, client: address, user: "root", method: .publickey) }
        var ssh = SshSettings(ports: [22], password: true, pubkey: true, root: .prohibitPassword)
        let standard = SiteBan(maxretry: 5, findtime: 600, bantime: 3600)
        func rule(_ name: String, _ kind: JailKind, _ count: UInt32, _ values: SiteBan? = nil) -> JailInfo {
            JailInfo(name: name, kind: kind, managed: kind != .other, enabled: true, settings: values, banned: count)
        }
        let rules = [rule("sshd", .sshd, 31, standard), rule("recidive", .recidive, 4, SiteBan(maxretry: 5, findtime: 86400, bantime: 604800)),
                     rule("rokan-manual", .manual, 0), rule("rokan-manual-alt", .manual, 1),
                     rule("rokan-site-shop", .site(name: "shop.example.com"), 1, SiteBan(maxretry: 30, findtime: 60, bantime: 3600)),
                     rule("postfix", .other, 0, standard)]
        store.sampleSecurity { $0.state?.fail2ban = .ready(version: "1.0.2", running: true, rules: rules, allow: [address, "10.0.0.0/8", "127.0.0.1/8", "::1"], banned: 37) }
        let addresses = ["203.0.113.45", "203.0.113.77", "192.0.2.14", "2001:db8:4::1f", "192.0.2.200"]
        let names = [["sshd"], ["sshd", "recidive"], ["rokan-site-shop"], ["sshd"], ["rokan-manual-alt"]]
        let rows = addresses.indices.map { i in
            Ban(address: addresses[i], rules: names[i], at: now - UInt64(240 + i * 900),
                until: now + UInt64([3360, 518400, 2280, 1140, 68400][i]), inNginx: i == 2)
        }
        store.sampleSecurity { $0.bans = BanList(bans: rows, total: 37, truncated: false) }
        switch page {
        case .manageSecurityMissing: store.sampleSecurity { $0.state?.fail2ban = .missing(epel: .none) }
        case .manageSecurityInstalling:
            store.sampleSecurity { $0.state?.fail2ban = .missing(epel: .none) }
            store.sampleInstall(.started(package: .fail2ban(epel: false), installer: .apt, action: .install))
            store.sampleInstall(.output(text: "Setting up fail2ban (1.0.2-3ubuntu0.1) …\nCreated symlink /etc/systemd/system/multi-user.target.wants/fail2ban.service"))
        case .manageSecurityEpel, .manageSecurityConfirmEpel:
            store.sampleSecurity { $0.state?.fail2ban = .missing(epel: .available) }
            if page == .manageSecurityConfirmEpel { store.securitySheet = .epel }
        case .manageSecurityRhel: store.sampleSecurity { $0.state?.fail2ban = .missing(epel: .unsupported) }
        case .manageSecurityOld: store.sampleSecurity { $0.state?.fail2ban = .tooOld(version: "0.10.2") }
        case .manageSecurityStopped:
            store.sampleSecurity { $0.state?.fail2ban = .ready(version: "", running: false, rules: [], allow: [], banned: 0) }
            store.sampleSecurity { $0.bans = nil }
        case .manageSecurityAdded: store.markAddedSelf(address)
        case .manageSecurityRemove: store.removeAllow(address)
        case .manageSecurityBan: store.securitySheet = .ban(address: "203.0.113.0/24")
        case .manageSecurityRefused: store.securitySheet = .ban(address: address)
        case .manageSecurityJail: store.securitySheet = .jail(rule: rules[0])
        case .manageSecuritySocket:
            store.sampleSecurity { $0.state?.ssh?.socket = .generator; $0.state?.ssh?.matches = true }
        case .manageSecuritySsh, .manageSecurityPassword, .manageSecurityRoot, .manageSecurityKey:
            if page == .manageSecurityPassword { store.sampleSecurity { $0.link?.method = .password }; ssh.password = false }
            if page == .manageSecurityRoot { ssh.root = .no }
            if page == .manageSecurityKey { ssh.pubkey = false }
            store.securitySheet = .ssh(initial: ssh)
        case .manageSecurityVerifying, .manageSecuritySwitch, .manageSecurityClose, .manageSecurityReverted:
            ssh.ports.append(2222)
            let change = SshChange(settings: ssh, open: [2222], close: [])
            if page == .manageSecurityVerifying, var fw = store.firewall {
                fw.pending = PendingChange(id: "preview", seconds: 52, change: .ssh(change: change))
                store.sampleFirewall(fw)
            } else if page == .manageSecurityReverted {
                store.sampleSSH(.reverted(otherChanges: false), change: change)
            } else {
                store.sampleSSH(.applied(oldPort: 22, newPort: 2222), change: change)
                store.sampleSecurity { $0.state?.ssh?.effective = ssh }
                if page == .manageSecurityClose { store.sampleSecurity { $0.link?.port = 2222 }; store.securitySheet = .closePort }
            }
        case .manageSecurityOverride:
            store.securitySheet = .diagnostic(title: L("manage-override-password"), detail: "/etc/ssh/sshd_config.d/00-hardening.conf:3  PasswordAuthentication yes", overridden: true)
        case .manageSecurityLogins, .manageSecurityTruncated, .manageSecurityLoading, .manageSecurityEmpty:
            store.securitySheet = .logins
            if page == .manageSecurityLoading { break }
            let empty = page == .manageSecurityEmpty
            let days = [3, 2, 5, 4, 2, 6, 3].enumerated().map { i, ok in
                DayCount(day: "11-\(23 + i)", ok: UInt32(ok), failed: UInt32([410, 380, 1220, 960, 530, 1480, 640][i]))
            }
            let attackers = (0..<4).map { i in
                Attacker(address: addresses[i], failed: UInt32([1204, 866, 412, 97][i]), last: now - UInt64(240 + i * 1600), banned: i != 2)
            }
            let recent = [Login(at: now - 60, user: "deploy", address: address, method: .publickey),
                          Login(at: now - 72000, user: "root", address: "10.0.3.8", method: .publickey)]
            store.logins = Logins(days: empty ? [] : days, attackers: empty ? [] : attackers, recent: empty ? [] : recent,
                                  scanned: 200000, truncated: page == .manageSecurityTruncated)
        default: break
        }
    }

    private func settleFollows(_ store: ManageStore) async {
        var quietSince: ContinuousClock.Instant?
        _ = await Self.until("the management follows to settle") { () -> Bool? in
            if !store.followsSettled { quietSince = nil; return nil }
            guard let start = quietSince else { quietSince = .now; return nil }
            return start.duration(to: .now) >= .milliseconds(300) ? true : nil
        }
    }

    private func prepareIssue(_ page: ShotPage, window: NSWindow) async throws {
        let store = stores.manage
        let site = page.rawValue.hasPrefix("manage-cert-issue-site-")
        let host = "5c020000-0000-4000-8000-000000000000"
        _ = await Self.until("the certificate host") { stores.hosts.commandTargets().first { $0.id == host } }
        stores.sessions.connect(connection: host)
        store.watch(host)
        store.section = site ? .sites : .certs
        model.page = .manage
        _ = await Self.until("the certificate inventory", seconds: 12) { store.certs }
        await store.refresh()
        store.follow(false)
        await stores.ai.reload()
        let secret = await Self.until("the Cloudflare account") { stores.ai.secrets.first { $0.platform == .cloudflare } }
        await settleFollows(store)
        let cloud = DnsMode.cloudflare(secret: secret.id, variable: "CLOUDFLARE_API_TOKEN")
        let job = CertOrder()
        job.domains = "example.com\nwww.example.com"
        job.email = "ops@example.com"
        let now = UInt64(Date().timeIntervalSince1970)
        let records = ["gfj9XqR16kE7Kd2sUa0", "Lq3vR8c18LhmP0wXc7"].map { DnsRecord(name: "_acme-challenge.example.com", value: $0) }
        let id = "example"
        let details: [ShotPage] = [.manageCertIssueDetail, .manageCertIssueCloudDetail, .manageCertIssueManualDetail,
                                   .manageCertIssueRenewFailed, .manageCertIssueEarly, .manageCertIssueReplace, .manageCertIssueDeployDetail]
        if [.manageCertIssueCloudflare, .manageCertIssueManual, .manageCertIssueWaiting, .manageCertIssuePending,
            .manageCertIssueCloudProgress, .manageCertIssueManualDone, .manageCertIssueTimeout].contains(page) {
            job.domains = "example.com\n*.example.com"
            job.dns = true
            job.provider = [.manageCertIssueCloudflare, .manageCertIssueCloudProgress].contains(page) ? cloud : .manual
        }
        if site {
            let draft = SiteDraft()
            draft.name = "example.com"
            draft.domains = job.domains
            draft.https = true
            draft.issueCertificate = true
            draft.proxies[0].target = "http://127.0.0.1:3000"
            job.site = IssueSite(name: draft.name, revision: 1, port: 443, redirect: true, hsts: false, http2: true)
            if page == .manageCertIssueSiteForm || page == .manageCertIssueSiteMenu {
                store.siteDraft = draft
                let sheet = await Self.until("the site editor") { window.attachedSheet }
                if page == .manageCertIssueSiteMenu {
                    _ = NSApp.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: true, with: "AXEnhancedUserInterface")
                    let picker = await Self.until("the certificate picker") { Self.element("site-cert-picker", in: sheet) }
                    _ = picker.perform(NSSelectorFromString("accessibilityPerformPress"))
                    _ = await Self.until("the certificate menu") { Self.element("site-cert-issue", in: sheet) }
                }
                return
            }
            if page == .manageCertIssueSiteResume || page == .manageCertIssueSiteConflict {
                let row = await Self.until("a managed site") { store.sites?.sites.first { $0.kind == .proxy } }
                await store.selectSite(row)
                let detail = await Self.until("the site details") { store.siteDetail }
                job.site?.name = detail.settings.name
                job.site?.revision = detail.revision
                if page == .manageCertIssueSiteResume {
                    job.state = .failed(reason: .caUnreachable)
                    store.previewHTTP(detail, order: job)
                    return
                }
            }
        }
        if details.contains(page) || [.manageCertIssueDone, .manageCertIssueManualDone, .manageCertIssueSiteDone].contains(page) {
            var cert = await Self.until("a certificate") { store.certs?.certs.first { $0.origin == .uploaded } }
            let failed = page == .manageCertIssueRenewFailed
            let manual = page == .manageCertIssueManualDetail || page == .manageCertIssueManualDone
            cert.dns = manual ? .manual : page == .manageCertIssueCloudDetail ? cloud : nil
            cert.names = job.names
            cert.dnsNames = job.names
            cert.binding = .rokan(id: id)
            cert.origin = .issued
            cert.issuer = "Let's Encrypt E7"
            cert.usedBy = ["example.com"]
            cert.days = details.contains(page) ? 62 : 90
            cert.notAfter = now + UInt64(cert.days) * 86400
            cert.notBefore = cert.notAfter - 90 * 86400
            cert.status = .ok
            cert.issued = IssuedMeta(validation: cert.dns == nil ? .http : .dns, stagingAccount: false, autoRenew: cert.dns == nil,
                                     lastAttempt: Attempt(at: failed ? now - 3600 : cert.notBefore, ok: !failed,
                                                          reason: failed ? .authorization(detail: "Invalid response from http://example.com/.well-known/acme-challenge/token: 404") : nil),
                                     nextAttempt: failed ? now + 82800 : nil)
            store.previewIssued(cert)
            if details.contains(page) {
                switch page {
                case .manageCertIssueEarly: store.orderConfirmation = .renew(cert)
                case .manageCertIssueReplace: store.orderConfirmation = .replace(cert)
                case .manageCertIssueDeployDetail:
                    job.state = .issued(cert: id, deploy: .config)
                    store.undeployed[id] = job
                default: break
                }
                if store.orderConfirmation != nil { _ = await Self.until("the certificate confirmation") { window.attachedSheet } }
                return
            }
        }
        switch page {
        case .manageCertIssueManual: job.staging = true
        case .manageCertIssueProgress, .manageCertIssueSiteProgress: job.state = .running(step: .validate)
        case .manageCertIssueCloudProgress, .manageCertIssueWaiting, .manageCertIssuePending:
            job.records = records
            job.state = .waitingDns(records: records, deadline: now + 522)
            job.pending = page == .manageCertIssuePending
        case .manageCertIssueStaging:
            job.staging = true
            job.state = .done(cert: "", staging: true, bound: nil)
        case .manageCertIssueDone, .manageCertIssueManualDone, .manageCertIssueSiteDone, .manageCertIssueSiteConflict:
            if page == .manageCertIssueManualDone { job.records = records }
            job.state = .done(cert: id, staging: false, bound: site ? (page == .manageCertIssueSiteConflict ? .conflict : .bound) : nil)
        case .manageCertIssueUndeployed:
            job.state = .issued(cert: id, deploy: .config)
        case .manageCertIssueRedirect: job.state = .failed(reason: .probe(domain: "www.example.com", status: 301, body: ""))
        case .manageCertIssueMissing, .manageCertIssueSiteFailed: job.state = .failed(reason: .probe(domain: "www.example.com", status: 404, body: ""))
        case .manageCertIssueAuthorization: job.state = .failed(reason: .authorization(detail: "Invalid response from http://example.com/.well-known/acme-challenge/token: 404"))
        case .manageCertIssueLimit: job.state = .failed(reason: .rateLimited(next: now + 86400))
        case .manageCertIssueTimeout:
            job.records = records
            job.state = .failed(reason: .dnsTimeout)
        default: break
        }
        store.order = job
        store.showOrder = true
        _ = await Self.until("the certificate request") { window.attachedSheet }
    }

    private func prepareSites(_ page: ShotPage, window: NSWindow) async throws {
        let store = stores.manage
        let absent = [.manageSitesAbsent, .manageSitesUnsupported, .manageSitesInstalling, .manageSitesSlow, .manageSitesFailed].contains(page)
        let arch = [.manageInstallStale, .manageUpgradeConfirm, .manageIncludeConfirm, .manageIncludeManual].contains(page)
        let suffix = arch ? "6" : absent ? "4" : page == .manageSitesUnmanaged ? "5" : "0"
        let connection = "5c020000-0000-4000-8000-00000000000" + suffix
        _ = await Self.until("the sites host") { stores.hosts.commandTargets().first { $0.id == connection } }
        stores.sessions.connect(connection: connection)
        store.watch(connection)
        let cert = page == .manageSitesCertUpload || page == .manageSitesCertReplace
        store.section = cert ? .certs : .sites
        model.page = .manage
        var view = await Self.until("the sites list", seconds: 12) { store.sites }
        if !cert { await store.refresh() }
        store.follow(false)
        await settleFollows(store)
        view = store.sites ?? view
        if arch {
            if page == .manageInstallStale || page == .manageUpgradeConfirm {
                view.state = .absent(installable: true)
                view.version = nil
                view.sites = []
                view.running = false
                store.sites = view
                store.sampleInstall(.started(package: .nginx, installer: .pacman, action: .install))
                store.sampleInstall(.output(text: "resolving dependencies...\nlooking for conflicting packages...\n:: Retrieving packages...\n"
                    + "error: failed retrieving file 'nginx-1.30.8-1-x86_64.pkg.tar.zst' from geo.mirror.pkgbuild.com : The requested URL returned error: 404\n"
                    + "error: failed to commit transaction (failed to retrieve some files)"))
                store.sampleInstall(.done(installed: false, enabled: false, started: false, code: 1, failure: .staleMirror, notes: [], version: nil))
                if page == .manageUpgradeConfirm {
                    store.requestPackage(.nginx, action: .installWithUpgrade)
                    guard store.packagePrompt != nil else { Self.fail("missing upgrade confirmation") }
                }
            } else if page == .manageIncludeConfirm {
                store.newSite()
                guard store.packagePrompt != nil else { Self.fail("missing include confirmation") }
            } else {
                guard case .needed(_, let line) = view.include else { Self.fail("missing nginx include line") }
                view.include = .manual(line: line, reason: .noHttpBlock)
                view.includeText = L("ui-include-manual", ["reason": L("ui-include-no-http")])
                view.permissions.form = false
                store.sites = view
            }
        } else if page == .managePackageVersion {
            await store.wait(store.requestPackage(.nginx, action: .check))
            _ = await Self.until("the nginx update") { store.packageCheck(.nginx)?.version.available }
            guard let site = store.sites?.sites.first(where: { $0.kind == .proxy }) else { Self.fail("missing proxy site") }
            await store.selectSite(site)
        } else if cert {
            let item = await Self.until("an uploaded certificate") { store.certs?.certs.first { $0.origin == .uploaded } }
            store.select(item)
            store.upload = CertificateDraft(replacing: page == .manageSitesCertReplace ? item : nil)
        } else if absent {
            if page == .manageSitesUnsupported {
                view.state = .absent(installable: false)
                view.installer = nil
                store.sites = view
            } else if page != .manageSitesAbsent {
                store.sampleInstall(.started(package: .nginx, installer: .apt, action: .install))
                store.sampleInstall(.output(text: "Selecting previously unselected package nginx-common.\nUnpacking nginx-common…"))
                if page == .manageSitesSlow { store.sampleInstall(.slow) }
                if page == .manageSitesFailed { store.sampleInstall(.done(installed: false, enabled: false, started: false, code: 1, failure: .other, notes: [], version: nil)) }
            }
        } else if page != .manageSitesUnmanaged {
            guard let index = view.sites.firstIndex(where: { $0.kind == .proxy }) else { Self.fail("missing proxy site") }
            let proxy = view.sites[index]
            func notice(_ kind: SiteNoticeKind, _ key: String, _ detail: String? = nil) {
                view.notices = [SiteNotice(kind: kind, text: L(key), detail: detail)]
            }
            let diagnostic = "nginx: [emerg] unknown directive in /etc/nginx/conf.d/rokan-api.example.com.conf:3"
            switch page {
            case .manageSiteStats:
                await store.showStats(for: nil, range: .last7)
            case .manageSiteStatsErrors:
                await store.showStats(for: proxy, range: .today)
                store.stats.metric = .errorRate
                await store.showStatsDetail(.errors)
            case .manageSiteStatsEmpty:
                guard let empty = view.sites.first(where: { $0.kind == .redirect }) else { Self.fail("missing empty site") }
                await store.showStats(for: empty, range: .last7)
            case .manageSitesForm, .manageSitesRejected, .manageSitesStatic, .manageSitesRedirect:
                let draft = SiteDraft()
                draft.name = "example.com"
                draft.domains = "example.com\nwww.example.com\nstatic.example.com"
                if page == .manageSitesStatic {
                    draft.kind = .static
                } else if page == .manageSitesRedirect {
                    draft.kind = .redirect
                    draft.redirect.target = "https://api.example.com"
                } else {
                    draft.proxies = [SiteProxy(path: "/", target: "http://127.0.0.1:3000", websocket: false),
                                     SiteProxy(path: "/ws/", target: "http://127.0.0.1:3001", websocket: true)]
                    draft.https = true
                    draft.binding = store.certs?.certs.first { $0.names.contains("example.com") }?.binding
                    if page == .manageSitesRejected {
                        draft.message = L("manage-site-rejected")
                        draft.output = diagnostic
                    }
                }
                store.siteDraft = draft
            case .manageSitesConfig:
                guard let file = view.sites.first(where: { $0.name == nil }) else { Self.fail("missing manual site") }
                await store.openConfig(file.file)
                guard let editor = store.configEditor else { Self.fail("missing configuration editor") }
                editor.file.content = [
                    "server {", "    listen 80;", "    listen [::]:80;", "    server_name mail.example.com webmail.example.com;",
                    "    return 301 https://$host$request_uri;", "}", "", "server {", "    listen 443 ssl;", "    listen [::]:443 ssl;",
                    "    server_name mail.example.com webmail.example.com;", "", "    ssl_certificate /etc/ssl/mail/fullchain.pem;",
                    "    ssl_certificate_key /etc/ssl/mail/privkey.pem;", "", "    location / {", "        proxy_pass http://127.0.0.1:8025;",
                    "        proxy_set_header Host $host;", "    }", "}"
                ].joined(separator: "\n")
                editor.file.path = "/etc/nginx/sites-available/mail"
                editor.file.sites = ["mail.example.com (80)", "mail.example.com (443)"]
                editor.impact = siteImpact(file: editor.file, sites: [])
            case .manageSitesManual:
                guard let site = view.sites.first(where: { $0.name == nil }) else { Self.fail("missing manual site") }
                await store.selectSite(site)
            case .manageSitesHistory, .manageSitesDisable, .manageSitesDelete, .manageSitesEdited, .manageSitesMissing:
                if page == .manageSitesEdited {
                    view.sites[index].condition = .edited
                    view.sites[index].conditionText = L("manage-site-edited")
                    store.sites = view
                }
                let other = page == .manageSitesDelete ? view.sites.first { $0.kind == .static } : nil
                await store.selectSite(other ?? view.sites[index])
                guard let detail = store.siteDetail else { Self.fail("missing site detail") }
                let action: ManageStore.SitePrompt.Action = switch page {
                case .manageSitesDelete: .delete
                case .manageSitesDisable: .disable
                case .manageSitesMissing: .missing
                case .manageSitesEdited: .edited
                default: .history
                }
                store.sitePrompt = .init(detail, action)
            default:
                switch page {
                case .manageSitesNoDirectory:
                    view.directory = nil
                    view.permissions.form = false
                    notice(.noDirectory, "manage-site-no-directory")
                case .manageSitesBroken:
                    view.permissions.form = false
                    notice(.broken, "manage-site-broken", diagnostic)
                case .manageSitesStopped:
                    view.running = false
                    notice(.stopped, "manage-site-stopped")
                case .manageSitesIncomplete:
                    let path = view.sites.first { $0.name == nil }?.file ?? "/etc/nginx/nginx.conf"
                    let text = L("manage-site-incomplete", ["file": path, "line": "41", "reason": L("manage-cert-syntax")])
                    view.notices = [SiteNotice(kind: .readIncomplete, text: text, detail: path)]
                case .manageSitesRestored: notice(.restored, "manage-site-restored", L("time-today", ["time": "13:58"]))
                case .manageSitesRestoreFailed:
                    view.permissions.form = false
                    view.notices = [SiteNotice(kind: .restoreFailed, text: L("manage-site-restore-files", ["count": "1"]), detail: proxy.file)]
                case .manageSitesSelinux: notice(.selinux, "manage-site-selinux")
                case .manageSitesUnloaded:
                    view.sites[index].condition = .unloaded
                    view.sites[index].conditionText = L("manage-site-unloaded")
                    view.unloaded = L("ui-site-not-included", ["path": (proxy.file as NSString).deletingLastPathComponent, "count": "1"])
                case .manageSitesFirewall:
                    let result = SiteResult(banPending: false, applied: true, message: L("manage-site-applied"), output: nil, revision: nil, closedPorts: [443])
                    store.previewSaved(result, name: proxy.domains.first ?? "")
                case .manageSitesInstalled:
                    store.sampleInstall(.started(package: .nginx, installer: .apt, action: .install))
                    store.sampleInstall(.done(installed: true, enabled: true, started: true, code: 0, failure: nil, notes: [], version: nil))
                default: break
                }
                store.sites = view
                await store.selectSite(view.sites[index])
            }
        }
        if store.packagePrompt != nil || store.siteDraft != nil || store.configEditor != nil || store.sitePrompt != nil || store.upload != nil {
            _ = await Self.until("the sites sheet") { window.attachedSheet }
        }
    }
    #endif

    private static func overlay(_ views: [NSView], in content: NSView) {
        let stack = NSStackView(views: views)
        stack.orientation = .vertical
        stack.alignment = .trailing
        stack.spacing = 6
        stack.appearance = NSAppearance(named: .darkAqua)
        stack.frame.size = stack.fittingSize
        stack.frame.origin = NSPoint(x: content.bounds.maxX - stack.frame.width - 8, y: content.bounds.maxY - stack.frame.height - 8)
        content.addSubview(stack)
    }

    private static func hasEditor(in sheet: NSWindow) -> Bool {
        element("sheet-editor", in: sheet) != nil
    }

    private static func element(_ identifier: String, in root: NSObject) -> NSObject? {
        var stack: [NSObject] = [root]
        while let element = stack.popLast() {
            if element.responds(to: NSSelectorFromString("accessibilityIdentifier")),
               element.value(forKey: "accessibilityIdentifier") as? String == identifier,
               element.responds(to: NSSelectorFromString("accessibilityFrame")),
               let frame = element.value(forKey: "accessibilityFrame") as? NSValue, !frame.rectValue.isEmpty { return element }
            if element.responds(to: NSSelectorFromString("accessibilityChildren")) {
                stack += element.value(forKey: "accessibilityChildren") as? [NSObject] ?? []
            }
            stack += (element as? NSWindow)?.childWindows ?? []
        }
        return nil
    }

    private static func drawnRow(_ line: String, in view: TerminalView) -> Int? {
        (view.accessibilityValue() as? String)?.components(separatedBy: "\n").firstIndex(of: line)
    }

    private static func capture(
        _ content: NSView, window: NSWindow, toast: NSPanel?, panes: [(view: TerminalView, line: String)], lights: Bool, editor: CGFloat?, path: String
    ) throws {
        let bounds = content.bounds
        func cached(_ view: NSView) -> CGImage {
            guard let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { fail("cannot allocate window cache") }
            view.cacheDisplay(in: view.bounds, to: bitmap)
            guard let image = bitmap.cgImage else { fail("cannot read window cache") }
            return image
        }
        func canvas(_ width: Int, _ height: Int) -> CGContext {
            guard let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
                                          space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                          bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { fail("cannot allocate screenshot") }
            return context
        }
        func placed(_ rect: NSRect) -> NSRect {
            content.isFlipped ? NSRect(x: rect.minX, y: bounds.height - rect.maxY, width: rect.width, height: rect.height) : rect
        }
        let main = cached(content)
        let backing = canvas(main.width, main.height)
        backing.scaleBy(x: CGFloat(main.width) / bounds.width, y: CGFloat(main.height) / bounds.height)
        backing.setFillColor(window.backgroundColor.cgColor)
        backing.fill(bounds)
        backing.draw(main, in: bounds)
        if lights {
            for type in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
                guard let button = window.standardWindowButton(type) else { fail("missing window button") }
                backing.draw(cached(button), in: placed(content.convert(button.bounds, from: button)))
            }
        }
        var checks = panes.map { view, line in
            guard let index = drawnRow(line, in: view) else { fail("terminal line disappeared: \(line)") }
            let row = NSRect(x: view.padding, y: view.bounds.maxY - view.padding - CGFloat(index + 1) * view.font.cellHeight,
                             width: view.font.cellWidth * CGFloat(line.count), height: view.font.cellHeight)
            return content.convert(row, from: view)
        }
        var nextSheet = window.attachedSheet
        if nextSheet == nil && editor != nil { fail("editor sheet disappeared") }
        while let sheet = nextSheet, let view = sheet.contentView {
            let screen = sheet.convertToScreen(view.convert(view.bounds, to: nil))
            let rect = placed(content.convert(window.convertFromScreen(screen), from: nil))
            if editor == nil || !hasEditor(in: sheet) {
                backing.setFillColor(sheet.backgroundColor.withAlphaComponent(1).cgColor)
                backing.fill(rect)
            }
            backing.draw(cached(view), in: rect)
            #if !ROKAN_PERF
            if let tip = TooltipShot.visible(in: sheet) {
                backing.draw(cached(tip), in: content.convert(window.convertFromScreen(sheet.convertToScreen(tip.convert(tip.bounds, to: nil))), from: nil))
            }
            #endif
            for child in sheet.childWindows ?? [] where child !== toast {
                guard let view = child.contentView else { continue }
                backing.draw(cached(view), in: content.convert(window.convertFromScreen(child.frame), from: nil))
            }
            if let editor { checks.append(rect.insetBy(dx: editor, dy: editor)) }
            nextSheet = sheet.attachedSheet
        }
        if let toast, let view = toast.contentView {
            backing.draw(cached(view), in: content.convert(window.convertFromScreen(toast.frame), from: nil))
        }
        let zoom = CGFloat(max(1, UserDefaults.standard.integer(forKey: "RokanShotScale")))
        let size = NSSize(width: MainWindowController.designSize.width * zoom, height: MainWindowController.designSize.height * zoom)
        let shrink = CGAffineTransform(scaleX: size.width / bounds.width, y: size.height / bounds.height)
        let output = canvas(Int(size.width), Int(size.height))
        output.interpolationQuality = .high
        guard let composite = backing.makeImage() else { fail("cannot composite screenshot") }
        output.draw(composite, in: NSRect(origin: .zero, size: size))
        guard let pixels = output.makeImage() else { fail("cannot scale screenshot") }
        let bitmap = NSBitmapImageRep(cgImage: pixels)
        for rect in checks.map({ $0.applying(shrink) }) where !hasInk(bitmap, in: rect) {
            fail("rokan-shot-capture-diagnostic: empty screenshot region \(rect)")
        }
        guard let png = bitmap.representation(using: .png, properties: [:]) else { fail("cannot encode screenshot") }
        try png.write(to: URL(fileURLWithPath: path), options: .atomic)
    }

    private static func hasInk(_ bitmap: NSBitmapImageRep, in rect: NSRect) -> Bool {
        let region = rect.intersection(CGRect(x: 0, y: 0, width: bitmap.pixelsWide, height: bitmap.pixelsHigh))
        guard !region.isEmpty else { return false }
        let x0 = Int(ceil(region.minX)), y0 = bitmap.pixelsHigh - Int(floor(region.maxY))
        let x1 = Int(floor(region.maxX)), y1 = bitmap.pixelsHigh - Int(ceil(region.minY))
        guard x0 < x1, y0 < y1, let bg = bitmap.colorAt(x: x0, y: y0) else { return false }
        var ink = 0
        for y in y0..<y1 {
            for x in x0..<x1 {
                guard let c = bitmap.colorAt(x: x, y: y) else { continue }
                if max(abs(c.redComponent - bg.redComponent), abs(c.greenComponent - bg.greenComponent),
                       abs(c.blueComponent - bg.blueComponent)) > 0.15 {
                    ink += 1
                    if ink >= 12 { return true }
                }
            }
        }
        return false
    }

    private func seedQuickCommands() async throws {
        let examples: [(String, String, QuickClick)] = [
            (L("ui-shot-disk-usage"), "df -h", .fill), (L("ui-monitor-memory"), "free -m", .fill), (L("ui-shot-container-list"), "docker ps", .execute),
            (L("ui-shot-nginx-status"), "systemctl status nginx", .execute), (L("ui-shot-nginx-log"), "tail -f /var/log/nginx/error.log", .execute),
            (L("ui-shot-update-packages"), "sudo apt update", .fill),
        ]
        for (name, command, click) in examples {
            try await model.settings.saveQuickCommand(id: nil, name: name, command: command, group: click == .execute ? L("ui-shot-troubleshoot") : "", click: click)
        }
    }
}

@MainActor private final class ShotHost: StatusHost {
    var clicked: (() -> Void)?
    var onAppearanceChange: (() -> Void)?
    var onDismiss: (() -> Void)?
    let appearance = NSAppearance(named: .darkAqua)!
    private(set) var image: NSImage?
    private(set) var title: String?
    private(set) var content: NSView?
    private(set) var removed = false
    var isPresented: Bool { content != nil }
    var isVisible = true

    func remove() {
        dismiss()
        removed = true
    }

    func show(image: NSImage, label: String, title: String?, toolTip: String?, length: CGFloat) {
        self.image = image
        self.title = title
    }

    func present(_ content: NSView) { self.content = content }

    func dismiss() {
        guard content != nil else { return }
        content = nil
        onDismiss?()
    }
}
#endif
