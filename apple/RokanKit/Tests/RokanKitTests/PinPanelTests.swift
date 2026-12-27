// The mock hosts mount the same panel as the menu bar. Host-driven closes all arrive through onDismiss.
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct PinPanelTests {
    private let id = Fixture.Showcase.hosts[0]

    private func open(_ s: PinScene) throws -> TestStatusHost {
        let host = try #require(s.active.last)
        host.clicked?()
        try #require(host.isPresented)
        return host
    }

    @Test func cornersStayClear() async throws {
        let s = try await PinScene()
        defer { s.close() }
        #expect(try open(s).cornerAlpha == 0)
    }

    @Test func showsValuesTrendAndNetworkForLivePin() async throws {
        let s = try await PinScene()
        defer { s.close() }
        var sample = host(id, seq: 1, cpu: 230)
        sample.containers = [.init(id: "1", name: "web", running: true, load: "", standing: "")]
        sample.usage.cpuText = "23%"
        sample.usage.memory = 640
        sample.text.memory = "6.4 / 10 GiB"
        sample.usage.disk = 510
        sample.usage.diskText = "51%"
        sample.text.rx = "1.2M"
        sample.text.tx = "340K"
        var p = point(1_000)
        p.cpu = 230
        s.monitor.script {
            $0.hosts = [sample]
            $0.histories = [MonitorHistory(points: [p], cursor: 1)]
        }
        let panel = try open(s)
        let row = try #require(s.stores.pins.snapshot.rows.first)
        for value in [row.name, row.address, "23%", "6.4 / 10 GiB", "51%", "↓ 1.2M ↑ 340K"] {
            #expect(panel.texts.contains(value))
        }
        #expect(panel.element("pin-cpu-chart") != nil)
        #expect(panel.window.contentView?.intrinsicContentSize.width == 280)
        try panel.press("pin-containers")
        #expect(s.raised == [.containers] && !panel.isPresented)
    }

    @Test(arguments: [false, true]) func placeholdersWhenPausedOrMissing(paused: Bool) async throws {
        let s = try await PinScene()
        defer { s.close() }
        if paused {
            var sample = host(id, seq: 0, cpu: 900)
            sample.usage.status = .paused
            sample.usage.cpuText = "90%"
            sample.text.rx = "stale"
            s.monitor.script { $0.hosts = [sample] }
        }
        let panel = try open(s)
        #expect(panel.texts.filter { $0 == "–" }.count >= 3)
        #expect(panel.texts.contains("↓ – ↑ –"))
        #expect(!panel.texts.contains("90%") && panel.element("pin-cpu-chart") == nil)
    }

    @Test func retryOnlyForNeedsTrustAndFailed() async throws {
        let s = try await PinScene(failed: true)
        defer { s.close() }
        let panel = try open(s)
        #expect(panel.texts.contains(try #require(s.stores.pins.snapshot.rows.first?.reason)))
        try panel.press("pin-retry")
        try await s.fixture.waitUntil { s.stores.pins.snapshot.rows.first?.state == .live && panel.element("pin-retry") == nil }
        let synthetic = TestStatusHost()
        defer { synthetic.close() }
        for state in [PinState.needsTrust, .failed, .connecting, .reconnecting, .live] {
            let row = PinRow(connection: id, name: "db", address: "server", state: state, reason: "Trust this key")
            var retried = false
            let view = PinPanel(row: row, monitor: s.stores.pinnedMonitor, error: nil) {
                if $0 == .retry { retried = true }
            }
            synthetic.present(NSHostingView(rootView: view.environment(s.fixture.model.settings).environment(WindowState())))
            if state == .needsTrust || state == .failed {
                #expect(synthetic.texts.contains("Trust this key"))
                try synthetic.press("pin-retry")
                #expect(retried)
            } else {
                #expect(synthetic.element("pin-retry") == nil)
            }
        }
    }

    @Test func terminalFocusesExistingSession() async throws {
        let s = try await PinScene()
        defer { s.close() }
        let session = s.stores.sessions.connect(connection: id)
        try await s.fixture.waitUntil { s.stores.sessions.focusedSession?.status == .connected }
        _ = s.stores.sessions.openLocal()
        let panel = try open(s)
        try panel.press("pin-terminal")
        #expect(s.focused == [session] && s.connections.isEmpty && s.raised == [.terminal] && !panel.isPresented)
    }

    @Test(arguments: [false, true]) func terminalConnectsWhenNoneOrDisconnected(disconnected: Bool) async throws {
        let s = try await PinScene()
        defer { s.close() }
        if disconnected {
            let session = s.stores.sessions.connect(connection: id)
            try await s.fixture.waitUntil { s.stores.sessions.focusedSession?.status == .connected }
            #expect(s.fixture.app.mockDisconnect(session: session))
            try await s.fixture.waitUntil { s.stores.sessions.focusedSession?.status != .connected }
        }
        try open(s).press("pin-terminal")
        #expect(s.focused.isEmpty && s.connections == [id] && s.raised == [.terminal])
    }

    @Test func terminalWithEmptyIdOnlyRaises() async throws {
        let s = try await PinScene()
        defer { s.close() }
        s.connectResult = ""
        try open(s).press("pin-terminal")
        #expect(s.connections == [id] && s.raised == [.terminal] && s.files == 0 && s.focused.isEmpty)
    }

    @Test(arguments: [false, true]) func filesShowsFilesPanelForThisConnectionOnly(empty: Bool) async throws {
        let s = try await PinScene()
        defer { s.close() }
        _ = s.stores.sessions.connect(connection: Fixture.Showcase.hosts[1])
        s.connectResult = empty ? "" : "new"
        let panel = try open(s)
        try panel.press("pin-files")
        try await s.fixture.waitUntil { !panel.isPresented }
        #expect(s.connections == [id] && s.focused.isEmpty && s.raised == [.terminal] && s.files == (empty ? 0 : 1))
    }

    @Test func unpinDismissesAndRemoves() async throws {
        let s = try await PinScene()
        defer { s.close() }
        let panel = try open(s)
        try panel.press("pin-unpin")
        try await s.fixture.waitUntil { panel.removed }
        #expect(!panel.isPresented && s.stores.pins.snapshot.rows.isEmpty && s.stores.pinnedMonitor.connection == nil)
    }

    @Test func unpinFailureShowsError() async throws {
        let s = try await PinScene()
        defer { s.close() }
        let panel = try open(s)
        s.fixture.app.mockFailNext(call: MockCall.saveSettings)
        try panel.press("pin-unpin")
        try await s.fixture.waitUntil { panel.element("pin-error") != nil }
        let error = try #require(panel.element("pin-error"))
        #expect(!AX.value(error).isEmpty || !AX.name(error).isEmpty)
        #expect(panel.isPresented && s.stores.pins.snapshot.rows.count == 1)
    }

    @Test func openMainWindowRaises() async throws {
        let s = try await PinScene()
        defer { s.close() }
        let panel = try open(s)
        try panel.press("pin-open")
        #expect(s.raised == [nil] && !panel.isPresented)
    }

    @Test func claimReleasedOnEscOutsideClickAndResign() async throws {
        let s = try await PinScene()
        defer { s.close() }
        let panel = try open(s)
        #expect(s.stores.pinnedMonitor.connection == id)
        panel.dismiss()
        #expect(s.stores.pinnedMonitor.connection == nil)
    }

    @Test func lateDismissOfOldPanelKeepsNewClaim() async throws {
        let s = try await PinScene(count: 2)
        defer { s.close() }
        let old = try #require(try open(s).onDismiss)
        let next = try #require(s.active.first)
        next.clicked?()
        old()
        #expect(next.isPresented && s.stores.pinnedMonitor.connection == Fixture.Showcase.hosts[1])
        next.dismiss()
        #expect(s.stores.pinnedMonitor.connection == nil)
    }

    @Test func dockMonitorFollowUnchanged() async throws {
        let s = try await PinScene()
        defer { s.close() }
        s.stores.monitor.claim(UUID().uuidString, connection: "dock")
        let panel = try open(s)
        #expect(s.stores.monitor.connection == "dock" && s.stores.pinnedMonitor.connection == id)
        panel.dismiss()
        #expect(s.stores.monitor.connection == "dock")
    }

    @Test func switchingPinPanelsAndTrayPanelKeepsOneOpen() async throws {
        let s = try await PinScene(count: 2)
        defer { s.close() }
        let tray = TestStatusHost()
        defer { tray.close() }
        let controller = StatusController(host: tray, model: s.fixture.model, stores: s.stores, actions: TrayActions(
            focus: { _ in }, raise: { _ in }, lock: {}, quit: {}, startForward: { _ in }, stopForward: { _ in }, busyQuitting: { false }
        ))
        controller.beforeOpen = s.controller.dismiss
        s.controller.beforeOpen = controller.dismiss
        defer { s.controller.beforeOpen = nil }
        let a = try open(s), b = try #require(s.active.first)
        b.clicked?()
        #expect(!a.isPresented && b.isPresented)
        tray.clicked?()
        #expect(tray.isPresented && !b.isPresented && s.stores.pinnedMonitor.connection == nil)
        a.clicked?()
        #expect(a.isPresented && !tray.isPresented && !b.isPresented)
    }

    @Test(arguments: [false, true]) func reorderOrExternalUnpinWhileOpenDismisses(unpin: Bool) async throws {
        let s = try await PinScene(count: 2)
        defer { s.close() }
        let panel = try open(s)
        if unpin { try await s.stores.pins.unpin(id).get() }
        else { try await s.stores.pins.move(id, to: 1).get() }
        try await s.fixture.waitUntil { panel.removed }
        #expect(!panel.isPresented && s.stores.pinnedMonitor.connection == nil)
    }

    @Test func lockWhileOpenDismisses() async throws {
        let s = try await PinScene()
        defer { s.close() }
        try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
        let panel = try open(s)
        await s.fixture.model.lockApp()
        try await s.fixture.waitUntil { !panel.isPresented }
        #expect(s.stores.pinnedMonitor.connection == nil)
    }

    @Test(arguments: ["terminal", "files", "retry", "open", "unpin", "queued-unpin", "queued-files"])
    func lockedNowBeforeNotificationBlocksCommands(command: String) async throws {
        let s = try await PinScene(failed: true)
        defer { s.close() }
        try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
        let panel = try open(s)
        let button = try #require(panel.element("pin-" + command.replacingOccurrences(of: "queued-", with: "")))
        let saves = s.fixture.app.mockCalls(call: MockCall.saveSettings)
        if command.hasPrefix("queued-") { AX.press(button) }
        s.fixture.lockUnseen()
        if !command.hasPrefix("queued-") { AX.press(button) }
        try await s.fixture.waitUntil { !panel.isPresented && s.fixture.model.lock.locked }
        #expect(s.raised.isEmpty && s.focused.isEmpty && s.connections.isEmpty && s.files == 0)
        #expect(s.fixture.app.mockCalls(call: MockCall.saveSettings) == saves)
        #expect(s.stores.pins.snapshot.rows.first?.state == .failed)
    }

    @Test func panelUpdatesWhenSnapshotChanges() async throws {
        let s = try await PinScene()
        defer { s.close() }
        let panel = try open(s)
        try await s.stores.editor.open(id: id, group: nil).get()
        s.stores.editor.setText(field: .name, value: "Renamed server")
        _ = try await s.stores.editor.save().get()
        try await s.fixture.waitUntil { panel.texts.contains("Renamed server") }
        var sample = host(id, seq: 0, cpu: 720)
        sample.usage.cpuText = "72%"
        s.monitor.script { $0.hosts = [sample] }
        s.stores.pinnedMonitor.refresh()
        try await s.fixture.waitUntil { panel.texts.contains("72%") }
    }
}
