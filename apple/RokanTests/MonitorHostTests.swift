// Hosted tests of monitoring and agent management in the Monitor and System panels.
// Keep the window uncovered for refreshes and allow for the mock collector's first tick.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct MonitorHostTests {
    @MainActor private struct Scene: HostScene {
        let fixture: Fixture
        let stores: Stores
        let delegate: AppDelegate
        let controller: MainWindowController
        let window: NSWindow

        static func make(agent: MockAgentMode? = nil) async throws -> Scene {
            _ = Keeper.window
            let fixture = try await Fixture.make(Fixture.showcase)
            let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
            let delegate = AppDelegate()
            delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false })
            let controller = try #require(delegate.windowController)
            let window = try #require(controller.window)
            AX.enable(true)
            window.setContentSize(NSSize(width: 1500, height: 800))
            window.orderFrontRegardless()
            let scene = Scene(fixture: fixture, stores: stores, delegate: delegate, controller: controller, window: window)
            try await scene.until { stores.hosts.snapshot.total == Fixture.Showcase.total }
            #expect(fixture.app.mockMonitor(connection: Fixture.Showcase.hosts[0], mode: .demo))
            if let agent {
                #expect(fixture.app.mockAgent(connection: Fixture.Showcase.hosts[0], mode: agent))
            }
            let session = stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
            try await scene.until { stores.sessions.snapshot.sessions.first { $0.id == session }?.status == .connected }
            fixture.model.page = .terminal
            try await scene.until { controller.state.dockAuto["terminal"] == [] && AX.find("monitor-panel", in: window) != nil }
            return scene
        }

        var monitor: MonitorStore { stores.monitor }

        func runningAgent() async throws -> NSObject {
            try await until(seconds: 8) { monitor.agent(connection: Fixture.Showcase.hosts[0])?.state == .running }
            #expect(AX.find("monitor-agent-uninstall", in: window) == nil)
            AX.press(try await element("dock-tab-system"))
            return try await element("monitor-agent-uninstall")
        }

        func reveal(_ id: String, sourceLocation: SourceLocation = #_sourceLocation) async throws -> NSObject {
            try await until(seconds: 8, { AX.find(id, in: window) != nil }, sourceLocation: sourceLocation)
            try await until({
                guard let target = AX.frame(id, in: window), let panel = AX.frame("monitor-panel", in: window) else { return false }
                return !target.isEmpty && panel.contains(target) && window.frame.contains(target)
            }, sourceLocation: sourceLocation)
            return try #require(AX.find(id, in: window))
        }
    }

    @Test func theOffStateTurnsMonitoringOn() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.monitor.setEnabled(false)
        _ = try await s.element("monitor-off")
        AX.press(try await s.element("monitor-enable"))
        try await s.until { s.monitor.enabled && AX.find("monitor-off", in: s.window) == nil }
        #expect(AX.find("monitor-panel", in: s.window) != nil)
    }

    @Test func anAbsentAgentIsInstalledFromThePanel() async throws {
        let s = try await Scene.make(agent: .absent)
        defer { s.close() }
        try await s.until(seconds: 8) { AX.find("monitor-agent-install", in: s.window) != nil }
        #expect(s.value("monitor-agent-text") == "Install a small agent on this host to keep a day of history, even while you are disconnected.")
        #expect(AX.find("monitor-agent-uninstall", in: s.window) == nil)
        AX.press(try await s.reveal("monitor-agent-install"))
        _ = try await s.runningAgent()
        #expect(s.value("monitor-agent-text") == s.monitor.agent(connection: Fixture.Showcase.hosts[0])?.text)
        #expect(AX.find("monitor-agent-install", in: s.window) == nil)
    }

    @Test func deniedAccountCanBeAuthorized() async throws {
        let s = try await Scene.make(agent: .denied)
        defer { s.close() }
        let button = try await s.reveal("monitor-agent-install")
        #expect(AX.name(button) == "Authorize this account")
        AX.press(button)
        _ = try await s.runningAgent()
    }

    @Test func aFailedInstallShowsItsReason() async throws {
        let s = try await Scene.make(agent: .absentFails)
        defer { s.close() }
        AX.press(try await s.reveal("monitor-agent-install"))
        try await s.until(seconds: 8) {
            s.value("monitor-agent-note") == "The agent was installed but could not start." && AX.find("monitor-agent-install", in: s.window) != nil
        }
        #expect(AX.find("monitor-agent-uninstall", in: s.window) == nil)
        #expect(AX.find("monitor-agent-busy", in: s.window) == nil)
    }

    @Test func aRunningAgentIsUninstalledFromSystem() async throws {
        let s = try await Scene.make(agent: .running)
        defer { s.close() }
        AX.press(try await s.runningAgent())
        try await s.until(seconds: 8) { AX.find("monitor-agent-uninstall-confirm", in: s.window.attachedSheet) != nil }
        let sheet = try #require(s.window.attachedSheet)
        #expect(s.fixture.app.mockCalls(call: MockCall.agentUninstall) == 0)
        AX.press(try #require(AX.find("monitor-agent-uninstall-confirm", in: sheet)))
        AX.press(try await s.element("dock-tab-monitor"))
        try await s.until(seconds: 8) {
            AX.find("monitor-agent-install", in: s.window) != nil && AX.find("monitor-agent-uninstall", in: s.window) == nil
        }
        #expect(s.fixture.app.mockCalls(call: MockCall.agentUninstall) == 1)
    }

    @Test func aStoppedAgentRequiresReinstallation() async throws {
        let s = try await Scene.make(agent: .stopped)
        defer { s.close() }
        let button = try await s.reveal("monitor-agent-install")
        #expect(AX.name(button) == "Reinstall")
        #expect(s.fixture.app.mockCalls(call: MockCall.agentInstall) == 0)
        AX.press(button)
        _ = try await s.runningAgent()
        #expect(s.fixture.app.mockCalls(call: MockCall.agentInstall) == 1)
        #expect(AX.find("monitor-agent-uninstall", in: s.window) != nil)
    }
}
