import AppKit
@testable import RokanViews
import RokanCore
import RokanKit
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct UpdatePillTests {
    @MainActor private final class Scene {
        let shell: ShellScene
        let updates: StubUpdates

        init(_ state: UpdateState) async throws {
            updates = StubUpdates(state)
            updates.newer = state.version
            shell = try await ShellScene.make(updates: updates)
            shell.window.toasts.clock = ManualClock()
            shell.window.toasts.attach(to: shell.frame, settings: shell.settings)
            shell.frame.orderFrontRegardless()
            AX.enable(true)
        }

        func frame(_ id: String) -> NSRect? { AX.frame(id, in: shell.frame) }

        func press(_ id: String) throws { AX.press(try #require(AX.find(id, in: shell.frame))) }

        func close() {
            AX.enable(false)
            shell.close()
        }
    }

    @Test func everySparkleStateReachesTheSharedRule() {
        let version = "0.2.0"
        let cases: [(UpdateState, shown: Bool, busy: Bool)] = [
            (.idle, false, false), (.upToDate, false, false), (.unsupported(reasonID: "ui-update-off"), false, false),
            (.checking, true, true), (.available(version: version), true, false), (.downloading(version: version), true, true),
            (.ready(version: version), true, false), (.failed(reason: "offline"), true, false),
        ]
        for (state, shown, busy) in cases {
            let stub = StubUpdates(state)
            stub.newer = version
            let button = stub.button(hidden: nil)
            #expect((button != nil) == shown, "\(state)")
            #expect((button?.busy ?? false) == busy, "\(state)")
            #expect(button.map(\.version) ?? version == version, "\(state)")
            stub.newer = nil
            #expect((stub.button(hidden: nil) != nil) == (state.version != nil), "\(state)")
        }
    }

    @Test func theButtonFollowsTheUpdateAndInstalls() async throws {
        let s = try await Scene(.idle)
        defer { s.close() }
        #expect(s.frame("topbar-update") == nil)
        s.updates.newer = "0.2.0"
        s.updates.state = .available(version: "0.2.0")
        try await s.shell.until { s.frame("topbar-update") != nil }
        try s.press("topbar-update")
        #expect(s.updates.calls == ["install"])
        func spoken() -> [String] {
            guard let button = AX.find("topbar-update", in: s.shell.frame) else { return [] }
            return [AX.name(button), AX.value(button), AX.get(button, "accessibilityHelp", legacy: "AXHelp") as? String ?? ""]
        }
        #expect(spoken() == [L("ui-update-button"), "", L("ui-update-to", ["version": "0.2.0"])])
        s.updates.state = .ready(version: "0.2.0")
        try await s.shell.until { spoken() == [L("ui-update-install"), "", ""] }
        s.updates.state = .downloading(version: "0.2.0")
        try await s.shell.until { AX.find("topbar-update", in: s.shell.frame).map(AX.enabled) == false }
        s.updates.state = .upToDate
        try await s.shell.until { s.frame("topbar-update") == nil }
    }

    @Test func hidingLastsForOneVersionAndSaysSo() async throws {
        let s = try await Scene(.available(version: "0.2.0"))
        defer { s.close() }
        try await s.shell.until { s.frame("topbar-update") != nil }
        let button = try #require(AX.find("topbar-update", in: s.shell.frame))
        #expect(AX.perform(L("ui-update-hide"), on: button))
        try await s.shell.until { s.frame("topbar-update") == nil && s.shell.window.toasts.text == L("ui-update-hidden") }
        #expect(s.shell.settings.snapshot.updateHidden?.version == "0.2.0")
        #expect(s.updates.state == .available(version: "0.2.0") && s.updates.calls.isEmpty)
        s.updates.state = .available(version: "0.3.0")
        try await s.shell.until { s.frame("topbar-update") != nil }
    }

    @Test func theMessageWaitsForTheSavedSetting() async throws {
        let s = try await Scene(.available(version: "0.2.0"))
        defer { s.close() }
        try await s.shell.until { s.frame("topbar-update") != nil }
        let app = s.shell.fixture.app
        #expect(app.mockHold(call: MockCall.saveSettings))
        app.mockFailNext(call: MockCall.saveSettings)
        #expect(AX.perform(L("ui-update-hide"), on: try #require(AX.find("topbar-update", in: s.shell.frame))))
        try await Task.sleep(for: .milliseconds(100))
        #expect(s.shell.window.toasts.text == nil)
        #expect(app.mockRelease(call: MockCall.saveSettings))
        try await s.shell.until { s.shell.window.toasts.failed }
        #expect(s.shell.window.toasts.text != L("ui-update-hidden"))
    }

    @Test func theBarLooksAgainWhenTheWindowBecomesActive() async throws {
        final class Unobserved: UpdateChecking {
            var state = UpdateState.idle
            var automaticDownloads = false
            var newNotes: String?
            var newer: String?
            func check() {}
            func installAndRelaunch() {}
        }
        let updates = Unobserved()
        let shell = try await ShellScene.make(updates: updates)
        AX.enable(true)
        defer {
            AX.enable(false)
            shell.close()
        }
        shell.frame.orderFrontRegardless()
        try await shell.until { AX.frame("topbar-local-terminal", in: shell.frame) != nil }
        updates.state = .available(version: "0.2.0")
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: shell.frame)
        try await shell.until { AX.frame("topbar-update", in: shell.frame) != nil }
    }

    @Test func theNarrowestWindowKeepsTheIconBetweenSearchAndTools() async throws {
        let s = try await Scene(.available(version: "0.2.0"))
        defer { s.close() }
        s.shell.resize(1800)
        try await s.shell.until { (s.frame("topbar-update")?.width ?? 0) > 60 }
        s.shell.resize(CGFloat(s.shell.settings.theme.metrics.minWindowWidth))
        try await s.shell.until { (s.frame("topbar-update")?.width ?? 100) < 60 }
        let update = try #require(s.frame("topbar-update"))
        let local = try #require(s.frame("topbar-local-terminal"))
        let gear = try #require(s.frame("nav-settings"))
        #expect(update.maxX <= local.minX && gear.maxX <= s.shell.frame.frame.maxX)
        let search = try #require(s.shell.field("global-search"))
        #expect(s.shell.frame.convertToScreen(search.convert(search.bounds, to: nil)).maxX <= update.minX)
    }

    @Test func theKeyLoopHoldsInstallThenHide() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        AX.enable(true)
        defer {
            AX.enable(false)
            fixture.model.shutdown()
        }
        var pressed: [String] = []
        let button = try #require(StubUpdates(.available(version: "0.2.0")).button(hidden: nil))
        let pill = UpdatePill(update: button, titled: true) { pressed.append("install") } hide: { pressed.append("hide") }
        let hosting = NSHostingView(rootView: pill.padding(20).environment(fixture.model.settings).environment(WindowState()))
        let window = hosting.testWindow(width: 200, height: 80)
        defer { window.close() }
        try await fixture.waitUntil(laying: hosting) { AX.find("topbar-update", in: window) != nil }
        window.recalculateKeyViewLoop()
        let loop = sequence(first: hosting as NSView, next: { $0.nextKeyView }).dropFirst().prefix { $0 !== hosting }
        let stops = loop.map { ($0, window.convertToScreen($0.convert($0.bounds, to: nil))) }
        let update = try #require(AX.frame("topbar-update", in: window))
        let install = try #require(stops.firstIndex { $0.1.minX == update.minX })
        let hide = try #require(stops.firstIndex { $0.1.width == CGFloat(fixture.model.settings.theme.metrics.icon) && $0.1.maxX > update.maxX - 2 })
        #expect(install == 0 && hide > install)
        AX.press(try #require(AX.find("topbar-update", in: window)))
        #expect(window.makeFirstResponder(stops[hide].0))
        try await fixture.waitUntil(laying: hosting) { AX.find("topbar-update-hide", in: window) != nil }
        AX.press(try #require(AX.find("topbar-update-hide", in: window)))
        #expect(pressed == ["install", "hide"])
    }
}
