import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct ManageStoreTests {
    @Test func matchingLogLinesHighlightEachLiteralOccurrence() {
        let line = "日志 [a] a [a]"
        let result = ManageLogs.highlighted(line, keyword: "[a]")
        #expect(String(result.characters) == line)
        #expect(result.runs.filter { $0.backgroundColor != nil }.count == 2)
        #expect(ManageLogs.highlighted(line, keyword: "") == AttributedString(line))
    }

    @Test func binaryLogMessageFollowsLanguageWithoutReloading() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let (fixture, stores) = try await Fixture.stores(.management)
            defer { fixture.model.shutdown() }
            let host = Fixture.Showcase.hosts[12]
            let store = stores.manage
            stores.sessions.connect(connection: host)
            store.watch(host)
            try await fixture.waitUntil(seconds: 8) { store.snapshot.status == .notInstalled }
            try await stores.monitor.installAgent(connection: host)
            try await fixture.waitUntil(seconds: 8) { store.snapshot.status == .available }
            store.section = .logs
            await store.refresh()
            let binary = try #require(store.files.first { $0.path.hasSuffix(".asl") })
            await store.wait(store.readFile(binary.path))
            #expect(store.fileText == "This file is binary and cannot be displayed.")
            try await fixture.speaking("zh-Hans") {
                #expect(store.fileText == "此文件为二进制格式，无法显示。")
            }
            await store.wait(store.readFile("system.log"))
            #expect(store.binaryMessage == nil)
        }
    }

    @Test func installingFail2banWaitsForACertificateChange() async throws {
        let (fixture, stores) = try await Fixture.stores(.management)
        let host = TestStatusHost()
        defer { host.close(); fixture.model.shutdown() }
        let store = stores.manage
        let linux = Fixture.Showcase.hosts[0]
        stores.sessions.connect(connection: linux)
        store.watch(linux)
        try await fixture.waitUntil(seconds: 8) { store.snapshot.status == .available }
        store.section = .certs
        await store.refresh()
        let cert = try #require(store.certs?.certs.first { $0.rokanID != nil })
        store.section = .security
        await store.refresh()
        store.sampleSecurity { $0.state?.fail2ban = .missing(epel: .none) }
        host.window.setContentSize(NSSize(width: 900, height: 700))
        host.present(NSHostingView(rootView: SecurityPage().environment(store).environment(stores.hosts).environment(fixture.model.settings).environment(WindowState())))
        func install() -> NSObject? { AX.all(in: host.window).first { AX.name($0) == L("manage-security-install") } }
        try await fixture.waitUntil { install().map(AX.enabled) == true }
        #expect(fixture.app.mockHold(call: MockCall.manage))
        store.deletingCert = cert
        let deleting = Task { await store.deleteCertificate(cert) }
        try await fixture.waitUntil { store.refused(.package(package: .fail2ban(epel: false))) }
        #expect(!store.refused(.security))
        try await fixture.waitUntil { install().map(AX.enabled) == false }
        #expect(fixture.app.mockRelease(call: MockCall.manage))
        await deleting.value
    }

    @Test func logFileSizesFollowALanguageSwitch() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let (fixture, stores) = try await Fixture.stores(.management)
            let host = TestStatusHost()
            defer { host.close(); fixture.model.shutdown() }
            try await stores.monitor.setEnabled(false)
            let linux = Fixture.Showcase.hosts[0]
            let store = stores.manage
            store.sampleTime = Date(timeIntervalSince1970: 1_795_932_120)
            stores.sessions.connect(connection: linux)
            store.watch(linux)
            try await fixture.waitUntil(seconds: 8) { store.snapshot.status == .available }
            store.section = .logs
            store.filesMode = true
            await store.refresh()
            host.window.setContentSize(NSSize(width: 900, height: 600))
            host.present(NSHostingView(rootView: ManageLogs().environment(store).environment(fixture.model.settings).environment(WindowState())))
            @MainActor func sizes(_ size: String) -> Int { host.texts.filter { $0.contains(size) }.count }
            try await fixture.waitUntil { sizes("1.4 MB") == 2 }
            try await fixture.speaking("ru") {
                try await fixture.waitUntil { sizes("1.4 MB") == 0 && sizes("1,4 MB") == 2 }
            }
        }
    }

    @Test func windowsServicesAreOnlyListed() async throws {
        let scene = try await ShellScene.make(page: .manage, scenario: .management)
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        let host = try #require(await scene.fixture.app.mockDesktops(scene: .mixed)?.first)
        let store = scene.stores.manage
        scene.stores.sessions.connect(connection: host)
        store.watch(host)
        try await scene.fixture.waitUntil(seconds: 8) {
            scene.hosting.layoutSubtreeIfNeeded()
            return store.snapshot.status == .available && !store.services.isEmpty
        }
        #expect(store.readOnlyServices && store.sections == [.services])
        let texts = AX.all(in: scene.frame).map(AX.name)
        for id in ["manage-start", "manage-stop", "manage-restart", "manage-reload", "ui-more"] {
            #expect(!texts.contains { text in store.services.contains { text.hasPrefix(L(id)) && text.hasSuffix($0.unit) } || text == L(id) }, "\(id)")
        }
    }

    @Test func macManageShowsCronAndLogsOnly() async throws {
        let scene = try await ShellScene.make(page: .manage, scenario: .management)
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        let host = Fixture.Showcase.hosts[12]
        let store = scene.stores.manage
        store.sampleTime = Date(timeIntervalSince1970: 1_795_932_120)
        func loaded(_ condition: @MainActor () -> Bool) async -> Bool {
            await eventually(within: .seconds(8)) {
                scene.hosting.layoutSubtreeIfNeeded()
                return condition()
            }
        }
        scene.stores.sessions.connect(connection: host)
        store.watch(host)
        try #require(await loaded { store.snapshot.status == .notInstalled })
        #expect(store.snapshot.system == .mac)
        #expect(AX.texts(in: scene.frame).contains { $0.contains(L("manage-mac-install-note")) })
        try await scene.stores.monitor.installAgent(connection: host)
        try #require(await loaded { store.snapshot.status == .available && store.job != nil })
        #expect(store.sections == [.cron, .logs] && store.section == .cron)
        #expect(store.jobCount == 2)
        #expect(store.services.isEmpty)
        #expect(store.cron?.timers.isEmpty == true)
        #expect(AX.find("manage-services", in: scene.frame) == nil)
        #expect(AX.find("manage-sites", in: scene.frame) == nil)
        #expect(AX.find("manage-cron", in: scene.frame) != nil)
        #expect(AX.find("manage-plugins-add", in: scene.frame) == nil)
        #expect(AX.texts(in: scene.frame).contains(L("manage-mac-unsupported")))
        AX.press(try #require(AX.find("manage-logs", in: scene.frame)))
        try #require(await loaded { store.section == .logs && store.path != nil })
        #expect(store.filesMode && store.journal.isEmpty)
        #expect(store.path == "system.log")
        #expect(store.files.map(\.path) == ["DiagnosticMessages/2026.12.08.asl", "current", "system.log"])
        await store.wait(store.readFile("current"))
        #expect(store.path == "current" && store.fileText == L("ui-manage-binary-log"))
        #expect(AX.find("manage-journal", in: scene.frame) == nil)
        #expect(AX.texts(in: scene.frame).contains(L("ui-manage-log-files")))
        #expect(AX.texts(in: scene.frame).contains(L("manage-mac-unsupported")))

        let linux = Fixture.Showcase.hosts[0]
        scene.stores.sessions.connect(connection: linux)
        store.watch(linux)
        try #require(await loaded { !store.journal.isEmpty })
        #expect(store.sections == [.services, .cron, .logs, .firewall, .security, .sites, .certs])
        #expect(!store.filesMode)
        #expect(AX.find("manage-services", in: scene.frame) != nil)
        #expect(AX.find("manage-journal", in: scene.frame) != nil)
        #expect(AX.find("manage-plugins-add", in: scene.frame) != nil)
        #expect(!AX.texts(in: scene.frame).contains(L("manage-mac-unsupported")))
    }

    @Test(arguments: [
        (12, "ui-manage-install", nil), (14, "monitor-agent-authorize", nil), (16, "manage-terminal", nil),
        (1, nil, ManageStatus.notInstalled), (2, nil, .needsUpdate), (3, nil, .unsupported),
    ] as [(Int, String?, ManageStatus?)])
    func managementProbe(index: Int, action: String?, expected: ManageStatus?) async throws {
        let (fixture, stores) = try await Fixture.stores(action == nil ? .management : .showcase)
        defer { fixture.model.shutdown() }
        try await stores.monitor.setEnabled(false)
        let host = Fixture.Showcase.hosts[index]
        stores.manage.watch(host)
        #expect(stores.manage.snapshot.status == .disconnected)
        try await fixture.waitUntil { stores.manage.snapshot.empty?.action == L("manage-connect") }
        stores.sessions.connect(connection: host)
        if let action {
            try await fixture.waitUntil(seconds: 8) { stores.manage.snapshot.empty?.action == L(action) }
            let empty = try #require(stores.manage.snapshot.empty)
            #expect(!empty.title.isEmpty && !empty.detail.isEmpty)
            if index == 16 { #expect(empty.detail.contains("systemd")) }
            if index == 14 { #expect(empty.detail.contains("ops-01")) }
            return
        }
        let status = try #require(expected)
        try await fixture.waitUntil(seconds: 8) { stores.manage.snapshot.status == status }
        #expect(stores.manage.services.isEmpty)
        if status == .needsUpdate {
            #expect(fixture.app.mockAgent(connection: host, mode: .stale))
            try await stores.monitor.installAgent(connection: host)
            try await fixture.waitUntil(seconds: 8) { stores.manage.snapshot.status == .available }
            #expect(stores.manage.snapshot.agentError == nil)
        }
    }

    @Test func failedServiceActionFollowsInspectorVisibility() async throws {
        let (fixture, store) = try await management(.services)
        defer { fixture.model.shutdown() }
        let nginx = try #require(store.services.first { $0.unit == "nginx.service" })
        await store.wait(store.request(nginx, .restart))
        store.inspectorVisible = true
        #expect(store.inspectorError && store.issue?.action.contains(nginx.unit) == true)
        store.inspectorVisible = false
        #expect(!store.inspectorError)
    }

    @Test(arguments: [false, true]) func historySheetMenusOpenRestoreConfirmation(site: Bool) async throws {
        let scene = try await ShellScene.make(page: .manage, scenario: .management)
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        scene.frame.setFrameOrigin(NSPoint(x: -20000, y: -20000))
        scene.frame.orderFrontRegardless()
        let store = scene.stores.manage
        let host = Fixture.Showcase.hosts[0]
        store.watch(host)
        scene.stores.sessions.connect(connection: host)
        try await scene.fixture.waitUntil(seconds: 12) {
            scene.hosting.layoutSubtreeIfNeeded()
            return store.jobCount == 12
        }
        store.section = site ? .sites : .cron
        let row: String
        if site {
            row = "site-version-previous"
            try await scene.until { store.sites != nil && store.canEditSites }
            await store.selectSite(try #require(store.sites?.sites.first { $0.kind == .static }))
            var detail = try #require(store.siteDetail)
            detail.history = [SiteVersion(id: "current", at: 200, action: .saved), SiteVersion(id: "previous", at: 100, action: .created)]
            store.sitePrompt = ManageStore.SitePrompt(detail, .history)
        } else {
            let entry = try #require(store.cron?.groups.first { $0.source == .user }?.entries.first)
            await store.wait(store.edit(.user, entry: entry, change: .pause(line: entry.line, paused: true)))
            await store.wait(store.history(.user))
            let backup = try #require(store.backups?.items.first)
            row = "cron-backup-" + backup.id
        }
        try await scene.until { AX.find(row, in: scene.frame.attachedSheet) != nil }
        let sheet = try #require(scene.frame.attachedSheet)
        let frame = sheet.convertFromScreen(try #require(AX.frame(row, in: sheet)))
        let click = try #require(NSEvent.mouseEvent(with: .rightMouseDown, location: CGPoint(x: frame.midX, y: frame.midY),
            modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: sheet.windowNumber,
            context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        NSApp.sendEvent(click)
        try await scene.until { AX.find("history-restore", in: sheet) != nil }
        AX.press(try #require(AX.find("history-restore", in: sheet)))
        let button = site ? "site-restore-cancel" : "dialog-cancel"
        try await scene.until { AX.find(button, in: sheet.attachedSheet) != nil }
        AX.press(try #require(AX.find(button, in: sheet.attachedSheet)))
        try await scene.until { sheet.attachedSheet == nil }
        store.sitePrompt = nil
        store.backups = nil
        try await scene.until { scene.frame.attachedSheet == nil }
    }

    @Test func scheduledJobsLoadWithNextRuns() async throws {
        let (fixture, store) = try await management(.cron)
        defer { fixture.model.shutdown() }
        #expect(store.jobCount == 12)
        let job = try #require(store.cron?.groups.first?.entries.first)
        #expect(job.nextRuns.count == 3)
    }

    @Test func logBlocksReachTheStoreAndClearOnUnmount() async throws {
        let (fixture, store) = try await management(.logs)
        defer { fixture.model.shutdown() }
        store.sampleTime = Date(timeIntervalSince1970: 1_795_932_120)
        await store.wait(store.query())
        let count = store.journal.count
        let storage = store.reserveJournalRow()
        store.follow(true)
        try await fixture.waitUntil { store.journal.count > count }
        #expect(store.journal.last?.message == "Connection restored")
        #expect(store.journal.withUnsafeBufferPointer { UInt(bitPattern: $0.baseAddress) } == storage)
        store.filesMode = true
        await store.refresh()
        let initial = store.fileText
        await store.searchFile("upstream")
        #expect(store.matches?.count == 2)
        store.follow(true)
        try await fixture.waitUntil { store.fileText != initial }
        #expect(store.fileText == initial + "2026/11/29 14:02:01 [info] connection recovered\n")
        store.unwatch()
        #expect(store.cron == nil && store.files.isEmpty && store.journal.isEmpty && !store.following && store.fileText.isEmpty)
    }

    @Test func narrowManagementKeepsTheHostPickerAndRestoresTheSidebar() async throws {
        let scene = try await ShellScene.make(page: .manage, scenario: .management)
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        let metrics = scene.settings.theme.metrics
        scene.resize(CGFloat(metrics.centerMinWidth + metrics.sidebarWidth) - 1)
        try await scene.until { scene.window.dockAuto["manage"]?.contains(.leading) == true }
        #expect(AX.find("manage-host", in: scene.frame) != nil)
        #expect(AX.find("manage-cron", in: scene.frame) != nil)
        #expect(AX.find("dock-splitter-leading", in: scene.frame) == nil)
        #expect(scene.settings.layouts["manage"]?.leading.collapsed != true)
        scene.resize(1440)
        try await scene.until { AX.find("dock-splitter-leading", in: scene.frame) != nil }
    }

    @Test func managementPageLoadsAndReleasesTheWatch() async throws {
        let scene = try await ShellScene.make(page: .manage, scenario: .management)
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        let store = scene.stores.manage
        let host = Fixture.Showcase.hosts[0]
        store.sampleTime = Date(timeIntervalSince1970: 1_795_932_120)
        store.watch(host)
        scene.stores.sessions.connect(connection: host)
        try await scene.fixture.waitUntil(seconds: 12) {
            scene.hosting.layoutSubtreeIfNeeded()
            return store.detail?.service.unit == "nginx.service" && store.jobCount == 12
        }
        #expect(AX.value(try #require(AX.find("manage-host", in: scene.frame))) == "prod-web-01")
        let version = try #require(store.snapshot.agentVersion)
        #expect(AX.texts(in: scene.frame).contains { $0.contains("prod-web-01 · agent " + version) })
        let stop = try #require(AX.find("manage-service-stop", in: scene.frame))
        #expect(AX.name(stop).contains(L("manage-stop")))
        #expect(AX.name(stop).contains("nginx.service"))
        AX.press(stop)
        try await scene.until { store.pending?.action == .stop }
        store.pending = nil
        let inactive = try #require(store.services.first { $0.active == "inactive" })
        await store.wait(store.select(inactive))
        let dock = try #require(AX.find("dock-trailing", in: scene.frame))
        func start() -> NSObject? { AX.all(in: dock).first { AX.name($0) == L("manage-start") } }
        try await scene.until { start() != nil }
        let button = AX.frame(try #require(start()))
        let collapse = try #require(AX.frame("dock-trailing-collapse", in: scene.frame))
        #expect(button.maxX <= collapse.minX)
        AX.press(try #require(AX.find("layout-toggle-leading", in: scene.frame)))
        try await scene.until { AX.find("manage-cron", in: scene.frame) != nil }
        try await scene.until { scene.settings.layouts["manage"]?.leading.collapsed == true }
        let cron = try #require(AX.find("manage-cron", in: scene.frame))
        #expect(AX.name(cron) == L("ui-manage-cron") + " · 12")
        #expect(AX.value(try #require(AX.find("manage-host", in: scene.frame))) == "prod-web-01")
        #expect(AX.find("dock-splitter-leading", in: scene.frame) == nil)
        AX.press(cron)
        try await scene.until { store.section == .cron }
        AX.press(try #require(AX.find("dock-leading-collapse", in: scene.frame)))
        try await scene.until { scene.settings.layouts["manage"]?.leading.collapsed == false }
        try await scene.until { AX.find("ui-manage-search-command", in: scene.frame) != nil }
        AX.press(try #require(AX.find("manage-logs", in: scene.frame)))
        try await scene.until { !store.journal.isEmpty }
        scene.fixture.model.page = .overview
        try await scene.until { store.snapshot.connection.isEmpty }

        let board = NSPasteboard(name: .init(UUID().uuidString))
        defer { board.releaseGlobally() }
        let command = "date -u"
        scene.hosting.rootView = AnyView(ManageCommand(text: command)
            .environment(scene.settings).environment(\.pasteboard, SystemPasteboard(name: board.name)))
        try await scene.until { AX.find("manage-copy-command", in: scene.frame) != nil }
        AX.press(try #require(AX.find("manage-copy-command", in: scene.frame)))
        #expect(board.string(forType: .string) == command)
    }

    @Test func cronEditorGeneratesTheExpressionForTheSelectedFrequency() async throws {
        let (fixture, stores) = try await Fixture.stores(.management)
        let window = NSWindow(contentRect: NSRect(x: -20000, y: -20000, width: 800, height: 700), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        AX.enable(true)
        defer { AX.enable(false); fixture.close(window) }
        let store = stores.manage
        let host = Fixture.Showcase.hosts[0]
        stores.sessions.connect(connection: host)
        store.watch(host)
        try await fixture.waitUntil(seconds: 8) { store.snapshot.status == .available }
        store.section = .cron
        await store.refresh()
        let job = try #require(store.cron?.groups.first?.entries.first)
        await store.wait(store.edit(.user, entry: job))
        let editor = try #require(store.editor)
        window.contentView = NSHostingView(rootView: CronEditorSheet(editor: editor).environment(stores.hosts).environment(store).environment(fixture.model.settings))
        window.orderFrontRegardless()
        try await fixture.waitUntil(laying: window.contentView) { AX.find("cron-source", in: window) != nil }
        let picker = try #require(AX.find("cron-frequency", in: window))
        #expect(AX.value(picker) == L("ui-manage-minutes"))
        for choice in ["ui-manage-daily", "ui-manage-custom-frequency"] {
            AX.press(try #require(AX.find("cron-frequency", in: window)))
            try await fixture.waitUntil(laying: window.contentView) { AX.find(choice, in: window) != nil }
            AX.press(try #require(AX.find(choice, in: window)))
            try await fixture.waitUntil(laying: window.contentView) { AX.find("cron-frequency", in: window).map(AX.value) == L(choice) }
        }
        try await fixture.waitUntil(laying: window.contentView) { AX.find("cron-expression", in: window).map(AX.value) == "0 0 * * *" }
        store.close(editor)
        await #expect(throws: CancellationError.self) { try await store.preview("@daily", editor: editor) }
    }
}

extension ManageStoreTests {
    private func management(_ section: ManageStore.Section = .firewall, host: Int = 0) async throws -> (Fixture, ManageStore) {
        let (fixture, stores) = try await Fixture.stores(.management)
        let id = Fixture.Showcase.hosts[host]
        stores.sessions.connect(connection: id)
        let store = stores.manage
        store.watch(id)
        try await fixture.waitUntil(seconds: 8) { store.snapshot.status == .available }
        store.section = section
        await store.refresh()
        return (fixture, store)
    }

    @Test func loginDialogExpandsForResults() async throws {
        let (fixture, store) = try await management(.security)
        defer { fixture.model.shutdown() }
        #expect(store.ruleName("rokan-manual-alt", manual: L("ui-sec-manual")) == L("ui-sec-manual"))
        func size() -> NSSize {
            let dialog = SecurityDialog(sheet: .logins).environment(store).environment(fixture.model.settings).environment(WindowState())
            return NSHostingView(rootView: dialog).fittingSize
        }
        let loading = size()
        store.logins = Logins(days: [], attackers: [], recent: [], scanned: 0, truncated: false)
        let empty = size()
        #expect(loading.width == empty.width)
        store.logins?.days = [DayCount(day: "12-16", ok: 1, failed: 0)]
        #expect(size().height > empty.height)
    }

    @Test func resettingFirewalldTargetRestoresDefault() async throws {
        let (fixture, store) = try await management(host: 4)
        defer { fixture.model.shutdown() }
        store.requestFirewall(.policy(direction: .in, action: .deny))
        await store.wait(store.answerFirewall(try #require(store.firewallConfirmation), accept: true))
        #expect(store.firewall?.incoming == .drop)
        store.requestFirewall(.policy(direction: .in, action: .default))
        #expect(store.firewallConfirmation != nil)
        await store.wait(store.answerFirewall(try #require(store.firewallConfirmation), accept: true))
        #expect(store.firewall?.incoming == nil && store.issue == nil && store.firewallNotice == nil)
    }

    @Test func trustedProxyAndSiteBanOptions() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        store.sites?.realip = false
        #expect(store.originUnavailable == L("manage-origin-unsupported"))
        store.sites?.realip = true
        #expect(store.originUnavailable == nil)
        let draft = SiteDraft()
        draft.proxied = true
        #expect(draft.settings.origin == .cloudflare)
        draft.customProxy = true
        draft.ranges = "10.0.0.0/8\n192.0.2.10"
        #expect(draft.settings.origin == .custom(ranges: ["10.0.0.0/8", "192.0.2.10"]))
        draft.banning = true
        #expect(draft.settings.ban == nil)
        draft.limited = true
        #expect(draft.settings.ban == SiteBan(maxretry: 30, findtime: 60, bantime: 3600))
        draft.ban.maxretry = 0
        #expect(store.check(draft)[.ban] == L("manage-ban-positive"))
    }

    @Test func deletedSiteCanRetryBanCleanupWithoutRevision() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        let pending = SiteResult(banPending: true, applied: false, message: L("manage-ban-pending"),
                                 output: nil, revision: nil, closedPorts: [])
        store.previewSaved(pending, name: "removed")
        await store.wait(try #require(store.retryBan()))
        #expect(store.siteResult?.banPending == false && store.issue == nil)
        store.previewSaved(pending, name: "api.example.com")
        await store.wait(try #require(store.retryBan()))
        #expect(store.siteResult?.banPending == true && store.issue != nil)
    }

    @Test func sitePendingBanShowsAffectedSite() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        await store.previewPendingBan()
        #expect(store.selectedSite?.domains == ["shop.example.com"])
        #expect(store.siteDetail?.settings.limit?.rate == 20)
        #expect(store.siteDetail?.settings.ban?.maxretry == 30)
        #expect(store.siteDetail?.settings.origin == .cloudflare)
        #expect(store.siteResult?.message == L("manage-ban-rejected"))
    }

    @Test func firewallConfirmationDisplaysTheSshWarning() async throws {
        let (fixture, store) = try await management()
        defer { fixture.model.shutdown() }
        store.deleteRule(try #require(store.firewall?.entries[1]))
        let question = try #require(store.firewallConfirmation)
        #expect(question.danger && question.warning?.contains("22") == true)
        #expect(question.text.action == L("ui-fw-force-delete"))
        #expect(L("ui-sec-block-ping") != "ui-sec-block-ping")
        #expect(L("ui-sec-ban-duration") != "ui-sec-ban-duration")
    }

    @Test func renewalNoteFollowsHooksAndStandalone() async throws {
        let (fixture, store) = try await management(.certs, host: 4)
        defer { fixture.model.shutdown() }
        var cert = try #require(store.certs?.certs.first { $0.certbot?.name == "shop.example.com" })
        #expect(certRenewalNote(cert: cert) == L("ui-cert-hooks-note"))
        store.select(cert)
        if let work = store.renew(.test) { await store.wait(work) }
        #expect(store.forceCert == nil && store.renewal != nil)
        cert.certbot?.hooks = false
        #expect(certRenewalNote(cert: cert) == L("ui-cert-standalone-note"))
        cert.hooksNote = false
        #expect(certRenewalNote(cert: cert) == nil)
    }

    @Test func renewalOutputReachesTheSelectedCertificate() async throws {
        let (fixture, store) = try await management(.certs)
        defer { fixture.model.shutdown() }
        #expect(store.count(for: .certs) == "2" && store.alertCount(for: .certs))
        #expect(store.count(for: .firewall) == nil)
        #expect(!store.canRenew && store.selectedCert?.certbot == nil)
        store.select(try #require(store.certs?.certs.first { $0.certbot?.name == "example.com" }))
        await store.wait(try #require(store.renew(.force)))
        try await fixture.waitUntil(seconds: 8) { store.renewal?.outcome == .renewed && !store.following }
        #expect(store.renewalOutput.text.contains("Congratulations"))
        #expect(store.selectedCert?.days == 90 && store.canRenew)
        store.section = .firewall
        store.section = .certs
        #expect(store.renewalOutput.text.contains("Congratulations"))
    }

    @Test func siteSidebarAndInspectorActions() async throws {
        let scene = try await ShellScene.make(page: .manage, scenario: .management)
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        let store = scene.stores.manage
        let host = Fixture.Showcase.hosts[0]
        scene.stores.sessions.connect(connection: host)
        store.watch(host)
        store.section = .sites
        func visible(_ id: String) -> Bool {
            scene.hosting.layoutSubtreeIfNeeded()
            return AX.find(id, in: scene.frame) != nil
        }
        try await scene.fixture.waitUntil(seconds: 12) { visible("site-config") }
        #expect(visible("manage-sites"))
        #expect(store.count(for: .sites) == "4")
        let list = try #require(store.sites?.sites)
        #expect(list.map(siteDomain) == [L("ui-site-default"), "api.example.com", "docs.example.com", "old.example.net"])
        #expect(list.map(\.typeText) == ["manage-site-manual", "manage-site-proxy", "manage-site-static", "manage-site-redirect-type"].map { L($0) })
        #expect(list[1].ports == "80, 443" && list[1].days == 9)
        #expect(list[3].conditionText == L("manage-site-disabled"))
        #expect(!visible("site-edit"))
        #expect(visible("site-logs"))
        #expect(AX.find("site-logs", in: scene.frame).map(AX.enabled) == false)
        #expect(AX.texts(in: scene.frame).contains { $0.contains(L("ui-site-root")) })
        await store.selectSite(list[1])
        try #require(await eventually { visible("site-edit") && visible("site-disable") })
        #expect(!visible("site-config"))
        #expect(AX.find("site-logs", in: scene.frame).map(AX.enabled) == true)
        #expect(visible("site-certificate"))
        #expect(AX.find("site-certificate", in: scene.frame).map(AX.name)?.contains(L("ui-cert-file")) == true)
        var http = try #require(store.siteDetail)
        http.settings.users = [SiteUser(name: "access", password: nil)]
        let job = CertOrder()
        job.state = .failed(reason: .caUnreachable)
        store.previewHTTP(http, order: job)
        let selected = try #require(store.selectedSite)
        #expect(selected.listen == ["80"] && selected.ports == "80")
        #expect(selected.tls == nil && selected.days == nil && selected.certStatus == nil)
        #expect(store.sites?.sites.contains(selected) == true)
        #expect(store.siteDetail?.settings.https == nil && selected.domains == job.names)
        #expect(await eventually {
            scene.hosting.layoutSubtreeIfNeeded()
            return AX.texts(in: scene.frame).contains { $0.contains(L("ui-issue-plain")) }
        })
        await store.selectSite(list[3])
        #expect(await eventually { visible("site-enable") })
        store.sites?.notices = [SiteNotice(kind: .selinux, text: "blocked", detail: nil),
                                SiteNotice(kind: .readIncomplete, text: "incomplete", detail: list[0].file)]
        #expect(await eventually { visible("site-selinux") })
        #expect(await eventually { visible("site-repair") })
        let repair = try #require(store.sites?.notices.last?.detail)
        await store.openConfig(repair)
        #expect(store.configEditor?.file.path == repair)
    }

    @Test func acceptedIncludeOpensTheSiteForm() async throws {
        let (fixture, store) = try await management(.sites, host: 6)
        defer { fixture.model.shutdown() }
        store.newSite()
        let prompt = try #require(store.packagePrompt)
        #expect(prompt.line != nil && store.siteDraft == nil)
        await store.wait(store.answerPackage(prompt, accept: true))
        #expect(store.sites?.include == .present && store.siteDraft != nil)
        #expect(store.includeBackup?.hasPrefix("/etc/nginx/rokan/backup/nginx.conf.") == true)
    }

    @Test func sitesAvailabilityAndInstallation() async throws {
        let (absent, store) = try await management(.sites, host: 4)
        defer { absent.model.shutdown() }
        #expect(store.sites?.state == .absent(installable: true))
        #expect(store.sites?.installer == .dnf && !store.canEditFiles)
        await store.wait(store.requestPackage(.nginx, action: .install))
        try await absent.waitUntil(seconds: 8) { store.sites?.running == true }
        #expect(store.canEditSites)
        let (other, locked) = try await management(.sites, host: 5)
        defer { other.model.shutdown() }
        guard case .unmanaged(let reason) = locked.sites?.state else { Issue.record("Expected an unmanaged host"); return }
        #expect(reason.contains("/usr/local/nginx"))
        #expect(!locked.canEditFiles && !locked.canEditSites)
    }

    @Test func siteDraftValidationRejectionAndFirewall() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        for key in ["ui-site-remove-proxy", "ui-site-remove-rule", "ui-site-remove-user"] {
            #expect(L(key, ["row": "1"]) != L(key, ["row": "2"]))
        }
        let draft = SiteDraft()
        store.siteDraft = draft
        draft.name = "new.test"
        draft.http = "8098"
        draft.proxies[0].target = "http://localhost:3000"
        #expect(store.check(draft) == [.domains: L("manage-site-domains")])
        draft.proxies.append(SiteProxy(path: "/", target: "", websocket: false))
        let errors = store.check(draft)
        #expect(errors[.domains] != nil && errors[.proxyPath(row: 1)] != nil && errors[.proxyTarget(row: 1)] != nil)
        #expect(errors[.proxyTarget(row: 0)] == nil)
        draft.proxies.removeLast()
        draft.domains = "new.test"
        draft.proxies[0].path = "/api/"
        #expect(draft.proxyExample.contains("http://localhost:3000/api/users"))
        draft.proxies[0].target += "/v2/"
        #expect(draft.proxyExample.contains("http://localhost:3000/v2/users"))
        #expect(store.check(draft).isEmpty)
        store.siteFailure = .Diagnostic(message: L("manage-site-rejected"), detail: "nginx: test:7", kind: .rejected)
        await store.saveSite(draft)?.value
        #expect(store.siteDraft === draft && draft.domains == "new.test")
        #expect(draft.output == "nginx: test:7")
        await store.saveSite(draft)?.value
        #expect(store.siteDraft == nil)
        try await fixture.waitUntil { store.sites?.sites.count == 5 }
        #expect(store.siteResult?.closedPorts == [8098])
        await store.allowSitePorts()
        guard case .add(let rule, _) = store.firewallConfirmation?.change else { Issue.record("Missing firewall confirmation"); return }
        #expect(rule.protocol == .tcp && rule.action == .allow && rulePorts(rule: rule) == "8098")
    }

    @Test func siteActionsAndOwnedDirectory() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        let row = try #require(store.sites?.sites.first { $0.kind == .static })
        await store.selectSite(row)
        let detail = try #require(store.siteDetail)
        #expect(detail.removableRoot == "/var/www/docs.example.com")
        var custom = detail
        custom.settings.root = "/srv/docs"
        #expect(custom.removableRoot == nil)
        #expect(L("ui-site-disable-detail").contains(currentLanguage() == "en" ? "default site" : "默认站点"))
        await store.wait(store.changeSite(detail, .disable))
        try await fixture.waitUntil { store.selectedSite?.condition == .disabled && store.siteDetail != nil }
        let disabled = try #require(store.siteDetail)
        await store.wait(store.changeSite(disabled, .enable))
        try await fixture.waitUntil { store.selectedSite?.condition == .enabled && store.siteDetail?.history.count == 3 }
    }

    @Test func configurationConflictPreservesLocalFile() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        let file = try #require(store.sites?.sites.first?.file)
        await store.openConfig(file)
        let editor = try #require(store.configEditor)
        let updated = editor.file.content + "\n"
        await fixture.app.manage().saveConfig(path: file, digest: editor.file.digest, change: .save(content: updated)).wait()
        let digest = editor.file.digest
        editor.file.content = "# local"
        await store.saveConfig(editor)?.value
        #expect(editor.file.content == "# local" && editor.file.digest == digest)
        #expect(editor.message == L("ui-site-conflict"))
        await store.openConfig(file)
        #expect(store.configEditor?.file.content == updated)
        let fresh = try #require(store.configEditor)
        fresh.line = 3
        fresh.file.content += "\n"
        #expect(fresh.line == nil)
        await store.saveConfig(fresh)?.value
        #expect(store.configEditor == nil && store.section == .sites)
        await store.openConfig(file)
        #expect(store.configEditor?.file.backups.count == 2)
    }

    @Test func formConflictPreservesLocalDraft() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        await store.selectSite(try #require(store.sites?.sites.first { $0.kind == .static }))
        let detail = try #require(store.siteDetail)
        let draft = SiteDraft(detail)
        store.siteDraft = draft
        draft.domains = "local.test"
        store.siteFailure = .Conflict(message: "conflict")
        await store.saveSite(draft)?.value
        #expect(store.siteDraft === draft && store.siteDraft?.domains == "local.test")
        #expect(store.siteDraft?.message == L("ui-site-conflict"))
        let other = try #require(store.sites?.sites.first { $0.name != draft.original?.settings.name })
        await store.selectSite(other)
        await store.rereadSite(draft)
        #expect(store.siteDetail?.settings.name == draft.original?.settings.name)
        #expect(store.siteDraft?.domains == detail.settings.domains.joined(separator: "\n"))
    }

    @Test func selectsReturnedUploadAmongConcurrentUploads() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        let stale = try #require(store.certs)
        let known = stale.certs.compactMap(\.binding)
        let model = fixture.app.manage()
        await model.submitUpload(ticket: model.beginUpload(replacing: nil), chain: "first", key: "fixture", confirm: false).wait()
        let draft = SiteDraft()
        store.siteDraft = draft
        let upload = CertificateDraft()
        store.upload = upload
        upload.chain = "second"
        upload.key.value = "fixture"
        await store.submit(upload)?.value
        let added = try #require(store.certs?.certs.compactMap(\.binding).filter { !known.contains($0) })
        #expect(added.count == 2)
        #expect(store.selectedCert?.binding == added.last && draft.binding == added.last)
    }

    @Test func unreadableUploadTimeIsExplicit() async throws {
        let (fixture, store) = try await management(.certs)
        let host = TestStatusHost()
        defer { host.close(); fixture.model.shutdown() }
        let cert = try #require(store.certs?.certs.first { $0.origin == .uploaded })
        host.window.setContentSize(NSSize(width: 580, height: 1200))
        let inspector = VStack { CertInspector(cert: cert) }
            .environment(store).environment(fixture.model.settings).environment(fixture.model.ai).environment(WindowState())
        host.present(NSHostingView(rootView: inspector))
        let seen = await eventually { host.texts.contains { $0.contains(L("ui-cert-unreadable")) } }
        #expect(seen, "\(host.texts)")
    }

    @Test func certificateSubmissionClearsKeyAndRequiresConfirmation() async throws {
        let (fixture, store) = try await management(.certs)
        defer { fixture.model.shutdown() }
        let old = try #require(store.certs?.certs.first { $0.origin == .uploaded })
        let id = try #require(old.rokanID)
        #expect(await store.uploadedAt(id) == nil)
        let upload = CertificateDraft(replacing: old)
        store.upload = upload
        upload.chain = "fixture"
        upload.key.value = "fixture"
        store.siteFailure = .Diagnostic(message: L("manage-site-rejected"), detail: "nginx: invalid configuration", kind: .rejected)
        await store.submit(upload)?.value
        #expect(upload.message == L("ui-cert-replace-failed") && upload.output == "nginx: invalid configuration")
        upload.key.value = "invalid"
        store.siteFailure = .Certificate(message: L("manage-cert-mismatch"), fault: .key, uncovered: [])
        await store.submit(upload)?.value
        #expect(upload.key.value.isEmpty && upload.message == L("manage-cert-mismatch"))
        upload.key.value = "fixture"
        store.siteFailure = .Certificate(message: "uncovered", fault: .other, uncovered: ["api.example.com"])
        await store.submit(upload)?.value
        upload.clear()
        await store.submit(upload, confirm: true)?.value
        #expect(store.upload === upload && !store.uploadConfirmed)
        upload.key.value = "fixture"
        store.siteFailure = .Certificate(message: "uncovered", fault: .other, uncovered: ["api.example.com"])
        await store.submit(upload)?.value
        #expect(upload.key.value.isEmpty && upload.uncovered == ["api.example.com"])
        #expect(store.upload === upload)
        await store.submit(upload, confirm: true)?.value
        #expect(store.upload == nil && store.uploadConfirmed)
        #expect(store.selectedCert?.binding == old.binding && store.selectedCert?.fingerprint != old.fingerprint)
    }

    @Test func siteFormFitsTheWindowAndShowsCollapsedOptionsAndPasswordWarning() async throws {
        let (fixture, stores) = try await Fixture.stores(.management)
        let settings = fixture.model.settings
        let draft = SiteDraft()
        draft.name = "example.com"
        draft.domains = "example.com"
        draft.https = true
        draft.proxies[0].target = "http://127.0.0.1:3000"
        func bound(_ window: CGFloat) -> CGFloat { window - 2 * settings.theme.spacing(4) }
        func form(_ window: CGFloat) -> some View {
            SiteForm(draft: draft, maxHeight: bound(window)).environment(stores.manage).environment(stores.hosts).environment(settings)
        }
        let hosting = NSHostingView(rootView: form(900))
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: hosting.fittingSize), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        AX.enable(true)
        defer { AX.enable(false); fixture.close(window) }
        for height in [CGFloat(900), 1200] {
            hosting.rootView = form(height)
            let shown = ["site-https-port", "site-cert-picker"] + (height > 900 ? ["proxy-target-0"] : [])
            try await fixture.waitUntil(laying: hosting) {
                guard let fields = AX.frame("site-form-fields", in: window) else { return false }
                return shown.allSatisfy { AX.frame($0, in: window).map(fields.contains) == true } && hosting.fittingSize.height <= bound(height)
            }
        }
        let save = try #require(AX.frame("site-save", in: window))
        for key in ["ui-site-rules", "ui-site-access", "ui-site-custom"] {
            let row = try #require(AX.all(in: window).first { AX.name($0).contains(L(key)) || AX.value($0).contains(L(key)) })
            #expect(AX.frame(row).minY > save.maxY)
        }
        #expect(AX.find("site-cert-picker", in: window) != nil)
        #expect(AX.all(in: window).contains { AX.value($0) == L("ui-cert-file") })
        draft.issueCertificate = true
        draft.users = [SiteUser(name: "access", password: nil)]
        try await fixture.waitUntil(laying: hosting) { AX.find("site-password-warning", in: window) != nil }
        let password = try #require(stores.manage.check(draft)[.password(row: 0)])
        try await fixture.waitUntil(laying: hosting) { AX.all(in: window).contains { AX.value($0) == password || AX.name($0) == password } }
        draft.users = []
        draft.kind = .static
        draft.https = false
        try await fixture.waitUntil(laying: hosting) { AX.find("site-index", in: window) != nil }
        #expect(AX.find("site-index", in: window).map(AX.value) == "index.html index.htm")
        draft.message = L("manage-site-rejected")
        draft.output = String(repeating: "nginx: [emerg] unknown directive\n", count: 40)
        for (scale, height) in [(UInt32(100), CGFloat(600)), (150, 900)] {
            try await settings.setUiScale(scale)
            hosting.rootView = form(height)
            let reserve = CGFloat(settings.theme.metrics.h32 * 4) - 0.5
            try await fixture.waitUntil(laying: hosting) {
                AX.frame("site-form-fields", in: window).map { $0.height >= reserve } == true && hosting.fittingSize.height <= bound(height)
            }
        }
    }

    @Test func siteLogKeepsRequestedPathAndManualTargetLabels() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        let list = try #require(store.sites?.sites)
        var manual = list[0]
        #expect(siteTargetLabel(site: manual) == L("ui-site-root"))
        manual.target = "http://127.0.0.1:8025"
        #expect(siteTargetLabel(site: manual) == L("ui-site-forward-target"))
        #expect(siteTargetLabel(site: list[2]) == L("ui-site-root"))
        #expect(siteTargetLabel(site: list[3]) == L("ui-site-target"))
        #expect(store.sitePane.log == nil)
        await store.selectSite(list[1])
        let log = try #require(store.sitePane.log)
        #expect(log == "nginx/rokan-api.example.com.access.log")
        store.showSiteLog()
        await store.refresh()
        #expect(store.section == .logs && store.filesMode && store.path == log)
        #expect(store.fileText.isEmpty)
    }

    @Test func siteLinksAndCertificateCoverage() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        var cert = try #require(store.certs?.certs.first)
        cert.names = ["*.example.com", "example.net"]
        let draft = SiteDraft()
        draft.domains = "a.example.com\nexample.com\na.b.example.com\nEXAMPLE.NET."
        #expect(draft.uncovered(by: cert) == ["example.com", "a.b.example.com"])
        cert.names = ["example.com", "other.test"]
        cert.dnsNames = ["other.test"]
        draft.domains = "example.com"
        #expect(draft.uncovered(by: cert) == ["example.com"])
        store.showNginx()
        #expect(store.section == .services && store.selected?.unit == "nginx.service")
        store.showServiceLogs(try #require(store.selected))
        #expect(store.section == .logs && !store.filesMode && store.interval == .hour && store.filter.unit == "nginx.service")
    }

    @Test func certificatesOpenTheirSitesAndSitesIssueCertificates() async throws {
        let (fixture, stores) = try await Fixture.stores(.management)
        defer { fixture.model.shutdown() }
        let store = stores.manage
        let host = Fixture.Showcase.hosts[0]
        stores.sessions.connect(connection: host)
        store.watch(host)
        try await fixture.waitUntil(seconds: 8) { store.snapshot.status == .available }
        #expect(store.sites == nil)
        store.showSite(.named(name: "api.example.com"))
        await store.refresh()
        try await fixture.waitUntil { store.siteDetail?.settings.name == "api.example.com" }
        #expect(store.section == .sites && store.selectedSite?.name == "api.example.com")
        store.showSiteCert()
        await store.refresh()
        let cert = try #require(store.selectedCert)
        #expect(store.section == .certs && cert.usedBy.contains("api.example.com"))
        store.showSite(try #require(store.certSites(cert).compactMap(\.target).first))
        await store.refresh()
        try await fixture.waitUntil { store.siteDetail?.settings.name == "api.example.com" }
        store.openSiteOrder()
        #expect(store.showOrder && store.order?.state == nil)
        #expect(store.order?.names == store.siteDetail?.settings.domains)
        store.order?.domains = "typed.example.com"
        store.setOrderVisible(try #require(store.order), false)
        store.setOrderVisible(try #require(store.order), true)
        #expect(store.order?.domains == "typed.example.com")
    }

    @Test func unfinishedWorkKeepsItsControlsLockedAcrossPages() async throws {
        let (fixture, store) = try await management(.services)
        defer { fixture.model.shutdown() }
        #expect(fixture.app.mockHold(call: MockCall.manage))
        let rows = store.services
        let nginx = try #require(rows.first { $0.unit == "nginx.service" })
        let other = try #require(rows.first { $0.unit != nginx.unit })
        let work = store.request(nginx, .reload)
        store.section = .cron
        store.section = .services
        #expect(store.refused(nginx, .reload) && !store.refused(other, .reload) && !store.refused(.site))
        #expect(fixture.app.mockRelease(call: MockCall.manage))
        await store.wait(work)
        #expect(!store.refused(nginx, .reload))
    }

    @Test func leavingTheHostForgetsItsOrders() async throws {
        let (fixture, store) = try await management(.certs)
        defer { fixture.model.shutdown() }
        store.requestCertificate()
        #expect(store.showOrder && store.order != nil)
        store.unwatch()
        #expect(!store.showOrder && store.order == nil && store.undeployed.isEmpty && store.pendingSites.isEmpty)
    }

    @Test func privateKeysNeverReachTheChainField() async throws {
        let (fixture, store) = try await management(.certs)
        let host = TestStatusHost()
        defer { host.close(); fixture.model.shutdown() }
        let draft = CertificateDraft()
        store.upload = draft
        host.window.setContentSize(NSSize(width: 580, height: 700))
        host.present(NSHostingView(rootView: CertUpload(draft: draft)
            .environment(store).environment(fixture.model.settings).environment(fixture.model.ai).environment(WindowState())))
        func editors(_ view: NSView) -> [NSTextView] { view.subviews.flatMap { ($0 as? NSTextView).map { [$0] } ?? editors($0) } }
        let content = try #require(host.window.contentView)
        try await fixture.waitUntil { editors(content).count == 2 }
        let chain = try #require(editors(content).first)
        chain.insertText("cert", replacementRange: NSRange(location: 0, length: 0))
        try await fixture.waitUntil { draft.chain == "cert" }
        let pem = "-----BEGIN CERTIFICATE-----\n-----BEGIN PRIVATE KEY-----\nmock"
        chain.insertText(pem, replacementRange: NSRange(location: 4, length: 0))
        try await fixture.waitUntil { draft.message == L("manage-cert-chain") && chain.string.isEmpty }
        #expect(draft.chain.isEmpty)
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: url) }
        try Data(pem.utf8).write(to: url)
        draft.read(url.path, privateKey: false)
        #expect(draft.chain.isEmpty && draft.message == L("manage-cert-chain"))
    }

    @Test func uploadedFileLimitAndUninstallNotice() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        let confirmation = await fixture.app.monitor().uninstallConfirmation(connection: store.snapshot.connection)
        let retained = L("agent-uninstall-sites", ["sites": "3", "certs": "1"])
        #expect(confirmation?.message.contains(retained) == true)
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: url) }
        try Data(repeating: 65, count: 65537).write(to: url)
        let upload = CertificateDraft()
        upload.read(url.path, privateKey: false)
        #expect(upload.chain.isEmpty && upload.message == L("manage-cert-too-large"))
    }
}

extension ManageStoreTests {
    @Test func issueFormAndManualDNS() async throws {
        let (fixture, store) = try await management(.certs)
        defer { fixture.model.shutdown() }
        store.requestCertificate()
        let order = try #require(store.order)
        order.domains = "invalid name"
        #expect(order.problem != nil)
        order.domains = "example.test\n*.example.test"
        #expect(order.wildcard && order.request.dns == .manual)
        order.email = "invalid"
        #expect(order.problem != nil)
        order.email = "ops@example.test"
        order.staging = true
        #expect(order.problem == nil)
        if let work = store.startOrder(order) { await store.wait(work) }
        try await fixture.waitUntil { order.records.count == 2 }
        #expect(order.records[0].name == order.records[1].name)
        store.receiveOrder(try #require(order.state), pending: true)
        #expect(order.pending)
        await store.wait(store.continueOrder(order, force: true))
        try await fixture.waitUntil {
            if case .done(_, true, _) = order.state { return true }
            return false
        }
        #expect(order.records.count == 2)
        if let work = store.startOrder(order, production: true) { await store.wait(work) }
        try await fixture.waitUntil { order.records.count == 2 && !order.staging }
        await store.wait(store.continueOrder(order))
        try await fixture.waitUntil { order.finished && store.certs?.certs.contains { $0.dns == .manual } == true }
        var cert = try #require(store.certs?.certs.first { $0.dns == .manual })
        store.select(cert)
        if let work = store.requestRenewal(cert) { await store.wait(work) }
        guard case .renew(let selected) = store.orderConfirmation else {
            Issue.record("Expected early renewal confirmation")
            return
        }
        #expect(selected == cert && store.order === order)
        store.orderConfirmation = nil
        cert.notBefore = 100
        cert.notAfter = 190
        #expect(cert.confirmRenewal(at: 160))
        #expect(!cert.confirmRenewal(at: 161))
        store.receiveOrder(.issued(cert: try #require(cert.rokanID), deploy: .config))
        #expect(order.undeployed == cert.rokanID)
        store.closeOrder()
        if let work = store.retryDeployment(order) { await store.wait(work) }
        try await fixture.waitUntil { order.state == .done(cert: cert.rokanID ?? "", staging: false, bound: nil) }
    }

    @Test(arguments: ["new.example.test", "keep.example.test"])
    func issuingAfterHTTPRespectsClosingTheOrder(name: String) async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        let draft = SiteDraft()
        draft.name = name
        draft.domains = draft.name
        draft.proxies[0].target = "http://127.0.0.1:3000"
        draft.https = true
        draft.issueCertificate = true
        if name == "keep.example.test" {
            store.siteDraft = draft
            await store.saveSite(draft)?.value
            let job = try #require(store.order)
            store.closeOrder()
            try await fixture.waitUntil { job.finished && store.certs?.certs.contains { $0.names == [draft.name] } == true }
            #expect(store.siteDetail?.settings.https == nil)
            store.watch(Fixture.Showcase.hosts[1])
            #expect(store.pendingSites[draft.name] == nil)
            store.watch(Fixture.Showcase.hosts[0])
            try await fixture.waitUntil(seconds: 8) { store.snapshot.status == .available }
            #expect(store.pendingSites[draft.name] === job)
            await store.refresh()
            let row = try #require(store.sites?.sites.first { $0.name == draft.name })
            await store.selectSite(row)
            store.openSiteOrder()
            guard case .done(let id, false, nil) = job.state else { Issue.record("Expected a saved, unbound certificate"); return }
            #expect(store.siteDraft?.binding == .rokan(id: id))
            #expect(store.siteDraft?.https == true)
            return
        }
        draft.port = "8443"
        draft.hsts = true
        store.siteDraft = draft
        draft.http = "8080"
        #expect(store.check(draft)[.http] != nil)
        draft.http = "80"
        #expect(store.check(draft).isEmpty)
        #expect(draft.settings.https == nil)
        draft.users = [SiteUser(name: "access", password: UUID().uuidString)]
        store.siteFailure = .Diagnostic(message: L("manage-site-rejected"), detail: "nginx: test:7", kind: .rejected)
        let rejected = try #require(store.saveSite(draft))
        #expect(store.siteDraft == nil)
        await rejected.value
        #expect(store.siteDraft === draft && store.order == nil)
        #expect(draft.users == [SiteUser(name: "access", password: nil)] && draft.domains == name)
        draft.users = []
        await store.saveSite(draft)?.value
        let order = try #require(store.order)
        store.setOrderVisible(order, false)
        store.receiveOrder(.running(step: .account))
        #expect(!store.showOrder)
        try await fixture.waitUntil { order.finished && store.siteDetail?.settings.https?.port == 8443 }
        #expect(store.siteDetail?.settings.https?.hsts == true)
        #expect(!store.showOrder)
        store.setOrderVisible(order, true)
        #expect(store.showOrder)
        #expect(store.pendingSites[draft.name] == nil)
        store.receiveOrder(.done(cert: "saved", staging: false, bound: .conflict))
        #expect(order.conflict)
        #expect(store.pendingSites[draft.name]?.conflict == true)
    }

    @Test func resumeHTTPOnlySiteAfterClosingAndFailure() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        let draft = SiteDraft()
        draft.name = "resume.example.test"
        draft.domains = draft.name
        draft.proxies[0].target = "http://127.0.0.1:3000"
        store.siteDraft = draft
        await store.saveSite(draft)?.value
        try await fixture.waitUntil { !store.following }
        let detail = try #require(store.siteDetail)
        let site = IssueSite(name: draft.name, revision: detail.revision, port: 443, redirect: true, hsts: false, http2: true)
        let request = orderRequest(domains: draft.name, email: "", staging: false, dns: false, provider: .manual, renew: nil, site: site)
        store.receiveOrder(.running(step: .probe), request: request)
        let order = try #require(store.order)
        store.closeOrder()
        #expect(store.pendingSites[draft.name] === order)
        store.openSiteOrder()
        #expect(store.showOrder && store.order === order)
        store.receiveOrder(.failed(reason: .probe(domain: draft.name, status: 404, body: "")))
        store.closeOrder()
        #expect(!store.showOrder)
        #expect(order.finished)
        store.openSiteOrder()
        #expect(store.showOrder)
        try await fixture.waitUntil { store.siteDetail?.settings.https?.redirect == true }
        #expect(store.pendingSites[draft.name] == nil)
    }

    @Test func closingManualDNSAbortsOnlyTheOwnedRequest() async throws {
        let (fixture, store) = try await management(.certs)
        defer { fixture.model.shutdown() }
        store.requestCertificate()
        let job = try #require(store.order)
        job.domains = "*.example.test"
        if let work = store.startOrder(job) { await store.wait(work) }
        try await fixture.waitUntil { !job.records.isEmpty }
        store.closeOrder()
        try await fixture.waitUntil { job.state == .failed(reason: .aborted) }
        #expect(!store.showOrder)
    }

    @Test func cloudRenewalReusesTheSelectedAccountOnlyAfterConfirmation() async throws {
        let (fixture, store) = try await management(.certs)
        defer { fixture.model.shutdown() }
        let secrets = try await fixture.app.ai().platformSecrets()
        let account = try #require(secrets.first { $0.platform == .cloudflare })
        store.requestCertificate()
        let job = try #require(store.order)
        job.domains = "*.Example.test."
        job.provider = .cloudflare(secret: account.id, variable: "CLOUDFLARE_API_TOKEN")
        if let work = store.startOrder(job) { await store.wait(work) }
        try await fixture.waitUntil { store.certs?.certs.contains { $0.dns == job.provider } == true }
        let cert = try #require(store.certs?.certs.first { $0.dns == job.provider })
        store.closeOrder()
        store.select(cert)
        if let work = store.requestRenewal(cert) { await store.wait(work) }
        #expect(store.order == nil && store.orderConfirmation != nil)
        if let work = store.requestRenewal(cert, confirmed: true) { await store.wait(work) }
        let renewal = try #require(store.order)
        #expect(renewal.request.domains == ["*.example.test"])
        #expect(renewal.request.dns == job.provider && renewal.renew == cert.rokanID)
        try await fixture.waitUntil { renewal.state == .done(cert: cert.rokanID ?? "", staging: false, bound: nil) }
    }
}

extension ManageStoreTests {
    @Test func statisticsSharesReadTheSameInBothApps() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        let api = try #require(store.sites?.sites.first { $0.kind == .proxy })
        await store.showStats(for: api, range: .today)
        await store.showStatsDetail(.statuses)
        var report = try #require(store.stats.report)
        report.totals.requests = 2000
        report.statuses = [StatsRow(key: .value(text: "500"), count: 29, bytes: 0)]
        let host = TestStatusHost()
        defer { host.close() }
        host.present(NSHostingView(rootView: StatsDetails(report: report, stats: store.stats).environment(fixture.model.settings)))
        #expect(host.texts.contains { $0.contains("1.5%") })
    }

    @Test func statisticsBindingsClearAfterLeavingTheHost() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        let api = try #require(store.sites?.sites.first { $0.kind == .proxy })
        await store.showStats(for: api, range: .today)
        await store.showStatsDetail(.errors)
        #expect(store.stats.report?.hourly == true && store.stats.errors?.isEmpty == false)
        store.unwatch()
        #expect(!store.stats.visible && store.stats.report == nil && store.stats.errors == nil)
    }

    @Test func statisticsDistinguishManualEmptyAndDisabledSites() async throws {
        let (fixture, store) = try await management(.sites)
        defer { fixture.model.shutdown() }
        let rows = try #require(store.sites?.sites)
        let manual = try #require(rows.first { $0.name == nil })
        let empty = try #require(rows.first { $0.kind == .redirect })
        let api = try #require(rows.first { $0.kind == .proxy })
        await store.showStats(for: manual, range: .today)
        #expect(store.stats.message == L("ui-stats-manual"))
        await store.showStats(for: empty, range: .today)
        #expect(store.stats.message == L("ui-stats-empty"))
        #expect(store.stats.disabled)
        store.hideStats()
        await store.selectSite(api)
        let detail = try #require(store.siteDetail)
        store.editSite(detail)
        let draft = try #require(store.siteDraft)
        #expect(SiteDraft().settings.stats)
        draft.stats = false
        #expect(!draft.settings.stats)
        await store.saveSite(draft)?.value
        #expect(store.siteDraft == nil && store.siteDetail?.settings.stats == false)
        await store.showStats(for: store.selectedSite, range: .today)
        #expect(store.stats.disabled && store.stats.message == L("ui-stats-disabled"))
        #expect((store.stats.report?.totals.requests ?? 0) > 0)
        let stats = SiteStatistics()
        stats.failure = ManageStore.Issue(ManageFailure.Diagnostic(message: "Unavailable", detail: "bind failed", kind: .other))
        #expect(stats.message == L("ui-stats-unavailable"))
        #expect(stats.failure?.detail == "bind failed")
    }


}
