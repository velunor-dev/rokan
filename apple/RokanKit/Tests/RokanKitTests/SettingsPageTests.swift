// Tests settings navigation, search and preferences offscreen. Without the shell, sheet requests stay in
// WindowState. Inspect backup controls without pressing them to avoid opening system panels.
import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct SettingsPageTests {
    @Test func restoreNoticesFollowFileUndoAndFreshPreview() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        let model = fixture.model
        let host = TestStatusHost()
        defer { host.close(); model.shutdown() }
        let flow = model.restore
        var snapshot = model.cloud.snapshot
        snapshot.auto = true
        func mount() {
            model.cloud.preview(snapshot)
            host.present(NSHostingView(rootView: RestoreSheet(flow: flow).environment(model).environment(model.settings)))
        }

        for (undo, expired) in [(false, false), (true, false), (false, true)] {
            snapshot.signedIn = "ops@example.invalid"
            snapshot.expired = expired
            var state = flow.snapshot
            state.step = .confirm(created: "Today", sameRoot: false, replacesData: true)
            state.undoAt = undo ? UInt64(Date.now.timeIntervalSince1970) : nil
            flow.preview(state)
            mount()
            #expect(host.texts.contains(L("ui-cloud-restart-account")) == !expired)
            #expect(host.element("restore-undo-words") != nil)
            host.dismiss()
            flow.close()
        }
        flow.previewCloud(current: false)
        snapshot.expired = false
        snapshot.auto = false
        mount()
        #expect(host.element("restore-sign-out") != nil)
        #expect(host.element("restore-undo-words") == nil)
        flow.close()
    }

    @Test func upgradeErrorChecksForUpdates() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        let updates = StubUpdates(.idle)
        let model = s.fixture.model
        let flow = model.restore
        let store = model.cloud
        func check(_ sheet: some View) async throws {
            s.host.present(NSHostingView(rootView: sheet.environment(model.settings).environment(model).environment(s.window).environment(\.updates, updates)))
            try await s.fixture.waitUntil { s.host.element("cloud-check-update") != nil }
            try s.host.press("cloud-check-update")
            s.host.dismiss()
        }
        var snapshot = store.snapshot
        snapshot.problem = L("error-cloud-upgrade")
        snapshot.problemAction = .checkUpdate
        snapshot.signedIn = "ops@example.com"
        snapshot.sheet = .restore
        store.preview(snapshot)
        try await check(CloudRestoreSheet(store: store, flow: flow))
        snapshot.sheet = .addDevice
        store.preview(snapshot)
        try await check(AddDeviceSheet(store: store))
        store.close()
        let row = CloudBackup(id: "one", created: 1, device: "Other", size: 1, needsOldWords: false)
        var state = flow.snapshot
        state.cloudBackup = row
        state.problem = snapshot.problem
        state.problemAction = snapshot.problemAction
        state.step = .failed
        flow.preview(state)
        try await check(RestoreSheet(flow: flow))
        state.step = .words
        flow.preview(state)
        try await check(CloudRestoreSheet(store: store, flow: flow))
        flow.close()
        #expect(updates.calls == Array(repeating: "check", count: 4))
    }

    @Test func backupFailureUsesCompactReasonAnd24HourRetry() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        let cloud = s.fixture.model.cloud
        let retry = try #require(Calendar.current.date(bySettingHour: 15, minute: 2, second: 0, of: .now))
        let stamp = UInt64(retry.timeIntervalSince1970)
        var snapshot = cloud.snapshot
        snapshot.signedIn = "test@example.invalid"
        snapshot.uploadFailure = CloudUploadFailure(at: stamp - 3600, tooLarge: false, retryNumber: 2, retryAt: stamp)
        s.window.settingsCategory = .account
        for (original, reason) in [
            ("网络连接超时。", "网络连接超时"),
            ("Timed out. Retry later.", "Timed out. Retry later"),
            ("Offline", "Offline"),
            ("Offline (timeout)", "Offline (timeout)")
        ] {
            snapshot.lastError = original
            cloud.preview(snapshot)
            s.mount()
            #expect(s.host.texts.contains(L("ui-cloud-failure", ["reason": reason])))
            #expect(cloud.snapshot.lastError == original)
        }
        #expect(s.host.texts.contains(L("ui-cloud-retry-at", ["time": "15:02", "n": "2"])))
    }

    @Test func retentionAppliesAcrossGroups() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        let cloud = s.fixture.model.cloud
        var snapshot = cloud.snapshot
        snapshot.signedIn = "test@example.invalid"
        snapshot.otherVaults = (1...4).map { CloudBackup(id: String($0), created: 1, device: "Other", size: 10, needsOldWords: false) }
        cloud.preview(snapshot)
        s.window.settingsCategory = .account
        s.mount()
        #expect(s.host.element("cloud-retention") != nil)
        #expect(!L("ui-cloud-other").contains("·"))
    }

    @Test func expiredAccountMarksSidebar() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        let cloud = s.fixture.model.cloud
        var snapshot = cloud.snapshot
        snapshot.signedIn = "test@example.invalid"
        snapshot.expired = true
        cloud.preview(snapshot)
        s.mount()
        let row = try #require(s.host.element("settings-account"))
        #expect(AX.value(row) == L("ui-cloud-attention"))
        try s.host.press("settings-account")
        try await s.fixture.waitUntil { s.host.element("cloud-relogin") != nil }
        #expect(s.host.element("cloud-account-action") != nil)
        #expect(!s.host.texts.contains(L("ui-cloud-intro")))
        for id in ["cloud-backup-now", "cloud-add-device"] { #expect(s.host.element(id) == nil, "\(id)") }
        snapshot.expired = false
        cloud.preview(snapshot)
        s.mount()
        for id in ["cloud-account-action", "cloud-backup-now", "cloud-add-device"] { #expect(s.host.element(id) != nil, "\(id)") }
        #expect(s.host.element("cloud-relogin") == nil)
    }

    @Test func theCategoryBelongsToTheWindow() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        #expect(SettingsPage.Category.allCases.suffix(3) == [.backup, .account, .about])
        s.mount()
        try s.host.press("settings-account")
        try await s.fixture.waitUntil { s.host.element("cloud-account-action") != nil }
        #expect(SettingsSearch.matches(L("ui-cloud-method"), shortcuts: [], account: false, updates: false).contains { $0.category == .account })
        try s.host.press("settings-backup")
        #expect(s.window.settingsCategory == .backup)
        s.mount()
        #expect(s.host.element("settings-backup").map(AX.selected) == true)
        #expect(s.host.element("security-backup-export") != nil && s.host.element("security-backup-restore") != nil)
        try s.host.press("settings-security")
        #expect(s.host.element("security-backup-export") == nil)
        s.window.settingsCategory = .backup
        try await s.fixture.waitUntil { s.host.element("settings-import") != nil }
        try s.host.press("settings-import")
        #expect(s.window.sheet == .importer)
    }

    @Test func certNoticeSettingRow() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        s.window.settingsCategory = .monitor
        s.mount()
        let settings = s.fixture.model.settings
        #expect(settings.snapshot.certNotice)
        try s.host.press("settings-cert-notice")
        try await s.fixture.waitUntil { !settings.snapshot.certNotice }
        #expect(SettingsSearch.matches(L("ui-cert-notice-hint"), shortcuts: [], account: false, updates: false).contains {
            $0.category == .monitor && $0.anchor == "ui-cert-notice"
        })
    }

    @Test func localMonitoringIsIndependentOfTheGlobalSwitch() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        s.window.settingsCategory = .monitor
        s.mount()
        let settings = s.fixture.model.settings
        #expect(settings.monitorLocal)
        try s.host.press("settings-monitor-local")
        try await s.fixture.waitUntil { !settings.monitorLocal }
        #expect(s.stores.monitor.enabled)
    }

    @Test func automaticConnectionsAreSwitchedOff() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        s.window.settingsCategory = .general
        s.mount()
        let settings = s.fixture.model.settings
        #expect(settings.snapshot.autoConnect)
        try s.host.press("settings-auto-connect")
        try await s.fixture.waitUntil { !settings.snapshot.autoConnect }
    }

    @Test func lockNowNeedsAPassword() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        s.window.settingsCategory = .security
        s.mount()
        let button = try #require(s.host.element("security-lock-now"))
        #expect(!AX.enabled(button))
    }

    @Test func lockNowLocks() async throws {
        let s = try await Scene(.locked)
        defer { s.close() }
        await s.fixture.model.unlock(password: "test-password")
        try await s.fixture.waitUntil { !s.fixture.model.lock.locked }
        s.window.settingsCategory = .security
        s.mount()
        try await s.fixture.waitUntil { s.host.element("security-lock-now").map(AX.enabled) == true }
        try s.host.press("security-lock-now")
        try await s.fixture.waitUntil { s.fixture.model.lock.locked }
    }

    @Test func restoreDefaultLayoutForgetsEveryPage() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        let settings = s.fixture.model.settings
        for page in ["overview", "terminal"] {
            var layout = settled(stored: nil, panels: [])
            layout.leading.collapsed = true
            _ = await settings.editLayout(page: page, panels: [], edit: .replace(layout: layout))
        }
        s.window.maximized = ["terminal"]
        s.window.settingsCategory = .appearance
        s.mount()
        try s.host.press("settings-layout-reset")
        try await s.fixture.waitUntil { settings.layouts.isEmpty && s.window.maximized.isEmpty }
        #expect(settings.layout(page: "overview") == nil && settings.layout(page: "terminal") == nil)
    }

    @Test func searchFindsRowsByTitleAndHintAndOpensTheFirst() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        let search = { (query: String) in SettingsSearch.matches(query, shortcuts: [.lock], account: false, updates: false) }
        #expect(search("  ").isEmpty)
        let byHint = search(L("ui-settings-layout-hint"))
        #expect(search(L("ui-monitor-local-hint")).contains { $0.category == .monitor && $0.anchor == "ui-monitor-local" })
        #expect(byHint.contains(SettingsMatch(category: .appearance, title: L("ui-settings-layout-panels"), anchor: "ui-settings-layout-panels")))
        let byTitle = search(L("ui-ui-font").uppercased())
        #expect(byTitle.first == SettingsMatch(category: .appearance, title: L("ui-ui-font"), anchor: "ui-ui-font"))
        #expect(
            search(L("ui-settings-terminal")).first { $0.category == .terminal }
                == SettingsMatch(category: .terminal, title: L("ui-settings-terminal"), anchor: nil)
        )
        #expect(search(L(ShortcutAction.lock.labelID)).contains { $0.category == .shortcuts && $0.anchor == ShortcutAction.lock.labelID })
        #expect(search("no such setting at all").isEmpty)
        let first = try #require(search(L("ui-reduce-motion-hint")).first)
        #expect(SettingsSearch.open(first, window: s.window) == "ui-reduce-motion")
        #expect(s.window.settingsCategory == .appearance)
    }

    @Test func searchFindsTheKeysPageEntriesAndOpensTheirTab() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        let search = { (query: String) in SettingsSearch.matches(query, shortcuts: [], account: false, updates: false) }
        for id in ["ui-known-hosts", "ui-key-generate", "ui-key-import"] {
            #expect(search(L(id)).contains(SettingsMatch(category: .keys, title: L(id), anchor: id)), "\(id)")
        }
        let hosts = try #require(search(L("ui-known-hosts")).first { $0.category == .keys })
        _ = SettingsSearch.open(hosts, window: s.window)
        #expect(s.window.settingsCategory == .keys)
        #expect(s.window.keysTab == .knownHosts)
        let generate = try #require(search(L("ui-key-generate")).first { $0.category == .keys })
        _ = SettingsSearch.open(generate, window: s.window)
        #expect(s.window.keysTab == .keys)
    }

    @Test func interfaceFontChoicesAndTheme() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        let choices = AppearanceSection.fontChoices(saved: "Zed Sans", families: ["Helvetica", ".Hidden", "Avenir", "Helvetica"])
        #expect(choices.map(\.value) == ["", "Avenir", "Helvetica", "Zed Sans"])
        #expect(choices.first?.title == L("ui-ui-font-system"))
        #expect(AppearanceSection.fontChoices(saved: "", families: ["Avenir"]).map(\.value) == ["", "Avenir"])
        let settings = s.fixture.model.settings
        #expect(settings.theme.uiFamily == nil && settings.theme.font(.body).familyName == NSFont.systemFont(ofSize: 12).familyName)
        try await settings.setUiFont("Helvetica")
        #expect(settings.snapshot.uiFont == "Helvetica" && settings.theme.uiFamily == "Helvetica")
        #expect(settings.theme.font(.body).familyName == "Helvetica")
        #expect(settings.theme.font(.body).pointSize == CGFloat(settings.theme.metrics.body))
        #expect(Theme.uiFont(family: "No Such Family", size: 12, weight: .regular).familyName == NSFont.systemFont(ofSize: 12).familyName)
        try await settings.setUiFont("")
        #expect(settings.theme.uiFamily == nil)
    }

    @Test func autoCollapseOffKeepsEveryDock() async throws {
        let s = try await Scene(Fixture.populated)
        defer { s.close() }
        let settings = s.fixture.model.settings
        let model = DockModel(
            page: "terminal",
            panels: [("a", Dock.leading), ("c", .trailing)].map { id, dock in Panel(id: id, title: id, icon: .circle, dock: dock) { AnyView(EmptyView()) } },
            settings: settings, window: s.window
        )
        let narrow = CGSize(width: 400, height: 2000)
        let centerMin = CGSize(width: 360, height: 200)
        #expect(settings.snapshot.autoCollapse && model.autoCollapsed(area: narrow, centerMin: centerMin) == [.trailing, .leading])
        try await settings.setAutoCollapse(false)
        #expect(model.autoCollapsed(area: narrow, centerMin: centerMin).isEmpty)
    }

    @MainActor private final class Scene {
        let fixture: Fixture
        let stores: Stores
        let window = WindowState()
        let host = TestStatusHost()

        init(_ scenario: MockScenario) async throws {
            (fixture, stores) = try await Fixture.stores(scenario)
            host.window.setContentSize(NSSize(width: 1100, height: 800))
        }

        func close() {
            host.close()
            fixture.model.shutdown()
        }

        func mount() {
            host.present(NSHostingView(rootView: SettingsPage(registry: ShortcutRegistry())
                .frame(maxWidth: .infinity, maxHeight: .infinity).dropdownHost()
                .environment(fixture.model.settings).environment(fixture.model).environment(window)
                .environment(stores.keys).environment(stores.importer).environment(stores.pins).environment(stores.hosts)
                .environment(stores.forwards).environment(stores.monitor)))
        }
    }
}
