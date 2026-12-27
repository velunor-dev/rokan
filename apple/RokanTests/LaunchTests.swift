// Tests Debug launch selection, isolation and probe timing. Exercise real backend startup only in a fresh
// temporary directory under the isolation constraints in Launch.swift.
import Foundation
import QuartzCore
@testable import Rokan
import RokanCore
import RokanKit
import Testing

@MainActor struct LaunchTests {
    private func parse(_ arguments: [String], environment: [String: String] = [:], info: [String: Any] = [:]) -> Result<Launch, Launch.Invalid> {
        Result { () throws(Launch.Invalid) in try Launch.parse(["Rokan"] + arguments, environment: environment, info: info) }
    }

    private func mock(_ arguments: [String]) -> (MockScenario, Probe.Mode?, MockPrompt?)? {
        guard case .success(.mock(let scenario, let probe, let prompt)) = parse(arguments) else { return nil }
        return (scenario, probe, prompt)
    }

    private func invalid(_ arguments: [String]) -> String? {
        guard case .failure(let error) = parse(arguments) else { return nil }
        return error.message
    }

    @Test func keyStoreDeniedLaunch() {
        #expect(mock(["-RokanMock", "keystore-denied"])?.0 == .keyStoreDenied)
    }

    @Test func normalAndTestLaunches() {
        guard case .success(.host) = parse([]) else { Issue.record("expected host"); return }
        guard case .success(.test) = parse(["-RokanPerf", "idle"], environment: ["XCTestConfigurationFilePath": "x"]) else {
            Issue.record("expected test")
            return
        }
    }

    @Test func updateTestCopiesLaunchOnTheFirstRunMock() {
        let info = ["RokanUpdateTestRecord": "/tmp/record"]
        for arguments in [[], ["-RokanIsolated", "/tmp"]] {
            guard case .success(.mock(.firstRun, nil, nil)) = parse(arguments, info: info) else {
                Issue.record("expected the first-run mock for \(arguments)")
                return
            }
        }
        guard case .success(.test) = parse([], environment: ["XCTestConfigurationFilePath": "x"], info: info) else {
            Issue.record("expected test")
            return
        }
    }

    @Test func screenshotLaunches() throws {
        for page in ShotPage.allCases {
            let (flag, scenario) = switch page {
            case .welcome: ("first-run", MockScenario.firstRun)
            case .manageUnselected: ("populated", .populated(connections: 3, groups: 1))
            case .recoveryReminder: ("showcase", .showcase)
            case .sidebarHostMenu, .tabMenu, .commandBarMenu, .processBars: ("overview", .overview)
            case .welcomeEmpty, .manageEmpty: ("welcome-empty", .populated(connections: 0, groups: 0))
            case .lock: ("locked", .locked)
            case .keyStoreDenied: ("keystore-denied", .keyStoreDenied)
            case .keyStoreUnavailable: ("keystore-unavailable", .keyStoreUnavailable)
            case .keyStoreWaiting: ("keystore-waiting", .keyStoreWaiting)
            case .overview, .overviewNarrow, .overviewCollapsed, .columns, .tray, .terminal, .splitMenu, .filesPermissions, .transfers, .transfersPopover:
                ("overview", .overview)
            #if !ROKAN_PERF
            case .tooltipHostCell, .tooltipTerminalTab, .tooltipTopbar: ("overview", .overview)
            case .manageSecurity, .manageSecurityMissing, .manageSecurityInstalling, .manageSecurityEpel, .manageSecurityConfirmEpel,
                 .manageSecurityRhel, .manageSecurityOld, .manageSecurityStopped, .manageSecurityAdded, .manageSecurityRemove,
                 .manageSecurityBan, .manageSecurityRefused, .manageSecurityJail, .manageSecuritySsh, .manageSecuritySocket,
                 .manageSecurityPassword, .manageSecurityKey, .manageSecurityRoot, .manageSecurityVerifying, .manageSecuritySwitch,
                 .manageSecurityClose, .manageSecurityOverride, .manageSecurityReverted, .manageSecurityLogins, .manageSecurityTruncated,
                 .manageSecurityLoading, .manageSecurityEmpty, .manageSecurityRules, .manageSecurityForwards, .manageSecurityPolicy,
                 .manageSecurityZone, .manageSecurityOutbound, .manageSecurityOldFirewall, .manageSecurityPing,
                 .manageSecuritySite, .manageSecuritySiteCustom, .manageSecuritySiteDirect, .manageSecuritySiteMissing,
                 .manageSecuritySitePending: ("management", .management)
            case .manageSiteStats, .manageSiteStatsErrors, .manageSiteStatsEmpty,
                 .manageSites, .manageSitesManual, .manageSitesForm, .manageSitesStatic,
                 .manageSitesRedirect, .manageSitesConfig, .manageSitesRejected, .manageSitesHistory,
                 .manageSitesDisable, .manageSitesDelete, .manageSitesEdited, .manageSitesMissing,
                 .manageSitesAbsent, .manageSitesUnsupported, .manageSitesInstalling, .manageSitesSlow,
                 .manageSitesInstalled, .manageSitesFailed, .manageSitesUnmanaged, .manageSitesNoDirectory,
                 .manageSitesIncomplete, .manageSitesBroken, .manageSitesStopped, .manageSitesRestored,
                 .manageSitesRestoreFailed, .manageSitesFirewall, .manageSitesSelinux, .manageSitesUnloaded,
                 .manageSitesCertUpload, .manageSitesCertReplace: ("management", .management)
            case .manageCertIssue, .manageCertIssueCloudflare, .manageCertIssueManual,
                 .manageCertIssueProgress, .manageCertIssueWaiting, .manageCertIssuePending,
                 .manageCertIssueCloudProgress, .manageCertIssueDone, .manageCertIssueManualDone,
                 .manageCertIssueStaging, .manageCertIssueUndeployed, .manageCertIssueRedirect,
                 .manageCertIssueMissing, .manageCertIssueAuthorization, .manageCertIssueLimit,
                 .manageCertIssueTimeout, .manageCertIssueDetail, .manageCertIssueCloudDetail,
                 .manageCertIssueManualDetail, .manageCertIssueRenewFailed, .manageCertIssueEarly,
                 .manageCertIssueReplace, .manageCertIssueDeployDetail, .manageCertIssueSiteForm,
                 .manageCertIssueSiteMenu, .manageCertIssueSiteProgress, .manageCertIssueSiteDone,
                 .manageCertIssueSiteFailed, .manageCertIssueSiteConflict, .manageCertIssueSiteResume: ("management", .management)
            case .manageFirewall, .manageFirewallAdd, .manageFirewallEdit, .manageFirewallReverted, .manageFirewalld, .manageCerts, .manageCertRenewed: ("management", .management)
            case .manageInstallStale, .manageUpgradeConfirm, .manageIncludeConfirm, .manageIncludeManual,
                 .manageFirewallAbsent, .managePackageVersion: ("management", .management)
            case .manage, .manageRail, .manageCron, .manageCronEdit, .manageLogs, .manageStates, .manageConfirmSSH, .benchConfirm, .benchResult, .benchCompare, .agentStates, .sudoPrompt, .agentUninstall, .manageMac: ("management", .management)
            case _ where ["tunnel-", "topology", "latency-", "windows-", "desktops"].contains(where: page.rawValue.hasPrefix): ("overview", .overview)
            case _ where page.rawValue.contains("costs"): ("overview", .overview)
            case .managePlugins, .managePluginsEmpty: ("overview", .overview)
            case _ where page.rawValue.hasPrefix("plugins"): ("overview", .overview)
            case _ where page.rawValue.hasPrefix("manage-plugins") || page.rawValue.hasPrefix("route-"): ("management", .management)
            #endif
            default: ("showcase", .showcase)
            }
            let (actual, probe, prompt) = try #require(mock(["-RokanMock", flag, "-RokanShot", page.rawValue, "/tmp/x.png"]))
            #expect(actual == scenario)
            #expect(probe == .shot(page: page, path: "/tmp/x.png"))
            #expect(prompt == nil)
        }
    }

    @Test func invalidScreenshotArguments() {
        let overview = ["-RokanMock", "overview"]
        let shot = ["-RokanShot", "overview", "/tmp/x.png"]
        for args in [
            ["-RokanShot"], shot, overview + ["-RokanShot", "overview"], overview + ["-RokanShot", "overview", "x.png"],
            overview + ["-RokanShot", "unknown", "/tmp/x.png"], overview + ["-RokanShot", "welcome", "/tmp/x.png"],
            ["-RokanMock", "showcase", "-RokanShot", "transfers", "/tmp/x.png"], ["-RokanMock", "showcase"] + shot,
            ["-RokanMock", "showcase", "-RokanShot", "terminal", "/tmp/x.png"], overview + ["-RokanShot", "import", "/tmp/x.png"],
            ["-RokanMock", "first-run"] + shot, ["-RokanMock", "populated"] + shot, overview + shot + shot,
            overview + shot + ["-RokanSmoke", "1"], ["-RokanPerf", "idle"] + overview + shot,
            overview + shot + ["-RokanMockPrompt", "password"], overview + shot + ["-RokanIsolated", "/tmp"],
        ] {
            #expect(invalid(args) != nil, "\(args)")
        }
        guard case .success(.test) = parse(shot, environment: ["XCTestConfigurationFilePath": "x"]) else {
            Issue.record("expected test host")
            return
        }
    }

    @Test(arguments: ["pinned-idle", "terminal-memory", "history-default", "history-max"])
    func cancelledForegroundDispatchExitsBeforeStartingTheProbe(_ mode: String) throws {
        let lease = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let args = ["-RokanMock", "showcase", "-RokanPerf", mode]
        let environment = ["ROKAN_PERF_FRONT": lease.path]
        try Data().write(to: lease)
        let active = parse(args, environment: environment)
        try FileManager.default.removeItem(at: lease)
        guard case .success(.mock) = active else { Issue.record("Expected an active probe"); return }
        guard case .failure = parse(args, environment: environment) else {
            Issue.record("A delayed launch outlived its supervisor")
            return
        }
    }

    @Test func probeSlotCountsLateWake() async {
        #expect(await Probe.slot("late", at: CACurrentMediaTime() + 0.01, period: 0) != nil)
        #expect(await Probe.slot("on time", at: CACurrentMediaTime() + 0.01, period: 10) == nil)
    }

    @Test func isolatedLaunch() throws {
        let files = FileManager.default
        let root = files.temporaryDirectory.appendingPathComponent("rokan-launch-\(UUID().uuidString)").standardizedFileURL
        defer { try? files.removeItem(at: root) }
        let directory = { (path: String) throws -> URL in
            let url = root.appendingPathComponent(path)
            try files.createDirectory(at: url, withIntermediateDirectories: true)
            return url
        }
        let link = { (path: String) throws -> URL in
            let url = root.appendingPathComponent(path)
            try files.createSymbolicLink(at: url, withDestinationURL: try directory("elsewhere"))
            return url
        }
        let rejected = { (path: String) in invalid(["-RokanIsolated", path]) }

        let fresh = try directory("fresh")
        guard case .success(.isolated(let url)) = parse(["-RokanIsolated", fresh.path]) else {
            Issue.record("expected isolated")
            return
        }
        #expect(url.path == fresh.path)
        #expect(rejected("") == "-RokanIsolated needs an absolute path")
        #expect(rejected("relative/path") == "-RokanIsolated needs an absolute path")
        let missing = root.appendingPathComponent("missing").path
        #expect(rejected(missing) == "-RokanIsolated needs an existing directory that is not a symbolic link: \(missing)")
        let linked = try link("linked").path
        #expect(rejected(linked) == "-RokanIsolated needs an existing directory that is not a symbolic link: \(linked)")
        let used = try directory("used")
        _ = try directory("used/data")
        #expect(rejected(used.path) == "-RokanIsolated directory already holds data: \(used.path)")
        let home = try directory("home-linked")
        let homeLink = try link("home-linked/home").path
        #expect(rejected(home.path) == "-RokanIsolated home must not be a symbolic link: \(homeLink)")
        let ssh = try directory("ssh-linked")
        _ = try directory("ssh-linked/home")
        let sshLink = try link("ssh-linked/home/.ssh").path
        #expect(rejected(ssh.path) == "-RokanIsolated home must not be a symbolic link: \(sshLink)")
        #expect(invalid(["-RokanIsolated", fresh.path, "-RokanMock", "populated"]) == "-RokanIsolated cannot be combined with -RokanMock")
        #expect(invalid(["-RokanIsolated", fresh.path, "-RokanSmoke", "1"]) == "-RokanSmoke needs -RokanMock <scenario>")
    }

    @Test func isolatedConstructorBoots() async throws {
        let files = FileManager.default
        let root = files.temporaryDirectory.appendingPathComponent("rokan-isolated-\(UUID().uuidString)")
        let home = root.appendingPathComponent("home")
        try files.createDirectory(at: home, withIntermediateDirectories: true)
        defer { try? files.removeItem(at: root) }
        let bridge = Bridge()
        let app = RokanCore.App.isolated(dataDir: root.appendingPathComponent("data").path, home: home.path, agents: "", listener: bridge.listener)
        let model = AppModel(app: app, bridge: bridge)
        defer { model.shutdown() }
        model.start(system: SystemInfo(locale: "en", preferredScale: 100))
        try await Fixture(app: app, bridge: bridge, model: model).waitUntil { model.screen == .welcome || model.screen == .shell }
    }

    @Test func isolatedLogReportsStatusChanges() {
        var log = IsolatedLog()
        #expect(log.changes(sessions: [SessionView.sample("a", .ssh(connection: "host", name: "a"), .connecting)]) == ["session a host connecting"])
        #expect(log.changes(sessions: [SessionView.sample("a", .ssh(connection: "host", name: "a"), .connecting)]) == [])
        #expect(log.changes(sessions: [SessionView.sample("a", .ssh(connection: "host", name: "a"), .connected), SessionView.sample("b", .ssh(connection: "host", name: "b"), .failed(message: "no"))]) == ["session a host connected", "session b host failed"])
        #expect(log.changes(sessions: [SessionView.sample("a", .ssh(connection: "host", name: "a"), .disconnected(reason: "lost")), SessionView.sample("b", .ssh(connection: "host", name: "b"), .failed(message: "again"))]) == ["session a host disconnected"])
        #expect(log.changes(sessions: [SessionView.sample("a", .ssh(connection: "host", name: "a"), .reconnecting(attempt: 1, inSecs: 2))]) == ["session a host reconnecting", "session b host removed"])
        #expect(log.changes(sessions: [SessionView.sample("a", .ssh(connection: "host", name: "a"), .exited(code: 0, agentRemoved: false))]) == ["session a host exited"])
        #expect(log.changes(sessions: []) == ["session a host removed"])
        let line = IsolatedLog.line("started", at: Date(timeIntervalSince1970: 1_796_133_600.25), pid: 42)
        #expect(line == "ISOLATED 1796133600.250 pid=42 started")
    }

    @Test func isolatedPinAndMonitorTransitions() {
        var log = IsolatedLog()
        var pin = PinRow(connection: "host", name: "web", address: "example", state: .connecting, reason: nil)
        #expect(log.changes(pins: [pin]) == ["pin host connecting"])
        pin.state = .live
        #expect(log.changes(pins: [pin]) == ["pin host live"])
        #expect(log.changes(pins: [pin]).isEmpty)
        pin.state = .reconnecting
        #expect(log.changes(pins: [pin]) == ["pin host reconnecting"])
        #expect(log.changes(pins: []) == ["pin host removed"])
        #expect(log.changes(monitor: true) == ["monitor on"])
        #expect(log.changes(monitor: false) == ["monitor off"])
        #expect(log.changes(monitor: false).isEmpty)
    }

    @Test func isolatedForwardTransitions() {
        var log = IsolatedLog()
        var row = ForwardRow(
            id: "f", title: "", name: "", kind: .local, bind: "127.0.0.1", port: 51234, targetHost: "127.0.0.1", targetPort: 22,
            connection: "host", host: "web", connected: true, autoStart: false, state: .starting, detail: nil, since: nil, open: 0,
            total: 0, sent: 0, received: 0, group: "", listen: "127.0.0.1:51234", target: "127.0.0.1:22",
            link: "", tip: "", status: "", trafficText: "", receivedRates: [], sentRates: [], speed: ""
        )
        #expect(log.changes(forwards: [row]) == ["forward f host starting local 127.0.0.1:51234 fixtureTarget=1"])
        row.state = .running
        #expect(log.changes(forwards: [row]) == ["forward f host running local 127.0.0.1:51234 fixtureTarget=1"])
        row.received = 100
        #expect(log.changes(forwards: [row]).isEmpty)
        row.listen = "127.0.0.1:51345"
        #expect(log.changes(forwards: [row]) == ["forward f host running local 127.0.0.1:51345 fixtureTarget=1"])
        row.targetHost = "db.internal"
        row.targetPort = 5432
        row.target = "db.internal:5432"
        let lines = log.changes(forwards: [row])
        #expect(lines == ["forward f host running local 127.0.0.1:51345 fixtureTarget=0"])
        #expect(!lines.joined().contains("db.internal"))
        #expect(log.changes(forwards: []) == ["forward f host removed"])
    }

    @Test func theSystemKnowsEveryLanguageOfTheApp() async throws {
        let fixture = try await Fixture.make(.firstRun)
        defer { fixture.model.shutdown() }
        let declared = Set(Bundle.main.localizations)
        let missing = (fixture.model.settings.snapshot.languages.map(\.tag) + ["zh-Hant"]).filter { !declared.contains($0) }
        #expect(missing.isEmpty)
    }

    @Test func theAppsLanguageLeadsTheListMacOSReads() {
        let languages = UserDefaults.standard.volatileDomain(forName: UserDefaults.argumentDomain)["AppleLanguages"] as? [String]
        #expect(languages?.first == launchLanguage(home: nil, development: true, locale: AppModel.systemLanguage))
    }

    @Test func probeNeedsMock() {
        #expect(invalid(["-RokanSmoke", "1"]) == "-RokanSmoke needs -RokanMock <scenario>")
        #expect(invalid(["-RokanPerf", "idle"]) == "-RokanPerf needs -RokanMock <scenario>")
        #expect(invalid(["-RokanPerf", "keystroke"]) == "-RokanPerf needs -RokanMock <scenario>")
        #expect(invalid(["-RokanPerf", "group-hosts"]) == "-RokanPerf needs -RokanMock <scenario>")
        #expect(invalid(["-RokanPerf", "slow", "-RokanMock", "populated"]) == "unknown -RokanPerf mode: slow")
        #expect(invalid(["-RokanSmoke", "2", "-RokanMock", "populated"]) == "unknown -RokanSmoke value: 2")
        #expect(invalid(["-RokanMock", "nope", "-RokanSmoke", "1"]) == "unknown -RokanMock scenario: nope")
        #expect(invalid(["-RokanMock"]) == "unknown -RokanMock scenario: ")
    }
}
